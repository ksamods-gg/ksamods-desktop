//! Start the game for an instance through its loader, then record the
//! session: playtime, store entries the game changed, and what the logs show.

use std::path::PathBuf;
use std::process::{Child, ExitStatus};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ksamods_core::loader::{self, Choice, EnabledMod, Problem};
use ksamods_core::model::{Index, Provides};
use ksamods_game::{Game, logs};
use ksamods_store::instance::{Instance, LoaderPin, Session};
use ksamods_store::library::{Library, LibraryLock};
use ksamods_store::mod_store;

use crate::mods::{Unpack, fetch_one};
use crate::{Error, Event, OnEvent, env};

/// Shorter sessions don't count as playtime (PLAN.md M4).
pub const MIN_SESSION: u64 = 60;

/// Whether the game seems to be running from `inst`: a session was started
/// and its game log was written in the last minute.
pub(crate) fn running(inst: &Instance) -> bool {
    let root = std::path::absolute(&inst.dir).unwrap_or_else(|_| inst.dir.clone());
    inst.file.session.is_some()
        && logs::last_activity(&root, SystemTime::now() - Duration::from_secs(MIN_SESSION))
            .is_some()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

/// The game, started and not yet closed.
pub struct Running {
    pub child: Child,
    pub instance: String,
    pub loader: Choice,
    /// Where the loader's console output goes.
    pub output: PathBuf,
    root: PathBuf,
    started: u64,
    library: Library,
}

/// How a session went.
#[derive(Debug)]
pub struct Outcome {
    /// `None` when the session was too short to count.
    pub played_secs: Option<u64>,
    pub exit_ok: bool,
    pub report: logs::Report,
    pub output: PathBuf,
}

impl Outcome {
    /// The game crashed, or never got going.
    pub fn failed(&self) -> bool {
        self.report.crashed || !self.exit_ok || !self.report.game_started
    }
}

/// Adds a finished session to the instance's playtime and clears the marker.
fn record(instance: &mut Instance, started: u64, ended: u64) -> Option<u64> {
    let secs = ended.saturating_sub(started);
    instance.file.session = None;
    if secs < MIN_SESSION {
        return None;
    }
    instance.file.playtime_secs += secs;
    instance.file.last_played = Some(ended);
    Some(secs)
}

fn save(inst: &Instance) -> Result<(), Error> {
    Ok(inst
        .file
        .save(&inst.dir.join(ksamods_store::instance::FILE_NAME))?)
}

/// Picks, installs and configures the loader, then starts it for the
/// instance `name` (or the active one) with its saved and `extra` arguments.
pub fn start(
    name: Option<&str>,
    extra: &[String],
    index: &Index,
    on: OnEvent,
) -> Result<Running, Error> {
    let (settings, _) = env::load_settings()?;
    let library = env::library(&settings)?;
    let game = env::game(&settings).ok_or(Error::NoGame)?;

    let lock = library.lock()?;
    let mut inst = env::instance(&settings, &library, name)?;
    if let Some(s) = inst.file.session.clone() {
        if running(&inst) {
            return Err(Error::Running(inst.name));
        }
        settle(&mut inst, &s, on);
    }
    let root = std::path::absolute(&inst.dir).unwrap_or_else(|_| inst.dir.clone());

    let enabled: Vec<EnabledMod> = inst
        .file
        .mods
        .iter()
        .filter(|(_, m)| m.enabled)
        .map(|(id, m)| EnabledMod {
            id,
            version: &m.version,
        })
        .collect();
    let pinned = inst
        .file
        .loader
        .as_ref()
        .map(|p| (p.id.as_str(), p.version.as_str()));
    let revision = game.version.as_ref().map(|v| v.revision);
    let choice = loader::choose(index, &enabled, pinned, settings.channel, revision)
        .map_err(Error::Loader)?;
    let (loader_dir, provides) = install_loader(index, &choice, &game, on)?;
    // A different loader may rewrite saves; the first pin changes nothing.
    if choice.changed && inst.file.loader.is_some() {
        let made = ksamods_store::backup::create(
            &library.backups_dir(&inst.name),
            &inst.dir,
            "loader",
            settings.backups_days(),
        )?;
        on(Event::BackedUp { name: made.name });
    }
    if choice.changed {
        on(Event::LoaderPinned {
            id: choice.id.clone(),
            version: choice.version.clone(),
        });
    }
    inst.file.loader = Some(LoaderPin {
        id: choice.id.clone(),
        version: choice.version.clone(),
    });

    let launch_error = |error| Error::Launch {
        loader: choice.id.clone(),
        error,
    };
    let args: Vec<String> = inst.file.launch_args.iter().chain(extra).cloned().collect();
    let prepared =
        ksamods_game::loader::prepare(&provides, &loader_dir, &root, &args, std::env::consts::OS)
            .map_err(launch_error)?;
    let started = now();
    inst.file.session = Some(Session {
        started_at: started,
    });
    save(&inst)?;
    drop(lock); // nothing else waits for the game to close

    let output = root.join(logs::DIR).join("ksamods-launch.log");
    tracing::info!(
        instance = inst.name,
        loader = choice.id,
        version = choice.version,
        "launching"
    );
    let child = ksamods_game::loader::start(&prepared, &output).map_err(launch_error)?;
    on(Event::Started {
        loader: choice.id.clone(),
        version: choice.version.clone(),
        log: output.clone(),
    });
    Ok(Running {
        child,
        instance: inst.name,
        loader: choice,
        output,
        root,
        started,
        library,
    })
}

impl Running {
    /// Waits for the game to close, then records the session.
    pub fn wait(mut self, on: OnEvent) -> Result<Outcome, Error> {
        let status = self.child.wait();
        self.finish(status, on)
    }

    /// Records the session once the process has ended with `status`.
    pub fn finish(
        self,
        status: std::io::Result<ExitStatus>,
        on: OnEvent,
    ) -> Result<Outcome, Error> {
        let ended = now();
        let lock = self.library.lock()?;
        // Re-read: other commands may have changed the instance meanwhile.
        let mut inst = self.library.instance(&self.instance)?;
        let played_secs = record(&mut inst, self.started, ended);
        save(&inst)?;
        break_out_changed(&self.library, &lock, &inst, on);
        drop(lock);

        let mod_ids: Vec<&str> = inst.file.mods.keys().map(String::as_str).collect();
        let report = logs::read(&self.root, at(self.started), &self.output, &mod_ids);
        let exit_ok = status.as_ref().is_ok_and(|s| s.success());
        tracing::info!(
            ?status,
            crashed = report.crashed,
            started = report.game_started,
            "game exited"
        );
        let outcome = Outcome {
            played_secs,
            exit_ok,
            report,
            output: self.output,
        };
        if outcome.failed() {
            send_crash_hint(&inst, &outcome.report);
        }
        Ok(outcome)
    }
}

/// With the player's consent (M22), tells ksamods.gg which mod the failed
/// launch points at. Callers wait for the game off the UI thread already.
fn send_crash_hint(inst: &Instance, report: &logs::Report) {
    let Ok((settings, _)) = env::load_settings() else {
        return;
    };
    let Some(suspect) = report.suspects.first() else {
        return;
    };
    let Some(blamed) = inst.file.mods.get(&suspect.id) else {
        return;
    };
    if !settings.crash_hints {
        return;
    }
    let (id, version) = (suspect.id.clone(), blamed.version.clone());
    let alongside: Vec<(String, String)> = inst
        .file
        .mods
        .iter()
        .filter(|(other, m)| m.enabled && **other != id)
        .map(|(other, m)| (other.clone(), m.version.clone()))
        .collect();
    let game = env::game(&settings)
        .and_then(|g| g.version)
        .map(|v| v.to_string());
    if let Err(error) = crate::site::crash_hint(&id, &version, game.as_deref(), &alongside) {
        tracing::warn!(%error, "crash hint not sent");
    }
}

/// A session nobody watched to the end: it ran until the game last wrote its
/// log. No log since then means no time to count.
fn settle(inst: &mut Instance, s: &Session, on: OnEvent) {
    let ended = logs::last_activity(&inst.dir, at(s.started_at))
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    match ended.and_then(|ended| record(inst, s.started_at, ended)) {
        Some(secs) => on(Event::Settled {
            minutes: secs.div_ceil(60),
        }),
        None => inst.file.session = None,
    }
}

/// Store entries the session wrote into become private copies (PLAN.md Data
/// layout), so other instances don't see one instance's changes.
fn break_out_changed(library: &Library, lock: &LibraryLock, inst: &Instance, on: OnEvent) {
    for (id, m) in inst.file.mods.iter().filter(|(_, m)| !m.copy) {
        let entry = mod_store::entry_dir(&library.store_dir(), id, &m.version, &m.sha256);
        if !mod_store::changed(&entry) {
            continue;
        }
        match library.break_out(lock, id, &m.sha256, &entry) {
            Ok(instances) => on(Event::BrokeOut {
                id: id.clone(),
                instances,
            }),
            Err(e) => on(Event::BreakOutFailed {
                id: id.clone(),
                error: e.to_string(),
            }),
        }
    }
}

/// Makes sure the chosen loader release is installed and configured for the
/// game. Returns its folder and what its listing provides.
fn install_loader(
    index: &Index,
    choice: &Choice,
    game: &Game,
    on: OnEvent,
) -> Result<(PathBuf, Provides), Error> {
    let listing = index.listing(&choice.id).expect("chosen from the index");
    let release = listing
        .releases
        .iter()
        .find(|r| r.version == choice.version)
        .expect("chosen from the index");
    let provides = listing
        .authored
        .as_ref()
        .and_then(|a| a.provides.clone())
        .unwrap_or_default();
    let launch =
        ksamods_game::loader::launch_file(&provides, std::env::consts::OS).ok_or_else(|| {
            Error::Loader(Problem::Undescribed {
                id: choice.id.clone(),
            })
        })?;
    let loaders = ksamods_store::paths::loaders_dir().map_err(Error::NoAppDir)?;
    let agent = ksamods_index::download::agent();
    let (dir, _) = fetch_one(
        &loaders,
        &agent,
        &listing.id,
        release,
        Unpack::Loader { launch: &launch },
        on,
    )
    .map_err(|e| Error::Fetch(vec![e]))?;
    if let Some(cfg) = &provides.configure {
        ksamods_game::loader::configure(&dir, cfg, &game.dir).map_err(|error| Error::Launch {
            loader: choice.id.clone(),
            error,
        })?;
    }
    Ok((dir, provides))
}

/// Saves the arguments the game always gets for an instance. Returns the
/// instance's name as stored.
pub fn set_args(name: &str, args: &[String]) -> Result<String, Error> {
    let (settings, _) = env::load_settings()?;
    let library = env::library(&settings)?;
    let _lock = library.lock()?;
    let mut inst = library.instance(name)?;
    inst.file.launch_args = args.to_vec();
    save(&inst)?;
    Ok(inst.name)
}

/// Pins the loader an instance launches through to `version` of `id`, or,
/// with `None`, lets the next launch pick the newest that fits. A pinned
/// version the mods rule out is replaced at launch, after a backup. Returns
/// the instance's name as stored.
pub fn set_loader(name: &str, pin: Option<(&str, &str)>) -> Result<String, Error> {
    let (settings, _) = env::load_settings()?;
    let library = env::library(&settings)?;
    let _lock = library.lock()?;
    let mut inst = library.instance(name)?;
    inst.file.loader = pin.map(|(id, version)| LoaderPin {
        id: id.to_string(),
        version: version.to_string(),
    });
    save(&inst)?;
    Ok(inst.name)
}

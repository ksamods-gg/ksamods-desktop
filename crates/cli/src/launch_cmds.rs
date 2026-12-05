//! `launch`: start the game for an instance through its loader, watch the
//! session, then record playtime, break out changed store entries and say
//! what the logs show.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ksamods_core::loader::{self, Choice, EnabledMod, Problem};
use ksamods_core::model::{Index, Provides};
use ksamods_game::{Game, logs};
use ksamods_index::Policy;
use ksamods_store::instance::{Instance, LoaderPin, Session};
use ksamods_store::library::Library;
use ksamods_store::mod_store;
use rust_i18n::t;

use crate::mod_cmds::{self, Unpack};
use crate::setup::{self, fail};
use crate::{Reported, index_cmds};

/// Shorter sessions don't count as playtime (PLAN.md M4).
const MIN_SESSION: u64 = 60;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

/// Adds a finished session to the instance's playtime.
fn record(instance: &mut Instance, started: u64, ended: u64) -> bool {
    let secs = ended.saturating_sub(started);
    instance.file.session = None;
    if secs < MIN_SESSION {
        return false;
    }
    instance.file.playtime_secs += secs;
    instance.file.last_played = Some(ended);
    true
}

pub fn launch(
    instance: Option<&str>,
    extra: &[String],
    detach: bool,
    offline: bool,
) -> Result<(), Reported> {
    let (settings, _) = setup::load_settings()?;
    let library = setup::library(&settings)?;
    let Some(game) = setup::game(&settings) else {
        return Err(fail(t!("launch.no_game")));
    };
    let loaded = index_cmds::open(offline, Policy::IfOlderThan(ksamods_index::MAX_AGE))?;
    let index = &loaded.index;

    let lock = library.lock().map_err(setup::store_failed)?;
    let mut inst = setup::instance(&settings, &library, instance)?;
    let root = std::path::absolute(&inst.dir).unwrap_or_else(|_| inst.dir.clone());

    if let Some(s) = inst.file.session.clone() {
        // A game log written in the last minute means it's still running.
        let recent =
            logs::last_activity(&root, SystemTime::now() - Duration::from_secs(MIN_SESSION));
        if recent.is_some() {
            return Err(fail(t!("launch.running", name = inst.name)));
        }
        settle(&mut inst, &s);
    }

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
    let game_revision = game.version.as_ref().map(|v| v.revision);
    let choice = loader::choose(index, &enabled, pinned, settings.channel, game_revision)
        .map_err(|p| fail(describe_problem(&p)))?;
    let (loader_dir, provides) = install_loader(index, &choice, &game)?;
    if choice.changed {
        println!(
            "{}",
            t!(
                "launch.loader_pinned",
                id = choice.id,
                version = choice.version
            )
        );
    }
    inst.file.loader = Some(LoaderPin {
        id: choice.id.clone(),
        version: choice.version.clone(),
    });

    let args: Vec<String> = inst.file.launch_args.iter().chain(extra).cloned().collect();
    let prepared =
        ksamods_game::loader::prepare(&provides, &loader_dir, &root, &args, std::env::consts::OS)
            .map_err(|e| fail(t!("launch.err_prepare", id = choice.id, reason = e)))?;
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
    let mut child = ksamods_game::loader::start(&prepared, &output)
        .map_err(|e| fail(t!("launch.err_start", reason = e)))?;
    println!(
        "{}",
        t!(
            "launch.started",
            name = inst.name,
            loader = choice.id,
            version = choice.version
        )
    );
    if detach {
        println!("{}", t!("launch.detached"));
        return Ok(());
    }
    let status = child.wait();
    let ended = now();

    let lock = library.lock().map_err(setup::store_failed)?;
    // Re-read: other commands may have changed the instance meanwhile.
    let mut inst = library.instance(&inst.name).map_err(setup::store_failed)?;
    let counted = record(&mut inst, started, ended);
    save(&inst)?;
    break_out_changed(&library, &lock, &inst);
    drop(lock);

    let mod_ids: Vec<&str> = inst.file.mods.keys().map(String::as_str).collect();
    let report = logs::read(&root, at(started), &output, &mod_ids);
    let exit_ok = status.as_ref().is_ok_and(|s| s.success());
    tracing::info!(
        ?status,
        crashed = report.crashed,
        started = report.game_started,
        "game exited"
    );
    if counted {
        let minutes = (ended - started).div_ceil(60);
        println!("{}", t!("launch.played", minutes = minutes));
    }
    if report.crashed || !exit_ok || !report.game_started {
        explain(&report, &output, exit_ok);
        return Err(Reported);
    }
    Ok(())
}

/// A session nobody watched to the end: it ran until the game last wrote its
/// log. No log since then means no time to count.
fn settle(inst: &mut Instance, s: &Session) {
    let root = inst.dir.clone();
    let ended = logs::last_activity(&root, at(s.started_at))
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    match ended {
        Some(ended) if record(inst, s.started_at, ended) => {
            println!(
                "{}",
                t!(
                    "launch.settled",
                    minutes = (ended - s.started_at).div_ceil(60)
                )
            );
        }
        _ => inst.file.session = None,
    }
}

fn save(inst: &Instance) -> Result<(), Reported> {
    inst.file
        .save(&inst.dir.join(ksamods_store::instance::FILE_NAME))
        .map_err(setup::store_failed)
}

/// Store entries the session wrote into become private copies (PLAN.md Data
/// layout), so other instances don't see one instance's changes.
fn break_out_changed(
    library: &Library,
    lock: &ksamods_store::library::LibraryLock,
    inst: &Instance,
) {
    for (id, m) in inst.file.mods.iter().filter(|(_, m)| !m.copy) {
        let entry = mod_store::entry_dir(&library.store_dir(), id, &m.version, &m.sha256);
        if !mod_store::changed(&entry) {
            continue;
        }
        match library.break_out(lock, id, &m.sha256, &entry) {
            Ok(names) => println!(
                "{}",
                t!("launch.broke_out", id = id, instances = names.join(", "))
            ),
            Err(e) => eprintln!(
                "{}",
                t!(
                    "launch.break_out_failed",
                    id = id,
                    reason = setup::describe(&e)
                )
            ),
        }
    }
}

/// Makes sure the chosen loader release is installed and configured for the
/// game. Returns its folder and what its listing provides.
fn install_loader(
    index: &Index,
    choice: &Choice,
    game: &Game,
) -> Result<(std::path::PathBuf, Provides), Reported> {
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
            fail(describe_problem(&Problem::Undescribed {
                id: choice.id.clone(),
            }))
        })?;
    let loaders =
        ksamods_store::paths::loaders_dir().map_err(|e| fail(t!("error.no_app_dir", error = e)))?;
    let (dir, _) = mod_cmds::fetch_one(
        &loaders,
        &ksamods_index::download::agent(),
        &listing.id,
        release,
        Unpack::Loader { launch: &launch },
    )
    .map_err(fail)?;
    if let Some(cfg) = &provides.configure {
        ksamods_game::loader::configure(&dir, cfg, &game.dir)
            .map_err(|e| fail(t!("launch.err_configure", id = choice.id, reason = e)))?;
    }
    Ok((dir, provides))
}

fn describe_problem(p: &Problem) -> String {
    match p {
        Problem::TwoLoaders { a, a_by, b, b_by } => {
            t!("launch.two_loaders", a = a, a_by = a_by, b = b, b_by = b_by)
        }
        Problem::NotInIndex { id } if id.is_empty() => t!("launch.no_loader_listed"),
        Problem::NotInIndex { id } => t!("launch.loader_not_in_index", id = id),
        Problem::NoRelease { id, range } => t!(
            "launch.no_loader_release",
            id = id,
            min = range.min.as_deref().unwrap_or("-"),
            max = range.max.as_deref().unwrap_or("-")
        ),
        Problem::Undescribed { id } => t!("launch.undescribed", id = id),
        Problem::NoInstanceSupport { id } => t!("launch.no_instance_support", id = id),
    }
    .to_string()
}

/// What went wrong, from what the logs show, and where to look.
fn explain(report: &logs::Report, output: &Path, exit_ok: bool) {
    if !report.game_started {
        eprintln!("{}", t!("launch.never_started"));
        let tail: Vec<String> = std::fs::read_to_string(output)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(String::from)
            .collect();
        for line in &tail[tail.len().saturating_sub(10)..] {
            eprintln!("    {line}");
        }
    } else if report.crashed || !exit_ok {
        eprintln!("{}", t!("launch.crashed"));
    }
    for s in &report.suspects {
        eprintln!("  {}", t!("launch.suspect", id = s.id, line = s.line));
    }
    if !report.suspects.is_empty() {
        eprintln!("  {}", t!("launch.suspect_hint"));
    }
    for e in &report.errors {
        eprintln!("    {e}");
    }
    eprintln!("{}", t!("launch.logs", path = output.display()));
    for log in &report.game_logs {
        eprintln!("  {}", log.display());
    }
}

pub fn set_args(name: &str, args: &[String]) -> Result<(), Reported> {
    let (settings, _) = setup::load_settings()?;
    let library = setup::library(&settings)?;
    let _lock = library.lock().map_err(setup::store_failed)?;
    let mut inst = library.instance(name).map_err(setup::store_failed)?;
    inst.file.launch_args = args.to_vec();
    save(&inst)?;
    match args.is_empty() {
        true => println!("{}", t!("launch.args_cleared", name = inst.name)),
        false => println!(
            "{}",
            t!("launch.args_set", name = inst.name, args = args.join(" "))
        ),
    }
    Ok(())
}

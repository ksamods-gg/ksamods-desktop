//! Plan and run changes to an instance's mods: install, remove, and the
//! enabled and pinned flags.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ksamods_core::channel::Channel;
use ksamods_core::model::{Index, PackVersion, Release};
use ksamods_core::names;
use ksamods_core::resolve::{self, Choices, Context, Installed, Plan, Step, Want, Why};
use ksamods_game::Game;
use ksamods_store::backup::{self, Backup};
use ksamods_store::instance::{Instance, ModEntry, PackRef};
use ksamods_store::library::{Change, Library, LibraryLock};
use ksamods_store::mod_list::ModList;
use ksamods_store::mod_store;

use crate::{Error, Event, FetchError, OnEvent, env};

/// The instance a plan runs against, loaded under the library lock so
/// nothing else changes it between planning and running.
pub struct Target {
    pub library: Library,
    pub instance: Instance,
    pub game: Option<Game>,
    pub channel: Channel,
    backups_days: u32,
    lock: Option<LibraryLock>,
}

/// Opens the instance `name` (or the active one). Without `lock` the target
/// can plan but not run (a dry run).
pub fn target(name: Option<&str>, lock: bool, on: OnEvent) -> Result<Target, Error> {
    let (settings, _) = env::load_settings()?;
    let library = env::library(&settings)?;
    let lock = if lock { Some(library.lock()?) } else { None };
    let instance = env::instance(&settings, &library, name)?;
    let game = env::game(&settings);
    if game.is_none() {
        on(Event::NoGame);
    }
    Ok(Target {
        library,
        instance,
        game,
        channel: settings.channel,
        backups_days: settings.backups_days(),
        lock,
    })
}

impl Target {
    pub(crate) fn installed(&self) -> BTreeMap<String, Installed> {
        self.instance
            .file
            .mods
            .iter()
            .map(|(id, m)| {
                (
                    id.clone(),
                    Installed {
                        version: m.version.clone(),
                        pinned: m.pinned,
                        from_pack: m.from_pack,
                    },
                )
            })
            .collect()
    }

    fn game_revision(&self) -> Option<u64> {
        self.game
            .as_ref()
            .and_then(|g| g.version.as_ref())
            .map(|v| v.revision)
    }

    /// Zips the instance's saves, vehicles and lists (M8).
    pub fn backup(&self, reason: &str, on: OnEvent) -> Result<Backup, Error> {
        self.backup_keeping(reason, self.backups_days, on)
    }

    fn backup_keeping(&self, reason: &str, max_days: u32, on: OnEvent) -> Result<Backup, Error> {
        let made = backup::create(
            &self.library.backups_dir(&self.instance.name),
            &self.instance.dir,
            reason,
            max_days,
        )?;
        on(Event::BackedUp {
            name: made.name.clone(),
        });
        Ok(made)
    }

    /// The instance's backups, newest first.
    pub fn backups(&self) -> Result<Vec<Backup>, Error> {
        Ok(backup::list(
            &self.library.backups_dir(&self.instance.name),
        )?)
    }

    /// The backup `name` and what restoring it installs: its mods at the
    /// versions it had. Mods added since then stay.
    pub fn plan_restore(
        &self,
        index: &Index,
        name: &str,
    ) -> Result<(Backup, ModList, Plan), Error> {
        let found = backup::find(&self.library.backups_dir(&self.instance.name), name)?
            .ok_or_else(|| Error::NoBackup(name.to_string()))?;
        let list = ModList::of_file(&backup::instance_file(&found.path)?);
        let plan = self.plan_import(index, &list);
        Ok((found, list, plan))
    }

    /// Backs the instance up as it is now, puts the backup's saves and
    /// vehicles back, then installs its mods with their flags.
    pub fn restore(
        &mut self,
        index: &Index,
        from: &Backup,
        list: &ModList,
        plan: &Plan,
        on: OnEvent,
    ) -> Result<(), Error> {
        // Nothing is pruned now: the backup being restored must stay.
        self.backup_keeping("restore", 0, on)?;
        backup::restore(&from.path, &self.instance.dir)?;
        if !plan.steps.is_empty() {
            self.run_as(index, plan, None, on)?;
        }
        self.apply_list_flags(list)
    }

    /// Deletes the backup `name`.
    pub fn delete_backup(&self, name: &str) -> Result<Backup, Error> {
        let found = backup::find(&self.library.backups_dir(&self.instance.name), name)?
            .ok_or_else(|| Error::NoBackup(name.to_string()))?;
        std::fs::remove_file(&found.path).map_err(|source| ksamods_store::Error::Io {
            path: found.path.clone(),
            source,
        })?;
        Ok(found)
    }

    /// Saves `instance.toml` and the game's manifest after flag changes.
    pub(crate) fn save_mods(&self) -> Result<(), Error> {
        let seed = self.seed();
        self.library.save_mods(
            self.lock.as_ref().expect("a target that saves is locked"),
            &self.instance,
            seed.as_deref(),
        )?;
        Ok(())
    }

    /// The game's `Content/manifest.toml`, which seeds a new instance's manifest.
    fn seed(&self) -> Option<PathBuf> {
        self.game
            .as_ref()
            .map(|g| g.dir.join("Content").join("manifest.toml"))
    }

    pub fn plan_install(&self, index: &Index, wants: &[Want], choices: &Choices) -> Plan {
        let installed = self.installed();
        let ctx = self.context(index, &installed);
        resolve::install(&ctx, wants, choices)
    }

    /// Every installed mod when `ids` is empty.
    pub fn plan_update(&self, index: &Index, ids: &[String]) -> Plan {
        let installed = self.installed();
        resolve::update(&self.context(index, &installed), ids)
    }

    /// Installs a mod list's exact versions; mods it doesn't name stay.
    pub fn plan_import(&self, index: &Index, list: &ModList) -> Plan {
        let wants: Vec<Want> = list
            .mods
            .iter()
            .map(|m| Want {
                id: m.id.clone(),
                version: Some(m.version.clone()),
            })
            .collect();
        let installed = self.installed();
        resolve::import(&self.context(index, &installed), &wants)
    }

    /// After an import ran: gives the listed mods the list's flags.
    pub fn apply_list_flags(&mut self, list: &ModList) -> Result<(), Error> {
        for listed in &list.mods {
            if let Some((_, m)) = self
                .instance
                .file
                .mods
                .iter_mut()
                .find(|(k, _)| names::same(k, &listed.id))
            {
                m.enabled = listed.enabled;
                m.pinned = listed.pinned;
            }
        }
        let seed = self.seed();
        self.library.save_mods(
            self.lock.as_ref().expect("a target that runs is locked"),
            &self.instance,
            seed.as_deref(),
        )?;
        Ok(())
    }

    pub fn plan_pack(&self, index: &Index, pack: &PackVersion) -> Plan {
        let installed = self.installed();
        resolve::pack(&self.context(index, &installed), pack)
    }

    /// Runs a plan from [`Target::plan_pack`] and records the pack version
    /// with it: `instance.toml` is written only when the plan succeeds.
    pub fn run_pack(
        &mut self,
        index: &Index,
        plan: &Plan,
        pack: &PackVersion,
        on: OnEvent,
    ) -> Result<(), Error> {
        self.instance.file.pack = Some(pack_ref(pack));
        self.run_as(index, plan, Some("pack-update"), on)
    }

    /// Records the pack version without changing any mod.
    pub fn record_pack(&mut self, pack: &PackVersion) -> Result<(), Error> {
        self.instance.file.pack = Some(pack_ref(pack));
        let seed = self.seed();
        self.library.save_mods(
            self.lock.as_ref().expect("a target that records is locked"),
            &self.instance,
            seed.as_deref(),
        )?;
        Ok(())
    }

    pub fn plan_remove(&self, index: &Index, ids: &[String]) -> Plan {
        let installed = self.installed();
        resolve::remove(&self.context(index, &installed), ids)
    }

    pub(crate) fn context<'a>(
        &self,
        index: &'a Index,
        installed: &'a BTreeMap<String, Installed>,
    ) -> Context<'a> {
        Context {
            index,
            installed,
            channel: self.channel,
            game_revision: self.game_revision(),
            os: std::env::consts::OS,
        }
    }

    /// Runs a plan that [`Plan::can_run`]: downloads what the store lacks,
    /// then changes the instance in one step that rolls back on failure.
    pub fn run(&mut self, index: &Index, plan: &Plan, on: OnEvent) -> Result<(), Error> {
        let replaces = plan.steps.iter().any(|s| {
            matches!(
                s,
                Step::Install {
                    replaces: Some(_),
                    ..
                }
            )
        });
        self.run_as(
            index,
            plan,
            Some(if replaces { "update" } else { "remove" }),
            on,
        )
    }

    /// [`Target::run`], backing the instance up first when the plan replaces
    /// or removes a mod (PLAN.md M8); `reason` names the backup.
    fn run_as(
        &mut self,
        index: &Index,
        plan: &Plan,
        reason: Option<&str>,
        on: OnEvent,
    ) -> Result<(), Error> {
        let fetched = fetch(&self.library, index, plan, on)?;
        let risky = plan.steps.iter().any(|s| {
            matches!(
                s,
                Step::Remove { .. }
                    | Step::Install {
                        replaces: Some(_),
                        ..
                    }
            )
        });
        if let Some(reason) = reason.filter(|_| risky) {
            self.backup(reason, on)?;
        }
        let mut changes = Vec::new();
        for step in &plan.steps {
            match step {
                Step::Remove { id, .. } => changes.push(Change::Remove { id: id.clone() }),
                Step::Install {
                    id, version, why, ..
                } => {
                    let (from, sha256) = fetched[id].clone();
                    let old = self
                        .instance
                        .file
                        .mods
                        .iter()
                        .find(|(k, _)| names::same(k, id))
                        .map(|(_, m)| m);
                    let entry = ModEntry {
                        version: version.clone(),
                        sha256,
                        enabled: old.is_none_or(|o| o.enabled),
                        pinned: old.is_some_and(|o| o.pinned),
                        dependency: !matches!(why, Why::Requested | Why::Pack(_))
                            && old.is_none_or(|o| o.dependency),
                        copy: false,
                        // Any other change detaches a member from its pack.
                        from_pack: matches!(why, Why::Pack(_)),
                    };
                    changes.push(Change::Add {
                        id: id.clone(),
                        entry,
                        from,
                    });
                }
            }
        }
        let seed = self.seed();
        self.library.apply(
            self.lock.as_ref().expect("a target that runs is locked"),
            &mut self.instance,
            &changes,
            seed.as_deref(),
        )?;
        Ok(())
    }

    /// Flips a flag on installed mods. Returns each mod's id and version.
    pub fn set_flag(&mut self, ids: &[String], flag: Flag) -> Result<Vec<(String, String)>, Error> {
        let mut done = Vec::new();
        for id in ids {
            let (name, entry) = self
                .instance
                .file
                .mods
                .iter_mut()
                .find(|(k, _)| names::same(k, id))
                .ok_or_else(|| Error::NotInstalled(id.clone()))?;
            match flag {
                Flag::Enable => entry.enabled = true,
                Flag::Disable => entry.enabled = false,
                Flag::Pin => entry.pinned = true,
                Flag::Unpin => entry.pinned = false,
            }
            done.push((name.clone(), entry.version.clone()));
        }
        let seed = self.seed();
        self.library.save_mods(
            self.lock.as_ref().expect("a target that runs is locked"),
            &self.instance,
            seed.as_deref(),
        )?;
        Ok(done)
    }
}

fn pack_ref(pack: &PackVersion) -> PackRef {
    PackRef {
        id: pack.authored.id.clone(),
        version: pack.authored.version.clone(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    Enable,
    Disable,
    Pin,
    Unpin,
}

/// Downloads and unpacks every release the plan installs that isn't in the
/// store yet, in parallel. Returns `id -> (store entry, archive sha256)`.
fn fetch(
    library: &Library,
    index: &Index,
    plan: &Plan,
    on: OnEvent,
) -> Result<BTreeMap<String, (PathBuf, String)>, Error> {
    let store = library.store_dir();
    let agent = ksamods_index::download::agent();
    let jobs: Vec<(&str, &Release)> = plan
        .steps
        .iter()
        .filter_map(|s| match s {
            Step::Install { id, version, .. } => index
                .listing(id)?
                .releases
                .iter()
                .find(|r| r.version == *version)
                .map(|r| (id.as_str(), r)),
            Step::Remove { .. } => None,
        })
        .collect();
    let results: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = jobs
            .iter()
            .map(|(id, release)| {
                let (store, agent) = (&store, &agent);
                scope.spawn(move || fetch_one(store, agent, id, release, Unpack::Mod, on))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("download thread panicked"))
            .collect()
    });
    let mut out = BTreeMap::new();
    let mut failed = Vec::new();
    for ((id, _), result) in jobs.iter().zip(results) {
        match result {
            Ok(done) => {
                out.insert(id.to_string(), done);
            }
            Err(e) => failed.push(e),
        }
    }
    if failed.is_empty() {
        Ok(out)
    } else {
        Err(Error::Fetch(failed))
    }
}

/// How a release unpacks (RFC 0035 rule 9 for the root).
#[derive(Clone, Copy)]
pub enum Unpack<'a> {
    /// The folder named by the id, holding `mod.toml`.
    Mod,
    /// The archive root, holding the launch file.
    Loader { launch: &'a str },
    /// A vehicle's or save's folder (RFC 0085), holding its XML file; the
    /// release's `install.root` names it.
    UserData { file: &'a str },
}

/// Downloads and unpacks one release into `<store>/<id>/<version>-<sha12>`
/// unless it's there already. Returns that folder and the archive's sha256.
pub fn fetch_one(
    store: &Path,
    agent: &ureq::Agent,
    id: &str,
    release: &Release,
    unpack: Unpack,
    on: OnEvent,
) -> Result<(PathBuf, String), FetchError> {
    let (default_root, required) = match unpack {
        Unpack::Mod => (id, "mod.toml"),
        Unpack::Loader { launch } => ("", launch),
        Unpack::UserData { file } => ("", file),
    };
    // RFC 0112: this platform's own archive when there is one that's still up.
    let platform = release
        .platform_downloads
        .get(std::env::consts::OS)
        .filter(|p| p.unavailable_since.is_none());
    let (urls, sha256, size): (Vec<&str>, &str, u64) = match platform {
        Some(p) => (vec![p.url.as_str()], &p.sha256, p.size),
        None => {
            let d = &release.download;
            (
                std::iter::once(d.url.as_str())
                    .chain(d.mirrors.iter().map(String::as_str))
                    .collect(),
                &d.sha256,
                d.size,
            )
        }
    };
    let sha256_lower = sha256.to_lowercase();
    let entry = mod_store::entry_dir(store, id, &release.version, sha256);
    if entry.join(required).is_file() {
        return Ok((entry, sha256_lower));
    }
    on(Event::Downloading {
        id: id.to_string(),
        version: release.version.clone(),
        size,
    });
    let archive = store.join(".downloads").join(format!("{sha256_lower}.zip"));
    let progress = |done| {
        on(Event::Progress {
            id: id.to_string(),
            done,
            total: size,
        })
    };
    ksamods_index::download::fetch_with(agent, &urls, sha256, &archive, &progress).map_err(
        |error| {
            tracing::error!(%error, mod_id = id, "download failed");
            FetchError::Download {
                id: id.to_string(),
                error,
            }
        },
    )?;
    let root = release
        .install
        .as_ref()
        .and_then(|i| i.root.clone())
        .unwrap_or_else(|| default_root.to_string());
    let unpacked = mod_store::unpack(&archive, &root, &entry, required);
    let _ = std::fs::remove_file(&archive);
    unpacked.map_err(|error| {
        tracing::error!(%error, mod_id = id, "unpack failed");
        FetchError::Unpack {
            id: id.to_string(),
            error,
        }
    })?;
    on(Event::Downloaded { id: id.to_string() });
    Ok((entry, sha256_lower))
}

/// `id`, or `id@version`.
pub fn wants(texts: &[String]) -> Vec<Want> {
    texts.iter().map(|w| Want::parse(w)).collect()
}

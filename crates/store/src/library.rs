//! The library folder: `instances/`, later `store/` and `backups/`.
//!
//! Every change takes the library lock first. The methods that change
//! something take the [`LibraryLock`] as an argument, so forgetting it doesn't
//! compile.

use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ksamods_core::names;

use crate::Error;
use crate::instance::{self, Instance, InstanceFile, ModEntry};
use crate::{manifest, mod_store};

pub struct Library {
    root: PathBuf,
}

/// Held while an operation that writes runs; the OS releases it if the
/// process dies, so it never goes stale.
pub struct LibraryLock {
    _file: File,
}

/// One change to an instance's mods.
pub enum Change {
    /// Puts the store entry `from` in as `mods/<id>`, replacing an installed copy.
    Add {
        id: String,
        entry: ModEntry,
        from: PathBuf,
    },
    Remove {
        id: String,
    },
}

enum Undo {
    Created(PathBuf),
    MovedAside { from: PathBuf, aside: PathBuf },
}

/// An instance folder whose `instance.toml` couldn't be read.
#[derive(Debug)]
pub struct Broken {
    pub name: String,
    pub error: Error,
}

impl Library {
    /// Refuses a library inside the game's own profile folder: ksamods must
    /// never write there (PLAN.md M2).
    pub fn open(root: impl Into<PathBuf>, shared_profile: Option<&Path>) -> Result<Library, Error> {
        let root = root.into();
        if let Some(profile) = shared_profile
            && is_within(&root, profile)
        {
            return Err(Error::InsideSharedProfile {
                library: root,
                profile: profile.to_path_buf(),
            });
        }
        Ok(Library { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// An instance's backups; see [`crate::backup`].
    pub fn backups_dir(&self, instance: &str) -> PathBuf {
        self.root.join("backups").join(instance)
    }

    /// Saved game settings; see [`crate::presets`].
    pub fn presets_dir(&self) -> PathBuf {
        self.root.join("presets")
    }

    /// The shared mod store; see [`mod_store`].
    pub fn store_dir(&self) -> PathBuf {
        self.root.join("store")
    }

    /// Applies `changes` to the instance's `mods/` folder, then records them
    /// in the game's `manifest.toml` and in `instance.toml`. If any step
    /// fails, the folder is put back as it was. `seed` is the game's
    /// `Content/manifest.toml`, used when the instance has none yet.
    pub fn apply(
        &self,
        _lock: &LibraryLock,
        instance: &mut Instance,
        changes: &[Change],
        seed: Option<&Path>,
    ) -> Result<(), Error> {
        let mods = instance.dir.join("mods");
        fs::create_dir_all(&mods).map_err(Error::io(&mods))?;
        let mut file = instance.file.clone();
        let mut undo = Vec::new();
        let mut dropped = Vec::new();

        let result = (|| {
            for change in changes {
                let (Change::Add { id, .. } | Change::Remove { id }) = change;
                let managed = file.mods.keys().find(|k| names::same(k, id)).cloned();
                let dir = mods.join(managed.as_deref().unwrap_or(id));
                if dir.symlink_metadata().is_ok() {
                    if managed.is_none() {
                        return Err(Error::Unmanaged { path: dir });
                    }
                    let aside = mods.join(format!(".old-{id}"));
                    let _ = fs::remove_dir_all(&aside);
                    fs::rename(&dir, &aside).map_err(Error::io(&dir))?;
                    undo.push(Undo::MovedAside { from: dir, aside });
                }
                if let Some(k) = managed {
                    file.mods.remove(&k);
                    dropped.push(k);
                }
                if let Change::Add { id, entry, from } = change {
                    let dir = mods.join(id);
                    let mut entry = entry.clone();
                    undo.push(Undo::Created(dir.clone()));
                    if let Err(error) = mod_store::link_dir(from, &dir) {
                        tracing::warn!(%error, mod_id = id, "couldn't link; making a private copy");
                        mod_store::copy_dir(from, &dir).map_err(Error::io(&dir))?;
                        entry.copy = true;
                    }
                    file.mods.insert(id.clone(), entry);
                }
            }
            // New mods go to the end of the load order in plan order, which puts
            // dependencies before the mods that need them.
            let added = changes.iter().filter_map(|c| match c {
                Change::Add { id, .. } => Some(id.as_str()),
                Change::Remove { .. } => None,
            });
            let managed: Vec<(&str, bool)> = added
                .chain(file.mods.keys().map(String::as_str))
                .filter_map(|id| file.mods.get_key_value(id))
                .map(|(id, m)| (id.as_str(), m.enabled))
                .collect();
            let gone: Vec<&str> = dropped
                .iter()
                .map(String::as_str)
                .filter(|d| !file.mods.keys().any(|k| names::same(k, d)))
                .collect();
            manifest::sync(
                &instance.dir.join(manifest::FILE_NAME),
                seed,
                &managed,
                &gone,
            )?;
            file.save(&instance.dir.join(instance::FILE_NAME))
        })();

        for step in undo.into_iter().rev() {
            match (step, result.is_ok()) {
                // Deleting never follows a link, so the store entry survives.
                (Undo::MovedAside { aside, .. }, true) => {
                    let _ = fs::remove_dir_all(&aside);
                }
                (Undo::Created(_), true) => {}
                (Undo::Created(dir), false) => {
                    let _ = fs::remove_dir_all(&dir);
                }
                (Undo::MovedAside { from, aside }, false) => {
                    let _ = fs::rename(&aside, &from);
                }
            }
        }
        result?;
        instance.file = file;
        Ok(())
    }

    /// Moves the whole library (store, instances, backups) to `to`, which
    /// must be missing or an empty folder outside this library. A rename when
    /// it's on the same drive; otherwise a copy, then the old one is deleted.
    /// Links point at store paths, so every linked mod is linked again.
    pub fn move_to(self, lock: LibraryLock, to: &Path) -> Result<(Library, Vec<String>), Error> {
        let empty = fs::read_dir(to).map_or(true, |mut d| d.next().is_none());
        if !empty || is_within(to, &self.root) || is_within(&self.root, to) {
            return Err(Error::BadMoveTarget {
                to: to.to_path_buf(),
            });
        }
        // The lock file lives in the library; let go of it before moving.
        drop(lock);
        let _ = fs::remove_dir(to);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(Error::io(parent))?;
        }
        if fs::rename(&self.root, to).is_err() {
            // Another drive. Links aren't copied: they're made again below.
            copy_tree(&self.root, to).map_err(Error::io(to))?;
            fs::remove_dir_all(&self.root).map_err(Error::io(&self.root))?;
        }
        let moved = Library {
            root: to.to_path_buf(),
        };
        let missing = moved.relink();
        Ok((moved, missing))
    }

    /// Links every linked mod to its store entry again, or copies it when a
    /// link can't be made. Returns `instance/mod` for each mod whose store
    /// entry is gone; those are left alone (reinstall them).
    fn relink(&self) -> Vec<String> {
        let Ok((instances, _)) = self.instances() else {
            return Vec::new();
        };
        instances
            .iter()
            .flat_map(|i| self.relink_instance(i))
            .collect()
    }

    /// Links each of the instance's mods to its store entry, or copies it
    /// when linking fails. Returns `<instance>/<mod>` for entries missing
    /// from the store.
    fn relink_instance(&self, instance: &Instance) -> Vec<String> {
        let mut missing = Vec::new();
        let store = self.store_dir();
        for (id, entry) in instance.file.mods.iter().filter(|(_, m)| !m.copy) {
            let from = mod_store::entry_dir(&store, id, &entry.version, &entry.sha256);
            if !from.is_dir() {
                tracing::warn!(
                    instance = instance.name,
                    mod_id = id,
                    "store entry gone; not relinked"
                );
                missing.push(format!("{}/{id}", instance.name));
                continue;
            }
            let dir = instance.dir.join("mods").join(id);
            // A junction or symlink is removed as a link; it never
            // follows into the old store.
            if dir.symlink_metadata().is_ok() {
                let _ = fs::remove_dir(&dir).or_else(|_| fs::remove_file(&dir));
            }
            if let Err(error) = mod_store::link_dir(&from, &dir) {
                tracing::warn!(%error, mod_id = id, "couldn't link; making a private copy");
                if mod_store::copy_dir(&from, &dir).is_err() {
                    missing.push(format!("{}/{id}", instance.name));
                }
            }
        }
        missing
    }

    /// A new instance `to` with `from`'s mods (same versions and flags),
    /// saves, vehicles and settings; its playtime starts at zero. Returns it
    /// and the mods that couldn't be linked (see [`Library::move_to`]).
    pub fn duplicate(
        &self,
        lock: &LibraryLock,
        from: &str,
        to: &str,
    ) -> Result<(Instance, Vec<String>), Error> {
        let source = self.instance(from)?;
        let mut instance = self.create(lock, to)?;
        let copied = (|| {
            copy_tree(&source.dir, &instance.dir).map_err(Error::io(&instance.dir))?;
            // The game's logs (`Logs`, see ksamods_game::logs) belong to the
            // sessions played in the original.
            let _ = fs::remove_dir_all(instance.dir.join("Logs"));
            let mut file = source.file.clone();
            file.created_at = now();
            file.playtime_secs = 0;
            file.last_played = None;
            file.session = None;
            file.save(&instance.dir.join(instance::FILE_NAME))?;
            instance.file = file;
            Ok(())
        })();
        if let Err(error) = copied {
            let _ = fs::remove_dir_all(&instance.dir);
            return Err(error);
        }
        let missing = self.relink_instance(&instance);
        Ok((instance, missing))
    }

    /// Saves flag changes (enabled, pinned) made to `instance.file.mods`.
    pub fn save_mods(
        &self,
        _lock: &LibraryLock,
        instance: &Instance,
        seed: Option<&Path>,
    ) -> Result<(), Error> {
        let managed: Vec<(&str, bool)> = instance
            .file
            .mods
            .iter()
            .map(|(id, m)| (id.as_str(), m.enabled))
            .collect();
        manifest::sync(&instance.dir.join(manifest::FILE_NAME), seed, &managed, &[])?;
        instance.file.save(&instance.dir.join(instance::FILE_NAME))
    }

    /// Breaks out a store entry the game changed (PLAN.md Data layout): each
    /// instance linking it gets a private copy of it as it is now, and the
    /// entry leaves the store, so later installs unpack a clean one. Returns
    /// the instances that got a copy.
    pub fn break_out(
        &self,
        _lock: &LibraryLock,
        id: &str,
        sha256: &str,
        entry: &Path,
    ) -> Result<Vec<String>, Error> {
        let (instances, _) = self.instances()?;
        let mut copied = Vec::new();
        for mut inst in instances {
            let mods = inst.dir.join("mods");
            let Some((key, m)) = inst.file.mods.iter_mut().find(|(k, m)| {
                names::same(k, id) && !m.copy && m.sha256.eq_ignore_ascii_case(sha256)
            }) else {
                continue;
            };
            let dir = mods.join(key.as_str());
            let tmp = mods.join(format!(".copy-{key}"));
            let _ = fs::remove_dir_all(&tmp);
            mod_store::copy_dir(entry, &tmp).map_err(Error::io(&tmp))?;
            // Removes the link, never what it points to.
            fs::remove_dir_all(&dir).map_err(Error::io(&dir))?;
            fs::rename(&tmp, &dir).map_err(Error::io(&dir))?;
            m.copy = true;
            inst.file.save(&inst.dir.join(instance::FILE_NAME))?;
            copied.push(inst.name);
        }
        mod_store::delete_entry(entry)?;
        Ok(copied)
    }

    fn instances_dir(&self) -> PathBuf {
        self.root.join("instances")
    }

    /// Fails at once with [`Error::Locked`] rather than waiting.
    pub fn lock(&self) -> Result<LibraryLock, Error> {
        fs::create_dir_all(&self.root).map_err(Error::io(&self.root))?;
        let path = self.root.join(".lock");
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(Error::io(&path))?;
        match file.try_lock() {
            Ok(()) => Ok(LibraryLock { _file: file }),
            Err(TryLockError::WouldBlock) => Err(Error::Locked {
                path: self.root.clone(),
            }),
            Err(TryLockError::Error(source)) => Err(Error::Io { path, source }),
        }
    }

    /// Every instance, by name; folders whose `instance.toml` can't be read
    /// are returned separately so they can be shown, not hidden.
    pub fn instances(&self) -> Result<(Vec<Instance>, Vec<Broken>), Error> {
        let dir = self.instances_dir();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Vec::new(), Vec::new()));
            }
            Err(source) => return Err(Error::Io { path: dir, source }),
        };
        let mut found = Vec::new();
        let mut broken = Vec::new();
        for entry in entries {
            let entry = entry.map_err(Error::io(&dir))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !entry.path().is_dir() {
                continue;
            }
            match InstanceFile::load(&entry.path().join(instance::FILE_NAME)) {
                Ok(file) => found.push(Instance {
                    name,
                    dir: entry.path(),
                    file,
                }),
                Err(error) => broken.push(Broken { name, error }),
            }
        }
        found.sort_by_key(|i| i.name.to_lowercase());
        Ok((found, broken))
    }

    /// Names compare case-insensitively.
    pub fn instance(&self, name: &str) -> Result<Instance, Error> {
        let (found, _) = self.instances()?;
        found
            .into_iter()
            .find(|i| names::same(&i.name, name))
            .ok_or_else(|| Error::NoInstance(name.to_string()))
    }

    /// Any folder with the name counts as taken, even a broken one.
    fn taken(&self, name: &str) -> Result<bool, Error> {
        let dir = self.instances_dir();
        match fs::read_dir(&dir) {
            Ok(entries) => Ok(entries
                .filter_map(Result::ok)
                .any(|e| names::same(&e.file_name().to_string_lossy(), name))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(source) => Err(Error::Io { path: dir, source }),
        }
    }

    /// Built under a hidden name and renamed into place, so a failure never
    /// leaves a half-made instance behind.
    pub fn create(&self, _lock: &LibraryLock, name: &str) -> Result<Instance, Error> {
        names::check(name).map_err(Error::Name)?;
        if self.taken(name)? {
            return Err(Error::InstanceExists(name.to_string()));
        }
        let staging = self.instances_dir().join(format!(".new-{name}"));
        let _ = fs::remove_dir_all(&staging);
        let built = (|| {
            fs::create_dir_all(staging.join("mods")).map_err(Error::io(&staging))?;
            let file = InstanceFile::new(now());
            file.save(&staging.join(instance::FILE_NAME))?;
            Ok(file)
        })();
        let file = match built {
            Ok(file) => file,
            Err(error) => {
                let _ = fs::remove_dir_all(&staging);
                return Err(error);
            }
        };
        let dir = self.instances_dir().join(name);
        fs::rename(&staging, &dir).map_err(|source| {
            let _ = fs::remove_dir_all(&staging);
            Error::Io {
                path: dir.clone(),
                source,
            }
        })?;
        Ok(Instance {
            name: name.to_string(),
            dir,
            file,
        })
    }

    /// A new instance holding a copy of the game's own profile: mods, saves,
    /// vehicles, settings and the game's `manifest.toml`, so load order and
    /// enabled state stay as they were. Logs and caches stay behind. The
    /// mods come in unmanaged; the profile is only read.
    pub fn import_profile(
        &self,
        lock: &LibraryLock,
        name: &str,
        profile: &Path,
    ) -> Result<Instance, Error> {
        const LEFT_OUT: [&str; 4] = [
            "Logs",
            "crashdumps",
            "PipelineCache.bin",
            instance::FILE_NAME,
        ];
        let instance = self.create(lock, name)?;
        let copied = (|| {
            for entry in fs::read_dir(profile).map_err(Error::io(profile))? {
                let entry = entry.map_err(Error::io(profile))?;
                let file_name = entry.file_name();
                if LEFT_OUT
                    .iter()
                    .any(|l| names::same(l, &file_name.to_string_lossy()))
                {
                    continue;
                }
                let (from, to) = (entry.path(), instance.dir.join(&file_name));
                if from.is_dir() {
                    mod_store::copy_dir(&from, &to).map_err(Error::io(&to))?;
                } else {
                    fs::copy(&from, &to).map_err(Error::io(&to))?;
                }
            }
            Ok(())
        })();
        if let Err(error) = copied {
            let _ = fs::remove_dir_all(&instance.dir);
            return Err(error);
        }
        Ok(instance)
    }

    /// A rename that only changes case is allowed.
    pub fn rename(&self, _lock: &LibraryLock, from: &str, to: &str) -> Result<Instance, Error> {
        names::check(to).map_err(Error::Name)?;
        let instance = self.instance(from)?;
        if !names::same(&instance.name, to) && self.taken(to)? {
            return Err(Error::InstanceExists(to.to_string()));
        }
        let dir = self.instances_dir().join(to);
        fs::rename(&instance.dir, &dir).map_err(Error::io(&instance.dir))?;
        // Backups follow the instance; there may be none yet.
        let backups = self.backups_dir(&instance.name);
        if backups.exists() {
            fs::rename(&backups, self.backups_dir(to)).map_err(Error::io(&backups))?;
        }
        Ok(Instance {
            name: to.to_string(),
            dir,
            ..instance
        })
    }

    /// Deletes an instance and its backups. `remove_dir_all` removes links
    /// (and Windows junctions) inside the folder without following them, so
    /// linked store entries survive.
    pub fn delete(&self, _lock: &LibraryLock, name: &str) -> Result<Instance, Error> {
        let instance = self.instance(name)?;
        fs::remove_dir_all(&instance.dir).map_err(Error::io(&instance.dir))?;
        let backups = self.backups_dir(&instance.name);
        if backups.exists() {
            fs::remove_dir_all(&backups).map_err(Error::io(&backups))?;
        }
        Ok(instance)
    }
}

/// Whether `path` is `base` or below it, compared after resolving what can be
/// resolved and ignoring case (Windows folders are case-insensitive).
/// Copies `from` into `to`, skipping links: they point at the old place.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let dest = to.join(entry.file_name());
        if kind.is_symlink() || is_junction(&entry.path()) {
            continue;
        }
        if kind.is_dir() {
            copy_tree(&entry.path(), &dest)?;
        } else {
            fs::copy(entry.path(), &dest)?;
        }
    }
    Ok(())
}

/// Windows junctions aren't symlinks to `file_type`, but they are reparse
/// points.
#[cfg(windows)]
fn is_junction(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    fs::symlink_metadata(path).is_ok_and(|m| m.file_attributes() & REPARSE_POINT != 0)
}

#[cfg(not(windows))]
fn is_junction(_: &Path) -> bool {
    false
}

fn is_within(path: &Path, base: &Path) -> bool {
    let resolve = |p: &Path| {
        // The path may not exist yet; resolve its nearest existing ancestor.
        let mut existing = p.to_path_buf();
        let mut rest = Vec::new();
        while !existing.exists() {
            match (
                existing.file_name().map(|n| n.to_os_string()),
                existing.parent(),
            ) {
                (Some(name), Some(parent)) => {
                    rest.push(name);
                    existing = parent.to_path_buf();
                }
                _ => break,
            }
        }
        let mut full = existing.canonicalize().unwrap_or(existing);
        full.extend(rest.iter().rev());
        full.to_string_lossy().to_lowercase()
    };
    let (path, base) = (resolve(path), resolve(base));
    let base = base.trim_end_matches(['/', '\\']);
    path == base || path.starts_with(&format!("{base}{}", std::path::MAIN_SEPARATOR))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ksamods_core::names::NameProblem;

    fn library(name: &str) -> Library {
        let dir = std::env::temp_dir().join(format!("ksamods-lib-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Library::open(dir, None).unwrap()
    }

    #[test]
    fn create_list_rename_delete() {
        let lib = library("crud");
        let lock = lib.lock().unwrap();

        let career = lib.create(&lock, "Career").unwrap();
        assert!(career.dir.join("mods").is_dir());
        lib.create(&lock, "Sandbox").unwrap();
        assert!(matches!(
            lib.create(&lock, "career"),
            Err(Error::InstanceExists(_))
        ));
        assert!(matches!(
            lib.create(&lock, "bad/name"),
            Err(Error::Name(NameProblem::Character('/')))
        ));

        let names = |lib: &Library| {
            lib.instances()
                .unwrap()
                .0
                .into_iter()
                .map(|i| i.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&lib), ["Career", "Sandbox"]);

        assert!(matches!(
            lib.rename(&lock, "career", "Sandbox"),
            Err(Error::InstanceExists(_))
        ));
        lib.rename(&lock, "career", "Career 2").unwrap();
        lib.rename(&lock, "sandbox", "SANDBOX").unwrap();
        assert_eq!(names(&lib), ["Career 2", "SANDBOX"]);

        lib.delete(&lock, "career 2").unwrap();
        assert!(matches!(
            lib.delete(&lock, "Career 2"),
            Err(Error::NoInstance(_))
        ));
        assert_eq!(names(&lib), ["SANDBOX"]);

        drop(lock);
        fs::remove_dir_all(lib.root()).unwrap();
    }

    #[test]
    fn moving_relinks_mods_to_the_new_store() {
        let lib = library("move");
        let lock = lib.lock().unwrap();
        let mut inst = lib.create(&lock, "Career").unwrap();
        let from = mod_store::entry_dir(&lib.store_dir(), "M", "1.0.0", "abcdef123456");
        fs::create_dir_all(&from).unwrap();
        fs::write(from.join("mod.toml"), "x").unwrap();
        let entry = ModEntry {
            version: "1.0.0".into(),
            sha256: "abcdef123456".into(),
            enabled: true,
            pinned: false,
            dependency: false,
            copy: false,
            from_pack: false,
        };
        let change = Change::Add {
            id: "M".into(),
            entry,
            from,
        };
        lib.apply(&lock, &mut inst, &[change], None).unwrap();

        let to = lib.root().with_file_name(format!(
            "{}-moved",
            lib.root().file_name().unwrap().to_string_lossy()
        ));
        let _ = fs::remove_dir_all(&to);
        let old = lib.root().to_path_buf();
        drop(lock);
        let again = Library::open(&old, None).unwrap();
        let lock = again.lock().unwrap();
        assert!(matches!(
            again.move_to(lock, &old.join("inside")),
            Err(Error::BadMoveTarget { .. })
        ));
        let lock = lib.lock().unwrap();
        let (moved, missing) = lib.move_to(lock, &to).unwrap();
        assert!(missing.is_empty());
        assert!(!old.exists());
        let link = moved.root().join("instances/Career/mods/M/mod.toml");
        assert_eq!(fs::read_to_string(link).unwrap(), "x");
        fs::remove_dir_all(moved.root()).unwrap();
    }

    #[test]
    fn duplicate_links_the_same_mods_and_delete_takes_backups() {
        let lib = library("duplicate");
        let lock = lib.lock().unwrap();
        let mut inst = lib.create(&lock, "Career").unwrap();
        let from = mod_store::entry_dir(&lib.store_dir(), "M", "1.0.0", "abcdef123456");
        fs::create_dir_all(&from).unwrap();
        fs::write(from.join("mod.toml"), "x").unwrap();
        let entry = ModEntry {
            version: "1.0.0".into(),
            sha256: "abcdef123456".into(),
            enabled: false,
            pinned: true,
            dependency: false,
            copy: false,
            from_pack: false,
        };
        let change = Change::Add {
            id: "M".into(),
            entry,
            from,
        };
        lib.apply(&lock, &mut inst, &[change], None).unwrap();
        fs::create_dir_all(inst.dir.join("saves/One")).unwrap();
        inst.file.playtime_secs = 600;
        inst.file.save(&inst.dir.join(instance::FILE_NAME)).unwrap();

        let (copy, missing) = lib.duplicate(&lock, "career", "Copy").unwrap();
        assert!(missing.is_empty());
        assert_eq!(copy.file.playtime_secs, 0);
        assert_eq!(copy.file.mods, inst.file.mods);
        assert!(copy.dir.join("saves/One").is_dir());
        let linked = copy.dir.join("mods/M/mod.toml");
        assert_eq!(fs::read_to_string(linked).unwrap(), "x");
        assert!(matches!(
            lib.duplicate(&lock, "Career", "copy"),
            Err(Error::InstanceExists(_))
        ));

        fs::create_dir_all(lib.backups_dir("Copy")).unwrap();
        lib.delete(&lock, "Copy").unwrap();
        assert!(!copy.dir.exists() && !lib.backups_dir("Copy").exists());
        // The store entry the copy linked survives.
        assert!(inst.dir.join("mods/M/mod.toml").is_file());
        fs::remove_dir_all(lib.root()).unwrap();
    }

    #[test]
    fn a_second_lock_fails_fast() {
        let lib = library("lock");
        let first = lib.lock().unwrap();
        assert!(matches!(lib.lock(), Err(Error::Locked { .. })));
        drop(first);
        assert!(lib.lock().is_ok());
        fs::remove_dir_all(lib.root()).unwrap();
    }

    #[test]
    fn broken_instances_are_listed_separately() {
        let lib = library("broken");
        let lock = lib.lock().unwrap();
        let ok = lib.create(&lock, "Fine").unwrap();
        let bad = ok.dir.with_file_name("Bad");
        fs::create_dir_all(&bad).unwrap();
        fs::write(bad.join(instance::FILE_NAME), "format = 9").unwrap();

        let (found, broken) = lib.instances().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(broken[0].name, "Bad");
        assert!(matches!(
            broken[0].error,
            Error::NewerFormat { found: 9, .. }
        ));
        assert!(matches!(
            lib.create(&lock, "bad"),
            Err(Error::InstanceExists(_))
        ));
        drop(lock);
        fs::remove_dir_all(lib.root()).unwrap();
    }

    #[test]
    fn apply_links_replaces_removes_and_rolls_back() {
        let lib = library("apply");
        let lock = lib.lock().unwrap();
        let mut inst = lib.create(&lock, "Play").unwrap();
        let entry = |v: &str| {
            let dir = lib.store_dir().join("Foo").join(v);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("mod.toml"), v).unwrap();
            dir
        };
        let meta = |v: &str| ModEntry {
            version: v.into(),
            sha256: "00".into(),
            enabled: true,
            pinned: false,
            dependency: false,
            copy: false,
            from_pack: false,
        };
        let (v1, v2) = (entry("1"), entry("2"));
        let foo = inst.dir.join("mods/Foo");

        lib.apply(
            &lock,
            &mut inst,
            &[Change::Add {
                id: "Foo".into(),
                entry: meta("1"),
                from: v1.clone(),
            }],
            None,
        )
        .unwrap();
        assert_eq!(fs::read_to_string(foo.join("mod.toml")).unwrap(), "1");
        let manifest = fs::read_to_string(inst.dir.join(manifest::FILE_NAME)).unwrap();
        assert!(manifest.contains("Core") && manifest.contains("Foo"));

        // A failing change later in the list puts the replaced mod back.
        fs::create_dir_all(inst.dir.join("mods/Hand")).unwrap();
        let err = lib.apply(
            &lock,
            &mut inst,
            &[
                Change::Add {
                    id: "Foo".into(),
                    entry: meta("2"),
                    from: v2.clone(),
                },
                Change::Add {
                    id: "Hand".into(),
                    entry: meta("1"),
                    from: v1.clone(),
                },
            ],
            None,
        );
        assert!(matches!(err, Err(Error::Unmanaged { .. })));
        assert_eq!(fs::read_to_string(foo.join("mod.toml")).unwrap(), "1");
        assert_eq!(inst.file.mods["Foo"].version, "1");

        lib.apply(
            &lock,
            &mut inst,
            &[Change::Add {
                id: "Foo".into(),
                entry: meta("2"),
                from: v2.clone(),
            }],
            None,
        )
        .unwrap();
        assert_eq!(fs::read_to_string(foo.join("mod.toml")).unwrap(), "2");
        lib.apply(
            &lock,
            &mut inst,
            &[Change::Remove { id: "foo".into() }],
            None,
        )
        .unwrap();
        assert!(!foo.exists() && v1.join("mod.toml").is_file() && v2.join("mod.toml").is_file());
        assert!(
            InstanceFile::load(&inst.dir.join(instance::FILE_NAME))
                .unwrap()
                .mods
                .is_empty()
        );
        assert!(
            !fs::read_to_string(inst.dir.join(manifest::FILE_NAME))
                .unwrap()
                .contains("Foo")
        );

        drop(lock);
        fs::remove_dir_all(lib.root()).unwrap();
    }

    #[test]
    fn break_out_gives_every_linking_instance_its_own_copy() {
        let lib = library("breakout");
        let lock = lib.lock().unwrap();
        let archive = lib.root().join("a.zip");
        crate::mod_store::tests::zip_file(&archive, &[("Foo/mod.toml", "v1")]);
        let entry = crate::mod_store::entry_dir(&lib.store_dir(), "Foo", "1.0.0", "ab12");
        crate::mod_store::unpack(&archive, "Foo", &entry, "mod.toml").unwrap();
        let meta = ModEntry {
            version: "1.0.0".into(),
            sha256: "ab12".into(),
            enabled: true,
            pinned: false,
            dependency: false,
            copy: false,
            from_pack: false,
        };
        let mut a = lib.create(&lock, "A").unwrap();
        let mut b = lib.create(&lock, "B").unwrap();
        for inst in [&mut a, &mut b] {
            lib.apply(
                &lock,
                inst,
                &[Change::Add {
                    id: "Foo".into(),
                    entry: meta.clone(),
                    from: entry.clone(),
                }],
                None,
            )
            .unwrap();
        }
        // The game, running A, writes into the shared entry.
        fs::write(a.dir.join("mods/Foo/settings.cfg"), "changed").unwrap();
        assert!(crate::mod_store::changed(&entry));

        let mut copied = lib.break_out(&lock, "Foo", "AB12", &entry).unwrap();
        copied.sort();
        assert_eq!(copied, ["A", "B"]);
        assert!(!entry.exists());
        for name in ["A", "B"] {
            let inst = lib.instance(name).unwrap();
            assert!(inst.file.mods["Foo"].copy);
            let dir = inst.dir.join("mods/Foo");
            assert!(!dir.symlink_metadata().unwrap().file_type().is_symlink());
            assert_eq!(
                fs::read_to_string(dir.join("settings.cfg")).unwrap(),
                "changed"
            );
        }
        drop(lock);
        fs::remove_dir_all(lib.root()).unwrap();
    }

    #[test]
    fn imports_the_profile_without_logs_and_caches() {
        let lib = library("import");
        let profile = lib
            .root()
            .with_file_name(format!("ksamods-prof-{}", std::process::id()));
        for (path, body) in [
            ("manifest.toml", "[[mods]]\nid = \"Core\"\nenabled = true\n"),
            ("mods/A/mod.toml", "name = \"A\""),
            ("saves/One/meta.toml", "x"),
            ("Logs/game.log", "x"),
            ("PipelineCache.bin", "x"),
        ] {
            let path = profile.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        let lock = lib.lock().unwrap();
        let inst = lib.import_profile(&lock, "Old", &profile).unwrap();
        for kept in [
            "manifest.toml",
            "mods/A/mod.toml",
            "saves/One/meta.toml",
            "instance.toml",
        ] {
            assert!(inst.dir.join(kept).is_file(), "{kept}");
        }
        assert!(!inst.dir.join("Logs").exists() && !inst.dir.join("PipelineCache.bin").exists());
        assert!(inst.file.mods.is_empty());
        assert!(profile.join("mods/A/mod.toml").is_file());
        drop(lock);
        fs::remove_dir_all(lib.root()).unwrap();
        fs::remove_dir_all(&profile).unwrap();
    }

    #[test]
    fn refuses_a_library_inside_the_shared_profile() {
        let profile = std::env::temp_dir().join(format!("ksamods-profile-{}", std::process::id()));
        fs::create_dir_all(&profile).unwrap();
        assert!(matches!(
            Library::open(profile.join("lib"), Some(&profile)),
            Err(Error::InsideSharedProfile { .. })
        ));
        assert!(matches!(
            Library::open(profile.to_string_lossy().to_uppercase(), Some(&profile)),
            Err(Error::InsideSharedProfile { .. })
        ));
        assert!(Library::open(profile.with_file_name("ksamods-elsewhere"), Some(&profile)).is_ok());
        fs::remove_dir_all(&profile).unwrap();
    }
}

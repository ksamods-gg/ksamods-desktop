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
use crate::instance::{self, Instance, InstanceFile};

pub struct Library {
    root: PathBuf,
}

/// Held while an operation that writes runs; the OS releases it if the
/// process dies, so it never goes stale.
pub struct LibraryLock {
    _file: File,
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

    /// A rename that only changes case is allowed.
    pub fn rename(&self, _lock: &LibraryLock, from: &str, to: &str) -> Result<Instance, Error> {
        names::check(to).map_err(Error::Name)?;
        let instance = self.instance(from)?;
        if !names::same(&instance.name, to) && self.taken(to)? {
            return Err(Error::InstanceExists(to.to_string()));
        }
        let dir = self.instances_dir().join(to);
        fs::rename(&instance.dir, &dir).map_err(Error::io(&instance.dir))?;
        Ok(Instance {
            name: to.to_string(),
            dir,
            ..instance
        })
    }

    /// `remove_dir_all` removes links (and Windows junctions) inside the
    /// folder without following them, so linked store entries survive.
    pub fn delete(&self, _lock: &LibraryLock, name: &str) -> Result<Instance, Error> {
        let instance = self.instance(name)?;
        fs::remove_dir_all(&instance.dir).map_err(Error::io(&instance.dir))?;
        Ok(instance)
    }
}

/// Whether `path` is `base` or below it, compared after resolving what can be
/// resolved and ignoring case (Windows folders are case-insensitive).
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

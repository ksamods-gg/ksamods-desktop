//! The library's instances: list, create, and which one is active.

use std::path::PathBuf;

use ksamods_core::names;
use ksamods_store::instance::Instance;
use ksamods_store::library::{Broken, Library, LibraryLock};
use ksamods_store::screenshots;

use crate::{Error, env};

pub struct Listed {
    pub instances: Vec<Instance>,
    /// Folders that look like instances but can't be read.
    pub broken: Vec<Broken>,
    /// The active instance's name as stored, if it still exists.
    pub active: Option<String>,
}

pub fn list() -> Result<Listed, Error> {
    let (settings, _) = env::load_settings()?;
    let library = env::library(&settings)?;
    let (instances, broken) = library.instances()?;
    let active = settings.active_instance.as_deref().and_then(|a| {
        instances
            .iter()
            .find(|i| names::same(&i.name, a))
            .map(|i| i.name.clone())
    });
    Ok(Listed {
        instances,
        broken,
        active,
    })
}

/// Creates an instance. The first one becomes active; returns whether it did.
pub fn create(name: &str) -> Result<(Instance, bool), Error> {
    made(|library, lock| Ok(library.create(lock, name)?))
}

/// A new instance from the game's own profile (M7); see
/// [`Library::import_profile`](ksamods_store::library::Library::import_profile).
pub fn import_profile(name: &str) -> Result<(Instance, bool), Error> {
    let profile = ksamods_game::shared_profile_dir()
        .filter(|p| p.is_dir())
        .ok_or(Error::NoProfile)?;
    made(|library, lock| Ok(library.import_profile(lock, name, &profile)?))
}

fn made(
    make: impl FnOnce(&Library, &LibraryLock) -> Result<Instance, Error>,
) -> Result<(Instance, bool), Error> {
    let (mut settings, path) = env::load_settings()?;
    let library = env::library(&settings)?;
    let lock = library.lock()?;
    let instance = make(&library, &lock)?;
    let activated = settings.active_instance.is_none();
    if activated {
        settings.active_instance = Some(instance.name.clone());
        settings.save(&path)?;
    }
    Ok((instance, activated))
}

/// Makes `name` the instance commands and the app act on. Returns the name
/// as stored.
pub fn activate(name: &str) -> Result<String, Error> {
    let (mut settings, path) = env::load_settings()?;
    let library = env::library(&settings)?;
    let instance = library.instance(name)?;
    settings.active_instance = Some(instance.name.clone());
    settings.save(&path)?;
    Ok(instance.name)
}

/// A copy of `from` named `to`; see
/// [`Library::duplicate`](ksamods_store::library::Library::duplicate).
/// Returns it and the mods that couldn't be linked.
pub fn duplicate(from: &str, to: &str) -> Result<(Instance, Vec<String>), Error> {
    let (settings, _) = env::load_settings()?;
    let library = env::library(&settings)?;
    let lock = library.lock()?;
    Ok(library.duplicate(&lock, from, to)?)
}

/// The game settings file an instance and the game's profile both keep:
/// graphics, controls and sound.
pub const SETTINGS_FILE: &str = "settings.toml";

/// Copies instance `name`'s settings to the game's own profile, the one
/// place ksamods writes there. The game's old file is kept next to it as
/// `settings.toml.ksamods-backup`. Returns the file written.
pub fn copy_settings_to_game(name: &str) -> Result<std::path::PathBuf, Error> {
    let (settings, _) = env::load_settings()?;
    let instance = env::library(&settings)?.instance(name)?;
    let from = instance.dir.join(SETTINGS_FILE);
    if !from.is_file() {
        return Err(Error::NoSettings(instance.name));
    }
    let profile = ksamods_game::shared_profile_dir()
        .filter(|p| p.is_dir())
        .ok_or(Error::NoProfile)?;
    copy_settings(&from, &profile)
}

fn copy_settings(
    from: &std::path::Path,
    profile: &std::path::Path,
) -> Result<std::path::PathBuf, Error> {
    let io = |path: &std::path::Path| {
        let path = path.to_path_buf();
        move |source| Error::Store(ksamods_store::Error::Io { path, source })
    };
    let to = profile.join(SETTINGS_FILE);
    if to.is_file() {
        let backup = profile.join(format!("{SETTINGS_FILE}.ksamods-backup"));
        std::fs::copy(&to, &backup).map_err(io(&backup))?;
    }
    std::fs::copy(from, &to).map_err(io(&to))?;
    Ok(to)
}

/// How many screenshots a deleted instance had, and where they went.
pub type Kept = (usize, PathBuf);

/// Deletes an instance and its backups. Returns it, and whether it was the
/// active one (then none is).
/// Its screenshots are copied to `<Pictures>/Kitten Space Agency/<name>`
/// first, and the delete stops when that fails; the third value says how
/// many went where, when there were any (M11).
pub fn delete(name: &str) -> Result<(Instance, bool, Option<Kept>), Error> {
    let (mut settings, path) = env::load_settings()?;
    let library = env::library(&settings)?;
    let lock = library.lock()?;
    let shots = screenshots::list(&screenshots::folder(&library.instance(name)?.dir));
    let kept = if shots.is_empty() {
        None
    } else {
        let to = ksamods_store::paths::kept_screenshots_dir()
            .map_err(Error::NoAppDir)?
            .join(name);
        Some((screenshots::copy(&shots, &to)?, to))
    };
    let instance = library.delete(&lock, name)?;
    let was_active = settings
        .active_instance
        .as_deref()
        .is_some_and(|a| names::same(a, &instance.name));
    if was_active {
        settings.active_instance = None;
        settings.save(&path)?;
    }
    Ok((instance, was_active, kept))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_settings_keeps_the_old_file() {
        let dir = std::env::temp_dir().join(format!("ksamods-settings-{}", std::process::id()));
        let (inst, profile) = (dir.join("i"), dir.join("p"));
        std::fs::create_dir_all(&inst).unwrap();
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(inst.join(SETTINGS_FILE), "new").unwrap();
        std::fs::write(profile.join(SETTINGS_FILE), "old").unwrap();
        let to = copy_settings(&inst.join(SETTINGS_FILE), &profile).unwrap();
        assert_eq!(std::fs::read_to_string(to).unwrap(), "new");
        let kept = profile.join("settings.toml.ksamods-backup");
        assert_eq!(std::fs::read_to_string(kept).unwrap(), "old");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

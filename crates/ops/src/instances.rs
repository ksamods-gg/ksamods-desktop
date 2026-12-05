//! The library's instances: list, create, and which one is active.

use ksamods_core::names;
use ksamods_store::instance::Instance;
use ksamods_store::library::{Broken, Library, LibraryLock};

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

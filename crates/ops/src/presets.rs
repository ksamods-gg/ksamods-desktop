//! Game settings presets (M10): save an instance's settings under a name,
//! apply them to another instance.

use std::path::PathBuf;

use ksamods_store::presets;

use crate::mods::target;
use crate::{Error, env, launch};

fn dir() -> Result<PathBuf, Error> {
    let (settings, _) = env::load_settings()?;
    Ok(env::library(&settings)?.presets_dir())
}

pub fn list() -> Result<Vec<String>, Error> {
    Ok(presets::list(&dir()?))
}

/// Saves the instance's (or the active one's) settings as `name`. Returns
/// the instance's name.
pub fn save(instance: Option<&str>, name: &str, replace: bool) -> Result<String, Error> {
    let t = target(instance, true, &|_| {})?;
    if !t.instance.dir.join(presets::SETTINGS_FILE).is_file() {
        return Err(Error::NoSettings(t.instance.name));
    }
    presets::save(&t.library.presets_dir(), name, &t.instance.dir, replace)?;
    Ok(t.instance.name)
}

/// Applies preset `name` to the instance, keeping its old settings as
/// `settings.toml.ksamods-backup`. Refused while the game runs from it,
/// which writes its settings back on exit. Returns the instance's name.
pub fn apply(instance: Option<&str>, name: &str) -> Result<String, Error> {
    let t = target(instance, true, &|_| {})?;
    if launch::running(&t.instance) {
        return Err(Error::Running(t.instance.name));
    }
    presets::apply(&t.library.presets_dir(), name, &t.instance.dir)?;
    Ok(t.instance.name)
}

pub fn delete(name: &str) -> Result<(), Error> {
    Ok(presets::delete(&dir()?, name)?)
}

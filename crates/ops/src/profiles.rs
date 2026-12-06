//! Mod profiles (M15): an instance's mods switched on or off, saved under a
//! name in `instance.toml` and applied later.

use std::collections::BTreeMap;

use ksamods_store::instance;

use crate::mods::{Flag, target};
use crate::{Error, launch};

/// What profile `name` switches: mod id -> enabled.
pub type Profile = BTreeMap<String, bool>;

/// The instance's profiles and its name.
pub fn list(instance: Option<&str>) -> Result<(String, BTreeMap<String, Profile>), Error> {
    let t = target(instance, false, &|_| {})?;
    Ok((t.instance.name, t.instance.file.profiles))
}

/// Saves how the instance's mods are switched now as `name`. Returns the
/// instance's name.
pub fn save(instance: Option<&str>, name: &str, replace: bool) -> Result<String, Error> {
    let mut t = target(instance, true, &|_| {})?;
    let name = name.trim();
    if !replace && t.instance.file.profiles.contains_key(name) {
        return Err(ksamods_store::Error::ProfileExists(name.into()).into());
    }
    let profile = t
        .instance
        .file
        .mods
        .iter()
        .map(|(id, m)| (id.clone(), m.enabled))
        .collect();
    t.instance.file.profiles.insert(name.into(), profile);
    t.instance
        .file
        .save(&t.instance.dir.join(instance::FILE_NAME))?;
    Ok(t.instance.name)
}

/// Switches the mods as profile `name` says; mods it doesn't name (installed
/// since) and mods no longer installed are left alone. Refused while the
/// game runs from the instance, which rewrites `manifest.toml` on exit.
/// Returns the instance's name and how many mods changed.
pub fn apply(instance: Option<&str>, name: &str) -> Result<(String, usize), Error> {
    let mut t = target(instance, true, &|_| {})?;
    if launch::running(&t.instance) {
        return Err(Error::Running(t.instance.name));
    }
    let profile = t
        .instance
        .file
        .profiles
        .get(name.trim())
        .cloned()
        .ok_or_else(|| ksamods_store::Error::NoProfile(name.trim().into()))?;
    let (mut on, mut off) = (Vec::new(), Vec::new());
    for (id, m) in &t.instance.file.mods {
        match profile.get(id) {
            Some(true) if !m.enabled => on.push(id.clone()),
            Some(false) if m.enabled => off.push(id.clone()),
            _ => {}
        }
    }
    let changed = on.len() + off.len();
    if !on.is_empty() {
        t.set_flag(&on, Flag::Enable)?;
    }
    if !off.is_empty() {
        t.set_flag(&off, Flag::Disable)?;
    }
    Ok((t.instance.name, changed))
}

pub fn delete(instance: Option<&str>, name: &str) -> Result<String, Error> {
    let mut t = target(instance, true, &|_| {})?;
    if t.instance.file.profiles.remove(name.trim()).is_none() {
        return Err(ksamods_store::Error::NoProfile(name.trim().into()).into());
    }
    t.instance
        .file
        .save(&t.instance.dir.join(instance::FILE_NAME))?;
    Ok(t.instance.name)
}

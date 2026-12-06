//! An instance's saves and vehicles (M8): list and rename.

pub use ksamods_store::user_data::{Entry, Kind};

use crate::mods::target;
use crate::{Error, launch};

/// The instance's name and its saves or vehicles, by name.
pub fn list(instance: Option<&str>, kind: Kind) -> Result<(String, Vec<Entry>), Error> {
    let t = target(instance, false, &|_| {})?;
    let found = ksamods_store::user_data::list(&t.instance.dir, kind);
    Ok((t.instance.name, found))
}

/// Whether `to` would be accepted as the new name of `from`, without
/// changing anything; the app checks as the player types.
pub fn check_rename(instance: Option<&str>, kind: Kind, from: &str, to: &str) -> Result<(), Error> {
    let t = target(instance, false, &|_| {})?;
    ksamods_store::user_data::check_rename(&t.instance.dir, kind, from, to)?;
    Ok(())
}

/// Renames a save or vehicle: its folder and the name in its `meta.toml`.
/// Refused while the game runs from the instance, which would write the old
/// name back.
pub fn rename(instance: Option<&str>, kind: Kind, from: &str, to: &str) -> Result<Entry, Error> {
    let t = target(instance, true, &|_| {})?;
    if launch::running(&t.instance) {
        return Err(Error::Running(t.instance.name));
    }
    Ok(ksamods_store::user_data::rename(
        &t.instance.dir,
        kind,
        from,
        to,
    )?)
}

/// What the instance's save `name` holds (M16).
pub fn save_details(
    instance: Option<&str>,
    name: &str,
) -> Result<ksamods_game::save::Details, Error> {
    let t = target(instance, false, &|_| {})?;
    details_in(&t.instance.dir, name)
}

fn details_in(
    instance_dir: &std::path::Path,
    name: &str,
) -> Result<ksamods_game::save::Details, Error> {
    let entry = ksamods_store::user_data::find(instance_dir, Kind::Save, name)?;
    details_at(&entry.dir)
}

/// The details of the save in folder `dir`, as listed (the app reads every
/// save of the instance it shows).
pub fn details_at(dir: &std::path::Path) -> Result<ksamods_game::save::Details, Error> {
    let file = dir.join(Kind::Save.file());
    let xml = std::fs::read_to_string(&file).map_err(ksamods_store::Error::io(&file))?;
    ksamods_game::save::read(&xml).map_err(|message| {
        Error::Store(ksamods_store::Error::Invalid {
            path: file,
            message,
        })
    })
}

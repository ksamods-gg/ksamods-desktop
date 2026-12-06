//! An instance's screenshots (M11).

pub use ksamods_store::screenshots::Shot;

use std::path::PathBuf;

use crate::Error;
use crate::mods::target;

/// The instance's name, its screenshots folder (which may not exist yet)
/// and the screenshots in it, newest first.
pub fn list(instance: Option<&str>) -> Result<(String, PathBuf, Vec<Shot>), Error> {
    let t = target(instance, false, &|_| {})?;
    let dir = ksamods_store::screenshots::folder(&t.instance.dir);
    let shots = ksamods_store::screenshots::list(&dir);
    Ok((t.instance.name, dir, shots))
}

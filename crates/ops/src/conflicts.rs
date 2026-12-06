//! The mod conflict report (M14): game data Ids two or more of an
//! instance's enabled mods define or patch.

pub use ksamods_game::conflicts::{Clash, Touch};
use ksamods_store::manifest;

use crate::Error;
use crate::mods::target;

/// The instance's (or the active one's) clashes and its name. Mods load in
/// `manifest.toml` order; enabled mods it doesn't list yet come last.
pub fn find(instance: Option<&str>) -> Result<(String, Vec<Clash>), Error> {
    let t = target(instance, false, &|_| {})?;
    let dir = t.instance.dir.join("mods");
    let listed = manifest::entries(&t.instance.dir.join(manifest::FILE_NAME));
    let mut order: Vec<String> = listed
        .iter()
        .filter(|(_, on)| *on)
        .map(|(id, _)| id.clone())
        .collect();
    for (id, m) in &t.instance.file.mods {
        if m.enabled && !listed.iter().any(|(l, _)| l.eq_ignore_ascii_case(id)) {
            order.push(id.clone());
        }
    }
    let mods: Vec<_> = order
        .into_iter()
        .map(|id| (id.clone(), dir.join(&id)))
        .filter(|(_, folder)| folder.is_dir())
        .collect();
    Ok((t.instance.name, ksamods_game::conflicts::find(&mods)))
}

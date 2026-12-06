//! Adopting mod folders ksamods didn't install (M7): an imported profile's
//! mods, or a folder dropped in by hand. A folder is adopted as the index
//! release whose files it holds unchanged; extra files (settings a mod wrote)
//! are allowed. The folder stays as it is, recorded as a private copy.

use std::fs;
use std::io;
use std::path::Path;

use ksamods_core::model::{ContentType, Index};
use ksamods_core::names;
use ksamods_store::instance::{Instance, ModEntry};
use ksamods_store::manifest;

use crate::mods::{Target, Unpack, fetch_one};
use crate::{Error, OnEvent};

/// What happened to one unmanaged folder.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Adopted {
        version: String,
    },
    /// No mod listing has the folder's name.
    NotListed,
    /// The listing exists, but no release it has matches the folder.
    NoMatch,
}

/// The instance's mod folders that hold a `mod.toml` and aren't in
/// `instance.toml`, by name.
pub fn unmanaged(instance: &Instance) -> Vec<String> {
    mod_folders(&instance.dir.join("mods"))
        .into_iter()
        .filter(|n| !instance.file.mods.keys().any(|k| names::same(k, n)))
        .collect()
}

/// The mod folders in the game's own profile, which an import would bring
/// along; read only.
pub fn in_profile() -> Vec<String> {
    ksamods_game::shared_profile_dir()
        .map(|p| mod_folders(&p.join("mods")))
        .unwrap_or_default()
}

/// The folders in `mods` that hold a `mod.toml`, by name.
fn mod_folders(mods: &Path) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(mods)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("mod.toml").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    found.sort_by_key(|n| n.to_lowercase());
    found
}

/// Tries every unmanaged folder against its listing's releases, newest
/// first, downloading them into the store, and records the ones that match.
pub fn adopt(
    target: &mut Target,
    index: &Index,
    on: OnEvent,
) -> Result<Vec<(String, Outcome)>, Error> {
    let mods = target.instance.dir.join("mods");
    let order = manifest::entries(&target.instance.dir.join(manifest::FILE_NAME));
    let store = target.library.store_dir();
    let agent = ksamods_index::download::agent();
    let mut outcomes = Vec::new();
    for folder in unmanaged(&target.instance) {
        let Some(listing) = index.listing(&folder).filter(|l| {
            l.releases
                .first()
                .is_some_and(|r| r.content_type == ContentType::Mod)
        }) else {
            outcomes.push((folder, Outcome::NotListed));
            continue;
        };
        let mut releases: Vec<_> = listing.releases.iter().collect();
        releases.sort_by_key(|r| std::cmp::Reverse(r.semver()));
        // ponytail: each try is a download, so only the newest few are
        // tried; an older install stays unmanaged. Match on per-file hashes
        // from the index if it ever lists them.
        let had = entries(&store.join(&folder));
        let found = releases.into_iter().take(TRIED).find_map(|release| {
            let (entry, sha256) =
                fetch_one(&store, &agent, &folder, release, Unpack::Mod, on).ok()?;
            let same = holds(&mods.join(&folder), &entry).unwrap_or(false);
            if !same && !had.contains(&entry) {
                // Fetched only to compare; it would just take up space.
                let _ = ksamods_store::mod_store::delete_entry(&entry);
            }
            same.then(|| (release.version.clone(), sha256))
        });
        // Only goes when nothing is left in it.
        let _ = fs::remove_dir(store.join(&folder));
        let Some((version, sha256)) = found else {
            outcomes.push((folder, Outcome::NoMatch));
            continue;
        };
        let enabled = order
            .iter()
            .find(|(id, _)| names::same(id, &folder))
            .is_some_and(|(_, enabled)| *enabled);
        target.instance.file.mods.insert(
            folder.clone(),
            ModEntry {
                version: version.clone(),
                sha256,
                enabled,
                pinned: false,
                dependency: false,
                copy: true,
                from_pack: false,
            },
        );
        outcomes.push((folder, Outcome::Adopted { version }));
    }
    if outcomes
        .iter()
        .any(|(_, o)| matches!(o, Outcome::Adopted { .. }))
    {
        target.save_mods()?;
    }
    Ok(outcomes)
}

/// How many of a listing's newest releases a folder is compared with.
pub const TRIED: usize = 5;

fn entries(dir: &Path) -> Vec<std::path::PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect()
}

/// Whether `folder` has every file of `release` with the same bytes.
fn holds(folder: &Path, release: &Path) -> io::Result<bool> {
    for entry in fs::read_dir(release)? {
        let entry = entry?;
        let theirs = folder.join(entry.file_name());
        let same = if entry.file_type()?.is_dir() {
            theirs.is_dir() && holds(&theirs, &entry.path())?
        } else {
            fs::read(&theirs).is_ok_and(|b| b == fs::read(entry.path()).unwrap_or_default())
        };
        if !same {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::holds;
    use std::fs;

    #[test]
    fn extra_files_are_fine_changed_ones_are_not() {
        let base = std::env::temp_dir().join(format!("ksamods-holds-{}", std::process::id()));
        let (release, folder) = (base.join("r"), base.join("f"));
        for dir in [&release, &folder] {
            fs::create_dir_all(dir.join("bin")).unwrap();
            fs::write(dir.join("mod.toml"), "name = \"A\"").unwrap();
            fs::write(dir.join("bin/a.dll"), "code").unwrap();
        }
        fs::write(folder.join("settings.cfg"), "mine").unwrap();
        assert!(holds(&folder, &release).unwrap());
        fs::write(folder.join("bin/a.dll"), "patched").unwrap();
        assert!(!holds(&folder, &release).unwrap());
        fs::remove_dir_all(folder.join("bin")).unwrap();
        assert!(!holds(&folder, &release).unwrap());
        fs::remove_dir_all(&base).unwrap();
    }
}

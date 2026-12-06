//! Disk usage (M17): what the store, loaders, backups and caches take, and
//! cleaning up what nothing needs.

use std::path::{Path, PathBuf};

use ksamods_store::{mod_store, paths};
use serde::Serialize;

use crate::{Error, env};

#[derive(Debug, Clone, Default, Serialize)]
pub struct Usage {
    /// Bytes in the mod store, and in its releases no instance uses.
    pub store: u64,
    pub store_unused: u64,
    pub unused_releases: usize,
    pub loaders: u64,
    pub backups: u64,
    /// Listing images, vehicle pictures and the index cache.
    pub caches: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Cleaned {
    pub releases: usize,
    pub backups: usize,
    /// Bytes freed in all.
    pub freed: u64,
}

/// Bytes in `path`, not following links (an instance's mods are links into
/// the store).
pub fn size(path: &Path) -> u64 {
    let Ok(meta) = path.symlink_metadata() else {
        return 0;
    };
    if meta.is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| size(&e.path()))
        .sum()
}

/// Store releases (`<store>/<id>/<version>-<sha12>`) no instance's mod
/// points at; none while any instance is unreadable. Folders starting with
/// `.` are work areas, never releases.
fn unused_releases(library: &ksamods_store::library::Library) -> Result<Vec<PathBuf>, Error> {
    let store = library.store_dir();
    let (instances, broken) = library.instances()?;
    // An instance that can't be read may use any release: keep them all.
    if !broken.is_empty() {
        return Ok(Vec::new());
    }
    let used: Vec<String> = instances
        .iter()
        .flat_map(|i| {
            i.file.mods.iter().map(|(id, m)| {
                mod_store::entry_dir(&store, id, &m.version, &m.sha256)
                    .to_string_lossy()
                    .to_lowercase()
            })
        })
        .collect();
    let visible = |p: &PathBuf| {
        p.is_dir()
            && !p
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
    };
    let mut unused = Vec::new();
    for id in std::fs::read_dir(&store).into_iter().flatten().flatten() {
        let id = id.path();
        if !visible(&id) {
            continue;
        }
        for release in std::fs::read_dir(&id).into_iter().flatten().flatten() {
            let release = release.path();
            if visible(&release) && !used.contains(&release.to_string_lossy().to_lowercase()) {
                unused.push(release);
            }
        }
    }
    Ok(unused)
}

fn cache_dirs() -> Vec<PathBuf> {
    paths::app_dir()
        .map(|d| {
            let cache = d.join("cache");
            vec![
                cache.join("images"),
                cache.join("vehicles"),
                cache.join("index"),
            ]
        })
        .unwrap_or_default()
}

pub fn usage() -> Result<Usage, Error> {
    let (settings, _) = env::load_settings()?;
    let library = env::library(&settings)?;
    let unused = unused_releases(&library)?;
    Ok(Usage {
        store: size(&library.store_dir()),
        store_unused: unused.iter().map(|p| size(p)).sum(),
        unused_releases: unused.len(),
        loaders: paths::loaders_dir().map_or(0, |d| size(&d)),
        backups: size(&library.root().join("backups")),
        caches: cache_dirs().iter().map(|d| size(d)).sum(),
    })
}

/// Deletes the store releases no instance uses, the caches, and backups
/// older than the setting allows. Holds the library lock, so it can't race
/// an install that's about to use a release.
pub fn clean() -> Result<Cleaned, Error> {
    let (settings, _) = env::load_settings()?;
    let library = env::library(&settings)?;
    let _lock = library.lock()?;
    let before = usage()?;
    let mut done = Cleaned::default();
    for release in unused_releases(&library)? {
        mod_store::delete_entry(&release)?;
        done.releases += 1;
        // The id's folder goes too once it's empty.
        if let Some(id) = release.parent() {
            let _ = std::fs::remove_dir(id);
        }
    }
    for dir in cache_dirs() {
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(ksamods_store::Error::io(&dir))?;
        }
    }
    done.backups = env::prune_backups()?;
    let after = usage()?;
    let total = |u: &Usage| u.store + u.backups + u.caches;
    done.freed = total(&before).saturating_sub(total(&after));
    Ok(done)
}

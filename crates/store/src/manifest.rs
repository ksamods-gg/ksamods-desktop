//! The game's `manifest.toml` in an instance: which mods load, in order. It
//! belongs to the game, which rewrites it with only `id` and `enabled` per
//! entry (research/ksa-mod-loading.md), so ksamods only sets the entries of
//! the mods it manages and leaves the rest, and their order, alone.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::fsutil::write_atomic;

pub const FILE_NAME: &str = "manifest.toml";

#[derive(Debug, Default, Serialize, Deserialize)]
struct Manifest {
    #[serde(default)]
    mods: Vec<Entry>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    id: String,
    enabled: bool,
}

/// Each entry's id and enabled state, in load order; empty when the file is
/// missing or unreadable.
pub fn entries(path: &Path) -> Vec<(String, bool)> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| toml::from_str::<Manifest>(&text).ok())
        .map(|m| m.mods.into_iter().map(|e| (e.id, e.enabled)).collect())
        .unwrap_or_default()
}

/// Sets `enabled` for each managed mod (appending new ones at the end) and
/// drops the entries in `removed`. A missing file starts from `seed`, the
/// game's `Content/manifest.toml`, so `Core` stays first in the load order;
/// without a game, from `Core` alone, which is what the game ships.
pub fn sync(
    path: &Path,
    seed: Option<&Path>,
    managed: &[(&str, bool)],
    removed: &[&str],
) -> Result<(), Error> {
    let read = |p: &Path| -> Result<Manifest, Error> {
        let text = std::fs::read_to_string(p).map_err(Error::io(p))?;
        toml::from_str(&text).map_err(|e| Error::Invalid {
            path: p.to_path_buf(),
            message: e.to_string(),
        })
    };
    let mut manifest = if path.exists() {
        read(path)?
    } else if let Some(seed) = seed.filter(|s| s.is_file()) {
        read(seed)?
    } else {
        Manifest {
            mods: vec![Entry {
                id: "Core".into(),
                enabled: true,
            }],
        }
    };
    manifest
        .mods
        .retain(|e| !removed.iter().any(|r| r.eq_ignore_ascii_case(&e.id)));
    for (id, enabled) in managed {
        match manifest
            .mods
            .iter_mut()
            .find(|e| e.id.eq_ignore_ascii_case(id))
        {
            Some(entry) => entry.enabled = *enabled,
            None => manifest.mods.push(Entry {
                id: id.to_string(),
                enabled: *enabled,
            }),
        }
    }
    let text = toml::to_string(&manifest).expect("manifest serializes");
    write_atomic(path, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_order_and_foreign_entries() {
        let dir = std::env::temp_dir().join(format!("ksamods-manifest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(FILE_NAME);
        sync(&path, None, &[("A", true), ("B", true)], &[]).unwrap();
        // The game adds its own entry; then ksamods disables A and removes B.
        let text =
            std::fs::read_to_string(&path).unwrap() + "\n[[mods]]\nid = \"Hand\"\nenabled = true\n";
        std::fs::write(&path, text).unwrap();
        sync(&path, None, &[("a", false), ("C", true)], &["B"]).unwrap();
        let m: Manifest = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let got: Vec<_> = m.mods.iter().map(|e| (e.id.as_str(), e.enabled)).collect();
        assert_eq!(
            got,
            [("Core", true), ("A", false), ("Hand", true), ("C", true)]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

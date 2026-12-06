//! `instance.toml`: what ksamods knows about one instance. The game's own
//! `manifest.toml` is rewritten by the game and can't hold this (see
//! research/ksa-mod-loading.md).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::fsutil::write_atomic;

pub const FILE_NAME: &str = "instance.toml";
/// The format this version writes and reads. Older formats get a migration
/// here when the format changes; newer ones are refused.
pub const FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstanceFile {
    pub format: u32,
    /// Unix seconds.
    #[serde(default)]
    pub created_at: u64,
    /// The loader this instance launches through, pinned (M4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loader: Option<LoaderPin>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub launch_args: Vec<String>,
    #[serde(default)]
    pub playtime_secs: u64,
    /// Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_played: Option<u64>,
    /// Set while the game runs from this instance; a marker left behind (the
    /// app closed or crashed mid-game) is settled from the game log later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<Session>,
    /// Installed mods by listing id, which is also the folder name in `mods/`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mods: BTreeMap<String, ModEntry>,
    /// The pack this instance was made from, at the version it follows (M6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack: Option<PackRef>,
    /// Vehicles and saves installed from the index (RFC 0085). Never
    /// updated or removed by ksamods on its own: the player changes them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<SharedEntry>,
    /// Named sets of mods switched on or off (M15): mod id -> enabled.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<String, BTreeMap<String, bool>>,
}

/// One vehicle or save installed from a listing (RFC 0085 install step 6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedEntry {
    /// `vehicle` or `save`.
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
    pub version: String,
    /// The folder it went into, which is also its `name`.
    pub folder: String,
    /// sha256 of each file after any rename, by path in the folder; shows
    /// later whether the player changed it.
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackRef {
    pub id: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModEntry {
    pub version: String,
    /// Of the archive it came from; with the version, names its store entry.
    pub sha256: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Updates leave a pinned mod at its version.
    #[serde(default)]
    pub pinned: bool,
    /// Installed because another mod needed it, not asked for by name.
    #[serde(default)]
    pub dependency: bool,
    /// A private copy instead of a link into the store.
    #[serde(default)]
    pub copy: bool,
    /// Put there by the instance's pack at the version it pins. Changing the
    /// mod by hand clears it: the mod is then the user's, and pack updates
    /// leave it alone (M6).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_pack: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// Unix seconds.
    pub started_at: u64,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoaderPin {
    pub id: String,
    pub version: String,
}

impl InstanceFile {
    pub fn new(created_at: u64) -> Self {
        Self {
            format: FORMAT,
            created_at,
            loader: None,
            launch_args: Vec::new(),
            playtime_secs: 0,
            last_played: None,
            session: None,
            mods: BTreeMap::new(),
            pack: None,
            shared: Vec::new(),
            profiles: BTreeMap::new(),
        }
    }

    pub fn load(path: &Path) -> Result<InstanceFile, Error> {
        let text = std::fs::read_to_string(path).map_err(Error::io(path))?;
        Self::parse(&text, path)
    }

    /// `path` only names the file in errors.
    pub fn parse(text: &str, path: &Path) -> Result<InstanceFile, Error> {
        let invalid = |e: toml::de::Error| Error::Invalid {
            path: path.to_path_buf(),
            message: e.to_string(),
        };

        // Read the format alone first, so a newer file is refused with a clear
        // reason rather than failing on a field this version doesn't know.
        #[derive(Deserialize)]
        struct Header {
            format: u32,
        }
        let header: Header = toml::from_str(text).map_err(invalid)?;
        if header.format > FORMAT {
            return Err(Error::NewerFormat {
                path: path.to_path_buf(),
                found: header.format,
                supported: FORMAT,
            });
        }
        toml::from_str(text).map_err(invalid)
    }

    pub fn save(&self, path: &Path) -> Result<(), Error> {
        let text = toml::to_string_pretty(self).expect("instance file serializes");
        write_atomic(path, text.as_bytes())
    }
}

/// An instance folder: its root is what the loader gets as the game's
/// Documents profile (RFC 0049), so it holds `mods/`, saves and settings.
#[derive(Debug, Clone)]
pub struct Instance {
    pub name: String,
    pub dir: PathBuf,
    pub file: InstanceFile,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ksamods-instfile-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join(FILE_NAME)
    }

    #[test]
    fn round_trips() {
        let path = temp("rt");
        let mut file = InstanceFile::new(1_700_000_000);
        file.loader = Some(LoaderPin {
            id: "StarMap".into(),
            version: "0.5.4".into(),
        });
        file.mods.insert(
            "Oxidizer.StarMap".into(),
            ModEntry {
                version: "1.0.0".into(),
                sha256: "ab".into(),
                enabled: false,
                pinned: true,
                dependency: false,
                copy: false,
                from_pack: true,
            },
        );
        file.pack = Some(PackRef {
            id: "P".into(),
            version: "1.0.0".into(),
        });
        file.save(&path).unwrap();
        assert_eq!(InstanceFile::load(&path).unwrap(), file);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn refuses_a_newer_format_even_with_unknown_fields() {
        let path = temp("newer");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "format = 2\n[mods.weird]\nshape = true\n").unwrap();
        assert!(matches!(
            InstanceFile::load(&path),
            Err(Error::NewerFormat {
                found: 2,
                supported: 1,
                ..
            })
        ));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}

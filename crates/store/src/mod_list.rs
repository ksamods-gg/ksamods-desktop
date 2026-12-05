//! An exported mod list (M6): which mods an instance has, at which versions,
//! so another library can build the same set. Only ids, versions and the two
//! flags; mods come back from the index, not from the file.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::fsutil::write_atomic;
use crate::instance::{Instance, InstanceFile};

const FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModList {
    pub format: u32,
    #[serde(default)]
    pub mods: Vec<ListedMod>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListedMod {
    pub id: String,
    pub version: String,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

impl ModList {
    pub fn of(instance: &Instance) -> ModList {
        Self::of_file(&instance.file)
    }

    pub fn of_file(file: &InstanceFile) -> ModList {
        ModList {
            format: FORMAT,
            mods: file
                .mods
                .iter()
                .map(|(id, m)| ListedMod {
                    id: id.clone(),
                    version: m.version.clone(),
                    enabled: m.enabled,
                    pinned: m.pinned,
                })
                .collect(),
        }
    }

    pub fn load(path: &Path) -> Result<ModList, Error> {
        let text = std::fs::read_to_string(path).map_err(Error::io(path))?;
        let list: ModList = toml::from_str(&text).map_err(|e| Error::Invalid {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
        if list.format > FORMAT {
            return Err(Error::NewerFormat {
                path: path.to_path_buf(),
                found: list.format,
                supported: FORMAT,
            });
        }
        Ok(list)
    }

    pub fn save(&self, path: &Path) -> Result<(), Error> {
        let text = toml::to_string_pretty(self).expect("mod list serializes");
        write_atomic(path, text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_leaves_defaults_out() {
        let dir = std::env::temp_dir().join(format!("ksamods-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("list.toml");
        let list = ModList {
            format: FORMAT,
            mods: vec![
                ListedMod {
                    id: "A".into(),
                    version: "1.0.0".into(),
                    enabled: true,
                    pinned: false,
                },
                ListedMod {
                    id: "B".into(),
                    version: "2.0.0".into(),
                    enabled: false,
                    pinned: true,
                },
            ],
        };
        list.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("enabled").count(), 1, "{text}");
        assert_eq!(ModList::load(&path).unwrap(), list);
        std::fs::write(&path, "format = 2\n").unwrap();
        assert!(matches!(
            ModList::load(&path),
            Err(Error::NewerFormat { found: 2, .. })
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

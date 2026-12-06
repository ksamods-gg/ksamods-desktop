//! Game settings presets (M10): named copies of an instance's
//! `settings.toml` (graphics, controls, sound), kept in `<library>/presets/`
//! as `<name>.toml` and applied to any instance.

use std::fs;
use std::path::{Path, PathBuf};

use ksamods_core::names;

use crate::Error;
use crate::fsutil::write_atomic;

/// The game's settings file in an instance (or the game's own profile).
pub const SETTINGS_FILE: &str = "settings.toml";
/// What [`apply`] keeps of the file it replaces.
pub const BACKUP_FILE: &str = "settings.toml.ksamods-backup";

/// The presets by name.
pub fn list(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".toml").map(str::to_string)
        })
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

/// The preset's file, found without case.
fn find(dir: &Path, name: &str) -> Result<PathBuf, Error> {
    list(dir)
        .into_iter()
        .find(|n| names::same(n, name))
        .map(|n| dir.join(format!("{n}.toml")))
        .ok_or_else(|| Error::NoPreset(name.to_string()))
}

/// Saves `instance_dir`'s settings as preset `name`; an existing one with
/// that name is replaced only when `replace`.
pub fn save(dir: &Path, name: &str, instance_dir: &Path, replace: bool) -> Result<PathBuf, Error> {
    names::check(name).map_err(Error::Name)?;
    let from = instance_dir.join(SETTINGS_FILE);
    let bytes = fs::read(&from).map_err(Error::io(&from))?;
    let to = match find(dir, name) {
        Ok(_) if !replace => return Err(Error::PresetExists(name.to_string())),
        Ok(existing) => existing,
        Err(_) => dir.join(format!("{name}.toml")),
    };
    fs::create_dir_all(dir).map_err(Error::io(dir))?;
    write_atomic(&to, &bytes)?;
    Ok(to)
}

/// Writes preset `name` as `instance_dir`'s settings, keeping the old file
/// as [`BACKUP_FILE`].
pub fn apply(dir: &Path, name: &str, instance_dir: &Path) -> Result<PathBuf, Error> {
    let from = find(dir, name)?;
    let bytes = fs::read(&from).map_err(Error::io(&from))?;
    let to = instance_dir.join(SETTINGS_FILE);
    if to.is_file() {
        let backup = instance_dir.join(BACKUP_FILE);
        fs::copy(&to, &backup).map_err(Error::io(&backup))?;
    }
    write_atomic(&to, &bytes)?;
    Ok(to)
}

pub fn delete(dir: &Path, name: &str) -> Result<(), Error> {
    let file = find(dir, name)?;
    fs::remove_file(&file).map_err(Error::io(&file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_apply_and_delete() {
        let root = std::env::temp_dir().join(format!("ksamods-presets-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (dir, a, b) = (root.join("presets"), root.join("a"), root.join("b"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join(SETTINGS_FILE), "vsync = true\n").unwrap();
        fs::write(b.join(SETTINGS_FILE), "vsync = false\n").unwrap();

        save(&dir, "Low", &a, false).unwrap();
        assert!(matches!(
            save(&dir, "low", &b, false),
            Err(Error::PresetExists(_))
        ));
        assert_eq!(list(&dir), ["Low"]);

        apply(&dir, "LOW", &b).unwrap();
        assert_eq!(
            fs::read_to_string(b.join(SETTINGS_FILE)).unwrap(),
            "vsync = true\n"
        );
        assert_eq!(
            fs::read_to_string(b.join(BACKUP_FILE)).unwrap(),
            "vsync = false\n"
        );

        // Replacing keeps the preset's own spelling.
        save(&dir, "low", &b, true).unwrap();
        assert_eq!(list(&dir), ["Low"]);
        delete(&dir, "low").unwrap();
        assert!(list(&dir).is_empty());
        assert!(matches!(apply(&dir, "Low", &b), Err(Error::NoPreset(_))));
        fs::remove_dir_all(&root).unwrap();
    }
}

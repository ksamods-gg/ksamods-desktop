//! An instance's saves and vehicles (M8). Each is a folder with a
//! `meta.toml` and one XML file. The `name` in `meta.toml` is what the game
//! goes by; the folder only has to match it (research/vehicles-and-saves.md).

use std::fs;
use std::path::{Path, PathBuf};

use ksamods_core::names;

use crate::Error;
use crate::fsutil::write_atomic;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Save,
    Vehicle,
}

impl Kind {
    /// The folder under the instance as the game creates it; on disk the
    /// case may differ (see [`dir`]).
    fn folder(self) -> &'static str {
        match self {
            Kind::Save => "saves",
            Kind::Vehicle => "Vehicles",
        }
    }

    /// The XML file the game needs to list the folder at all.
    pub fn file(self) -> &'static str {
        match self {
            Kind::Save => "universe.xml",
            Kind::Vehicle => "vehicle.xml",
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Entry {
    /// From `meta.toml`; the game's name for it.
    pub name: String,
    pub dir: PathBuf,
    /// The game build that last wrote it, without the leading `v`.
    pub game_version: Option<String>,
    /// As written, e.g. `2026-09-15T09:30:25.8501341`.
    pub updated: Option<String>,
}

/// The kind's folder in `root`, in whatever case it has on disk (the game
/// writes `Vehicles`, older builds and Windows may have `vehicles`).
pub fn dir(root: &Path, kind: Kind) -> PathBuf {
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .find(|e| {
            e.path().is_dir()
                && e.file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(kind.folder())
        })
        .map_or_else(|| root.join(kind.folder()), |e| e.path())
}

/// Every folder the game would list, by name; a folder without its
/// `meta.toml` or XML file is left out, as the game leaves it out.
pub fn list(root: &Path, kind: Kind) -> Vec<Entry> {
    let mut found: Vec<Entry> = fs::read_dir(dir(root, kind))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join(kind.file()).is_file())
        .filter_map(|e| read(&e.path()))
        .collect();
    found.sort_by_key(|e| e.name.to_lowercase());
    found
}

fn read(dir: &Path) -> Option<Entry> {
    let text = fs::read_to_string(dir.join("meta.toml")).ok()?;
    let meta: toml::Table = text.parse().ok()?;
    let name = meta.get("name")?.as_str()?.to_string();
    let field = |key: &str| {
        meta.get(key).map(|v| match v {
            toml::Value::String(s) => s.clone(),
            other => other.to_string(),
        })
    };
    Some(Entry {
        name,
        dir: dir.to_path_buf(),
        game_version: field("version").map(|v| v.trim_start_matches('v').to_string()),
        updated: field("updated"),
    })
}

/// The entry the game calls `name`, compared without case.
pub fn find(root: &Path, kind: Kind, name: &str) -> Result<Entry, Error> {
    list(root, kind)
        .into_iter()
        .find(|e| names::same(&e.name, name))
        .ok_or_else(|| Error::NoUserData {
            save: kind == Kind::Save,
            name: name.to_string(),
        })
}

/// Checks `to` as a new name for `from` without changing anything: the
/// name rule, and that no other save or vehicle of the kind has it.
pub fn check_rename(root: &Path, kind: Kind, from: &str, to: &str) -> Result<Entry, Error> {
    let entry = find(root, kind, from)?;
    names::check_user_data(to).map_err(Error::Name)?;
    let taken = list(root, kind)
        .iter()
        .filter(|e| e.dir != entry.dir)
        .any(|e| names::same(&e.name, to))
        || (!names::same(
            &entry.dir.file_name().unwrap_or_default().to_string_lossy(),
            to,
        ) && dir(root, kind).join(to).exists());
    if taken {
        return Err(Error::UserDataExists(to.to_string()));
    }
    Ok(entry)
}

/// Renames the folder and the `name` in its `meta.toml` together, so the
/// game sees one entry under the new name. Never renames anything else.
/// Returns the entry as it is now.
pub fn rename(root: &Path, kind: Kind, from: &str, to: &str) -> Result<Entry, Error> {
    let entry = check_rename(root, kind, from, to)?;
    let meta_path = entry.dir.join("meta.toml");
    let text = fs::read_to_string(&meta_path).map_err(Error::io(&meta_path))?;
    let renamed = set_name(&text, to).ok_or_else(|| Error::Invalid {
        path: meta_path.clone(),
        message: "no name line".into(),
    })?;
    let new_dir = entry.dir.with_file_name(to);
    let moved = new_dir != entry.dir;
    if moved {
        fs::rename(&entry.dir, &new_dir).map_err(Error::io(&new_dir))?;
    }
    if let Err(e) = write_atomic(&new_dir.join("meta.toml"), renamed.as_bytes()) {
        // Put the folder back, so the name and the folder still match.
        if moved {
            let _ = fs::rename(&new_dir, &entry.dir);
        }
        return Err(e);
    }
    Ok(Entry {
        name: to.to_string(),
        dir: new_dir,
        ..entry
    })
}

/// Whether `name` is in use: a folder of that name, or a `meta.toml` with
/// that `name`, both without case (RFC 0085 install step 4).
pub fn taken(root: &Path, kind: Kind, name: &str) -> bool {
    let folder = dir(root, kind);
    fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| names::same(&e.file_name().to_string_lossy(), name))
        || list(root, kind).iter().any(|e| names::same(&e.name, name))
}

/// Moves an unpacked folder (`staged`, outside `Vehicles` and `saves`) into
/// place as `name`, writing `name` into its `meta.toml` when it differs.
/// Checks the name rule, that the name is free, and that the folder has its
/// `meta.toml` with a `name` and its XML file, so the game lists it.
pub fn place(staged: &Path, root: &Path, kind: Kind, name: &str) -> Result<Entry, Error> {
    names::check_user_data(name).map_err(Error::Name)?;
    if taken(root, kind, name) {
        return Err(Error::UserDataExists(name.to_string()));
    }
    let invalid = |message: &str| Error::Invalid {
        path: staged.to_path_buf(),
        message: message.into(),
    };
    if !staged.join(kind.file()).is_file() {
        return Err(invalid(&format!("no {}", kind.file())));
    }
    let entry = read(staged).ok_or_else(|| invalid("no meta.toml with a name"))?;
    if entry.name != name {
        let meta = staged.join("meta.toml");
        let text = fs::read_to_string(&meta).map_err(Error::io(&meta))?;
        let renamed = set_name(&text, name).ok_or_else(|| invalid("no name line"))?;
        write_atomic(&meta, renamed.as_bytes())?;
    }
    let parent = dir(root, kind);
    fs::create_dir_all(&parent).map_err(Error::io(&parent))?;
    let dest = parent.join(name);
    fs::rename(staged, &dest).map_err(Error::io(&dest))?;
    Ok(Entry {
        name: name.to_string(),
        dir: dest,
        ..entry
    })
}

/// Zips `entry` into `dest` with one top-level folder named after its
/// `name`, as a share host takes it (RFC 0085 sharing step 7).
pub fn zip(entry: &Entry, dest: &Path) -> Result<(), Error> {
    let write = || -> std::io::Result<()> {
        let mut zip = zip::ZipWriter::new(fs::File::create(dest)?);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        crate::backup::add_dir(&mut zip, &entry.dir, &entry.name, options)?;
        zip.finish()?;
        Ok(())
    };
    write().map_err(Error::io(dest))
}

/// `text` with its top-level `name = "…"` line replaced, every other line
/// kept as written (the game's dates have 7 fractional digits, which a TOML
/// round trip may not keep). The names [`names::check_user_data`] allows
/// need no escaping.
fn set_name(text: &str, name: &str) -> Option<String> {
    let mut done = false;
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let key = line.split('=').next().unwrap_or("").trim();
            if !done && key == "name" && line.contains('=') {
                done = true;
                format!("name = \"{name}\"")
            } else {
                line.to_string()
            }
        })
        .collect();
    let ending = if text.ends_with('\n') { "\n" } else { "" };
    done.then(|| lines.join("\n") + ending)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(root: &Path, folder: &str, name: &str, file: &str) {
        let dir = root.join(folder);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("meta.toml"),
            format!(
                "name = \"{name}\"\ncreated = 2026-09-15T09:30:25.8301416\nupdated = 2026-09-15T09:30:25.8501341\nversion = \"v2026.9.10.5438\"\nsystems = [ \"Sol\", ]\n"
            ),
        )
        .unwrap();
        fs::write(dir.join(file), "<x/>").unwrap();
    }

    fn root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("ksamods-ud-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn rename_moves_the_folder_and_the_name_and_keeps_the_rest() {
        let root = root("rename");
        make(&root, "saves/Old Save", "Old Save", "universe.xml");
        make(&root, "saves/Other", "Other", "universe.xml");
        fs::write(root.join("saves/Old Save/KittenChecklists.json"), "{}").unwrap();

        let e = rename(&root, Kind::Save, "old save", "New Save").unwrap();
        assert_eq!(e.dir, root.join("saves/New Save"));
        let text = fs::read_to_string(e.dir.join("meta.toml")).unwrap();
        assert!(text.starts_with("name = \"New Save\"\n"));
        assert!(text.contains("updated = 2026-09-15T09:30:25.8501341"));
        assert!(e.dir.join("KittenChecklists.json").is_file());
        assert!(!root.join("saves/Old Save").exists());
        assert_eq!(e.game_version.as_deref(), Some("2026.9.10.5438"));

        // Taken (any case), and the game's rule, both refuse and change nothing.
        assert!(matches!(
            rename(&root, Kind::Save, "New Save", "OTHER"),
            Err(Error::UserDataExists(_))
        ));
        assert!(matches!(
            rename(&root, Kind::Save, "New Save", "a.b"),
            Err(Error::Name(_))
        ));
        assert!(matches!(
            rename(&root, Kind::Save, "Gone", "x"),
            Err(Error::NoUserData { .. })
        ));
        // Only the case changes: allowed.
        let e = rename(&root, Kind::Save, "New Save", "new save").unwrap();
        assert_eq!(e.name, "new save");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn place_moves_a_staged_folder_in_and_refuses_a_taken_name() {
        let root = root("place");
        make(&root, "stage/Rover", "Rover", "vehicle.xml");
        make(&root, "Vehicles/rover", "rover", "vehicle.xml");
        let staged = root.join("stage/Rover");
        assert!(matches!(
            place(&staged, &root, Kind::Vehicle, "Rover"),
            Err(Error::UserDataExists(_))
        ));
        let e = place(&staged, &root, Kind::Vehicle, "Rover Two").unwrap();
        assert_eq!(e.dir, root.join("Vehicles/Rover Two"));
        assert!(!staged.exists());
        assert_eq!(find(&root, Kind::Vehicle, "rover two").unwrap().dir, e.dir);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn vehicles_are_found_in_either_case_and_need_their_xml() {
        let root = root("list");
        make(&root, "vehicles/Rover", "Rover", "vehicle.xml");
        make(&root, "vehicles/Half", "Half", "nothing.xml");
        let found = list(&root, Kind::Vehicle);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Rover");
        assert!(list(&root, Kind::Save).is_empty());
        fs::remove_dir_all(&root).unwrap();
    }
}

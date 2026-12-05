//! The shared mod store (`<library>/store/<id>/<version>-<sha12>/`) and how
//! an instance gets a mod from it: a link, or a private copy when linking
//! fails (Borea's `DirectoryLinker` behaviour, PLAN.md Data layout).

use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::Error;

/// The store folder for one release archive. The version and a short hash
/// both go in the name: the same version re-uploaded with other bytes gets
/// its own entry.
pub fn entry_dir(store: &Path, id: &str, version: &str, sha256: &str) -> PathBuf {
    let sha12: String = sha256.to_lowercase().chars().take(12).collect();
    store.join(id).join(format!("{version}-{sha12}"))
}

/// Unpacks the `root` folder of a zip archive (the whole archive when `root`
/// is empty) into `dest`, which must not exist yet, and records its
/// snapshot. `required` is a file that must be in it (`mod.toml` for a mod,
/// the launch file for a loader, RFC 0035 rule 3). Works in a hidden folder
/// beside `dest` and renames it into place, so `dest` is complete or absent.
pub fn unpack(archive: &Path, root: &str, dest: &Path, required: &str) -> Result<(), Error> {
    let invalid = |message: String| Error::Invalid {
        path: archive.to_path_buf(),
        message,
    };
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let staging = dest.with_file_name(format!(".new-{name}"));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(Error::io(&staging))?;

    let result = (|| {
        let file = File::open(archive).map_err(Error::io(archive))?;
        let mut zip = zip::ZipArchive::new(file).map_err(|e| invalid(e.to_string()))?;
        let root: PathBuf = Path::new(root)
            .components()
            .filter(|c| matches!(c, Component::Normal(_)))
            .collect();
        let mut found = false;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| invalid(e.to_string()))?;
            // `enclosed_name` drops entries that would land outside the
            // target (`..`, absolute paths): a hostile archive can't escape.
            let Some(path) = entry.enclosed_name() else {
                continue;
            };
            let Ok(rest) = path.strip_prefix(&root) else {
                continue;
            };
            found = true;
            let out = staging.join(rest);
            if entry.is_dir() {
                fs::create_dir_all(&out).map_err(Error::io(&out))?;
                continue;
            }
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent).map_err(Error::io(parent))?;
            }
            let mut file = File::create(&out).map_err(Error::io(&out))?;
            io::copy(&mut entry, &mut file)
                .map_err(|e| invalid(format!("{}: {e}", path.display())))?;
        }
        if !found {
            return Err(invalid(format!("it has no folder \"{}\"", root.display())));
        }
        if !staging.join(required).is_file() {
            return Err(invalid(format!(
                "\"{}\" in it has no {required}",
                root.display()
            )));
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(Error::io(parent))?;
        }
        fs::rename(&staging, dest).map_err(Error::io(dest))?;
        let snap = snapshot_file(dest);
        crate::fsutil::write_atomic(&snap, snapshot(dest).map_err(Error::io(dest))?.as_bytes())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

/// Beside the entry, not in it: the entry is what the game sees as the mod.
fn snapshot_file(entry: &Path) -> PathBuf {
    let mut name = entry.file_name().unwrap_or_default().to_os_string();
    name.push(".snapshot");
    entry.with_file_name(name)
}

/// One line per file: size, modified time and path. Enough to see that the
/// game or a mod wrote into a store entry.
fn snapshot(dir: &Path) -> io::Result<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            if meta.is_dir() {
                walk(base, &entry.path(), out)?;
            } else {
                let modified = meta
                    .modified()?
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos();
                let rel = entry
                    .path()
                    .strip_prefix(base)
                    .unwrap_or(&entry.path())
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push(format!("{}\t{modified}\t{rel}", meta.len()));
            }
        }
        Ok(())
    }
    let mut lines = Vec::new();
    walk(dir, dir, &mut lines)?;
    lines.sort();
    Ok(lines.join("\n"))
}

/// Whether a store entry differs from the snapshot taken when it was
/// unpacked. An entry without a snapshot (made before snapshots existed)
/// counts as unchanged.
pub fn changed(entry: &Path) -> bool {
    match fs::read_to_string(snapshot_file(entry)) {
        Ok(snap) => snapshot(entry).map_or(true, |now| now != snap),
        Err(_) => false,
    }
}

/// Deletes a store entry and its snapshot.
pub fn delete_entry(entry: &Path) -> Result<(), Error> {
    let _ = fs::remove_file(snapshot_file(entry));
    fs::remove_dir_all(entry).map_err(Error::io(entry))
}

/// Makes `link` point at the store folder `target`: a junction on Windows
/// (needs no admin or Developer Mode), a symlink elsewhere.
pub fn link_dir(target: &Path, link: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // ponytail: std can't make junctions without unsafe code, so this asks
        // cmd's built-in `mklink`. Paths are quoted, which keeps `&` and `^`
        // literal; a path with `%NAME%` in it could still expand. The caller
        // falls back to a copy on any failure.
        let output = std::process::Command::new("cmd")
            .raw_arg(format!(
                "/D /C mklink /J \"{}\" \"{}\"",
                link.display(),
                target.display()
            ))
            // No console window from the windowed app.
            .creation_flags(0x0800_0000)
            .output()?;
        if !output.status.success() || !link.is_dir() {
            let _ = fs::remove_dir(link);
            return Err(io::Error::other(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
}

/// A private copy, for when a link can't be made. Follows links, so a linked
/// folder is copied as a folder.
pub fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &dest)?;
        } else {
            fs::copy(entry.path(), &dest)?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    /// A zip with the given (path, contents) entries.
    pub(crate) fn zip_file(path: &Path, entries: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, body) in entries {
            zip.start_file(
                *name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ksamods-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn unpacks_only_the_root_and_never_outside_it() {
        let dir = temp("unpack");
        let archive = dir.join("a.zip");
        zip_file(
            &archive,
            &[
                ("Foo/mod.toml", "name = 'Foo'"),
                ("Foo/Data/a.xml", "<a/>"),
                ("README.md", "x"),
                ("Foo/../../evil.txt", "x"),
            ],
        );
        let dest = entry_dir(&dir.join("store"), "Foo", "1.0.0", "ABCDEF0123456789");
        assert!(dest.ends_with("Foo/1.0.0-abcdef012345"));
        unpack(&archive, "Foo", &dest, "mod.toml").unwrap();
        assert!(dest.join("mod.toml").is_file() && dest.join("Data/a.xml").is_file());
        assert!(!changed(&dest));
        fs::write(dest.join("Data/new.cfg"), "x").unwrap();
        assert!(changed(&dest));
        // The whole archive, for a loader whose root is the archive root.
        let whole = dir.join("loader");
        unpack(&archive, "", &whole, "README.md").unwrap();
        assert!(whole.join("Foo/mod.toml").is_file());
        assert!(!dest.join("README.md").exists() && !dir.join("evil.txt").exists());

        let wrong = dir.join("store/Foo/2");
        assert!(matches!(
            unpack(&archive, "Bar", &wrong, "mod.toml"),
            Err(Error::Invalid { .. })
        ));
        assert!(!wrong.exists() && !wrong.with_file_name(".new-2").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn links_and_deleting_the_link_keeps_the_target() {
        let dir = temp("link");
        let target = dir.join("store entry");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("mod.toml"), "x").unwrap();
        let link = dir.join("Tom & Jerry").join("Foo");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        link_dir(&target, &link).unwrap();
        assert_eq!(fs::read_to_string(link.join("mod.toml")).unwrap(), "x");
        fs::remove_dir_all(&link).unwrap();
        assert!(
            target.join("mod.toml").is_file(),
            "deleting the link must not follow it"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}

//! Backups of an instance (M8): its saves, vehicles, `instance.toml` and the
//! game's `manifest.toml`, zipped into `<library>/backups/<instance>/`. Mods
//! aren't in them: they come back from the store or the index.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use zip::write::SimpleFileOptions;

use crate::Error;
use crate::instance::{self, InstanceFile};
use crate::{manifest, user_data};

/// The folders a backup holds whole.
const FOLDERS: [&str; 2] = ["saves", "vehicles"];
/// The instance's folder for one of [`FOLDERS`] in the case it has on disk
/// (the game writes `Vehicles`); backups always name it in lower case.
fn on_disk(instance_dir: &Path, folder: &str) -> PathBuf {
    let kind = if folder == "saves" {
        user_data::Kind::Save
    } else {
        user_data::Kind::Vehicle
    };
    user_data::dir(instance_dir, kind)
}

/// How many days backups are kept when settings don't say.
pub const MAX_DAYS: u32 = 30;

#[derive(Debug, Clone, PartialEq)]
pub struct Backup {
    /// The file name, which is how commands name a backup.
    pub name: String,
    pub path: PathBuf,
    /// Unix seconds.
    pub created_at: u64,
    /// What it was made before: `update`, `remove`, `loader`, `manual`…
    pub reason: String,
    pub size: u64,
}

/// Zips the instance in `instance_dir` into `dir` as
/// `<unix seconds>-<reason>.zip`, then [`prune`]s with `max_days`.
pub fn create(
    dir: &Path,
    instance_dir: &Path,
    reason: &str,
    max_days: u32,
) -> Result<Backup, Error> {
    fs::create_dir_all(dir).map_err(Error::io(dir))?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    // Always later than every existing backup, so newest-first order (and
    // what gets trimmed) never depends on how the folder lists ties.
    let newest = list(dir)?.first().map_or(0, |b| b.created_at + 1);
    let created_at = now.max(newest);
    let path = dir.join(format!("{created_at}-{reason}.zip"));
    let tmp = path.with_extension("zip.tmp");
    let written = write_zip(&tmp, instance_dir).and_then(|()| fs::rename(&tmp, &path));
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(Error::Io { path, source: e });
    }
    prune(dir, max_days)?;
    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    Ok(Backup {
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into(),
        path,
        created_at,
        reason: reason.into(),
        size,
    })
}

/// Deletes backups older than `max_days` (0 keeps them all), but never the
/// newest one. Returns how many went.
pub fn prune(dir: &Path, max_days: u32) -> Result<usize, Error> {
    if max_days == 0 {
        return Ok(0);
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let cutoff = now.saturating_sub(u64::from(max_days) * 24 * 60 * 60);
    let mut gone = 0;
    for old in list(dir)?
        .into_iter()
        .skip(1)
        .filter(|b| b.created_at < cutoff)
    {
        if fs::remove_file(&old.path).is_ok() {
            gone += 1;
        }
    }
    Ok(gone)
}

fn write_zip(path: &Path, instance_dir: &Path) -> io::Result<()> {
    let mut zip = zip::ZipWriter::new(File::create(path)?);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for name in [instance::FILE_NAME, manifest::FILE_NAME] {
        let file = instance_dir.join(name);
        if file.is_file() {
            zip.start_file(name, options)?;
            zip.write_all(&fs::read(file)?)?;
        }
    }
    for folder in FOLDERS {
        let dir = on_disk(instance_dir, folder);
        if dir.is_dir() {
            add_dir(&mut zip, &dir, folder, options)?;
        }
    }
    zip.finish()?;
    Ok(())
}

/// Adds `dir` and everything in it to `zip` as `name/...`.
pub(crate) fn add_dir(
    zip: &mut zip::ZipWriter<File>,
    dir: &Path,
    name: &str,
    o: SimpleFileOptions,
) -> io::Result<()> {
    zip.add_directory(format!("{name}/"), o)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let child = format!("{name}/{}", entry.file_name().to_string_lossy());
        if entry.path().is_dir() {
            add_dir(zip, &entry.path(), &child, o)?;
        } else {
            zip.start_file(child, o)?;
            io::copy(&mut File::open(entry.path())?, zip)?;
        }
    }
    Ok(())
}

/// Newest first. Files that aren't backups are left out.
pub fn list(dir: &Path) -> Result<Vec<Backup>, Error> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(Error::Io {
                path: dir.into(),
                source,
            });
        }
    };
    let mut found: Vec<Backup> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let (secs, reason) = name.strip_suffix(".zip")?.split_once('-')?;
            Some(Backup {
                created_at: secs.parse().ok()?,
                reason: reason.into(),
                size: e.metadata().map(|m| m.len()).unwrap_or(0),
                path: e.path(),
                name,
            })
        })
        .collect();
    found.sort_by_key(|b| std::cmp::Reverse(b.created_at));
    Ok(found)
}

/// The backup whose file name is `name` (with or without `.zip`).
pub fn find(dir: &Path, name: &str) -> Result<Option<Backup>, Error> {
    let name = name.strip_suffix(".zip").unwrap_or(name);
    Ok(list(dir)?
        .into_iter()
        .find(|b| b.name.strip_suffix(".zip") == Some(name)))
}

/// Which of [`FOLDERS`] the backup holds files in; every backup also holds
/// the mod list.
pub fn folders(backup: &Path) -> Result<Vec<&'static str>, Error> {
    let zip =
        zip::ZipArchive::new(File::open(backup).map_err(Error::io(backup))?).map_err(|e| {
            Error::Invalid {
                path: backup.into(),
                message: e.to_string(),
            }
        })?;
    Ok(FOLDERS
        .into_iter()
        .filter(|f| {
            let prefix = format!("{f}/");
            zip.file_names()
                .flatten()
                .any(|n| n.starts_with(&prefix) && !n.ends_with('/'))
        })
        .collect())
}

/// The backup's `instance.toml`, read without unpacking anything.
pub fn instance_file(backup: &Path) -> Result<InstanceFile, Error> {
    let invalid = |message: String| Error::Invalid {
        path: backup.into(),
        message,
    };
    let mut zip = zip::ZipArchive::new(File::open(backup).map_err(Error::io(backup))?)
        .map_err(|e| invalid(e.to_string()))?;
    let mut text = String::new();
    io::Read::read_to_string(
        &mut zip
            .by_name(instance::FILE_NAME)
            .map_err(|e| invalid(e.to_string()))?,
        &mut text,
    )
    .map_err(|e| invalid(e.to_string()))?;
    InstanceFile::parse(&text, backup)
}

/// Puts the backup's saves and vehicles back in `instance_dir`, replacing
/// what's there, and returns its `instance.toml`, whose mods the caller
/// installs again. Unpacks beside the folders first, so a broken archive
/// changes nothing.
pub fn restore(backup: &Path, instance_dir: &Path) -> Result<InstanceFile, Error> {
    let invalid = |message: String| Error::Invalid {
        path: backup.into(),
        message,
    };
    let staging = instance_dir.join(".restore");
    let _ = fs::remove_dir_all(&staging);
    let unpacked = (|| {
        let mut zip = zip::ZipArchive::new(File::open(backup).map_err(Error::io(backup))?)
            .map_err(|e| invalid(e.to_string()))?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| invalid(e.to_string()))?;
            // Drops entries that would land outside the folder.
            let Some(rel) = entry.enclosed_name() else {
                continue;
            };
            let out = staging.join(&rel);
            if entry.is_dir() {
                fs::create_dir_all(&out).map_err(Error::io(&out))?;
                continue;
            }
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent).map_err(Error::io(parent))?;
            }
            let mut file = File::create(&out).map_err(Error::io(&out))?;
            io::copy(&mut entry, &mut file).map_err(Error::io(&out))?;
        }
        InstanceFile::load(&staging.join(instance::FILE_NAME))
    })();
    let file = match unpacked {
        Ok(file) => file,
        Err(e) => {
            let _ = fs::remove_dir_all(&staging);
            return Err(e);
        }
    };
    for folder in FOLDERS {
        let (from, to) = (staging.join(folder), on_disk(instance_dir, folder));
        let aside = instance_dir.join(format!(".old-{folder}"));
        let _ = fs::remove_dir_all(&aside);
        if to.exists() {
            fs::rename(&to, &aside).map_err(Error::io(&to))?;
        }
        if from.is_dir() {
            fs::rename(&from, &to).map_err(Error::io(&to))?;
        }
        let _ = fs::remove_dir_all(&aside);
    }
    let _ = fs::remove_dir_all(&staging);
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_prune_and_restore() {
        let base = std::env::temp_dir().join(format!("ksamods-backup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (inst, dir) = (base.join("inst"), base.join("backups"));
        fs::create_dir_all(inst.join("saves/One")).unwrap();
        fs::create_dir_all(inst.join("mods/A")).unwrap();
        fs::write(inst.join("saves/One/meta.toml"), "first").unwrap();
        fs::write(inst.join("mods/A/mod.toml"), "x").unwrap();
        InstanceFile::new(1)
            .save(&inst.join(instance::FILE_NAME))
            .unwrap();

        // An old backup alone is kept: the newest one never goes.
        let first = create(&dir, &inst, "update", 30).unwrap();
        let old = dir.join("1000-update.zip");
        fs::rename(&first.path, &old).unwrap();
        assert_eq!(prune(&dir, 30).unwrap(), 0);
        // Once there's a newer one, the old one goes; 0 days keeps all.
        create(&dir, &inst, "remove", 0).unwrap();
        assert!(old.exists());
        create(&dir, &inst, "manual", 30).unwrap();
        let kept = list(&dir).unwrap();
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].reason, "manual");
        assert!(!old.exists());

        let newest = find(&dir, kept[0].name.trim_end_matches(".zip"))
            .unwrap()
            .unwrap();
        fs::write(inst.join("saves/One/meta.toml"), "changed").unwrap();
        fs::create_dir_all(inst.join("saves/Two")).unwrap();
        fs::create_dir_all(inst.join("vehicles/Rocket")).unwrap();
        assert_eq!(folders(&newest.path).unwrap(), ["saves"]);
        restore(&newest.path, &inst).unwrap();
        assert_eq!(
            fs::read_to_string(inst.join("saves/One/meta.toml")).unwrap(),
            "first"
        );
        assert!(!inst.join("saves/Two").exists() && !inst.join("vehicles").exists());
        assert!(inst.join("mods/A/mod.toml").is_file());
        fs::remove_dir_all(&base).unwrap();
    }
}

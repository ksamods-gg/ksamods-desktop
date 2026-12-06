//! An instance's screenshots (M11, behaviour reference: Borea's
//! `FileScreenshotStore`). The game writes
//! `ksa_<yyyyMMdd_HHmmss>_<width>x<height>.png` into `exports/screenshots/`
//! of its profile, which for an instance is the instance's folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::Error;

const EXTENSIONS: [&str; 3] = ["png", "jpg", "jpeg"];

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Shot {
    pub path: PathBuf,
    /// `2026-12-06 10:24:35` (local time) from the game's file name, else
    /// `None`; `modified` orders those.
    pub taken: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub size: u64,
    /// Unix seconds of the file's last write.
    pub modified: u64,
}

pub fn folder(root: &Path) -> PathBuf {
    root.join("exports").join("screenshots")
}

/// Time and size from `ksa_20261206_102435_1920x1080`.
fn from_name(stem: &str) -> Option<(String, u32, u32)> {
    let rest = stem.strip_prefix("ksa_")?;
    let (date, rest) = rest.split_once('_')?;
    let (time, size) = rest.split_once('_')?;
    let (w, h) = size.split_once('x')?;
    let digits = |s: &str, n| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(date, 8) || !digits(time, 6) {
        return None;
    }
    let taken = format!(
        "{}-{}-{} {}:{}:{}",
        &date[..4],
        &date[4..6],
        &date[6..],
        &time[..2],
        &time[2..4],
        &time[4..]
    );
    Some((taken, w.parse().ok()?, h.parse().ok()?))
}

/// The images directly in `dir`, newest first; an absent folder is empty,
/// and a file that vanishes during the scan is left out.
pub fn list(dir: &Path) -> Vec<Shot> {
    let mut shots: Vec<Shot> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let ext = path.extension()?.to_string_lossy().to_lowercase();
            if !EXTENSIONS.contains(&ext.as_str()) {
                return None;
            }
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            let named = from_name(&path.file_stem()?.to_string_lossy());
            Some(Shot {
                taken: named.as_ref().map(|n| n.0.clone()),
                width: named.as_ref().map(|n| n.1),
                height: named.as_ref().map(|n| n.2),
                size: meta.len(),
                modified,
                path,
            })
        })
        .collect();
    // The game's names sort by time; others by when they were written.
    shots.sort_by(|a, b| {
        (b.taken.as_deref(), b.modified)
            .cmp(&(a.taken.as_deref(), a.modified))
            .then_with(|| a.path.cmp(&b.path))
    });
    shots
}

/// Copies `shots` into `to`, keeping the originals; a taken name gets
/// ` (2)`, ` (3)` … so nothing there is overwritten. Returns how many.
pub fn copy(shots: &[Shot], to: &Path) -> Result<usize, Error> {
    fs::create_dir_all(to).map_err(Error::io(to))?;
    for shot in shots {
        let name = shot.path.file_stem().unwrap_or_default().to_string_lossy();
        let ext = shot.path.extension().unwrap_or_default().to_string_lossy();
        let mut target = to.join(format!("{name}.{ext}"));
        let mut n = 2;
        while target.exists() {
            target = to.join(format!("{name} ({n}).{ext}"));
            n += 1;
        }
        fs::copy(&shot.path, &target).map_err(Error::io(&target))?;
    }
    Ok(shots.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_newest_first_and_copies_without_overwriting() {
        let root = std::env::temp_dir().join(format!("ksamods-shots-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = folder(&root);
        fs::create_dir_all(&dir).unwrap();
        for name in [
            "ksa_20261205_090000_1920x1080.png",
            "ksa_20261206_102435_2560x1440.png",
            "notes.txt",
            "mine.JPG",
        ] {
            fs::write(dir.join(name), "x").unwrap();
        }
        let shots = list(&dir);
        let names: Vec<_> = shots
            .iter()
            .map(|s| s.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "ksa_20261206_102435_2560x1440.png",
                "ksa_20261205_090000_1920x1080.png",
                "mine.JPG"
            ]
        );
        assert_eq!(shots[0].taken.as_deref(), Some("2026-12-06 10:24:35"));
        assert_eq!((shots[0].width, shots[0].height), (Some(2560), Some(1440)));
        assert_eq!(shots[2].taken, None);

        let to = root.join("kept");
        assert_eq!(copy(&shots[..1], &to).unwrap(), 1);
        copy(&shots[..1], &to).unwrap();
        assert!(to.join("ksa_20261206_102435_2560x1440 (2).png").is_file());
        assert!(list(&root.join("nothing")).is_empty());
        fs::remove_dir_all(&root).unwrap();
    }
}

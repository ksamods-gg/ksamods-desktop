//! Listing images, cached as `<app dir>/cache/images/<sha256>` once their
//! bytes match the index. Only what's drawn asks for an image, and a file's
//! modified time is when it was last shown, so unused ones can be pruned.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use gpui_kit::*;
use ksamods_ops::ksamods_core::model::Image;

/// Cached images not shown for this long are deleted at startup.
const UNUSED_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Where an image is at.
#[derive(Clone)]
pub enum Slot {
    Loading,
    Ready(PathBuf),
    Failed,
}

pub struct Images {
    dir: Option<PathBuf>,
    slots: HashMap<String, Slot>,
}

/// `<app dir>/cache/images`, or `None` without an app folder.
fn cache_dir() -> Option<PathBuf> {
    ksamods_ops::ksamods_store::paths::app_dir()
        .map(|d| d.join("cache").join("images"))
        .inspect_err(|error| tracing::warn!(%error, "no image cache"))
        .ok()
}

/// 64 hex digits, so safe to use as a file name.
fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Images {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let dir = cache_dir();
        // The vehicle pictures (`vehicle_view`) age out the same way.
        let dirs: Vec<PathBuf> = dir
            .iter()
            .cloned()
            .chain(crate::vehicle_view::thumbnails_dir())
            .collect();
        cx.background_spawn(async move {
            for dir in dirs {
                prune(&dir, SystemTime::now())
            }
        })
        .detach();
        Self {
            dir,
            slots: HashMap::new(),
        }
    }

    /// The cached file for `image`, once it's there. The first call starts
    /// the download; the entity notifies when it ends.
    pub fn get(&mut self, image: &Image, cx: &mut Context<Self>) -> Slot {
        let sha = image.sha256.to_lowercase();
        if let Some(slot) = self.slots.get(&sha) {
            return slot.clone();
        }
        // The hash names the file, so it must be nothing but a hash.
        let dir = match &self.dir {
            Some(dir) if is_sha256(&sha) => dir.clone(),
            _ => {
                self.slots.insert(sha, Slot::Failed);
                return Slot::Failed;
            }
        };
        self.slots.insert(sha.clone(), Slot::Loading);
        let url = image.url.clone();
        // ponytail: one blocking download per image on the background pool;
        // add a small queue if long lists ever starve other background work.
        let task = cx.background_spawn(async move { fetch(&dir, &url, &sha).map(|p| (sha, p)) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((sha, path)) => this.slots.insert(sha, Slot::Ready(path)),
                    Err((sha, error)) => {
                        tracing::warn!(%error, sha, "image download failed");
                        this.slots.insert(sha, Slot::Failed)
                    }
                };
                cx.notify();
            });
        })
        .detach();
        Slot::Loading
    }
}

/// Uses the cached copy (marking it as just used) or downloads it.
fn fetch(dir: &Path, url: &str, sha: &str) -> Result<PathBuf, (String, String)> {
    let path = dir.join(sha);
    let fail = |e: &dyn std::fmt::Display| (sha.to_string(), e.to_string());
    if let Ok(file) = std::fs::File::options().write(true).open(&path) {
        let _ = file.set_modified(SystemTime::now());
        return Ok(path);
    }
    std::fs::create_dir_all(dir).map_err(|e| fail(&e))?;
    let agent = ksamods_ops::ksamods_index::download::agent();
    ksamods_ops::ksamods_index::download::fetch(&agent, &[url], sha, &path)
        .map_err(|e| fail(&e))?;
    Ok(path)
}

/// Deletes cached files (and leftover partial downloads) not used since
/// `now - UNUSED_FOR`.
fn prune(dir: &Path, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let cutoff = now - UNUSED_FOR;
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t < cutoff);
        if old && let Err(error) = std::fs::remove_file(entry.path()) {
            tracing::warn!(%error, path = %entry.path().display(), "couldn't prune image");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{UNUSED_FOR, prune};
    use std::time::{Duration, SystemTime};

    #[test]
    fn prune_keeps_recent_files() {
        let dir = std::env::temp_dir().join(format!("ksamods-prune-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a"), b"x").unwrap();
        prune(&dir, SystemTime::now());
        assert!(dir.join("a").exists());
        prune(
            &dir,
            SystemTime::now() + UNUSED_FOR + Duration::from_secs(60),
        );
        assert!(!dir.join("a").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

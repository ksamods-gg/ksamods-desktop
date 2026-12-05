//! Updates of ksamods-desktop itself, from the GitHub releases of
//! `ksamods-gg/ksamods-desktop` (M6). How the running copy was installed
//! decides how it updates: the NSIS installer runs the new installer, an
//! AppImage swaps its file, and every other kind (MSI, .deb, Pacman, a
//! build from source) gets the release page to update by hand.

use std::path::{Path, PathBuf};

use ksamods_index::download;
use serde::Deserialize;

use crate::Error;

const LATEST: &str = "https://api.github.com/repos/ksamods-gg/ksamods-desktop/releases/latest";

/// How this copy was installed.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// The NSIS installer, which leaves its uninstaller next to the app.
    Nsis,
    /// An AppImage at this path (`$APPIMAGE`).
    AppImage(PathBuf),
    Other,
}

pub fn kind() -> Kind {
    if let Some(path) = std::env::var_os("APPIMAGE") {
        return Kind::AppImage(path.into());
    }
    let dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    // ponytail: cargo-packager's NSIS uninstaller name; check it against the
    // first real installer.
    match dir {
        Some(dir) if cfg!(windows) && dir.join("uninstall.exe").is_file() => Kind::Nsis,
        _ => Kind::Other,
    }
}

/// A newer release than this build.
#[derive(Debug, Clone, PartialEq)]
pub struct AppRelease {
    pub version: String,
    /// The release page, for the kinds that update by hand.
    pub page: String,
    /// What this kind installs from; `None` means "update by hand".
    pub asset: Option<Asset>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
    /// `sha256:<hex>`, which GitHub computes for every uploaded asset.
    #[serde(default)]
    digest: Option<String>,
}

/// The newest release, when it's newer than this build. `None` also when
/// the repository has no release yet.
pub fn check(kind: &Kind) -> Result<Option<AppRelease>, Error> {
    let network = |e: ureq::Error| ksamods_index::Error::Network {
        url: LATEST.into(),
        message: e.to_string(),
    };
    let response = ksamods_index::agent()
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .call();
    let mut response = match response {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(ureq::Error::StatusCode(status)) => {
            let url = LATEST.into();
            return Err(ksamods_index::Error::Status { url, status }.into());
        }
        Err(e) => return Err(network(e).into()),
    };
    let body = response.body_mut().read_to_string().map_err(network)?;
    let release: GhRelease = serde_json::from_str(&body)
        .map_err(|e| ksamods_index::Error::Invalid(format!("{LATEST}: {e}")))?;
    Ok(pick(release, env!("CARGO_PKG_VERSION"), kind))
}

fn pick(release: GhRelease, current: &str, kind: &Kind) -> Option<AppRelease> {
    let version = release.tag_name.trim_start_matches('v').to_string();
    let newer = match (
        semver::Version::parse(&version),
        semver::Version::parse(current),
    ) {
        (Ok(new), Ok(now)) => new > now,
        _ => false,
    };
    if !newer {
        return None;
    }
    let suffix = match kind {
        Kind::Nsis => Some("-setup.exe"),
        Kind::AppImage(_) => Some(".AppImage"),
        Kind::Other => None,
    };
    // An asset without a digest can't be checked, so it isn't offered.
    let asset = suffix.and_then(|suffix| {
        release.assets.into_iter().find_map(|a| {
            let sha256 = a.digest.as_deref()?.strip_prefix("sha256:")?.to_string();
            a.name.ends_with(suffix).then_some(Asset {
                name: a.name,
                url: a.browser_download_url,
                sha256,
                size: a.size,
            })
        })
    });
    Some(AppRelease {
        version,
        page: release.html_url,
        asset,
    })
}

fn updates_dir() -> Result<PathBuf, Error> {
    Ok(ksamods_store::paths::app_dir()
        .map_err(Error::NoAppDir)?
        .join("updates"))
}

/// Downloads `asset` into `<app dir>/updates/`, checked against its sha256.
/// The installer of the running version stays there as the rollback; older
/// ones go.
pub fn download(release: &AppRelease, asset: &Asset) -> Result<PathBuf, Error> {
    let dir = updates_dir()?;
    let dest = dir.join(&asset.name);
    download::fetch(&download::agent(), &[&asset.url], &asset.sha256, &dest)?;
    let keep = |name: &str| {
        name == asset.name
            || name.contains(&format!("_{}_", env!("CARGO_PKG_VERSION")))
            || name.contains(&format!("-{}-", env!("CARGO_PKG_VERSION")))
    };
    for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if !keep(&entry.file_name().to_string_lossy()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    tracing::info!(version = release.version, file = %dest.display(), "downloaded update");
    Ok(dest)
}

/// Starts the new version from `file`. The caller quits right after, so the
/// installer can replace the running files.
pub fn install(kind: &Kind, file: &Path) -> Result<(), Error> {
    let io = |path: &Path| {
        let path = path.to_path_buf();
        move |source| ksamods_store::Error::Io { path, source }
    };
    match kind {
        Kind::Nsis => {
            std::process::Command::new(file).spawn().map_err(io(file))?;
        }
        Kind::AppImage(path) => {
            // Next to the old file first, so the swap is one rename on the
            // same file system.
            let new = path.with_extension("new");
            std::fs::copy(file, &new).map_err(io(&new))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))
                    .map_err(io(&new))?;
            }
            std::fs::rename(&new, path).map_err(io(path))?;
            std::process::Command::new(path).spawn().map_err(io(path))?;
        }
        Kind::Other => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{GhRelease, Kind, pick};

    fn release(tag: &str) -> GhRelease {
        serde_json::from_value(serde_json::json!({
            "tag_name": tag,
            "html_url": "https://github.com/ksamods-gg/ksamods-desktop/releases/tag/v0.2.0",
            "assets": [
                { "name": "ksamods-desktop_0.2.0_x64_en-US.msi", "browser_download_url": "m",
                  "size": 1, "digest": "sha256:aa" },
                { "name": "ksamods-desktop_0.2.0_x64-setup.exe", "browser_download_url": "n",
                  "size": 2, "digest": "sha256:bb" },
                { "name": "ksamods-desktop_0.2.0_x86_64.AppImage", "browser_download_url": "a",
                  "size": 3 }
            ]
        }))
        .unwrap()
    }

    #[test]
    fn picks_the_asset_for_how_it_was_installed() {
        let nsis = pick(release("v0.2.0"), "0.1.0", &Kind::Nsis).unwrap();
        assert_eq!(nsis.version, "0.2.0");
        let asset = nsis.asset.unwrap();
        assert_eq!((asset.url.as_str(), asset.sha256.as_str()), ("n", "bb"));
        // No digest: offered by hand only.
        let app = pick(release("v0.2.0"), "0.1.0", &Kind::AppImage("x".into())).unwrap();
        assert!(app.asset.is_none());
        assert!(
            pick(release("v0.2.0"), "0.1.0", &Kind::Other)
                .unwrap()
                .asset
                .is_none()
        );
    }

    #[test]
    fn only_newer_releases_count() {
        assert!(pick(release("v0.2.0"), "0.2.0", &Kind::Nsis).is_none());
        assert!(pick(release("v0.1.9"), "0.2.0", &Kind::Nsis).is_none());
        assert!(pick(release("nightly"), "0.2.0", &Kind::Nsis).is_none());
    }
}

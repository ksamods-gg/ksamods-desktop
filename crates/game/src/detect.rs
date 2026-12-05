//! Where the game might be installed, the way Borea looks (behaviour, not
//! code): the uninstall entries of the game's installer and of the Ahwoo
//! client on Windows, the Ahwoo client's manifest on Linux, and the game path
//! in the config of a loader installed by hand.

use std::path::{Path, PathBuf};

use ksamods_core::model::Configure;

use crate::{Found, Game};

/// A loader that may be installed by hand, from its listing: the folder name
/// its installer uses and its config (RFC 0035 `[provides.configure]`).
pub struct LoaderHint {
    pub folder: String,
    pub configure: Configure,
}

/// The Ahwoo client's package id for KSA; also the manifest file name on Linux.
const AHWOO_PACKAGE: &str = "019f01fc-623a-773f-8d70-f0177b16a20c";

/// Every game folder found, newest build first, each folder once.
pub fn detect() -> Vec<(Found, Game)> {
    detect_with(&[])
}

/// Like [`detect`], also asking the loaders in `hints` where the game is.
pub fn detect_with(hints: &[LoaderHint]) -> Vec<(Found, Game)> {
    let mut found: Vec<(Found, Game)> = Vec::new();
    let from_loaders = loader_folders(hints)
        .into_iter()
        .filter_map(|(dir, cfg)| crate::loader::configured_game_dir(&dir, cfg))
        .map(|dir| (Found::Loader, dir));
    for (source, dir) in candidates().into_iter().chain(from_loaders) {
        let Some(game) = Game::open(&dir) else {
            tracing::debug!(dir = %dir.display(), "candidate holds no game");
            continue;
        };
        let key = canonical(&game.dir);
        if !found.iter().any(|(_, g)| canonical(&g.dir) == key) {
            found.push((source, game));
        }
    }
    found.sort_by_key(|(_, g)| std::cmp::Reverse(g.version.as_ref().map(|v| v.revision)));
    found
}

/// Where an installer puts a loader: `Program Files` (both views) on
/// Windows. On Linux a hand install has no standard place.
fn loader_folders(hints: &[LoaderHint]) -> Vec<(PathBuf, &Configure)> {
    let bases: Vec<PathBuf> = if cfg!(windows) {
        ["ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .collect()
    } else {
        Vec::new()
    };
    let mut out = Vec::new();
    for hint in hints {
        for base in &bases {
            let dir = base.join(&hint.folder);
            if dir.join(&hint.configure.file).is_file() {
                out.push((dir, &hint.configure));
            }
        }
    }
    out
}

fn canonical(dir: &Path) -> PathBuf {
    dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf())
}

#[cfg(windows)]
fn candidates() -> Vec<(Found, PathBuf)> {
    let keys = [
        (
            Found::Installer,
            "{BA65F5AF-CD20-48A4-A957-410CB9660FF7}_is1".to_string(),
        ),
        (Found::Ahwoo, format!("Ahwoo App {AHWOO_PACKAGE}")),
    ];
    let mut out = Vec::new();
    for (source, key) in &keys {
        for hive in ["HKCU", "HKLM"] {
            for view in ["/reg:64", "/reg:32"] {
                let path =
                    format!(r"{hive}\Software\Microsoft\Windows\CurrentVersion\Uninstall\{key}");
                if let Some(dir) = registry::install_location(&path, view) {
                    out.push((*source, dir));
                }
            }
        }
    }
    out
}

#[cfg(not(windows))]
fn candidates() -> Vec<(Found, PathBuf)> {
    let Some(dirs) = directories::BaseDirs::new() else {
        return Vec::new();
    };
    // .NET's ApplicationData follows XDG_CONFIG_HOME, which is what `config_dir` gives.
    let manifest = dirs
        .config_dir()
        .join("Ahwoo")
        .join("Manifests")
        .join(format!("{AHWOO_PACKAGE}.adf"));
    let games = dirs.home_dir().join("Games").join("Ahwoo");
    let Ok(text) = std::fs::read_to_string(manifest) else {
        return Vec::new();
    };
    ahwoo_build_dirs(&text, &games)
        .into_iter()
        .map(|d| (Found::Ahwoo, d))
        .collect()
}

/// Each build in the Ahwoo manifest names its folder, relative to the client's
/// games folder unless absolute.
#[cfg_attr(windows, allow(dead_code))]
fn ahwoo_build_dirs(manifest: &str, games: &Path) -> Vec<PathBuf> {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(manifest) else {
        return Vec::new();
    };
    json["Builds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| b["InstallDirectory"].as_str())
        .map(|d| games.join(d))
        .collect()
}

#[cfg(windows)]
mod registry {
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    /// Keeps a console program from opening a window in the windowed app.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// Reads `InstallLocation` with `reg export`, which writes UTF-16, so
    /// non-ASCII paths survive (piping `reg query` would use the OEM code page).
    pub fn install_location(key: &str, view: &str) -> Option<PathBuf> {
        let file = std::env::temp_dir().join(format!(
            "ksamods-reg-{}-{}.reg",
            std::process::id(),
            unique()
        ));
        let status = Command::new("reg")
            .args(["export", key])
            .arg(&file)
            .args(["/y", view])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .ok()?;
        let bytes = std::fs::read(&file).ok();
        let _ = std::fs::remove_file(&file);
        if !status.success() {
            return None;
        }
        let units: Vec<u16> = bytes?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        let text = String::from_utf16_lossy(&units);
        super::reg_value(&text, "InstallLocation").map(PathBuf::from)
    }

    fn unique() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }
}

/// A string value from a `.reg` export: `"Name"="value"` with `\\` and `\"` escaped.
#[cfg_attr(not(windows), allow(dead_code))]
fn reg_value(export: &str, name: &str) -> Option<String> {
    let prefix = format!("\"{name}\"=\"");
    let line = export
        .lines()
        .find_map(|l| l.trim_start().strip_prefix(&prefix))?;
    let mut value = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => value.push(chars.next()?),
            '"' => break,
            c => value.push(c),
        }
    }
    let value = value.trim_end_matches(['\\', '/']).to_string();
    (!value.is_empty()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_reg_export() {
        let export = "\u{feff}Windows Registry Editor Version 5.00\r\n\r\n\
            [HKEY_CURRENT_USER\\Software\\...\\{BA65F5AF}_is1]\r\n\
            \"DisplayName\"=\"Kitten Space Agency\"\r\n\
            \"InstallLocation\"=\"C:\\\\Users\\\\J\u{101}nis\\\\Kitten \\\"Space\\\" Agency\\\\\"\r\n";
        assert_eq!(
            reg_value(export, "InstallLocation").as_deref(),
            Some("C:\\Users\\J\u{101}nis\\Kitten \"Space\" Agency")
        );
        assert_eq!(reg_value(export, "Missing"), None);
    }

    #[test]
    fn reads_the_ahwoo_manifest() {
        let manifest = r#"{ "Builds": [
            { "InstallDirectory": "Kitten Space Agency" },
            { "InstallDirectory": "/opt/ksa" },
            { "Other": 1 }
        ] }"#;
        let games = Path::new("/home/u/Games/Ahwoo");
        let dirs = ahwoo_build_dirs(manifest, games);
        assert_eq!(dirs[0], games.join("Kitten Space Agency"));
        assert_eq!(dirs.len(), 2);
        assert!(ahwoo_build_dirs("not json", games).is_empty());
    }
}

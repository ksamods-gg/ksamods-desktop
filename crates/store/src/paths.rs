use std::io;
use std::path::PathBuf;

const APP_DIR: &str = "ksamods-desktop";

/// The app's own folder: settings, index cache, logs, loaders.
///
/// `%LOCALAPPDATA%\ksamods-desktop` on Windows (not Roaming: the index cache and
/// logs must not sync), `~/.local/share/ksamods-desktop` on Linux.
/// `KSAMODS_APP_DIR` overrides it (tests, portable setups).
pub fn app_dir() -> io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("KSAMODS_APP_DIR").filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    directories::BaseDirs::new()
        .map(|dirs| dirs.data_local_dir().join(APP_DIR))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home directory found"))
}

pub fn logs_dir() -> io::Result<PathBuf> {
    Ok(app_dir()?.join("logs"))
}

/// The default library folder offered on first launch.
pub fn default_library_dir() -> io::Result<PathBuf> {
    Ok(app_dir()?.join("library"))
}

/// Installed loaders: `<id>/<version>-<sha12>/`, shared by every instance.
pub fn loaders_dir() -> io::Result<PathBuf> {
    Ok(app_dir()?.join("loaders"))
}

pub fn index_cache_dir() -> io::Result<PathBuf> {
    Ok(app_dir()?.join("cache").join("index"))
}

/// Where the screenshots of a deleted instance are kept (M11):
/// `<Pictures>/Kitten Space Agency`.
pub fn kept_screenshots_dir() -> io::Result<PathBuf> {
    let dirs = directories::UserDirs::new()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home directory found"))?;
    let pictures = dirs
        .picture_dir()
        .map_or_else(|| dirs.home_dir().join("Pictures"), PathBuf::from);
    Ok(pictures.join("Kitten Space Agency"))
}

pub fn settings_file() -> io::Result<PathBuf> {
    Ok(app_dir()?.join("settings.toml"))
}

use std::io;
use std::path::PathBuf;

const APP_DIR: &str = "ksamods-desktop";

/// The app's own folder: settings, index cache, logs, loaders.
///
/// `%LOCALAPPDATA%\ksamods-desktop` on Windows (not Roaming: the index cache and
/// logs must not sync), `~/.local/share/ksamods-desktop` on Linux.
pub fn app_dir() -> io::Result<PathBuf> {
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

pub fn index_cache_dir() -> io::Result<PathBuf> {
    Ok(app_dir()?.join("cache").join("index"))
}

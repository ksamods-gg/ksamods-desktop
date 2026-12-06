//! `settings.toml` in the app folder: choices that apply to the whole app.

use std::path::{Path, PathBuf};

use ksamods_core::channel::Channel;
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::fsutil::write_atomic;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// The game folder (the one holding `KSA.dll`). Unset means "detect".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_dir: Option<PathBuf>,
    /// Unset means the default library folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_dir: Option<PathBuf>,
    /// The instance `launch` uses when none is named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_instance: Option<String>,
    #[serde(default)]
    pub channel: Channel,
    #[serde(default)]
    pub theme: Theme,
    /// Opt-in, off until the user turns it on (PLAN.md M5).
    #[serde(default)]
    pub crash_reports: bool,
    /// Opt-in, off until the user turns it on.
    #[serde(default)]
    pub usage_stats: bool,
    /// Opt-in (M22): tell ksamods.gg which mod a failed launch points at.
    #[serde(default)]
    pub crash_hints: bool,
    /// The app's first-run screen has been through.
    #[serde(default)]
    pub setup_done: bool,
    /// Discover shows cards instead of rows.
    #[serde(default)]
    pub discover_grid: bool,
    /// Days backups are kept (0 keeps them all); unset means
    /// [`crate::backup::MAX_DAYS`]. The newest backup always stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backups_days: Option<u32>,
    /// A locale code from `locales/`, such as `de`; unset means English (M12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

impl Settings {
    pub fn backups_days(&self) -> u32 {
        self.backups_days.unwrap_or(crate::backup::MAX_DAYS)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// Follows the operating system, also when it changes.
    #[default]
    System,
    Light,
    Dark,
}

impl Settings {
    /// A missing file is the defaults; a broken one is an error, so a typo in
    /// a hand edit isn't silently replaced.
    pub fn load(path: &Path) -> Result<Settings, Error> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|e| Error::Invalid {
                path: path.to_path_buf(),
                message: e.to_string(),
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(source) => Err(Error::Io {
                path: path.to_path_buf(),
                source,
            }),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), Error> {
        let text = toml::to_string_pretty(self).expect("settings serialize");
        write_atomic(path, text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_missing_is_default() {
        let dir = std::env::temp_dir().join(format!("ksamods-settings-{}", std::process::id()));
        let path = dir.join("settings.toml");
        assert_eq!(Settings::load(&path).unwrap(), Settings::default());

        let settings = Settings {
            game_dir: Some(PathBuf::from("C:/Games/KSA")),
            library_dir: None,
            active_instance: Some("Career".into()),
            channel: Channel::Testing,
            theme: Theme::Dark,
            crash_reports: true,
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), settings);

        std::fs::write(&path, "channel = 5").unwrap();
        assert!(matches!(Settings::load(&path), Err(Error::Invalid { .. })));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

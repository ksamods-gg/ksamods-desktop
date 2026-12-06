//! The game install: find it, check it, read its build; start it through a
//! loader for an instance and read what the session logged.

pub mod conflicts;
mod detect;
pub mod loader;
pub mod logs;
pub mod model;
pub mod save;
mod version;

use std::path::{Path, PathBuf};

use ksamods_core::game_version::GameVersion;
use serde::Serialize;

pub use detect::{LoaderHint, detect, detect_with};
pub use version::read_file_version;

const GAME_ASSEMBLY: &str = "KSA.dll";

/// The game's program file for the build this OS runs.
#[cfg(windows)]
const PROGRAM: &str = "KSA.exe";
#[cfg(not(windows))]
const PROGRAM: &str = "KSA";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Found {
    /// The game's own installer (its uninstall entry).
    Installer,
    /// The Ahwoo client.
    Ahwoo,
    /// The config of a loader installed by hand.
    Loader,
}

#[derive(Debug, Clone, Serialize)]
pub struct Game {
    pub dir: PathBuf,
    /// The FileVersion as written in `KSA.dll`, even when it doesn't parse.
    pub raw_version: Option<String>,
    pub version: Option<GameVersion>,
}

impl Game {
    /// `None` when `dir` isn't a game folder: it needs `KSA.dll` and the
    /// program file. A folder above the game folder doesn't count, because a
    /// loader appends `KSA.dll` to the path it's given and looks no deeper.
    pub fn open(dir: &Path) -> Option<Game> {
        if !dir.join(GAME_ASSEMBLY).is_file() || !dir.join(PROGRAM).is_file() {
            return None;
        }
        let raw_version = read_file_version(&dir.join(GAME_ASSEMBLY));
        let version = raw_version.as_deref().and_then(GameVersion::parse);
        Some(Game {
            dir: dir.to_path_buf(),
            raw_version,
            version,
        })
    }
}

/// The game's own profile: `Documents/My Games/Kitten Space Agency` on
/// Windows, `~/My Games/Kitten Space Agency` on Linux (.NET maps "Personal"
/// to `$HOME` there). ksamods never writes here; instances replace it.
pub fn shared_profile_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        directories::UserDirs::new()?.document_dir()?.to_path_buf()
    } else {
        directories::BaseDirs::new()?.home_dir().to_path_buf()
    };
    Some(base.join("My Games").join("Kitten Space Agency"))
}

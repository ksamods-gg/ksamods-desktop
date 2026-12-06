//! The operations the CLI and the app share: load what a command works on,
//! plan and run installs and removals, launch and watch the game. Nothing
//! here prints; results, [`Error`]s and progress [`Event`]s carry data, and
//! [`text`] words them the same way for both front ends.

pub mod adopt;
pub mod app_update;
pub mod conflicts;
pub mod disk;
pub mod env;
pub mod instances;
pub mod launch;
pub mod mods;
pub mod packs;
pub mod presets;
pub mod preview;
pub mod profiles;
pub mod screenshots;
pub mod share;
pub mod shared;
pub mod site;
pub mod text;
pub mod user_data;

use std::path::PathBuf;

pub use ksamods_core;
pub use ksamods_game;
pub use ksamods_index;
pub use ksamods_store;

rust_i18n::i18n!("../../locales", fallback = "en");

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("couldn't find the user folder: {0}")]
    NoAppDir(std::io::Error),
    #[error(transparent)]
    Index(#[from] ksamods_index::Error),
    #[error(transparent)]
    Store(#[from] ksamods_store::Error),
    #[error("no instance is active")]
    NoActiveInstance,
    #[error("{0} isn't installed")]
    NotInstalled(String),
    #[error("no game install found")]
    NoGame,
    #[error("the game's profile folder doesn't exist")]
    NoProfile,
    #[error("{0} has no settings.toml")]
    NoSettings(String),
    #[error("no backup {0}")]
    NoBackup(String),
    /// Some downloads or unpacks failed; nothing was installed.
    #[error("{} download(s) failed", .0.len())]
    Fetch(Vec<FetchError>),
    #[error("loader: {0:?}")]
    Loader(ksamods_core::loader::Problem),
    #[error("{loader}: {error}")]
    Launch {
        loader: String,
        error: ksamods_game::loader::LaunchError,
    },
    /// The game seems to be running from this instance already.
    #[error("the game is running from {0}")]
    Running(String),
    #[error("no pack {0}")]
    NoPack(String),
    /// `version` is `None` when every version is retracted.
    #[error("{id} has no version {version:?}")]
    NoPackVersion { id: String, version: Option<String> },
    #[error("{0} wasn't made from a pack")]
    NotFromPack(String),
    #[error("the plan is blocked")]
    Blocked(Vec<ksamods_core::resolve::Blocker>),
    /// No vehicle or save listing with this id.
    #[error("no listing {0}")]
    NoListing(String),
    /// Sharing needs a sign-in to the share host first.
    #[error("not signed in")]
    NotSignedIn,
    /// The share host refused: its error code and message (spec/share-host.md rule 16).
    #[error("{code}: {message}")]
    Host { code: String, message: String },
}

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("{id}: {error}")]
    Download {
        id: String,
        error: ksamods_index::Error,
    },
    #[error("{id}: {error}")]
    Unpack {
        id: String,
        error: ksamods_store::Error,
    },
}

/// Progress and side notes while an operation runs.
#[derive(Debug, Clone)]
pub enum Event {
    Downloading {
        id: String,
        version: String,
        size: u64,
    },
    /// Bytes of a download received so far, out of `total`.
    Progress {
        id: String,
        done: u64,
        total: u64,
    },
    Downloaded {
        id: String,
    },
    /// The index refresh failed; the cached copy is used.
    IndexStale(String),
    /// No game found, so compatibility can't be checked.
    NoGame,
    LoaderPinned {
        id: String,
        version: String,
    },
    /// An unwatched session was counted from the game log.
    Settled {
        minutes: u64,
    },
    Started {
        loader: String,
        version: String,
        log: PathBuf,
    },
    BrokeOut {
        id: String,
        instances: Vec<String>,
    },
    BreakOutFailed {
        id: String,
        error: String,
    },
    /// A backup was made before a risky change (M8).
    BackedUp {
        name: String,
    },
}

/// The languages this build has text for (`locales/<code>.yml`), English
/// first (M12).
pub fn languages() -> Vec<String> {
    let mut all: Vec<String> = rust_i18n::available_locales!()
        .into_iter()
        .map(|l| l.to_string())
        .collect();
    all.sort_by_key(|l| (l != "en", l.clone()));
    all
}

/// Switches every crate's text to the settings' language, English when it
/// is unset or this build lacks it. Missing keys fall back to English.
pub fn use_language(settings: &ksamods_store::settings::Settings) {
    let wanted = settings.language.as_deref().unwrap_or("en");
    let code = if languages().iter().any(|l| l == wanted) {
        wanted
    } else {
        "en"
    };
    rust_i18n::set_locale(code);
}

/// A size for people: "41.8 MB", "12 KB".
pub fn size_text(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1 << 20) as f64),
        b => format!("{} KB", b.div_ceil(1 << 10)),
    }
}

/// Where events go. `Sync` so parallel downloads can report.
pub type OnEvent<'a> = &'a (dyn Fn(Event) + Sync);

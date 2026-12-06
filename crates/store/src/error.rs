use std::path::PathBuf;

use ksamods_core::names::NameProblem;

/// Store failures. Each variant carries the data the binaries need to say
/// what happened and what to do next in the user's language.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("couldn't read or write {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path} isn't valid: {message}")]
    Invalid { path: PathBuf, message: String },
    #[error(
        "{path} was written by a newer version (format {found}, this one reads up to {supported})"
    )]
    NewerFormat {
        path: PathBuf,
        found: u32,
        supported: u32,
    },
    #[error("another ksamods operation is using the library at {path}")]
    Locked { path: PathBuf },
    #[error("invalid name: {0:?}")]
    Name(NameProblem),
    #[error("an instance named {0} already exists")]
    InstanceExists(String),
    #[error("no instance named {0}")]
    NoInstance(String),
    /// `save` is false for a vehicle.
    #[error("no save or vehicle named {name}")]
    NoUserData { save: bool, name: String },
    #[error("a save or vehicle named {0} already exists")]
    UserDataExists(String),
    #[error("no settings preset named {0}")]
    NoPreset(String),
    #[error("a settings preset named {0} already exists")]
    PresetExists(String),
    #[error("no mod profile named {0}")]
    NoProfile(String),
    #[error("a mod profile named {0} already exists")]
    ProfileExists(String),
    #[error("{library} is inside the game's own profile folder {profile}")]
    InsideSharedProfile { library: PathBuf, profile: PathBuf },
    #[error("{path} is there already and ksamods didn't put it there")]
    Unmanaged { path: PathBuf },
    #[error(
        "can't move the library to {to}: it must be an empty folder outside the current library"
    )]
    BadMoveTarget { to: PathBuf },
}

impl Error {
    pub fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Error {
        let path = path.into();
        move |source| Error::Io { path, source }
    }
}

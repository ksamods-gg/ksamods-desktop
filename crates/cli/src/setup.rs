//! Settings and library access shared by the commands, with store errors
//! turned into what happened and what to do next.

use std::path::PathBuf;

use ksamods_core::names::NameProblem;
use ksamods_store::Error;
use ksamods_store::library::Library;
use ksamods_store::settings::Settings;
use rust_i18n::t;

use crate::Reported;

pub fn fail(message: impl std::fmt::Display) -> Reported {
    eprintln!("{message}");
    Reported
}

pub fn store_failed(error: Error) -> Reported {
    tracing::error!(%error, "store operation failed");
    fail(describe(&error))
}

pub fn describe(error: &Error) -> String {
    match error {
        Error::Io { path, source } => t!("store.err_io", path = path.display(), error = source),
        Error::Invalid { path, message } => t!(
            "store.err_invalid",
            path = path.display(),
            message = message
        ),
        Error::NewerFormat { path, .. } => t!("store.err_newer", path = path.display()),
        Error::Locked { path } => t!("store.err_locked", path = path.display()),
        Error::Name(problem) => describe_name(problem).into(),
        Error::InstanceExists(name) => t!("store.err_exists", name = name),
        Error::NoInstance(name) => t!("store.err_no_instance", name = name),
        Error::InsideSharedProfile { library, profile } => t!(
            "store.err_inside_profile",
            library = library.display(),
            profile = profile.display()
        ),
    }
    .to_string()
}

pub fn describe_name(problem: &NameProblem) -> String {
    match problem {
        NameProblem::Empty => t!("name.empty"),
        NameProblem::TooLong { max } => t!("name.too_long", max = max),
        NameProblem::Character(c) if c.is_control() => t!("name.character", c = c.escape_debug()),
        NameProblem::Character(c) => t!("name.character", c = c),
        NameProblem::EdgeSpaceOrDot => t!("name.edge"),
        NameProblem::Reserved => t!("name.reserved"),
    }
    .to_string()
}

pub fn settings_path() -> Result<PathBuf, Reported> {
    ksamods_store::paths::settings_file()
        .map_err(|error| fail(t!("error.no_app_dir", error = error)))
}

pub fn load_settings() -> Result<(Settings, PathBuf), Reported> {
    let path = settings_path()?;
    let settings = Settings::load(&path).map_err(store_failed)?;
    Ok((settings, path))
}

pub fn save_settings(settings: &Settings, path: &std::path::Path) -> Result<(), Reported> {
    settings.save(path).map_err(store_failed)
}

pub fn library_dir(settings: &Settings) -> Result<PathBuf, Reported> {
    match &settings.library_dir {
        Some(dir) => Ok(dir.clone()),
        None => ksamods_store::paths::default_library_dir()
            .map_err(|error| fail(t!("error.no_app_dir", error = error))),
    }
}

pub fn library(settings: &Settings) -> Result<Library, Reported> {
    let profile = ksamods_game::shared_profile_dir();
    Library::open(library_dir(settings)?, profile.as_deref()).map_err(store_failed)
}

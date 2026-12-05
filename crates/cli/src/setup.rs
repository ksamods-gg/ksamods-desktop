//! Settings and library access shared by the commands, with store errors
//! turned into what happened and what to do next.

use std::path::PathBuf;

use ksamods_core::names::NameProblem;
use ksamods_game::Game;
use ksamods_store::Error;
use ksamods_store::instance::Instance;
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
        Error::Unmanaged { path } => t!("store.err_unmanaged", path = path.display()),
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

/// The game the commands work with: the one set in settings, otherwise the
/// newest one found. `None` when there's none, or the set folder lost it.
pub fn game(settings: &Settings) -> Option<Game> {
    match &settings.game_dir {
        Some(dir) => Game::open(dir),
        None => detect().into_iter().next().map(|(_, g)| g),
    }
}

/// Every game found, also through the config of a loader installed by hand;
/// the loaders and their configs come from the cached index, if there is one.
pub fn detect() -> Vec<(ksamods_game::Found, Game)> {
    let index = ksamods_store::paths::index_cache_dir()
        .ok()
        .and_then(|dir| ksamods_index::Cache::new(dir).read().ok());
    let hints: Vec<ksamods_game::LoaderHint> = index
        .iter()
        .flat_map(|i| &i.listings)
        .filter_map(|l| {
            let configure = l.authored.as_ref()?.provides.as_ref()?.configure.clone()?;
            Some(ksamods_game::LoaderHint {
                folder: l.id.clone(),
                configure,
            })
        })
        .collect();
    ksamods_game::detect_with(&hints)
}

/// The instance named by `--instance`, or the active one.
pub fn instance(
    settings: &Settings,
    library: &Library,
    name: Option<&str>,
) -> Result<Instance, Reported> {
    let Some(name) = name.or(settings.active_instance.as_deref()) else {
        return Err(fail(t!("instance.none_active")));
    };
    library.instance(name).map_err(store_failed)
}

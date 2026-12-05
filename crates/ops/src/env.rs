//! What every command starts from: settings, the library, the game, the
//! index and the instance it acts on.

use std::path::PathBuf;

use ksamods_core::model::Index;
use ksamods_game::{Found, Game, LoaderHint};
use ksamods_index::{Cache, Loaded, Policy};
use ksamods_store::instance::Instance;
use ksamods_store::library::Library;
use ksamods_store::settings::Settings;

use crate::{Error, Event, OnEvent};

pub fn settings_path() -> Result<PathBuf, Error> {
    ksamods_store::paths::settings_file().map_err(Error::NoAppDir)
}

pub fn load_settings() -> Result<(Settings, PathBuf), Error> {
    let path = settings_path()?;
    Ok((Settings::load(&path)?, path))
}

pub fn library_dir(settings: &Settings) -> Result<PathBuf, Error> {
    match &settings.library_dir {
        Some(dir) => Ok(dir.clone()),
        None => ksamods_store::paths::default_library_dir().map_err(Error::NoAppDir),
    }
}

/// The library, refused when it sits inside the game's shared profile.
pub fn library(settings: &Settings) -> Result<Library, Error> {
    let profile = ksamods_game::shared_profile_dir();
    Ok(Library::open(library_dir(settings)?, profile.as_deref())?)
}

/// Moves the library, with its instances and backups, to `to` and points
/// the settings at it. Refuses a place inside the game's own profile.
/// Also returns `instance/mod` for mods whose store copy was already gone.
pub fn move_library(to: &std::path::Path) -> Result<(Library, Vec<String>), Error> {
    let (mut settings, path) = load_settings()?;
    let profile = ksamods_game::shared_profile_dir();
    // Checks the new place the same way the library itself is checked.
    Library::open(to, profile.as_deref())?;
    let library = library(&settings)?;
    let lock = library.lock()?;
    let (moved, missing) = library.move_to(lock, to)?;
    settings.library_dir = Some(moved.root().to_path_buf());
    settings.save(&path)?;
    Ok((moved, missing))
}

/// Deletes every instance's backups older than the setting allows (the app
/// does this at start). Returns how many went.
pub fn prune_backups() -> Result<usize, Error> {
    let (settings, _) = load_settings()?;
    let library = library(&settings)?;
    let (instances, _) = library.instances()?;
    let mut gone = 0;
    for instance in instances {
        gone += ksamods_store::backup::prune(
            &library.backups_dir(&instance.name),
            settings.backups_days(),
        )?;
    }
    Ok(gone)
}

/// The instance named, or the active one.
pub fn instance(
    settings: &Settings,
    library: &Library,
    name: Option<&str>,
) -> Result<Instance, Error> {
    let name = name
        .or(settings.active_instance.as_deref())
        .ok_or(Error::NoActiveInstance)?;
    Ok(library.instance(name)?)
}

/// The cached index without going to the network, if there is one.
pub fn cached_index() -> Option<Index> {
    let dir = ksamods_store::paths::index_cache_dir().ok()?;
    Cache::new(dir).read().ok()
}

/// Loads the index, refreshing it as `policy` says. A failed refresh with a
/// usable cache is reported as [`Event::IndexStale`], not an error.
pub fn load_index(policy: Policy, on: OnEvent) -> Result<Loaded, Error> {
    let dir = ksamods_store::paths::index_cache_dir().map_err(Error::NoAppDir)?;
    let loaded = ksamods_index::load(
        &Cache::new(dir),
        &ksamods_index::agent(),
        ksamods_index::DEFAULT_URL,
        policy,
    )?;
    if let Some(error) = &loaded.stale_because {
        tracing::warn!(%error, "index refresh failed; using the cached copy");
        on(Event::IndexStale(error.to_string()));
    }
    Ok(loaded)
}

/// Every game found, also through the config of a loader installed by hand;
/// the loaders and their configs come from the cached index.
pub fn detect() -> Vec<(Found, Game)> {
    let hints: Vec<LoaderHint> = cached_index()
        .iter()
        .flat_map(|i| &i.listings)
        .filter_map(|l| {
            let configure = l.authored.as_ref()?.provides.as_ref()?.configure.clone()?;
            Some(LoaderHint {
                folder: l.id.clone(),
                configure,
            })
        })
        .collect();
    ksamods_game::detect_with(&hints)
}

/// The game commands work with: the one in settings, otherwise the newest
/// found. `None` when there's none, or the set folder lost it.
pub fn game(settings: &Settings) -> Option<Game> {
    match &settings.game_dir {
        Some(dir) => Game::open(dir),
        None => detect().into_iter().next().map(|(_, g)| g),
    }
}

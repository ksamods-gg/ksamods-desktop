//! Settings and library access shared by the commands, with store errors
//! turned into what happened and what to do next.

use std::path::PathBuf;

use ksamods_ops::{Error as OpsError, Event};
use ksamods_store::Error;
use ksamods_store::instance::Instance;
use ksamods_store::library::Library;
use ksamods_store::settings::Settings;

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
    ksamods_ops::text::store_error(error)
}

pub fn load_settings() -> Result<(Settings, PathBuf), Reported> {
    ksamods_ops::env::load_settings().map_err(ops_failed)
}

pub fn save_settings(settings: &Settings, path: &std::path::Path) -> Result<(), Reported> {
    settings.save(path).map_err(store_failed)
}

pub fn library_dir(settings: &Settings) -> Result<PathBuf, Reported> {
    ksamods_ops::env::library_dir(settings).map_err(ops_failed)
}

pub fn library(settings: &Settings) -> Result<Library, Reported> {
    ksamods_ops::env::library(settings).map_err(ops_failed)
}

pub use ksamods_ops::env::detect;

/// The instance named by `--instance`, or the active one.
pub fn instance(
    settings: &Settings,
    library: &Library,
    name: Option<&str>,
) -> Result<Instance, Reported> {
    ksamods_ops::env::instance(settings, library, name).map_err(ops_failed)
}

/// Says what went wrong and what to do next.
pub fn ops_failed(error: OpsError) -> Reported {
    tracing::error!(%error, "operation failed");
    fail(ksamods_ops::text::error(&error))
}

/// Prints progress and side notes from an operation.
pub fn print_event(event: Event) {
    match ksamods_ops::text::event(&event) {
        Some((text, true)) => eprintln!("{text}"),
        Some((text, false)) => println!("{text}"),
        None => {}
    }
}

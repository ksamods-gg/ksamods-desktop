//! Settings and library access shared by the commands, with store errors
//! turned into what happened and what to do next.

use std::path::PathBuf;

use ksamods_core::loader::Problem;
use ksamods_core::names::NameProblem;
use ksamods_ops::{Error as OpsError, Event, FetchError};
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
    match error {
        OpsError::NoAppDir(error) => fail(t!("error.no_app_dir", error = error)),
        OpsError::Index(e) => fail(crate::index_cmds::describe(&e)),
        OpsError::Store(e) => fail(describe(&e)),
        OpsError::NoActiveInstance => fail(t!("instance.none_active")),
        OpsError::NotInstalled(id) => fail(t!("plan.b_not_installed", id = id)),
        OpsError::NoGame => fail(t!("launch.no_game")),
        OpsError::Fetch(failures) => {
            for f in &failures {
                match f {
                    FetchError::Download { id, error } => eprintln!(
                        "{}",
                        t!(
                            "plan.download_failed",
                            id = id,
                            reason = crate::index_cmds::describe(error)
                        )
                    ),
                    FetchError::Unpack { id, error } => {
                        eprintln!(
                            "{}",
                            t!("plan.unpack_failed", id = id, reason = describe(error))
                        )
                    }
                }
            }
            fail(t!("plan.fetch_failed"))
        }
        OpsError::Loader(problem) => fail(describe_loader(&problem)),
        OpsError::Launch { loader, error } => {
            fail(t!("launch.err_prepare", id = loader, reason = error))
        }
        OpsError::Running(name) => fail(t!("launch.running", name = name)),
    }
}

pub fn describe_loader(p: &Problem) -> String {
    match p {
        Problem::TwoLoaders { a, a_by, b, b_by } => {
            t!("launch.two_loaders", a = a, a_by = a_by, b = b, b_by = b_by)
        }
        Problem::NotInIndex { id } if id.is_empty() => t!("launch.no_loader_listed"),
        Problem::NotInIndex { id } => t!("launch.loader_not_in_index", id = id),
        Problem::NoRelease { id, range } => t!(
            "launch.no_loader_release",
            id = id,
            min = range.min.as_deref().unwrap_or("-"),
            max = range.max.as_deref().unwrap_or("-")
        ),
        Problem::Undescribed { id } => t!("launch.undescribed", id = id),
        Problem::NoInstanceSupport { id } => t!("launch.no_instance_support", id = id),
    }
    .to_string()
}

/// Prints progress and side notes from an operation.
pub fn print_event(event: Event) {
    let size = |bytes: u64| match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1 << 20) as f64),
        b => format!("{} KB", b.div_ceil(1 << 10)),
    };
    match event {
        Event::Downloading {
            id,
            version,
            size: s,
        } => {
            println!(
                "{}",
                t!(
                    "plan.downloading",
                    id = id,
                    version = version,
                    size = size(s)
                )
            )
        }
        Event::Downloaded { .. } => {}
        Event::IndexStale(reason) => eprintln!("{}", t!("index.stale", reason = reason)),
        Event::NoGame => eprintln!("{}", t!("plan.no_game")),
        Event::LoaderPinned { id, version } => {
            println!("{}", t!("launch.loader_pinned", id = id, version = version))
        }
        Event::Settled { minutes } => println!("{}", t!("launch.settled", minutes = minutes)),
        Event::Started { .. } => {}
        Event::BrokeOut { id, instances } => {
            println!(
                "{}",
                t!(
                    "launch.broke_out",
                    id = id,
                    instances = instances.join(", ")
                )
            )
        }
        Event::BreakOutFailed { id, error } => {
            eprintln!("{}", t!("launch.break_out_failed", id = id, reason = error))
        }
    }
}

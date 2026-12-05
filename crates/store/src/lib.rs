//! Filesystem: app folders, logging, settings, the library and its instances;
//! later the shared mod store and backups.

mod error;
pub mod fsutil;
pub mod instance;
pub mod library;
pub mod logging;
pub mod paths;
pub mod settings;

pub use error::Error;

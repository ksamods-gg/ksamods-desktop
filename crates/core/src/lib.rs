//! Domain types, search, channels, game compatibility and the resolver.
//! No I/O and no async.

/// For comparing versions the way the resolver does.
pub use semver;

pub mod channel;
pub mod compat;
pub mod deeplink;
pub mod game_version;
pub mod loader;
pub mod model;
pub mod names;
pub mod resolve;
pub mod search;

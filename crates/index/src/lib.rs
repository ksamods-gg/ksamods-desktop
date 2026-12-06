//! Fetch, cache and parse the index snapshot (RFC 0033's fetch contract).

mod cache;
pub mod download;
mod parse;

use std::path::PathBuf;
use std::time::Duration;

pub use cache::{Cache, Meta, Refresh};
pub use parse::parse;

use ksamods_core::model::Index;

/// The snapshot address. RFC 0033 makes it configuration, so callers may pass another.
pub const DEFAULT_URL: &str = "https://ksamodding.github.io/content-index-releases/v1/index.json";
/// The vehicle and save snapshots published next to the main one (RFC 0094).
pub const VEHICLES_URL: &str =
    "https://ksamodding.github.io/content-index-releases/v1/snapshot-vehicles.json";
pub const SAVES_URL: &str =
    "https://ksamodding.github.io/content-index-releases/v1/snapshot-saves.json";

/// How old a cached index may be before a command that wants fresh data refreshes it.
pub const MAX_AGE: Duration = Duration::from_secs(15 * 60);

/// The HTTP client every network call goes through. ureq has no timeouts by
/// default, and one stalled host must not hang a task (found in the M0 spike).
pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(60)))
        .user_agent(concat!("ksamods-desktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("couldn't reach {url}: {message}")]
    Network { url: String, message: String },
    #[error("{url} answered HTTP {status}")]
    Status { url: String, status: u16 },
    #[error("couldn't read or write {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("the index isn't valid: {0}")]
    Invalid(String),
    #[error("the index uses snapshot format {0}, which this version doesn't read")]
    UnsupportedSnapshot(u32),
    #[error("there's no cached index yet")]
    NoCache,
    #[error(
        "the file from {url} isn't the one the index lists (sha256 {actual}, expected {expected})"
    )]
    Checksum {
        url: String,
        expected: String,
        actual: String,
    },
}

/// When to go to the network before reading the cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// Never; fail with [`Error::NoCache`] if nothing is cached.
    Offline,
    /// When the cache is missing or older than this.
    IfOlderThan(Duration),
    /// Every time (a conditional request, so unchanged costs one 304).
    Always,
}

/// The index, plus the refresh error when a cached copy had to stand in.
pub struct Loaded {
    pub index: Index,
    pub refresh: Option<Refresh>,
    pub stale_because: Option<Error>,
}

/// Refreshes as `policy` says, then reads the cache. A failed refresh with a
/// usable cache still succeeds, with the failure in `stale_because`.
pub fn load(
    cache: &Cache,
    agent: &ureq::Agent,
    url: &str,
    policy: Policy,
) -> Result<Loaded, Error> {
    let wants_refresh = match policy {
        Policy::Offline => false,
        Policy::Always => true,
        Policy::IfOlderThan(max) => cache.age().is_none_or(|age| age > max),
    };
    let (refresh, stale_because) = if wants_refresh {
        match cache.refresh(agent, url) {
            Ok(r) => (Some(r), None),
            Err(error) if cache.meta().is_some() => (None, Some(error)),
            Err(error) => return Err(error),
        }
    } else {
        (None, None)
    };
    Ok(Loaded {
        index: cache.read()?,
        refresh,
        stale_because,
    })
}

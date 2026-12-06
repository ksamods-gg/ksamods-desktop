//! Vehicles and saves from the index (RFC 0085, 0094): their listings, and
//! installing one into an instance with the mods it needs.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ksamods_core::model::{Index, Listing};
use ksamods_core::resolve::{self, Choices, Plan};
use ksamods_index::{Cache, Policy};
use ksamods_store::instance::{self, SharedEntry};
use ksamods_store::user_data::{self, Entry, Kind};

use crate::mods::{Unpack, fetch_one, target};
use crate::{Error, OnEvent, launch, share};

fn snapshot(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Vehicle => ("snapshot-vehicles", ksamods_index::VEHICLES_URL),
        Kind::Save => ("snapshot-saves", ksamods_index::SAVES_URL),
    }
}

/// The type name in listings and host paths.
pub fn type_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Vehicle => "vehicle",
        Kind::Save => "save",
    }
}

/// The vehicle or save listings, from their own snapshot next to the main
/// index, refreshed as `policy` says.
pub fn load(kind: Kind, policy: Policy) -> Result<Vec<Listing>, Error> {
    let dir = ksamods_store::paths::index_cache_dir().map_err(Error::NoAppDir)?;
    let (name, url) = snapshot(kind);
    let loaded = ksamods_index::load(
        &Cache::named(dir, name),
        &ksamods_index::agent(),
        url,
        policy,
    )?;
    if let Some(error) = &loaded.stale_because {
        tracing::warn!(%error, "{name} refresh failed; using the cached copy");
    }
    Ok(take(loaded.index, kind))
}

fn take(index: Index, kind: Kind) -> Vec<Listing> {
    let all = match kind {
        Kind::Vehicle => index.vehicles,
        Kind::Save => index.saves,
    };
    all.into_iter().filter(|l| !l.is_delisted()).collect()
}

pub fn find<'a>(listings: &'a [Listing], id: &str) -> Result<&'a Listing, Error> {
    listings
        .iter()
        .find(|l| l.id.eq_ignore_ascii_case(id))
        .ok_or_else(|| Error::NoListing(id.to_string()))
}

/// Whether `name` can be used for a new vehicle or save in the instance:
/// the game's name rule, and not in use (RFC 0085 install step 4).
pub fn check_name(instance: Option<&str>, kind: Kind, name: &str) -> Result<(), Error> {
    let t = target(instance, false, &|_| {})?;
    free(&t.instance.dir, kind, name)
}

fn free(root: &Path, kind: Kind, name: &str) -> Result<(), Error> {
    ksamods_core::names::check_user_data(name)
        .map_err(|p| Error::Store(ksamods_store::Error::Name(p)))?;
    if user_data::taken(root, kind, name) {
        return Err(Error::Store(ksamods_store::Error::UserDataExists(
            name.to_string(),
        )));
    }
    Ok(())
}

/// The name a release installs as (`install.folder`).
pub fn own_name(listing: &Listing) -> String {
    listing
        .releases
        .iter()
        .rev()
        .find_map(|r| r.install.as_ref()?.folder.clone())
        .or_else(|| listing.authored.as_ref().map(|a| a.name.clone()))
        .unwrap_or_else(|| listing.id.clone())
}

/// What [`install`] did.
pub struct Installed {
    pub instance: String,
    pub entry: Entry,
    pub version: String,
    /// The mods it planned for the vehicle or save, already run.
    pub plan: Plan,
}

/// Installs a vehicle or save into the instance (RFC 0085 "Install, update
/// and uninstall"): plans and installs the mods it needs (a mod the index
/// lacks is a note, not a stop), then downloads it, checks it, and moves it
/// into place as `as_name` or its own name. Refuses a name already in use,
/// so it never replaces the player's own vehicle or save.
pub fn install(
    instance: Option<&str>,
    kind: Kind,
    index: &Index,
    listing: &Listing,
    version: Option<&str>,
    as_name: Option<&str>,
    on: OnEvent,
) -> Result<Installed, Error> {
    let mut t = target(instance, true, on)?;
    if launch::running(&t.instance) {
        return Err(Error::Running(t.instance.name));
    }
    let installed = t.installed();
    let ctx = t.context(index, &installed);
    let release =
        resolve::pick_release(&ctx, listing, version).map_err(|b| Error::Blocked(vec![b]))?;
    let own_name = release
        .install
        .as_ref()
        .and_then(|i| i.folder.clone())
        .or_else(|| listing.authored.as_ref().map(|a| a.name.clone()))
        .unwrap_or_else(|| listing.id.clone());
    let name = as_name.unwrap_or(&own_name).to_string();
    free(&t.instance.dir, kind, &name)?;
    let plan = resolve::install_needs(&ctx, listing, release, &Choices::default());
    if !plan.can_run() {
        return Err(Error::Blocked(plan.blockers.clone()));
    }
    if !plan.steps.is_empty() {
        t.run(index, &plan, on)?;
    }

    // Unpacked beside the store, on the library's volume and outside
    // `Vehicles` and `saves`, then moved into place in one step.
    let staging = t
        .library
        .store_dir()
        .join(".user-data")
        .join(type_name(kind));
    let agent = ksamods_index::download::agent();
    let unpack = Unpack::UserData { file: kind.file() };
    let (staged, sha256) = fetch_one(&staging, &agent, &listing.id, release, unpack, on)
        .map_err(|e| Error::Fetch(vec![e]))?;
    let mut snapshot = staged.as_os_str().to_os_string();
    snapshot.push(".snapshot");
    let _ = std::fs::remove_file(snapshot);
    let entry = user_data::place(&staged, &t.instance.dir, kind, &name)?;
    if let Some(parent) = staged.parent() {
        let _ = std::fs::remove_dir(parent);
    }

    let mut files = BTreeMap::new();
    hash_files(&entry.dir, &entry.dir, &mut files);
    t.instance.file.shared.push(SharedEntry {
        kind: type_name(kind).into(),
        id: listing.id.clone(),
        version: release.version.clone(),
        folder: entry.name.clone(),
        files,
    });
    t.instance
        .file
        .save(&t.instance.dir.join(instance::FILE_NAME))?;
    tracing::info!(
        id = listing.id,
        version = release.version,
        sha256,
        "installed"
    );
    count_install(kind, &listing.id, &release.version, &release.download.url);
    Ok(Installed {
        instance: t.instance.name,
        entry,
        version: release.version.clone(),
        plan,
    })
}

fn hash_files(base: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_dir() {
            hash_files(base, &path, out);
        } else if let Ok(sha) = ksamods_index::download::sha256_file(&path) {
            let rel = path.strip_prefix(base).unwrap_or(&path);
            out.insert(rel.to_string_lossy().replace('\\', "/"), sha);
        }
    }
}

/// Set when the host answered 404: no more reports this session.
static NO_COUNTER: AtomicBool = AtomicBool::new(false);

/// Tells the host about a real install (spec/share-host.md rule 36), only
/// for an archive it serves. Every failure is ignored.
fn count_install(kind: Kind, id: &str, version: &str, url: &str) {
    if NO_COUNTER.load(Ordering::Relaxed) || !share::DOWNLOADS.iter().any(|p| url.starts_with(p)) {
        return;
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .user_agent(concat!("ksamods-desktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let url = format!("{}listings/{}/{id}/downloads", share::API, type_name(kind));
    let body = serde_json::json!({ "version": version }).to_string();
    match agent
        .post(&url)
        .content_type("application/json")
        .send(body.as_bytes())
    {
        Err(ureq::Error::StatusCode(404)) => NO_COUNTER.store(true, Ordering::Relaxed),
        Err(error) => tracing::debug!(%error, "install count not sent"),
        Ok(_) => {}
    }
}

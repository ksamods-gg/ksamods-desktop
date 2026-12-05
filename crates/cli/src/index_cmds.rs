//! `refresh`, `search` and `show`: the read side of the index.

use ksamods_core::channel::{self, Channel};
use ksamods_core::model::{DependencyKind, Index, Listing, ListingStatus, Release};
use ksamods_core::search;
use ksamods_index::{Cache, Error, Loaded, Policy, Refresh};
use rust_i18n::t;
use serde::Serialize;

use crate::Reported;

const SUMMARY_WIDTH: usize = 70;

pub fn open(offline: bool, policy: Policy) -> Result<Loaded, Reported> {
    let dir = ksamods_store::paths::index_cache_dir().map_err(|error| {
        eprintln!("{}", t!("error.no_app_dir", error = error));
        Reported
    })?;
    let policy = if offline { Policy::Offline } else { policy };
    let loaded = ksamods_index::load(
        &Cache::new(dir),
        &ksamods_index::agent(),
        ksamods_index::DEFAULT_URL,
        policy,
    )
    .map_err(|error| {
        tracing::error!(%error, "loading the index failed");
        eprintln!("{}", describe(&error));
        Reported
    })?;
    if let Some(error) = &loaded.stale_because {
        tracing::warn!(%error, "index refresh failed; using the cached copy");
        eprintln!("{}", t!("index.stale", reason = describe(error)));
    }
    Ok(loaded)
}

/// What happened and what to do next, for each index error.
pub fn describe(error: &Error) -> String {
    match error {
        Error::Network { url, message } => t!("index.err_network", url = url, message = message),
        Error::Status { url, status } => t!("index.err_status", url = url, status = status),
        Error::Io { path, source } => t!("index.err_io", path = path.display(), error = source),
        Error::Invalid(message) => t!("index.err_invalid", message = message),
        Error::UnsupportedSnapshot(version) => t!("index.err_snapshot", version = version),
        Error::NoCache => t!("index.err_no_cache"),
        Error::Checksum {
            url,
            expected,
            actual,
        } => t!(
            "index.err_checksum",
            url = url,
            expected = expected,
            actual = actual
        ),
    }
    .to_string()
}

pub fn refresh(offline: bool) -> Result<(), Reported> {
    if offline {
        eprintln!("{}", t!("index.refresh_offline"));
        return Err(Reported);
    }
    let loaded = open(false, Policy::Always)?;
    let count = loaded
        .index
        .listings
        .iter()
        .filter(|l| !l.is_delisted())
        .count();
    match loaded.refresh {
        Some(Refresh::Updated) => println!("{}", t!("index.updated", count = count)),
        Some(Refresh::NotModified) => println!("{}", t!("index.not_modified", count = count)),
        None => return Err(Reported),
    }
    report_unreadable(&loaded.index);
    Ok(())
}

fn report_unreadable(index: &Index) {
    if !index.unreadable.is_empty() {
        for entry in &index.unreadable {
            tracing::warn!(id = ?entry.id, error = %entry.error, "unreadable index entry");
        }
        eprintln!("{}", t!("index.unreadable", count = index.unreadable.len()));
    }
}

#[derive(Serialize)]
struct SearchHit<'a> {
    id: &'a str,
    name: &'a str,
    #[serde(rename = "abstract")]
    summary: &'a str,
    authors: &'a [String],
    tags: &'a [String],
    latest: Option<&'a str>,
    downloads: Option<u64>,
}

pub fn search(
    query: &str,
    channel: Option<Channel>,
    json: bool,
    offline: bool,
) -> Result<(), Reported> {
    let channel = match channel {
        Some(c) => c,
        None => crate::setup::load_settings()?.0.channel,
    };
    let loaded = open(offline, Policy::IfOlderThan(ksamods_index::MAX_AGE))?;
    let hits = search::search(&loaded.index, query);

    if json {
        let hits: Vec<SearchHit> = hits
            .iter()
            .filter_map(|l| {
                let a = l.authored.as_ref()?;
                Some(SearchHit {
                    id: &l.id,
                    name: &a.name,
                    summary: &a.summary,
                    authors: &a.authors,
                    tags: &a.tags,
                    latest: channel::latest(l, channel).map(|r| r.version.as_str()),
                    downloads: l.downloads.as_ref().map(|d| d.total),
                })
            })
            .collect();
        print_json(&hits);
        return Ok(());
    }

    if hits.is_empty() {
        println!("{}", t!("search.none", query = query));
        return Ok(());
    }
    let id_width = hits.iter().map(|l| l.id.chars().count()).max().unwrap_or(0);
    let versions: Vec<String> = hits
        .iter()
        .map(|l| channel::latest(l, channel).map_or_else(|| "-".to_string(), |r| r.version.clone()))
        .collect();
    let version_width = versions
        .iter()
        .map(|v| v.chars().count())
        .max()
        .unwrap_or(0);
    for (listing, version) in hits.iter().zip(&versions) {
        let summary = listing.authored.as_ref().map_or("", |a| a.summary.as_str());
        println!(
            "{:id_width$}  {:version_width$}  {}",
            listing.id,
            version,
            truncate(summary, SUMMARY_WIDTH)
        );
    }
    println!(
        "{}",
        t!("search.count", count = hits.len(), channel = channel)
    );
    Ok(())
}

#[derive(Serialize)]
struct ShowJson<'a> {
    listing: &'a Listing,
    latest: Latest<'a>,
}

#[derive(Serialize)]
struct Latest<'a> {
    stable: Option<&'a str>,
    testing: Option<&'a str>,
    dev: Option<&'a str>,
}

pub fn show(id: &str, json: bool, offline: bool) -> Result<(), Reported> {
    let loaded = open(offline, Policy::IfOlderThan(ksamods_index::MAX_AGE))?;
    let Some(listing) = loaded.index.listing(id) else {
        eprintln!("{}", t!("show.not_found", id = id));
        return Err(Reported);
    };
    let latest = |c| channel::latest(listing, c);

    if json {
        print_json(&ShowJson {
            listing,
            latest: Latest {
                stable: latest(Channel::Stable).map(|r| r.version.as_str()),
                testing: latest(Channel::Testing).map(|r| r.version.as_str()),
                dev: latest(Channel::Dev).map(|r| r.version.as_str()),
            },
        });
        return Ok(());
    }

    if let Some(status) = &listing.index_status {
        let state = format!("{:?}", status.state).to_lowercase();
        println!(
            "{}",
            t!("show.index_status", id = listing.id, state = state)
        );
        if let Some(reason) = &status.reason {
            println!("  {reason}");
        }
    }
    let Some(a) = &listing.authored else {
        return Ok(());
    };

    println!("{} ({})", a.name, listing.id);
    println!("  {}", a.summary);
    println!();
    let mut facts = vec![t!("show.authors", authors = a.authors.join(", ")).to_string()];
    if let Some(license) = &a.license {
        facts.push(t!("show.license", license = license).to_string());
    }
    if let Some(downloads) = &listing.downloads {
        facts.push(t!("show.downloads", count = downloads.total).to_string());
    }
    println!("{}", facts.join("  ·  "));
    if a.status == Some(ListingStatus::Deprecated) {
        match &a.superseded_by {
            Some(next) => println!("{}", t!("show.deprecated_by", id = next)),
            None => println!("{}", t!("show.deprecated")),
        }
    }
    if !a.tags.is_empty() {
        println!("{}", t!("show.tags", tags = a.tags.join(", ")));
    }

    println!();
    for c in Channel::ALL {
        let version = latest(c).map_or_else(|| "-".to_string(), describe_release);
        println!(
            "{}",
            t!("show.latest", channel = format!("{c:8}"), version = version)
        );
    }
    let yanked = listing.releases.iter().filter(|r| r.yanked).count();
    if yanked > 0 {
        println!("{}", t!("show.yanked", count = yanked));
    }

    // Compatibility, loader and dependencies are per release (RFC 0031); show
    // the newest one on any channel so nothing is hidden.
    if let Some(release) = latest(Channel::Stable).or_else(|| latest(Channel::Dev)) {
        println!();
        println!("{}", t!("show.release_heading", version = release.version));
        if let Some(min) = &release.game_min {
            match &release.game_max {
                Some(max) => println!("{}", t!("show.game_range", min = min, max = max)),
                None => println!("{}", t!("show.game_min", min = min)),
            }
        }
        if let Some(os) = &release.os {
            println!("{}", t!("show.os", os = os.join(", ")));
        }
        if let Some(loader) = &release.loader {
            println!(
                "{}",
                t!(
                    "show.loader",
                    id = loader.id,
                    bounds = bounds(Some(&loader.min), loader.max.as_ref())
                )
            );
        }
        for dep in &release.dependencies {
            let target = match &dep.id {
                Some(id) => format!("{id} {}", bounds(dep.min.as_ref(), dep.max.as_ref())),
                None => dep
                    .any_of
                    .iter()
                    .map(|alt| format!("{} {}", alt.id, bounds(alt.min.as_ref(), alt.max.as_ref())))
                    .collect::<Vec<_>>()
                    .join(&format!(" {} ", t!("show.or"))),
            };
            println!("  {:10}  {}", kind_label(dep.kind), target.trim());
        }
    }

    if !a.links.is_empty() {
        println!();
        let width = a.links.keys().map(|k| k.chars().count()).max().unwrap_or(0);
        for (name, url) in &a.links {
            println!("  {name:width$}  {url}");
        }
    }
    Ok(())
}

fn describe_release(release: &Release) -> String {
    let mut text = release.version.clone();
    if let Some(date) = &release.release_date {
        text.push_str(&format!(" ({})", date.get(..10).unwrap_or(date)));
    }
    if release.download.unavailable_since.is_some() {
        text.push_str(&format!(" {}", t!("show.unavailable")));
    }
    text
}

fn bounds(min: Option<&String>, max: Option<&String>) -> String {
    match (min, max) {
        (Some(min), Some(max)) => format!(">= {min}, <= {max}"),
        (Some(min), None) => format!(">= {min}"),
        (None, Some(max)) => format!("<= {max}"),
        (None, None) => String::new(),
    }
}

fn kind_label(kind: DependencyKind) -> String {
    match kind {
        DependencyKind::Required => t!("dep.required"),
        DependencyKind::Optional => t!("dep.optional"),
        DependencyKind::Recommends => t!("dep.recommends"),
        DependencyKind::Suggests => t!("dep.suggests"),
        DependencyKind::Conflict => t!("dep.conflict"),
        DependencyKind::Unknown => t!("dep.unknown"),
    }
    .to_string()
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(max - 1).collect();
    cut.push('…');
    cut
}

fn print_json(value: &impl Serialize) {
    println!(
        "{}",
        serde_json::to_string_pretty(value).expect("index types serialize")
    );
}

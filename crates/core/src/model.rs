//! The content index snapshot as clients see it (RFC 0033), with listings,
//! releases and packs from RFC 0031. Only fields the client acts on are typed;
//! serde ignores the rest, and unknown enum values become `Unknown` instead of
//! failing (RFC 0031: unknown metadata renders as unknown, never dropped).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The only snapshot format this client reads.
pub const SNAPSHOT_VERSION: u32 = 1;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Index {
    pub sources: Sources,
    pub listings: Vec<Listing>,
    pub packs: Vec<Pack>,
    /// From `snapshot-vehicles.json` and `snapshot-saves.json` (RFC 0094),
    /// loaded on their own; empty in the main snapshot.
    pub vehicles: Vec<Listing>,
    pub saves: Vec<Listing>,
    pub game_versions: Vec<String>,
    /// Listings that were in the snapshot but couldn't be read by this client.
    pub unreadable: Vec<Unreadable>,
}

impl Index {
    /// Ids compare case-insensitively (RFC 0031).
    pub fn listing(&self, id: &str) -> Option<&Listing> {
        self.listings.iter().find(|l| l.id.eq_ignore_ascii_case(id))
    }

    pub fn pack(&self, id: &str) -> Option<&Pack> {
        self.packs.iter().find(|p| p.id.eq_ignore_ascii_case(id))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Sources {
    pub authored: Option<Source>,
    pub generated: Option<Source>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub repository: String,
    pub commit: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Unreadable {
    pub id: Option<String>,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Listing {
    pub id: String,
    /// The index's own voice about the listing (RFC 0033). A delisted listing
    /// is a tombstone: it has a status but no `authored` and no releases.
    #[serde(default)]
    pub index_status: Option<IndexStatus>,
    #[serde(default)]
    pub authored: Option<Authored>,
    #[serde(default)]
    pub releases: Vec<Release>,
    #[serde(default)]
    pub downloads: Option<Downloads>,
    #[serde(default)]
    pub listed_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
}

impl Listing {
    pub fn is_delisted(&self) -> bool {
        matches!(
            self.index_status,
            Some(IndexStatus {
                state: IndexState::Delisted,
                ..
            })
        )
    }

    pub fn name(&self) -> &str {
        self.authored.as_ref().map_or(&self.id, |a| &a.name)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexStatus {
    pub state: IndexState,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub since: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IndexState {
    Delisted,
    Disputed,
    Retracted,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ContentType {
    Mod,
    ModLoader,
    Modpack,
    /// RFC 0085, in `snapshot-vehicles.json`.
    Vehicle,
    /// RFC 0085, in `snapshot-saves.json`.
    Save,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Authored {
    pub spec_version: u32,
    pub id: String,
    #[serde(rename = "type")]
    pub content_type: ContentType,
    pub name: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(rename = "abstract", default)]
    pub summary: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub status: Option<ListingStatus>,
    #[serde(default)]
    pub superseded_by: Option<String>,
    #[serde(default)]
    pub links: BTreeMap<String, String>,
    #[serde(default)]
    pub compatibility: Option<Compatibility>,
    #[serde(default)]
    pub loader: Option<LoaderBound>,
    #[serde(default)]
    pub images: Option<Images>,
    /// What a `mod-loader` offers (RFC 0035, 0049, 0067). Read live from the
    /// listing at every launch, never from a release.
    #[serde(default)]
    pub provides: Option<Provides>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Provides {
    /// Relative to the loader's install folder; the working directory too.
    #[serde(default)]
    pub launch: Option<String>,
    #[serde(default)]
    pub content_dir: Option<String>,
    #[serde(default)]
    pub configure: Option<Configure>,
    #[serde(default)]
    pub instance: Option<InstanceHandover>,
    /// Per-platform start, keyed `windows`, `linux`, `macos` (RFC 0067).
    #[serde(default)]
    pub platform: BTreeMap<String, PlatformLaunch>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Configure {
    pub file: String,
    /// `json` or `toml`.
    pub format: String,
    /// Dot-separated key that gets the game folder's absolute path.
    #[serde(default)]
    pub game_path: Option<String>,
}

/// How the loader is told which instance to run (RFC 0049).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceHandover {
    #[serde(default)]
    pub flag: Option<String>,
    #[serde(default)]
    pub variable: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformLaunch {
    pub launch: String,
    /// `dotnet`: start the runtime with `launch` as its first argument.
    #[serde(default)]
    pub runtime: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ListingStatus {
    Active,
    Deprecated,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Compatibility {
    pub game_min: String,
    #[serde(default)]
    pub game_max: Option<String>,
    #[serde(default)]
    pub os: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoaderBound {
    pub id: String,
    pub min: String,
    #[serde(default)]
    pub max: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Images {
    #[serde(default)]
    pub icon: Option<Image>,
    #[serde(default)]
    pub description: Vec<Image>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Image {
    /// What a description's `ksa-image:<id>` refers to (RFC 0058); icons have none.
    #[serde(default)]
    pub id: Option<String>,
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
    pub spec_version: u32,
    pub id: String,
    #[serde(rename = "type")]
    pub content_type: ContentType,
    /// SemVer 2.0.0 per RFC 0031; kept as text so a version this client can't
    /// parse still shows up. See [`Release::semver`].
    pub version: String,
    pub release_status: ReleaseStatus,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub game_min: Option<String>,
    #[serde(default)]
    pub game_min_revision: Option<u64>,
    #[serde(default)]
    pub game_max: Option<String>,
    #[serde(default)]
    pub game_max_revision: Option<u64>,
    #[serde(default)]
    pub os: Option<Vec<String>>,
    pub download: Download,
    /// Per-platform archives (RFC 0112), keyed by `windows`, `linux`, `macos`.
    #[serde(default)]
    pub platform_downloads: BTreeMap<String, PlatformDownload>,
    #[serde(default)]
    pub install_size: Option<u64>,
    #[serde(default)]
    pub install: Option<Install>,
    #[serde(default)]
    pub loader: Option<LoaderBound>,
    #[serde(default)]
    pub dependencies: Vec<Dependency>,
    #[serde(default)]
    pub changelog: Option<String>,
    /// The release notes themselves, as Markdown, when the index has them.
    #[serde(default)]
    pub changelog_text: Option<String>,
    #[serde(default)]
    pub yanked: bool,
    #[serde(default)]
    pub yanked_reason: Option<String>,
}

impl Release {
    pub fn semver(&self) -> Option<semver::Version> {
        semver::Version::parse(&self.version).ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReleaseStatus {
    Stable,
    Testing,
    Dev,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Download {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub mirrors: Vec<String>,
    /// Set when the watcher found the archive gone from every host (RFC 0078).
    #[serde(default)]
    pub unavailable_since: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformDownload {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub install_size: Option<u64>,
    /// RFC 0112: the gone mark of RFC 0078 applies to each entry on its own.
    #[serde(default)]
    pub unavailable_since: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Install {
    #[serde(default)]
    pub root: Option<String>,
    #[serde(default)]
    pub derived: bool,
    /// RFC 0035 anchor; absent means the type's default (`mods` for a mod).
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    /// A vehicle's or save's folder: the `name` in its `meta.toml` (RFC 0085).
    #[serde(default)]
    pub folder: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dependency {
    /// Absent when the entry is an `any_of` set.
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub any_of: Vec<Alternative>,
    pub kind: DependencyKind,
    #[serde(default)]
    pub min: Option<String>,
    #[serde(default)]
    pub max: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Alternative {
    pub id: String,
    #[serde(default)]
    pub min: Option<String>,
    #[serde(default)]
    pub max: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DependencyKind {
    Required,
    Optional,
    Recommends,
    Suggests,
    Conflict,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Downloads {
    #[serde(default)]
    pub total: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pack {
    pub id: String,
    /// Descending by SemVer precedence (snapshot spec); absent on a tombstone.
    #[serde(default)]
    pub versions: Vec<PackVersion>,
    #[serde(default)]
    pub index_status: Option<IndexStatus>,
}

impl Pack {
    pub fn is_delisted(&self) -> bool {
        matches!(&self.index_status, Some(s) if s.state == IndexState::Delisted)
    }

    /// The newest version that isn't retracted.
    pub fn newest(&self) -> Option<&PackVersion> {
        self.versions.iter().find(|v| !v.is_retracted())
    }

    pub fn version(&self, version: &str) -> Option<&PackVersion> {
        let version = version.trim_start_matches('v');
        self.versions.iter().find(|v| v.authored.version == version)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackVersion {
    pub authored: PackAuthored,
    /// Set when a steward retracted this version (RFC 0080).
    #[serde(default)]
    pub index_status: Option<IndexStatus>,
}

impl PackVersion {
    pub fn is_retracted(&self) -> bool {
        matches!(&self.index_status, Some(s) if s.state == IndexState::Retracted)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackAuthored {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(rename = "abstract", default)]
    pub summary: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub released_at: Option<String>,
    #[serde(default)]
    pub mods: Vec<PackMember>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackMember {
    pub id: String,
    pub version: String,
}

/// Builders for tests in this crate and in the crates above it.
#[doc(hidden)]
pub mod test_support {
    use super::*;

    pub fn release(version: &str, status: ReleaseStatus) -> Release {
        Release {
            spec_version: 1,
            id: "A".into(),
            content_type: ContentType::Mod,
            version: version.into(),
            release_status: status,
            release_date: None,
            game_min: None,
            game_min_revision: None,
            game_max: None,
            game_max_revision: None,
            os: None,
            download: Download {
                url: "https://example.invalid/a.zip".into(),
                sha256: "00".into(),
                size: 1,
                content_type: None,
                mirrors: Vec::new(),
                unavailable_since: None,
            },
            platform_downloads: BTreeMap::new(),
            install_size: None,
            install: None,
            loader: None,
            dependencies: Vec::new(),
            changelog: None,
            changelog_text: None,
            yanked: false,
            yanked_reason: None,
        }
    }

    pub fn listing(id: &str, releases: Vec<Release>) -> Listing {
        Listing {
            id: id.into(),
            index_status: None,
            authored: Some(Authored {
                spec_version: 1,
                id: id.into(),
                content_type: ContentType::Mod,
                name: id.into(),
                authors: Vec::new(),
                summary: String::new(),
                description: None,
                license: None,
                tags: Vec::new(),
                status: None,
                superseded_by: None,
                links: BTreeMap::new(),
                compatibility: None,
                loader: None,
                images: None,
                provides: None,
            }),
            releases,
            downloads: None,
            listed_at: None,
            updated_at: None,
        }
    }
}

//! Install and remove plans: what changes in an instance, and why, before
//! anything runs. Dependency kinds follow RFC 0031, compatibility RFC 0091,
//! releases gone from their host RFC 0078.
//!
//! ponytail: greedy, no backtracking. Each mod gets the newest release that
//! fits the bounds known when it's first reached, and every bound is checked
//! once more at the end; a clash is reported, not searched around. Enough for
//! an index with few bounded dependencies; add backtracking if real plans fail.

use std::collections::{BTreeMap, VecDeque};

use semver::Version;
use serde::Serialize;

use crate::channel::Channel;
use crate::compat::{self, Compat};
use crate::model::{
    ContentType, Dependency, DependencyKind, Index, Listing, ListingStatus, PackVersion, Release,
};

/// One installed mod, as the instance records it.
#[derive(Debug, Clone)]
pub struct Installed {
    pub version: String,
    pub pinned: bool,
    /// Put there by the instance's pack at the version it pins (M6).
    pub from_pack: bool,
}

pub struct Context<'a> {
    pub index: &'a Index,
    /// Keyed by listing id.
    pub installed: &'a BTreeMap<String, Installed>,
    pub channel: Channel,
    /// The installed game's revision, if a game was found.
    pub game_revision: Option<u64>,
    /// `std::env::consts::OS`: `windows`, `linux`, `macos`.
    pub os: &'a str,
}

/// What the user picked beyond the defaults.
#[derive(Debug, Default)]
pub struct Choices {
    /// Optional and suggested mods to install too.
    pub with: Vec<String>,
    /// Recommended mods to leave out.
    pub without: Vec<String>,
    /// Remove installed mods that conflict with the new ones, instead of stopping.
    pub remove_conflicting: bool,
}

/// `id`, or `id@version` for one exact release.
#[derive(Debug, Clone)]
pub struct Want {
    pub id: String,
    pub version: Option<String>,
}

impl Want {
    pub fn parse(text: &str) -> Want {
        match text.split_once('@') {
            Some((id, version)) => Want {
                id: id.to_string(),
                version: Some(version.trim_start_matches('v').to_string()),
            },
            None => Want {
                id: text.to_string(),
                version: None,
            },
        }
    }
}

#[derive(Debug, Default, Serialize)]
pub struct Plan {
    /// Removes first, then installs, dependencies before the mods needing them.
    pub steps: Vec<Step>,
    /// Shown, but the plan can run.
    pub notes: Vec<Note>,
    /// Any of these stops the plan.
    pub blockers: Vec<Blocker>,
    /// Optional, suggested and deselected recommended mods, for `--with`.
    pub extras: Vec<Extra>,
}

impl Plan {
    pub fn can_run(&self) -> bool {
        self.blockers.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Step {
    Install {
        id: String,
        version: String,
        /// The installed version this replaces.
        replaces: Option<String>,
        why: Why,
    },
    Remove {
        id: String,
        version: String,
        why: Why,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "reason", content = "of", rename_all = "snake_case")]
pub enum Why {
    Requested,
    RequiredBy(String),
    RecommendedBy(String),
    /// An optional or suggested mod of this one, picked with `--with`.
    ChosenFor(String),
    ConflictsWith(String),
    /// A member of this pack.
    Pack(String),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "note", rename_all = "snake_case")]
pub enum Note {
    AlreadyInstalled {
        id: String,
        version: String,
    },
    CompatUnknown {
        id: String,
        version: String,
    },
    /// The release names the platforms known to work, and this isn't one.
    OsUntested {
        id: String,
        version: String,
        os: Vec<String>,
    },
    Deprecated {
        id: String,
        superseded_by: Option<String>,
    },
    /// A dependency the index doesn't list (RFC 0031: warn, go on).
    NotInIndex {
        id: String,
        needed_by: String,
    },
    /// Code mods run through a loader; launching installs it (M4).
    NeedsLoader {
        id: String,
        loader: String,
        min: String,
    },
    Yanked {
        id: String,
        version: String,
        reason: Option<String>,
    },
    /// Pack: the user pinned or changed this member, so it stays as it is.
    KeptOutOfPack {
        id: String,
        version: String,
        pack_version: String,
    },
    /// Pack: the new pack version drops this mod, but `by` still needs it.
    KeptNeeded {
        id: String,
        by: String,
    },
    /// Pack: this version was retracted by the index stewards (RFC 0080).
    PackRetracted {
        id: String,
        version: String,
    },
    /// Update: asked for, and already the newest that fits.
    UpToDate {
        id: String,
        version: String,
    },
    /// Update: a newer release exists, but the mod is pinned.
    PinnedKept {
        id: String,
        version: String,
        newest: String,
    },
    /// Update: a newer release exists, but `by` needs an older one.
    HeldBack {
        id: String,
        newest: String,
        by: String,
        range: Range,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "blocker", rename_all = "snake_case")]
pub enum Blocker {
    NotFound {
        id: String,
    },
    NotInstalled {
        id: String,
    },
    /// A loader, pack or unknown type, which `install` doesn't handle.
    NotAMod {
        id: String,
        kind: ContentType,
    },
    /// The release installs somewhere other than the mods folder (RFC 0035).
    UnsupportedLayout {
        id: String,
        version: String,
    },
    NoSuchVersion {
        id: String,
        version: String,
    },
    /// No release on the channel fits; `incompatible` when only the game build ruled them out.
    NoRelease {
        id: String,
        channel: Channel,
        incompatible: bool,
    },
    Incompatible {
        id: String,
        version: String,
    },
    /// The archive is gone from its host (RFC 0078).
    Unavailable {
        id: String,
        version: String,
    },
    Unsatisfied {
        id: String,
        version: String,
        needed_by: String,
        range: Range,
    },
    Pinned {
        id: String,
        version: String,
        needed_by: String,
        range: Range,
    },
    Conflict {
        id: String,
        version: String,
        with: String,
        with_version: String,
    },
    /// Removing `id` would leave `by` without a mod it requires.
    NeededBy {
        id: String,
        by: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Extra {
    pub id: String,
    pub kind: DependencyKind,
    pub of: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Range {
    pub min: Option<String>,
    pub max: Option<String>,
}

impl Range {
    fn of(min: &Option<String>, max: &Option<String>) -> Range {
        Range {
            min: min.clone(),
            max: max.clone(),
        }
    }

    /// Inclusive SemVer bounds; a bound that doesn't parse is ignored, and a
    /// version that doesn't parse fits only an open range.
    pub fn contains(&self, version: &str) -> bool {
        let Ok(v) = Version::parse(version) else {
            return self.min.is_none() && self.max.is_none();
        };
        let bound = |b: &Option<String>| b.as_deref().and_then(|b| Version::parse(b).ok());
        bound(&self.min).is_none_or(|min| v >= min) && bound(&self.max).is_none_or(|max| v <= max)
    }
}

fn key(id: &str) -> String {
    id.to_lowercase()
}

/// A mod in the instance once the plan has run.
struct Chosen<'i> {
    id: String,
    version: String,
    release: Option<&'i Release>,
    /// Added or replaced by this plan.
    new: bool,
    pinned: bool,
}

struct Wanted {
    id: String,
    exact: Option<String>,
    range: Range,
    why: Why,
}

impl<'a> Context<'a> {
    /// Listings that can be installed; delisted tombstones count as absent.
    fn listing(&self, id: &str) -> Option<&'a Listing> {
        self.index
            .listing(id)
            .filter(|l| l.authored.is_some() && !l.is_delisted())
    }

    fn release_of(&self, id: &str, version: &str) -> Option<&'a Release> {
        self.listing(id)?
            .releases
            .iter()
            .find(|r| r.version == version)
    }

    fn chosen_now(&self) -> BTreeMap<String, Chosen<'a>> {
        self.installed
            .iter()
            .map(|(id, i)| {
                let chosen = Chosen {
                    id: id.clone(),
                    version: i.version.clone(),
                    release: self.release_of(id, &i.version),
                    new: false,
                    pinned: i.pinned,
                };
                (key(id), chosen)
            })
            .collect()
    }

    /// The newest release on the channel that fits `range`, isn't yanked or
    /// gone, and isn't incompatible with the game.
    fn pick(&self, listing: &'a Listing, range: &Range) -> Result<&'a Release, Blocker> {
        let fits = |r: &&Release| {
            !r.yanked
                && r.download.unavailable_since.is_none()
                && self.channel.accepts(r.release_status)
                && range.contains(&r.version)
        };
        let newest = |rs: Vec<&'a Release>| {
            rs.into_iter()
                .filter_map(|r| Some((r.semver()?, r)))
                .max_by(|a, b| a.0.cmp(&b.0))
                .map(|(_, r)| r)
        };
        let candidates: Vec<&Release> = listing.releases.iter().filter(fits).collect();
        let any = !candidates.is_empty();
        newest(
            candidates
                .into_iter()
                .filter(|r| compat::of(r, self.game_revision) != Compat::Incompatible)
                .collect(),
        )
        .ok_or(Blocker::NoRelease {
            id: listing.id.clone(),
            channel: self.channel,
            incompatible: any,
        })
    }

    fn exact(
        &self,
        listing: &'a Listing,
        version: &str,
        plan: &mut Plan,
    ) -> Result<&'a Release, Blocker> {
        let release = listing
            .releases
            .iter()
            .find(|r| r.version == version)
            .ok_or_else(|| Blocker::NoSuchVersion {
                id: listing.id.clone(),
                version: version.to_string(),
            })?;
        // ponytail: an archive kept from an earlier install could still serve
        // a gone release (RFC 0078); the store entry does that once it exists.
        if release.download.unavailable_since.is_some() {
            return Err(Blocker::Unavailable {
                id: listing.id.clone(),
                version: version.to_string(),
            });
        }
        if compat::of(release, self.game_revision) == Compat::Incompatible {
            return Err(Blocker::Incompatible {
                id: listing.id.clone(),
                version: version.to_string(),
            });
        }
        if release.yanked {
            plan.notes.push(Note::Yanked {
                id: listing.id.clone(),
                version: version.to_string(),
                reason: release.yanked_reason.clone(),
            });
        }
        Ok(release)
    }

    /// Notes about a release that's about to be installed.
    fn notes_for(&self, listing: &Listing, release: &Release, plan: &mut Plan) {
        let (id, version) = (listing.id.clone(), release.version.clone());
        if compat::of(release, self.game_revision) == Compat::Unknown {
            plan.notes.push(Note::CompatUnknown {
                id: id.clone(),
                version: version.clone(),
            });
        }
        if let Some(os) = &release.os
            && !os.iter().any(|o| o.eq_ignore_ascii_case(self.os))
        {
            plan.notes.push(Note::OsUntested {
                id: id.clone(),
                version,
                os: os.clone(),
            });
        }
        if let Some(a) = &listing.authored
            && a.status == Some(ListingStatus::Deprecated)
        {
            plan.notes.push(Note::Deprecated {
                id: id.clone(),
                superseded_by: a.superseded_by.clone(),
            });
        }
        if let Some(loader) = &release.loader {
            plan.notes.push(Note::NeedsLoader {
                id,
                loader: loader.id.clone(),
                min: loader.min.clone(),
            });
        }
    }
}

/// Plans installing `wants` into an instance holding `ctx.installed`.
pub fn install(ctx: &Context, wants: &[Want], choices: &Choices) -> Plan {
    install_as(ctx, wants, choices, Why::Requested)
}

/// [`install`], with `why` for the wanted mods themselves.
fn install_as(ctx: &Context, wants: &[Want], choices: &Choices, why: Why) -> Plan {
    solve(ctx, choices, |queue, _, _, _| {
        queue.extend(wants.iter().map(|w| Wanted {
            id: w.id.clone(),
            exact: w.version.clone(),
            range: Range::default(),
            why: why.clone(),
        }))
    })
}

/// The release of a vehicle or save (RFC 0085) to install: the newest that
/// fits the channel and isn't yanked or gone, or `version`.
pub fn pick_release<'a>(
    ctx: &Context<'a>,
    listing: &'a Listing,
    version: Option<&str>,
) -> Result<&'a Release, Blocker> {
    match version {
        Some(v) => ctx.exact(listing, v, &mut Plan::default()),
        None => ctx.pick(listing, &Range::default()),
    }
}

/// The mods a vehicle's or save's `release` needs (RFC 0085), planned as a
/// mod's dependencies are: required and recommended ones come along,
/// conflicts and bounds are checked. The listing itself is never a step;
/// its compatibility with the game is checked like a mod's.
pub fn install_needs(
    ctx: &Context,
    listing: &Listing,
    release: &Release,
    choices: &Choices,
) -> Plan {
    solve(ctx, choices, |queue, chosen, plan, ranges| {
        ctx.notes_for(listing, release, plan);
        for dep in &release.dependencies {
            queue_dependency(ctx, &listing.id, dep, choices, chosen, queue, plan, ranges);
        }
    })
}

/// The resolver: `seed` fills the queue, then each wanted mod is picked and
/// its own dependencies queued, until the queue is empty.
fn solve(
    ctx: &Context,
    choices: &Choices,
    seed: impl FnOnce(
        &mut VecDeque<Wanted>,
        &BTreeMap<String, Chosen>,
        &mut Plan,
        &mut Vec<(String, String, Range)>,
    ),
) -> Plan {
    let mut plan = Plan::default();
    let mut chosen = ctx.chosen_now();
    let mut order = Vec::new();
    let mut queue = VecDeque::new();
    let mut whys = BTreeMap::new();
    let mut replaces = BTreeMap::new();
    let mut ranges: Vec<(String, String, Range)> = Vec::new(); // (needed_by, id, range)
    seed(&mut queue, &chosen, &mut plan, &mut ranges);

    while let Some(w) = queue.pop_front() {
        let k = key(&w.id);
        let Some(listing) = ctx.listing(&w.id) else {
            match &w.why {
                Why::Requested => plan.blockers.push(Blocker::NotFound { id: w.id }),
                Why::RequiredBy(by)
                | Why::RecommendedBy(by)
                | Why::ChosenFor(by)
                | Why::Pack(by) => plan.notes.push(Note::NotInIndex {
                    id: w.id,
                    needed_by: by.clone(),
                }),
                Why::ConflictsWith(_) => {}
            }
            continue;
        };
        let kind = listing
            .authored
            .as_ref()
            .map_or(ContentType::Unknown, |a| a.content_type);
        if kind != ContentType::Mod {
            plan.blockers.push(Blocker::NotAMod {
                id: listing.id.clone(),
                kind,
            });
            continue;
        }

        if let Some(c) = chosen.get(&k) {
            let wrong_version = w.exact.as_ref().is_some_and(|v| *v != c.version);
            if c.new {
                if wrong_version {
                    plan.blockers.push(Blocker::NoSuchVersion {
                        id: c.id.clone(),
                        version: w.exact.unwrap_or_default(),
                    });
                }
                continue; // bounds are checked at the end
            }
            if !wrong_version && w.range.contains(&c.version) {
                if w.why == Why::Requested {
                    plan.notes.push(Note::AlreadyInstalled {
                        id: c.id.clone(),
                        version: c.version.clone(),
                    });
                }
                continue;
            }
            if c.pinned {
                let range = w.exact.clone().map_or(w.range.clone(), |v| Range {
                    min: Some(v.clone()),
                    max: Some(v),
                });
                plan.blockers.push(Blocker::Pinned {
                    id: c.id.clone(),
                    version: c.version.clone(),
                    needed_by: needed_by(&w.why),
                    range,
                });
                continue;
            }
            replaces.insert(k.clone(), c.version.clone());
        }

        let picked = match &w.exact {
            Some(v) => ctx.exact(listing, v, &mut plan),
            None => ctx.pick(listing, &w.range),
        };
        let release = match picked {
            Ok(r) => r,
            Err(b) => {
                plan.blockers.push(b);
                continue;
            }
        };
        if release
            .install
            .as_ref()
            .is_some_and(|i| i.target.as_deref().is_some_and(|t| t != "mods") || i.path.is_some())
        {
            plan.blockers.push(Blocker::UnsupportedLayout {
                id: listing.id.clone(),
                version: release.version.clone(),
            });
            continue;
        }
        ctx.notes_for(listing, release, &mut plan);
        let pinned = chosen.get(&k).is_some_and(|c| c.pinned);
        chosen.insert(
            k.clone(),
            Chosen {
                id: listing.id.clone(),
                version: release.version.clone(),
                release: Some(release),
                new: true,
                pinned,
            },
        );
        order.push(k.clone());
        whys.insert(k, w.why);

        for dep in &release.dependencies {
            queue_dependency(
                ctx,
                &listing.id,
                dep,
                choices,
                &chosen,
                &mut queue,
                &mut plan,
                &mut ranges,
            );
        }
    }

    check_bounds(&chosen, &ranges, &mut plan);
    let removed = check_conflicts(&mut chosen, choices, &whys, &mut plan);
    check_required(&chosen, &removed, &mut plan);

    for (id, version) in removed {
        plan.steps.push(Step::Remove {
            why: Why::ConflictsWith(version.1),
            id,
            version: version.0,
        });
    }
    for k in dependencies_first(&order, &chosen) {
        let c = &chosen[&k];
        plan.steps.push(Step::Install {
            id: c.id.clone(),
            version: c.version.clone(),
            replaces: replaces.get(&k).cloned(),
            why: whys[&k].clone(),
        });
    }
    plan
}

/// The new mods in an order that puts every mod after the new mods it
/// depends on. The starting order is the reverse of how they were reached,
/// which already holds for a single mod's dependencies; mods asked for
/// together (a pack) can need each other in any order.
fn dependencies_first(order: &[String], chosen: &BTreeMap<String, Chosen>) -> Vec<String> {
    fn visit(
        k: &str,
        chosen: &BTreeMap<String, Chosen>,
        new: &[String],
        out: &mut Vec<String>,
        seen: &mut Vec<String>,
    ) {
        if seen.iter().any(|s| s == k) {
            return;
        }
        seen.push(k.to_string());
        for dep in chosen[k].release.map_or(&[][..], |r| &r.dependencies[..]) {
            if matches!(dep.kind, DependencyKind::Conflict | DependencyKind::Unknown) {
                continue;
            }
            let ids = dep.id.iter().chain(dep.any_of.iter().map(|a| &a.id));
            for d in ids.map(|id| key(id)).filter(|d| new.contains(d)) {
                visit(&d, chosen, new, out, seen);
            }
        }
        out.push(k.to_string());
    }
    let (mut out, mut seen) = (Vec::new(), Vec::new());
    for k in order.iter().rev() {
        visit(k, chosen, order, &mut out, &mut seen);
    }
    out
}

fn needed_by(why: &Why) -> String {
    match why {
        Why::RequiredBy(by)
        | Why::RecommendedBy(by)
        | Why::ChosenFor(by)
        | Why::ConflictsWith(by)
        | Why::Pack(by) => by.clone(),
        Why::Requested => String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn queue_dependency(
    ctx: &Context,
    of: &str,
    dep: &Dependency,
    choices: &Choices,
    chosen: &BTreeMap<String, Chosen>,
    queue: &mut VecDeque<Wanted>,
    plan: &mut Plan,
    ranges: &mut Vec<(String, String, Range)>,
) {
    // An `any_of` set is met by any member already there; otherwise its first
    // listed member stands in for it.
    let (id, range) = if dep.any_of.is_empty() {
        let Some(id) = &dep.id else { return };
        (id.clone(), Range::of(&dep.min, &dep.max))
    } else {
        let met = dep.any_of.iter().any(|a| {
            chosen
                .get(&key(&a.id))
                .is_some_and(|c| Range::of(&a.min, &a.max).contains(&c.version))
        });
        if met {
            return;
        }
        let first = dep
            .any_of
            .iter()
            .find(|a| ctx.listing(&a.id).is_some())
            .unwrap_or(&dep.any_of[0]);
        (first.id.clone(), Range::of(&first.min, &first.max))
    };
    let listed = |list: &[String]| list.iter().any(|x| key(x) == key(&id));
    let why = match dep.kind {
        DependencyKind::Required => Why::RequiredBy(of.to_string()),
        DependencyKind::Recommends if !listed(&choices.without) => {
            Why::RecommendedBy(of.to_string())
        }
        DependencyKind::Recommends | DependencyKind::Optional | DependencyKind::Suggests => {
            if listed(&choices.with) {
                Why::ChosenFor(of.to_string())
            } else {
                if !chosen.contains_key(&key(&id))
                    && !plan.extras.iter().any(|e| key(&e.id) == key(&id))
                {
                    plan.extras.push(Extra {
                        id,
                        kind: dep.kind,
                        of: of.to_string(),
                    });
                }
                return;
            }
        }
        DependencyKind::Conflict | DependencyKind::Unknown => return,
    };
    ranges.push((of.to_string(), id.clone(), range.clone()));
    queue.push_back(Wanted {
        id,
        exact: None,
        range,
        why,
    });
}

/// Every bound a new or changed mod sets, or that is set on one, still holds.
fn check_bounds(
    chosen: &BTreeMap<String, Chosen>,
    ranges: &[(String, String, Range)],
    plan: &mut Plan,
) {
    for (by, id, range) in ranges {
        if let Some(c) = chosen.get(&key(id))
            && !range.contains(&c.version)
            && !plan
                .blockers
                .iter()
                .any(|b| matches!(b, Blocker::Pinned { id: p, .. } if key(p) == key(id)))
        {
            plan.blockers.push(Blocker::Unsatisfied {
                id: c.id.clone(),
                version: c.version.clone(),
                needed_by: by.clone(),
                range: range.clone(),
            });
        }
    }
    // Bounds that installed mods set on a mod this plan replaces.
    for c in chosen.values().filter(|c| !c.new) {
        for dep in c.release.map_or(&[][..], |r| &r.dependencies[..]) {
            let (DependencyKind::Required | DependencyKind::Recommends, Some(id)) =
                (dep.kind, &dep.id)
            else {
                continue;
            };
            let range = Range::of(&dep.min, &dep.max);
            if let Some(t) = chosen.get(&key(id))
                && t.new
                && !range.contains(&t.version)
            {
                plan.blockers.push(Blocker::Unsatisfied {
                    id: t.id.clone(),
                    version: t.version.clone(),
                    needed_by: c.id.clone(),
                    range,
                });
            }
        }
    }
}

/// Conflicts that involve a new mod. Returns the installed mods removed to
/// make room, when the user allowed it: `id -> (version, conflicting mod)`.
fn check_conflicts(
    chosen: &mut BTreeMap<String, Chosen>,
    choices: &Choices,
    whys: &BTreeMap<String, Why>,
    plan: &mut Plan,
) -> BTreeMap<String, (String, String)> {
    let mut clashes = Vec::new();
    for c in chosen.values() {
        for dep in c.release.map_or(&[][..], |r| &r.dependencies[..]) {
            let (DependencyKind::Conflict, Some(id)) = (dep.kind, &dep.id) else {
                continue;
            };
            if let Some(t) = chosen.get(&key(id))
                && (c.new || t.new)
                && Range::of(&dep.min, &dep.max).contains(&t.version)
            {
                clashes.push((key(&c.id), key(&t.id)));
            }
        }
    }
    let mut removed = BTreeMap::new();
    for (a, b) in clashes {
        if !chosen.contains_key(&a) || !chosen.contains_key(&b) {
            continue; // one side already removed for another clash
        }
        // The side that was already installed is the one that may go.
        let (new, old) = if chosen[&a].new { (&a, &b) } else { (&b, &a) };
        let removable = !chosen[old].new && whys.get(old).is_none();
        if choices.remove_conflicting && removable {
            let old_mod = chosen.remove(old).expect("present");
            removed.insert(old_mod.id, (old_mod.version, chosen[new].id.clone()));
        } else {
            let (x, y) = (&chosen[&a], &chosen[&b]);
            let blocker = Blocker::Conflict {
                id: x.id.clone(),
                version: x.version.clone(),
                with: y.id.clone(),
                with_version: y.version.clone(),
            };
            if !plan.blockers.contains(&blocker) {
                plan.blockers.push(blocker);
            }
        }
    }
    removed
}

/// Nothing left in the instance requires a mod this plan removes.
fn check_required(
    chosen: &BTreeMap<String, Chosen>,
    removed: &BTreeMap<String, (String, String)>,
    plan: &mut Plan,
) {
    for gone in removed.keys() {
        for c in chosen.values() {
            if requires(c, gone, chosen) {
                plan.blockers.push(Blocker::NeededBy {
                    id: gone.clone(),
                    by: c.id.clone(),
                });
            }
        }
    }
}

/// Whether `c` has a required dependency on `gone` that nothing else in
/// `chosen` meets.
fn requires(c: &Chosen, gone: &str, chosen: &BTreeMap<String, Chosen>) -> bool {
    c.release.is_some_and(|r| {
        r.dependencies
            .iter()
            .filter(|d| d.kind == DependencyKind::Required)
            .any(|d| {
                if d.any_of.is_empty() {
                    d.id.as_deref().is_some_and(|id| key(id) == key(gone))
                } else {
                    d.any_of.iter().any(|a| key(&a.id) == key(gone))
                        && !d.any_of.iter().any(|a| chosen.contains_key(&key(&a.id)))
                }
            })
    })
}

/// Plans removing `ids`. Stops when something left behind requires one of them.
pub fn remove(ctx: &Context, ids: &[String]) -> Plan {
    let mut plan = Plan::default();
    let mut chosen = ctx.chosen_now();
    let mut removed = BTreeMap::new();
    for id in ids {
        match chosen.remove(&key(id)) {
            Some(c) => {
                removed.insert(c.id, (c.version, String::new()));
            }
            None if removed.keys().any(|r| key(r) == key(id)) => {}
            None => plan.blockers.push(Blocker::NotInstalled { id: id.clone() }),
        }
    }
    check_required(&chosen, &removed, &mut plan);
    for (id, (version, _)) in removed {
        plan.steps.push(Step::Remove {
            id,
            version,
            why: Why::Requested,
        });
    }
    plan
}

/// Plans updating `ids`, or every installed mod that isn't a pack member
/// when empty, to the newest
/// release that fits the channel, the game and the bounds other installed
/// mods set. Pinned mods stay; the install plan brings new dependencies.
///
/// ponytail: bounds come from the other mods' current releases, so a mod
/// whose dependent is updated in the same plan may be held back once; the
/// next update picks it up. Solve both together if that shows up in practice.
pub fn update(ctx: &Context, ids: &[String]) -> Plan {
    let chosen = ctx.chosen_now();
    let named = !ids.is_empty();
    let mut blockers = Vec::new();
    let mut notes = Vec::new();
    let mut wants = Vec::new();
    let targets: Vec<&Chosen> = if named {
        ids.iter()
            .filter_map(|id| {
                let c = chosen.get(&key(id));
                if c.is_none() {
                    blockers.push(Blocker::NotInstalled { id: id.clone() });
                }
                c
            })
            .collect()
    } else {
        // Pack members follow their pack; naming one updates (detaches) it.
        let from_pack = |id: &str| {
            ctx.installed
                .iter()
                .any(|(k, i)| key(k) == key(id) && i.from_pack)
        };
        chosen.values().filter(|c| !from_pack(&c.id)).collect()
    };
    let newer = |a: &str, b: &str| match (Version::parse(a), Version::parse(b)) {
        (Ok(a), Ok(b)) => a > b,
        _ => false,
    };
    for c in targets {
        let Some(listing) = ctx.listing(&c.id) else {
            if named {
                blockers.push(Blocker::NotFound { id: c.id.clone() });
            }
            continue;
        };
        let Ok(newest) = ctx.pick(listing, &Range::default()) else {
            continue;
        };
        if !newer(&newest.version, &c.version) {
            if named {
                notes.push(Note::UpToDate {
                    id: c.id.clone(),
                    version: c.version.clone(),
                });
            }
            continue;
        }
        if c.pinned {
            notes.push(Note::PinnedKept {
                id: c.id.clone(),
                version: c.version.clone(),
                newest: newest.version.clone(),
            });
            continue;
        }
        let bounds = bounds_on(&c.id, &chosen);
        // All bounds at once: the highest min and the lowest max.
        let parsed = |v: &&String| Version::parse(v).ok();
        let narrowed = Range {
            min: bounds
                .iter()
                .filter_map(|(_, r)| r.min.as_ref())
                .filter(|v| parsed(v).is_some())
                .max_by_key(parsed)
                .cloned(),
            max: bounds
                .iter()
                .filter_map(|(_, r)| r.max.as_ref())
                .filter(|v| parsed(v).is_some())
                .min_by_key(parsed)
                .cloned(),
        };
        let best = ctx.pick(listing, &narrowed).ok();
        if let Some((by, range)) = bounds.iter().find(|(_, r)| !r.contains(&newest.version)) {
            notes.push(Note::HeldBack {
                id: c.id.clone(),
                newest: newest.version.clone(),
                by: by.clone(),
                range: range.clone(),
            });
        }
        if let Some(best) = best.filter(|b| newer(&b.version, &c.version)) {
            wants.push(Want {
                id: c.id.clone(),
                version: Some(best.version.clone()),
            });
        }
    }
    let mut plan = install(ctx, &wants, &Choices::default());
    plan.blockers.splice(0..0, blockers);
    plan.notes.splice(0..0, notes);
    plan
}

/// Plans moving an instance to the pack version `pack` (RFC 0031, 0080):
/// members go in at the versions it pins, and members the pack no longer has
/// go out. Mods the user pinned, changed by hand (no longer `from_pack`) or
/// added themselves stay as they are.
pub fn pack(ctx: &Context, pack: &PackVersion) -> Plan {
    let a = &pack.authored;
    let mut notes = Vec::new();
    if pack.is_retracted() {
        notes.push(Note::PackRetracted {
            id: a.id.clone(),
            version: a.version.clone(),
        });
    }
    let mut wants = Vec::new();
    for m in &a.mods {
        match ctx.installed.iter().find(|(id, _)| key(id) == key(&m.id)) {
            Some((_, i)) if i.version == m.version => {}
            Some((id, i)) if i.pinned || !i.from_pack => notes.push(Note::KeptOutOfPack {
                id: id.clone(),
                version: i.version.clone(),
                pack_version: m.version.clone(),
            }),
            _ => wants.push(Want {
                id: m.id.clone(),
                version: Some(m.version.clone()),
            }),
        }
    }

    let member = |id: &str| a.mods.iter().any(|m| key(&m.id) == key(id));
    let mut dropped: Vec<String> = ctx
        .installed
        .iter()
        .filter(|(id, i)| i.from_pack && !i.pinned && !member(id))
        .map(|(id, _)| id.clone())
        .collect();
    // A dropped member that a mod staying behind requires stays too.
    let removal = loop {
        let plan = remove(ctx, &dropped);
        let mut kept = false;
        for b in &plan.blockers {
            if let Blocker::NeededBy { id, by } = b
                && dropped.iter().any(|d| key(d) == key(id))
            {
                dropped.retain(|d| key(d) != key(id));
                notes.push(Note::KeptNeeded {
                    id: id.clone(),
                    by: by.clone(),
                });
                kept = true;
            }
        }
        if !kept {
            break plan;
        }
    };

    // Recommended mods come only when the pack pins them (RFC 0080).
    let without = recommends_of(ctx, &wants);
    let rest: BTreeMap<String, Installed> = ctx
        .installed
        .iter()
        .filter(|(id, _)| !dropped.iter().any(|d| key(d) == key(id)))
        .map(|(id, i)| (id.clone(), i.clone()))
        .collect();
    let without_dropped = Context {
        installed: &rest,
        ..*ctx
    };
    let choices = Choices {
        without,
        ..Choices::default()
    };
    let mut plan = install_as(&without_dropped, &wants, &choices, Why::Pack(a.id.clone()));
    plan.steps.splice(0..0, removal.steps);
    plan.blockers.splice(0..0, removal.blockers);
    plan.notes.splice(0..0, notes);
    plan.extras.clear();
    plan
}

/// Plans installing a complete set of exact versions, such as an imported
/// mod list: recommended mods the set leaves out stay out.
pub fn import(ctx: &Context, wants: &[Want]) -> Plan {
    let choices = Choices {
        without: recommends_of(ctx, wants),
        ..Choices::default()
    };
    let mut plan = install(ctx, wants, &choices);
    plan.extras.clear();
    plan
}

/// What the wanted releases recommend; a set that wants one lists it too.
fn recommends_of(ctx: &Context, wants: &[Want]) -> Vec<String> {
    wants
        .iter()
        .filter_map(|w| ctx.release_of(&w.id, w.version.as_deref()?))
        .flat_map(|r| &r.dependencies)
        .filter(|d| d.kind == DependencyKind::Recommends)
        .filter_map(|d| d.id.clone())
        .filter(|id| !wants.iter().any(|w| key(&w.id) == key(id)))
        .collect()
}

/// How many members of `pack` have a newer release (RFC 0080): higher
/// SemVer, not yanked, and at least as stable as the pinned one. It reads
/// only the index, so every player sees the same count.
pub fn newer_members(index: &Index, pack: &PackVersion) -> usize {
    pack.authored
        .mods
        .iter()
        .filter(|m| has_newer(index, &m.id, &m.version))
        .count()
}

/// Whether `id` has a release newer than `version` that is at least as
/// stable, not yanked.
pub fn has_newer(index: &Index, id: &str, version: &str) -> bool {
    let Some(listing) = index.listing(id) else {
        return false;
    };
    let Some(pinned) = listing.releases.iter().find(|r| r.version == version) else {
        return false;
    };
    let Some(v) = pinned.semver() else {
        return false;
    };
    listing.releases.iter().any(|r| {
        !r.yanked && r.release_status <= pinned.release_status && r.semver().is_some_and(|n| n > v)
    })
}

/// The required and recommended bounds the other chosen mods set on `id`.
fn bounds_on(id: &str, chosen: &BTreeMap<String, Chosen>) -> Vec<(String, Range)> {
    chosen
        .values()
        .filter(|o| key(&o.id) != key(id))
        .flat_map(|o| {
            o.release
                .map_or(&[][..], |r| &r.dependencies[..])
                .iter()
                .filter(|d| {
                    matches!(
                        d.kind,
                        DependencyKind::Required | DependencyKind::Recommends
                    ) && d.id.as_deref().is_some_and(|d| key(d) == key(id))
                })
                .map(|d| (o.id.clone(), Range::of(&d.min, &d.max)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::test_support::{listing, release};
    use crate::model::{Alternative, LoaderBound, ReleaseStatus};

    fn dep(id: &str, kind: DependencyKind) -> Dependency {
        Dependency {
            id: Some(id.into()),
            any_of: Vec::new(),
            kind,
            min: None,
            max: None,
            source: None,
        }
    }

    fn rel(version: &str, deps: Vec<Dependency>) -> Release {
        let mut r = release(version, ReleaseStatus::Stable);
        r.dependencies = deps;
        r.game_min_revision = Some(5000);
        r
    }

    fn index(listings: Vec<Listing>) -> Index {
        Index {
            listings,
            ..Default::default()
        }
    }

    fn ctx<'a>(index: &'a Index, installed: &'a BTreeMap<String, Installed>) -> Context<'a> {
        Context {
            index,
            installed,
            channel: Channel::Stable,
            game_revision: Some(5949),
            os: "windows",
        }
    }

    fn installs(plan: &Plan) -> Vec<(String, String)> {
        plan.steps
            .iter()
            .filter_map(|s| match s {
                Step::Install { id, version, .. } => Some((id.clone(), version.clone())),
                Step::Remove { .. } => None,
            })
            .collect()
    }

    fn want(id: &str) -> Vec<Want> {
        vec![Want::parse(id)]
    }

    fn none() -> BTreeMap<String, Installed> {
        BTreeMap::new()
    }

    #[test]
    fn a_vehicle_brings_the_mods_it_needs_but_is_no_step_itself() {
        let mut min = dep("Parts", DependencyKind::Required);
        min.min = Some("2.0.0".into());
        let vehicle = listing(
            "Rover",
            vec![rel(
                "1.0.0",
                vec![min, dep("Gone", DependencyKind::Required)],
            )],
        );
        let idx = index(vec![listing(
            "Parts",
            vec![rel("1.0.0", vec![]), rel("2.1.0", vec![])],
        )]);
        let inst = none();
        let c = ctx(&idx, &inst);
        let release = pick_release(&c, &vehicle, None).unwrap();
        let plan = install_needs(&c, &vehicle, release, &Choices::default());
        assert!(plan.can_run(), "{:?}", plan.blockers);
        assert_eq!(installs(&plan), [("Parts".into(), "2.1.0".into())]);
        // A mod the index lacks is a note, not a stop (RFC 0085 install step 3).
        assert!(
            plan.notes
                .iter()
                .any(|n| matches!(n, Note::NotInIndex { id, .. } if id == "Gone"))
        );
        assert!(pick_release(&c, &vehicle, Some("9.9.9")).is_err());
    }

    #[test]
    fn required_and_recommended_come_along_dependencies_first() {
        let idx = index(vec![
            listing(
                "A",
                vec![rel(
                    "1.0.0",
                    vec![
                        dep("B", DependencyKind::Required),
                        dep("C", DependencyKind::Recommends),
                        dep("D", DependencyKind::Suggests),
                        dep("E", DependencyKind::Optional),
                    ],
                )],
            ),
            listing("B", vec![rel("1.0.0", vec![]), rel("2.0.0", vec![])]),
            listing("C", vec![rel("1.0.0", vec![])]),
            listing("D", vec![rel("1.0.0", vec![])]),
            listing("E", vec![rel("1.0.0", vec![])]),
        ]);
        let inst = none();
        let plan = install(&ctx(&idx, &inst), &want("a"), &Choices::default());
        assert!(plan.can_run(), "{:?}", plan.blockers);
        assert_eq!(
            installs(&plan),
            [
                ("C".into(), "1.0.0".into()),
                ("B".into(), "2.0.0".into()),
                ("A".into(), "1.0.0".into())
            ]
        );
        assert_eq!(
            plan.extras
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["D", "E"]
        );

        let choices = Choices {
            with: vec!["d".into()],
            without: vec!["C".into()],
            ..Default::default()
        };
        let plan = install(&ctx(&idx, &inst), &want("A"), &choices);
        let ids: Vec<_> = installs(&plan).into_iter().map(|(i, _)| i).collect();
        assert_eq!(ids, ["D", "B", "A"]);
    }

    #[test]
    fn bounds_and_game_build_pick_the_release() {
        let mut b = dep("B", DependencyKind::Required);
        b.max = Some("1.5.0".into());
        let mut too_new = rel("1.4.0", vec![]);
        too_new.game_min_revision = Some(6000);
        let idx = index(vec![
            listing("A", vec![rel("1.0.0", vec![b])]),
            listing(
                "B",
                vec![rel("1.0.0", vec![]), too_new, rel("2.0.0", vec![])],
            ),
        ]);
        let inst = none();
        let plan = install(&ctx(&idx, &inst), &want("A"), &Choices::default());
        assert_eq!(installs(&plan)[0], ("B".into(), "1.0.0".into()));
    }

    #[test]
    fn incompatible_blocks_and_unknown_only_warns() {
        let mut old = rel("1.0.0", vec![]);
        old.game_max_revision = Some(5000);
        let mut unknown = rel("1.0.0", vec![]);
        unknown.game_min_revision = None;
        let idx = index(vec![listing("A", vec![old]), listing("B", vec![unknown])]);
        let inst = none();
        let plan = install(&ctx(&idx, &inst), &want("A"), &Choices::default());
        assert_eq!(
            plan.blockers,
            [Blocker::NoRelease {
                id: "A".into(),
                channel: Channel::Stable,
                incompatible: true
            }]
        );
        let plan = install(&ctx(&idx, &inst), &want("B"), &Choices::default());
        assert!(plan.can_run());
        assert!(matches!(plan.notes[0], Note::CompatUnknown { .. }));
    }

    #[test]
    fn gone_and_yanked_releases_are_skipped_unless_asked_for() {
        let mut gone = rel("2.0.0", vec![]);
        gone.download.unavailable_since = Some("2026-09-23T10:24:00Z".into());
        let mut yanked = rel("1.5.0", vec![]);
        yanked.yanked = true;
        let idx = index(vec![listing("A", vec![rel("1.0.0", vec![]), yanked, gone])]);
        let inst = none();
        let c = ctx(&idx, &inst);
        assert_eq!(
            installs(&install(&c, &want("A"), &Choices::default()))[0].1,
            "1.0.0"
        );
        let plan = install(&c, &want("A@1.5.0"), &Choices::default());
        assert!(plan.can_run() && matches!(plan.notes[0], Note::Yanked { .. }));
        let plan = install(&c, &want("A@2.0.0"), &Choices::default());
        assert!(matches!(plan.blockers[0], Blocker::Unavailable { .. }));
    }

    #[test]
    fn conflicts_stop_unless_removal_is_allowed() {
        let mut conflict = dep("B", DependencyKind::Conflict);
        conflict.max = Some("1.0.0".into());
        let idx = index(vec![
            listing("A", vec![rel("1.0.0", vec![conflict])]),
            listing("B", vec![rel("1.0.0", vec![]), rel("1.1.0", vec![])]),
            listing(
                "C",
                vec![rel("1.0.0", vec![dep("B", DependencyKind::Required)])],
            ),
        ]);
        let mut inst = BTreeMap::new();
        inst.insert(
            "B".to_string(),
            Installed {
                version: "1.0.0".into(),
                pinned: false,
                from_pack: false,
            },
        );
        let plan = install(&ctx(&idx, &inst), &want("A"), &Choices::default());
        assert!(matches!(&plan.blockers[..], [Blocker::Conflict { .. }]));

        let allow = Choices {
            remove_conflicting: true,
            ..Default::default()
        };
        let plan = install(&ctx(&idx, &inst), &want("A"), &allow);
        assert!(plan.can_run(), "{:?}", plan.blockers);
        assert!(matches!(&plan.steps[0], Step::Remove { id, .. } if id == "B"));

        // Outside the conflict's bounds, nothing clashes.
        inst.insert(
            "B".to_string(),
            Installed {
                version: "1.1.0".into(),
                pinned: false,
                from_pack: false,
            },
        );
        assert!(install(&ctx(&idx, &inst), &want("A"), &Choices::default()).can_run());

        // Removing B for A would break C.
        inst.insert(
            "B".to_string(),
            Installed {
                version: "1.0.0".into(),
                pinned: false,
                from_pack: false,
            },
        );
        inst.insert(
            "C".to_string(),
            Installed {
                version: "1.0.0".into(),
                pinned: false,
                from_pack: false,
            },
        );
        let plan = install(&ctx(&idx, &inst), &want("A"), &allow);
        assert!(matches!(&plan.blockers[..], [Blocker::NeededBy { by, .. }] if by == "C"));
    }

    fn installed(mods: &[(&str, &str, bool)]) -> BTreeMap<String, Installed> {
        mods.iter()
            .map(|(id, version, pinned)| {
                let i = Installed {
                    version: version.to_string(),
                    pinned: *pinned,
                    from_pack: false,
                };
                (id.to_string(), i)
            })
            .collect()
    }

    #[test]
    fn update_all_skips_pinned_and_respects_bounds() {
        let mut b = dep("B", DependencyKind::Required);
        b.max = Some("1.9.0".into());
        let idx = index(vec![
            listing("A", vec![rel("1.0.0", vec![b])]),
            listing(
                "B",
                vec![
                    rel("1.0.0", vec![]),
                    rel("1.5.0", vec![]),
                    rel("2.0.0", vec![]),
                ],
            ),
            listing("C", vec![rel("1.0.0", vec![]), rel("1.1.0", vec![])]),
            listing("D", vec![rel("1.0.0", vec![]), rel("3.0.0", vec![])]),
        ]);
        let inst = installed(&[
            ("A", "1.0.0", false),
            ("B", "1.0.0", false),
            ("C", "1.0.0", false),
            ("D", "1.0.0", true),
        ]);
        let plan = update(&ctx(&idx, &inst), &[]);
        assert!(plan.can_run(), "{:?}", plan.blockers);
        let mut member = inst.clone();
        member.get_mut("C").unwrap().from_pack = true;
        let without_c = update(&ctx(&idx, &member), &[]);
        assert!(installs(&without_c).iter().all(|(id, _)| id != "C"));
        let mut got = installs(&plan);
        got.sort();
        assert_eq!(
            got,
            [("B".into(), "1.5.0".into()), ("C".into(), "1.1.0".into())]
        );
        assert!(plan.notes.contains(&Note::PinnedKept {
            id: "D".into(),
            version: "1.0.0".into(),
            newest: "3.0.0".into()
        }));
        assert!(
            plan.notes
                .iter()
                .any(|n| matches!(n, Note::HeldBack { id, by, .. } if id == "B" && by == "A"))
        );
    }

    fn pack_version(version: &str, mods: &[(&str, &str)]) -> PackVersion {
        PackVersion {
            authored: crate::model::PackAuthored {
                id: "P".into(),
                name: "P".into(),
                version: version.into(),
                summary: String::new(),
                authors: Vec::new(),
                released_at: None,
                mods: mods
                    .iter()
                    .map(|(id, v)| crate::model::PackMember {
                        id: id.to_string(),
                        version: v.to_string(),
                    })
                    .collect(),
            },
            index_status: None,
        }
    }

    #[test]
    fn pack_installs_exact_pins_and_skips_unpinned_recommends() {
        let idx = index(vec![
            listing(
                "A",
                vec![
                    rel("1.0.0", vec![dep("C", DependencyKind::Recommends)]),
                    rel("2.0.0", vec![]),
                ],
            ),
            listing("B", vec![rel("1.0.0", vec![])]),
            listing("C", vec![rel("1.0.0", vec![])]),
        ]);
        let inst = none();
        let plan = pack(
            &ctx(&idx, &inst),
            &pack_version(
                "1.0.0",
                &[("A", "1.0.0"), ("B", "1.0.0"), ("Gone", "1.0.0")],
            ),
        );
        assert!(plan.can_run(), "{:?}", plan.blockers);
        let mut got = installs(&plan);
        got.sort();
        assert_eq!(
            got,
            [("A".into(), "1.0.0".into()), ("B".into(), "1.0.0".into())]
        );
        assert!(
            plan.steps
                .iter()
                .all(|s| matches!(s, Step::Install { why: Why::Pack(p), .. } if p == "P"))
        );
        assert!(
            plan.notes
                .iter()
                .any(|n| matches!(n, Note::NotInIndex { id, .. } if id == "Gone"))
        );
    }

    #[test]
    fn pack_update_keeps_pinned_detached_and_needed_mods() {
        let idx = index(vec![
            listing("A", vec![rel("1.0.0", vec![]), rel("2.0.0", vec![])]),
            listing("D", vec![rel("1.0.0", vec![])]),
            listing("E", vec![rel("1.0.0", vec![]), rel("1.1.0", vec![])]),
            listing("F", vec![rel("1.0.0", vec![])]),
            listing("G", vec![rel("1.0.0", vec![]), rel("2.0.0", vec![])]),
            listing(
                "U",
                vec![rel("1.0.0", vec![dep("F", DependencyKind::Required)])],
            ),
        ]);
        let mut inst = installed(&[
            ("A", "1.0.0", false),
            ("D", "1.0.0", false),
            ("E", "1.1.0", false),
            ("F", "1.0.0", false),
            ("G", "1.0.0", true),
            ("U", "1.0.0", false),
        ]);
        for id in ["A", "D", "F", "G"] {
            inst.get_mut(id).unwrap().from_pack = true;
        }
        // E was changed by hand (detached); U was added by the user.
        let plan = pack(
            &ctx(&idx, &inst),
            &pack_version("2.0.0", &[("A", "2.0.0"), ("E", "1.0.0"), ("G", "2.0.0")]),
        );
        assert!(plan.can_run(), "{:?}", plan.blockers);
        assert_eq!(
            plan.steps,
            [
                Step::Remove {
                    id: "D".into(),
                    version: "1.0.0".into(),
                    why: Why::Requested
                },
                Step::Install {
                    id: "A".into(),
                    version: "2.0.0".into(),
                    replaces: Some("1.0.0".into()),
                    why: Why::Pack("P".into())
                },
            ]
        );
        for kept in ["E", "G"] {
            assert!(
                plan.notes
                    .iter()
                    .any(|n| matches!(n, Note::KeptOutOfPack { id, .. } if id == kept)),
                "{kept}: {:?}",
                plan.notes
            );
        }
        assert!(plan.notes.contains(&Note::KeptNeeded {
            id: "F".into(),
            by: "U".into()
        }));
    }

    #[test]
    fn import_installs_exact_versions_without_unlisted_recommends() {
        let idx = index(vec![
            listing(
                "A",
                vec![
                    rel("1.0.0", vec![dep("C", DependencyKind::Recommends)]),
                    rel("2.0.0", vec![]),
                ],
            ),
            listing("C", vec![rel("1.0.0", vec![])]),
        ]);
        let inst = none();
        let plan = import(&ctx(&idx, &inst), &[Want::parse("A@1.0.0")]);
        assert_eq!(installs(&plan), [("A".into(), "1.0.0".into())]);
        assert!(plan.extras.is_empty());
    }

    #[test]
    fn mods_asked_for_together_install_dependencies_first() {
        let idx = index(vec![
            listing(
                "A",
                vec![rel("1.0.0", vec![dep("B", DependencyKind::Required)])],
            ),
            listing(
                "B",
                vec![rel("1.0.0", vec![dep("C", DependencyKind::Required)])],
            ),
            listing("C", vec![rel("1.0.0", vec![])]),
        ]);
        let inst = none();
        let wants = [Want::parse("C"), Want::parse("B"), Want::parse("A")];
        let plan = install(&ctx(&idx, &inst), &wants, &Choices::default());
        let order: Vec<String> = installs(&plan).into_iter().map(|(id, _)| id).collect();
        assert_eq!(order, ["C", "B", "A"]);
    }

    #[test]
    fn newer_members_counts_stable_enough_newer_releases() {
        let mut testing = rel("1.1.0", vec![]);
        testing.release_status = ReleaseStatus::Testing;
        let mut yanked = rel("1.2.0", vec![]);
        yanked.yanked = true;
        let idx = index(vec![
            listing("A", vec![rel("1.0.0", vec![]), testing, yanked]),
            listing("B", vec![rel("1.0.0", vec![]), rel("1.0.1", vec![])]),
        ]);
        let p = pack_version("1.0.0", &[("A", "1.0.0"), ("B", "1.0.0")]);
        assert_eq!(newer_members(&idx, &p), 1);
    }

    #[test]
    fn update_named_says_what_it_cant_do() {
        let idx = index(vec![listing("A", vec![rel("1.0.0", vec![])])]);
        let inst = installed(&[("A", "1.0.0", false)]);
        let plan = update(&ctx(&idx, &inst), &["a".into(), "Z".into()]);
        assert!(plan.steps.is_empty());
        assert_eq!(
            plan.notes,
            [Note::UpToDate {
                id: "A".into(),
                version: "1.0.0".into()
            }]
        );
        assert_eq!(plan.blockers, [Blocker::NotInstalled { id: "Z".into() }]);
    }

    #[test]
    fn installed_mods_are_kept_upgraded_or_pinned() {
        let mut b = dep("B", DependencyKind::Required);
        b.min = Some("2.0.0".into());
        let idx = index(vec![
            listing("A", vec![rel("1.0.0", vec![b])]),
            listing("B", vec![rel("1.0.0", vec![]), rel("2.0.0", vec![])]),
        ]);
        let mut inst = BTreeMap::new();
        inst.insert(
            "B".to_string(),
            Installed {
                version: "1.0.0".into(),
                pinned: false,
                from_pack: false,
            },
        );
        let plan = install(&ctx(&idx, &inst), &want("A"), &Choices::default());
        assert!(
            matches!(&plan.steps[0], Step::Install { id, replaces: Some(old), .. } if id == "B" && old == "1.0.0")
        );

        inst.get_mut("B").unwrap().pinned = true;
        let plan = install(&ctx(&idx, &inst), &want("A"), &Choices::default());
        assert!(
            matches!(&plan.blockers[..], [Blocker::Pinned { .. }]),
            "{:?}",
            plan.blockers
        );

        let plan = install(&ctx(&idx, &inst), &want("B"), &Choices::default());
        assert!(plan.steps.is_empty() && matches!(plan.notes[0], Note::AlreadyInstalled { .. }));
    }

    #[test]
    fn any_of_is_met_by_any_member() {
        let any = Dependency {
            id: None,
            any_of: vec![
                Alternative {
                    id: "B".into(),
                    min: None,
                    max: None,
                },
                Alternative {
                    id: "C".into(),
                    min: Some("0.5.3".into()),
                    max: None,
                },
            ],
            kind: DependencyKind::Required,
            min: None,
            max: None,
            source: None,
        };
        let idx = index(vec![
            listing("A", vec![rel("1.0.0", vec![any])]),
            listing("B", vec![rel("1.0.0", vec![])]),
            listing("C", vec![rel("0.5.3", vec![])]),
        ]);
        let mut inst = BTreeMap::new();
        assert_eq!(
            installs(&install(&ctx(&idx, &inst), &want("A"), &Choices::default()))[0].0,
            "B"
        );
        inst.insert(
            "C".to_string(),
            Installed {
                version: "0.5.3".into(),
                pinned: false,
                from_pack: false,
            },
        );
        assert_eq!(
            installs(&install(&ctx(&idx, &inst), &want("A"), &Choices::default())).len(),
            1
        );
    }

    #[test]
    fn missing_and_non_mod_listings() {
        let mut loader = listing("StarMap", vec![rel("0.5.4", vec![])]);
        loader.authored.as_mut().unwrap().content_type = ContentType::ModLoader;
        let mut a = rel("1.0.0", vec![dep("Gone", DependencyKind::Required)]);
        a.loader = Some(LoaderBound {
            id: "StarMap".into(),
            min: "0.4.5".into(),
            max: None,
        });
        let idx = index(vec![listing("A", vec![a]), loader]);
        let inst = none();
        let c = ctx(&idx, &inst);
        let plan = install(&c, &want("A"), &Choices::default());
        assert!(plan.can_run());
        assert!(
            plan.notes
                .iter()
                .any(|n| matches!(n, Note::NotInIndex { id, .. } if id == "Gone"))
        );
        assert!(
            plan.notes
                .iter()
                .any(|n| matches!(n, Note::NeedsLoader { .. }))
        );
        assert!(matches!(
            install(&c, &want("StarMap"), &Choices::default()).blockers[0],
            Blocker::NotAMod { .. }
        ));
        assert!(matches!(
            install(&c, &want("Nope"), &Choices::default()).blockers[0],
            Blocker::NotFound { .. }
        ));
    }

    #[test]
    fn remove_stops_when_something_needs_the_mod() {
        let idx = index(vec![
            listing(
                "A",
                vec![rel("1.0.0", vec![dep("B", DependencyKind::Required)])],
            ),
            listing("B", vec![rel("1.0.0", vec![])]),
        ]);
        let mut inst = BTreeMap::new();
        inst.insert(
            "A".to_string(),
            Installed {
                version: "1.0.0".into(),
                pinned: false,
                from_pack: false,
            },
        );
        inst.insert(
            "B".to_string(),
            Installed {
                version: "1.0.0".into(),
                pinned: false,
                from_pack: false,
            },
        );
        let c = ctx(&idx, &inst);
        assert!(
            matches!(&remove(&c, &["b".into()]).blockers[..], [Blocker::NeededBy { by, .. }] if by == "A")
        );
        assert_eq!(remove(&c, &["b".into(), "A".into()]).steps.len(), 2);
        assert!(matches!(
            remove(&c, &["X".into()]).blockers[0],
            Blocker::NotInstalled { .. }
        ));
    }
}

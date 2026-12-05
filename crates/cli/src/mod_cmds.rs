//! `install`, `remove`, `enable`, `disable`, `pin`, `unpin` and `mods`.
//! Every change is planned first (core::resolve), shown, then run.

use std::collections::BTreeMap;
use std::path::PathBuf;

use ksamods_core::model::{DependencyKind, Index, Release};
use ksamods_core::names;
use ksamods_core::resolve::{
    self, Blocker, Choices, Context, Installed, Note, Plan, Step, Want, Why,
};
use ksamods_index::Policy;
use ksamods_store::instance::{Instance, ModEntry};
use ksamods_store::library::{Change, Library};
use ksamods_store::mod_store;
use rust_i18n::t;
use serde::Serialize;

use crate::Reported;
use crate::index_cmds;
use crate::setup::{self, fail};

pub struct InstallArgs {
    pub wants: Vec<String>,
    pub instance: Option<String>,
    pub with: Vec<String>,
    pub without: Vec<String>,
    pub remove_conflicting: bool,
    pub dry_run: bool,
}

/// What a plan runs against: everything is loaded under the library lock, so
/// nothing else changes the instance between planning and running.
struct Session {
    library: Library,
    instance: Instance,
    seed: Option<PathBuf>,
    game_revision: Option<u64>,
    channel: ksamods_core::channel::Channel,
    lock: Option<ksamods_store::library::LibraryLock>,
}

fn session(instance: Option<&str>, dry_run: bool) -> Result<Session, Reported> {
    let (settings, _) = setup::load_settings()?;
    let library = setup::library(&settings)?;
    let lock = if dry_run {
        None
    } else {
        Some(library.lock().map_err(setup::store_failed)?)
    };
    let instance = setup::instance(&settings, &library, instance)?;
    let game = setup::game(&settings);
    if game.is_none() {
        eprintln!("{}", t!("plan.no_game"));
    }
    Ok(Session {
        seed: game
            .as_ref()
            .map(|g| g.dir.join("Content").join("manifest.toml")),
        game_revision: game.and_then(|g| g.version).map(|v| v.revision),
        channel: settings.channel,
        library,
        instance,
        lock,
    })
}

impl Session {
    fn installed(&self) -> BTreeMap<String, Installed> {
        self.instance
            .file
            .mods
            .iter()
            .map(|(id, m)| {
                (
                    id.clone(),
                    Installed {
                        version: m.version.clone(),
                        pinned: m.pinned,
                    },
                )
            })
            .collect()
    }
}

pub fn install(args: InstallArgs, offline: bool) -> Result<(), Reported> {
    let mut s = session(args.instance.as_deref(), args.dry_run)?;
    let loaded = index_cmds::open(offline, Policy::IfOlderThan(ksamods_index::MAX_AGE))?;
    let index = &loaded.index;
    let installed = s.installed();
    let ctx = Context {
        index,
        installed: &installed,
        channel: s.channel,
        game_revision: s.game_revision,
        os: std::env::consts::OS,
    };
    let wants: Vec<Want> = args.wants.iter().map(|w| Want::parse(w)).collect();
    let choices = Choices {
        with: args.with,
        without: args.without,
        remove_conflicting: args.remove_conflicting,
    };
    let plan = resolve::install(&ctx, &wants, &choices);
    show_plan(&s.instance.name, &plan, index);
    if !plan.can_run() {
        return Err(fail(t!("plan.blocked")));
    }
    if plan.steps.is_empty() || args.dry_run {
        if args.dry_run && !plan.steps.is_empty() {
            println!("{}", t!("plan.dry_run"));
        }
        return Ok(());
    }

    let fetched = fetch(&s.library, index, &plan)?;
    let mut changes = Vec::new();
    for step in &plan.steps {
        match step {
            Step::Remove { id, .. } => changes.push(Change::Remove { id: id.clone() }),
            Step::Install {
                id, version, why, ..
            } => {
                let (from, sha256) = fetched[id].clone();
                let old = s
                    .instance
                    .file
                    .mods
                    .iter()
                    .find(|(k, _)| names::same(k, id))
                    .map(|(_, m)| m.clone());
                let entry = ModEntry {
                    version: version.clone(),
                    sha256,
                    enabled: old.as_ref().is_none_or(|o| o.enabled),
                    pinned: old.as_ref().is_some_and(|o| o.pinned),
                    dependency: *why != Why::Requested && old.as_ref().is_none_or(|o| o.dependency),
                    copy: false,
                };
                changes.push(Change::Add {
                    id: id.clone(),
                    entry,
                    from,
                });
            }
        }
    }
    let library = &s.library;
    library
        .apply(
            s.lock.as_ref().expect("locked unless it's a dry run"),
            &mut s.instance,
            &changes,
            s.seed.as_deref(),
        )
        .map_err(setup::store_failed)?;
    println!("{}", t!("plan.done", name = s.instance.name));
    Ok(())
}

/// Downloads and unpacks every release the plan installs that isn't in the
/// store yet, in parallel. Returns `id -> (store entry, archive sha256)`.
fn fetch(
    library: &Library,
    index: &Index,
    plan: &Plan,
) -> Result<BTreeMap<String, (PathBuf, String)>, Reported> {
    let store = library.store_dir();
    let agent = ksamods_index::download::agent();
    let jobs: Vec<(&str, &Release)> = plan
        .steps
        .iter()
        .filter_map(|s| match s {
            Step::Install { id, version, .. } => index
                .listing(id)?
                .releases
                .iter()
                .find(|r| r.version == *version)
                .map(|r| (id.as_str(), r)),
            Step::Remove { .. } => None,
        })
        .collect();

    let results: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = jobs
            .iter()
            .map(|(id, release)| {
                let (store, agent) = (&store, &agent);
                scope.spawn(move || fetch_one(store, agent, id, release, Unpack::Mod))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("download thread panicked"))
            .collect()
    });

    let mut out = BTreeMap::new();
    let mut failed = false;
    for ((id, _), result) in jobs.iter().zip(results) {
        match result {
            Ok(done) => {
                out.insert(id.to_string(), done);
            }
            Err(message) => {
                eprintln!("{message}");
                failed = true;
            }
        }
    }
    if failed {
        return Err(fail(t!("plan.fetch_failed")));
    }
    Ok(out)
}

/// How a release unpacks (RFC 0035 rule 9 for the root).
#[derive(Clone, Copy)]
pub enum Unpack<'a> {
    /// The folder named by the id, holding `mod.toml`.
    Mod,
    /// The archive root, holding the launch file.
    Loader { launch: &'a str },
}

/// Downloads and unpacks one release into `<store>/<id>/<version>-<sha12>`
/// unless it's there already. Returns that folder and the archive's sha256.
pub fn fetch_one(
    store: &std::path::Path,
    agent: &ureq::Agent,
    id: &str,
    release: &Release,
    unpack: Unpack,
) -> Result<(PathBuf, String), String> {
    let (default_root, required) = match unpack {
        Unpack::Mod => (id, "mod.toml"),
        Unpack::Loader { launch } => ("", launch),
    };
    // RFC 0112: this platform's own archive when there is one that's still up.
    let platform = release
        .platform_downloads
        .get(std::env::consts::OS)
        .filter(|p| p.unavailable_since.is_none());
    let (urls, sha256, size): (Vec<&str>, &str, u64) = match platform {
        Some(p) => (vec![p.url.as_str()], &p.sha256, p.size),
        None => {
            let d = &release.download;
            (
                std::iter::once(d.url.as_str())
                    .chain(d.mirrors.iter().map(String::as_str))
                    .collect(),
                &d.sha256,
                d.size,
            )
        }
    };
    let entry = mod_store::entry_dir(store, id, &release.version, sha256);
    if entry.join(required).is_file() {
        return Ok((entry, sha256.to_lowercase()));
    }
    println!(
        "{}",
        t!(
            "plan.downloading",
            id = id,
            version = release.version,
            size = size_text(size)
        )
    );
    let archive = store
        .join(".downloads")
        .join(format!("{}.zip", sha256.to_lowercase()));
    ksamods_index::download::fetch(agent, &urls, sha256, &archive).map_err(|e| {
        tracing::error!(error = %e, mod_id = id, "download failed");
        t!(
            "plan.download_failed",
            id = id,
            reason = index_cmds::describe(&e)
        )
        .to_string()
    })?;
    let root = release
        .install
        .as_ref()
        .and_then(|i| i.root.clone())
        .unwrap_or_else(|| default_root.to_string());
    let unpacked = mod_store::unpack(&archive, &root, &entry, required);
    let _ = std::fs::remove_file(&archive);
    unpacked.map_err(|e| {
        tracing::error!(error = %e, mod_id = id, "unpack failed");
        t!("plan.unpack_failed", id = id, reason = setup::describe(&e)).to_string()
    })?;
    Ok((entry, sha256.to_lowercase()))
}

fn size_text(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1 << 20) as f64),
        b => format!("{} KB", b.div_ceil(1 << 10)),
    }
}

fn why_text(why: &Why) -> String {
    match why {
        Why::Requested => String::new(),
        Why::RequiredBy(by) => t!("plan.why_required", by = by).to_string(),
        Why::RecommendedBy(by) => t!("plan.why_recommended", by = by).to_string(),
        Why::ChosenFor(by) => t!("plan.why_chosen", by = by).to_string(),
        Why::ConflictsWith(by) => t!("plan.why_conflict", by = by).to_string(),
    }
}

fn range_text(range: &resolve::Range) -> String {
    match (&range.min, &range.max) {
        (Some(min), Some(max)) if min == max => min.clone(),
        (Some(min), Some(max)) => format!("{min} – {max}"),
        (Some(min), None) => format!(">= {min}"),
        (None, Some(max)) => format!("<= {max}"),
        (None, None) => t!("plan.any_version").to_string(),
    }
}

fn show_plan(instance: &str, plan: &Plan, index: &Index) {
    if !plan.steps.is_empty() {
        println!("{}", t!("plan.heading", name = instance));
    }
    let mut download = 0;
    for step in &plan.steps {
        let line = match step {
            Step::Install {
                id,
                version,
                replaces: Some(old),
                why,
            } => {
                format!(
                    "  ~ {}  {why}",
                    t!("plan.update", id = id, from = old, to = version),
                    why = why_text(why)
                )
            }
            Step::Install {
                id,
                version,
                replaces: None,
                why,
            } => {
                if let Some(r) = index
                    .listing(id)
                    .and_then(|l| l.releases.iter().find(|r| r.version == *version))
                {
                    download += r.download.size;
                }
                format!("  + {id} {version}  {}", why_text(why))
            }
            Step::Remove { id, version, why } => format!(
                "  - {}  {}",
                t!("plan.remove", id = id, version = version),
                why_text(why)
            ),
        };
        println!("{}", line.trim_end());
    }
    if download > 0 {
        println!("{}", t!("plan.download_size", size = size_text(download)));
    }
    for note in &plan.notes {
        let text = match note {
            Note::AlreadyInstalled { id, version } => {
                t!("plan.note_installed", id = id, version = version)
            }
            Note::CompatUnknown { id, version } => {
                t!("plan.note_compat_unknown", id = id, version = version)
            }
            Note::OsUntested { id, version, os } => {
                t!(
                    "plan.note_os",
                    id = id,
                    version = version,
                    os = os.join(", "),
                    this = std::env::consts::OS
                )
            }
            Note::Deprecated {
                id,
                superseded_by: Some(by),
            } => t!("plan.note_deprecated_by", id = id, by = by),
            Note::Deprecated {
                id,
                superseded_by: None,
            } => t!("plan.note_deprecated", id = id),
            Note::NotInIndex { id, needed_by } => {
                t!("plan.note_not_in_index", id = id, by = needed_by)
            }
            Note::NeedsLoader { id, loader, min } => {
                t!("plan.note_loader", id = id, loader = loader, min = min)
            }
            Note::Yanked {
                id,
                version,
                reason,
            } => {
                t!(
                    "plan.note_yanked",
                    id = id,
                    version = version,
                    reason = reason.as_deref().unwrap_or("-")
                )
            }
        };
        println!("  ! {text}");
    }
    if !plan.extras.is_empty() {
        println!("{}", t!("plan.extras_heading"));
        for e in &plan.extras {
            let kind = match e.kind {
                DependencyKind::Optional => t!("plan.kind_optional"),
                DependencyKind::Suggests => t!("plan.kind_suggests"),
                _ => t!("plan.kind_recommends"),
            };
            println!("    {}  ({kind} {})", e.id, e.of);
        }
    }
    for b in &plan.blockers {
        let text = match b {
            Blocker::NotFound { id } => t!("plan.b_not_found", id = id),
            Blocker::NotInstalled { id } => t!("plan.b_not_installed", id = id),
            Blocker::NotAMod { id, kind } => match kind {
                ksamods_core::model::ContentType::ModLoader => t!("plan.b_loader", id = id),
                ksamods_core::model::ContentType::Modpack => t!("plan.b_pack", id = id),
                _ => t!("plan.b_unknown_type", id = id),
            },
            Blocker::UnsupportedLayout { id, version } => {
                t!("plan.b_layout", id = id, version = version)
            }
            Blocker::NoSuchVersion { id, version } => {
                t!("plan.b_no_version", id = id, version = version)
            }
            Blocker::NoRelease {
                id,
                channel,
                incompatible: true,
            } => t!("plan.b_none_compatible", id = id, channel = channel),
            Blocker::NoRelease {
                id,
                channel,
                incompatible: false,
            } => t!("plan.b_none_on_channel", id = id, channel = channel),
            Blocker::Incompatible { id, version } => {
                t!("plan.b_incompatible", id = id, version = version)
            }
            Blocker::Unavailable { id, version } => {
                t!("plan.b_unavailable", id = id, version = version)
            }
            Blocker::Unsatisfied {
                id,
                version,
                needed_by,
                range,
            } => {
                t!(
                    "plan.b_unsatisfied",
                    id = id,
                    version = version,
                    by = needed_by,
                    range = range_text(range)
                )
            }
            Blocker::Pinned {
                id,
                version,
                needed_by,
                range,
            } if needed_by.is_empty() => {
                t!(
                    "plan.b_pinned_asked",
                    id = id,
                    version = version,
                    range = range_text(range)
                )
            }
            Blocker::Pinned {
                id,
                version,
                needed_by,
                range,
            } => {
                t!(
                    "plan.b_pinned",
                    id = id,
                    version = version,
                    by = needed_by,
                    range = range_text(range)
                )
            }
            Blocker::Conflict {
                id,
                version,
                with,
                with_version,
            } => {
                t!(
                    "plan.b_conflict",
                    id = id,
                    version = version,
                    with = with,
                    with_version = with_version
                )
            }
            Blocker::NeededBy { id, by } => t!("plan.b_needed_by", id = id, by = by),
        };
        eprintln!("  x {text}");
    }
}

pub fn remove(
    ids: &[String],
    instance: Option<&str>,
    dry_run: bool,
    offline: bool,
) -> Result<(), Reported> {
    let mut s = session(instance, dry_run)?;
    let loaded = index_cmds::open(offline, Policy::IfOlderThan(ksamods_index::MAX_AGE))?;
    let installed = s.installed();
    let ctx = Context {
        index: &loaded.index,
        installed: &installed,
        channel: s.channel,
        game_revision: s.game_revision,
        os: std::env::consts::OS,
    };
    let plan = resolve::remove(&ctx, ids);
    show_plan(&s.instance.name, &plan, &loaded.index);
    if !plan.can_run() {
        return Err(fail(t!("plan.blocked")));
    }
    if dry_run {
        println!("{}", t!("plan.dry_run"));
        return Ok(());
    }
    let changes: Vec<Change> = plan
        .steps
        .iter()
        .filter_map(|step| match step {
            Step::Remove { id, .. } => Some(Change::Remove { id: id.clone() }),
            Step::Install { .. } => None,
        })
        .collect();
    let library = &s.library;
    library
        .apply(
            s.lock.as_ref().expect("locked unless it's a dry run"),
            &mut s.instance,
            &changes,
            s.seed.as_deref(),
        )
        .map_err(setup::store_failed)?;
    println!("{}", t!("plan.done", name = s.instance.name));
    Ok(())
}

#[derive(Clone, Copy)]
pub enum Flag {
    Enable,
    Disable,
    Pin,
    Unpin,
}

/// Flips a flag on installed mods; touches no files but the two lists.
pub fn set_flag(ids: &[String], instance: Option<&str>, flag: Flag) -> Result<(), Reported> {
    let mut s = session(instance, false)?;
    for id in ids {
        let Some((name, entry)) = s
            .instance
            .file
            .mods
            .iter_mut()
            .find(|(k, _)| names::same(k, id))
        else {
            return Err(fail(t!("plan.b_not_installed", id = id)));
        };
        match flag {
            Flag::Enable => entry.enabled = true,
            Flag::Disable => entry.enabled = false,
            Flag::Pin => entry.pinned = true,
            Flag::Unpin => entry.pinned = false,
        }
        let key = match flag {
            Flag::Enable => "mods.enabled",
            Flag::Disable => "mods.disabled",
            Flag::Pin => "mods.pinned",
            Flag::Unpin => "mods.unpinned",
        };
        println!("{}", t!(key, id = name, version = entry.version));
    }
    s.library
        .save_mods(
            s.lock.as_ref().expect("locked unless it's a dry run"),
            &s.instance,
            s.seed.as_deref(),
        )
        .map_err(setup::store_failed)
}

#[derive(Serialize)]
struct ModJson<'a> {
    id: &'a str,
    #[serde(flatten)]
    entry: &'a ModEntry,
}

pub fn list(instance: Option<&str>, json: bool) -> Result<(), Reported> {
    let (settings, _) = setup::load_settings()?;
    let library = setup::library(&settings)?;
    let instance = setup::instance(&settings, &library, instance)?;
    let mods = &instance.file.mods;
    if json {
        let out: Vec<_> = mods
            .iter()
            .map(|(id, entry)| ModJson { id, entry })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&out).expect("serializes")
        );
        return Ok(());
    }
    if mods.is_empty() {
        println!("{}", t!("mods.none", name = instance.name));
        return Ok(());
    }
    let width = mods.keys().map(|k| k.chars().count()).max().unwrap_or(0);
    let vwidth = mods
        .values()
        .map(|m| m.version.chars().count())
        .max()
        .unwrap_or(0);
    for (id, m) in mods {
        let mut flags = Vec::new();
        if !m.enabled {
            flags.push(t!("mods.flag_disabled"));
        }
        if m.pinned {
            flags.push(t!("mods.flag_pinned"));
        }
        if m.dependency {
            flags.push(t!("mods.flag_dependency"));
        }
        if m.copy {
            flags.push(t!("mods.flag_copy"));
        }
        println!("{id:width$}  {:vwidth$}  {}", m.version, flags.join(", "));
    }
    Ok(())
}

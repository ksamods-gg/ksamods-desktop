//! `install`, `remove`, `enable`, `disable`, `pin`, `unpin` and `mods`.
//! Every change is planned first (core::resolve), shown, then run; the work
//! itself is in `ksamods_ops::mods`.

use ksamods_core::model::{DependencyKind, Index};
use ksamods_core::resolve::{self, Blocker, Choices, Note, Plan, Step, Why};
use ksamods_index::Policy;
use ksamods_ops::mods;
pub use ksamods_ops::mods::Flag;
use ksamods_store::instance::ModEntry;
use rust_i18n::t;
use serde::Serialize;

use crate::Reported;
use crate::setup::{self, fail, ops_failed, print_event};

pub struct InstallArgs {
    pub wants: Vec<String>,
    pub instance: Option<String>,
    pub with: Vec<String>,
    pub without: Vec<String>,
    pub remove_conflicting: bool,
    pub dry_run: bool,
}

fn policy(offline: bool) -> Policy {
    if offline {
        Policy::Offline
    } else {
        Policy::IfOlderThan(ksamods_index::MAX_AGE)
    }
}

/// Shows the plan and runs it unless it's blocked or a dry run.
fn show_and_run(
    mut target: mods::Target,
    index: &Index,
    plan: &Plan,
    dry_run: bool,
) -> Result<(), Reported> {
    show_plan(&target.instance.name, plan, index);
    if !plan.can_run() {
        return Err(fail(t!("plan.blocked")));
    }
    if plan.steps.is_empty() {
        return Ok(());
    }
    if dry_run {
        println!("{}", t!("plan.dry_run"));
        return Ok(());
    }
    target.run(index, plan, &print_event).map_err(ops_failed)?;
    println!("{}", t!("plan.done", name = target.instance.name));
    Ok(())
}

pub fn install(args: InstallArgs, offline: bool) -> Result<(), Reported> {
    let target =
        mods::target(args.instance.as_deref(), !args.dry_run, &print_event).map_err(ops_failed)?;
    let loaded = ksamods_ops::env::load_index(policy(offline), &print_event).map_err(ops_failed)?;
    let choices = Choices {
        with: args.with,
        without: args.without,
        remove_conflicting: args.remove_conflicting,
    };
    let plan = target.plan_install(&loaded.index, &mods::wants(&args.wants), &choices);
    show_and_run(target, &loaded.index, &plan, args.dry_run)
}

pub fn remove(
    ids: &[String],
    instance: Option<&str>,
    dry_run: bool,
    offline: bool,
) -> Result<(), Reported> {
    let target = mods::target(instance, !dry_run, &print_event).map_err(ops_failed)?;
    let loaded = ksamods_ops::env::load_index(policy(offline), &print_event).map_err(ops_failed)?;
    let plan = target.plan_remove(&loaded.index, ids);
    show_and_run(target, &loaded.index, &plan, dry_run)
}

/// Flips a flag on installed mods; touches no files but the two lists.
pub fn set_flag(ids: &[String], instance: Option<&str>, flag: Flag) -> Result<(), Reported> {
    let mut target = mods::target(instance, true, &|_| {}).map_err(ops_failed)?;
    for (id, version) in target.set_flag(ids, flag).map_err(ops_failed)? {
        let key = match flag {
            Flag::Enable => "mods.enabled",
            Flag::Disable => "mods.disabled",
            Flag::Pin => "mods.pinned",
            Flag::Unpin => "mods.unpinned",
        };
        println!("{}", t!(key, id = id, version = version));
    }
    Ok(())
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

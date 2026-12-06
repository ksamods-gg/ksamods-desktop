//! `install`, `update`, `remove`, `export`, `import`, `enable`, `disable`, `pin`, `unpin`, `mods` and `conflicts`.
//! Every change is planned first (core::resolve), shown, then run; the work
//! itself is in `ksamods_ops::mods`.

use ksamods_core::model::Index;
use ksamods_core::resolve::{Choices, Plan, Step};
use ksamods_index::Policy;
use ksamods_ops::adopt::Outcome;
pub use ksamods_ops::mods::Flag;
use ksamods_ops::{mods, size_text, text};
use ksamods_store::instance::ModEntry;
use ksamods_store::mod_list::ModList;
use rust_i18n::t;
use serde::Serialize;
use std::path::Path;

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

pub fn policy(offline: bool) -> Policy {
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

/// Updates `ids`, or every mod when empty.
pub fn update(
    ids: &[String],
    instance: Option<&str>,
    dry_run: bool,
    offline: bool,
) -> Result<(), Reported> {
    let target = mods::target(instance, !dry_run, &print_event).map_err(ops_failed)?;
    let loaded = ksamods_ops::env::load_index(policy(offline), &print_event).map_err(ops_failed)?;
    let plan = target.plan_update(&loaded.index, ids);
    if ids.is_empty() && plan.steps.is_empty() && plan.can_run() {
        show_plan(&target.instance.name, &plan, &loaded.index);
        println!("{}", t!("plan.nothing_to_update"));
        return Ok(());
    }
    show_and_run(target, &loaded.index, &plan, dry_run)
}

/// Adopts the instance's unmanaged mod folders that match an index release.
pub fn adopt(instance: Option<&str>, offline: bool) -> Result<(), Reported> {
    let mut target = mods::target(instance, true, &print_event).map_err(ops_failed)?;
    if ksamods_ops::adopt::unmanaged(&target.instance).is_empty() {
        println!("{}", t!("adopt.none", name = target.instance.name));
        return Ok(());
    }
    let loaded = ksamods_ops::env::load_index(policy(offline), &print_event).map_err(ops_failed)?;
    let outcomes =
        ksamods_ops::adopt::adopt(&mut target, &loaded.index, &print_event).map_err(ops_failed)?;
    for (folder, outcome) in outcomes {
        let line = match outcome {
            Outcome::Adopted { version } => t!("adopt.adopted", id = folder, version = version),
            Outcome::NotListed => t!("adopt.not_listed", id = folder),
            Outcome::NoMatch => t!(
                "adopt.no_match",
                id = folder,
                tried = ksamods_ops::adopt::TRIED
            ),
        };
        println!("{line}");
    }
    Ok(())
}

/// Writes the instance's mods, versions and flags to `path`.
pub fn export(path: &Path, instance: Option<&str>) -> Result<(), Reported> {
    let (settings, _) = setup::load_settings()?;
    let library = setup::library(&settings)?;
    let instance = setup::instance(&settings, &library, instance)?;
    let list = ModList::of(&instance);
    list.save(path).map_err(setup::store_failed)?;
    println!(
        "{}",
        t!(
            "list.exported",
            count = list.mods.len(),
            name = instance.name,
            path = path.display()
        )
    );
    Ok(())
}

/// Installs a mod list's exact versions into an instance, then its flags.
pub fn import(
    path: &Path,
    instance: Option<&str>,
    dry_run: bool,
    offline: bool,
) -> Result<(), Reported> {
    let list = ModList::load(path).map_err(setup::store_failed)?;
    import_list(&list, instance, dry_run, offline)
}

/// Installs `list`'s exact versions into an instance, then its flags.
pub fn import_list(
    list: &ModList,
    instance: Option<&str>,
    dry_run: bool,
    offline: bool,
) -> Result<(), Reported> {
    let mut target = mods::target(instance, !dry_run, &print_event).map_err(ops_failed)?;
    let loaded = ksamods_ops::env::load_index(policy(offline), &print_event).map_err(ops_failed)?;
    let plan = target.plan_import(&loaded.index, list);
    show_plan(&target.instance.name, &plan, &loaded.index);
    if !plan.can_run() {
        return Err(fail(t!("plan.blocked")));
    }
    if dry_run {
        println!("{}", t!("plan.dry_run"));
        return Ok(());
    }
    if !plan.steps.is_empty() {
        target
            .run(&loaded.index, &plan, &print_event)
            .map_err(ops_failed)?;
    }
    target.apply_list_flags(list).map_err(ops_failed)?;
    println!("{}", t!("plan.done", name = target.instance.name));
    Ok(())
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

pub fn show_plan(instance: &str, plan: &Plan, index: &Index) {
    if !plan.steps.is_empty() {
        println!("{}", t!("plan.heading", name = instance));
    }
    let mut download = 0;
    for step in &plan.steps {
        let sigil = match step {
            Step::Install {
                replaces: Some(_), ..
            } => '~',
            Step::Install { id, version, .. } => {
                if let Some(r) = index
                    .listing(id)
                    .and_then(|l| l.releases.iter().find(|r| r.version == *version))
                {
                    download += r.download.size;
                }
                '+'
            }
            Step::Remove { .. } => '-',
        };
        println!("  {sigil} {}", text::step(step));
    }
    if download > 0 {
        println!("{}", t!("plan.download_size", size = size_text(download)));
    }
    for note in &plan.notes {
        println!("  ! {}", text::note(note));
    }
    if !plan.extras.is_empty() {
        println!("{}", t!("plan.extras_heading"));
        for e in &plan.extras {
            println!("    {}", text::extra(e));
        }
    }
    for b in &plan.blockers {
        eprintln!("  x {}", text::blocker(b));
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
    let unmanaged = ksamods_ops::adopt::unmanaged(&instance);
    if !unmanaged.is_empty() {
        println!("{}", t!("mods.unmanaged", ids = unmanaged.join(", ")));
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
        if m.from_pack {
            flags.push(t!("mods.flag_pack"));
        }
        println!("{id:width$}  {:vwidth$}  {}", m.version, flags.join(", "));
    }
    Ok(())
}

/// `conflicts`: game data Ids two or more enabled mods touch (M14).
pub fn conflicts(instance: Option<&str>, json: bool) -> Result<(), Reported> {
    let (name, clashes) = ksamods_ops::conflicts::find(instance).map_err(ops_failed)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&clashes).expect("serializes")
        );
        return Ok(());
    }
    if clashes.is_empty() {
        println!("{}", t!("conflicts.none", name = name));
        return Ok(());
    }
    println!(
        "{}",
        t!("conflicts.found", count = clashes.len(), name = name)
    );
    for c in &clashes {
        println!("{} {}", c.kind, c.id);
        for (i, m) in c.mods.iter().enumerate() {
            let what = if m.patch {
                t!("conflicts.patches")
            } else {
                t!("conflicts.defines")
            };
            let wins = if i + 1 == c.mods.len() {
                format!("  {}", t!("conflicts.wins"))
            } else {
                String::new()
            };
            println!("  {}. {} {what}{wins}", i + 1, m.id);
        }
    }
    println!("{}", t!("conflicts.order_note"));
    Ok(())
}

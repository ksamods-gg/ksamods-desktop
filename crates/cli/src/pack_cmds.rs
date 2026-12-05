//! `pack list`, `pack show`, `pack install` and `pack update` (RFC 0031, 0080).

use ksamods_core::model::{Index, Pack, PackVersion};
use ksamods_core::resolve;
use ksamods_ops::{mods, packs};
use rust_i18n::t;

use crate::Reported;
use crate::mod_cmds::{policy, show_plan};
use crate::setup::{fail, ops_failed, print_event};

fn load(offline: bool) -> Result<Index, Reported> {
    Ok(ksamods_ops::env::load_index(policy(offline), &print_event)
        .map_err(ops_failed)?
        .index)
}

/// "2 of 6 mods have newer releases", or nothing when none do.
fn newer_text(index: &Index, v: &PackVersion) -> Option<String> {
    let newer = resolve::newer_members(index, v);
    (newer > 0).then(|| t!("pack.newer", count = newer, total = v.authored.mods.len()).to_string())
}

fn listed(index: &Index) -> impl Iterator<Item = (&Pack, &PackVersion)> {
    index
        .packs
        .iter()
        .filter(|p| !p.is_delisted())
        .filter_map(|p| Some((p, p.newest()?)))
}

pub fn list(offline: bool) -> Result<(), Reported> {
    let index = load(offline)?;
    let packs: Vec<_> = listed(&index).collect();
    if packs.is_empty() {
        println!("{}", t!("pack.none"));
    }
    for (pack, v) in packs {
        let a = &v.authored;
        println!(
            "{}  {}  {}",
            pack.id,
            a.version,
            t!("pack.mod_count", count = a.mods.len())
        );
        println!("    {}", a.name);
        if let Some(newer) = newer_text(&index, v) {
            println!("    {newer}");
        }
    }
    Ok(())
}

pub fn show(id: &str, offline: bool) -> Result<(), Reported> {
    let index = load(offline)?;
    let (pack, newest) = packs::find(&index, id, None).map_err(ops_failed)?;
    let a = &newest.authored;
    println!("{} ({})", a.name, pack.id);
    println!("{}", t!("discover.by", authors = a.authors.join(", ")));
    if !a.summary.is_empty() {
        println!("{}", a.summary);
    }
    println!();
    println!("{}", t!("pack.members", version = a.version));
    for m in &a.mods {
        let name = index
            .listing(&m.id)
            .and_then(|l| l.authored.as_ref())
            .map(|l| l.name.clone())
            .unwrap_or_else(|| t!("pack.not_listed").to_string());
        println!("  {}  {}  {}", m.id, m.version, name);
    }
    if let Some(newer) = newer_text(&index, newest) {
        println!("{newer}");
    }
    println!();
    println!("{}", t!("pack.versions"));
    for v in &pack.versions {
        let retracted = if v.is_retracted() {
            format!("  {}", t!("pack.retracted"))
        } else {
            String::new()
        };
        println!(
            "  {}  {}{retracted}",
            v.authored.version,
            v.authored.released_at.as_deref().unwrap_or("")
        );
    }
    Ok(())
}

/// `ID` or `ID@VERSION`.
fn split(want: &str) -> (&str, Option<&str>) {
    match want.split_once('@') {
        Some((id, v)) => (id, Some(v)),
        None => (want, None),
    }
}

pub fn install(
    want: &str,
    name: Option<&str>,
    dry_run: bool,
    offline: bool,
) -> Result<(), Reported> {
    let index = load(offline)?;
    let (id, version) = split(want);
    let (_, v) = packs::find(&index, id, version).map_err(ops_failed)?;
    let name = name.unwrap_or(&v.authored.name);
    let plan = packs::plan_new(&index, v, &print_event).map_err(ops_failed)?;
    show_plan(name, &plan, &index);
    if !plan.can_run() {
        return Err(fail(t!("plan.blocked")));
    }
    if dry_run {
        println!("{}", t!("plan.dry_run"));
        return Ok(());
    }
    match packs::install_new(&index, v, name, &print_event) {
        Ok(name) => {
            println!("{}", t!("pack.installed", name = name));
            Ok(())
        }
        Err(e @ (ksamods_ops::Error::Fetch(_) | ksamods_ops::Error::Blocked(_))) => {
            let reported = ops_failed(e);
            eprintln!("{}", t!("pack.finish_later", name = name));
            Err(reported)
        }
        Err(e) => Err(ops_failed(e)),
    }
}

pub fn update(
    instance: Option<&str>,
    to: Option<&str>,
    dry_run: bool,
    offline: bool,
) -> Result<(), Reported> {
    let mut target = mods::target(instance, !dry_run, &print_event).map_err(ops_failed)?;
    let index = load(offline)?;
    let v = packs::for_update(&target, &index, to).map_err(ops_failed)?;
    let from = target
        .instance
        .file
        .pack
        .as_ref()
        .map(|p| p.version.clone());
    let plan = target.plan_pack(&index, v);
    if from.as_deref() != Some(&v.authored.version) {
        println!(
            "{}",
            t!(
                "pack.moving",
                id = v.authored.id,
                from = from.unwrap_or_default(),
                to = v.authored.version
            )
        );
    }
    show_plan(&target.instance.name, &plan, &index);
    if !plan.can_run() {
        return Err(fail(t!("plan.blocked")));
    }
    if dry_run {
        println!("{}", t!("plan.dry_run"));
        return Ok(());
    }
    target
        .run_pack(&index, &plan, v, &print_event)
        .map_err(ops_failed)?;
    println!("{}", t!("plan.done", name = target.instance.name));
    Ok(())
}

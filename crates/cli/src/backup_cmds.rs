//! `backup list | create | restore | delete` (M8).

use std::time::{SystemTime, UNIX_EPOCH};

use ksamods_ops::{mods, size_text};
use rust_i18n::t;

use crate::Reported;
use crate::mod_cmds::{policy, show_plan};
use crate::setup::{fail, ops_failed, print_event};

pub fn list(instance: Option<&str>) -> Result<(), Reported> {
    let target = mods::target(instance, false, &|_| {}).map_err(ops_failed)?;
    let backups = target.backups().map_err(ops_failed)?;
    if backups.is_empty() {
        println!("{}", t!("backup.none", name = target.instance.name));
        return Ok(());
    }
    let width = backups.iter().map(|b| b.name.len()).max().unwrap_or(0);
    for b in &backups {
        println!(
            "{:width$}  {:>9}  {}",
            b.name,
            size_text(b.size),
            ago(b.created_at)
        );
    }
    Ok(())
}

pub fn create(instance: Option<&str>) -> Result<(), Reported> {
    let target = mods::target(instance, true, &|_| {}).map_err(ops_failed)?;
    target.backup("manual", &print_event).map_err(ops_failed)?;
    Ok(())
}

pub fn restore(
    name: &str,
    instance: Option<&str>,
    dry_run: bool,
    offline: bool,
) -> Result<(), Reported> {
    let mut target = mods::target(instance, !dry_run, &print_event).map_err(ops_failed)?;
    let loaded = ksamods_ops::env::load_index(policy(offline), &print_event).map_err(ops_failed)?;
    let (from, list, plan) = target
        .plan_restore(&loaded.index, name)
        .map_err(ops_failed)?;
    println!("{}", t!("backup.restoring", name = from.name));
    show_plan(&target.instance.name, &plan, &loaded.index);
    if !plan.can_run() {
        return Err(fail(t!("plan.blocked")));
    }
    if dry_run {
        println!("{}", t!("plan.dry_run"));
        return Ok(());
    }
    target
        .restore(&loaded.index, &from, &list, &plan, &print_event)
        .map_err(ops_failed)?;
    println!(
        "{}",
        t!(
            "backup.restored",
            name = from.name,
            instance = target.instance.name
        )
    );
    Ok(())
}

pub fn delete(name: &str, instance: Option<&str>) -> Result<(), Reported> {
    let target = mods::target(instance, true, &|_| {}).map_err(ops_failed)?;
    let gone = target.delete_backup(name).map_err(ops_failed)?;
    println!("{}", t!("backup.deleted", name = gone.name));
    Ok(())
}

fn ago(at: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    match now.saturating_sub(at) / 60 {
        m if m < 60 => t!("backup.ago_minutes", count = m).to_string(),
        m if m < 48 * 60 => t!("backup.ago_hours", count = m / 60).to_string(),
        m => t!("backup.ago_days", count = m / (24 * 60)).to_string(),
    }
}

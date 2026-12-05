//! `instance create | list | rename | delete | activate`.

use ksamods_core::names;
use rust_i18n::t;
use serde::Serialize;

use crate::Reported;
use crate::setup::{self, fail};

pub fn create(name: &str) -> Result<(), Reported> {
    let (mut settings, path) = setup::load_settings()?;
    let library = setup::library(&settings)?;
    let lock = library.lock().map_err(setup::store_failed)?;
    let instance = library.create(&lock, name).map_err(setup::store_failed)?;
    println!(
        "{}",
        t!(
            "instance.created",
            name = instance.name,
            dir = instance.dir.display()
        )
    );
    if settings.active_instance.is_none() {
        settings.active_instance = Some(instance.name.clone());
        setup::save_settings(&settings, &path)?;
        println!("{}", t!("instance.now_active", name = instance.name));
    }
    Ok(())
}

#[derive(Serialize)]
struct ListJson {
    name: String,
    dir: String,
    active: bool,
    created_at: u64,
    playtime_secs: u64,
    last_played: Option<u64>,
}

pub fn list(json: bool) -> Result<(), Reported> {
    let (settings, _) = setup::load_settings()?;
    let library = setup::library(&settings)?;
    let (instances, broken) = library.instances().map_err(setup::store_failed)?;
    let is_active = |name: &str| {
        settings
            .active_instance
            .as_deref()
            .is_some_and(|a| names::same(a, name))
    };

    if json {
        let out: Vec<ListJson> = instances
            .iter()
            .map(|i| ListJson {
                name: i.name.clone(),
                dir: i.dir.display().to_string(),
                active: is_active(&i.name),
                created_at: i.file.created_at,
                playtime_secs: i.file.playtime_secs,
                last_played: i.file.last_played,
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&out).expect("serializes")
        );
    } else if instances.is_empty() && broken.is_empty() {
        println!("{}", t!("instance.none"));
    } else {
        let width = instances
            .iter()
            .map(|i| i.name.chars().count())
            .max()
            .unwrap_or(0);
        for i in &instances {
            let marker = if is_active(&i.name) { "*" } else { " " };
            let hours = i.file.playtime_secs as f64 / 3600.0;
            println!(
                "{marker} {:width$}  {}",
                i.name,
                t!("instance.playtime", hours = format!("{hours:.1}"))
            );
        }
    }
    for b in &broken {
        eprintln!(
            "{}",
            t!(
                "instance.broken",
                name = b.name,
                reason = setup::describe(&b.error)
            )
        );
    }
    Ok(())
}

pub fn rename(from: &str, to: &str) -> Result<(), Reported> {
    let (mut settings, path) = setup::load_settings()?;
    let library = setup::library(&settings)?;
    let lock = library.lock().map_err(setup::store_failed)?;
    let old = library.instance(from).map_err(setup::store_failed)?;
    let renamed = library
        .rename(&lock, &old.name, to)
        .map_err(setup::store_failed)?;
    println!(
        "{}",
        t!("instance.renamed", from = old.name, to = renamed.name)
    );
    if settings
        .active_instance
        .as_deref()
        .is_some_and(|a| names::same(a, &old.name))
    {
        settings.active_instance = Some(renamed.name);
        setup::save_settings(&settings, &path)?;
    }
    Ok(())
}

pub fn delete(name: &str, yes: bool) -> Result<(), Reported> {
    let (mut settings, path) = setup::load_settings()?;
    let library = setup::library(&settings)?;
    let instance = library.instance(name).map_err(setup::store_failed)?;
    if !yes {
        return Err(fail(t!(
            "instance.confirm_delete",
            name = instance.name,
            dir = instance.dir.display()
        )));
    }
    let lock = library.lock().map_err(setup::store_failed)?;
    library
        .delete(&lock, &instance.name)
        .map_err(setup::store_failed)?;
    println!("{}", t!("instance.deleted", name = instance.name));
    if settings
        .active_instance
        .as_deref()
        .is_some_and(|a| names::same(a, &instance.name))
    {
        settings.active_instance = None;
        setup::save_settings(&settings, &path)?;
        println!("{}", t!("instance.no_active"));
    }
    Ok(())
}

pub fn activate(name: &str) -> Result<(), Reported> {
    let (mut settings, path) = setup::load_settings()?;
    let library = setup::library(&settings)?;
    let instance = library.instance(name).map_err(setup::store_failed)?;
    settings.active_instance = Some(instance.name.clone());
    setup::save_settings(&settings, &path)?;
    println!("{}", t!("instance.now_active", name = instance.name));
    Ok(())
}

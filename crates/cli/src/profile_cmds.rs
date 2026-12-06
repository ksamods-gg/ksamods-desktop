//! `profile list | save | apply | delete` (M15).

use ksamods_ops::profiles;
use rust_i18n::t;

use crate::Reported;
use crate::setup::ops_failed;

pub fn list(instance: Option<&str>) -> Result<(), Reported> {
    let (name, list) = profiles::list(instance).map_err(ops_failed)?;
    if list.is_empty() {
        println!("{}", t!("profile.none", instance = name));
    }
    for (profile, mods) in list {
        let on = mods.values().filter(|on| **on).count();
        println!(
            "{profile}  {}",
            t!("profile.counts", on = on, off = mods.len() - on)
        );
    }
    Ok(())
}

pub fn save(instance: Option<&str>, name: &str, replace: bool) -> Result<(), Reported> {
    let instance = profiles::save(instance, name, replace).map_err(ops_failed)?;
    println!("{}", t!("profile.saved", name = name, instance = instance));
    Ok(())
}

pub fn apply(instance: Option<&str>, name: &str) -> Result<(), Reported> {
    let (instance, changed) = profiles::apply(instance, name).map_err(ops_failed)?;
    let line = t!(
        "profile.applied",
        name = name,
        instance = instance,
        count = changed
    );
    println!("{line}");
    Ok(())
}

pub fn delete(instance: Option<&str>, name: &str) -> Result<(), Reported> {
    let instance = profiles::delete(instance, name).map_err(ops_failed)?;
    println!(
        "{}",
        t!("profile.deleted", name = name, instance = instance)
    );
    Ok(())
}

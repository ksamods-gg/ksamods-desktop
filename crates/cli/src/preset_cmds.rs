//! `preset list | save | apply | delete` (M10).

use ksamods_ops::presets;
use rust_i18n::t;

use crate::Reported;
use crate::setup::ops_failed;

pub fn list() -> Result<(), Reported> {
    let names = presets::list().map_err(ops_failed)?;
    if names.is_empty() {
        println!("{}", t!("preset.none"));
    }
    for name in names {
        println!("{name}");
    }
    Ok(())
}

pub fn save(instance: Option<&str>, name: &str, replace: bool) -> Result<(), Reported> {
    let instance = presets::save(instance, name, replace).map_err(ops_failed)?;
    println!("{}", t!("preset.saved", name = name, instance = instance));
    Ok(())
}

pub fn apply(instance: Option<&str>, name: &str) -> Result<(), Reported> {
    let instance = presets::apply(instance, name).map_err(ops_failed)?;
    println!("{}", t!("preset.applied", name = name, instance = instance));
    Ok(())
}

pub fn delete(name: &str) -> Result<(), Reported> {
    presets::delete(name).map_err(ops_failed)?;
    println!("{}", t!("preset.deleted", name = name));
    Ok(())
}

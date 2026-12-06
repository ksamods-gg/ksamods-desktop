//! `disk [--clean]` (M17).

use ksamods_ops::{disk, size_text};
use rust_i18n::t;

use crate::Reported;
use crate::setup::ops_failed;

pub fn run(clean: bool, json: bool) -> Result<(), Reported> {
    if clean {
        let done = disk::clean().map_err(ops_failed)?;
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&done).expect("serializes")
            );
            return Ok(());
        }
        let line = t!(
            "disk.cleaned",
            releases = done.releases,
            backups = done.backups,
            freed = size_text(done.freed)
        );
        println!("{line}");
        return Ok(());
    }
    let u = disk::usage().map_err(ops_failed)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&u).expect("serializes"));
        return Ok(());
    }
    let unused = t!(
        "disk.unused",
        count = u.unused_releases,
        size = size_text(u.store_unused)
    );
    println!(
        "{:10} {:>10}  {unused}",
        t!("disk.store"),
        size_text(u.store)
    );
    println!("{:10} {:>10}", t!("disk.loaders"), size_text(u.loaders));
    println!("{:10} {:>10}", t!("disk.backups"), size_text(u.backups));
    println!("{:10} {:>10}", t!("disk.caches"), size_text(u.caches));
    println!("{}", t!("disk.clean_hint"));
    Ok(())
}

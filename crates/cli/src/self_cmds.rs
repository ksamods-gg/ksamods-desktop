//! `self-update`: ksamods-desktop's own updates from GitHub releases.

use ksamods_ops::{app_update, size_text};
use rust_i18n::t;

use crate::Reported;
use crate::setup::ops_failed;

pub fn self_update(check_only: bool) -> Result<(), Reported> {
    let kind = app_update::kind();
    let Some(release) = app_update::check(&kind).map_err(ops_failed)? else {
        let version = env!("CARGO_PKG_VERSION");
        println!("{}", t!("self_update.current", version = version));
        return Ok(());
    };
    println!("{}", t!("self_update.available", version = release.version));
    match (&release.asset, check_only) {
        (Some(_), true) => println!("{}", release.page),
        (None, _) => println!("{}", t!("self_update.by_hand", page = release.page)),
        (Some(asset), false) => {
            println!(
                "{}",
                t!(
                    "self_update.downloading",
                    name = asset.name,
                    size = size_text(asset.size)
                )
            );
            let file = app_update::download(&release, asset).map_err(ops_failed)?;
            app_update::install(&kind, &file).map_err(ops_failed)?;
            println!("{}", t!("self_update.started"));
        }
    }
    Ok(())
}

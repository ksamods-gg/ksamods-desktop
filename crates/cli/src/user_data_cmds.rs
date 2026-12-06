//! `saves list | rename` and `vehicles list | rename` (M8).

use ksamods_ops::user_data::{self, Kind};
use rust_i18n::t;

use crate::setup::ops_failed;
use crate::{Reported, UserDataAction};

pub fn run(kind: Kind, action: UserDataAction) -> Result<(), Reported> {
    match action {
        UserDataAction::List { target, json } => list(kind, target.instance.as_deref(), json),
        UserDataAction::Rename { from, to, target } => {
            let e = user_data::rename(target.instance.as_deref(), kind, &from, &to)
                .map_err(ops_failed)?;
            println!(
                "{}",
                t!(
                    "user_data.renamed",
                    from = from,
                    to = e.name,
                    dir = e.dir.display()
                )
            );
            Ok(())
        }
    }
}

fn list(kind: Kind, instance: Option<&str>, json: bool) -> Result<(), Reported> {
    let (name, found) = user_data::list(instance, kind).map_err(ops_failed)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&found).expect("serializes")
        );
        return Ok(());
    }
    if found.is_empty() {
        let none = match kind {
            Kind::Save => t!("user_data.no_saves", name = name),
            Kind::Vehicle => t!("user_data.no_vehicles", name = name),
        };
        println!("{none}");
        return Ok(());
    }
    let width = found
        .iter()
        .map(|e| e.name.chars().count())
        .max()
        .unwrap_or(0);
    for e in &found {
        let game = e.game_version.as_deref().unwrap_or("?");
        println!("{:width$}  {game}", e.name);
    }
    Ok(())
}

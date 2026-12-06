//! `saves` and `vehicles`: `list`, `show` (saves, M16), `rename`, `find`,
//! `install` and `share` (M8).

use ksamods_core::channel;
use ksamods_ops::shared;
use ksamods_ops::user_data::{self, Kind};
use rust_i18n::t;

use crate::mod_cmds::{policy, show_plan};
use crate::setup::{ops_failed, print_event};
use crate::{Reported, UserDataAction};

pub fn run(kind: Kind, action: UserDataAction, offline: bool) -> Result<(), Reported> {
    match action {
        UserDataAction::Find { query } => find(kind, &query.join(" "), offline),
        UserDataAction::Install {
            id,
            version,
            as_name,
            target,
        } => install(
            kind,
            &id,
            version.as_deref(),
            as_name.as_deref(),
            target.instance.as_deref(),
            offline,
        ),
        UserDataAction::Share(args) => crate::share_cmds::share(kind, args),
        UserDataAction::Model { name, target } => model(&name, target.instance.as_deref()),
        UserDataAction::List { target, json } => list(kind, target.instance.as_deref(), json),
        UserDataAction::Show { name, target, json } => match kind {
            Kind::Save => show(&name, target.instance.as_deref(), json),
            Kind::Vehicle => Err(crate::setup::fail(
                t!("user_data.show_saves_only").to_string(),
            )),
        },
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

fn find(kind: Kind, query: &str, offline: bool) -> Result<(), Reported> {
    let (settings, _) = crate::setup::load_settings()?;
    let listings = shared::load(kind, policy(offline)).map_err(ops_failed)?;
    let hits = ksamods_core::search::search_in(&listings, query);
    if hits.is_empty() {
        println!("{}", t!("search.none", query = query));
        return Ok(());
    }
    let width = hits.iter().map(|l| l.id.chars().count()).max().unwrap_or(0);
    for l in &hits {
        let version = channel::latest(l, settings.channel).map_or("-", |r| r.version.as_str());
        let summary = l.authored.as_ref().map_or("", |a| a.summary.as_str());
        println!("{:width$}  {version:8}  {summary}", l.id);
    }
    Ok(())
}

fn install(
    kind: Kind,
    id: &str,
    version: Option<&str>,
    as_name: Option<&str>,
    instance: Option<&str>,
    offline: bool,
) -> Result<(), Reported> {
    let listings = shared::load(kind, policy(offline)).map_err(ops_failed)?;
    let listing = shared::find(&listings, id).map_err(ops_failed)?;
    let loaded = ksamods_ops::env::load_index(policy(offline), &print_event).map_err(ops_failed)?;
    let done = shared::install(
        instance,
        kind,
        &loaded.index,
        listing,
        version,
        as_name,
        &print_event,
    )
    .map_err(|e| {
        let taken = matches!(
            &e,
            ksamods_ops::Error::Store(ksamods_ops::ksamods_store::Error::UserDataExists(_))
        );
        let reported = ops_failed(e);
        if taken {
            eprintln!("{}", t!("shared.use_as"));
        }
        reported
    })?;
    show_plan(&done.instance, &done.plan, &loaded.index);
    println!(
        "{}",
        t!(
            "shared.installed",
            name = done.entry.name,
            version = done.version,
            instance = done.instance
        )
    );
    Ok(())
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

/// `screenshots`: the instance's, newest first (M11).
pub fn screenshots(instance: Option<&str>, json: bool) -> Result<(), Reported> {
    let (name, dir, shots) = ksamods_ops::screenshots::list(instance).map_err(ops_failed)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&shots).expect("serializes")
        );
        return Ok(());
    }
    if shots.is_empty() {
        println!(
            "{}",
            t!("screenshots.none", name = name, dir = dir.display())
        );
        return Ok(());
    }
    for s in &shots {
        let taken = s.taken.as_deref().unwrap_or("-");
        let size = match (s.width, s.height) {
            (Some(w), Some(h)) => format!("{w}x{h}"),
            _ => "-".into(),
        };
        println!("{taken:19}  {size:>9}  {}", s.path.display());
    }
    Ok(())
}

/// `saves show <name>`: the in-game time, systems and vessels (M16).
fn show(name: &str, instance: Option<&str>, json: bool) -> Result<(), Reported> {
    let d = user_data::save_details(instance, name).map_err(ops_failed)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&d).expect("serializes"));
        return Ok(());
    }
    println!("{}", t!("save.time", time = d.time.short()));
    println!("{}", t!("save.systems", systems = d.systems.join(", ")));
    if d.vessels.is_empty() {
        println!("{}", t!("save.no_vessels"));
    }
    for v in &d.vessels {
        println!("  {}", vessel_line(v));
    }
    Ok(())
}

/// `Gemini7 (kitten) · Low orbit of Earth · Freefall · 3,396 kg`
pub fn vessel_line(v: &ksamods_ops::ksamods_game::save::Vessel) -> String {
    use ksamods_ops::ksamods_game::save::words;
    let mut parts = vec![if v.kitten {
        t!("save.kitten", name = v.name).to_string()
    } else {
        v.name.clone()
    }];
    match (&v.region, &v.body) {
        (Some(r), Some(b)) => {
            parts.push(t!("save.region_of", region = words(r), body = b).to_string())
        }
        (Some(r), None) => parts.push(words(r)),
        (None, Some(b)) => parts.push(b.clone()),
        (None, None) => {}
    }
    if let Some(s) = &v.situation {
        parts.push(words(s));
    }
    if let Some(kg) = v.mass_kg {
        parts.push(format!("{kg:.0} kg"));
    }
    parts.join(" · ")
}

/// `vehicles model <name>`: what the 3D preview would draw (M13), for
/// checking it against the game; hidden from the help.
fn model(name: &str, instance: Option<&str>) -> Result<(), Reported> {
    let m = ksamods_ops::preview::vehicle(instance, name).map_err(ops_failed)?;
    let triangles: usize = m
        .draws
        .iter()
        .map(|d| m.meshes[d.mesh].indices.len() / 3)
        .sum();
    println!(
        "{} draws, {} meshes, {} textures, {} triangles",
        m.draws.len(),
        m.meshes.len(),
        m.textures.len(),
        triangles
    );
    let mut formats: Vec<String> = m
        .textures
        .iter()
        .map(|t| {
            format!(
                "{}:{}x{}/{}",
                t.vk_format,
                t.width,
                t.height,
                t.levels.len()
            )
        })
        .collect();
    formats.sort();
    formats.dedup();
    println!("texture formats: {}", formats.join(" "));
    for (id, _) in &m.missing {
        println!("missing part: {id}");
    }
    Ok(())
}

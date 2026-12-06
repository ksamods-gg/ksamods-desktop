//! ksamods.gg's own features (M18 to M21): ratings, follows, notifications,
//! instances kept on the account, and publishing packs.

use std::path::PathBuf;

use ksamods_ops::site::{self, PackForm};
use rust_i18n::t;

use crate::setup::{fail, ops_failed};
use crate::{Reported, mod_cmds};

fn print_json<T: serde::Serialize>(value: &T) {
    println!(
        "{}",
        serde_json::to_string_pretty(value).expect("serializes")
    );
}

/// `ksamods rate <mod> <1-5> [--review <text>]`, or `--remove`.
pub fn rate(
    id: &str,
    stars: Option<u8>,
    review: Option<&str>,
    remove: bool,
) -> Result<(), Reported> {
    if remove {
        site::unrate(id).map_err(ops_failed)?;
        println!("{}", t!("site.unrated", id = id));
        return Ok(());
    }
    let Some(stars @ 1..=5) = stars else {
        return Err(fail(t!("site.bad_stars")));
    };
    site::rate(id, stars, review).map_err(ops_failed)?;
    println!("{}", t!("site.rated", id = id, stars = stars));
    Ok(())
}

pub fn follow(id: &str, on: bool) -> Result<(), Reported> {
    if on {
        site::follow("mod", id).map_err(ops_failed)?;
        println!("{}", t!("site.followed", id = id));
    } else {
        site::unfollow("mod", id).map_err(ops_failed)?;
        println!("{}", t!("site.unfollowed", id = id));
    }
    Ok(())
}

pub fn follows(json: bool) -> Result<(), Reported> {
    let follows = site::follows().map_err(ops_failed)?;
    if json {
        print_json(&follows);
    } else if follows.is_empty() {
        println!("{}", t!("site.no_follows"));
    } else {
        for f in follows {
            println!("{}  ({})", f.id, f.kind);
        }
    }
    Ok(())
}

/// The newest notifications, unread first marked with `*`; `--read` marks
/// them all read.
pub fn notifications(read: bool, json: bool) -> Result<(), Reported> {
    let all = site::notifications().map_err(ops_failed)?;
    if json {
        print_json(&all);
    } else if all.is_empty() {
        println!("{}", t!("site.no_notifications"));
    } else {
        for n in &all {
            let date = n.created_at.as_deref().unwrap_or_default();
            let date = date.get(..10).unwrap_or(date);
            let mark = if n.read { ' ' } else { '*' };
            println!("{mark} {date}  {}", n.text());
        }
    }
    if read {
        site::read_notifications().map_err(ops_failed)?;
        if !json {
            println!("{}", t!("site.notifications_read"));
        }
    }
    Ok(())
}

/// Prints each new notification as the site sends it, until stopped.
pub fn watch_notifications() -> Result<(), Reported> {
    let seen = std::cell::RefCell::new(
        site::notifications()
            .map_err(ops_failed)?
            .into_iter()
            .map(|n| n.id)
            .collect::<std::collections::BTreeSet<_>>(),
    );
    println!("{}", t!("site.watching"));
    let notified = || {
        let Ok(all) = site::notifications() else {
            return;
        };
        for n in all.iter().rev() {
            if seen.borrow_mut().insert(n.id.clone()) {
                println!("* {}", n.text());
            }
        }
    };
    // ponytail: --watch stops on the first dropped connection; reconnect
    // here as the app does if anyone keeps it running for long.
    site::listen(&notified, &|| false).map_err(ops_failed)
}

pub fn sync_list(json: bool) -> Result<(), Reported> {
    let kept = site::kept().map_err(ops_failed)?;
    if json {
        print_json(&kept);
    } else if kept.is_empty() {
        println!("{}", t!("site.none_kept"));
    } else {
        for k in kept {
            let at = k.updated_at.unwrap_or_default();
            let shared = k
                .shared
                .map(|id| format!("  {}", t!("site.shared_at", id = id)))
                .unwrap_or_default();
            println!("{}  {}{shared}", k.name, at.get(..10).unwrap_or(&at));
        }
    }
    Ok(())
}

pub fn sync_push(instance: Option<&str>) -> Result<(), Reported> {
    let name = site::push(instance).map_err(ops_failed)?;
    println!("{}", t!("site.pushed", name = name));
    Ok(())
}

/// Makes a new instance from one kept on the account and installs its mods.
pub fn sync_pull(name: &str, new_name: Option<&str>, offline: bool) -> Result<(), Reported> {
    let kept = site::fetch(name).map_err(ops_failed)?;
    let new_name = new_name.unwrap_or(name);
    let created = site::create_from(&kept, new_name).map_err(ops_failed)?;
    println!("{}", t!("site.pulled", name = created.name));
    mod_cmds::import_list(&kept.mods, Some(&created.name), false, offline)
}

pub fn sync_delete(name: &str) -> Result<(), Reported> {
    site::forget(name).map_err(ops_failed)?;
    println!("{}", t!("site.forgot", name = name));
    Ok(())
}

/// Shares a kept instance on a public page, or takes the page down.
pub fn sync_share(name: &str, on: bool) -> Result<(), Reported> {
    if on {
        let shared = site::share(name).map_err(ops_failed)?;
        println!("{}", t!("site.shared", name = name, url = shared.url));
    } else {
        site::unshare(name).map_err(ops_failed)?;
        println!("{}", t!("site.unshared", name = name));
    }
    Ok(())
}

/// Makes a new instance from someone's shared one and installs its mods.
pub fn sync_get(id: &str, new_name: Option<&str>, offline: bool) -> Result<(), Reported> {
    let shared = site::shared_instance(id).map_err(ops_failed)?;
    let name = new_name.unwrap_or(&shared.name);
    let created = site::create_from(&shared.data, name).map_err(ops_failed)?;
    println!("{}", t!("site.got_shared", name = created.name));
    mod_cmds::import_list(&shared.data.mods, Some(&created.name), false, offline)
}

/// What `ksamods pack publish` was given.
pub struct PublishArgs {
    pub of: Option<String>,
    pub id: Option<String>,
    pub version: String,
    pub name: String,
    pub authors: String,
    pub summary: String,
    pub description: Option<String>,
    pub changelog: Option<String>,
    pub license: String,
    pub tags: Vec<String>,
    pub forums: String,
    pub repository: Option<String>,
    pub game_min: Option<String>,
    pub icon: Option<PathBuf>,
}

/// Publishes the instance's enabled mods as a pack, or the next version of
/// one, through ksamods.gg.
pub fn pack_publish(instance: Option<&str>, args: PublishArgs) -> Result<(), Reported> {
    if args.of.is_none() && args.id.is_none() {
        return Err(fail(t!("site.pack_needs_id")));
    }
    let target = ksamods_ops::mods::target(instance, false, &|_| {}).map_err(ops_failed)?;
    let mods: Vec<(String, String)> = target
        .instance
        .file
        .mods
        .iter()
        .filter(|(_, m)| m.enabled)
        .map(|(id, m)| (id.clone(), m.version.clone()))
        .collect();
    if mods.is_empty() {
        return Err(fail(t!("site.pack_no_mods", name = target.instance.name)));
    }
    let form = PackForm {
        of: args.of,
        id: args.id.unwrap_or_default(),
        version: args.version,
        name: args.name,
        authors: args.authors,
        summary: args.summary,
        description: args.description.unwrap_or_default(),
        changelog: args.changelog.unwrap_or_default(),
        license: args.license,
        tags: args.tags,
        forums: args.forums,
        repository: args.repository.unwrap_or_default(),
        game_min: args.game_min,
        mods,
    };
    let url = site::publish_pack(&form, args.icon.as_deref()).map_err(ops_failed)?;
    println!(
        "{}",
        t!("site.pack_published", count = form.mods.len(), url = url)
    );
    Ok(())
}

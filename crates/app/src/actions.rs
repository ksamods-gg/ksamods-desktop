//! What the app's buttons do: each runs an ops call as a task, worded like
//! the CLI.

use gpui_kit::*;
use ksamods_ops::adopt::{self, Outcome};
use ksamods_ops::ksamods_core::model::{Index, PackVersion};
use ksamods_ops::ksamods_core::names;
use ksamods_ops::ksamods_core::resolve::{Choices, Plan};
use ksamods_ops::ksamods_index::{MAX_AGE, Policy};
use ksamods_ops::ksamods_store::backup::Backup;
use ksamods_ops::ksamods_store::mod_list::ModList;
use ksamods_ops::mods::{self, Flag, Target};
use ksamods_ops::{OnEvent, env, instances, launch, packs, presets, shared, text, user_data};
use rust_i18n::t;

use crate::tasks::{Say, Tasks, events};
use crate::telemetry;

fn err(e: ksamods_ops::Error) -> String {
    tracing::error!(error = %e, "operation failed");
    text::error(&e)
}

fn index(on: OnEvent) -> Result<Index, String> {
    Ok(env::load_index(Policy::IfOlderThan(MAX_AGE), on)
        .map_err(err)?
        .index)
}

/// The key of tasks that change an instance's mods.
pub fn mods_key(instance: &str) -> String {
    format!("mods:{instance}")
}

/// The key of a running library move.
pub const LIBRARY_KEY: &str = "library";

/// Moves the library with its instances and backups (M9).
pub fn move_library(tasks: &Entity<Tasks>, to: std::path::PathBuf, cx: &mut App) {
    let title = t!("tasks.move_library").to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            LIBRARY_KEY.to_string(),
            true,
            move |say| {
                let (moved, missing) = ksamods_ops::env::move_library(&to).map_err(err)?;
                if !missing.is_empty() {
                    say(
                        t!("settings.library_missing", list = missing.join(", ")).to_string(),
                        true,
                    );
                }
                Ok(t!("settings.library_moved", dir = moved.root().display()).to_string())
            },
            cx,
        )
    });
}

pub fn launch_key(instance: &str) -> String {
    format!("launch:{instance}")
}

/// Says the plan, then runs it unless it's blocked. With `pack`, records
/// that pack version too, even when no mod changes.
fn change(
    target: &mut Target,
    index: &Index,
    plan: &Plan,
    pack: Option<&PackVersion>,
    say: Say,
    on: OnEvent,
) -> Result<String, String> {
    for note in &plan.notes {
        say(text::note(note), true);
    }
    if !plan.can_run() {
        let blockers: Vec<String> = plan.blockers.iter().map(text::blocker).collect();
        return Err(blockers.join("\n"));
    }
    if plan.steps.is_empty() && pack.is_none() {
        return Ok(t!("tasks.nothing").to_string());
    }
    for step in &plan.steps {
        say(text::step(step), false);
    }
    match pack {
        Some(pack) => target.run_pack(index, plan, pack, on),
        None => target.run(index, plan, on),
    }
    .map_err(err)?;
    Ok(t!("plan.done", name = target.instance.name).to_string())
}

pub fn install(tasks: &Entity<Tasks>, instance: String, id: String, cx: &mut App) {
    let title = t!("tasks.install", id = id, name = instance).to_string();
    let key = mods_key(&instance);
    let stats = telemetry::usage_on(cx);
    let about = id.clone();
    let installed = (instance.clone(), id.clone());
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            true,
            move |say| {
                let on = events(say);
                let mut target = mods::target(Some(&instance), true, &on).map_err(err)?;
                let index = index(&on)?;
                let wants = mods::wants(std::slice::from_ref(&id));
                let plan = target.plan_install(&index, &wants, &Choices::default());
                let done = change(&mut target, &index, &plan, None, say, &on)?;
                if stats && !plan.steps.is_empty() {
                    telemetry::post("mod_installed", &[("mod", &id)]);
                }
                Ok(done)
            },
            cx,
        );
        tasks.about(about);
        tasks.installed(installed);
    });
}

/// What installing `id` into `instance` would do, for the plan dialog.
pub fn plan_install(instance: &str, id: &str) -> Result<(Plan, Index), String> {
    let target = mods::target(Some(instance), false, &|_| {}).map_err(err)?;
    let index = index(&|_| {})?;
    let wants = mods::wants(&[id.to_string()]);
    let plan = target.plan_install(&index, &wants, &Choices::default());
    Ok((plan, index))
}

pub fn remove(tasks: &Entity<Tasks>, instance: String, id: String, cx: &mut App) {
    let title = t!("tasks.remove", id = id, name = instance).to_string();
    let key = mods_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            true,
            move |say| {
                let on = events(say);
                let mut target = mods::target(Some(&instance), true, &on).map_err(err)?;
                let index = index(&on)?;
                let plan = target.plan_remove(&index, &[id]);
                change(&mut target, &index, &plan, None, say, &on)
            },
            cx,
        )
    });
}

/// Updates `ids`, or every mod when empty. The plan is made again here, so
/// it reflects the instance as it is when the task starts.
pub fn update(tasks: &Entity<Tasks>, instance: String, ids: Vec<String>, cx: &mut App) {
    let title = match ids.as_slice() {
        [id] => t!("tasks.update", id = id, name = instance).to_string(),
        _ => t!("tasks.update_all", name = instance).to_string(),
    };
    let key = mods_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            true,
            move |say| {
                let on = events(say);
                let mut target = mods::target(Some(&instance), true, &on).map_err(err)?;
                let index = index(&on)?;
                let plan = target.plan_update(&index, &ids);
                change(&mut target, &index, &plan, None, say, &on)
            },
            cx,
        )
    });
}

/// The update plan for an instance, without changing anything.
pub fn plan_update(instance: &str, ids: &[String]) -> Result<(Plan, Index), String> {
    let target = mods::target(Some(instance), false, &|_| {}).map_err(err)?;
    let index = index(&|_| {})?;
    Ok((target.plan_update(&index, ids), index))
}

pub fn set_flag(tasks: &Entity<Tasks>, instance: String, id: String, flag: Flag, cx: &mut App) {
    let (title_key, done_key) = match flag {
        Flag::Enable => ("tasks.enable", "mods.enabled"),
        Flag::Disable => ("tasks.disable", "mods.disabled"),
        Flag::Pin => ("tasks.pin", "mods.pinned"),
        Flag::Unpin => ("tasks.unpin", "mods.unpinned"),
    };
    let title = t!(title_key, id = id).to_string();
    let key = mods_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            false,
            move |_| {
                let mut target = mods::target(Some(&instance), true, &|_| {}).map_err(err)?;
                let done = target.set_flag(&[id], flag).map_err(err)?;
                Ok(done
                    .iter()
                    .map(|(id, version)| t!(done_key, id = id, version = version).to_string())
                    .collect::<Vec<_>>()
                    .join("\n"))
            },
            cx,
        )
    });
}

/// What the last launch of an instance that failed points at; its card on
/// the instance page shows it until the next good launch or a dismiss.
#[derive(Clone)]
pub struct LaunchFailure {
    /// Unix seconds.
    pub at: u64,
    pub never_started: bool,
    /// The first mod a failure line names, and that line.
    pub suspect: Option<(String, String)>,
    pub loader: String,
    pub log: std::path::PathBuf,
    /// Where to tell the suspect's author: its issues or source link.
    pub report_url: Option<String>,
}

// ponytail: one process-wide map, written by the play task's thread; move it
// onto Tasks if a second page ever needs to react to it.
static FAILURES: std::sync::Mutex<std::collections::BTreeMap<String, LaunchFailure>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

pub fn launch_failure(instance: &str) -> Option<LaunchFailure> {
    FAILURES
        .lock()
        .unwrap()
        .get(&instance.to_lowercase())
        .cloned()
}

pub fn dismiss_failure(instance: &str) {
    FAILURES.lock().unwrap().remove(&instance.to_lowercase());
}

/// The link to report a problem to a mod's author.
fn report_url(index: &Index, id: &str) -> Option<String> {
    let links = &index.listing(id)?.authored.as_ref()?.links;
    let find = |word: &str| {
        links
            .iter()
            .find(|(label, _)| label.to_lowercase().contains(word))
            .map(|(_, url)| url.clone())
    };
    find("issue").or_else(|| find("source"))
}

/// Starts the game for `instance` and watches it until it closes.
pub fn play(tasks: &Entity<Tasks>, instance: String, cx: &mut App) {
    play_without(tasks, instance, None, cx)
}

/// Disables `disable` first, when given, in the same task, so the launch
/// can't start before it's done.
pub fn play_without(
    tasks: &Entity<Tasks>,
    instance: String,
    disable: Option<String>,
    cx: &mut App,
) {
    let title = t!("tasks.play", name = instance).to_string();
    let key = launch_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            true,
            move |say| {
                let on = events(say);
                if let Some(id) = disable {
                    let mut target = mods::target(Some(&instance), true, &on).map_err(err)?;
                    for (id, version) in target.set_flag(&[id], Flag::Disable).map_err(err)? {
                        say(
                            t!("mods.disabled", id = id, version = version).to_string(),
                            false,
                        );
                    }
                }
                let index = index(&on)?;
                let running = launch::start(Some(&instance), &[], &index, &on).map_err(err)?;
                say(
                    t!(
                        "launch.started",
                        name = running.instance,
                        loader = running.loader.id,
                        version = running.loader.version
                    )
                    .to_string(),
                    false,
                );
                let loader = format!("{} {}", running.loader.id, running.loader.version);
                // Blocks this background thread until the game closes.
                let outcome = running.wait(&on).map_err(err)?;
                if outcome.failed() {
                    let suspect = outcome
                        .report
                        .suspects
                        .first()
                        .map(|s| (s.id.clone(), s.line.clone()));
                    let failure = LaunchFailure {
                        at: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |d| d.as_secs()),
                        never_started: !outcome.report.game_started,
                        report_url: suspect.as_ref().and_then(|(id, _)| report_url(&index, id)),
                        suspect,
                        loader,
                        log: outcome.output.clone(),
                    };
                    FAILURES
                        .lock()
                        .unwrap()
                        .insert(instance.to_lowercase(), failure);
                    return Err(text::outcome(&outcome).join("\n"));
                }
                dismiss_failure(&instance);
                Ok(match outcome.played_secs {
                    Some(secs) => t!("launch.played", minutes = secs.div_ceil(60)).to_string(),
                    None => t!("tasks.closed").to_string(),
                })
            },
            cx,
        )
    });
}

/// Copies `instance` to a free name ("MP copy", "MP copy 2"…).
/// Copies the instance's settings to the game without mods.
pub fn copy_settings(tasks: &Entity<Tasks>, instance: String, cx: &mut App) {
    let title = t!("tasks.copy_settings", name = instance).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |_| {
                let to = instances::copy_settings_to_game(&instance).map_err(err)?;
                Ok(t!(
                    "instance.settings_copied",
                    name = instance,
                    path = to.display()
                )
                .to_string())
            },
            cx,
        )
    });
}

/// Saves the instance's game settings as preset `name`, replacing one of
/// that name (M10).
pub fn save_preset(tasks: &Entity<Tasks>, instance: String, name: String, cx: &mut App) {
    let title = t!("tasks.save_preset", name = name).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |_| {
                let instance = presets::save(Some(&instance), &name, true).map_err(err)?;
                Ok(t!("preset.saved", name = name, instance = instance).to_string())
            },
            cx,
        )
    });
}

pub fn apply_preset(tasks: &Entity<Tasks>, instance: String, name: String, cx: &mut App) {
    let title = t!("tasks.apply_preset", name = name, instance = instance).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |_| {
                let instance = presets::apply(Some(&instance), &name).map_err(err)?;
                Ok(t!("preset.applied", name = name, instance = instance).to_string())
            },
            cx,
        )
    });
}

pub fn delete_preset(tasks: &Entity<Tasks>, name: String, cx: &mut App) {
    let title = t!("tasks.delete_preset", name = name).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |_| {
                presets::delete(&name).map_err(err)?;
                Ok(t!("preset.deleted", name = name).to_string())
            },
            cx,
        )
    });
}

pub fn save_profile(tasks: &Entity<Tasks>, instance: String, name: String, cx: &mut App) {
    let title = t!("tasks.save_profile", name = name).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |_| {
                let instance =
                    ksamods_ops::profiles::save(Some(&instance), &name, true).map_err(err)?;
                Ok(t!("profile.saved", name = name, instance = instance).to_string())
            },
            cx,
        )
    });
}

pub fn apply_profile(tasks: &Entity<Tasks>, instance: String, name: String, cx: &mut App) {
    let title = t!("tasks.apply_profile", name = name, instance = instance).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |_| {
                let (instance, count) =
                    ksamods_ops::profiles::apply(Some(&instance), &name).map_err(err)?;
                let line = t!(
                    "profile.applied",
                    name = name,
                    instance = instance,
                    count = count
                );
                Ok(line.to_string())
            },
            cx,
        )
    });
}

pub fn delete_profile(tasks: &Entity<Tasks>, instance: String, name: String, cx: &mut App) {
    let title = t!("tasks.delete_profile", name = name).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |_| {
                let instance =
                    ksamods_ops::profiles::delete(Some(&instance), &name).map_err(err)?;
                Ok(t!("profile.deleted", name = name, instance = instance).to_string())
            },
            cx,
        )
    });
}

pub fn duplicate(tasks: &Entity<Tasks>, instance: String, cx: &mut App) {
    let title = t!("tasks.duplicate", name = instance).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |say| {
                let to = free_name(&t!("instances.copy_name", name = instance))?;
                let (copy, missing) = instances::duplicate(&instance, &to).map_err(err)?;
                if !missing.is_empty() {
                    say(
                        t!("settings.library_missing", list = missing.join(", ")).to_string(),
                        true,
                    );
                }
                Ok(t!(
                    "instance.duplicated",
                    from = instance,
                    name = copy.name,
                    dir = copy.dir.display()
                )
                .to_string())
            },
            cx,
        )
    });
}

pub fn delete_instance(tasks: &Entity<Tasks>, instance: String, cx: &mut App) {
    let title = t!("tasks.delete_instance", name = instance).to_string();
    let key = mods_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            true,
            move |_| {
                let (gone, _, kept) = instances::delete(&instance).map_err(err)?;
                dismiss_failure(&gone.name);
                let mut done = t!("instance.deleted", name = gone.name).to_string();
                if let Some((count, dir)) = kept {
                    done += " ";
                    done += &t!("screenshots.kept", count = count, dir = dir.display());
                }
                Ok(done)
            },
            cx,
        )
    });
}

/// Pins the loader (`None`: the newest that fits, chosen at launch).
pub fn set_loader(
    tasks: &Entity<Tasks>,
    instance: String,
    pin: Option<(String, String)>,
    cx: &mut App,
) {
    let title = t!("tasks.set_loader", name = instance).to_string();
    let key = mods_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            false,
            move |_| {
                let pin_ref = pin.as_ref().map(|(i, v)| (i.as_str(), v.as_str()));
                let name = launch::set_loader(&instance, pin_ref).map_err(err)?;
                Ok(match pin {
                    Some((id, version)) => {
                        t!(
                            "launch.loader_pinned_to",
                            name = name,
                            loader = id,
                            version = version
                        )
                    }
                    None => t!("launch.loader_auto", name = name),
                }
                .to_string())
            },
            cx,
        )
    });
}

/// Saves the arguments the game always gets.
pub fn set_args(tasks: &Entity<Tasks>, instance: String, args: Vec<String>, cx: &mut App) {
    let title = t!("tasks.set_args", name = instance).to_string();
    let key = mods_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            false,
            move |_| {
                let name = launch::set_args(&instance, &args).map_err(err)?;
                Ok(if args.is_empty() {
                    t!("launch.args_cleared", name = name)
                } else {
                    t!("launch.args_set", name = name, args = args.join(" "))
                }
                .to_string())
            },
            cx,
        )
    });
}

pub fn create_instance(tasks: &Entity<Tasks>, name: String, cx: &mut App) {
    let title = t!("tasks.create", name = name).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            false,
            move |_| {
                let (instance, _) = instances::create(&name).map_err(err)?;
                Ok(t!(
                    "instance.created",
                    name = instance.name,
                    dir = instance.dir.display()
                )
                .to_string())
            },
            cx,
        )
    });
}

pub fn activate(tasks: &Entity<Tasks>, name: String, cx: &mut App) {
    let title = t!("tasks.activate", name = name).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            false,
            move |_| {
                let name = instances::activate(&name).map_err(err)?;
                Ok(t!("instance.now_active", name = name).to_string())
            },
            cx,
        )
    });
}

/// A new instance from a copy of the game's own profile (M7).
pub fn import_profile(tasks: &Entity<Tasks>, cx: &mut App) {
    let title = t!("tasks.import_profile").to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |_| {
                let name = free_name(&t!("instances.profile_name"))?;
                let (instance, _) = instances::import_profile(&name).map_err(err)?;
                Ok(t!(
                    "instance.imported",
                    name = instance.name,
                    dir = instance.dir.display()
                )
                .to_string())
            },
            cx,
        )
    });
}

/// Records the instance's unmanaged mod folders that match a release.
pub fn adopt(tasks: &Entity<Tasks>, instance: String, cx: &mut App) {
    let title = t!("tasks.adopt", name = instance).to_string();
    let key = mods_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(title, key, true, move |say| adopt_in(&instance, say), cx)
    });
}

fn adopt_in(instance: &str, say: Say) -> Result<String, String> {
    let on = events(say);
    let mut target = mods::target(Some(instance), true, &on).map_err(err)?;
    let index = index(&on)?;
    let outcomes = adopt::adopt(&mut target, &index, &on).map_err(err)?;
    let mut adopted = 0;
    for (id, outcome) in outcomes {
        let line = match outcome {
            Outcome::Adopted { version } => {
                adopted += 1;
                t!("adopt.adopted", id = id, version = version)
            }
            Outcome::NotListed => t!("adopt.not_listed", id = id),
            Outcome::NoMatch => t!("adopt.no_match", id = id, tried = adopt::TRIED),
        };
        say(line.to_string(), false);
    }
    Ok(t!("adopt.done", count = adopted).to_string())
}

/// The first run's "copy them into a new instance": the game's profile as
/// instance `name`, made active, its mods adopted where the index has them.
pub fn bring_in(tasks: &Entity<Tasks>, name: String, cx: &mut App) {
    let title = t!("tasks.import_profile").to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            mods_key(&name),
            true,
            move |say| {
                let (instance, _) = instances::import_profile(&name).map_err(err)?;
                instances::activate(&instance.name).map_err(err)?;
                adopt_in(&instance.name, say)
            },
            cx,
        )
    });
}

/// The game's profile mods, each with its index listing's newest version
/// when it has one. Loads the index, so off the main thread.
pub fn profile_mods() -> Vec<(String, Option<String>)> {
    let index = index(&|_| {}).ok();
    adopt::in_profile()
        .into_iter()
        .map(|id| {
            let newest = index
                .as_ref()
                .and_then(|i| i.listing(&id))
                .and_then(|l| {
                    l.releases
                        .iter()
                        .filter(|r| !r.yanked)
                        .max_by_key(|r| r.semver())
                })
                .map(|r| r.version.clone());
            (id, newest)
        })
        .collect()
}

/// The instance's saves and vehicles, by name.
pub fn user_data(instance: &str) -> Result<(Vec<user_data::Entry>, Vec<user_data::Entry>), String> {
    let (_, saves) = user_data::list(Some(instance), user_data::Kind::Save).map_err(err)?;
    let (_, vehicles) = user_data::list(Some(instance), user_data::Kind::Vehicle).map_err(err)?;
    Ok((saves, vehicles))
}

/// Renames a save or vehicle of the instance (folder and `meta.toml`).
pub fn rename_user_data(
    tasks: &Entity<Tasks>,
    instance: String,
    kind: user_data::Kind,
    from: String,
    to: String,
    cx: &mut App,
) {
    let title = t!("tasks.rename_user_data", name = from).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |_| {
                let e = user_data::rename(Some(&instance), kind, &from, &to).map_err(err)?;
                Ok(t!("user_data.renamed_short", from = from, to = e.name).to_string())
            },
            cx,
        )
    });
}

/// Installs a vehicle or save from the index into `instance`, with the
/// mods it needs, as `as_name` when its own name is taken (RFC 0085).
pub fn install_shared(
    tasks: &Entity<Tasks>,
    instance: String,
    kind: user_data::Kind,
    id: String,
    as_name: Option<String>,
    cx: &mut App,
) {
    let title = t!("tasks.install", id = id, name = instance).to_string();
    let key = mods_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            true,
            move |say| {
                let on = events(say);
                let listings = shared::load(kind, Policy::IfOlderThan(MAX_AGE)).map_err(err)?;
                let listing = shared::find(&listings, &id).map_err(err)?;
                let index = index(&on)?;
                let done = shared::install(
                    Some(&instance),
                    kind,
                    &index,
                    listing,
                    None,
                    as_name.as_deref(),
                    &on,
                )
                .map_err(err)?;
                Ok(t!(
                    "shared.installed",
                    name = done.entry.name,
                    version = done.version,
                    instance = done.instance
                )
                .to_string())
            },
            cx,
        )
    });
}

/// The instance's backups, newest first.
/// A backup and the folders it holds files in.
pub type BackupInfo = (Backup, Vec<&'static str>);

/// The instance's backups, newest first, with the folders each holds.
pub fn backups(instance: &str) -> Result<Vec<BackupInfo>, String> {
    let list = mods::target(Some(instance), false, &|_| {})
        .and_then(|t| t.backups())
        .map_err(err)?;
    Ok(list
        .into_iter()
        .map(|b| {
            let folders = ksamods_ops::ksamods_store::backup::folders(&b.path).unwrap_or_default();
            (b, folders)
        })
        .collect())
}

pub fn backup_now(tasks: &Entity<Tasks>, instance: String, cx: &mut App) {
    let title = t!("tasks.backup", name = instance).to_string();
    let key = mods_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            false,
            move |say| {
                let on = events(say);
                let target = mods::target(Some(&instance), true, &on).map_err(err)?;
                let made = target.backup("manual", &|_| {}).map_err(err)?;
                Ok(t!("backup.made", name = made.name).to_string())
            },
            cx,
        )
    });
}

/// What restoring the backup `name` installs.
pub fn plan_restore(instance: &str, name: &str) -> Result<(Plan, Index), String> {
    let target = mods::target(Some(instance), false, &|_| {}).map_err(err)?;
    let index = index(&|_| {})?;
    let (_, _, plan) = target.plan_restore(&index, name).map_err(err)?;
    Ok((plan, index))
}

pub fn restore(tasks: &Entity<Tasks>, instance: String, name: String, cx: &mut App) {
    let title = t!("tasks.restore", name = instance).to_string();
    let key = mods_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            true,
            move |say| {
                let on = events(say);
                let mut target = mods::target(Some(&instance), true, &on).map_err(err)?;
                let index = index(&on)?;
                let (from, list, plan) = target.plan_restore(&index, &name).map_err(err)?;
                if !plan.can_run() {
                    let blockers: Vec<String> = plan.blockers.iter().map(text::blocker).collect();
                    return Err(blockers.join("\n"));
                }
                for step in &plan.steps {
                    say(text::step(step), false);
                }
                target
                    .restore(&index, &from, &list, &plan, &on)
                    .map_err(err)?;
                Ok(t!("backup.restored", name = from.name, instance = instance).to_string())
            },
            cx,
        )
    });
}

pub fn delete_backup(tasks: &Entity<Tasks>, instance: String, name: String, cx: &mut App) {
    let title = t!("tasks.delete_backup", name = name).to_string();
    let key = mods_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            false,
            move |_| {
                let target = mods::target(Some(&instance), true, &|_| {}).map_err(err)?;
                let gone = target.delete_backup(&name).map_err(err)?;
                Ok(t!("backup.deleted", name = gone.name).to_string())
            },
            cx,
        )
    });
}

/// `base`, or `base 2`, `base 3`… when that instance exists.
fn free_name(base: &str) -> Result<String, String> {
    let listed = instances::list().map_err(err)?;
    let taken = |n: &str| listed.instances.iter().any(|i| names::same(&i.name, n));
    Ok((1..)
        .map(|i| match i {
            1 => base.to_string(),
            i => format!("{base} {i}"),
        })
        .find(|n| !taken(n))
        .expect("some name is free"))
}

/// What making an instance from the pack `id` at `version` installs.
pub fn plan_new_pack(id: &str, version: &str) -> Result<(Plan, Index), String> {
    let index = index(&|_| {})?;
    let (_, v) = packs::find(&index, id, Some(version)).map_err(err)?;
    let plan = packs::plan_new(&index, v, &|_| {}).map_err(err)?;
    Ok((plan, index))
}

/// Makes a new instance, named after the pack, from `id` at `version`.
pub fn install_pack(
    tasks: &Entity<Tasks>,
    id: String,
    version: String,
    name: String,
    cx: &mut App,
) {
    let title = t!("tasks.pack_install", name = name).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |say| {
                let on = events(say);
                let index = index(&on)?;
                let (_, v) = packs::find(&index, &id, Some(&version)).map_err(err)?;
                for step in &packs::plan_new(&index, v, &on).map_err(err)?.steps {
                    say(text::step(step), false);
                }
                let name = free_name(&name)?;
                match packs::install_new(&index, v, &name, &on) {
                    Ok(name) => Ok(t!("pack.installed", name = name).to_string()),
                    Err(e) => Err(format!(
                        "{}
{}",
                        err(e),
                        t!("tasks.pack_finish", name = name)
                    )),
                }
            },
            cx,
        )
    });
}

/// The plan that moves `instance` to its pack's newest version.
pub fn plan_pack_update(instance: &str) -> Result<(Plan, Index), String> {
    let target = mods::target(Some(instance), false, &|_| {}).map_err(err)?;
    let index = index(&|_| {})?;
    let v = packs::for_update(&target, &index, None).map_err(err)?;
    Ok((target.plan_pack(&index, v), index))
}

/// Moves `instance` to `version` of its pack.
pub fn update_pack(tasks: &Entity<Tasks>, instance: String, version: String, cx: &mut App) {
    let title = t!("tasks.pack_update", name = instance, version = version).to_string();
    let key = mods_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            true,
            move |say| {
                let on = events(say);
                let mut target = mods::target(Some(&instance), true, &on).map_err(err)?;
                let index = index(&on)?;
                let v = packs::for_update(&target, &index, Some(&version)).map_err(err)?;
                let plan = target.plan_pack(&index, v);
                change(&mut target, &index, &plan, Some(v), say, &on)
            },
            cx,
        )
    });
}

/// Where a pack instance stands against its pack.
#[derive(Clone)]
pub struct PackStatus {
    pub name: String,
    pub newest: String,
    /// Moving to `newest` changes something, or finishes a failed install.
    pub pending: bool,
}

/// `None` for an instance not made from a pack.
pub fn pack_status(instance: &str) -> Result<Option<PackStatus>, String> {
    let target = mods::target(Some(instance), false, &|_| {}).map_err(err)?;
    let Some(current) = target.instance.file.pack.clone() else {
        return Ok(None);
    };
    let index = index(&|_| {})?;
    let v = packs::for_update(&target, &index, None).map_err(err)?;
    let plan = target.plan_pack(&index, v);
    Ok(Some(PackStatus {
        name: v.authored.name.clone(),
        newest: v.authored.version.clone(),
        pending: !plan.steps.is_empty() || current.version != v.authored.version,
    }))
}

fn load_list(path: &std::path::Path) -> Result<ModList, String> {
    ModList::load(path).map_err(|e| text::store_error(&e))
}

/// What importing the mod list at `path` into `instance` installs.
pub fn plan_import(instance: &str, path: &std::path::Path) -> Result<(Plan, Index), String> {
    let list = load_list(path)?;
    let target = mods::target(Some(instance), false, &|_| {}).map_err(err)?;
    let index = index(&|_| {})?;
    Ok((target.plan_import(&index, &list), index))
}

/// Installs the mod list at `path` into `instance`, then sets its flags.
pub fn import(tasks: &Entity<Tasks>, instance: String, path: std::path::PathBuf, cx: &mut App) {
    let title = t!("tasks.import", name = instance).to_string();
    let key = mods_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            true,
            move |say| {
                let on = events(say);
                let list = load_list(&path)?;
                let mut target = mods::target(Some(&instance), true, &on).map_err(err)?;
                let index = index(&on)?;
                let plan = target.plan_import(&index, &list);
                change(&mut target, &index, &plan, None, say, &on)?;
                target.apply_list_flags(&list).map_err(err)?;
                Ok(t!("plan.done", name = instance).to_string())
            },
            cx,
        )
    });
}

/// Keeps the instance on the player's ksamods.gg account (M20).
pub fn sync_push(tasks: &Entity<Tasks>, instance: String, cx: &mut App) {
    let title = t!("tasks.sync_push", name = instance).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |_| {
                let name = ksamods_ops::site::push(Some(&instance)).map_err(err)?;
                Ok(t!("site.pushed", name = name).to_string())
            },
            cx,
        )
    });
}

/// Makes a new instance from one kept on the account and installs its mods,
/// as an import does; a name already taken gets a number.
pub fn sync_pull(tasks: &Entity<Tasks>, name: String, cx: &mut App) {
    let title = t!("tasks.sync_pull", name = name).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |say| {
                let kept = ksamods_ops::site::fetch(&name).map_err(err)?;
                set_up(&kept, &name, say)
            },
            cx,
        )
    });
}

/// The same for someone's shared instance, already fetched.
pub fn get_shared(tasks: &Entity<Tasks>, shared: ksamods_ops::site::SharedInstance, cx: &mut App) {
    let title = t!("tasks.sync_pull", name = shared.name).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |say| set_up(&shared.data, &shared.name, say),
            cx,
        )
    });
}

/// A new instance from `kept`, named `name` or the next free name after it,
/// with its mods installed.
fn set_up(kept: &ksamods_ops::site::Kept, name: &str, say: Say) -> Result<String, String> {
    let on = events(say);
    let created = ksamods_ops::site::create_from(kept, &free_name(name)?).map_err(err)?;
    let mut target = mods::target(Some(&created.name), true, &on).map_err(err)?;
    let index = index(&on)?;
    let plan = target.plan_import(&index, &kept.mods);
    change(&mut target, &index, &plan, None, say, &on)?;
    target.apply_list_flags(&kept.mods).map_err(err)?;
    Ok(t!("plan.done", name = created.name).to_string())
}

/// Publishes a pack through ksamods.gg (M21), which opens a pull request.
pub fn publish_pack(
    tasks: &Entity<Tasks>,
    form: ksamods_ops::site::PackForm,
    icon: Option<std::path::PathBuf>,
    cx: &mut App,
) {
    let title = t!("tasks.publish_pack", name = form.name).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |_| {
                let url = ksamods_ops::site::publish_pack(&form, icon.as_deref()).map_err(err)?;
                Ok(t!("site.pack_published", count = form.mods.len(), url = url).to_string())
            },
            cx,
        )
    });
}

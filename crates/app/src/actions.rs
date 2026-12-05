//! What the app's buttons do: each runs an ops call as a task, worded like
//! the CLI.

use gpui_kit::*;
use ksamods_ops::ksamods_core::model::Index;
use ksamods_ops::ksamods_core::resolve::{Choices, Plan};
use ksamods_ops::ksamods_index::{MAX_AGE, Policy};
use ksamods_ops::mods::{self, Flag, Target};
use ksamods_ops::{OnEvent, env, instances, launch, text};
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
    format!("mods:{}", instance.to_lowercase())
}

pub fn launch_key(instance: &str) -> String {
    format!("launch:{}", instance.to_lowercase())
}

/// Says the plan, then runs it unless it's blocked.
fn change(
    target: &mut Target,
    index: &Index,
    plan: &Plan,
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
    if plan.steps.is_empty() {
        return Ok(t!("tasks.nothing").to_string());
    }
    for step in &plan.steps {
        say(text::step(step), false);
    }
    target.run(index, plan, on).map_err(err)?;
    Ok(t!("plan.done", name = target.instance.name).to_string())
}

pub fn install(tasks: &Entity<Tasks>, instance: String, id: String, cx: &mut App) {
    let title = t!("tasks.install", id = id, name = instance).to_string();
    let key = mods_key(&instance);
    let stats = telemetry::usage_on(cx);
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
                let done = change(&mut target, &index, &plan, say, &on)?;
                if stats && !plan.steps.is_empty() {
                    telemetry::post("mod_installed", &[("mod", &id)]);
                }
                Ok(done)
            },
            cx,
        )
    });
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
                change(&mut target, &index, &plan, say, &on)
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
                change(&mut target, &index, &plan, say, &on)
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

/// Starts the game for `instance` and watches it until it closes.
pub fn play(tasks: &Entity<Tasks>, instance: String, cx: &mut App) {
    let title = t!("tasks.play", name = instance).to_string();
    let key = launch_key(&instance);
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            key,
            true,
            move |say| {
                let on = events(say);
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
                // Blocks this background thread until the game closes.
                let outcome = running.wait(&on).map_err(err)?;
                if outcome.failed() {
                    return Err(text::outcome(&outcome).join("\n"));
                }
                Ok(match outcome.played_secs {
                    Some(secs) => t!("launch.played", minutes = secs.div_ceil(60)).to_string(),
                    None => t!("tasks.closed").to_string(),
                })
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

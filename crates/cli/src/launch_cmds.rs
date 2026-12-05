//! `launch` and `instance args`; the work is in `ksamods_ops::launch`.

use std::path::Path;

use ksamods_game::logs;
use ksamods_index::Policy;
use ksamods_ops::launch;
use rust_i18n::t;

use crate::Reported;
use crate::setup::{ops_failed, print_event};

pub fn launch(
    instance: Option<&str>,
    extra: &[String],
    detach: bool,
    offline: bool,
) -> Result<(), Reported> {
    let policy = if offline {
        Policy::Offline
    } else {
        Policy::IfOlderThan(ksamods_index::MAX_AGE)
    };
    let loaded = ksamods_ops::env::load_index(policy, &print_event).map_err(ops_failed)?;
    let running =
        launch::start(instance, extra, &loaded.index, &print_event).map_err(ops_failed)?;
    println!(
        "{}",
        t!(
            "launch.started",
            name = running.instance,
            loader = running.loader.id,
            version = running.loader.version
        )
    );
    if detach {
        println!("{}", t!("launch.detached"));
        return Ok(());
    }
    let outcome = running.wait(&print_event).map_err(ops_failed)?;
    if let Some(secs) = outcome.played_secs {
        println!("{}", t!("launch.played", minutes = secs.div_ceil(60)));
    }
    if outcome.failed() {
        explain(&outcome.report, &outcome.output, outcome.exit_ok);
        return Err(Reported);
    }
    Ok(())
}

/// What went wrong, from what the logs show, and where to look.
fn explain(report: &logs::Report, output: &Path, exit_ok: bool) {
    if !report.game_started {
        eprintln!("{}", t!("launch.never_started"));
        let text = std::fs::read_to_string(output).unwrap_or_default();
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        for line in &lines[lines.len().saturating_sub(10)..] {
            eprintln!("    {line}");
        }
    } else if report.crashed || !exit_ok {
        eprintln!("{}", t!("launch.crashed"));
    }
    for s in &report.suspects {
        eprintln!("  {}", t!("launch.suspect", id = s.id, line = s.line));
    }
    if !report.suspects.is_empty() {
        eprintln!("  {}", t!("launch.suspect_hint"));
    }
    for e in &report.errors {
        eprintln!("    {e}");
    }
    eprintln!("{}", t!("launch.logs", path = output.display()));
    for log in &report.game_logs {
        eprintln!("  {}", log.display());
    }
}

pub fn set_args(name: &str, args: &[String]) -> Result<(), Reported> {
    let name = launch::set_args(name, args).map_err(ops_failed)?;
    if args.is_empty() {
        println!("{}", t!("launch.args_cleared", name = name));
    } else {
        println!(
            "{}",
            t!("launch.args_set", name = name, args = args.join(" "))
        );
    }
    Ok(())
}

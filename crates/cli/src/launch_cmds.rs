//! `launch` and `instance args`; the work is in `ksamods_ops::launch`.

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
        for line in ksamods_ops::text::outcome(&outcome) {
            eprintln!("{line}");
        }
        return Err(Reported);
    }
    Ok(())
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

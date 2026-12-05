use std::process::ExitCode;

use clap::{Parser, Subcommand};
use ksamods_core::channel::Channel;
use rust_i18n::t;

mod index_cmds;

rust_i18n::i18n!("../../locales", fallback = "en");

#[derive(Parser)]
#[command(name = "ksamods", version, about = t!("cli.about").to_string())]
struct Cli {
    /// Don't go to the network; use the cached index only.
    #[arg(long, global = true, help = t!("cli.offline").to_string())]
    offline: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = t!("cli.refresh").to_string())]
    Refresh,
    #[command(about = t!("cli.search").to_string())]
    Search {
        #[arg(help = t!("cli.search_query").to_string())]
        query: Vec<String>,
        #[arg(long, default_value = "stable", help = t!("cli.channel").to_string())]
        channel: Channel,
        #[arg(long, help = t!("cli.json").to_string())]
        json: bool,
    },
    #[command(about = t!("cli.show").to_string())]
    Show {
        #[arg(help = t!("cli.show_id").to_string())]
        id: String,
        #[arg(long, help = t!("cli.json").to_string())]
        json: bool,
    },
}

/// A failure already explained to the user; carries no text of its own.
pub struct Reported;

fn main() -> ExitCode {
    let cli = Cli::parse();
    init_logging();

    let result = match cli.command {
        Command::Refresh => index_cmds::refresh(cli.offline),
        Command::Search {
            query,
            channel,
            json,
        } => index_cmds::search(&query.join(" "), channel, json, cli.offline),
        Command::Show { id, json } => index_cmds::show(&id, json, cli.offline),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(Reported) => ExitCode::FAILURE,
    }
}

fn init_logging() {
    match ksamods_store::paths::logs_dir() {
        Ok(dir) => {
            if let Err(error) = ksamods_store::logging::init(&dir, "ksamods") {
                eprintln!(
                    "{}",
                    t!("error.logging", dir = dir.display(), error = error)
                );
            }
        }
        Err(error) => eprintln!("{}", t!("error.no_app_dir", error = error)),
    }
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "ksamods starting");
}

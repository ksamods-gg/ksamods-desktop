use std::process::ExitCode;

use clap::{Parser, Subcommand};
use ksamods_core::channel::Channel;
use rust_i18n::t;

mod game_cmds;
mod index_cmds;
mod instance_cmds;
mod setup;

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
        #[arg(long, help = t!("cli.channel").to_string())]
        channel: Option<Channel>,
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
    #[command(about = t!("cli.game").to_string())]
    Game {
        #[arg(long, help = t!("cli.json").to_string())]
        json: bool,
    },
    #[command(about = t!("cli.settings").to_string())]
    Settings {
        #[command(subcommand)]
        action: Option<SettingsAction>,
    },
    #[command(about = t!("cli.instance").to_string())]
    Instance {
        #[command(subcommand)]
        action: InstanceAction,
    },
}

#[derive(Subcommand)]
enum SettingsAction {
    #[command(about = t!("cli.settings_show").to_string())]
    Show {
        #[arg(long, help = t!("cli.json").to_string())]
        json: bool,
    },
    #[command(about = t!("cli.settings_set").to_string())]
    Set {
        #[command(subcommand)]
        key: SetKey,
    },
    #[command(about = t!("cli.settings_unset").to_string())]
    Unset {
        #[arg(value_enum)]
        key: UnsetKey,
    },
}

#[derive(Subcommand)]
enum SetKey {
    #[command(about = t!("cli.set_game").to_string())]
    Game { dir: String },
    #[command(about = t!("cli.set_library").to_string())]
    Library { dir: String },
    #[command(about = t!("cli.set_channel").to_string())]
    Channel { channel: String },
}

#[derive(Clone, clap::ValueEnum)]
enum UnsetKey {
    Game,
    Library,
    Channel,
}

#[derive(Subcommand)]
enum InstanceAction {
    #[command(about = t!("cli.instance_create").to_string())]
    Create { name: String },
    #[command(about = t!("cli.instance_list").to_string())]
    List {
        #[arg(long, help = t!("cli.json").to_string())]
        json: bool,
    },
    #[command(about = t!("cli.instance_rename").to_string())]
    Rename { from: String, to: String },
    #[command(about = t!("cli.instance_delete").to_string())]
    Delete {
        name: String,
        #[arg(long, help = t!("cli.yes").to_string())]
        yes: bool,
    },
    #[command(about = t!("cli.instance_activate").to_string())]
    Activate { name: String },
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
        Command::Game { json } => game_cmds::game(json),
        Command::Settings { action } => {
            match action.unwrap_or(SettingsAction::Show { json: false }) {
                SettingsAction::Show { json } => game_cmds::settings_show(json),
                SettingsAction::Set { key } => match key {
                    SetKey::Game { dir } => game_cmds::settings_set(game_cmds::Key::Game, &dir),
                    SetKey::Library { dir } => {
                        game_cmds::settings_set(game_cmds::Key::Library, &dir)
                    }
                    SetKey::Channel { channel } => {
                        game_cmds::settings_set(game_cmds::Key::Channel, &channel)
                    }
                },
                SettingsAction::Unset { key } => game_cmds::settings_unset(match key {
                    UnsetKey::Game => game_cmds::Key::Game,
                    UnsetKey::Library => game_cmds::Key::Library,
                    UnsetKey::Channel => game_cmds::Key::Channel,
                }),
            }
        }
        Command::Instance { action } => match action {
            InstanceAction::Create { name } => instance_cmds::create(&name),
            InstanceAction::List { json } => instance_cmds::list(json),
            InstanceAction::Rename { from, to } => instance_cmds::rename(&from, &to),
            InstanceAction::Delete { name, yes } => instance_cmds::delete(&name, yes),
            InstanceAction::Activate { name } => instance_cmds::activate(&name),
        },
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

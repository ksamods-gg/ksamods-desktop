use std::process::ExitCode;

use clap::{Parser, Subcommand};
use ksamods_core::channel::Channel;
use ksamods_ops::user_data::Kind;
use rust_i18n::t;

mod backup_cmds;
mod disk_cmds;
mod game_cmds;
mod index_cmds;
mod instance_cmds;
mod launch_cmds;
mod mod_cmds;
mod pack_cmds;
mod preset_cmds;
mod profile_cmds;
mod self_cmds;
mod setup;
mod share_cmds;
mod site_cmds;
mod user_data_cmds;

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
    #[command(about = t!("cli.pack").to_string())]
    Pack {
        #[command(subcommand)]
        action: PackAction,
    },
    #[command(about = t!("cli.instance").to_string())]
    Instance {
        #[command(subcommand)]
        action: InstanceAction,
    },
    #[command(about = t!("cli.saves").to_string())]
    Saves {
        #[command(subcommand)]
        action: UserDataAction,
    },
    #[command(about = t!("cli.vehicles").to_string())]
    Vehicles {
        #[command(subcommand)]
        action: UserDataAction,
    },
    #[command(about = t!("cli.screenshots").to_string())]
    Screenshots {
        #[command(flatten)]
        target: Target,
        #[arg(long, help = t!("cli.json").to_string())]
        json: bool,
    },
    #[command(about = t!("cli.disk").to_string())]
    Disk {
        #[arg(long, help = t!("cli.disk_clean").to_string())]
        clean: bool,
        #[arg(long, help = t!("cli.json").to_string())]
        json: bool,
    },
    #[command(about = t!("cli.rate").to_string())]
    Rate {
        #[arg(value_name = "MOD")]
        id: String,
        #[arg(value_name = "1-5", help = t!("cli.rate_stars").to_string())]
        stars: Option<u8>,
        #[arg(long, value_name = "TEXT", help = t!("cli.rate_review").to_string())]
        review: Option<String>,
        #[arg(long, conflicts_with_all = ["stars", "review"], help = t!("cli.rate_remove").to_string())]
        remove: bool,
    },
    #[command(about = t!("cli.follow").to_string())]
    Follow {
        #[arg(value_name = "MOD")]
        id: String,
    },
    #[command(about = t!("cli.unfollow").to_string())]
    Unfollow {
        #[arg(value_name = "MOD")]
        id: String,
    },
    #[command(about = t!("cli.follows").to_string())]
    Follows {
        #[arg(long, help = t!("cli.json").to_string())]
        json: bool,
    },
    #[command(about = t!("cli.notifications").to_string())]
    Notifications {
        #[arg(long, help = t!("cli.notifications_read").to_string())]
        read: bool,
        #[arg(long, help = t!("cli.json").to_string())]
        json: bool,
        #[arg(long, conflicts_with_all = ["read", "json"], help = t!("cli.notifications_watch").to_string())]
        watch: bool,
    },
    #[command(about = t!("cli.sync").to_string())]
    Sync {
        #[command(subcommand)]
        action: SyncAction,
    },
    #[command(about = t!("cli.conflicts").to_string())]
    Conflicts {
        #[command(flatten)]
        target: Target,
        #[arg(long, help = t!("cli.json").to_string())]
        json: bool,
    },
    #[command(about = t!("cli.profile").to_string())]
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },
    #[command(about = t!("cli.preset").to_string())]
    Preset {
        #[command(subcommand)]
        action: PresetAction,
    },
    #[command(about = t!("cli.share").to_string())]
    Share {
        #[command(subcommand)]
        action: ShareAction,
    },
    #[command(about = t!("cli.backup").to_string())]
    Backup {
        #[command(subcommand)]
        action: BackupAction,
    },
    #[command(about = t!("cli.install").to_string())]
    Install {
        #[arg(required = true, value_name = "ID[@VERSION]", help = t!("cli.install_mods").to_string())]
        mods: Vec<String>,
        #[command(flatten)]
        target: Target,
        #[arg(long = "with", value_name = "ID", help = t!("cli.with").to_string())]
        with: Vec<String>,
        #[arg(long = "without", value_name = "ID", help = t!("cli.without").to_string())]
        without: Vec<String>,
        #[arg(long, help = t!("cli.remove_conflicting").to_string())]
        remove_conflicting: bool,
        #[arg(long, help = t!("cli.dry_run").to_string())]
        dry_run: bool,
    },
    #[command(about = t!("cli.remove").to_string())]
    Remove {
        #[arg(required = true, value_name = "ID")]
        mods: Vec<String>,
        #[command(flatten)]
        target: Target,
        #[arg(long, help = t!("cli.dry_run").to_string())]
        dry_run: bool,
    },
    #[command(about = t!("cli.update").to_string())]
    Update {
        #[arg(value_name = "ID", help = t!("cli.update_mods").to_string())]
        mods: Vec<String>,
        #[command(flatten)]
        target: Target,
        #[arg(long, help = t!("cli.dry_run").to_string())]
        dry_run: bool,
    },
    #[command(about = t!("cli.adopt").to_string())]
    Adopt {
        #[command(flatten)]
        target: Target,
    },
    #[command(about = t!("cli.export").to_string())]
    Export {
        file: std::path::PathBuf,
        #[command(flatten)]
        target: Target,
    },
    #[command(about = t!("cli.import").to_string())]
    Import {
        file: std::path::PathBuf,
        #[command(flatten)]
        target: Target,
        #[arg(long, help = t!("cli.dry_run").to_string())]
        dry_run: bool,
    },
    #[command(about = t!("cli.enable").to_string())]
    Enable(FlagArgs),
    #[command(about = t!("cli.disable").to_string())]
    Disable(FlagArgs),
    #[command(about = t!("cli.pin").to_string())]
    Pin(FlagArgs),
    #[command(about = t!("cli.unpin").to_string())]
    Unpin(FlagArgs),
    #[command(about = t!("cli.launch").to_string())]
    Launch {
        #[command(flatten)]
        target: Target,
        #[arg(long, help = t!("cli.detach").to_string())]
        detach: bool,
        #[arg(last = true, help = t!("cli.launch_args").to_string())]
        args: Vec<String>,
    },
    #[command(about = t!("cli.self_update").to_string())]
    SelfUpdate {
        #[arg(long, help = t!("cli.self_update_check").to_string())]
        check: bool,
    },
    #[command(about = t!("cli.mods").to_string())]
    Mods {
        #[command(flatten)]
        target: Target,
        #[arg(long, help = t!("cli.json").to_string())]
        json: bool,
    },
}

#[derive(clap::Args)]
struct Target {
    #[arg(long, short, value_name = "NAME", help = t!("cli.instance_opt").to_string())]
    instance: Option<String>,
}

#[derive(clap::Args)]
struct FlagArgs {
    #[arg(required = true, value_name = "ID")]
    mods: Vec<String>,
    #[command(flatten)]
    target: Target,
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
    Library {
        dir: String,
        /// Move the instances and backups there too, instead of starting an
        /// empty library.
        #[arg(long = "move", help = t!("cli.library_move").to_string())]
        move_it: bool,
    },
    #[command(about = t!("cli.set_channel").to_string())]
    Channel { channel: String },
    #[command(about = t!("cli.set_backups_days").to_string())]
    BackupsDays { days: String },
    #[command(about = t!("cli.set_language").to_string())]
    Language { code: String },
    #[command(about = t!("cli.set_crash_hints").to_string())]
    CrashHints { value: String },
}

#[derive(Clone, clap::ValueEnum)]
enum UnsetKey {
    Game,
    Library,
    Channel,
    BackupsDays,
    Language,
    CrashHints,
}

#[derive(Subcommand)]
enum UserDataAction {
    #[command(about = t!("cli.user_data_list").to_string())]
    List {
        #[command(flatten)]
        target: Target,
        #[arg(long, help = t!("cli.json").to_string())]
        json: bool,
    },
    #[command(about = t!("cli.save_show").to_string())]
    Show {
        name: String,
        #[command(flatten)]
        target: Target,
        #[arg(long, help = t!("cli.json").to_string())]
        json: bool,
    },
    #[command(about = t!("cli.user_data_rename").to_string())]
    Rename {
        from: String,
        to: String,
        #[command(flatten)]
        target: Target,
    },
    #[command(about = t!("cli.user_data_find").to_string())]
    Find {
        #[arg(help = t!("cli.search_query").to_string())]
        query: Vec<String>,
    },
    #[command(about = t!("cli.user_data_install").to_string())]
    Install {
        #[arg(help = t!("cli.user_data_id").to_string())]
        id: String,
        #[arg(long, help = t!("cli.user_data_version").to_string())]
        version: Option<String>,
        #[arg(long = "as", help = t!("cli.user_data_as").to_string())]
        as_name: Option<String>,
        #[command(flatten)]
        target: Target,
    },
    #[command(about = t!("cli.user_data_share").to_string())]
    Share(ShareArgs),
    #[command(about = t!("cli.vehicle_model").to_string(), hide = true)]
    Model {
        name: String,
        #[command(flatten)]
        target: Target,
    },
}

#[derive(clap::Args)]
pub struct ShareArgs {
    #[arg(help = t!("cli.user_data_name").to_string())]
    name: String,
    #[arg(long, help = t!("cli.share_listing").to_string())]
    listing: Option<String>,
    #[arg(long, help = t!("cli.share_id").to_string())]
    id: Option<String>,
    #[arg(long = "abstract", help = t!("cli.share_abstract").to_string())]
    summary: Option<String>,
    #[arg(long, help = t!("cli.share_license").to_string())]
    license: Option<String>,
    #[arg(long = "author", help = t!("cli.share_author").to_string())]
    authors: Vec<String>,
    #[arg(long, help = t!("cli.share_description").to_string())]
    description: Option<String>,
    #[arg(long = "tag", help = t!("cli.share_tag").to_string())]
    tags: Vec<String>,
    #[arg(long, help = t!("cli.share_version").to_string())]
    version: Option<String>,
    #[arg(long, help = t!("cli.share_without").to_string())]
    without: Vec<String>,
    #[arg(long, help = t!("cli.dry_run").to_string())]
    dry_run: bool,
    #[command(flatten)]
    target: Target,
}

#[derive(Subcommand)]
enum ProfileAction {
    #[command(about = t!("cli.profile_list").to_string())]
    List {
        #[command(flatten)]
        target: Target,
    },
    #[command(about = t!("cli.profile_save").to_string())]
    Save {
        name: String,
        #[arg(long, help = t!("cli.profile_replace").to_string())]
        replace: bool,
        #[command(flatten)]
        target: Target,
    },
    #[command(about = t!("cli.profile_apply").to_string())]
    Apply {
        name: String,
        #[command(flatten)]
        target: Target,
    },
    #[command(about = t!("cli.profile_delete").to_string())]
    Delete {
        name: String,
        #[command(flatten)]
        target: Target,
    },
}

#[derive(Subcommand)]
enum PresetAction {
    #[command(about = t!("cli.preset_list").to_string())]
    List,
    #[command(about = t!("cli.preset_save").to_string())]
    Save {
        name: String,
        #[arg(long, help = t!("cli.preset_replace").to_string())]
        replace: bool,
        #[command(flatten)]
        target: Target,
    },
    #[command(about = t!("cli.preset_apply").to_string())]
    Apply {
        name: String,
        #[command(flatten)]
        target: Target,
    },
    #[command(about = t!("cli.preset_delete").to_string())]
    Delete { name: String },
}

#[derive(Subcommand)]
enum ShareAction {
    #[command(about = t!("cli.share_login").to_string())]
    Login,
    #[command(about = t!("cli.share_logout").to_string())]
    Logout,
    #[command(about = t!("cli.share_status").to_string())]
    Status,
}

#[derive(Subcommand)]
enum BackupAction {
    #[command(about = t!("cli.backup_list").to_string())]
    List {
        #[command(flatten)]
        target: Target,
    },
    #[command(about = t!("cli.backup_create").to_string())]
    Create {
        #[command(flatten)]
        target: Target,
    },
    #[command(about = t!("cli.backup_restore").to_string())]
    Restore {
        name: String,
        #[command(flatten)]
        target: Target,
        #[arg(long, help = t!("cli.dry_run").to_string())]
        dry_run: bool,
    },
    #[command(about = t!("cli.backup_delete").to_string())]
    Delete {
        name: String,
        #[command(flatten)]
        target: Target,
    },
}

#[derive(Subcommand)]
enum PackAction {
    #[command(about = t!("cli.pack_list").to_string())]
    List,
    #[command(about = t!("cli.pack_show").to_string())]
    Show { id: String },
    #[command(about = t!("cli.pack_install").to_string())]
    Install {
        #[arg(value_name = "ID[@VERSION]")]
        pack: String,
        #[arg(long, value_name = "NAME", help = t!("cli.pack_name").to_string())]
        name: Option<String>,
        #[arg(long, help = t!("cli.dry_run").to_string())]
        dry_run: bool,
    },
    #[command(about = t!("cli.pack_publish").to_string())]
    Publish(Box<PublishPack>),
    #[command(about = t!("cli.pack_update").to_string())]
    Update {
        #[command(flatten)]
        target: Target,
        #[arg(long, value_name = "VERSION", help = t!("cli.pack_to").to_string())]
        to: Option<String>,
        #[arg(long, help = t!("cli.dry_run").to_string())]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum SyncAction {
    #[command(about = t!("cli.sync_list").to_string())]
    List {
        #[arg(long, help = t!("cli.json").to_string())]
        json: bool,
    },
    #[command(about = t!("cli.sync_push").to_string())]
    Push {
        #[command(flatten)]
        target: Target,
    },
    #[command(about = t!("cli.sync_pull").to_string())]
    Pull {
        name: String,
        #[arg(long = "as", value_name = "NAME", help = t!("cli.sync_as").to_string())]
        new_name: Option<String>,
    },
    #[command(about = t!("cli.sync_delete").to_string())]
    Delete { name: String },
    #[command(about = t!("cli.sync_share").to_string())]
    Share { name: String },
    #[command(about = t!("cli.sync_unshare").to_string())]
    Unshare { name: String },
    #[command(about = t!("cli.sync_get").to_string())]
    Get {
        #[arg(help = t!("cli.sync_get_id").to_string())]
        id: String,
        #[arg(long = "as", value_name = "NAME", help = t!("cli.sync_as").to_string())]
        new_name: Option<String>,
    },
}

#[derive(clap::Args)]
struct PublishPack {
    #[command(flatten)]
    target: Target,
    #[arg(long, value_name = "PACK", help = t!("cli.publish_of").to_string())]
    of: Option<String>,
    #[arg(long, help = t!("cli.publish_id").to_string())]
    id: Option<String>,
    #[arg(long)]
    version: String,
    #[arg(long)]
    name: String,
    #[arg(long, help = t!("cli.publish_authors").to_string())]
    authors: String,
    #[arg(long = "abstract", value_name = "TEXT")]
    summary: String,
    #[arg(long)]
    description: Option<String>,
    #[arg(long)]
    changelog: Option<String>,
    #[arg(long, help = t!("cli.publish_license").to_string())]
    license: String,
    #[arg(long, value_delimiter = ',')]
    tags: Vec<String>,
    #[arg(long, value_name = "URL", help = t!("cli.publish_forums").to_string())]
    forums: String,
    #[arg(long, value_name = "URL")]
    repository: Option<String>,
    #[arg(long, value_name = "VERSION")]
    game_min: Option<String>,
    #[arg(long, value_name = "FILE")]
    icon: Option<std::path::PathBuf>,
}

#[derive(Subcommand)]
enum InstanceAction {
    #[command(about = t!("cli.instance_create").to_string())]
    Create { name: String },
    #[command(about = t!("cli.instance_import_profile").to_string())]
    ImportProfile { name: String },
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
    #[command(about = t!("cli.instance_duplicate").to_string())]
    Duplicate { from: String, to: String },
    #[command(about = t!("cli.instance_copy_settings").to_string())]
    CopySettings { name: String },
    #[command(about = t!("cli.instance_activate").to_string())]
    Activate { name: String },
    #[command(about = t!("cli.instance_loader").to_string())]
    Loader {
        name: String,
        #[arg(help = t!("cli.loader_pin").to_string())]
        pin: Option<String>,
    },
    #[command(about = t!("cli.instance_args").to_string())]
    Args {
        name: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, help = t!("cli.args").to_string())]
        args: Vec<String>,
    },
}

/// A failure already explained to the user; carries no text of its own.
pub struct Reported;

fn main() -> ExitCode {
    // Before parsing: the help text is translated too.
    if let Ok((settings, _)) = ksamods_ops::env::load_settings() {
        ksamods_ops::use_language(&settings);
    }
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
                    SetKey::Library { dir, move_it: true } => game_cmds::library_move(&dir),
                    SetKey::Library { dir, .. } => {
                        game_cmds::settings_set(game_cmds::Key::Library, &dir)
                    }
                    SetKey::Channel { channel } => {
                        game_cmds::settings_set(game_cmds::Key::Channel, &channel)
                    }
                    SetKey::BackupsDays { days } => {
                        game_cmds::settings_set(game_cmds::Key::BackupsDays, &days)
                    }
                    SetKey::Language { code } => {
                        game_cmds::settings_set(game_cmds::Key::Language, &code)
                    }
                    SetKey::CrashHints { value } => {
                        game_cmds::settings_set(game_cmds::Key::CrashHints, &value)
                    }
                },
                SettingsAction::Unset { key } => game_cmds::settings_unset(match key {
                    UnsetKey::Game => game_cmds::Key::Game,
                    UnsetKey::Library => game_cmds::Key::Library,
                    UnsetKey::Channel => game_cmds::Key::Channel,
                    UnsetKey::BackupsDays => game_cmds::Key::BackupsDays,
                    UnsetKey::Language => game_cmds::Key::Language,
                    UnsetKey::CrashHints => game_cmds::Key::CrashHints,
                }),
            }
        }
        Command::Saves { action } => user_data_cmds::run(Kind::Save, action, cli.offline),
        Command::Vehicles { action } => user_data_cmds::run(Kind::Vehicle, action, cli.offline),
        Command::Screenshots { target, json } => {
            user_data_cmds::screenshots(target.instance.as_deref(), json)
        }
        Command::Disk { clean, json } => disk_cmds::run(clean, json),
        Command::Rate {
            id,
            stars,
            review,
            remove,
        } => site_cmds::rate(&id, stars, review.as_deref(), remove),
        Command::Follow { id } => site_cmds::follow(&id, true),
        Command::Unfollow { id } => site_cmds::follow(&id, false),
        Command::Follows { json } => site_cmds::follows(json),
        Command::Notifications { watch: true, .. } => site_cmds::watch_notifications(),
        Command::Notifications { read, json, .. } => site_cmds::notifications(read, json),
        Command::Sync { action } => match action {
            SyncAction::List { json } => site_cmds::sync_list(json),
            SyncAction::Push { target } => site_cmds::sync_push(target.instance.as_deref()),
            SyncAction::Pull { name, new_name } => {
                site_cmds::sync_pull(&name, new_name.as_deref(), cli.offline)
            }
            SyncAction::Delete { name } => site_cmds::sync_delete(&name),
            SyncAction::Share { name } => site_cmds::sync_share(&name, true),
            SyncAction::Unshare { name } => site_cmds::sync_share(&name, false),
            SyncAction::Get { id, new_name } => {
                site_cmds::sync_get(&id, new_name.as_deref(), cli.offline)
            }
        },
        Command::Conflicts { target, json } => {
            mod_cmds::conflicts(target.instance.as_deref(), json)
        }
        Command::Profile { action } => match action {
            ProfileAction::List { target } => profile_cmds::list(target.instance.as_deref()),
            ProfileAction::Save {
                name,
                replace,
                target,
            } => profile_cmds::save(target.instance.as_deref(), &name, replace),
            ProfileAction::Apply { name, target } => {
                profile_cmds::apply(target.instance.as_deref(), &name)
            }
            ProfileAction::Delete { name, target } => {
                profile_cmds::delete(target.instance.as_deref(), &name)
            }
        },
        Command::Preset { action } => match action {
            PresetAction::List => preset_cmds::list(),
            PresetAction::Save {
                name,
                replace,
                target,
            } => preset_cmds::save(target.instance.as_deref(), &name, replace),
            PresetAction::Apply { name, target } => {
                preset_cmds::apply(target.instance.as_deref(), &name)
            }
            PresetAction::Delete { name } => preset_cmds::delete(&name),
        },
        Command::Share { action } => match action {
            ShareAction::Login => share_cmds::login(),
            ShareAction::Logout => share_cmds::logout(),
            ShareAction::Status => share_cmds::status(),
        },
        Command::Backup { action } => match action {
            BackupAction::List { target } => backup_cmds::list(target.instance.as_deref()),
            BackupAction::Create { target } => backup_cmds::create(target.instance.as_deref()),
            BackupAction::Restore {
                name,
                target,
                dry_run,
            } => backup_cmds::restore(&name, target.instance.as_deref(), dry_run, cli.offline),
            BackupAction::Delete { name, target } => {
                backup_cmds::delete(&name, target.instance.as_deref())
            }
        },
        Command::Instance { action } => match action {
            InstanceAction::Create { name } => instance_cmds::create(&name),
            InstanceAction::ImportProfile { name } => instance_cmds::import_profile(&name),
            InstanceAction::List { json } => instance_cmds::list(json),
            InstanceAction::Rename { from, to } => instance_cmds::rename(&from, &to),
            InstanceAction::Delete { name, yes } => instance_cmds::delete(&name, yes),
            InstanceAction::Duplicate { from, to } => instance_cmds::duplicate(&from, &to),
            InstanceAction::CopySettings { name } => instance_cmds::copy_settings(&name),
            InstanceAction::Activate { name } => instance_cmds::activate(&name),
            InstanceAction::Loader { name, pin } => launch_cmds::set_loader(&name, pin.as_deref()),
            InstanceAction::Args { name, args } => launch_cmds::set_args(&name, &args),
        },
        Command::Install {
            mods,
            target,
            with,
            without,
            remove_conflicting,
            dry_run,
        } => mod_cmds::install(
            mod_cmds::InstallArgs {
                wants: mods,
                instance: target.instance,
                with,
                without,
                remove_conflicting,
                dry_run,
            },
            cli.offline,
        ),
        Command::Remove {
            mods,
            target,
            dry_run,
        } => mod_cmds::remove(&mods, target.instance.as_deref(), dry_run, cli.offline),
        Command::Pack { action } => match action {
            PackAction::List => pack_cmds::list(cli.offline),
            PackAction::Show { id } => pack_cmds::show(&id, cli.offline),
            PackAction::Install {
                pack,
                name,
                dry_run,
            } => pack_cmds::install(&pack, name.as_deref(), dry_run, cli.offline),
            PackAction::Publish(p) => {
                let p = *p;
                site_cmds::pack_publish(
                    p.target.instance.as_deref(),
                    site_cmds::PublishArgs {
                        of: p.of,
                        id: p.id,
                        version: p.version,
                        name: p.name,
                        authors: p.authors,
                        summary: p.summary,
                        description: p.description,
                        changelog: p.changelog,
                        license: p.license,
                        tags: p.tags,
                        forums: p.forums,
                        repository: p.repository,
                        game_min: p.game_min,
                        icon: p.icon,
                    },
                )
            }
            PackAction::Update {
                target,
                to,
                dry_run,
            } => pack_cmds::update(
                target.instance.as_deref(),
                to.as_deref(),
                dry_run,
                cli.offline,
            ),
        },
        Command::Update {
            mods,
            target,
            dry_run,
        } => mod_cmds::update(&mods, target.instance.as_deref(), dry_run, cli.offline),
        Command::Adopt { target } => mod_cmds::adopt(target.instance.as_deref(), cli.offline),
        Command::Export { file, target } => mod_cmds::export(&file, target.instance.as_deref()),
        Command::Import {
            file,
            target,
            dry_run,
        } => mod_cmds::import(&file, target.instance.as_deref(), dry_run, cli.offline),
        Command::Enable(a) => flag(a, mod_cmds::Flag::Enable),
        Command::Disable(a) => flag(a, mod_cmds::Flag::Disable),
        Command::Pin(a) => flag(a, mod_cmds::Flag::Pin),
        Command::Unpin(a) => flag(a, mod_cmds::Flag::Unpin),
        Command::Launch {
            target,
            detach,
            args,
        } => launch_cmds::launch(target.instance.as_deref(), &args, detach, cli.offline),
        Command::SelfUpdate { check } => self_cmds::self_update(check),
        Command::Mods { target, json } => mod_cmds::list(target.instance.as_deref(), json),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(Reported) => ExitCode::FAILURE,
    }
}

fn flag(args: FlagArgs, flag: mod_cmds::Flag) -> Result<(), Reported> {
    mod_cmds::set_flag(&args.mods, args.target.instance.as_deref(), flag)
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

//! `game` and `settings`.

use std::path::PathBuf;

use ksamods_core::channel::Channel;
use ksamods_game::{Found, Game};
use rust_i18n::t;
use serde::Serialize;

use crate::Reported;
use crate::setup::{self, fail};

fn describe_game(game: &Game) -> String {
    let version = game
        .version
        .as_ref()
        .map(ToString::to_string)
        .or_else(|| game.raw_version.clone())
        .unwrap_or_else(|| t!("game.unknown_build").into());
    format!("{}  {}", version, game.dir.display())
}

#[derive(Serialize)]
struct GameJson {
    configured: Option<PathBuf>,
    configured_is_game: Option<bool>,
    using: Option<Game>,
    detected: Vec<DetectedJson>,
}

#[derive(Serialize)]
struct DetectedJson {
    found_by: Found,
    #[serde(flatten)]
    game: Game,
}

pub fn game(json: bool) -> Result<(), Reported> {
    let (settings, _) = setup::load_settings()?;
    let detected = setup::detect();
    let configured = settings.game_dir.as_deref();
    let configured_game = configured.and_then(Game::open);
    let using = match configured {
        Some(_) => configured_game.clone(),
        None => detected.first().map(|(_, g)| g.clone()),
    };

    if json {
        let out = GameJson {
            configured: settings.game_dir.clone(),
            configured_is_game: configured.map(|_| configured_game.is_some()),
            using,
            detected: detected
                .into_iter()
                .map(|(found_by, game)| DetectedJson { found_by, game })
                .collect(),
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&out).expect("serializes")
        );
        return Ok(());
    }

    match (configured, &configured_game) {
        (Some(_), Some(game)) => println!(
            "{}",
            t!("game.using_configured", game = describe_game(game))
        ),
        (Some(dir), None) => println!("{}", t!("game.configured_missing", dir = dir.display())),
        (None, _) => match &using {
            Some(game) => println!("{}", t!("game.using_detected", game = describe_game(game))),
            None => println!("{}", t!("game.none")),
        },
    }
    if !detected.is_empty() {
        println!();
        println!("{}", t!("game.detected_heading"));
        for (found, game) in &detected {
            let by = match found {
                Found::Installer => t!("game.by_installer"),
                Found::Ahwoo => t!("game.by_ahwoo"),
                Found::Loader => t!("game.by_loader"),
            };
            println!("  {}  ({by})", describe_game(game));
        }
    }
    Ok(())
}

pub enum Key {
    Game,
    Library,
    Channel,
    BackupsDays,
    Language,
    CrashHints,
}

/// A language's own name, from its locale file (`language.name`).
pub fn language_name(code: &str) -> String {
    format!("{} ({code})", t!("language.name", locale = code))
}

pub fn settings_show(json: bool) -> Result<(), Reported> {
    let (settings, path) = setup::load_settings()?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&settings).expect("serializes")
        );
        return Ok(());
    }
    let unset = t!("settings.unset");
    let library = setup::library_dir(&settings)?;
    println!("{}", t!("settings.file", path = path.display()));
    println!(
        "  game      {}",
        settings.game_dir.as_ref().map_or_else(
            || t!("settings.detect").to_string(),
            |d| d.display().to_string()
        )
    );
    println!("  library   {}", library.display());
    println!(
        "  instance  {}",
        settings.active_instance.as_deref().unwrap_or(&unset)
    );
    println!("  channel   {}", settings.channel);
    println!(
        "  language  {}",
        language_name(settings.language.as_deref().unwrap_or("en"))
    );
    println!(
        "  backups   {}",
        match settings.backups_days() {
            0 => t!("settings.backups_forever").to_string(),
            days => t!("settings.backups_days", count = days).to_string(),
        }
    );
    println!(
        "  crash-hints  {}",
        if settings.crash_hints { "on" } else { "off" }
    );
    Ok(())
}

pub fn settings_set(key: Key, value: &str) -> Result<(), Reported> {
    let (mut settings, path) = setup::load_settings()?;
    match key {
        Key::Game => {
            let dir = absolute(value)?;
            let Some(game) = Game::open(&dir) else {
                return Err(fail(t!("settings.not_a_game", dir = dir.display())));
            };
            println!("{}", t!("settings.game_set", game = describe_game(&game)));
            settings.game_dir = Some(dir);
        }
        Key::Library => {
            let dir = absolute(value)?;
            // Validates the location (not inside the game's profile) before saving.
            let profile = ksamods_game::shared_profile_dir();
            ksamods_store::library::Library::open(&dir, profile.as_deref())
                .map_err(setup::store_failed)?;
            let old = setup::library_dir(&settings)?;
            println!("{}", t!("settings.library_set", dir = dir.display()));
            if old != dir && old.join("instances").is_dir() {
                println!("{}", t!("settings.library_not_moved", old = old.display()));
            }
            settings.library_dir = Some(dir);
            settings.active_instance = None;
        }
        Key::Channel => {
            let channel: Channel = value
                .parse()
                .map_err(|_| fail(t!("settings.bad_channel", value = value)))?;
            println!("{}", t!("settings.channel_set", channel = channel));
            settings.channel = channel;
        }
        Key::BackupsDays => {
            let days = value
                .parse::<u32>()
                .map_err(|_| fail(t!("settings.bad_backups_days", value = value)))?;
            println!("{}", t!("settings.backups_days_set", count = days));
            settings.backups_days = Some(days);
        }
        Key::CrashHints => {
            settings.crash_hints = match value.to_ascii_lowercase().as_str() {
                "on" | "true" | "yes" => true,
                "off" | "false" | "no" => false,
                _ => return Err(fail(t!("settings.bad_on_off", value = value))),
            };
            println!(
                "{}",
                t!(if settings.crash_hints {
                    "settings.crash_hints_on"
                } else {
                    "settings.crash_hints_off"
                })
            );
        }
        Key::Language => {
            let all = ksamods_ops::languages();
            let Some(code) = all.iter().find(|l| l.eq_ignore_ascii_case(value)) else {
                return Err(fail(t!(
                    "settings.bad_language",
                    value = value,
                    all = all.join(", ")
                )));
            };
            settings.language = Some(code.clone());
            ksamods_ops::use_language(&settings);
            println!(
                "{}",
                t!("settings.language_set", language = language_name(code))
            );
        }
    }
    setup::save_settings(&settings, &path)
}

pub fn settings_unset(key: Key) -> Result<(), Reported> {
    let (mut settings, path) = setup::load_settings()?;
    match key {
        Key::Game => settings.game_dir = None,
        Key::Library => {
            settings.library_dir = None;
            settings.active_instance = None;
        }
        Key::Channel => settings.channel = Channel::default(),
        Key::BackupsDays => settings.backups_days = None,
        Key::Language => settings.language = None,
        Key::CrashHints => settings.crash_hints = false,
    }
    setup::save_settings(&settings, &path)?;
    println!("{}", t!("settings.unset_done"));
    Ok(())
}

/// `settings set library <dir> --move`.
pub fn library_move(value: &str) -> Result<(), Reported> {
    let dir = absolute(value)?;
    println!("{}", t!("settings.library_moving", dir = dir.display()));
    let (moved, missing) = ksamods_ops::env::move_library(&dir).map_err(setup::ops_failed)?;
    println!(
        "{}",
        t!("settings.library_moved", dir = moved.root().display())
    );
    if !missing.is_empty() {
        println!(
            "{}",
            t!("settings.library_missing", list = missing.join(", "))
        );
    }
    Ok(())
}

fn absolute(value: &str) -> Result<PathBuf, Reported> {
    std::path::absolute(value)
        .map_err(|error| fail(t!("settings.bad_path", path = value, error = error)))
}

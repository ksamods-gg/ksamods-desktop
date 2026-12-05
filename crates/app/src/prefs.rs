//! The app's settings, kept in memory and saved through `settings.toml`
//! (which the CLI shares), and the theme they choose.

use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::*;
use ksamods_ops::ksamods_store::settings::{Settings, Theme as ThemeChoice};
use ksamods_ops::{env, text};

pub struct Prefs {
    pub settings: Settings,
    /// Why `settings.toml` couldn't be read. The app then leaves it alone,
    /// so a hand edit with a typo isn't overwritten.
    pub broken: Option<String>,
}

impl Global for Prefs {}

pub fn load() -> Prefs {
    match env::load_settings() {
        Ok((settings, _)) => Prefs {
            settings,
            broken: None,
        },
        Err(e) => {
            tracing::error!(error = %e, "couldn't read the settings");
            Prefs {
                settings: Settings::default(),
                broken: Some(text::error(&e)),
            }
        }
    }
}

pub fn get(cx: &App) -> &Settings {
    &cx.global::<Prefs>().settings
}

/// Changes the settings on disk, starting from what's there now (the CLI
/// or another task may have changed it), and keeps the result.
pub fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) -> Result<(), String> {
    if let Some(broken) = &cx.global::<Prefs>().broken {
        return Err(broken.clone());
    }
    let (mut settings, path) = env::load_settings().map_err(|e| text::error(&e))?;
    change(&mut settings);
    settings.save(&path).map_err(|e| text::store_error(&e))?;
    // set_global, not global_mut, so pages observing Prefs redraw.
    cx.set_global(Prefs {
        settings,
        broken: None,
    });
    Ok(())
}

/// Applies the chosen theme; `System` follows the window's appearance.
pub fn apply_theme(window: &mut Window, cx: &mut App) {
    match get(cx).theme {
        ThemeChoice::System => Theme::sync_system_appearance(Some(window), cx),
        ThemeChoice::Light => Theme::change(ThemeMode::Light, Some(window), cx),
        ThemeChoice::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
    }
}

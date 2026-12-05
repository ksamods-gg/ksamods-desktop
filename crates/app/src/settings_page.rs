//! Settings: theme, the two opt-ins, and where the library is.

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme, Disableable, WindowExt, h_flex, v_flex};
use gpui_kit::*;
use ksamods_ops::env;
use ksamods_ops::ksamods_store::settings::{Settings, Theme as ThemeChoice};
use rust_i18n::t;

use crate::first_run::PRIVACY_URL;
use crate::{prefs, self_update, telemetry};

const THEMES: [ThemeChoice; 3] = [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark];

/// Saves a change, or says why it couldn't.
fn change(window: &mut Window, cx: &mut App, edit: impl FnOnce(&mut Settings)) {
    if let Err(e) = prefs::update(cx, edit) {
        window.push_notification(Notification::error(e), cx);
    }
}

pub struct SettingsPage {
    _observe: [Subscription; 2],
}

impl SettingsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            _observe: [
                cx.observe_global::<prefs::Prefs>(|_, cx| cx.notify()),
                cx.observe_global::<self_update::Updates>(|_, cx| cx.notify()),
            ],
        }
    }
}

impl SettingsPage {
    fn render_updates(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let updates = self_update::get(cx);
        let muted = cx.theme().muted_foreground;
        let version = env!("CARGO_PKG_VERSION");
        let action = match &updates.release {
            Some(r) if r.asset.is_some() => Button::new("self-update")
                .icon(IconName::ArrowUp)
                .label(t!("prefs.update_to", version = r.version).to_string())
                .primary()
                .loading(updates.installing)
                .disabled(updates.installing)
                .on_click(|_, window, cx| self_update::install(window, cx)),
            Some(r) => {
                let page = r.page.clone();
                Button::new("release-page")
                    .icon(IconName::ExternalLink)
                    .label(t!("prefs.release_page", version = r.version).to_string())
                    .outline()
                    .on_click(move |_, _, cx| cx.open_url(&page))
            }
            None => Button::new("check-updates")
                .icon(IconName::RefreshCw)
                .label(t!("prefs.check_updates").to_string())
                .outline()
                .loading(updates.checking)
                .disabled(updates.checking)
                .on_click(|_, window, cx| self_update::check(true, window, cx)),
        };
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("prefs.updates").to_string()),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(t!("prefs.version", version = version).to_string()),
            )
            .child(h_flex().child(action))
    }
}

impl Render for SettingsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = prefs::get(cx).clone();
        let broken = cx.global::<prefs::Prefs>().broken.clone();
        let muted = cx.theme().muted_foreground;
        let section = |title: String| {
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title)
        };
        let hint = |text: String| div().text_sm().text_color(muted).child(text);
        let library = env::library_dir(&settings).ok();

        v_flex()
            .id("settings")
            .size_full()
            .p_6()
            .gap_6()
            .children(
                broken.map(|e| {
                    Alert::error("settings-broken", e).title(t!("prefs.broken").to_string())
                }),
            )
            .child(
                v_flex()
                    .gap_3()
                    .child(section(t!("prefs.appearance").to_string()))
                    .child(
                        RadioGroup::horizontal("theme")
                            .selected_index(THEMES.iter().position(|t| *t == settings.theme))
                            .children(THEMES.iter().map(|choice| {
                                Radio::new(match choice {
                                    ThemeChoice::System => "system",
                                    ThemeChoice::Light => "light",
                                    ThemeChoice::Dark => "dark",
                                })
                                .label(match choice {
                                    ThemeChoice::System => t!("prefs.theme_system").to_string(),
                                    ThemeChoice::Light => t!("prefs.theme_light").to_string(),
                                    ThemeChoice::Dark => t!("prefs.theme_dark").to_string(),
                                })
                            }))
                            .on_click(|ix: &usize, window, cx| {
                                let theme = THEMES[*ix];
                                change(window, cx, |s| s.theme = theme);
                                prefs::apply_theme(window, cx);
                            }),
                    ),
            )
            .child(
                v_flex()
                    .gap_3()
                    .child(section(t!("prefs.privacy_heading").to_string()))
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                Switch::new("crash-reports")
                                    .label(t!("prefs.crash_reports").to_string())
                                    .checked(settings.crash_reports)
                                    .on_click(|on: &bool, window, cx| {
                                        let on = *on;
                                        change(window, cx, |s| s.crash_reports = on);
                                    }),
                            )
                            .child(hint(t!("prefs.crash_reports_hint").to_string())),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                Switch::new("usage-stats")
                                    .label(t!("prefs.usage_stats").to_string())
                                    .checked(settings.usage_stats)
                                    .on_click(|on: &bool, window, cx| {
                                        let on = *on;
                                        change(window, cx, |s| s.usage_stats = on);
                                    }),
                            )
                            .child(hint(t!("prefs.usage_stats_hint").to_string())),
                    )
                    .children(
                        (!telemetry::available())
                            .then(|| hint(t!("prefs.no_telemetry_build").to_string())),
                    )
                    .child(
                        h_flex().child(
                            Button::new("privacy")
                                .icon(IconName::ExternalLink)
                                .label(t!("prefs.privacy").to_string())
                                .link()
                                .on_click(|_, _, cx| cx.open_url(PRIVACY_URL)),
                        ),
                    ),
            )
            .child(
                v_flex()
                    .gap_3()
                    .child(section(t!("prefs.library").to_string()))
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                div().font_family("monospace").text_sm().child(
                                    library
                                        .as_ref()
                                        .map(|p| p.display().to_string())
                                        .unwrap_or_default(),
                                ),
                            )
                            .children(library.map(|dir| {
                                Button::new("open-library")
                                    .icon(IconName::FolderOpen)
                                    .ghost()
                                    .on_click(move |_, _, cx| cx.open_with_system(&dir))
                            })),
                    )
                    .child(hint(t!("prefs.library_hint").to_string())),
            )
            .child(self.render_updates(cx))
            .overflow_y_scrollbar()
    }
}

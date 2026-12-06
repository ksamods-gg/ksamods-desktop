//! Settings (M9 look): the game and library folders, mods, appearance,
//! privacy and updates, each a bordered group of rows.

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ksamods_ops::env;
use ksamods_ops::ksamods_core::channel::Channel;
use ksamods_ops::ksamods_game::Game;
use ksamods_ops::ksamods_store::settings::{Settings, Theme as ThemeChoice};
use rust_i18n::t;

use crate::first_run::PRIVACY_URL;
use crate::tasks::Tasks;
use crate::ui::{card, card_row, section_label};
use crate::{prefs, self_update, telemetry};

const THEMES: [ThemeChoice; 3] = [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark];
/// The choices for "Delete backups older than"; 0 is never.
const BACKUP_DAYS: [u32; 5] = [7, 14, 30, 90, 0];

/// Saves a change, or says why it couldn't.
fn change(window: &mut Window, cx: &mut App, edit: impl FnOnce(&mut Settings)) {
    if let Err(e) = prefs::update(cx, edit) {
        window.push_notification(Notification::error(e), cx);
    }
}

/// A language's own name and code, such as "English (en)".
fn language_name(code: &str) -> String {
    format!("{} ({code})", t!("language.name", locale = code))
}

fn channel_label(c: Channel) -> String {
    match c {
        Channel::Stable => t!("prefs.channel_stable"),
        Channel::Testing => t!("prefs.channel_testing"),
        Channel::Dev => t!("prefs.channel_dev"),
    }
    .to_string()
}

fn days_label(days: u32) -> String {
    match days {
        0 => t!("prefs.backups_never").to_string(),
        d => t!("prefs.backups_n_days", count = d).to_string(),
    }
}

/// A path in the fixed-width font, cut short from the left when long.
fn path_text(path: &std::path::Path, cx: &App) -> Div {
    div()
        .max_w(px(300.))
        .truncate()
        .font_family(cx.theme().mono_font_family.clone())
        .text_sm()
        .child(path.display().to_string())
}

pub struct SettingsPage {
    tasks: Entity<Tasks>,
    /// The game the settings point at, once looked for: `None` while looking.
    game: Option<Option<Game>>,
    /// What the store, loaders, backups and caches take (M17); `None` until
    /// measured. When it was last measured, and whether a clean-up runs.
    disk: Option<ksamods_ops::disk::Usage>,
    measured: Option<std::time::Instant>,
    cleaning: bool,
    _observe: [Subscription; 3],
}

impl SettingsPage {
    pub fn new(tasks: Entity<Tasks>, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            game: None,
            disk: None,
            measured: None,
            cleaning: false,
            _observe: [
                cx.observe_global::<prefs::Prefs>(|this, cx| this.find_game(cx)),
                cx.observe_global::<self_update::Updates>(|_, cx| cx.notify()),
                // Installs and removals change the sizes.
                cx.observe(&tasks, |this, _, cx| this.measure(cx)),
            ],
            tasks,
        };
        this.find_game(cx);
        this.measure(cx);
        this
    }

    /// Measures disk usage off the UI thread, at most every 10 seconds (the
    /// tasks it follows notify on every bit of progress).
    fn measure(&mut self, cx: &mut Context<Self>) {
        if self
            .measured
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(10))
        {
            return;
        }
        self.measured = Some(std::time::Instant::now());
        let task = cx.background_spawn(async { ksamods_ops::disk::usage() });
        cx.spawn(async move |this, cx| {
            let usage = task.await;
            let _ = this.update(cx, |this, cx| {
                match usage {
                    Ok(u) => this.disk = Some(u),
                    Err(error) => tracing::warn!(%error, "couldn't measure disk usage"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks, then deletes unused releases, caches and old backups.
    fn clean_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            alert
                .title(t!("prefs.clean_title").to_string())
                .description(t!("prefs.clean_text").to_string())
                .confirm()
                .ok_text(t!("prefs.clean_ok").to_string())
                .on_ok(move |_, window, cx| {
                    this.update(cx, |this, cx| this.run_clean_up(window, cx));
                    true
                })
        });
    }

    fn run_clean_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cleaning = true;
        cx.notify();
        let task = cx.background_spawn(async { ksamods_ops::disk::clean() });
        let this = cx.entity();
        window
            .spawn(cx, async move |cx| {
                let result = task.await;
                let _ = cx.update(|window, cx| {
                    let note = match result {
                        Ok(done) => Notification::success(
                            t!(
                                "disk.cleaned",
                                releases = done.releases,
                                backups = done.backups,
                                freed = ksamods_ops::size_text(done.freed)
                            )
                            .to_string(),
                        ),
                        Err(e) => Notification::error(ksamods_ops::text::error(&e)),
                    };
                    window.push_notification(note, cx);
                    this.update(cx, |this, cx| {
                        this.cleaning = false;
                        this.measured = None;
                        this.measure(cx);
                    });
                });
            })
            .detach();
    }

    /// Looks for the game off the UI thread; detection runs other programs.
    fn find_game(&mut self, cx: &mut Context<Self>) {
        let settings = prefs::get(cx).clone();
        let task = cx.background_spawn(async move { env::game(&settings) });
        cx.spawn(async move |this, cx| {
            let game = task.await;
            let _ = this.update(cx, |this, cx| {
                this.game = Some(game);
                cx.notify();
            });
        })
        .detach();
    }

    fn pick_folder(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(PathBuf, &mut Window, &mut App) + 'static,
    ) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(paths))) = picked.await
                    && let Some(path) = paths.into_iter().next()
                {
                    let _ = cx.update(|window, cx| then(path, window, cx));
                }
            })
            .detach();
    }

    fn change_game(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_folder(window, cx, |dir, window, cx| {
            if Game::open(&dir).is_none() {
                let message = t!("settings.not_a_game", dir = dir.display()).to_string();
                window.push_notification(Notification::error(message), cx);
                return;
            }
            change(window, cx, |s| s.game_dir = Some(dir));
        });
    }

    fn move_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tasks = self.tasks.clone();
        self.pick_folder(window, cx, move |dir, _, cx| {
            crate::actions::move_library(&tasks, dir, cx);
        });
    }

    fn render_disk(&self, cx: &mut Context<Self>) -> AnyElement {
        let size = ksamods_ops::size_text;
        let Some(u) = &self.disk else {
            return card(cx)
                .child(card_row(
                    t!("prefs.disk_measuring").to_string(),
                    None,
                    div(),
                    true,
                    cx,
                ))
                .into_any_element();
        };
        let value = |text: String| div().text_sm().child(text);
        let store_hint = (u.unused_releases > 0).then(|| {
            t!(
                "disk.unused",
                count = u.unused_releases,
                size = size(u.store_unused)
            )
            .to_string()
            .into()
        });
        card(cx)
            .child(card_row(
                t!("disk.store").to_string(),
                store_hint,
                value(size(u.store)),
                true,
                cx,
            ))
            .child(card_row(
                t!("disk.loaders").to_string(),
                None,
                value(size(u.loaders)),
                false,
                cx,
            ))
            .child(card_row(
                t!("disk.backups").to_string(),
                None,
                value(size(u.backups)),
                false,
                cx,
            ))
            .child(card_row(
                t!("disk.caches").to_string(),
                Some(t!("prefs.caches_hint").to_string().into()),
                value(size(u.caches)),
                false,
                cx,
            ))
            .child(card_row(
                t!("prefs.clean").to_string(),
                Some(t!("prefs.clean_hint").to_string().into()),
                Button::new("clean-up")
                    .label(t!("prefs.clean_button").to_string())
                    .outline()
                    .loading(self.cleaning)
                    .disabled(self.cleaning)
                    .on_click(cx.listener(|this, _, window, cx| this.clean_up(window, cx))),
                false,
                cx,
            ))
            .into_any_element()
    }

    fn render_updates(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let updates = self_update::get(cx);
        let version = env!("CARGO_PKG_VERSION");
        let (status, action) = match &updates.release {
            Some(r) if r.asset.is_some() => (
                t!("prefs.update_ready", version = r.version).to_string(),
                Button::new("self-update")
                    .icon(IconName::ArrowUp)
                    .label(t!("prefs.update_to", version = r.version).to_string())
                    .primary()
                    .loading(updates.installing)
                    .disabled(updates.installing)
                    .on_click(|_, window, cx| self_update::install(window, cx)),
            ),
            Some(r) => {
                let page = r.page.clone();
                (
                    t!("prefs.update_ready", version = r.version).to_string(),
                    Button::new("release-page")
                        .icon(IconName::ExternalLink)
                        .label(t!("prefs.release_page", version = r.version).to_string())
                        .outline()
                        .on_click(move |_, _, cx| cx.open_url(&page)),
                )
            }
            None => (
                t!("prefs.newest").to_string(),
                Button::new("check-updates")
                    .icon(IconName::RefreshCw)
                    .label(t!("prefs.check_now").to_string())
                    .outline()
                    .loading(updates.checking)
                    .disabled(updates.checking)
                    .on_click(|_, window, cx| self_update::check(true, window, cx)),
            ),
        };
        card(cx).child(card_row(
            t!("prefs.version", version = version).to_string(),
            Some(status.into()),
            action,
            true,
            cx,
        ))
    }
}

impl Render for SettingsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = prefs::get(cx).clone();
        let broken = cx.global::<prefs::Prefs>().broken.clone();
        let theme = cx.theme().clone();
        let library = env::library_dir(&settings).ok();

        // Game & library.
        let (game_hint, game_path) = match &self.game {
            None => (t!("prefs.game_looking").to_string(), None),
            Some(None) => (t!("prefs.game_missing").to_string(), None),
            Some(Some(g)) => (
                match g.version.as_ref() {
                    Some(v) => t!("prefs.game_found", version = v.to_string()).to_string(),
                    None => t!("prefs.game_found_unknown").to_string(),
                },
                Some(g.dir.clone()),
            ),
        };
        let game_row = card_row(
            t!("prefs.game_folder").to_string(),
            Some(game_hint.into()),
            h_flex()
                .gap_3()
                .children(game_path.map(|p| path_text(&p, cx)))
                .child(
                    Button::new("change-game")
                        .outline()
                        .label(t!("prefs.change").to_string())
                        .on_click(cx.listener(|this, _, window, cx| this.change_game(window, cx))),
                ),
            true,
            cx,
        );
        let moving = self.tasks.read(cx).is_running(crate::actions::LIBRARY_KEY);
        let library_row = card_row(
            t!("prefs.library_folder").to_string(),
            Some(t!("prefs.library_hint").to_string().into()),
            h_flex()
                .gap_2()
                .children(library.as_ref().map(|p| path_text(p, cx)))
                .children(library.clone().map(|dir| {
                    Button::new("open-library")
                        .icon(IconName::FolderOpen)
                        .ghost()
                        .on_click(move |_, _, cx| cx.open_with_system(&dir))
                }))
                .child(
                    Button::new("move-library")
                        .outline()
                        .label(t!("prefs.move").to_string())
                        .loading(moving)
                        .disabled(moving)
                        .on_click(cx.listener(|this, _, window, cx| this.move_library(window, cx))),
                ),
            false,
            cx,
        );

        // Mods.
        let channel = settings.channel;
        let channel_menu = Button::new("channel")
            .outline()
            .label(channel_label(channel))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                Channel::ALL.iter().fold(menu, |menu, &c| {
                    menu.item(
                        PopupMenuItem::new(channel_label(c))
                            .checked(c == channel)
                            .on_click(move |_, window, cx| change(window, cx, |s| s.channel = c)),
                    )
                })
            });
        let days = settings.backups_days();
        let days_menu = Button::new("backup-days")
            .outline()
            .label(days_label(days))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                BACKUP_DAYS.iter().fold(menu, |menu, &d| {
                    menu.item(
                        PopupMenuItem::new(days_label(d))
                            .checked(d == days)
                            .on_click(move |_, window, cx| {
                                change(window, cx, |s| s.backups_days = Some(d))
                            }),
                    )
                })
            });

        // Appearance: a segmented switch.
        // Text drawn from now on is in the new language; a few labels made
        // at start (the window title) follow after a restart.
        let language = settings.language.clone().unwrap_or_else(|| "en".into());
        let language_menu = Button::new("language")
            .outline()
            .label(language_name(&language))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                ksamods_ops::languages()
                    .into_iter()
                    .fold(menu, |menu, code| {
                        let checked = code == language;
                        menu.item(
                            PopupMenuItem::new(language_name(&code))
                                .checked(checked)
                                .on_click(move |_, window, cx| {
                                    let code = (code != "en").then(|| code.clone());
                                    change(window, cx, |s| s.language = code);
                                    ksamods_ops::use_language(prefs::get(cx));
                                    window.refresh();
                                }),
                        )
                    })
            });
        let theme_switch = h_flex()
            .p_0p5()
            .gap_0p5()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .children(THEMES.iter().map(|&choice| {
                let (id, label) = match choice {
                    ThemeChoice::System => ("theme-system", t!("prefs.theme_system_short")),
                    ThemeChoice::Light => ("theme-light", t!("prefs.theme_light")),
                    ThemeChoice::Dark => ("theme-dark", t!("prefs.theme_dark")),
                };
                Button::new(id)
                    .small()
                    .label(label.to_string())
                    .map(|b| {
                        if settings.theme == choice {
                            b.primary()
                        } else {
                            b.ghost()
                        }
                    })
                    .on_click(move |_, window, cx| {
                        change(window, cx, |s| s.theme = choice);
                        prefs::apply_theme(window, cx);
                    })
            }));

        let privacy_footer = h_flex()
            .px_4()
            .py_3()
            .gap_4()
            .justify_between()
            .border_t_1()
            .border_color(theme.border)
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(div().flex_1().child(if telemetry::available() {
                t!("prefs.privacy_note").to_string()
            } else {
                format!(
                    "{} {}",
                    t!("prefs.privacy_note"),
                    t!("prefs.no_telemetry_build")
                )
            }))
            .child(
                Button::new("privacy")
                    .label(t!("prefs.what_is_sent").to_string())
                    .link()
                    .on_click(|_, _, cx| cx.open_url(PRIVACY_URL)),
            );

        let updates = self.render_updates(cx).into_any_element();
        let disk = self.render_disk(cx);
        let group = |label: String, body: AnyElement| {
            v_flex().gap_2().child(section_label(label, cx)).child(body)
        };
        v_flex()
            .id("settings")
            .size_full()
            .px_6()
            .py_5()
            .gap_6()
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .child(t!("nav.settings").to_string()),
            )
            .children(
                broken.map(|e| {
                    Alert::error("settings-broken", e).title(t!("prefs.broken").to_string())
                }),
            )
            .child(group(
                t!("prefs.game_library").to_string(),
                card(cx)
                    .child(game_row)
                    .child(library_row)
                    .into_any_element(),
            ))
            .child(group(
                t!("prefs.mods").to_string(),
                card(cx)
                    .child(card_row(
                        t!("prefs.channel").to_string(),
                        Some(t!("prefs.channel_hint").to_string().into()),
                        channel_menu,
                        true,
                        cx,
                    ))
                    .child(card_row(
                        t!("prefs.backups_older").to_string(),
                        Some(t!("prefs.backups_older_hint").to_string().into()),
                        days_menu,
                        false,
                        cx,
                    ))
                    .into_any_element(),
            ))
            .child(group(t!("prefs.disk").to_string(), disk))
            .child(group(
                t!("prefs.appearance").to_string(),
                card(cx)
                    .child(card_row(
                        t!("prefs.theme").to_string(),
                        None,
                        theme_switch,
                        true,
                        cx,
                    ))
                    .child(card_row(
                        t!("prefs.language").to_string(),
                        Some(t!("prefs.language_hint").to_string().into()),
                        language_menu,
                        false,
                        cx,
                    ))
                    .into_any_element(),
            ))
            .child(group(
                t!("prefs.privacy_heading").to_string(),
                card(cx)
                    .child(card_row(
                        t!("prefs.crash_reports").to_string(),
                        Some(t!("prefs.crash_reports_hint").to_string().into()),
                        Switch::new("crash-reports")
                            .checked(settings.crash_reports)
                            .on_click(|on: &bool, window, cx| {
                                let on = *on;
                                change(window, cx, |s| s.crash_reports = on);
                            }),
                        true,
                        cx,
                    ))
                    .child(card_row(
                        t!("prefs.usage_stats").to_string(),
                        Some(t!("prefs.usage_stats_hint").to_string().into()),
                        Switch::new("usage-stats")
                            .checked(settings.usage_stats)
                            .on_click(|on: &bool, window, cx| {
                                let on = *on;
                                change(window, cx, |s| s.usage_stats = on);
                            }),
                        true,
                        cx,
                    ))
                    .child(card_row(
                        t!("prefs.crash_hints").to_string(),
                        Some(t!("prefs.crash_hints_hint").to_string().into()),
                        Switch::new("crash-hints")
                            .checked(settings.crash_hints)
                            .on_click(|on: &bool, window, cx| {
                                let on = *on;
                                change(window, cx, |s| s.crash_hints = on);
                            }),
                        false,
                        cx,
                    ))
                    .child(privacy_footer)
                    .into_any_element(),
            ))
            .child(group(t!("prefs.updates").to_string(), updates))
            .overflow_y_scrollbar()
    }
}

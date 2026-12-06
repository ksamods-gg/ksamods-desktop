//! The first-run wizard (PLAN.md M5, look from M9): find the game and the
//! library, bring in the mods already in the game, then pick where to start.
//! The two opt-ins stay off unless ticked.

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::radio::Radio;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme, Icon, Sizable, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ksamods_ops::ksamods_game::Game;
use ksamods_ops::{env, text};
use rust_i18n::t;

use crate::tasks::Tasks;
use crate::{actions, prefs, telemetry};

pub const PRIVACY_URL: &str = "https://ksamods.gg/privacy";

/// The user finished the first run; `packs` when they chose to start from
/// a pack.
pub struct Done {
    pub packs: bool,
}

impl EventEmitter<Done> for FirstRun {}

pub struct FirstRun {
    tasks: Entity<Tasks>,
    step: usize,
    /// `None` while looking; then the game found or picked, if any.
    game: Option<Option<Game>>,
    picked_game: Option<PathBuf>,
    library: Entity<InputState>,
    default_library: Option<PathBuf>,
    /// The mods in the game's own profile, with the index's newest version;
    /// `None` while reading.
    profile_mods: Option<Vec<(String, Option<String>)>>,
    bring: bool,
    name: Entity<InputState>,
    packs: bool,
    crash_reports: bool,
    usage_stats: bool,
    crash_hints: bool,
    error: Option<String>,
}

impl FirstRun {
    pub fn new(tasks: Entity<Tasks>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let current = env::library_dir(prefs::get(cx)).ok();
        let default_library = ksamods_ops::ksamods_store::paths::default_library_dir().ok();
        let text = current
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let library = cx.new(|cx| InputState::new(window, cx).default_value(text));
        let name = cx.new(|cx| {
            InputState::new(window, cx).default_value(t!("first_run.default_name").to_string())
        });
        let settings = prefs::get(cx).clone();
        let found = cx.background_spawn(async move { env::game(&settings) });
        let mods = cx.background_spawn(async { actions::profile_mods() });
        cx.spawn(async move |this, cx| {
            let game = found.await;
            let _ = this.update(cx, |this, cx| {
                this.game.get_or_insert(game);
                cx.notify();
            });
            let mods = mods.await;
            let _ = this.update(cx, |this, cx| {
                this.profile_mods = Some(mods);
                cx.notify();
            });
        })
        .detach();
        Self {
            tasks,
            step: 1,
            game: None,
            picked_game: None,
            library,
            default_library,
            profile_mods: None,
            bring: true,
            name,
            packs: false,
            crash_reports: false,
            usage_stats: false,
            crash_hints: false,
            error: None,
        }
    }

    fn pick(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| {
                    then(this, path, window, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn change_game(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick(window, cx, |this, dir, _, _| match Game::open(&dir) {
            Some(game) => {
                this.game = Some(Some(game));
                this.picked_game = Some(dir);
                this.error = None;
            }
            None => {
                this.error = Some(t!("settings.not_a_game", dir = dir.display()).to_string());
            }
        });
    }

    fn browse_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.library.clone();
        self.pick(window, cx, move |_, dir, window, cx| {
            input.update(cx, |input, cx| {
                input.set_value(dir.display().to_string(), window, cx)
            });
        });
    }

    /// The library folder typed, checked; `None` keeps the default.
    fn library_dir(&mut self, cx: &mut Context<Self>) -> Result<Option<PathBuf>, String> {
        let typed = self.library.read(cx).value().trim().to_string();
        if typed.is_empty() {
            return Err(t!("first_run.no_folder").to_string());
        }
        let dir = PathBuf::from(typed);
        // The default stays unset, so it moves with the app folder.
        let library_dir = (Some(&dir) != self.default_library.as_ref()).then_some(dir);
        // Opening it creates it and refuses a folder inside the game's profile.
        let mut check = prefs::get(cx).clone();
        check.library_dir = library_dir.clone();
        env::library(&check).map_err(|e| text::error(&e))?;
        Ok(library_dir)
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        if self.step == 1
            && let Err(e) = self.library_dir(cx)
        {
            self.error = Some(e);
        } else if self.step < 3 {
            self.step += 1;
        } else {
            self.finish(cx);
        }
        cx.notify();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        let library_dir = match self.library_dir(cx) {
            Ok(dir) => dir,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let (crash_reports, usage_stats, crash_hints) =
            (self.crash_reports, self.usage_stats, self.crash_hints);
        let game_dir = self.picked_game.clone();
        let saved = prefs::update(cx, |s| {
            s.library_dir = library_dir;
            if game_dir.is_some() {
                s.game_dir = game_dir;
            }
            s.crash_reports = crash_reports;
            s.usage_stats = usage_stats;
            s.crash_hints = crash_hints;
            s.setup_done = true;
        });
        if let Err(e) = saved {
            self.error = Some(e);
            return;
        }
        telemetry::app_started(cx);
        let has_mods = self.profile_mods.as_ref().is_some_and(|m| !m.is_empty());
        if self.bring && has_mods {
            let name = self.name.read(cx).value().trim().to_string();
            let name = if name.is_empty() {
                t!("first_run.default_name").to_string()
            } else {
                name
            };
            actions::bring_in(&self.tasks, name, cx);
        }
        cx.emit(Done { packs: self.packs });
    }

    fn skip(&mut self, cx: &mut Context<Self>) {
        // Skipping keeps every default: the library where it is, opt-ins off.
        match prefs::update(cx, |s| s.setup_done = true) {
            Ok(()) => cx.emit(Done { packs: false }),
            Err(e) => {
                self.error = Some(e);
                cx.notify();
            }
        }
    }

    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let steps = [
            t!("first_run.step_game"),
            t!("first_run.step_mods"),
            t!("first_run.step_start"),
        ];
        let rows = steps.into_iter().enumerate().map(|(i, label)| {
            let n = i + 1;
            let marker = div()
                .size(px(26.))
                .flex_none()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD);
            let marker = if n < self.step {
                marker
                    .bg(theme.success)
                    .text_color(theme.success_foreground)
                    .child(Icon::new(IconName::Check).small())
            } else if n == self.step {
                marker
                    .bg(theme.foreground)
                    .text_color(theme.background)
                    .child(n.to_string())
            } else {
                marker
                    .border_1()
                    .border_color(theme.border)
                    .text_color(theme.muted_foreground)
                    .child(n.to_string())
            };
            h_flex().gap_3().child(marker).child(
                div()
                    .when(n > self.step, |d| d.text_color(theme.muted_foreground))
                    .child(label.to_string()),
            )
        });
        v_flex()
            .w(px(280.))
            .flex_none()
            .h_full()
            .p_6()
            .gap_6()
            .border_r_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .child(t!("first_run.title").to_string()),
                    )
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child(t!("first_run.intro").to_string()),
                    ),
            )
            .child(v_flex().gap_4().children(rows))
            .child(div().flex_1())
            .child(
                h_flex().child(
                    Button::new("skip")
                        .label(t!("first_run.skip").to_string())
                        .link()
                        .on_click(cx.listener(|this, _, _, cx| this.skip(cx))),
                ),
            )
    }

    /// Step 1: the game and the library folder.
    fn step_game(&self, cx: &mut Context<Self>) -> (String, AnyElement) {
        let muted = cx.theme().muted_foreground;
        let game = match &self.game {
            None => t!("prefs.game_looking").to_string(),
            Some(None) => t!("first_run.game_missing").to_string(),
            Some(Some(g)) => g.dir.display().to_string(),
        };
        let found = matches!(self.game, Some(Some(_)));
        let body = v_flex()
            .gap_6()
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t!("prefs.game_folder").to_string()),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .when(!found, |d| d.text_color(muted))
                                    .child(game),
                            )
                            .child(
                                Button::new("change-game")
                                    .label(t!("prefs.change").to_string())
                                    .outline()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.change_game(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(t!("first_run.game_hint").to_string()),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t!("first_run.library").to_string()),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().child(Input::new(&self.library)))
                            .child(
                                Button::new("browse")
                                    .icon(IconName::FolderOpen)
                                    .label(t!("first_run.browse").to_string())
                                    .outline()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.browse_library(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(t!("first_run.library_hint").to_string()),
                    ),
            );
        (
            t!("first_run.game_title").to_string(),
            body.into_any_element(),
        )
    }

    /// Step 2: the mods already in the game's profile.
    fn step_mods(&self, cx: &mut Context<Self>) -> (String, AnyElement) {
        let theme = cx.theme().clone();
        let Some(found) = &self.profile_mods else {
            return (
                t!("first_run.mods_looking").to_string(),
                div().into_any_element(),
            );
        };
        if found.is_empty() {
            return (
                t!("first_run.no_mods_title").to_string(),
                div()
                    .text_color(theme.muted_foreground)
                    .child(t!("first_run.no_mods").to_string())
                    .into_any_element(),
            );
        }
        let listed = found.iter().filter(|(_, v)| v.is_some()).count();
        let rows = found.iter().map(|(id, newest)| {
            let status = match newest {
                Some(v) => div()
                    .text_color(theme.muted_foreground)
                    .child(t!("first_run.in_index", version = v).to_string()),
                None => div()
                    .text_color(theme.warning)
                    .child(t!("first_run.not_in_index").to_string()),
            };
            h_flex()
                .gap_4()
                .child(div().flex_1().min_w_0().child(id.clone()))
                .child(status)
        });
        let option = |id: &'static str, on: bool, title: String, tag: bool, hint: String| {
            h_flex()
                .id(id)
                .gap_3()
                .items_start()
                .p_4()
                .rounded_lg()
                .border_1()
                .cursor_pointer()
                .border_color(if on { theme.foreground } else { theme.border })
                .child(Radio::new((id, 0usize)).checked(on))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            h_flex()
                                .gap_2()
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                                .when(tag, |r| {
                                    r.child(
                                        Tag::secondary()
                                            .outline()
                                            .rounded_full()
                                            .small()
                                            .child(t!("first_run.recommended").to_string()),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(hint),
                        ),
                )
        };
        let copy_hint = if listed == found.len() {
            t!("first_run.copy_hint_all")
        } else {
            t!(
                "first_run.copy_hint",
                listed = listed,
                rest = found.len() - listed
            )
        };
        let body = v_flex()
            .gap_5()
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(t!("first_run.mods_intro").to_string()),
            )
            .child(
                v_flex()
                    .gap_2()
                    .p_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.border)
                    .children(rows),
            )
            .child(
                option(
                    "bring",
                    self.bring,
                    t!("first_run.copy").to_string(),
                    true,
                    copy_hint.to_string(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.bring = true;
                    cx.notify();
                })),
            )
            .child(
                option(
                    "fresh",
                    !self.bring,
                    t!("first_run.fresh").to_string(),
                    false,
                    t!("first_run.fresh_hint").to_string(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.bring = false;
                    cx.notify();
                })),
            )
            .when(self.bring, |b| {
                b.child(
                    h_flex()
                        .gap_4()
                        .child(
                            div()
                                .text_color(theme.muted_foreground)
                                .child(t!("first_run.instance_name").to_string()),
                        )
                        .child(div().w(px(260.)).child(Input::new(&self.name))),
                )
            });
        (
            t!("first_run.mods_title", count = found.len()).to_string(),
            body.into_any_element(),
        )
    }

    /// Step 3: where to start, and the two opt-ins.
    fn step_start(&self, cx: &mut Context<Self>) -> (String, AnyElement) {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let option = |id: &'static str, on: bool, title: String, hint: String| {
            h_flex()
                .id(id)
                .gap_3()
                .items_start()
                .p_4()
                .rounded_lg()
                .border_1()
                .cursor_pointer()
                .border_color(if on { theme.foreground } else { theme.border })
                .child(Radio::new((id, 0usize)).checked(on))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(div().text_sm().text_color(muted).child(hint)),
                )
        };
        let opt_in = |checkbox: Checkbox, hint: String| {
            v_flex()
                .gap_1()
                .child(checkbox)
                .child(div().pl_6().text_sm().text_color(muted).child(hint))
        };
        let body = v_flex()
            .gap_5()
            .child(
                option(
                    "browse-mods",
                    !self.packs,
                    t!("first_run.start_mods").to_string(),
                    t!("first_run.start_mods_hint").to_string(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.packs = false;
                    cx.notify();
                })),
            )
            .child(
                option(
                    "browse-packs",
                    self.packs,
                    t!("first_run.start_packs").to_string(),
                    t!("first_run.start_packs_hint").to_string(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.packs = true;
                    cx.notify();
                })),
            )
            .child(
                v_flex()
                    .gap_3()
                    .pt_2()
                    .child(opt_in(
                        Checkbox::new("crash-reports")
                            .label(t!("prefs.crash_reports").to_string())
                            .checked(self.crash_reports)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.crash_reports = *on;
                                cx.notify();
                            })),
                        t!("prefs.crash_reports_hint").to_string(),
                    ))
                    .child(opt_in(
                        Checkbox::new("usage-stats")
                            .label(t!("prefs.usage_stats").to_string())
                            .checked(self.usage_stats)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.usage_stats = *on;
                                cx.notify();
                            })),
                        t!("prefs.usage_stats_hint").to_string(),
                    ))
                    .child(opt_in(
                        Checkbox::new("crash-hints")
                            .label(t!("prefs.crash_hints").to_string())
                            .checked(self.crash_hints)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.crash_hints = *on;
                                cx.notify();
                            })),
                        t!("prefs.crash_hints_hint").to_string(),
                    ))
                    .child(
                        h_flex().child(
                            Button::new("privacy")
                                .icon(IconName::ExternalLink)
                                .label(t!("prefs.privacy").to_string())
                                .link()
                                .on_click(|_, _, cx| cx.open_url(PRIVACY_URL)),
                        ),
                    ),
            );
        (
            t!("first_run.start_title").to_string(),
            body.into_any_element(),
        )
    }
}

impl Render for FirstRun {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let (title, body) = match self.step {
            1 => self.step_game(cx),
            2 => self.step_mods(cx),
            _ => self.step_start(cx),
        };
        let last = self.step == 3;
        h_flex().size_full().child(self.rail(cx)).child(
            v_flex()
                .id("first-run")
                .flex_1()
                .min_w_0()
                .h_full()
                .p_10()
                .gap_5()
                .overflow_y_scroll()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(muted)
                        .child(t!("first_run.step", n = self.step).to_string()),
                )
                .child(div().text_3xl().font_weight(FontWeight::BOLD).child(title))
                .children(
                    self.error
                        .clone()
                        .map(|e| Alert::error("first-run-error", e)),
                )
                .child(body)
                .child(
                    h_flex()
                        .gap_2()
                        .pt_2()
                        .when(self.step > 1, |r| {
                            r.child(
                                Button::new("back")
                                    .label(t!("first_run.back").to_string())
                                    .outline()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.step -= 1;
                                        this.error = None;
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            Button::new("continue")
                                .label(if last {
                                    t!("first_run.finish").to_string()
                                } else {
                                    t!("first_run.continue").to_string()
                                })
                                .primary()
                                .on_click(cx.listener(|this, _, _, cx| this.next(cx))),
                        ),
                ),
        )
    }
}

//! The first-run screen: where the library lives, and the two opt-ins, both
//! off (PLAN.md M5).

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::*;
use ksamods_ops::{env, text};
use rust_i18n::t;

use crate::{prefs, telemetry};

pub const PRIVACY_URL: &str = "https://ksamods.gg/privacy";

/// The user finished the first-run screen.
pub struct Done;

impl EventEmitter<Done> for FirstRun {}

pub struct FirstRun {
    library: Entity<InputState>,
    default_library: Option<PathBuf>,
    crash_reports: bool,
    usage_stats: bool,
    error: Option<String>,
}

impl FirstRun {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let current = env::library_dir(prefs::get(cx)).ok();
        let default_library = ksamods_ops::ksamods_store::paths::default_library_dir().ok();
        let text = current
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let library = cx.new(|cx| InputState::new(window, cx).default_value(text));
        Self {
            library,
            default_library,
            crash_reports: false,
            usage_stats: false,
            error: None,
        }
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("first_run.pick").to_string().into()),
        });
        let input = self.library.clone();
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(paths))) = picked.await
                    && let Some(path) = paths.into_iter().next()
                {
                    let _ = input.update_in(cx, |input, window, cx| {
                        input.set_value(path.display().to_string(), window, cx)
                    });
                }
            })
            .detach();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        let typed = self.library.read(cx).value().trim().to_string();
        if typed.is_empty() {
            self.error = Some(t!("first_run.no_folder").to_string());
            cx.notify();
            return;
        }
        let dir = PathBuf::from(typed);
        // The default stays unset, so it moves with the app folder.
        let library_dir = (Some(&dir) != self.default_library.as_ref()).then_some(dir);
        // Opening it creates it and refuses a folder inside the game's profile.
        let mut check = prefs::get(cx).clone();
        check.library_dir = library_dir.clone();
        if let Err(e) = env::library(&check) {
            self.error = Some(text::error(&e));
            cx.notify();
            return;
        }
        let (crash_reports, usage_stats) = (self.crash_reports, self.usage_stats);
        let saved = prefs::update(cx, |s| {
            s.library_dir = library_dir;
            s.crash_reports = crash_reports;
            s.usage_stats = usage_stats;
            s.setup_done = true;
        });
        match saved {
            Ok(()) => {
                telemetry::app_started(cx);
                cx.emit(Done);
            }
            Err(e) => {
                self.error = Some(e);
                cx.notify();
            }
        }
    }
}

impl Render for FirstRun {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let opt_in = |checkbox: Checkbox, hint: String| {
            v_flex()
                .gap_1()
                .child(checkbox)
                .child(div().pl_6().text_sm().text_color(muted).child(hint))
        };
        v_flex()
            .id("first-run")
            .size_full()
            .items_center()
            .p_8()
            .child(
                v_flex()
                    .max_w(px(560.))
                    .w_full()
                    .gap_5()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .child(t!("first_run.title").to_string()),
                    )
                    .child(
                        div()
                            .text_color(muted)
                            .child(t!("first_run.intro").to_string()),
                    )
                    .children(
                        self.error
                            .clone()
                            .map(|e| Alert::error("first-run-error", e)),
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
                                                this.browse(window, cx)
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(t!("first_run.library_hint").to_string()),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_3()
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
                        h_flex().justify_end().child(
                            Button::new("continue")
                                .label(t!("first_run.continue").to_string())
                                .primary()
                                .on_click(cx.listener(|this, _, _, cx| this.finish(cx))),
                        ),
                    ),
            )
            .overflow_y_scroll()
    }
}

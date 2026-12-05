#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::sidebar::{Sidebar, SidebarMenu, SidebarMenuItem};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{Sizable, TitleBar, WindowExt};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ksamods_ops::ksamods_store::logging::Crash;
use rust_i18n::t;

rust_i18n::i18n!("../../locales", fallback = "en");

mod actions;
mod assets;
mod discover;
mod first_run;
mod images;
mod instances;
mod prefs;
mod preview;
mod self_update;
mod settings_page;
mod tasks;
mod telemetry;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Discover,
    Instances,
    Tasks,
    Settings,
}

impl Page {
    const ALL: [Page; 4] = [Page::Discover, Page::Instances, Page::Tasks, Page::Settings];

    fn label(self) -> String {
        match self {
            Page::Discover => t!("nav.discover"),
            Page::Instances => t!("nav.instances"),
            Page::Tasks => t!("nav.tasks"),
            Page::Settings => t!("nav.settings"),
        }
        .to_string()
    }

    fn icon(self) -> IconName {
        match self {
            Page::Discover => IconName::Compass,
            Page::Instances => IconName::Boxes,
            Page::Tasks => IconName::ListChecks,
            Page::Settings => IconName::Settings,
        }
    }
}

struct Shell {
    logs_dir: Option<PathBuf>,
    last_crash: Option<Crash>,
    page: Page,
    tasks: Entity<tasks::Tasks>,
    discover: Entity<discover::Discover>,
    instances: Entity<instances::Instances>,
    tasks_page: Entity<tasks::TasksPage>,
    settings_page: Entity<settings_page::SettingsPage>,
    /// Shown instead of the pages until the user has been through it.
    first_run: Option<Entity<first_run::FirstRun>>,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    fn new(
        logs_dir: Option<PathBuf>,
        last_crash: Option<Crash>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tasks = cx.new(|_| tasks::Tasks::default());
        let images = cx.new(images::Images::new);
        let discover = cx.new(|cx| discover::Discover::new(images, tasks.clone(), window, cx));
        let instances = cx.new(|cx| instances::Instances::new(tasks.clone(), window, cx));
        let tasks_page = cx.new(|cx| tasks::TasksPage::new(tasks.clone(), cx));
        let settings_page = cx.new(settings_page::SettingsPage::new);
        let prefs = cx.global::<prefs::Prefs>();
        let first_run = (!prefs.settings.setup_done && prefs.broken.is_none())
            .then(|| cx.new(|cx| first_run::FirstRun::new(window, cx)));
        let mut subscriptions = vec![
            // Nothing fails silently: every failure is a toast, and so is
            // every success worth announcing.
            cx.subscribe_in(
                &tasks,
                window,
                |_, _, done: &tasks::Finished, window, cx| {
                    if done.ok && !done.announce {
                        return;
                    }
                    let note = if done.ok {
                        Notification::success(done.message.clone())
                    } else {
                        Notification::error(done.message.clone())
                    };
                    window.push_notification(note.title(done.title.clone()), cx);
                },
            ),
            cx.observe(&tasks, |_, _, cx| cx.notify()),
            // "System" follows the OS, also when it changes.
            cx.observe_window_appearance(window, |_, window, cx| {
                if prefs::get(cx).theme == ksamods_ops::ksamods_store::settings::Theme::System {
                    prefs::apply_theme(window, cx);
                }
            }),
        ];
        if let Some(first_run) = &first_run {
            subscriptions.push(cx.subscribe(first_run, |this, _, _: &first_run::Done, cx| {
                this.first_run = None;
                // The library may have moved.
                this.instances.update(cx, |i, cx| i.reload(cx));
                this.discover.update(cx, |d, cx| d.reload(cx));
                cx.notify();
            }));
        }
        Self {
            logs_dir,
            last_crash,
            page: Page::Discover,
            tasks,
            discover,
            instances,
            tasks_page,
            settings_page,
            first_run,
            _subscriptions: subscriptions,
        }
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.tasks.read(cx).running();
        let items = Page::ALL.map(|page| {
            SidebarMenuItem::new(page.label())
                .icon(page.icon())
                .active(self.page == page)
                .when(page == Page::Tasks && running > 0, |item| {
                    item.suffix(move |_, _| Tag::info().small().child(running.to_string()))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = page;
                    cx.notify();
                }))
        });
        Sidebar::new("nav")
            .collapsible(false)
            .child(SidebarMenu::new().children(items))
    }

    fn page(&self) -> AnyElement {
        match self.page {
            Page::Discover => self.discover.clone().into_any_element(),
            Page::Instances => self.instances.clone().into_any_element(),
            Page::Tasks => self.tasks_page.clone().into_any_element(),
            Page::Settings => self.settings_page.clone().into_any_element(),
        }
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let crash_banner = self.last_crash.as_ref().map(|crash| {
            let message = &crash.message;
            let logs_dir = self.logs_dir.clone();
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    Alert::warning(
                        "last-crash",
                        t!("app.last_crash", message = message).to_string(),
                    )
                    .banner()
                    .on_close(cx.listener(|this, _, _, cx| {
                        this.last_crash = None;
                        cx.notify();
                    })),
                )
                .children(logs_dir.map(|dir| {
                    Button::new("open-logs")
                        .label(t!("app.open_logs").to_string())
                        .on_click(move |_, _, cx| cx.open_with_system(&dir))
                }))
        });

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(TitleBar::new().child(t!("app.title").to_string()))
            .when_some(self.first_run.clone(), |this, first_run| {
                this.child(div().flex_1().min_h_0().child(first_run))
            })
            .when(self.first_run.is_none(), |this| {
                this.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .child(self.sidebar(cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .children(crash_banner)
                                .child(div().flex_1().min_h_0().child(self.page())),
                        ),
                )
            })
    }
}

/// Sets up logging; the app still runs if that fails.
fn init_logging() -> Option<PathBuf> {
    let logs_dir = match ksamods_ops::ksamods_store::paths::logs_dir() {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("{}", t!("error.no_app_dir", error = error));
            return None;
        }
    };
    if let Err(error) = ksamods_ops::ksamods_store::logging::init(&logs_dir, "ksamods-desktop") {
        eprintln!(
            "{}",
            t!("error.logging", dir = logs_dir.display(), error = error)
        );
        return None;
    }
    Some(logs_dir)
}

fn main() {
    let logs_dir = init_logging();
    let last_crash = logs_dir
        .as_deref()
        .and_then(ksamods_ops::ksamods_store::logging::take_last_crash);
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        "ksamods-desktop starting"
    );

    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);

            // gpui-kit leaves quitting to the app: quit once the last window is gone.
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(1100.), px(720.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(720.), px(480.))),
                ..TitleBar::window_options()
            };
            cx.set_global(prefs::load());
            cx.set_global(self_update::Updates::default());
            telemetry::app_started(cx);
            if let Some(crash) = &last_crash {
                telemetry::crash(crash, cx);
            }
            gpui_kit::open_window(options, cx, |window, cx| {
                prefs::apply_theme(window, cx);
                self_update::check(false, window, cx);
                cx.new(|cx| Shell::new(logs_dir, last_crash, window, cx))
            })
            .expect("failed to open window");
        });
}

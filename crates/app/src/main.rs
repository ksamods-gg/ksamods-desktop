#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::sidebar::{Sidebar, SidebarMenu, SidebarMenuItem};
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, TitleBar, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ksamods_ops::ksamods_core::deeplink::{self, Link};
use ksamods_ops::ksamods_store::logging::Crash;
use rust_i18n::t;

rust_i18n::i18n!("../../locales", fallback = "en");

mod actions;
mod assets;
mod discover;
mod first_run;
mod handover;
mod images;
mod instances;
mod pack_dialog;
mod prefs;
mod preview;
mod self_update;
mod settings_page;
mod share_dialog;
mod site;
mod tasks;
mod telemetry;
mod ui;
mod vehicle_view;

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
    /// A mod a `ksamods://` link asked for, opened once the index is in.
    pending_link: Option<Link>,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    fn new(
        logs_dir: Option<PathBuf>,
        last_crash: Option<Crash>,
        link: Option<String>,
        incoming: Option<mpsc::Receiver<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tasks = cx.new(|_| tasks::Tasks::default());
        let images = cx.new(images::Images::new);
        let discover = cx.new(|cx| discover::Discover::new(images, tasks.clone(), window, cx));
        let instances = cx.new(|cx| instances::Instances::new(tasks.clone(), window, cx));
        let tasks_page = cx.new(|cx| tasks::TasksPage::new(tasks.clone(), cx));
        let settings_page = cx.new(|cx| settings_page::SettingsPage::new(tasks.clone(), cx));
        let prefs = cx.global::<prefs::Prefs>();
        let first_run = (!prefs.settings.setup_done && prefs.broken.is_none())
            .then(|| cx.new(|cx| first_run::FirstRun::new(tasks.clone(), window, cx)));
        let mut subscriptions = vec![
            // Nothing fails silently: every failure is a toast, and so is
            // every success worth announcing.
            cx.subscribe_in(
                &tasks,
                window,
                |this, _, done: &tasks::Finished, window, cx| {
                    if done.ok && !done.announce {
                        return;
                    }
                    if let Some((instance, id)) = done.installed.clone() {
                        let note = install_toast(this.tasks.clone(), instance, id);
                        window.push_notification(note, cx);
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
            cx.observe(&instances, |_, _, cx| cx.notify()),
            cx.subscribe(&tasks_page, |this, _, _: &tasks::BrowseMods, cx| {
                this.page = Page::Discover;
                cx.notify();
            }),
            cx.subscribe(&instances, |this, _, go: &instances::Go, cx| {
                if let instances::Go::Mod { id, changelog } = go {
                    this.discover.update(cx, |d, cx| d.show(id, *changelog, cx));
                }
                this.page = Page::Discover;
                cx.notify();
            }),
            cx.observe_global::<self_update::Updates>(|_, cx| cx.notify()),
            cx.observe_global::<site::Site>(|_, cx| cx.notify()),
            // The index came in: a link may be waiting for it.
            cx.observe_in(&discover, window, |this, _, window, cx| {
                this.open_pending(window, cx)
            }),
            // "System" follows the OS, also when it changes.
            cx.observe_window_appearance(window, |_, window, cx| {
                if prefs::get(cx).theme == ksamods_ops::ksamods_store::settings::Theme::System {
                    prefs::apply_theme(window, cx);
                }
            }),
        ];
        if let Some(first_run) = &first_run {
            subscriptions.push(
                cx.subscribe(first_run, |this, _, done: &first_run::Done, cx| {
                    this.first_run = None;
                    // The library may have moved.
                    this.instances.update(cx, |i, cx| i.reload(cx));
                    this.discover.update(cx, |d, cx| {
                        d.reload(cx);
                        if done.packs {
                            d.show_packs(cx);
                        }
                    });
                    this.page = Page::Discover;
                    cx.notify();
                }),
            );
        }
        if let Some(incoming) = incoming {
            // ponytail: polls the handover channel 4 times a second; an
            // async channel if anything else ever needs to wake the UI.
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    for link in incoming.try_iter().collect::<Vec<_>>() {
                        let alive = this.update_in(cx, |this, window, cx| {
                            window.activate_window();
                            if !link.is_empty() {
                                this.open_link(&link, window, cx);
                            }
                        });
                        if alive.is_err() {
                            return;
                        }
                    }
                }
            })
            .detach();
        }
        let mut this = Self {
            logs_dir,
            last_crash,
            page: Page::Discover,
            tasks,
            discover,
            instances,
            tasks_page,
            settings_page,
            first_run,
            pending_link: None,
            _subscriptions: subscriptions,
        };
        if let Some(link) = link {
            this.open_link(&link, window, cx);
        }
        this
    }

    /// Follows a `ksamods://` link the app was started with or handed.
    fn open_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        tracing::info!(url, "opening a link");
        match deeplink::parse(url) {
            Some(Link::Instance(id)) => site::open_shared(self.tasks.clone(), id, window, cx),
            Some(link) => {
                self.pending_link = Some(link);
                self.open_pending(window, cx);
            }
            None => {
                let note = Notification::error(t!("link.unknown", url = url).to_string());
                window.push_notification(note, cx);
            }
        }
    }

    /// Opens what a link asked for once setup is done and the index is in;
    /// says so when the index doesn't list it.
    fn open_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.first_run.is_some() {
            return;
        }
        let Some(link) = self.pending_link.clone() else {
            return;
        };
        let (shown, loaded) = self.discover.update(cx, |d, cx| {
            (d.show_link(&link, window, cx), d.is_loaded(cx))
        });
        if shown || loaded {
            self.pending_link = None;
            self.page = Page::Discover;
            cx.notify();
        }
        if !shown && loaded {
            let note = match &link {
                Link::Mod(id) => t!("link.no_mod", id = id),
                Link::Pack(id) | Link::Vehicle(id) | Link::Save(id) | Link::Instance(id) => {
                    t!("link.not_found", id = id)
                }
            };
            window.push_notification(Notification::error(note.to_string()), cx);
        }
    }

    /// The active instance at the top of the sidebar: switch it, play it.
    fn playing_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let listed = self.instances.read(cx).listed();
        let names: Vec<String> = listed
            .map(|l| l.instances.iter().map(|i| i.name.clone()).collect())
            .unwrap_or_default();
        let active = listed.and_then(|l| {
            let name = l.active.as_ref()?;
            l.instances.iter().find(|i| &i.name == name)
        });
        let card = v_flex()
            .w_full()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child(t!("shell.playing").to_string()),
            );
        let Some(inst) = active else {
            return card
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(t!("shell.no_active").to_string()),
                )
                .child(
                    Button::new("go-instances")
                        .label(t!("nav.instances").to_string())
                        .w_full()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page = Page::Instances;
                            cx.notify();
                        })),
                )
                .into_any_element();
        };
        let name = inst.name.clone();
        let loader = inst.file.loader.as_ref().map_or_else(
            || t!("shell.loader_auto").to_string(),
            |l| format!("{} {}", l.id, l.version),
        );
        let mods = crate::ui::mod_count(inst.file.mods.len());
        let tasks = self.tasks.read(cx);
        let playing = tasks.is_running(&actions::launch_key(&name));
        let busy = tasks.running_for(&actions::mods_key(&name));
        let is_busy = busy.is_some();
        let tasks_entity = self.tasks.clone();
        let switcher = Button::new("switch-instance")
            .ghost()
            .compact()
            .label(name.clone())
            .large()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                names.iter().fold(menu, |menu, n| {
                    let n = n.clone();
                    let checked = n == name;
                    let tasks = tasks_entity.clone();
                    menu.item(
                        PopupMenuItem::new(n.clone())
                            .checked(checked)
                            .on_click(move |_, _, cx| actions::activate(&tasks, n.clone(), cx)),
                    )
                })
            });
        let name = inst.name.clone();
        card.child(
            h_flex()
                .justify_between()
                .child(div().font_weight(FontWeight::BOLD).child(switcher))
                .child(ui::active_tag(cx)),
        )
        .child(
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .truncate()
                .child(format!("{loader} · {mods}")),
        )
        .when_some(busy, |this, (title, progress)| {
            this.child(
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .justify_between()
                            .text_sm()
                            .child(div().truncate().child(title))
                            .children(progress.map(|p| format!("{:.0}%", p * 100.))),
                    )
                    .child(
                        Progress::new("playing-progress")
                            .value(progress.unwrap_or(0.) * 100.)
                            .loading(progress.is_none()),
                    ),
            )
        })
        .child(
            Button::new("play-active")
                .primary()
                .w_full()
                .icon(IconName::Play)
                .label(if is_busy {
                    t!("shell.play_after").to_string()
                } else {
                    t!("instances.play").to_string()
                })
                .loading(playing)
                .disabled(playing || is_busy)
                .on_click(
                    cx.listener(move |this, _, _, cx| actions::play(&this.tasks, name.clone(), cx)),
                ),
        )
        .into_any_element()
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.tasks.read(cx).running();
        let items = Page::ALL.map(|page| {
            SidebarMenuItem::new(page.label())
                .icon(page.icon())
                .active(self.page == page)
                .when(page == Page::Tasks && running > 0, |item| {
                    item.suffix(move |_, cx| {
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(running.to_string())
                    })
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = page;
                    cx.notify();
                }))
        });
        let updates = self_update::get(cx);
        let state = if updates.checking {
            t!("shell.checking")
        } else if updates.release.is_some() {
            t!("shell.update_ready")
        } else {
            t!("shell.up_to_date")
        };
        // Signed in to ksamods.gg: its notifications, with the unread count.
        let unread = site::get(cx).unread();
        let notifications = ksamods_ops::share::signed_in().then(|| {
            SidebarMenuItem::new(t!("site.notifications").to_string())
                .icon(IconName::Bell)
                .when(unread > 0, |item| {
                    item.suffix(move |_, cx| {
                        div()
                            .text_xs()
                            .text_color(cx.theme().primary)
                            .child(unread.to_string())
                    })
                })
                .on_click(|_, window, cx| site::show_notifications(window, cx))
        });
        Sidebar::new("nav")
            .collapsible(false)
            .header(self.playing_card(cx))
            .child(SidebarMenu::new().children(items.into_iter().chain(notifications)))
            .footer(
                h_flex()
                    .w_full()
                    .justify_between()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(concat!("v", env!("CARGO_PKG_VERSION")))
                    .child(state.to_string()),
            )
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
    // A `ksamods://` link goes to the app already running, if there is one.
    let link = std::env::args().skip(1).find(|a| {
        a.get(..deeplink::SCHEME.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(deeplink::SCHEME))
    });
    let app_dir = ksamods_ops::ksamods_store::paths::app_dir().ok();
    if let Some(dir) = &app_dir
        && handover::hand_over(dir, link.as_deref().unwrap_or(""))
    {
        tracing::info!("handed over to the running app");
        return;
    }
    let incoming = app_dir.and_then(|dir| {
        handover::listen(&dir)
            .inspect_err(|error| tracing::warn!(%error, "can't listen for a second start"))
            .ok()
    });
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
            discover::bind_keys(cx);

            // gpui-kit leaves quitting to the app: quit once the last window is gone.
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            cx.set_global(prefs::load());
            ksamods_ops::use_language(prefs::get(cx));
            let bounds = Bounds::centered(None, size(px(1100.), px(720.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(720.), px(480.))),
                // The title bar draws its own text; this one is for the
                // taskbar, Alt+Tab and the window list.
                titlebar: Some(TitlebarOptions {
                    title: Some(t!("app.title").to_string().into()),
                    ..TitleBar::title_bar_options()
                }),
                ..TitleBar::window_options()
            };
            cx.set_global(self_update::Updates::default());
            site::start(cx);
            telemetry::app_started(cx);
            cx.background_spawn(async {
                match ksamods_ops::env::prune_backups() {
                    Ok(0) => {}
                    Ok(gone) => tracing::info!(gone, "deleted old backups"),
                    Err(error) => tracing::warn!(?error, "couldn't prune backups"),
                }
            })
            .detach();
            if let Some(crash) = &last_crash {
                telemetry::crash(crash, cx);
            }
            gpui_kit::open_window(options, cx, |window, cx| {
                prefs::apply_theme(window, cx);
                self_update::check(false, window, cx);
                cx.new(|cx| Shell::new(logs_dir, last_crash, link, incoming, window, cx))
            })
            .expect("failed to open window");
        });
}

/// "Installed X into MP. Ready to play." with Play, and Undo, which removes
/// the mod again.
fn install_toast(tasks: Entity<tasks::Tasks>, instance: String, id: String) -> Notification {
    Notification::new()
        .with_type(gpui_kit::component::notification::NotificationType::Success)
        .title(t!("toast.installed", id = id, name = instance).to_string())
        // Buttons a toast hides before they're read are no use.
        .autohide(false)
        .content(move |_, _, cx| {
            let (play_tasks, undo_tasks) = (tasks.clone(), tasks.clone());
            let (play_instance, undo_instance, undo_id) =
                (instance.clone(), instance.clone(), id.clone());
            v_flex()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(t!("toast.ready").to_string()),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("toast-play")
                                .icon(IconName::Play)
                                .label(t!("instances.play").to_string())
                                .primary()
                                .small()
                                .on_click(cx.listener(move |note, _, window, cx| {
                                    actions::play(&play_tasks, play_instance.clone(), cx);
                                    note.dismiss(window, cx);
                                })),
                        )
                        .child(
                            Button::new("toast-undo")
                                .label(t!("toast.undo").to_string())
                                .outline()
                                .small()
                                .on_click(cx.listener(move |note, _, window, cx| {
                                    actions::remove(
                                        &undo_tasks,
                                        undo_instance.clone(),
                                        undo_id.clone(),
                                        cx,
                                    );
                                    note.dismiss(window, cx);
                                })),
                        ),
                )
                .into_any_element()
        })
}

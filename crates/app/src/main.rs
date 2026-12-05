#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::TitleBar;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::component::sidebar::{Sidebar, SidebarMenu, SidebarMenuItem};
use gpui_kit::*;
use rust_i18n::t;

rust_i18n::i18n!("../../locales", fallback = "en");

mod assets;
mod discover;
mod images;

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
    last_crash: Option<String>,
    page: Page,
    discover: Entity<discover::Discover>,
}

impl Shell {
    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let items = Page::ALL.map(|page| {
            SidebarMenuItem::new(page.label())
                .icon(page.icon())
                .active(self.page == page)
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
            _ => div()
                .p_4()
                .child(t!("nav.coming").to_string())
                .into_any_element(),
        }
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let crash_banner = self.last_crash.as_ref().map(|message| {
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
            .child(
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
            gpui_kit::open_window(options, cx, |window, cx| {
                let images = cx.new(images::Images::new);
                let discover = cx.new(|cx| discover::Discover::new(images, window, cx));
                cx.new(|_| Shell {
                    logs_dir,
                    last_crash,
                    page: Page::Discover,
                    discover,
                })
            })
            .expect("failed to open window");
        });
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::*;
use rust_i18n::t;

rust_i18n::i18n!("../../locales", fallback = "en");

mod spike;

struct Shell {
    logs_dir: Option<PathBuf>,
    last_crash: Option<String>,
    discover: Entity<spike::Discover>,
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
            .children(crash_banner)
            .child(div().flex_1().child(self.discover.clone()))
    }
}

/// Sets up logging; the app still runs if that fails.
fn init_logging() -> Option<PathBuf> {
    let logs_dir = match ksamods_store::paths::logs_dir() {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("{}", t!("error.no_app_dir", error = error));
            return None;
        }
    };
    if let Err(error) = ksamods_store::logging::init(&logs_dir, "ksamods-desktop") {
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
        .and_then(ksamods_store::logging::take_last_crash);
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        "ksamods-desktop starting"
    );

    gpui_kit::application().run(move |cx| {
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
            titlebar: Some(TitlebarOptions {
                title: Some(t!("app.title").to_string().into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            let discover = cx.new(|cx| spike::Discover::new(window, cx));
            cx.new(|_| Shell {
                logs_dir,
                last_crash,
                discover,
            })
        })
        .expect("failed to open window");
    });
}

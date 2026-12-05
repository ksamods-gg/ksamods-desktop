//! ksamods-desktop's own updates (M6): a quiet check at start, and from
//! Settings a check, and a download that starts the installer and quits.

use gpui_kit::component::WindowExt;
use gpui_kit::component::notification::Notification;
use gpui_kit::*;
use ksamods_ops::app_update::{self, AppRelease};
use ksamods_ops::text;
use rust_i18n::t;

#[derive(Default)]
pub struct Updates {
    pub checking: bool,
    /// A newer release, once a check found one.
    pub release: Option<AppRelease>,
    pub installing: bool,
}

impl Global for Updates {}

pub fn get(cx: &App) -> &Updates {
    cx.global::<Updates>()
}

fn set(cx: &mut App, change: impl FnOnce(&mut Updates)) {
    let mut now = std::mem::take(cx.global_mut::<Updates>());
    change(&mut now);
    // set_global, so pages observing Updates redraw.
    cx.set_global(now);
}

/// Looks for a newer release. `manual` also says when there's none or the
/// check failed; the start-up check speaks only about a newer release.
pub fn check(manual: bool, window: &mut Window, cx: &mut App) {
    set(cx, |u| u.checking = true);
    let task = cx.background_spawn(async { app_update::check(&app_update::kind()) });
    window
        .spawn(cx, async move |cx| {
            let result = task.await;
            let _ = cx.update(|window, cx| {
                let note = match &result {
                    Ok(Some(r)) => Some(
                        Notification::new()
                            .message(t!("self_update.found", version = r.version).to_string()),
                    ),
                    Ok(None) => manual.then(|| {
                        let version = env!("CARGO_PKG_VERSION");
                        Notification::success(
                            t!("self_update.current", version = version).to_string(),
                        )
                    }),
                    Err(e) => {
                        tracing::warn!(error = %e, "update check failed");
                        manual.then(|| Notification::error(text::error(e)))
                    }
                };
                if let Some(note) = note {
                    window.push_notification(note, cx);
                }
                set(cx, |u| {
                    u.checking = false;
                    if let Ok(release) = result {
                        u.release = release;
                    }
                });
            });
        })
        .detach();
}

/// Downloads the new version, starts its installer and quits.
pub fn install(window: &mut Window, cx: &mut App) {
    let Some(release) = get(cx).release.clone() else {
        return;
    };
    let Some(asset) = release.asset.clone() else {
        return;
    };
    set(cx, |u| u.installing = true);
    let task = cx.background_spawn(async move {
        let kind = app_update::kind();
        let file = app_update::download(&release, &asset)?;
        app_update::install(&kind, &file)
    });
    window
        .spawn(cx, async move |cx| {
            let result = task.await;
            let _ = cx.update(|window, cx| match result {
                Ok(()) => cx.quit(),
                Err(e) => {
                    tracing::error!(error = %e, "self-update failed");
                    window.push_notification(Notification::error(text::error(&e)), cx);
                    set(cx, |u| u.installing = false);
                }
            });
        })
        .detach();
}

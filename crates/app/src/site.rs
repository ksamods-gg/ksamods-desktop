//! ksamods.gg in the app (M18, M19): every mod's rating, the player's own
//! ratings and follows, and their notifications. Fetched at start, every 15
//! minutes, and after each change made here.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gpui_kit::component::WindowExt;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ksamods_ops::share;
use ksamods_ops::site::{self, Rating, Review};
use ksamods_ops::text;
use rust_i18n::t;

#[derive(Default)]
pub struct Site {
    /// By mod id.
    pub ratings: Rc<BTreeMap<String, Rating>>,
    /// The player's own ratings, by mod id.
    pub mine: BTreeMap<String, Review>,
    /// Mod ids the player follows.
    pub follows: BTreeSet<String>,
    pub notifications: Vec<site::Notification>,
}

impl Global for Site {}

impl Site {
    pub fn unread(&self) -> usize {
        self.notifications.iter().filter(|n| !n.read).count()
    }
}

pub fn get(cx: &App) -> &Site {
    cx.global::<Site>()
}

/// The player's own ratings, follows and notifications.
type Account = (
    BTreeMap<String, Review>,
    BTreeSet<String>,
    Vec<site::Notification>,
);

/// What one fetch brought; a part that failed keeps what was there.
struct Fetched {
    ratings: Option<BTreeMap<String, Rating>>,
    signed_in: Option<Account>,
}

fn fetch() -> Fetched {
    let ratings = site::ratings()
        .inspect_err(|e| tracing::warn!(error = %e, "couldn't load ratings"))
        .ok();
    let signed_in = share::signed_in()
        .then(|| {
            let mine = site::reviews()?;
            let follows = site::follows()?
                .into_iter()
                .filter(|f| f.kind == "mod")
                .map(|f| f.id)
                .collect();
            Ok::<_, ksamods_ops::Error>((mine, follows, site::notifications()?))
        })
        .and_then(|r| {
            r.inspect_err(|e| tracing::warn!(error = %e, "couldn't load the account"))
                .ok()
        });
    Fetched { ratings, signed_in }
}

/// Fetches it all again in the background.
pub fn refresh(cx: &mut App) {
    let task = cx.background_spawn(async { fetch() });
    cx.spawn(async move |cx| {
        let fetched = task.await;
        cx.update(|cx| {
            let mut now = std::mem::take(cx.global_mut::<Site>());
            if let Some(ratings) = fetched.ratings {
                now.ratings = Rc::new(ratings);
            }
            match fetched.signed_in {
                Some((mine, follows, notifications)) => {
                    (now.mine, now.follows, now.notifications) = (mine, follows, notifications);
                }
                // Signed out since: forget what was the account's.
                None if !share::signed_in() => {
                    (now.mine, now.follows, now.notifications) = Default::default();
                }
                None => {}
            }
            // set_global, so pages observing Site redraw.
            cx.set_global(now);
        });
    })
    .detach();
}

/// Sets up the global and keeps it fresh: every 15 minutes, and as soon as
/// the site pushes a notification while signed in.
pub fn start(cx: &mut App) {
    cx.set_global(Site::default());
    cx.spawn(async move |cx| {
        loop {
            cx.update(refresh);
            cx.background_executor()
                .timer(Duration::from_secs(15 * 60))
                .await;
        }
    })
    .detach();
    let pushed = listen();
    cx.spawn(async move |cx| {
        loop {
            // ponytail: checks the listener every 2 seconds; an async channel
            // if that ever shows up.
            cx.background_executor().timer(Duration::from_secs(2)).await;
            if pushed.try_iter().count() > 0 {
                cx.update(refresh);
            }
        }
    })
    .detach();
}

/// A thread that stays connected to the site's live notifications while
/// signed in and reconnects when the line drops. Each message on the
/// channel asks for a refresh.
fn listen() -> mpsc::Receiver<()> {
    let (send, receive) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("ksamods.gg live".into())
        .spawn(move || {
            let mut wait = Duration::from_secs(30);
            loop {
                if share::signed_in() {
                    let started = std::time::Instant::now();
                    let notified = || {
                        let _ = send.send(());
                    };
                    if let Err(e) = site::listen(&notified, &|| !share::signed_in()) {
                        tracing::info!(error = %e, "live notifications dropped");
                    }
                    // What was sent while away isn't replayed.
                    notified();
                    // A line that held a while starts over; one that keeps
                    // failing is tried less often, up to every 10 minutes.
                    wait = if started.elapsed() > Duration::from_secs(300) {
                        Duration::from_secs(30)
                    } else {
                        (wait * 2).min(Duration::from_secs(600))
                    };
                }
                std::thread::sleep(wait);
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "couldn't start live notifications");
    }
    receive
}

/// Runs `work` in the background after signing in if needed, then says how
/// it went and refreshes.
fn signed_in_run(
    window: &mut Window,
    cx: &mut App,
    work: impl FnOnce() -> Result<String, ksamods_ops::Error> + Send + 'static,
) {
    if !share::signed_in() {
        crate::share_dialog::sign_in(window, cx, move |window, cx| {
            signed_in_run(window, cx, work)
        });
        return;
    }
    let task = cx.background_spawn(async move { work() });
    window
        .spawn(cx, async move |cx| {
            let result = task.await;
            let _ = cx.update(|window, cx| {
                let note = match result {
                    Ok(done) => Notification::success(done),
                    Err(e) => Notification::error(text::error(&e)),
                };
                window.push_notification(note, cx);
                refresh(cx);
            });
        })
        .detach();
}

/// Asks for a rating of `id` from 1 to 5 and a short review, then sends it.
pub fn ask_rating(id: String, name: String, window: &mut Window, cx: &mut App) {
    let old = get(cx).mine.get(&id).cloned();
    let stars = cx.new(|_| old.as_ref().map_or(0, |r| r.rating));
    let review = cx.new(|cx| {
        let mut s =
            InputState::new(window, cx).placeholder(t!("site.review_placeholder").to_string());
        if let Some(body) = old.as_ref().and_then(|r| r.body.clone()) {
            s.set_value(body, window, cx);
        }
        s
    });
    let had = old.is_some();
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let chosen = *stars.read(cx);
        let theme = cx.theme().clone();
        let row = h_flex().gap_1().children((1..=5u8).map(|n| {
            let stars = stars.clone();
            Button::new(("star", n as usize))
                .ghost()
                .label(if n <= chosen { "★" } else { "☆" })
                .text_color(if n <= chosen {
                    theme.warning
                } else {
                    theme.muted_foreground
                })
                .on_click(move |_, window, cx| {
                    stars.update(cx, |s, _| *s = n);
                    window.refresh();
                })
        }));
        let (stars, review, id, id2) = (stars.clone(), review.clone(), id.clone(), id.clone());
        alert
            .title(t!("site.rate_title", name = name).to_string())
            .child(v_flex().gap_3().child(row).child(Input::new(&review)))
            .confirm()
            .ok_text(t!("site.rate_ok").to_string())
            .when(had, |alert| {
                alert
                    .cancel_text(t!("site.rate_remove").to_string())
                    .on_cancel(move |_, window, cx| {
                        let id = id2.clone();
                        signed_in_run(window, cx, move || {
                            site::unrate(&id)?;
                            Ok(t!("site.unrated", id = id).to_string())
                        });
                        true
                    })
            })
            .on_ok(move |_, window, cx| {
                let n = *stars.read(cx);
                if n == 0 {
                    return false;
                }
                let body = review.read(cx).value().trim().to_string();
                let id = id.clone();
                signed_in_run(window, cx, move || {
                    site::rate(&id, n, (!body.is_empty()).then_some(body.as_str()))?;
                    Ok(t!("site.rated", id = id, stars = n).to_string())
                });
                true
            })
    });
}

pub fn toggle_follow(id: String, window: &mut Window, cx: &mut App) {
    let following = get(cx).follows.contains(&id);
    signed_in_run(window, cx, move || {
        if following {
            site::unfollow("mod", &id)?;
            Ok(t!("site.unfollowed", id = id).to_string())
        } else {
            site::follow("mod", &id)?;
            Ok(t!("site.followed", id = id).to_string())
        }
    });
}

/// The notifications, newest first; each opens on the site. Opening the
/// list marks them read.
pub fn show_notifications(window: &mut Window, cx: &mut App) {
    // Which were new when the list opened: marking them read redraws it.
    let new: BTreeSet<String> = get(cx)
        .notifications
        .iter()
        .filter(|n| !n.read)
        .map(|n| n.id.clone())
        .collect();
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let site = get(cx);
        let theme = cx.theme().clone();
        let rows = site.notifications.iter().enumerate().map(|(i, n)| {
            let url = n.url.clone();
            let date = n.created_at.clone().unwrap_or_default();
            h_flex()
                .id(("notification", i))
                .gap_3()
                .px_2()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .hover(|s| s.bg(theme.list_hover))
                .on_click(move |_, _, cx| cx.open_url(&url))
                .child(
                    div()
                        .w(px(8.))
                        .h(px(8.))
                        .rounded_full()
                        .when(new.contains(&n.id), |d| d.bg(theme.primary)),
                )
                .child(div().flex_1().min_w_0().truncate().child(n.text()))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(date.get(..10).unwrap_or(&date).to_string()),
                )
        });
        let empty = site.notifications.is_empty().then(|| {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(t!("site.no_notifications").to_string())
        });
        alert
            .title(t!("site.notifications").to_string())
            .width(px(520.))
            .child(
                v_flex()
                    .id("notifications")
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .children(rows)
                    .children(empty),
            )
            .ok_text(t!("app.dismiss").to_string())
    });
    if get(cx).unread() > 0 {
        let task = cx.background_spawn(async { site::read_notifications() });
        cx.spawn(async move |cx| {
            if task.await.is_ok() {
                cx.update(refresh);
            }
        })
        .detach();
    }
}

/// "★ 4.3 (12)" for a rated mod.
pub fn stars(rating: &Rating) -> String {
    format!("★ {:.1} ({})", rating.average, rating.count)
}

/// Keeps `instance` on the account and shares it on a public page, then
/// copies the page's address.
pub fn share(instance: String, window: &mut Window, cx: &mut App) {
    if !share::signed_in() {
        crate::share_dialog::sign_in(window, cx, move |window, cx| share(instance, window, cx));
        return;
    }
    let task = cx.background_spawn(async move {
        let name = site::push(Some(&instance))?;
        site::share(&name).map(|s| (name, s))
    });
    window
        .spawn(cx, async move |cx| {
            let result = task.await;
            let _ = cx.update(|window, cx| {
                let note = match result {
                    Ok((name, shared)) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(shared.url.clone()));
                        Notification::success(
                            t!("site.shared_copied", name = name, url = shared.url).to_string(),
                        )
                    }
                    Err(e) => Notification::error(text::error(&e)),
                };
                window.push_notification(note, cx);
            });
        })
        .detach();
}

/// A `ksamods://instance/<id>` link: what the shared instance holds, then
/// a new instance from it once the player says so.
pub fn open_shared(
    tasks: Entity<crate::tasks::Tasks>,
    id: String,
    window: &mut Window,
    cx: &mut App,
) {
    let task = cx.background_spawn(async move { site::shared_instance(&id) });
    window
        .spawn(cx, async move |cx| {
            let result = task.await;
            let _ = cx.update(|window, cx| match result {
                Err(e) => window.push_notification(Notification::error(text::error(&e)), cx),
                Ok(shared) => {
                    let mods = shared.data.mods.mods.len();
                    let loader = shared
                        .data
                        .loader
                        .as_ref()
                        .map(|l| format!("{} {}", l.id, l.version))
                        .unwrap_or_else(|| t!("instances.loader_automatic").to_string());
                    let owner = shared.owner.clone().unwrap_or_default();
                    let text = t!(
                        "site.get_shared_text",
                        owner = owner,
                        count = mods,
                        loader = loader
                    )
                    .to_string();
                    let list = shared
                        .data
                        .mods
                        .mods
                        .iter()
                        .map(|m| format!("{} {}", m.id, m.version))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let title = t!("site.get_shared_title", name = shared.name).to_string();
                    window.open_alert_dialog(cx, move |alert, _, cx| {
                        let theme = cx.theme().clone();
                        let (tasks, shared) = (tasks.clone(), shared.clone());
                        alert
                            .title(title.clone())
                            .description(text.clone())
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(list.clone()),
                            )
                            .confirm()
                            .ok_text(t!("site.get_shared_ok").to_string())
                            .on_ok(move |_, _, cx| {
                                crate::actions::get_shared(&tasks, shared.clone(), cx);
                                true
                            })
                    });
                }
            });
        })
        .detach();
}

/// The instances kept on the account (M20), each with Get, which makes a
/// new instance from it, Share or Stop sharing, and Delete.
pub fn show_kept(tasks: Entity<crate::tasks::Tasks>, window: &mut Window, cx: &mut App) {
    if !share::signed_in() {
        crate::share_dialog::sign_in(window, cx, move |window, cx| show_kept(tasks, window, cx));
        return;
    }
    let task = cx.background_spawn(async { site::kept() });
    window
        .spawn(cx, async move |cx| {
            let result = task.await;
            let _ = cx.update(|window, cx| match result {
                Err(e) => window.push_notification(Notification::error(text::error(&e)), cx),
                Ok(kept) => window.open_alert_dialog(cx, move |alert, _, cx| {
                    let theme = cx.theme().clone();
                    let rows = kept.iter().enumerate().map(|(i, k)| {
                        let date = k.updated_at.clone().unwrap_or_default();
                        let (get, forget) = (k.name.clone(), k.name.clone());
                        let (sharing, shared) = (k.name.clone(), k.shared.is_some());
                        let tasks = tasks.clone();
                        h_flex()
                            .gap_2()
                            .py_1()
                            .child(div().flex_1().min_w_0().truncate().child(k.name.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(date.get(..10).unwrap_or(&date).to_string()),
                            )
                            .child(
                                Button::new(("get", i))
                                    .small()
                                    .label(t!("site.kept_get").to_string())
                                    .on_click(move |_, window, cx| {
                                        crate::actions::sync_pull(&tasks, get.clone(), cx);
                                        window.close_dialog(cx);
                                    }),
                            )
                            .child(
                                Button::new(("share", i))
                                    .small()
                                    .ghost()
                                    .label(if shared {
                                        t!("site.unshare").to_string()
                                    } else {
                                        t!("site.share_short").to_string()
                                    })
                                    .on_click(move |_, window, cx| {
                                        let name = sharing.clone();
                                        if shared {
                                            signed_in_run(window, cx, move || {
                                                site::unshare(&name)?;
                                                Ok(t!("site.unshared", name = name).to_string())
                                            });
                                        } else {
                                            share(name, window, cx);
                                        }
                                        window.close_dialog(cx);
                                    }),
                            )
                            .child(
                                Button::new(("forget", i))
                                    .small()
                                    .ghost()
                                    .label(t!("site.kept_delete").to_string())
                                    .on_click(move |_, window, cx| {
                                        let name = forget.clone();
                                        signed_in_run(window, cx, move || {
                                            site::forget(&name)?;
                                            Ok(t!("site.forgot", name = name).to_string())
                                        });
                                        window.close_dialog(cx);
                                    }),
                            )
                    });
                    let empty = kept.is_empty().then(|| {
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(t!("site.none_kept").to_string())
                    });
                    alert
                        .title(t!("site.kept_title").to_string())
                        .description(t!("site.kept_hint").to_string())
                        .width(px(520.))
                        .child(v_flex().children(rows).children(empty))
                        .ok_text(t!("app.dismiss").to_string())
                }),
            });
        })
        .detach();
}

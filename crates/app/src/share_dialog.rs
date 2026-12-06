//! Sharing a vehicle or save through ksamods.gg from the instance's Saves &
//! vehicles tab (M8): sign in when needed, show what it needs, ask for the
//! listing fields, then upload and publish as a task.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, WindowExt, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ksamods_ops::ksamods_index::{MAX_AGE, Policy};
use ksamods_ops::share::{self, NewListing, Prepared};
use ksamods_ops::user_data::Kind;
use ksamods_ops::{shared, text};
use rust_i18n::t;

use crate::tasks::Tasks;

/// Shares `name`, signing in first when there's no sign-in yet.
pub fn share(
    tasks: Entity<Tasks>,
    instance: String,
    kind: Kind,
    name: String,
    window: &mut Window,
    cx: &mut App,
) {
    if !share::signed_in() {
        sign_in(window, cx, move |window, cx| {
            share(tasks, instance, kind, name, window, cx)
        });
        return;
    }
    let work = cx.background_spawn({
        let (instance, name) = (instance.clone(), name.clone());
        async move {
            let prepared = share::prepare(Some(&instance), kind, &name)?;
            // The ids already listed: typing one makes a new version of it.
            let listed: Vec<String> = shared::load(kind, Policy::IfOlderThan(MAX_AGE))
                .unwrap_or_default()
                .into_iter()
                .map(|l| l.id)
                .collect();
            Ok::<_, ksamods_ops::Error>((prepared, listed))
        }
    });
    window
        .spawn(cx, async move |cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| match result {
                Err(e) => window.push_notification(Notification::error(text::error(&e)), cx),
                Ok((prepared, _)) if prepared.name_problem.is_some() => {
                    let problem = prepared.name_problem.as_ref().expect("checked");
                    let line = t!(
                        "share.bad_name",
                        name = prepared.entry.name,
                        reason = text::name_problem(problem)
                    );
                    window.push_notification(Notification::error(line.to_string()), cx);
                }
                Ok((prepared, listed)) => open_form(tasks, kind, prepared, listed, window, cx),
            });
        })
        .detach();
}

/// The device sign-in (RFC 8628): opens the host's page, shows the code,
/// and waits for the player to confirm it there; then runs `then`.
pub(crate) fn sign_in(
    window: &mut Window,
    cx: &mut App,
    then: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let start = cx.background_spawn(async { share::sign_in_start() });
    window
        .spawn(cx, async move |cx| {
            let code = match start.await {
                Ok(code) => code,
                Err(e) => {
                    let _ = cx.update(|window, cx| {
                        window.push_notification(Notification::error(text::error(&e)), cx)
                    });
                    return;
                }
            };
            let cancelled = Arc::new(AtomicBool::new(false));
            let _ = cx.update(|window, cx| {
                cx.open_url(code.page());
                let (shown, page, flag) = (
                    code.user_code.clone(),
                    code.page().to_string(),
                    cancelled.clone(),
                );
                window.open_alert_dialog(cx, move |alert, _, cx| {
                    let flag = flag.clone();
                    alert
                        .title(t!("share.sign_in_title").to_string())
                        .description(t!("share.sign_in_text", page = page.clone()).to_string())
                        .child(
                            div()
                                .text_2xl()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().foreground)
                                .child(shown.clone()),
                        )
                        .ok_text(t!("share.sign_in_cancel").to_string())
                        .on_close(move |_, _, _| flag.store(true, Ordering::Relaxed))
                });
            });
            let wait = {
                let cancelled = cancelled.clone();
                cx.background_executor().spawn(async move {
                    share::sign_in_wait(&code, &|| cancelled.load(Ordering::Relaxed))
                })
            };
            let result = wait.await;
            let _ = cx.update(|window, cx| {
                if cancelled.load(Ordering::Relaxed) {
                    return;
                }
                window.close_dialog(cx);
                match result {
                    Ok(()) => {
                        let note = Notification::success(t!("share.signed_in").to_string());
                        window.push_notification(note, cx);
                        then(window, cx);
                    }
                    Err(e) => window.push_notification(Notification::error(text::error(&e)), cx),
                }
            });
        })
        .detach();
}

/// What the dialog asks for, and what it found.
struct Form {
    kind: Kind,
    prepared: Prepared,
    listed: Vec<String>,
    id: Entity<InputState>,
    summary: Entity<InputState>,
    license: Entity<InputState>,
    author: Entity<InputState>,
    error: Option<String>,
}

impl Form {
    fn value(input: &Entity<InputState>, cx: &App) -> String {
        input.read(cx).value().trim().to_string()
    }

    /// The listing to add a version to, or the fields of a new one.
    fn read(&self, cx: &App) -> Result<(Option<String>, Option<NewListing>), String> {
        let id = Self::value(&self.id, cx);
        if id.is_empty() {
            return Err(t!("share.form_need_id").to_string());
        }
        if let Some(existing) = self.listed.iter().find(|l| l.eq_ignore_ascii_case(&id)) {
            return Ok((Some(existing.clone()), None));
        }
        let (summary, license, author) = (
            Self::value(&self.summary, cx),
            Self::value(&self.license, cx),
            Self::value(&self.author, cx),
        );
        if summary.is_empty() || license.is_empty() || author.is_empty() {
            return Err(t!("share.form_need_fields").to_string());
        }
        Ok((
            None,
            Some(NewListing {
                id,
                name: self.prepared.entry.name.clone(),
                authors: vec![author],
                summary,
                license,
                ..Default::default()
            }),
        ))
    }
}

fn open_form(
    tasks: Entity<Tasks>,
    kind: Kind,
    prepared: Prepared,
    listed: Vec<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let input = |value: String, key: &str, window: &mut Window, cx: &mut App| {
        let placeholder = t!(key).to_string();
        cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(placeholder);
            s.set_value(value, window, cx);
            s
        })
    };
    let slug: String = prepared
        .entry
        .name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let form = cx.new(|cx| Form {
        kind,
        listed,
        id: input(slug, "share.form_id", window, cx),
        summary: input(String::new(), "share.form_abstract", window, cx),
        license: input("CC-BY-4.0".into(), "share.form_license", window, cx),
        author: input(String::new(), "share.form_author", window, cx),
        error: None,
        prepared,
    });
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let f = form.read(cx);
        let theme = cx.theme().clone();
        let muted = |text: String| {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let needs = if f.prepared.needs.is_empty() {
            t!("share.needs_none").to_string()
        } else {
            f.prepared
                .needs
                .iter()
                .map(|n| match &n.min {
                    Some(min) => format!("{} ≥ {min}", n.id),
                    None => n.id.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let title = t!("share.form_title", name = f.prepared.entry.name).to_string();
        let body = v_flex()
            .gap_3()
            .child(muted(t!("share.form_needs", mods = needs).to_string()))
            .children(f.prepared.ambiguous.iter().map(|(id, mods)| {
                muted(t!("share.form_ambiguous", id = id, mods = mods.join(", ")).to_string())
            }))
            .when(!f.prepared.extra_files.is_empty(), |c| {
                c.child(muted(
                    t!(
                        "share.form_extra",
                        files = f.prepared.extra_files.join(", ")
                    )
                    .to_string(),
                ))
            })
            .child(Input::new(&f.id))
            .child(muted(t!("share.form_id_hint").to_string()))
            .child(Input::new(&f.summary))
            .child(Input::new(&f.license))
            .child(Input::new(&f.author))
            .children(
                f.error
                    .clone()
                    .map(|e| div().text_sm().text_color(theme.danger).child(e)),
            );
        let (form, tasks) = (form.clone(), tasks.clone());
        alert
            .title(title)
            .width(px(520.))
            .child(body)
            .confirm()
            .ok_text(t!("share.form_ok").to_string())
            .on_ok(move |_, window, cx| {
                let read = form.read(cx).read(cx);
                match read {
                    Err(e) => {
                        form.update(cx, |f, _| f.error = Some(e));
                        window.refresh();
                        false
                    }
                    Ok((listing, new)) => {
                        let f = form.read(cx);
                        run(&tasks, f.kind, f.prepared.clone(), listing, new, cx);
                        true
                    }
                }
            })
    });
}

/// Uploads, then publishes when the host's checks pass, as a task.
fn run(
    tasks: &Entity<Tasks>,
    kind: Kind,
    prepared: Prepared,
    listing: Option<String>,
    new: Option<NewListing>,
    cx: &mut App,
) {
    let title = t!("tasks.share", name = prepared.entry.name).to_string();
    tasks.update(cx, |tasks, cx| {
        tasks.run(
            title,
            String::new(),
            true,
            move |say| {
                let fail = |e: ksamods_ops::Error| text::error(&e);
                let upload =
                    share::upload(&prepared, &prepared.needs, listing.as_deref()).map_err(fail)?;
                for c in upload.checks.iter().filter(|c| !c.passed) {
                    say(
                        format!("{}: {}", c.name, c.message.as_deref().unwrap_or("")),
                        true,
                    );
                }
                if upload.checks.iter().any(|c| !c.passed) {
                    return Err(t!("share.checks_failed").to_string());
                }
                let version = upload
                    .version
                    .clone()
                    .ok_or_else(|| t!("share.need_version").to_string())?;
                let done = share::publish(&upload.upload, &version, new.as_ref()).map_err(fail)?;
                Ok(t!(
                    "share.published",
                    id = done.id,
                    version = done.version,
                    page = share::page(kind, &done.id)
                )
                .to_string())
            },
            cx,
        )
    });
}

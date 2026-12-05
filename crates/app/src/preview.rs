//! A plan shown before it runs: its steps, notes and download size in a
//! dialog. Nothing changes until the user confirms.

use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, WindowExt, v_flex};
use gpui_kit::*;
use ksamods_ops::ksamods_core::model::Index;
use ksamods_ops::ksamods_core::resolve::{Plan, Step};
use ksamods_ops::{size_text, text};
use rust_i18n::t;

/// What the dialog says.
pub struct Words {
    pub title: String,
    pub ok: String,
    /// The toast when the plan has nothing to do; `None` shows the dialog
    /// anyway (a pack update that only records the new version).
    pub nothing: Option<String>,
}

/// Makes the plan off the UI thread with `plan`, then shows it. A blocked
/// plan becomes an error toast; `run` starts the change on confirm.
pub fn show(
    window: &mut Window,
    cx: &mut App,
    words: Words,
    plan: impl FnOnce() -> Result<(Plan, Index), String> + Send + 'static,
    run: impl Fn(&mut App) + 'static,
) {
    let task = cx.background_spawn(async move { plan() });
    window
        .spawn(cx, async move |cx| {
            let result = task.await;
            let _ = cx.update(|window, cx| match result {
                Err(e) => window.push_notification(Notification::error(e), cx),
                Ok((plan, _)) if !plan.can_run() => {
                    let blockers: Vec<String> = plan.blockers.iter().map(text::blocker).collect();
                    window.push_notification(Notification::error(blockers.join("\n")), cx)
                }
                Ok((plan, _)) if plan.steps.is_empty() && words.nothing.is_some() => {
                    let nothing = words.nothing.unwrap_or_default();
                    window.push_notification(Notification::success(nothing), cx)
                }
                Ok((plan, index)) => open(window, cx, words, &plan, &index, run),
            });
        })
        .detach();
}

fn open(
    window: &mut Window,
    cx: &mut App,
    words: Words,
    plan: &Plan,
    index: &Index,
    run: impl Fn(&mut App) + 'static,
) {
    let (lines, download) = lines(plan, index);
    let run = std::rc::Rc::new(run);
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let (muted, fg) = (cx.theme().muted_foreground, cx.theme().foreground);
        let body = v_flex()
            .id("plan")
            .max_h(px(320.))
            .gap_1()
            .children(lines.iter().map(|(line, note)| {
                div()
                    .text_sm()
                    .text_color(if *note { muted } else { fg })
                    .child(line.clone())
            }))
            .children((download > 0).then(|| {
                div()
                    .pt_2()
                    .text_sm()
                    .text_color(muted)
                    .child(t!("plan.download_size", size = size_text(download)).to_string())
            }))
            .overflow_y_scrollbar();
        let run = run.clone();
        alert
            .title(words.title.clone())
            .description(body)
            .show_cancel(true)
            .ok_text(words.ok.clone())
            .on_ok(move |_, _, cx| {
                run(cx);
                true
            })
    });
}

/// The plan as lines, (text, is a note), and the download size.
fn lines(plan: &Plan, index: &Index) -> (Vec<(String, bool)>, u64) {
    let mut download = 0;
    let mut lines: Vec<(String, bool)> = plan
        .steps
        .iter()
        .map(|step| {
            if let Step::Install { id, version, .. } = step
                && let Some(r) = index
                    .listing(id)
                    .and_then(|l| l.releases.iter().find(|r| r.version == *version))
            {
                download += r.download.size;
            }
            (text::step(step), false)
        })
        .collect();
    lines.extend(plan.notes.iter().map(|n| (text::note(n), true)));
    (lines, download)
}

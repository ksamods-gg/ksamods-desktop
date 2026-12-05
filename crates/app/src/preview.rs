//! A plan shown before it runs: its steps, notes and download size in a
//! dialog. Nothing changes until the user confirms.

use gpui_kit::assets::IconName;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::tag::{Tag, TagVariant};
use gpui_kit::component::{ActiveTheme, Icon, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ksamods_ops::ksamods_core::model::Index;
use ksamods_ops::ksamods_core::resolve::{Note, Plan, Step};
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
    let rows = rows(plan, index);
    let (download, disk) = sizes(plan, index);
    // A loader note is information; the rest are things to look at.
    let notes: Vec<(String, bool)> = plan
        .notes
        .iter()
        .map(|n| (text::note(n), !matches!(n, Note::NeedsLoader { .. })))
        .collect();
    let risky = plan.steps.iter().any(|s| {
        matches!(
            s,
            Step::Remove { .. }
                | Step::Install {
                    replaces: Some(_),
                    ..
                }
        )
    });
    let compat_unknown = plan
        .notes
        .iter()
        .any(|n| matches!(n, Note::CompatUnknown { .. }));
    let run = std::rc::Rc::new(run);
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let theme = cx.theme().clone();
        let check = |icon: IconName, color: Hsla, text: String| {
            h_flex()
                .gap_2()
                .text_sm()
                .child(Icon::new(icon).text_color(color))
                .child(text)
        };
        let mut checks = vec![
            if compat_unknown {
                check(
                    IconName::TriangleAlert,
                    theme.warning,
                    t!("plan.check_compat_unknown").to_string(),
                )
            } else {
                check(
                    IconName::CircleCheck,
                    theme.success,
                    t!("plan.check_compat").to_string(),
                )
            },
            check(
                IconName::CircleCheck,
                theme.success,
                t!("plan.check_conflicts").to_string(),
            ),
        ];
        if risky {
            checks.push(check(
                IconName::Undo2,
                theme.muted_foreground,
                t!("plan.check_backup").to_string(),
            ));
        }
        let mut footer = Vec::new();
        if download > 0 {
            footer.push(t!("plan.to_download", size = size_text(download)).to_string());
        }
        if disk > 0 {
            footer.push(t!("plan.on_disk", size = size_text(disk)).to_string());
        }
        let body = v_flex()
            .id("plan")
            .max_h(px(420.))
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(t!("plan.nothing_until").to_string()),
            )
            .child(v_flex().children(rows.iter().enumerate().map(|(i, row)| {
                h_flex()
                    .gap_3()
                    .py_2()
                    .when(i > 0, |this| this.border_t_1().border_color(theme.border))
                    .child(
                        h_flex()
                            .size(px(36.))
                            .flex_none()
                            .justify_center()
                            .rounded_md()
                            .bg(theme.secondary)
                            .text_color(theme.muted_foreground)
                            .child(Icon::new(IconName::Package)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(row.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(theme.muted_foreground)
                                            .child(row.version.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(row.detail.clone()),
                            ),
                    )
                    .child(
                        Tag::secondary()
                            .outline()
                            .rounded_full()
                            .small()
                            .when(row.kind == Kind::Remove, |t| {
                                t.with_variant(TagVariant::Danger)
                            })
                            .child(row.kind.label()),
                    )
            })))
            .children((!notes.is_empty()).then(|| {
                v_flex().gap_1().children(notes.iter().map(|(n, warn)| {
                    div()
                        .text_sm()
                        .text_color(if *warn {
                            theme.warning
                        } else {
                            theme.muted_foreground
                        })
                        .child(n.clone())
                }))
            }))
            .child(
                v_flex()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .children(checks),
            )
            .children((!footer.is_empty()).then(|| {
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(footer.join(" · "))
            }))
            .overflow_y_scrollbar();
        let run = run.clone();
        alert
            .title(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.muted_foreground)
                            .child(t!("plan.kicker").to_string()),
                    )
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .child(words.title.clone()),
                    ),
            )
            .description(body)
            .show_cancel(true)
            .ok_text(words.ok.clone())
            .on_ok(move |_, _, cx| {
                run(cx);
                true
            })
    });
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Add,
    Update,
    Remove,
}

impl Kind {
    fn label(self) -> String {
        match self {
            Kind::Add => t!("plan.kind_add"),
            Kind::Update => t!("plan.kind_update"),
            Kind::Remove => t!("plan.kind_remove"),
        }
        .to_string()
    }
}

/// One mod in the plan, as the dialog shows it.
struct Row {
    name: String,
    version: String,
    /// "New · 543 KB download", "Required by X", "Was 0.4.1".
    detail: String,
    kind: Kind,
}

fn rows(plan: &Plan, index: &Index) -> Vec<Row> {
    plan.steps
        .iter()
        .map(|step| {
            let (id, version, replaces, why, kind) = match step {
                Step::Install {
                    id,
                    version,
                    replaces,
                    why,
                } => (
                    id,
                    version,
                    replaces.clone(),
                    why,
                    if replaces.is_some() {
                        Kind::Update
                    } else {
                        Kind::Add
                    },
                ),
                Step::Remove { id, version, why } => (id, version, None, why, Kind::Remove),
            };
            let listing = index.listing(id);
            let name = listing.map_or(id.clone(), |l| l.name().to_string());
            let size = listing
                .and_then(|l| l.releases.iter().find(|r| r.version == *version))
                .map(|r| r.download.size)
                .filter(|_| kind != Kind::Remove);
            let mut detail = Vec::new();
            match (kind, replaces) {
                (Kind::Update, Some(old)) => detail.push(t!("plan.was", version = old).to_string()),
                (Kind::Add, _) => detail.push(t!("plan.new").to_string()),
                _ => {}
            }
            if let Some(size) = size {
                detail.push(t!("plan.row_download", size = size_text(size)).to_string());
            }
            let reason = text::why(why);
            if !reason.is_empty() {
                detail.push(reason.trim_matches(|c| c == '(' || c == ')').to_string());
            }
            Row {
                name,
                version: version.clone(),
                detail: detail.join(" · "),
                kind,
            }
        })
        .collect()
}

/// What the plan downloads, and what it puts on disk.
fn sizes(plan: &Plan, index: &Index) -> (u64, u64) {
    let mut download = 0;
    let mut disk = 0;
    for step in &plan.steps {
        if let Step::Install { id, version, .. } = step
            && let Some(r) = index
                .listing(id)
                .and_then(|l| l.releases.iter().find(|r| r.version == *version))
        {
            download += r.download.size;
            disk += r.install_size.unwrap_or(0);
        }
    }
    (download, disk)
}

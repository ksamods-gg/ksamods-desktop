//! Operations that run in the background (installs, removals, launches),
//! what they've said so far, and how they ended. The Tasks page shows them;
//! the shell turns endings into toasts.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ksamods_ops::Event;
use rust_i18n::t;

/// How a task reports progress: a line, and whether it's a warning.
pub type Say<'a> = &'a (dyn Fn(String, bool) + Sync);

/// Turns ops events into lines for `say`.
pub fn events<'a>(say: Say<'a>) -> impl Fn(Event) + Sync + 'a {
    move |e| {
        if let Event::Progress { done, total, .. } = e {
            // ponytail: progress rides the line channel with a marker that
            // `run` turns back into a fraction; a second channel if anything
            // else ever needs to travel this way.
            if total > 0 {
                say(format!("{PROGRESS}{}", done as f32 / total as f32), false);
            }
            return;
        }
        if let Some((text, warning)) = ksamods_ops::text::event(&e) {
            say(text, warning)
        }
    }
}

/// Starts a `say` line that carries a download's progress, not text.
const PROGRESS: char = '\u{1}';

/// Adds what a task said to it: lines, and the newest progress.
fn take(task: &mut Task, said: Vec<(String, bool)>) {
    for (line, warning) in said {
        match line.strip_prefix(PROGRESS) {
            Some(p) => task.progress = p.parse::<f32>().ok().map(|p| p.min(1.)),
            None => task.lines.push((line, warning)),
        }
    }
}

pub enum State {
    Running,
    /// With what to tell the user.
    Done(String),
    Failed(String),
}

pub struct Task {
    id: usize,
    pub title: String,
    /// What the task is about, such as `launch:<instance>`, so the UI can
    /// tell whether one like it is running.
    pub key: String,
    pub lines: Vec<(String, bool)>,
    pub state: State,
    /// Show a toast when it succeeds, not only when it fails.
    pub announce: bool,
    /// From 0 to 1, while a download reports it.
    pub progress: Option<f32>,
    /// The mod a task is about, such as the one being installed.
    pub about: Option<String>,
    /// Unix seconds.
    pub started_at: u64,
    /// The instance and mod an install put in, for its toast's Undo.
    pub installed: Option<(String, String)>,
}

impl Task {
    /// The instance its key names (`mods:<instance>`, `launch:<instance>`).
    pub fn instance(&self) -> Option<&str> {
        self.key
            .split_once(':')
            .map(|(_, i)| i)
            .filter(|i| !i.is_empty())
    }
}

/// A task ended.
pub struct Finished {
    pub title: String,
    pub ok: bool,
    pub message: String,
    pub announce: bool,
    /// The instance and mod a successful install put in.
    pub installed: Option<(String, String)>,
}

impl EventEmitter<Finished> for Tasks {}

#[derive(Default)]
pub struct Tasks {
    list: Vec<Task>,
    next_id: usize,
}

impl Tasks {
    /// Runs `work` on a background thread. It reports through `say` and
    /// returns what to tell the user, or the error.
    pub fn run<F>(
        &mut self,
        title: String,
        key: String,
        announce: bool,
        work: F,
        cx: &mut Context<Self>,
    ) where
        F: FnOnce(Say) -> Result<String, String> + Send + 'static,
    {
        let id = self.next_id;
        self.next_id += 1;
        self.list.push(Task {
            id,
            title,
            key,
            lines: Vec::new(),
            state: State::Running,
            announce,
            progress: None,
            about: None,
            started_at: now(),
            installed: None,
        });
        cx.notify();

        let said: Arc<Mutex<Vec<(String, bool)>>> = Arc::default();
        let done = Arc::new(AtomicBool::new(false));
        let job = cx.background_spawn({
            let (said, done) = (said.clone(), done.clone());
            async move {
                let result = work(&|line, warning| said.lock().unwrap().push((line, warning)));
                done.store(true, Ordering::Release);
                result
            }
        });
        cx.spawn(async move |this, cx| {
            // ponytail: polls what the job said a few times a second; a
            // channel would push it, but nothing here needs it sooner.
            while !done.load(Ordering::Acquire) {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let lines: Vec<_> = said.lock().unwrap().drain(..).collect();
                if !lines.is_empty()
                    && this
                        .update(cx, |this, cx| {
                            if let Some(task) = this.get(id) {
                                take(task, lines);
                            }
                            cx.notify();
                        })
                        .is_err()
                {
                    return;
                }
            }
            let result = job.await;
            let lines: Vec<_> = said.lock().unwrap().drain(..).collect();
            let _ = this.update(cx, |this, cx| {
                let Some(task) = this.get(id) else { return };
                take(task, lines);
                let (ok, message) = match result {
                    Ok(m) => (true, m),
                    Err(e) => (false, e),
                };
                task.state = if ok {
                    State::Done(message.clone())
                } else {
                    State::Failed(message.clone())
                };
                let finished = Finished {
                    title: task.title.clone(),
                    ok,
                    message,
                    announce: task.announce,
                    installed: task.installed.clone().filter(|_| ok),
                };
                cx.emit(finished);
                cx.notify();
            });
        })
        .detach();
    }

    fn get(&mut self, id: usize) -> Option<&mut Task> {
        self.list.iter_mut().find(|t| t.id == id)
    }

    pub fn running(&self) -> usize {
        self.list
            .iter()
            .filter(|t| matches!(t.state, State::Running))
            .count()
    }

    /// Whether a task with this key is running.
    pub fn is_running(&self, key: &str) -> bool {
        self.list
            .iter()
            .any(|t| t.key.eq_ignore_ascii_case(key) && matches!(t.state, State::Running))
    }

    /// Marks the newest task as installing `id` into `instance`.
    pub fn installed(&mut self, installed: (String, String)) {
        if let Some(task) = self.list.last_mut() {
            task.installed = Some(installed);
        }
    }

    /// Marks the newest task as about `id`.
    pub fn about(&mut self, id: String) {
        if let Some(task) = self.list.last_mut() {
            task.about = Some(id);
        }
    }

    /// How far a running task about mod `id` (case-insensitive) is, when
    /// one runs: `Some(None)` while it can't tell.
    pub fn progress_of(&self, id: &str) -> Option<Option<f32>> {
        self.list
            .iter()
            .find(|t| {
                matches!(t.state, State::Running)
                    && t.about
                        .as_deref()
                        .is_some_and(|a| a.eq_ignore_ascii_case(id))
            })
            .map(|t| t.progress)
    }

    /// The running task with this key: its title, and how far along it is
    /// when that's known.
    pub fn running_for(&self, key: &str) -> Option<(String, Option<f32>)> {
        self.list
            .iter()
            .find(|t| t.key.eq_ignore_ascii_case(key) && matches!(t.state, State::Running))
            .map(|t| (t.title.clone(), t.progress))
    }

    fn clear_finished(&mut self, cx: &mut Context<Self>) {
        self.list.retain(|t| matches!(t.state, State::Running));
        cx.notify();
    }
}

/// Something the Tasks page asks the shell for.
pub struct BrowseMods;

impl EventEmitter<BrowseMods> for TasksPage {}

/// The Tasks page.
pub struct TasksPage {
    tasks: Entity<Tasks>,
    /// Tasks opened or closed by hand, against how they start.
    toggled: HashSet<usize>,
    _observe: Subscription,
}

impl TasksPage {
    pub fn new(tasks: Entity<Tasks>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&tasks, |_, _, cx| cx.notify());
        Self {
            tasks,
            toggled: HashSet::new(),
            _observe: observe,
        }
    }
}

/// Unix seconds now.
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// "just now", "2 min ago", "3 h ago".
fn ago(at: u64) -> String {
    let secs = now().saturating_sub(at);
    match secs {
        0..60 => t!("tasks.just_now").to_string(),
        60..3600 => t!("backup.ago_minutes", count = secs / 60).to_string(),
        _ => t!("backup.ago_hours", count = secs / 3600).to_string(),
    }
}

/// "TODAY", "YESTERDAY", "3 DAYS AGO".
// ponytail: days in UTC, as std has no local offset; a time crate would fix
// the evening edge if one is approved.
fn day_label(at: u64) -> String {
    match (now() / 86_400).saturating_sub(at / 86_400) {
        0 => t!("instances.today"),
        1 => t!("instances.yesterday"),
        days => t!("instances.days_ago", days = days),
    }
    .to_uppercase()
}

impl Render for TasksPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let tasks = self.tasks.read(cx);
        let has_finished = tasks.list.len() > tasks.running();
        let list: Vec<_> = tasks
            .list
            .iter()
            .rev()
            .map(|t| {
                (
                    t.id,
                    t.title.clone(),
                    t.instance().map(String::from),
                    t.started_at,
                    t.lines.clone(),
                    match &t.state {
                        State::Running => None,
                        State::Done(m) => Some((true, m.clone())),
                        State::Failed(e) => Some((false, e.clone())),
                    },
                    t.progress,
                )
            })
            .collect();
        let header = |cx: &mut Context<Self>, has_finished: bool| {
            crate::ui::page_header(
                t!("nav.tasks").to_string(),
                None,
                div().when(has_finished, |this| {
                    this.child(
                        Button::new("clear")
                            .label(t!("tasks.clear").to_string())
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.tasks.update(cx, |t, cx| t.clear_finished(cx))
                            })),
                    )
                }),
                cx,
            )
        };
        if list.is_empty() {
            return v_flex()
                .size_full()
                .px_6()
                .py_5()
                .child(header(cx, false))
                .child(
                    v_flex()
                        .flex_1()
                        .justify_center()
                        .items_center()
                        .gap_3()
                        .child(
                            h_flex()
                                .size(px(48.))
                                .justify_center()
                                .rounded_full()
                                .bg(theme.secondary)
                                .text_color(theme.muted_foreground)
                                .child(Icon::new(IconName::ListChecks)),
                        )
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(t!("tasks.none").to_string()),
                        )
                        .child(
                            div()
                                .max_w(px(420.))
                                .text_center()
                                .text_color(theme.muted_foreground)
                                .child(t!("tasks.none_hint").to_string()),
                        )
                        .child(
                            Button::new("browse")
                                .icon(IconName::Compass)
                                .label(t!("tasks.browse").to_string())
                                .outline()
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(BrowseMods))),
                        ),
                )
                .into_any_element();
        }
        let mut page = v_flex()
            .id("tasks")
            .size_full()
            .px_6()
            .py_5()
            .gap_3()
            .child(header(cx, has_finished))
            .overflow_y_scrollbar();
        let mut day = String::new();
        for (id, title, instance, started, lines, outcome, progress) in list {
            let label = day_label(started);
            if label != day {
                page = page.child(
                    div()
                        .pt_2()
                        .child(crate::ui::section_label(label.clone(), cx)),
                );
                day = label;
            }
            let running = outcome.is_none();
            let failed = matches!(outcome, Some((false, _)));
            let warned = lines.iter().any(|(_, w)| *w);
            let open = (running || failed || warned) != self.toggled.contains(&id);
            let status: AnyElement = match &outcome {
                None => Spinner::new().into_any_element(),
                Some((true, _)) => Icon::new(IconName::CircleCheck)
                    .text_color(theme.success)
                    .into_any_element(),
                Some((false, _)) => Icon::new(IconName::CircleX)
                    .text_color(theme.danger)
                    .into_any_element(),
            };
            let head = h_flex()
                .id(("task", id))
                .gap_3()
                .px_4()
                .py_3()
                .cursor_pointer()
                .child(status)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .children(instance.map(|i| Tag::secondary().outline().rounded_full().child(i)))
                .child(
                    div()
                        .w(px(90.))
                        .text_right()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(match progress.filter(|_| running) {
                            Some(p) => format!("{}%", (p * 100.) as u32),
                            None => ago(started),
                        }),
                )
                .child(
                    Icon::new(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .text_color(theme.muted_foreground),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.toggled.remove(&id) {
                        this.toggled.insert(id);
                    }
                    cx.notify();
                }));
            let body = open.then(|| {
                v_flex()
                    .gap_2()
                    .pl(px(52.))
                    .pr_4()
                    .pb_3()
                    .children(lines.iter().map(|(line, warning)| {
                        if *warning {
                            h_flex()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .border_1()
                                .border_color(theme.warning.opacity(0.4))
                                .bg(theme.warning.opacity(0.08))
                                .text_sm()
                                .text_color(theme.warning)
                                .child(Icon::new(IconName::TriangleAlert))
                                .child(div().flex_1().whitespace_normal().child(line.clone()))
                                .into_any_element()
                        } else {
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .whitespace_normal()
                                .child(line.clone())
                                .into_any_element()
                        }
                    }))
                    .children(outcome.as_ref().map(|(ok, text)| {
                        div()
                            .text_sm()
                            .whitespace_normal()
                            .text_color(if *ok { theme.foreground } else { theme.danger })
                            .child(text.clone())
                    }))
            });
            page = page.child(
                v_flex()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.border)
                    .child(head)
                    .children(body),
            );
        }
        page.into_any_element()
    }
}

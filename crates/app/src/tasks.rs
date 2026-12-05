//! Operations that run in the background (installs, removals, launches),
//! what they've said so far, and how they ended. The Tasks page shows them;
//! the shell turns endings into toasts.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme, Disableable, Icon, Sizable, h_flex, v_flex};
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
}

/// A task ended.
pub struct Finished {
    pub title: String,
    pub ok: bool,
    pub message: String,
    pub announce: bool,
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
            .any(|t| t.key == key && matches!(t.state, State::Running))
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
            .find(|t| t.key == key && matches!(t.state, State::Running))
            .map(|t| (t.title.clone(), t.progress))
    }

    fn clear_finished(&mut self, cx: &mut Context<Self>) {
        self.list.retain(|t| matches!(t.state, State::Running));
        cx.notify();
    }
}

/// The Tasks page.
pub struct TasksPage {
    tasks: Entity<Tasks>,
    _observe: Subscription,
}

impl TasksPage {
    pub fn new(tasks: Entity<Tasks>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&tasks, |_, _, cx| cx.notify());
        Self {
            tasks,
            _observe: observe,
        }
    }
}

impl Render for TasksPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let tasks = self.tasks.read(cx);
        if tasks.list.is_empty() {
            return v_flex()
                .size_full()
                .justify_center()
                .child(
                    Empty::new().header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child(t!("tasks.none").to_string()))
                            .description(
                                EmptyDescription::new().child(t!("tasks.none_hint").to_string()),
                            ),
                    ),
                )
                .into_any_element();
        }
        let has_finished = tasks.list.len() > tasks.running();
        let cards = tasks.list.iter().rev().map(|task| {
            let (status, outcome): (AnyElement, Option<(String, Hsla)>) = match &task.state {
                State::Running => (Spinner::new().small().into_any_element(), None),
                State::Done(m) => (
                    Icon::new(IconName::CircleCheck)
                        .text_color(theme.success)
                        .into_any_element(),
                    Some((m.clone(), theme.foreground)),
                ),
                State::Failed(e) => (
                    Icon::new(IconName::CircleX)
                        .text_color(theme.danger)
                        .into_any_element(),
                    Some((e.clone(), theme.danger)),
                ),
            };
            v_flex()
                .gap_1()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .child(
                    h_flex()
                        .gap_2()
                        .child(status)
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(task.title.clone()),
                        )
                        .children(matches!(task.state, State::Running).then(|| {
                            Tag::secondary()
                                .small()
                                .child(t!("tasks.running").to_string())
                        })),
                )
                .children(task.lines.iter().map(|(line, warning)| {
                    div()
                        .text_sm()
                        .text_color(if *warning {
                            theme.warning
                        } else {
                            theme.muted_foreground
                        })
                        .child(line.clone())
                }))
                .children(outcome.map(|(text, color)| {
                    div()
                        .text_sm()
                        .text_color(color)
                        .whitespace_normal()
                        .child(text)
                }))
        });
        v_flex()
            .id("tasks")
            .size_full()
            .p_4()
            .gap_3()
            .child(
                h_flex().justify_end().child(
                    Button::new("clear")
                        .label(t!("tasks.clear").to_string())
                        .ghost()
                        .small()
                        .disabled(!has_finished)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.tasks.update(cx, |t, cx| t.clear_finished(cx))
                        })),
                ),
            )
            .children(cards)
            .overflow_y_scrollbar()
            .into_any_element()
    }
}

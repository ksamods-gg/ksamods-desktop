//! Instances: pick one, see and change its mods, play it, read its logs.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::description_list::DescriptionList;
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::list::ListItem;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme, Disableable, Selectable, Sizable, h_flex, v_flex};
use gpui_kit::*;
use ksamods_ops::instances::{self, Listed};
use ksamods_ops::ksamods_game::logs;
use ksamods_ops::ksamods_store::instance::Instance;
use ksamods_ops::mods::Flag;
use rust_i18n::t;

use crate::actions;
use crate::tasks::{Finished, Tasks};

/// The last lines of a log worth showing.
const LOG_LINES: usize = 400;

#[derive(Clone, Copy, PartialEq)]
enum Tab_ {
    Mods,
    Log,
}

/// The loader's console output and the newest game log, as text.
struct Logs {
    output: Option<(PathBuf, String)>,
    game: Option<(PathBuf, String)>,
}

fn tail(path: &Path) -> Option<(PathBuf, String)> {
    let text = std::fs::read_to_string(path).ok()?;
    let lines: Vec<&str> = text.lines().collect();
    let tail = lines[lines.len().saturating_sub(LOG_LINES)..].join("\n");
    Some((path.to_path_buf(), tail))
}

fn read_logs(dir: &Path) -> Logs {
    let logs_dir = dir.join(logs::DIR);
    let newest_game_log = std::fs::read_dir(&logs_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("KittenSpaceAgency.")
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path());
    Logs {
        output: tail(&logs_dir.join("ksamods-launch.log")),
        game: newest_game_log.as_deref().and_then(tail),
    }
}

pub struct Instances {
    tasks: Entity<Tasks>,
    listed: Option<Listed>,
    error: Option<String>,
    selected: Option<String>,
    tab: Tab_,
    logs: Option<Logs>,
    new_name: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl Instances {
    pub fn new(tasks: Entity<Tasks>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new_name = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("instances.new_placeholder").to_string())
        });
        let subscriptions = vec![
            // Anything a task changed may show here.
            cx.subscribe(&tasks, |this, _, _: &Finished, cx| this.reload(cx)),
            cx.observe(&tasks, |_, _, cx| cx.notify()),
            cx.subscribe_in(&new_name, window, |this, _, e: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = e {
                    this.create(window, cx);
                }
            }),
        ];
        let mut this = Self {
            tasks,
            listed: None,
            error: None,
            selected: None,
            tab: Tab_::Mods,
            logs: None,
            new_name,
            _subscriptions: subscriptions,
        };
        this.reload(cx);
        this
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let task = cx.background_spawn(async { instances::list() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(listed) => {
                        let still_there = this
                            .selected
                            .as_ref()
                            .is_some_and(|s| listed.instances.iter().any(|i| i.name == *s));
                        if !still_there {
                            this.selected = listed
                                .active
                                .clone()
                                .or_else(|| listed.instances.first().map(|i| i.name.clone()));
                        }
                        this.listed = Some(listed);
                        this.error = None;
                    }
                    Err(e) => {
                        tracing::error!(error = %e, "couldn't list instances");
                        this.error = Some(ksamods_ops::text::error(&e));
                    }
                }
                if this.tab == Tab_::Log {
                    this.load_logs(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn selected(&self) -> Option<&Instance> {
        let name = self.selected.as_ref()?;
        self.listed
            .as_ref()?
            .instances
            .iter()
            .find(|i| i.name == *name)
    }

    fn load_logs(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.selected().map(|i| i.dir.clone()) else {
            return;
        };
        let task = cx.background_spawn(async move { read_logs(&dir) });
        cx.spawn(async move |this, cx| {
            let logs = task.await;
            let _ = this.update(cx, |this, cx| {
                this.logs = Some(logs);
                cx.notify();
            });
        })
        .detach();
    }

    fn select(&mut self, name: String, cx: &mut Context<Self>) {
        self.selected = Some(name);
        self.logs = None;
        if self.tab == Tab_::Log {
            self.load_logs(cx);
        }
        cx.notify();
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.new_name.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        self.new_name
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.selected = Some(name.clone());
        actions::create_instance(&self.tasks, name, cx);
    }

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.listed.as_ref().and_then(|l| l.active.clone());
        let items: Vec<ListItem> = self
            .listed
            .iter()
            .flat_map(|l| &l.instances)
            .enumerate()
            .map(|(i, inst)| {
                let name = inst.name.clone();
                let is_active = active.as_deref() == Some(name.as_str());
                ListItem::new(("instance", i))
                    .selected(self.selected.as_deref() == Some(name.as_str()))
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(div().flex_1().truncate().child(name.clone()))
                            .children(is_active.then(|| {
                                Tag::success()
                                    .small()
                                    .child(t!("instances.active").to_string())
                            })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.select(name.clone(), cx)))
            })
            .collect();
        v_flex()
            .w(px(220.))
            .h_full()
            .flex_shrink_0()
            .p_3()
            .gap_2()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                v_flex()
                    .id("instance-list")
                    .flex_1()
                    .gap_1()
                    .children(items)
                    .overflow_y_scrollbar(),
            )
            .child(Input::new(&self.new_name).small())
            .child(
                Button::new("create")
                    .icon(IconName::Plus)
                    .label(t!("instances.create").to_string())
                    .outline()
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| this.create(window, cx))),
            )
    }

    fn render_detail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(inst) = self.selected().cloned() else {
            return v_flex()
                .flex_1()
                .justify_center()
                .child(
                    Empty::new().header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child(t!("instances.none").to_string()))
                            .description(
                                EmptyDescription::new()
                                    .child(t!("instances.none_hint").to_string()),
                            ),
                    ),
                )
                .into_any_element();
        };
        let name = inst.name.clone();
        let is_active = self.listed.as_ref().and_then(|l| l.active.as_deref()) == Some(&name);
        let tasks = self.tasks.read(cx);
        let playing = tasks.is_running(&actions::launch_key(&name));
        let changing = tasks.is_running(&actions::mods_key(&name));

        let facts = DescriptionList::horizontal()
            .columns(2)
            .bordered(true)
            .item(
                t!("instances.playtime").to_string(),
                duration_text(inst.file.playtime_secs),
                1,
            )
            .item(
                t!("instances.last_played").to_string(),
                inst.file
                    .last_played
                    .map(ago_text)
                    .unwrap_or_else(|| t!("instances.never").to_string()),
                1,
            )
            .item(
                t!("instances.loader").to_string(),
                inst.file
                    .loader
                    .as_ref()
                    .map(|l| format!("{} {}", l.id, l.version))
                    .unwrap_or_else(|| t!("instances.loader_auto").to_string()),
                1,
            )
            .item(
                t!("instances.mods").to_string(),
                inst.file.mods.len().to_string(),
                1,
            );

        let header = h_flex()
            .gap_3()
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child(name.clone()),
            )
            .child(if is_active {
                Tag::success()
                    .child(t!("instances.active").to_string())
                    .into_any_element()
            } else {
                let name = name.clone();
                Button::new("activate")
                    .label(t!("instances.make_active").to_string())
                    .outline()
                    .small()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        actions::activate(&this.tasks, name.clone(), cx)
                    }))
                    .into_any_element()
            })
            .child(div().flex_1())
            .child(
                Button::new("open-folder")
                    .icon(IconName::FolderOpen)
                    .ghost()
                    .tooltip(t!("instances.open_folder").to_string())
                    .on_click({
                        let dir = inst.dir.clone();
                        move |_, _, cx| cx.open_with_system(&dir)
                    }),
            )
            .child({
                let name = name.clone();
                Button::new("play")
                    .icon(IconName::Play)
                    .label(if playing {
                        t!("instances.playing").to_string()
                    } else {
                        t!("instances.play").to_string()
                    })
                    .primary()
                    .loading(playing)
                    .disabled(playing || changing)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        actions::play(&this.tasks, name.clone(), cx)
                    }))
            });

        let tabs = TabBar::new("instance-tabs")
            .underline()
            .selected_index(match self.tab {
                Tab_::Mods => 0,
                Tab_::Log => 1,
            })
            .child(Tab::new().label(t!("instances.tab_mods").to_string()))
            .child(Tab::new().label(t!("instances.tab_log").to_string()))
            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                this.tab = if *ix == 0 { Tab_::Mods } else { Tab_::Log };
                if this.tab == Tab_::Log {
                    this.load_logs(cx);
                }
                cx.notify();
            }));

        let body = match self.tab {
            Tab_::Mods => self.render_mods(&inst, changing, cx),
            Tab_::Log => self.render_logs(cx),
        };

        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_4()
            .gap_4()
            .child(header)
            .child(facts)
            .child(tabs)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    fn render_mods(
        &mut self,
        inst: &Instance,
        changing: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if inst.file.mods.is_empty() {
            return Empty::new()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(t!("instances.no_mods").to_string()))
                        .description(
                            EmptyDescription::new().child(t!("instances.no_mods_hint").to_string()),
                        ),
                )
                .into_any_element();
        }
        let theme = cx.theme().clone();
        let rows = inst.file.mods.iter().enumerate().map(|(i, (id, m))| {
            let instance = inst.name.clone();
            let toggle = {
                let (instance, id) = (instance.clone(), id.clone());
                cx.listener(move |this, on: &bool, _, cx| {
                    let flag = if *on { Flag::Enable } else { Flag::Disable };
                    actions::set_flag(&this.tasks, instance.clone(), id.clone(), flag, cx)
                })
            };
            let pin = {
                let (instance, id, pinned) = (instance.clone(), id.clone(), m.pinned);
                cx.listener(move |this, _, _, cx| {
                    let flag = if pinned { Flag::Unpin } else { Flag::Pin };
                    actions::set_flag(&this.tasks, instance.clone(), id.clone(), flag, cx)
                })
            };
            let remove = {
                let id = id.clone();
                cx.listener(move |this, _, _, cx| {
                    actions::remove(&this.tasks, instance.clone(), id.clone(), cx)
                })
            };
            h_flex()
                .gap_3()
                .py_2()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(id.clone()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(m.version.clone()),
                        )
                        .children(m.dependency.then(|| {
                            Tag::secondary()
                                .small()
                                .child(t!("instances.dependency").to_string())
                        }))
                        .children(m.copy.then(|| {
                            Tag::warning()
                                .small()
                                .child(t!("instances.own_copy").to_string())
                        })),
                )
                .child(
                    Switch::new(("enabled", i))
                        .checked(m.enabled)
                        .disabled(changing)
                        .tooltip(t!("instances.enabled").to_string())
                        .on_click(toggle),
                )
                .child(
                    Button::new(("pin", i))
                        .icon(IconName::Pin)
                        .ghost()
                        .small()
                        .selected(m.pinned)
                        .disabled(changing)
                        .tooltip(if m.pinned {
                            t!("instances.unpin").to_string()
                        } else {
                            t!("instances.pin").to_string()
                        })
                        .on_click(pin),
                )
                .child(
                    Button::new(("remove", i))
                        .icon(IconName::Trash)
                        .ghost()
                        .small()
                        .disabled(changing)
                        .tooltip(t!("instances.remove").to_string())
                        .on_click(remove),
                )
        });
        v_flex()
            .id("mods")
            .size_full()
            .children(rows)
            .overflow_y_scrollbar()
            .into_any_element()
    }

    fn render_logs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(logs) = &self.logs else {
            return div().into_any_element();
        };
        let section = |title: String, log: &Option<(PathBuf, String)>| {
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                        .children(log.as_ref().map(|(path, _)| {
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(path.display().to_string())
                        })),
                )
                .child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(theme.muted)
                        .font_family("monospace")
                        .text_xs()
                        .whitespace_normal()
                        .child(match log {
                            Some((_, text)) if !text.trim().is_empty() => text.clone(),
                            _ => t!("instances.log_empty").to_string(),
                        }),
                )
        };
        v_flex()
            .id("logs")
            .size_full()
            .gap_4()
            .child(
                h_flex().child(
                    Button::new("refresh-logs")
                        .icon(IconName::RefreshCw)
                        .label(t!("discover.reload").to_string())
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.load_logs(cx))),
                ),
            )
            .child(section(
                t!("instances.log_loader").to_string(),
                &logs.output,
            ))
            .child(section(t!("instances.log_game").to_string(), &logs.game))
            .overflow_y_scrollbar()
            .into_any_element()
    }
}

impl Render for Instances {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let detail = self.render_detail(cx);
        v_flex()
            .size_full()
            .children(
                self.error
                    .clone()
                    .map(|e| Alert::error("instances-error", e).banner()),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(self.render_sidebar(cx))
                    .child(detail),
            )
    }
}

/// "3 h 12 min", "12 min".
fn duration_text(secs: u64) -> String {
    let minutes = secs / 60;
    if minutes >= 60 {
        t!("instances.hours", h = minutes / 60, m = minutes % 60).to_string()
    } else {
        t!("instances.minutes", m = minutes).to_string()
    }
}

/// "today", "3 days ago".
fn ago_text(at: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    match now.saturating_sub(at) / 86_400 {
        0 => t!("instances.today").to_string(),
        1 => t!("instances.yesterday").to_string(),
        days => t!("instances.days_ago", days = days).to_string(),
    }
}

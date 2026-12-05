//! Instances: pick one, see and change its mods, play it, read its logs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::description_list::DescriptionList;
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::list::ListItem;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme, Disableable, Selectable, Sizable, WindowExt, h_flex, v_flex,
};
use gpui_kit::*;
use ksamods_ops::adopt;
use ksamods_ops::instances::{self, Listed};
use ksamods_ops::ksamods_core::resolve::{Note, Plan, Step};
use ksamods_ops::ksamods_game::logs;
use ksamods_ops::ksamods_store::instance::Instance;
use ksamods_ops::ksamods_store::mod_list::ModList;
use ksamods_ops::mods::Flag;
use ksamods_ops::text;
use rust_i18n::t;

use crate::tasks::{Finished, Tasks};
use crate::{actions, preview};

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

/// Newer releases for the selected instance's mods, keyed by lowercase id.
struct Updates {
    instance: String,
    /// The version an update installs.
    newer: HashMap<String, String>,
    /// Pinned mods with a newer release, and that release.
    pinned: HashMap<String, String>,
    pack: Option<actions::PackStatus>,
}

impl Updates {
    fn of(instance: String, plan: &Plan) -> Updates {
        let newer = plan
            .steps
            .iter()
            .filter_map(|s| match s {
                Step::Install {
                    id,
                    version,
                    replaces: Some(_),
                    ..
                } => Some((id.to_lowercase(), version.clone())),
                _ => None,
            })
            .collect();
        let pinned = plan
            .notes
            .iter()
            .filter_map(|n| match n {
                Note::PinnedKept { id, newest, .. } => Some((id.to_lowercase(), newest.clone())),
                _ => None,
            })
            .collect();
        Updates {
            instance,
            newer,
            pinned,
            pack: None,
        }
    }
}

pub struct Instances {
    tasks: Entity<Tasks>,
    updates: Option<Updates>,
    listed: Option<Listed>,
    /// Each instance's mod folders ksamods doesn't manage.
    unmanaged: HashMap<String, Vec<String>>,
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
            updates: None,
            listed: None,
            unmanaged: HashMap::new(),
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
        let task = cx.background_spawn(async {
            instances::list().map(|listed| {
                let unmanaged = listed
                    .instances
                    .iter()
                    .map(|i| (i.name.clone(), adopt::unmanaged(i)))
                    .collect();
                (listed, unmanaged)
            })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((listed, unmanaged)) => {
                        this.unmanaged = unmanaged;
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
                this.check_updates(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Looks for newer releases of the selected instance's mods.
    fn check_updates(&mut self, cx: &mut Context<Self>) {
        let Some(instance) = self.selected.clone() else {
            return;
        };
        let task = cx.background_spawn({
            let instance = instance.clone();
            async move {
                let mods = actions::plan_update(&instance, &[]);
                (mods, actions::pack_status(&instance))
            }
        });
        cx.spawn(async move |this, cx| {
            let (mods, pack) = task.await;
            let _ = this.update(cx, |this, cx| {
                // Not worth a toast: the page just shows no updates.
                match mods {
                    Ok((plan, _)) => this.updates = Some(Updates::of(instance, &plan)),
                    Err(error) => tracing::warn!(%error, "couldn't check for updates"),
                }
                match pack {
                    Ok(pack) => {
                        if let Some(u) = &mut this.updates {
                            u.pack = pack;
                        }
                    }
                    Err(error) => tracing::warn!(%error, "couldn't check the pack"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Plans updating `ids` (all when empty) and shows the plan; the update
    /// runs only when the user confirms.
    fn preview_update(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(instance) = self.selected.clone() else {
            return;
        };
        let words = preview::Words {
            title: t!("instances.update_title", name = instance).to_string(),
            ok: t!("instances.update_ok").to_string(),
            nothing: Some(t!("plan.nothing_to_update").to_string()),
        };
        let tasks = self.tasks.clone();
        let plan = {
            let (instance, ids) = (instance.clone(), ids.clone());
            move || actions::plan_update(&instance, &ids)
        };
        preview::show(window, cx, words, plan, move |cx| {
            actions::update(&tasks, instance.clone(), ids.clone(), cx)
        });
    }

    fn preview_pack_update(
        &mut self,
        version: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(instance) = self.selected.clone() else {
            return;
        };
        let words = preview::Words {
            title: t!("tasks.pack_update", name = instance, version = version).to_string(),
            ok: t!("instances.pack_update_ok").to_string(),
            nothing: None,
        };
        let tasks = self.tasks.clone();
        let plan = {
            let instance = instance.clone();
            move || actions::plan_pack_update(&instance)
        };
        preview::show(window, cx, words, plan, move |cx| {
            actions::update_pack(&tasks, instance.clone(), version.clone(), cx)
        });
    }

    /// Saves the selected instance's mod list where the user picks.
    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(inst) = self.selected().cloned() else {
            return;
        };
        let dir = std::env::home_dir().unwrap_or_else(|| inst.dir.clone());
        let picked = cx.prompt_for_new_path(&dir, Some(&format!("{}.toml", inst.name)));
        window
            .spawn(cx, async move |cx| {
                let Ok(Ok(Some(path))) = picked.await else {
                    return;
                };
                let list = ModList::of(&inst);
                let note = match list.save(&path) {
                    Ok(()) => Notification::success(
                        t!(
                            "list.exported",
                            count = list.mods.len(),
                            name = inst.name,
                            path = path.display()
                        )
                        .to_string(),
                    ),
                    Err(e) => Notification::error(text::store_error(&e)),
                };
                let _ = cx.update(|window, cx| window.push_notification(note, cx));
            })
            .detach();
    }

    /// Picks a mod list and previews importing it into the selected instance.
    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(instance) = self.selected.clone() else {
            return;
        };
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("instances.import_pick").to_string().into()),
        });
        let tasks = self.tasks.clone();
        window
            .spawn(cx, async move |cx| {
                let Ok(Ok(Some(paths))) = picked.await else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let words = preview::Words {
                    title: t!("instances.import_title", name = instance).to_string(),
                    ok: t!("instances.import_ok").to_string(),
                    // Even with nothing to install, the flags may change.
                    nothing: None,
                };
                let plan = {
                    let (instance, path) = (instance.clone(), path.clone());
                    move || actions::plan_import(&instance, &path)
                };
                let _ = cx.update(|window, cx| {
                    preview::show(window, cx, words, plan, move |cx| {
                        actions::import(&tasks, instance.clone(), path.clone(), cx)
                    })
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
        self.check_updates(cx);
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
            .child(
                Button::new("import-profile")
                    .icon(IconName::FileInput)
                    .label(t!("instances.import_profile").to_string())
                    .ghost()
                    .small()
                    .tooltip(t!("instances.import_profile_hint").to_string())
                    .on_click(
                        cx.listener(|this, _, _, cx| actions::import_profile(&this.tasks, cx)),
                    ),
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
        let pack_name = self
            .updates
            .as_ref()
            .filter(|u| u.instance == name)
            .and_then(|u| u.pack.as_ref())
            .map(|p| p.name.clone());
        let facts = match &inst.file.pack {
            Some(pack) => facts.item(
                t!("instances.pack").to_string(),
                format!("{} {}", pack_name.unwrap_or(pack.id.clone()), pack.version),
                2,
            ),
            None => facts,
        };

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
                Button::new("import")
                    .icon(IconName::FileInput)
                    .ghost()
                    .disabled(changing)
                    .tooltip(t!("instances.import").to_string())
                    .on_click(cx.listener(|this, _, window, cx| this.import(window, cx))),
            )
            .child(
                Button::new("export")
                    .icon(IconName::FileOutput)
                    .ghost()
                    .tooltip(t!("instances.export").to_string())
                    .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
            )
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
        let theme = cx.theme().clone();
        let empty = (HashMap::new(), HashMap::new());
        let updates = self.updates.as_ref().filter(|u| u.instance == inst.name);
        let (newer, pinned_newer) = match updates {
            Some(u) => (&u.newer, &u.pinned),
            None => (&empty.0, &empty.1),
        };
        let update_all = (!newer.is_empty()).then(|| {
            Button::new("update-all")
                .icon(IconName::ArrowUp)
                .label(t!("instances.update_all", count = newer.len()).to_string())
                .outline()
                .small()
                .disabled(changing)
                .on_click(
                    cx.listener(|this, _, window, cx| this.preview_update(Vec::new(), window, cx)),
                )
        });
        let current = inst.file.pack.as_ref().map(|p| p.version.clone());
        let update_pack = updates
            .and_then(|u| u.pack.as_ref())
            .filter(|p| p.pending)
            .map(|p| {
                let label = if current.as_deref() == Some(p.newest.as_str()) {
                    t!("instances.pack_finish").to_string()
                } else {
                    t!("instances.pack_update", version = p.newest).to_string()
                };
                let version = p.newest.clone();
                Button::new("update-pack")
                    .icon(IconName::ArrowUp)
                    .label(label)
                    .outline()
                    .small()
                    .disabled(changing)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.preview_pack_update(version.clone(), window, cx)
                    }))
            });
        let unmanaged = self
            .unmanaged
            .get(&inst.name)
            .filter(|u| !u.is_empty())
            .map(|u| {
                let instance = inst.name.clone();
                h_flex()
                    .pb_2()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Alert::info(
                        "unmanaged",
                        t!("instances.unmanaged", ids = u.join(", ")).to_string(),
                    )))
                    .child(
                        Button::new("adopt")
                            .label(t!("instances.adopt").to_string())
                            .outline()
                            .small()
                            .disabled(changing)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                actions::adopt(&this.tasks, instance.clone(), cx)
                            })),
                    )
            });
        let toolbar = (update_all.is_some() || update_pack.is_some()).then(|| {
            h_flex()
                .pb_2()
                .gap_2()
                .children(update_pack)
                .children(update_all)
        });
        if inst.file.mods.is_empty() {
            return v_flex()
                .children(unmanaged)
                .children(toolbar)
                .child(
                    Empty::new().header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child(t!("instances.no_mods").to_string()))
                            .description(
                                EmptyDescription::new()
                                    .child(t!("instances.no_mods_hint").to_string()),
                            ),
                    ),
                )
                .into_any_element();
        }
        let rows = inst.file.mods.iter().enumerate().map(|(i, (id, m))| {
            let instance = inst.name.clone();
            let newer = newer.get(&id.to_lowercase()).cloned();
            let pinned_newer = pinned_newer.get(&id.to_lowercase()).cloned();
            let update = {
                let id = id.clone();
                cx.listener(move |this, _, window, cx| {
                    this.preview_update(vec![id.clone()], window, cx)
                })
            };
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
                        }))
                        .children(newer.clone().map(|v| {
                            Tag::info()
                                .small()
                                .child(t!("instances.update_to", version = v).to_string())
                        }))
                        .children(pinned_newer.map(|v| {
                            Tag::secondary()
                                .small()
                                .child(t!("instances.pinned_newer", version = v).to_string())
                        })),
                )
                .children(newer.map(|_| {
                    Button::new(("update", i))
                        .icon(IconName::ArrowUp)
                        .ghost()
                        .small()
                        .disabled(changing)
                        .tooltip(t!("instances.update").to_string())
                        .on_click(update)
                }))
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
            .children(unmanaged)
            .children(toolbar)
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

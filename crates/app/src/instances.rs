//! Instances (M9 look): a list of cards, and the picked one's mods, log,
//! backups and launch options.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Selectable, Sizable, WindowExt, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ksamods_ops::adopt;
use ksamods_ops::instances::{self, Listed};
use ksamods_ops::ksamods_core::model::Index;
use ksamods_ops::ksamods_core::resolve::{Note, Plan, Step};
use ksamods_ops::ksamods_game::logs;
use ksamods_ops::ksamods_store::instance::Instance;
use ksamods_ops::ksamods_store::mod_list::ModList;
use ksamods_ops::mods::Flag;
use ksamods_ops::screenshots::Shot;
use ksamods_ops::user_data::{self, Entry, Kind};
use ksamods_ops::{env, text};
use rust_i18n::t;

use crate::tasks::{Finished, Tasks};
use crate::ui::{active_tag, card, card_row, chip, label_value, section_label};
use crate::{actions, prefs, preview};

/// The last lines of a log worth showing.
const LOG_LINES: usize = 400;
/// How often a followed log is read again.
const FOLLOW_EVERY: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq)]
enum Tab_ {
    Mods,
    Log,
    Backups,
    Saves,
    Screenshots,
    Launch,
}

#[derive(Clone, Copy, PartialEq)]
enum LogSource {
    Loader,
    Game,
}

/// A log's tail, where it is and when it was last written.
#[derive(Clone)]
struct LogFile {
    path: PathBuf,
    text: String,
    /// Unix seconds.
    modified: Option<u64>,
}

/// The loader's console output and the newest game log.
struct Logs {
    output: Option<LogFile>,
    game: Option<LogFile>,
}

fn tail(path: &Path) -> Option<LogFile> {
    let text = std::fs::read_to_string(path).ok()?;
    let lines: Vec<&str> = text.lines().collect();
    let modified = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    Some(LogFile {
        path: path.to_path_buf(),
        text: lines[lines.len().saturating_sub(LOG_LINES)..].join("\n"),
        modified,
    })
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

/// Newer releases for the selected instance's mods, keyed by lowercase id,
/// and the index they came from.
struct Updates {
    instance: String,
    /// The version an update installs.
    newer: HashMap<String, String>,
    /// Pinned mods with a newer release, and that release.
    pinned: HashMap<String, String>,
    pack: Option<actions::PackStatus>,
    index: Rc<Index>,
}

impl Updates {
    fn of(instance: String, plan: &Plan, index: Index) -> Updates {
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
            index: Rc::new(index),
        }
    }
}

/// What the page asks the shell to show.
pub enum Go {
    /// Discover, to add mods.
    Discover,
    /// A mod's page, on its changelog when `changelog`.
    Mod { id: String, changelog: bool },
}

impl EventEmitter<Go> for Instances {}

pub struct Instances {
    tasks: Entity<Tasks>,
    updates: Option<Updates>,
    checking: bool,
    listed: Option<Listed>,
    /// Each instance's mod folders ksamods doesn't manage.
    unmanaged: HashMap<String, Vec<String>>,
    error: Option<String>,
    selected: Option<String>,
    tab: Tab_,
    /// The game's version, once looked for.
    game_version: Option<String>,
    logs: Option<Logs>,
    log_source: LogSource,
    /// Only lines of this level; all when `None`.
    log_level: Option<Level>,
    log_search: Entity<InputState>,
    follow: Option<Task<()>>,
    /// The selected instance's backups and what each holds.
    backups: Option<(String, Vec<actions::BackupInfo>)>,
    /// The selected instance's saves and vehicles.
    user_data: Option<(String, Vec<Entry>, Vec<Entry>)>,
    /// Pictures of the selected instance's vehicles, by name, as they're
    /// drawn; the task drawing the rest.
    thumbnails: HashMap<String, PathBuf>,
    /// What each listed save holds, by name (M16).
    save_details: HashMap<String, ksamods_ops::ksamods_game::save::Details>,
    /// Game data two or more of the selected instance's mods touch (M14).
    conflicts: Option<(String, Vec<ksamods_ops::conflicts::Clash>)>,
    thumbnailing: Option<Task<()>>,
    rename: Entity<InputState>,
    /// What the rename dialog renames, and why its name isn't accepted.
    renaming: Option<(Kind, String)>,
    rename_error: Option<String>,
    /// The selected instance's screenshots folder and what's in it (M11).
    screenshots: Option<(String, PathBuf, Vec<Shot>)>,
    /// The game settings presets (M10), and the name for a new one.
    presets: Vec<String>,
    preset_name: Entity<InputState>,
    /// The name for a new mod profile (M15).
    profile_name: Entity<InputState>,
    filter: Entity<InputState>,
    new_name: Entity<InputState>,
    args: Entity<InputState>,
    /// The instance whose arguments `args` shows.
    args_for: Option<String>,
    _subscriptions: Vec<Subscription>,
}

/// The arguments as typed, split on spaces.
// ponytail: no quoting, so an argument can't hold a space; parse quotes if a
// game option ever needs one.
fn split_args(text: &str) -> Vec<String> {
    text.split_whitespace().map(String::from).collect()
}

impl Instances {
    pub fn new(tasks: Entity<Tasks>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |key: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = t!(key).to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let new_name = input("instances.new_placeholder", window, cx);
        let filter = input("instances.filter", window, cx);
        let log_search = input("instances.search_log", window, cx);
        let args = input("instances.args_placeholder", window, cx);
        let rename = cx.new(|cx| InputState::new(window, cx));
        let preset_name = input("instances.preset_placeholder", window, cx);
        let profile_name = input("instances.profile_placeholder", window, cx);
        let subscriptions = vec![
            // Anything a task changed may show here.
            cx.subscribe(&tasks, |this, _, _: &Finished, cx| this.reload(cx)),
            cx.observe(&tasks, |_, _, cx| cx.notify()),
            cx.observe_global::<prefs::Prefs>(|this, cx| this.find_game(cx)),
            cx.subscribe_in(&new_name, window, |this, _, e: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = e {
                    this.create(window, cx);
                    window.close_dialog(cx);
                }
            }),
            cx.subscribe(&filter, |_, _, e: &InputEvent, cx| {
                if let InputEvent::Change = e {
                    cx.notify();
                }
            }),
            cx.subscribe(&log_search, |_, _, e: &InputEvent, cx| {
                if let InputEvent::Change = e {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&rename, window, |this, _, e: &InputEvent, window, cx| {
                match e {
                    InputEvent::Change => {
                        this.check_rename(cx);
                        // The dialog draws from this state; redraw it too.
                        window.refresh();
                    }
                    InputEvent::PressEnter { .. } if this.do_rename(cx) => {
                        window.close_dialog(cx);
                    }
                    _ => {}
                }
            }),
            cx.subscribe(&args, |this, _, e: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } | InputEvent::Blur = e {
                    this.save_args(cx);
                }
            }),
        ];
        let mut this = Self {
            tasks,
            updates: None,
            checking: false,
            listed: None,
            unmanaged: HashMap::new(),
            error: None,
            selected: None,
            tab: Tab_::Mods,
            game_version: None,
            logs: None,
            log_source: LogSource::Loader,
            log_level: None,
            log_search,
            follow: None,
            backups: None,
            user_data: None,
            thumbnails: HashMap::new(),
            save_details: HashMap::new(),
            conflicts: None,
            thumbnailing: None,
            rename,
            renaming: None,
            rename_error: None,
            screenshots: None,
            presets: Vec::new(),
            preset_name,
            profile_name,
            filter,
            new_name,
            args,
            args_for: None,
            _subscriptions: subscriptions,
        };
        this.reload(cx);
        this.find_game(cx);
        this
    }

    /// Looks for the game off the UI thread; detection runs other programs.
    fn find_game(&mut self, cx: &mut Context<Self>) {
        let settings = prefs::get(cx).clone();
        let task = cx.background_spawn(async move {
            env::game(&settings).and_then(|g| g.version.map(|v| v.to_string()))
        });
        cx.spawn(async move |this, cx| {
            let version = task.await;
            let _ = this.update(cx, |this, cx| {
                this.game_version = version;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let task = cx.background_spawn(async {
            instances::list().map(|listed| {
                let unmanaged = listed
                    .instances
                    .iter()
                    .map(|i| (i.name.clone(), adopt::unmanaged(i)))
                    .collect();
                let presets = ksamods_ops::presets::list().unwrap_or_default();
                (listed, unmanaged, presets)
            })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((listed, unmanaged, presets)) => {
                        this.unmanaged = unmanaged;
                        this.presets = presets;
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
                        // The arguments may have been saved: show them as stored.
                        this.args_for = None;
                        this.listed = Some(listed);
                        this.error = None;
                        // Mods may have changed: look again.
                        this.load_conflicts(cx);
                    }
                    Err(e) => {
                        tracing::error!(error = %e, "couldn't list instances");
                        this.error = Some(ksamods_ops::text::error(&e));
                    }
                }
                this.load_backups(cx);
                this.load_user_data(cx);
                this.load_screenshots(cx);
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
        self.checking = true;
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
                this.checking = false;
                // Not worth a toast: the page just shows no updates.
                match mods {
                    Ok((plan, index)) => this.updates = Some(Updates::of(instance, &plan, index)),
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

    /// The update check for the selected instance, once it's done.
    fn updates(&self) -> Option<&Updates> {
        self.updates
            .as_ref()
            .filter(|u| Some(&u.instance) == self.selected.as_ref())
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

    fn load_backups(&mut self, cx: &mut Context<Self>) {
        let Some(instance) = self.selected.clone() else {
            return;
        };
        let task = cx.background_spawn({
            let instance = instance.clone();
            async move { actions::backups(&instance) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(list) => this.backups = Some((instance, list)),
                    Err(error) => {
                        tracing::warn!(%error, "couldn't list backups");
                        this.backups = Some((instance, Vec::new()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_conflicts(&mut self, cx: &mut Context<Self>) {
        let Some(instance) = self.selected.clone() else {
            return;
        };
        let task = cx.background_spawn({
            let instance = instance.clone();
            async move { ksamods_ops::conflicts::find(Some(&instance)) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let clashes = result.map(|(_, c)| c).unwrap_or_else(|error| {
                    tracing::warn!(%error, "couldn't look for mod conflicts");
                    Vec::new()
                });
                this.conflicts = Some((instance, clashes));
                cx.notify();
            });
        })
        .detach();
    }

    fn load_user_data(&mut self, cx: &mut Context<Self>) {
        let Some(instance) = self.selected.clone() else {
            return;
        };
        let task = cx.background_spawn({
            let instance = instance.clone();
            async move {
                let listed = actions::user_data(&instance);
                // Read with the list: one universe.xml per save.
                let details: HashMap<_, _> = listed
                    .as_ref()
                    .map(|(saves, _)| {
                        saves
                            .iter()
                            .filter_map(|e| {
                                let d = ksamods_ops::user_data::details_at(&e.dir)
                                    .inspect_err(|error| tracing::warn!(%error, "unreadable save"))
                                    .ok()?;
                                Some((e.name.clone(), d))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                (listed, details)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let (result, details) = result;
                this.save_details = details;
                let (saves, vehicles) = result.unwrap_or_else(|error| {
                    tracing::warn!(%error, "couldn't list saves and vehicles");
                    Default::default()
                });
                this.draw_thumbnails(&instance, &vehicles, cx);
                this.user_data = Some((instance, saves, vehicles));
                cx.notify();
            });
        })
        .detach();
    }

    /// Draws the vehicles' pictures one after another (each needs the GPU
    /// and its textures), replacing any run for an earlier list.
    fn draw_thumbnails(&mut self, instance: &str, vehicles: &[Entry], cx: &mut Context<Self>) {
        self.thumbnails.clear();
        let names: Vec<String> = vehicles.iter().map(|v| v.name.clone()).collect();
        let instance = instance.to_string();
        self.thumbnailing = Some(cx.spawn(async move |this, cx| {
            for name in names {
                let task = cx.background_spawn({
                    let (instance, name) = (instance.clone(), name.clone());
                    async move { crate::vehicle_view::thumbnail(&instance, &name).await }
                });
                match task.await {
                    Ok(path) => {
                        let shown = this.update(cx, |this, cx| {
                            this.thumbnails.insert(name, path);
                            cx.notify();
                        });
                        if shown.is_err() {
                            return;
                        }
                    }
                    Err(error) => tracing::warn!(%error, name, "no vehicle picture"),
                }
            }
        }));
    }

    fn load_screenshots(&mut self, cx: &mut Context<Self>) {
        let Some(instance) = self.selected.clone() else {
            return;
        };
        let task = cx.background_spawn({
            let instance = instance.clone();
            async move { ksamods_ops::screenshots::list(Some(&instance)) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((_, dir, shots)) => this.screenshots = Some((instance, dir, shots)),
                    Err(e) => tracing::warn!(error = %e, "couldn't list screenshots"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The newest screenshots as thumbnails; a click opens one.
    fn render_screenshots(&mut self, instance: &str, cx: &mut Context<Self>) -> AnyElement {
        // ponytail: the newest 60 only, decoded full size by gpui's image
        // cache; make real thumbnails if folders get big and this gets slow.
        const SHOWN: usize = 60;
        let theme = cx.theme().clone();
        let Some((_, dir, shots)) = self
            .screenshots
            .as_ref()
            .filter(|(i, ..)| i == instance)
            .cloned()
        else {
            return div().into_any_element();
        };
        let open_dir = {
            let dir = dir.clone();
            Button::new("open-screenshots")
                .icon(IconName::Folder)
                .label(t!("instances.open_folder_short").to_string())
                .outline()
                .small()
                .on_click(move |_, _, cx| {
                    let _ = std::fs::create_dir_all(&dir);
                    cx.open_with_system(&dir)
                })
        };
        let count = if shots.len() > SHOWN {
            t!(
                "instances.screenshots_some",
                shown = SHOWN,
                count = shots.len()
            )
        } else {
            t!("instances.screenshots_count", count = shots.len())
        };
        let header = h_flex()
            .justify_between()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(count.to_string()),
            )
            .child(open_dir);
        if shots.is_empty() {
            return v_flex()
                .gap_3()
                .child(header)
                .child(
                    card(cx).child(
                        div()
                            .px_4()
                            .py_3()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(t!("instances.no_screenshots").to_string()),
                    ),
                )
                .into_any_element();
        }
        let tiles = shots.into_iter().take(SHOWN).enumerate().map(|(i, s)| {
            let caption = s.taken.clone().unwrap_or_else(|| {
                s.path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            });
            let path = s.path.clone();
            v_flex()
                .id(("shot", i))
                .w(px(220.))
                .gap_1()
                .cursor_pointer()
                .on_click(move |_, _, cx| cx.open_with_system(&path))
                .child(
                    img(s.path.clone())
                        .w(px(220.))
                        .h(px(124.))
                        .rounded_md()
                        .object_fit(ObjectFit::Cover)
                        .bg(theme.muted),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(caption),
                )
        });
        v_flex()
            .gap_3()
            .child(header)
            .child(h_flex().flex_wrap().gap_3().children(tiles))
            .into_any_element()
    }

    /// Asks for a new name for a save or vehicle; the name is checked as
    /// it's typed, and nothing is renamed until it's accepted.
    fn ask_rename(
        &mut self,
        kind: Kind,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.renaming = Some((kind, name.clone()));
        self.rename_error = None;
        self.rename.update(cx, |input, cx| {
            input.set_value(name.clone(), window, cx);
            input.focus(window, cx);
        });
        let this = cx.entity().downgrade();
        let input = self.rename.clone();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let error = this
                .upgrade()
                .and_then(|this| this.read(cx).rename_error.clone());
            let title = match kind {
                Kind::Save => t!("instances.rename_save", name = name),
                Kind::Vehicle => t!("instances.rename_vehicle", name = name),
            };
            let this = this.clone();
            alert
                .title(title.to_string())
                .child(
                    v_flex().gap_2().child(Input::new(&input)).child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().danger)
                            .when(error.is_none(), |d| {
                                d.text_color(cx.theme().muted_foreground)
                            })
                            .child(
                                error.unwrap_or_else(|| t!("instances.rename_hint").to_string()),
                            ),
                    ),
                )
                .confirm()
                .ok_text(t!("instances.rename_ok").to_string())
                .on_ok(move |_, _, cx| {
                    this.update(cx, |this, cx| this.do_rename(cx))
                        .unwrap_or(true)
                })
        });
    }

    fn check_rename(&mut self, cx: &mut Context<Self>) {
        let (Some((kind, from)), Some(instance)) = (self.renaming.clone(), self.selected.clone())
        else {
            return;
        };
        let to = self.rename.read(cx).value().to_string();
        self.rename_error = (to != from)
            .then(|| user_data::check_rename(Some(&instance), kind, &from, &to).err())
            .flatten()
            .map(|e| ksamods_ops::text::error(&e));
        cx.notify();
    }

    /// Renames when the typed name is accepted; false keeps the dialog open.
    fn do_rename(&mut self, cx: &mut Context<Self>) -> bool {
        self.check_rename(cx);
        let (Some((kind, from)), Some(instance)) = (self.renaming.clone(), self.selected.clone())
        else {
            return true;
        };
        if self.rename_error.is_some() {
            return false;
        }
        let to = self.rename.read(cx).value().to_string();
        self.renaming = None;
        if to != from {
            actions::rename_user_data(&self.tasks, instance, kind, from, to, cx);
        }
        true
    }

    /// Previews restoring `name`; it runs when the user confirms.
    fn preview_restore(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(instance) = self.selected.clone() else {
            return;
        };
        let words = preview::Words {
            title: t!("instances.restore_title", name = instance).to_string(),
            ok: t!("instances.restore_ok").to_string(),
            // Saves and vehicles come back even when no mod changes.
            nothing: None,
        };
        let tasks = self.tasks.clone();
        let plan = {
            let (instance, name) = (instance.clone(), name.clone());
            move || actions::plan_restore(&instance, &name)
        };
        preview::show(window, cx, words, plan, move |cx| {
            actions::restore(&tasks, instance.clone(), name.clone(), cx)
        });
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

    /// Reads the log again every few seconds while on and the Log tab is open.
    fn set_follow(&mut self, on: bool, cx: &mut Context<Self>) {
        self.follow = on.then(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(FOLLOW_EVERY).await;
                    let alive = this.update(cx, |this, cx| {
                        if this.tab == Tab_::Log {
                            this.load_logs(cx);
                        }
                    });
                    if alive.is_err() {
                        return;
                    }
                }
            })
        });
        cx.notify();
    }

    fn save_args(&mut self, cx: &mut Context<Self>) {
        let Some(inst) = self.selected().cloned() else {
            return;
        };
        if self.args_for.as_deref() != Some(&inst.name) {
            return;
        }
        let args = split_args(&self.args.read(cx).value());
        if args != inst.file.launch_args {
            actions::set_args(&self.tasks, inst.name, args, cx);
        }
    }

    /// What the instance list last read, for the sidebar.
    pub fn listed(&self) -> Option<&Listed> {
        self.listed.as_ref()
    }

    pub fn select(&mut self, name: String, cx: &mut Context<Self>) {
        self.selected = Some(name);
        self.logs = None;
        self.backups = None;
        self.args_for = None;
        self.load_backups(cx);
        self.load_conflicts(cx);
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

    /// Asks for a name, then creates the instance.
    fn ask_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.new_name.clone();
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            alert
                .title(t!("instances.new_title").to_string())
                .child(Input::new(&input))
                .confirm()
                .ok_text(t!("instances.create").to_string())
                .on_ok(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.create(window, cx));
                    true
                })
        });
        self.new_name
            .update(cx, |input, cx| input.focus(window, cx));
    }

    /// Asks for a name, then saves the instance's settings as a preset; a
    /// preset of that name is replaced, as the dialog says.
    fn ask_save_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(instance) = self.selected.clone() else {
            return;
        };
        let input = self.preset_name.clone();
        let tasks = self.tasks.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (input2, tasks, instance) = (input.clone(), tasks.clone(), instance.clone());
            alert
                .title(t!("instances.preset_save_title", name = instance).to_string())
                .description(t!("instances.preset_save_hint").to_string())
                .child(Input::new(&input))
                .confirm()
                .ok_text(t!("instances.preset_save_ok").to_string())
                .on_ok(move |_, _, cx| {
                    let name = input2.read(cx).value().trim().to_string();
                    if name.is_empty() {
                        return false;
                    }
                    actions::save_preset(&tasks, instance.clone(), name, cx);
                    true
                })
        });
        self.preset_name.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
    }

    /// Asks for a name, then saves which mods are on as a profile; one of
    /// that name is replaced, as the dialog says.
    fn ask_save_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(instance) = self.selected.clone() else {
            return;
        };
        let input = self.profile_name.clone();
        let tasks = self.tasks.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (input2, tasks, instance) = (input.clone(), tasks.clone(), instance.clone());
            alert
                .title(t!("instances.profile_save_title", name = instance).to_string())
                .description(t!("instances.profile_save_hint").to_string())
                .child(Input::new(&input))
                .confirm()
                .ok_text(t!("instances.preset_save_ok").to_string())
                .on_ok(move |_, _, cx| {
                    let name = input2.read(cx).value().trim().to_string();
                    if name.is_empty() {
                        return false;
                    }
                    actions::save_profile(&tasks, instance.clone(), name, cx);
                    true
                })
        });
        self.profile_name.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
    }

    /// Copying writes the game's own profile, so it asks first.
    fn ask_copy_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.selected().map(|i| i.name.clone()) else {
            return;
        };
        let tasks = self.tasks.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (tasks, name2) = (tasks.clone(), name.clone());
            alert
                .title(t!("instances.copy_settings", name = name).to_string())
                .description(t!("instances.copy_settings_warning").to_string())
                .confirm()
                .ok_text(t!("instances.copy_settings_ok").to_string())
                .on_ok(move |_, _, cx| {
                    actions::copy_settings(&tasks, name2.clone(), cx);
                    true
                })
        });
    }

    fn ask_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(inst) = self.selected().cloned() else {
            return;
        };
        let tasks = self.tasks.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (tasks, name) = (tasks.clone(), inst.name.clone());
            alert
                .title(t!("instances.delete_title", name = inst.name).to_string())
                .description(
                    t!(
                        "instances.delete_warning",
                        name = inst.name,
                        dir = inst.dir.display()
                    )
                    .to_string(),
                )
                .confirm()
                .ok_text(t!("instances.delete_button_short").to_string())
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    actions::delete_instance(&tasks, name.clone(), cx);
                    true
                })
        });
    }

    fn render_list(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active = self.listed.as_ref().and_then(|l| l.active.clone());
        let updates = self.updates().map(|u| (u.instance.clone(), u.newer.len()));
        let cards: Vec<AnyElement> = self
            .listed
            .iter()
            .flat_map(|l| &l.instances)
            .enumerate()
            .map(|(i, inst)| {
                let name = inst.name.clone();
                let selected = self.selected.as_deref() == Some(name.as_str());
                let mods = crate::ui::mod_count(inst.file.mods.len());
                let pending = updates
                    .as_ref()
                    .filter(|(u, n)| *u == name && *n > 0)
                    .map(|(_, n)| *n);
                let status = if actions::launch_failure(&name).is_some() {
                    t!("instances.launch_failed").to_string()
                } else if let Some(n) = pending {
                    t!("instances.n_updates", count = n).to_string()
                } else {
                    match inst.file.last_played {
                        Some(at) => t!("instances.played_ago", ago = ago_text(at).to_lowercase())
                            .to_string(),
                        None => t!("instances.never_played").to_string(),
                    }
                };
                v_flex()
                    .id(("instance", i))
                    .gap_1()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .cursor_pointer()
                    .map(|this| {
                        if selected {
                            this.bg(theme.secondary).border_color(theme.border)
                        } else {
                            this.border_color(theme.transparent)
                                .hover(|s| s.bg(theme.secondary))
                        }
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name.clone()),
                            )
                            .children(
                                (active.as_deref() == Some(name.as_str()))
                                    .then(|| active_tag(cx).small()),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(format!("{mods} · {status}")),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.select(name.clone(), cx)))
                    .into_any_element()
            })
            .collect();
        v_flex()
            .w(px(240.))
            .h_full()
            .flex_shrink_0()
            .p_3()
            .gap_2()
            .border_r_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .justify_between()
                    .pl_1()
                    .child(section_label(t!("nav.instances").to_string(), cx))
                    .child(
                        Button::new("new-instance-plus")
                            .icon(IconName::Plus)
                            .ghost()
                            .small()
                            .tooltip(t!("instances.new").to_string())
                            .on_click(cx.listener(|this, _, window, cx| this.ask_new(window, cx))),
                    ),
            )
            .child(
                v_flex()
                    .id("instance-list")
                    .flex_1()
                    .gap_1()
                    .children(cards)
                    .overflow_y_scrollbar(),
            )
            .child(
                Button::new("new-instance")
                    .icon(IconName::Plus)
                    .label(t!("instances.new").to_string())
                    .outline()
                    .w_full()
                    .on_click(cx.listener(|this, _, window, cx| this.ask_new(window, cx))),
            )
            .child(
                Button::new("import-profile")
                    .icon(IconName::FileInput)
                    .label(t!("instances.import_profile").to_string())
                    .ghost()
                    .w_full()
                    .tooltip(t!("instances.import_profile_hint").to_string())
                    .on_click(
                        cx.listener(|this, _, _, cx| actions::import_profile(&this.tasks, cx)),
                    ),
            )
            .child(
                Button::new("from-site")
                    .icon(IconName::Globe)
                    .label(t!("site.kept_button").to_string())
                    .ghost()
                    .w_full()
                    .tooltip(t!("site.kept_hint").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        crate::site::show_kept(this.tasks.clone(), window, cx)
                    })),
            )
    }

    fn more_menu(&self, is_active: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let name = self.selected.clone().unwrap_or_default();
        Button::new("more")
            .icon(IconName::Ellipsis)
            .outline()
            .dropdown_menu(move |menu, _, _| {
                let act = |f: fn(&mut Instances, &mut Window, &mut Context<Instances>)| {
                    let this = this.clone();
                    move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        let _ = this.update(cx, |this, cx| f(this, window, cx));
                    }
                };
                menu.when(!is_active, |menu| {
                    menu.item(
                        PopupMenuItem::new(t!("instances.make_active").to_string()).on_click(act(
                            |this, _, cx| {
                                if let Some(n) = this.selected.clone() {
                                    actions::activate(&this.tasks, n, cx)
                                }
                            },
                        )),
                    )
                })
                .item(
                    PopupMenuItem::new(t!("instances.import").to_string())
                        .on_click(act(|this, window, cx| this.import(window, cx))),
                )
                .item(
                    PopupMenuItem::new(t!("instances.export").to_string())
                        .on_click(act(|this, window, cx| this.export(window, cx))),
                )
                .item(
                    PopupMenuItem::new(t!("instances.duplicate").to_string()).on_click(act(
                        |this, _, cx| {
                            if let Some(n) = this.selected.clone() {
                                actions::duplicate(&this.tasks, n, cx)
                            }
                        },
                    )),
                )
                .separator()
                .item(
                    PopupMenuItem::new(t!("site.keep").to_string()).on_click(act(|this, _, cx| {
                        if let Some(n) = this.selected.clone() {
                            actions::sync_push(&this.tasks, n, cx)
                        }
                    })),
                )
                .item(
                    PopupMenuItem::new(t!("site.share").to_string()).on_click(act(
                        |this, window, cx| {
                            if let Some(n) = this.selected.clone() {
                                crate::site::share(n, window, cx)
                            }
                        },
                    )),
                )
                .item(
                    PopupMenuItem::new(t!("site.publish_pack").to_string()).on_click(act(
                        |this, window, cx| {
                            if let Some(n) = this.selected.clone() {
                                crate::pack_dialog::open(this.tasks.clone(), n, window, cx)
                            }
                        },
                    )),
                )
                .separator()
                .item(
                    PopupMenuItem::new(t!("instances.delete_named", name = name).to_string())
                        .on_click(act(|this, window, cx| this.ask_delete(window, cx))),
                )
            })
    }

    fn render_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(inst) = self.selected().cloned() else {
            return v_flex()
                .flex_1()
                .h_full()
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
        let theme = cx.theme().clone();
        let name = inst.name.clone();
        let is_active = self.listed.as_ref().and_then(|l| l.active.as_deref()) == Some(&name);
        let tasks = self.tasks.read(cx);
        let playing = tasks.is_running(&actions::launch_key(&name));
        let changing = tasks.is_running(&actions::mods_key(&name));

        if self.args_for.as_deref() != Some(&name) {
            let value = inst.file.launch_args.join(" ");
            self.args
                .update(cx, |input, cx| input.set_value(value, window, cx));
            self.args_for = Some(name.clone());
        }

        let header = h_flex()
            .gap_3()
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .child(name.clone()),
            )
            .children(is_active.then(|| active_tag(cx)))
            .child(div().flex_1())
            .child(
                Button::new("open-folder")
                    .icon(IconName::FolderOpen)
                    .label(t!("instances.open_folder_short").to_string())
                    .outline()
                    .on_click({
                        let dir = inst.dir.clone();
                        move |_, _, cx| cx.open_with_system(&dir)
                    }),
            )
            .child(self.more_menu(is_active, cx))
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

        let loader = inst.file.loader.as_ref().map_or_else(
            || t!("instances.loader_auto").to_string(),
            |l| format!("{} {}", l.id, l.version),
        );
        let played = match inst.file.last_played {
            Some(at) => format!(
                "{} · {}",
                duration_text(inst.file.playtime_secs),
                ago_text(at).to_lowercase()
            ),
            None => t!("instances.never").to_string(),
        };
        let pack_name = self
            .updates()
            .and_then(|u| u.pack.as_ref())
            .map(|p| p.name.clone());
        let meta = h_flex()
            .gap_6()
            .flex_wrap()
            .child(label_value(t!("instances.loader").to_string(), loader, cx))
            .child(label_value(
                t!("instances.game").to_string(),
                self.game_version.clone().unwrap_or_else(|| "?".into()),
                cx,
            ))
            .child(label_value(t!("instances.played").to_string(), played, cx))
            .children(inst.file.pack.as_ref().map(|pack| {
                label_value(
                    t!("instances.pack").to_string(),
                    format!("{} {}", pack_name.unwrap_or(pack.id.clone()), pack.version),
                    cx,
                )
            }));

        let failure = actions::launch_failure(&name);
        let backups = self
            .backups
            .as_ref()
            .filter(|(i, _)| *i == name)
            .map(|(_, b)| b.len());
        let user_data = self
            .user_data
            .as_ref()
            .filter(|(i, ..)| *i == name)
            .map(|(_, s, v)| s.len() + v.len());
        let shot_count = self
            .screenshots
            .as_ref()
            .filter(|(i, ..)| *i == name)
            .map(|(.., s)| s.len());
        let tabs = TabBar::new("instance-tabs")
            .underline()
            .selected_index(match self.tab {
                Tab_::Mods => 0,
                Tab_::Log => 1,
                Tab_::Backups => 2,
                Tab_::Saves => 3,
                Tab_::Screenshots => 4,
                Tab_::Launch => 5,
            })
            .child(crate::ui::tab(
                t!("instances.tab_mods").to_string(),
                Some(inst.file.mods.len()),
                cx,
            ))
            .child(crate::ui::tab(
                t!("instances.tab_log").to_string(),
                failure.as_ref().map(|_| 1),
                cx,
            ))
            .child(crate::ui::tab(
                t!("instances.tab_backups").to_string(),
                backups,
                cx,
            ))
            .child(crate::ui::tab(
                t!("instances.tab_saves").to_string(),
                user_data,
                cx,
            ))
            .child(crate::ui::tab(
                t!("instances.tab_screenshots").to_string(),
                shot_count,
                cx,
            ))
            .child(crate::ui::tab(
                t!("instances.tab_launch").to_string(),
                None,
                cx,
            ))
            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                this.tab = match ix {
                    0 => Tab_::Mods,
                    1 => Tab_::Log,
                    2 => Tab_::Backups,
                    3 => Tab_::Saves,
                    4 => Tab_::Screenshots,
                    _ => Tab_::Launch,
                };
                match this.tab {
                    Tab_::Log => this.load_logs(cx),
                    Tab_::Backups => this.load_backups(cx),
                    Tab_::Saves => this.load_user_data(cx),
                    Tab_::Screenshots => this.load_screenshots(cx),
                    _ => {}
                }
                cx.notify();
            }));

        let body = match self.tab {
            Tab_::Mods => self.render_mods(&inst, failure, changing, cx),
            Tab_::Log => self.render_logs(cx),
            Tab_::Backups => self.render_backups(&name, changing, cx),
            Tab_::Saves => self.render_user_data(&name, changing, cx),
            Tab_::Screenshots => self.render_screenshots(&name, cx),
            Tab_::Launch => self.render_launch(&inst, changing, cx),
        };

        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                v_flex()
                    .px_6()
                    .pt_5()
                    .gap_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(header)
                    .child(meta)
                    .child(tabs),
            )
            .child(
                v_flex()
                    .id("instance-body")
                    .flex_1()
                    .min_h_0()
                    .px_6()
                    .py_4()
                    .child(body)
                    .overflow_y_scrollbar(),
            )
            .into_any_element()
    }

    /// The card a failed launch leaves until the next good one.
    fn render_failure(
        &self,
        inst: &Instance,
        failure: &actions::LaunchFailure,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let name = inst.name.clone();
        let suspect = failure.suspect.as_ref().map(|(id, line)| {
            let version = inst
                .file
                .mods
                .iter()
                .find(|(m, _)| m.eq_ignore_ascii_case(id))
                .map(|(_, e)| e.version.clone())
                .unwrap_or_default();
            (id.clone(), version, line.clone())
        });
        let title = if failure.never_started {
            t!("instances.failed_starting")
        } else {
            t!("instances.failed_running")
        };
        let explain = match &suspect {
            Some((id, version, _)) => h_flex()
                .flex_wrap()
                .gap_x_1()
                .child(t!("instances.failed_points_to").to_string())
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{id} {version}")),
                )
                .child(t!("instances.failed_against", loader = failure.loader).to_string()),
            None => h_flex().child(t!("instances.failed_no_suspect").to_string()),
        };
        let mut buttons = h_flex().flex_1().gap_2().flex_wrap();
        if let Some((id, _, _)) = &suspect {
            let (name, id) = (name.clone(), id.clone());
            buttons = buttons.child(
                Button::new("disable-play")
                    .label(t!("instances.disable_and_play", id = id).to_string())
                    .primary()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        actions::dismiss_failure(&name);
                        actions::play_without(&this.tasks, name.clone(), Some(id.clone()), cx)
                    })),
            );
        }
        let log = failure.log.clone();
        buttons = buttons.child(
            Button::new("open-log")
                .label(t!("instances.open_full_log").to_string())
                .outline()
                .on_click(move |_, _, cx| cx.open_with_system(&log)),
        );
        if let Some(url) = failure.report_url.clone() {
            buttons = buttons.child(
                Button::new("report")
                    .label(t!("instances.report_author").to_string())
                    .outline()
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            );
        }
        let dismiss = Button::new("dismiss")
            .label(t!("instances.dismiss").to_string())
            .ghost()
            .on_click(cx.listener(move |_, _, _, cx| {
                actions::dismiss_failure(&name);
                cx.notify();
            }));
        v_flex()
            .gap_3()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(theme.danger.opacity(0.5))
            .bg(theme.danger.opacity(0.08))
            .child(
                h_flex()
                    .items_start()
                    .gap_3()
                    .child(Icon::new(IconName::TriangleAlert).text_color(theme.danger))
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title.to_string()),
                            )
                            .child(div().text_sm().child(explain)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(time_of_day(failure.at)),
                    ),
            )
            .children(suspect.map(|(_, _, line)| {
                div()
                    .p_3()
                    .rounded_md()
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(theme.danger)
                    .whitespace_normal()
                    .child(line)
            }))
            .child(h_flex().gap_2().child(buttons).child(dismiss))
            .into_any_element()
    }

    fn render_mods(
        &mut self,
        inst: &Instance,
        failure: Option<actions::LaunchFailure>,
        changing: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let updates = self.updates();
        let checked = updates.is_some();
        let index = updates.map(|u| u.index.clone());
        let (newer, pinned_newer) = match updates {
            Some(u) => (u.newer.clone(), u.pinned.clone()),
            None => (HashMap::new(), HashMap::new()),
        };
        let current_pack = inst.file.pack.as_ref().map(|p| p.version.clone());
        let pack = updates
            .and_then(|u| u.pack.as_ref())
            .filter(|p| p.pending)
            .cloned();
        let failed_id = failure
            .as_ref()
            .and_then(|f| f.suspect.as_ref())
            .map(|(id, _)| id.to_lowercase());

        let mut page = v_flex().gap_4();
        if let Some(f) = &failure {
            page = page.child(self.render_failure(inst, f, cx));
        }

        if let Some(u) = self
            .unmanaged
            .get(&inst.name)
            .filter(|u| !u.is_empty())
            .cloned()
        {
            let instance = inst.name.clone();
            page = page.child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Alert::info(
                        "unmanaged",
                        t!("instances.unmanaged", ids = u.join(", ")).to_string(),
                    )))
                    .child(
                        Button::new("adopt")
                            .label(t!("instances.adopt").to_string())
                            .outline()
                            .disabled(changing)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                actions::adopt(&this.tasks, instance.clone(), cx)
                            })),
                    ),
            );
        }

        if let Some(p) = pack {
            let label = if current_pack.as_deref() == Some(p.newest.as_str()) {
                t!("instances.pack_finish").to_string()
            } else {
                t!("instances.pack_update", version = p.newest).to_string()
            };
            let version = p.newest.clone();
            page = page.child(
                card(cx).child(card_row(
                    t!("instances.pack_ready", name = p.name).to_string(),
                    None,
                    Button::new("update-pack")
                        .label(label)
                        .primary()
                        .disabled(changing)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.preview_pack_update(version.clone(), window, cx)
                        })),
                    true,
                    cx,
                )),
            );
        }

        if !newer.is_empty() {
            let held = pinned_newer.len();
            let mut hint = String::new();
            if held > 0 {
                hint.push_str(&t!("instances.held_back", count = held));
                hint.push(' ');
            }
            hint.push_str(&t!("instances.backup_first"));
            let ids: Vec<String> = inst
                .file
                .mods
                .keys()
                .filter(|id| newer.contains_key(&id.to_lowercase()))
                .cloned()
                .collect();
            let instance = inst.name.clone();
            page = page.child(
                h_flex()
                    .gap_4()
                    .p_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(
                                t!("instances.updates_ready", count = newer.len()).to_string(),
                            ))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(hint),
                            ),
                    )
                    .child(
                        Button::new("review-updates")
                            .label(t!("instances.review_changes").to_string())
                            .outline()
                            .disabled(changing)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.preview_update(Vec::new(), window, cx)
                            })),
                    )
                    .child(
                        Button::new("update-all")
                            .label(t!("instances.update_n", count = newer.len()).to_string())
                            .primary()
                            .disabled(changing)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                actions::update(&this.tasks, instance.clone(), ids.clone(), cx)
                            })),
                    ),
            );
        }

        page = page.child(
            h_flex()
                .gap_2()
                .child(
                    div().flex_1().max_w(px(420.)).child(
                        Input::new(&self.filter)
                            .prefix(Icon::new(IconName::Search).text_color(theme.muted_foreground))
                            .cleanable(true),
                    ),
                )
                .child(div().flex_1())
                .child(
                    Button::new("check-updates")
                        .label(t!("instances.check_updates").to_string())
                        .outline()
                        .loading(self.checking)
                        .disabled(self.checking)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.check_updates(cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("add-mods")
                        .icon(IconName::Plus)
                        .label(t!("instances.add_mods").to_string())
                        .outline()
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Go::Discover))),
                ),
        );

        let query = self.filter.read(cx).value().to_lowercase();
        let release = |id: &str, version: &str| {
            index.as_ref().and_then(|ix| {
                ix.listing(id)
                    .and_then(|l| l.releases.iter().find(|r| r.version == version).cloned())
            })
        };
        let display_name = |id: &str| {
            index
                .as_ref()
                .and_then(|ix| ix.listing(id))
                .map_or_else(|| id.to_string(), |l| l.name().to_string())
        };
        let shown: Vec<(String, _)> = inst
            .file
            .mods
            .iter()
            .filter(|(id, _)| {
                query.is_empty()
                    || id.to_lowercase().contains(&query)
                    || display_name(id).to_lowercase().contains(&query)
            })
            .map(|(id, m)| (id.clone(), m.clone()))
            .collect();
        let tile = |failed: bool| {
            h_flex()
                .size(px(36.))
                .flex_none()
                .justify_center()
                .rounded_md()
                .bg(theme.secondary)
                .text_color(if failed {
                    theme.danger
                } else {
                    theme.muted_foreground
                })
                .child(Icon::new(IconName::Package))
        };
        let row = |first: bool| {
            h_flex()
                .gap_3()
                .px_4()
                .py_3()
                .when(!first, |r| r.border_t_1().border_color(theme.border))
        };

        // Mods with a newer release first, in their own card.
        let (with_update, rest): (Vec<_>, Vec<_>) = shown.into_iter().partition(|(id, _)| {
            let id = id.to_lowercase();
            newer.contains_key(&id) || pinned_newer.contains_key(&id)
        });
        if !with_update.is_empty() {
            let mut rows = Vec::new();
            for (i, (id, m)) in with_update.iter().enumerate() {
                let key = id.to_lowercase();
                let (to, pinned) = match newer.get(&key) {
                    Some(v) => (v.clone(), false),
                    None => (pinned_newer[&key].clone(), true),
                };
                let subtitle = if pinned {
                    h_flex().child(t!("instances.pinned_at", version = m.version).to_string())
                } else {
                    let date = release(id, &to).and_then(|r| r.release_date);
                    let id = id.clone();
                    h_flex()
                        .gap_1()
                        .children(date.map(|d| {
                            let day = d.get(..10).unwrap_or(&d).to_string();
                            format!("{} ·", t!("instances.released", date = day))
                        }))
                        .child(
                            Button::new(("whats-new", i))
                                .label(t!("instances.whats_new").to_string())
                                .link()
                                .small()
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(Go::Mod {
                                        id: id.clone(),
                                        changelog: true,
                                    })
                                })),
                        )
                };
                let action = if pinned {
                    let (instance, id) = (inst.name.clone(), id.clone());
                    h_flex()
                        .gap_2()
                        .child(
                            Tag::secondary()
                                .outline()
                                .rounded_full()
                                .child(t!("instances.pinned").to_string()),
                        )
                        .child(
                            Button::new(("unpin", i))
                                .label(t!("instances.unpin").to_string())
                                .outline()
                                .disabled(changing)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    actions::set_flag(
                                        &this.tasks,
                                        instance.clone(),
                                        id.clone(),
                                        Flag::Unpin,
                                        cx,
                                    )
                                })),
                        )
                        .into_any_element()
                } else {
                    let id = id.clone();
                    Button::new(("update", i))
                        .label(t!("instances.update").to_string())
                        .outline()
                        .disabled(changing)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.preview_update(vec![id.clone()], window, cx)
                        }))
                        .into_any_element()
                };
                rows.push(
                    row(i == 0)
                        .child(tile(false))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(display_name(id)),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(theme.muted_foreground)
                                        .child(subtitle),
                                ),
                        )
                        .child(
                            h_flex()
                                .w(px(170.))
                                .gap_2()
                                .child(m.version.clone())
                                .child(Icon::new(IconName::ArrowRight).small())
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(to)),
                        )
                        .child(action),
                );
            }
            page = page.child(card(cx).children(rows));
        }

        let mut table = card(cx);
        let mut first = true;
        if with_update.is_empty() {
            table = table.child(
                h_flex()
                    .px_4()
                    .py_2()
                    .gap_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(div().flex_1().child(t!("instances.col_mod").to_string()))
                    .child(
                        div()
                            .w(px(120.))
                            .child(t!("instances.col_version").to_string()),
                    )
                    .child(
                        div()
                            .w(px(170.))
                            .text_right()
                            .child(t!("instances.col_controls").to_string()),
                    ),
            );
        }
        for (i, (id, m)) in rest.iter().enumerate() {
            let instance = inst.name.clone();
            let failed = failed_id.as_deref() == Some(id.to_lowercase().as_str());
            let needs = release(id, &m.version)
                .and_then(|r| r.loader)
                .map(|b| t!("instances.needs_loader", loader = b.id, version = b.min).to_string());
            let subtitle = if failed {
                m.version.clone()
            } else if failure.is_some() {
                t!("instances.loaded_fine").to_string()
            } else if let Some(needs) = needs {
                needs
            } else if m.dependency {
                t!("instances.dependency").to_string()
            } else if checked {
                t!("instances.up_to_date").to_string()
            } else {
                String::new()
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
            table = table.child(
                row(first)
                    .child(tile(failed))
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
                                            .child(display_name(id)),
                                    )
                                    .children(failed.then(|| {
                                        Tag::danger()
                                            .outline()
                                            .rounded_full()
                                            .small()
                                            .child(t!("instances.failed_last").to_string())
                                    }))
                                    .children(m.copy.then(|| {
                                        Tag::warning()
                                            .outline()
                                            .rounded_full()
                                            .small()
                                            .child(t!("instances.own_copy").to_string())
                                    })),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(subtitle),
                            ),
                    )
                    .child(div().w(px(120.)).child(m.version.clone()))
                    .child(
                        h_flex()
                            .w(px(170.))
                            .gap_1()
                            .justify_end()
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
                            ),
                    ),
            );
            first = false;
        }
        // The loader, which ksamods installs and keeps by itself.
        if let Some(l) = &inst.file.loader {
            let needed_by: Vec<String> = inst
                .file
                .mods
                .iter()
                .filter(|(id, m)| {
                    m.enabled
                        && release(id, &m.version)
                            .and_then(|r| r.loader)
                            .is_some_and(|b| b.id.eq_ignore_ascii_case(&l.id))
                })
                .map(|(id, _)| display_name(id))
                .collect();
            let why = if needed_by.is_empty() {
                t!("instances.loader_default").to_string()
            } else {
                t!("instances.loader_for", mods = needed_by.join(", ")).to_string()
            };
            table = table.child(
                row(first)
                    .child(tile(false))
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
                                            .child(display_name(&l.id)),
                                    )
                                    .child(
                                        Tag::secondary()
                                            .outline()
                                            .rounded_full()
                                            .small()
                                            .child(t!("instances.loader_tag").to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(why),
                            ),
                    )
                    .child(div().w(px(120.)).child(l.version.clone()))
                    .child(
                        div()
                            .w(px(170.))
                            .text_right()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(t!("instances.managed").to_string()),
                    ),
            );
        }
        if !rest.is_empty() || inst.file.loader.is_some() {
            page = page.child(table);
        }
        if !inst.file.mods.is_empty() {
            let profiles: Vec<String> = inst.file.profiles.keys().cloned().collect();
            let menu = |id: &'static str, label: String, apply: bool| {
                let (tasks, instance, profiles) =
                    (self.tasks.clone(), inst.name.clone(), profiles.clone());
                Button::new(id)
                    .outline()
                    .label(label)
                    .dropdown_caret(true)
                    .disabled(profiles.is_empty() || (apply && changing))
                    .dropdown_menu(move |menu, _, _| {
                        profiles.iter().fold(menu, |menu, name| {
                            let (tasks, instance, name) =
                                (tasks.clone(), instance.clone(), name.clone());
                            menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, _, cx| {
                                if apply {
                                    actions::apply_profile(
                                        &tasks,
                                        instance.clone(),
                                        name.clone(),
                                        cx,
                                    )
                                } else {
                                    actions::delete_profile(
                                        &tasks,
                                        instance.clone(),
                                        name.clone(),
                                        cx,
                                    )
                                }
                            }))
                        })
                    })
            };
            let controls = h_flex()
                .gap_2()
                .child(menu(
                    "apply-profile",
                    t!("instances.preset_apply").to_string(),
                    true,
                ))
                .child(
                    Button::new("save-profile")
                        .label(t!("instances.preset_save").to_string())
                        .outline()
                        .on_click(
                            cx.listener(|this, _, window, cx| this.ask_save_profile(window, cx)),
                        ),
                )
                .child(menu(
                    "delete-profile",
                    t!("instances.preset_delete").to_string(),
                    false,
                ));
            page = page.child(card(cx).child(card_row(
                t!("instances.profiles").to_string(),
                Some(t!("instances.profiles_hint").to_string().into()),
                controls,
                true,
                cx,
            )));
        }
        if let Some((_, clashes)) = self
            .conflicts
            .as_ref()
            .filter(|(i, c)| *i == inst.name && !c.is_empty())
        {
            let rows = clashes.iter().map(|c| {
                let mods = c
                    .mods
                    .iter()
                    .map(|m| {
                        if m.patch {
                            t!("instances.conflict_patch", id = m.id).to_string()
                        } else {
                            m.id.clone()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" → ");
                let winner = c.mods.last().map_or(String::new(), |m| m.id.clone());
                v_flex()
                    .px_4()
                    .py_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(div().text_sm().child(format!("{} {}", c.kind, c.id)))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(
                        t!("instances.conflict_mods", mods = mods, winner = winner).to_string(),
                    ))
            });
            page = page.child(
                card(cx)
                    .child(
                        v_flex()
                            .px_4()
                            .py_3()
                            .gap_1()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Icon::new(IconName::TriangleAlert)
                                            .text_color(theme.warning),
                                    )
                                    .child(
                                        div().font_weight(FontWeight::SEMIBOLD).child(
                                            t!("instances.conflicts_title", count = clashes.len())
                                                .to_string(),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(t!("instances.conflicts_hint").to_string()),
                            ),
                    )
                    .children(rows),
            );
        }

        page.child(
            h_flex()
                .id("browse-discover")
                .gap_3()
                .p_4()
                .rounded_lg()
                .border_1()
                .border_dashed()
                .border_color(theme.border)
                .cursor_pointer()
                .hover(|s| s.bg(theme.secondary))
                .child(Icon::new(IconName::Compass).text_color(theme.muted_foreground))
                .child(t!("instances.browse_more", name = inst.name).to_string())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Go::Discover))),
        )
        .into_any_element()
    }

    fn render_logs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(logs) = &self.logs else {
            return div().into_any_element();
        };
        let source = self.log_source;
        let file = match source {
            LogSource::Loader => logs.output.clone(),
            LogSource::Game => logs.game.clone(),
        };
        let text = file.as_ref().map(|f| f.text.clone()).unwrap_or_default();
        let lines = leveled(&text);
        let count = |l: Option<Level>| {
            lines
                .iter()
                .filter(|(_, own, _)| own.is_some() && (l.is_none() || *own == l))
                .count()
        };
        let query = self.log_search.read(cx).value().to_lowercase();
        let level = self.log_level;
        let shown: Vec<&str> = lines
            .iter()
            .filter(|(_, _, shows)| level.is_none_or(|l| *shows == l))
            .map(|(line, _, _)| *line)
            .filter(|line| query.is_empty() || line.to_lowercase().contains(&query))
            .collect();

        let chips = [
            (None, t!("instances.log_all")),
            (Some(Level::Info), t!("instances.log_info")),
            (Some(Level::Warn), t!("instances.log_warnings")),
            (Some(Level::Debug), t!("instances.log_debug")),
            (Some(Level::Error), t!("instances.log_errors")),
        ];
        let chip_row = h_flex()
            .gap_2()
            .flex_wrap()
            .children(chips.into_iter().enumerate().map(|(i, (l, label))| {
                let n = count(l);
                let picked = level == l;
                chip(("level", i), format!("{label} {n}"), picked, cx)
                    .when(!picked && l.is_some() && n == 0, |c| {
                        c.text_color(theme.muted_foreground)
                    })
                    .when(!picked && l == Some(Level::Warn) && n > 0, |c| {
                        c.text_color(theme.warning)
                    })
                    .when(!picked && l == Some(Level::Error) && n > 0, |c| {
                        c.text_color(theme.danger)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.log_level = l;
                        cx.notify();
                    }))
            }))
            .child(div().flex_1())
            .child(
                div().w(px(240.)).child(
                    Input::new(&self.log_search)
                        .prefix(Icon::new(IconName::Search).text_color(theme.muted_foreground))
                        .cleanable(true),
                ),
            );

        let file_name = file.as_ref().and_then(|f| f.path.file_name()).map_or_else(
            || match source {
                LogSource::Loader => t!("instances.log_loader").to_string(),
                LogSource::Game => t!("instances.log_game").to_string(),
            },
            |n| n.to_string_lossy().into_owned(),
        );
        let when = file.as_ref().and_then(|f| f.modified).map(|at| {
            format!(
                "{} · {} {}",
                t!("instances.last_launch"),
                ago_text(at).to_lowercase(),
                time_of_day(at)
            )
        });
        let this = cx.entity().downgrade();
        let pick_source = Button::new("log-source")
            .label(file_name)
            .ghost()
            .small()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let pick = |s: LogSource| {
                    let this = this.clone();
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        let _ = this.update(cx, |this, cx| {
                            this.log_source = s;
                            cx.notify();
                        });
                    }
                };
                menu.item(
                    PopupMenuItem::new(t!("instances.log_loader").to_string())
                        .checked(source == LogSource::Loader)
                        .on_click(pick(LogSource::Loader)),
                )
                .item(
                    PopupMenuItem::new(t!("instances.log_game").to_string())
                        .checked(source == LogSource::Game)
                        .on_click(pick(LogSource::Game)),
                )
            });
        let copied = shown.join("\n");
        let tools = h_flex()
            .gap_2()
            .flex_wrap()
            .text_sm()
            .text_color(theme.muted_foreground)
            .children(when)
            .child(pick_source)
            .child(div().flex_1())
            .child(
                Checkbox::new("follow")
                    .label(t!("instances.follow").to_string())
                    .checked(self.follow.is_some())
                    .on_click(cx.listener(|this, on: &bool, _, cx| this.set_follow(*on, cx))),
            )
            .child(
                Button::new("copy-log")
                    .icon(IconName::Copy)
                    .label(t!("instances.copy").to_string())
                    .outline()
                    .small()
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))
                    }),
            )
            .children(file.as_ref().map(|f| {
                let path = f.path.clone();
                Button::new("open-log-file")
                    .icon(IconName::FolderOpen)
                    .label(t!("instances.open_file").to_string())
                    .outline()
                    .small()
                    .on_click(move |_, _, cx| cx.open_with_system(&path))
            }))
            .child(
                Button::new("reload-log")
                    .icon(IconName::RefreshCw)
                    .label(t!("discover.reload").to_string())
                    .outline()
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.load_logs(cx))),
            );

        let body = v_flex()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary.opacity(0.4))
            .font_family(theme.mono_font_family.clone())
            .text_sm()
            .map(|this| {
                if text.trim().is_empty() {
                    this.child(t!("instances.log_empty").to_string())
                } else if shown.is_empty() {
                    this.child(t!("instances.log_no_match").to_string())
                } else {
                    this.children(log_lines(&shown, &theme))
                }
            });
        v_flex()
            .gap_3()
            .child(chip_row)
            .child(tools)
            .child(body)
            .into_any_element()
    }

    fn render_user_data(
        &mut self,
        instance: &str,
        changing: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let Some((_, saves, vehicles)) = self
            .user_data
            .as_ref()
            .filter(|(i, ..)| i == instance)
            .cloned()
        else {
            return div().into_any_element();
        };
        let section = |kind: Kind, list: Vec<Entry>, cx: &mut Context<Self>| {
            let (label, none) = match kind {
                Kind::Save => (t!("instances.section_saves"), t!("instances.no_saves")),
                Kind::Vehicle => (
                    t!("instances.section_vehicles"),
                    t!("instances.no_vehicles"),
                ),
            };
            let rows: Vec<_> = list
                .into_iter()
                .enumerate()
                .map(|(i, e)| {
                    let id = (
                        if kind == Kind::Save {
                            "save"
                        } else {
                            "vehicle"
                        },
                        i,
                    );
                    let name = e.name.clone();
                    let detail = match (&e.game_version, &e.updated) {
                        (Some(v), Some(u)) => t!(
                            "instances.user_data_detail",
                            game = v,
                            updated = u.split('T').next().unwrap_or(u)
                        )
                        .to_string(),
                        (Some(v), None) => t!("instances.user_data_game", game = v).to_string(),
                        _ => String::new(),
                    };
                    let dir = e.dir.clone();
                    let share_name = name.clone();
                    let share_instance = instance.to_string();
                    let (view_name, view_instance) = (name.clone(), instance.to_string());
                    let picture =
                        (kind == Kind::Vehicle).then(|| self.thumbnails.get(&name).cloned());
                    let holds = (kind == Kind::Save)
                        .then(|| self.save_details.get(&name).map(save_summary))
                        .flatten();
                    h_flex()
                        .gap_3()
                        .px_4()
                        .py_3()
                        .border_t_1()
                        .border_color(theme.border)
                        .when_some(picture, |row, picture| {
                            row.child(
                                div()
                                    .w(px(80.))
                                    .h(px(50.))
                                    .flex_none()
                                    .rounded_md()
                                    .overflow_hidden()
                                    .bg(theme.muted)
                                    .when_some(picture, |d, path| {
                                        d.child(img(path).size_full().object_fit(ObjectFit::Cover))
                                    }),
                            )
                        })
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(e.name))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(detail),
                                )
                                .children(holds.map(|h| {
                                    div().text_xs().text_color(theme.muted_foreground).child(h)
                                })),
                        )
                        .when(kind == Kind::Vehicle, |row| {
                            row.child(
                                Button::new((id.0, i + 30_000))
                                    .label(t!("preview.button").to_string())
                                    .outline()
                                    .on_click(move |_, window, cx| {
                                        let (name, instance) =
                                            (view_name.clone(), view_instance.clone());
                                        crate::vehicle_view::open(
                                            t!("preview.title", name = name).to_string(),
                                            move || {
                                                ksamods_ops::preview::vehicle(
                                                    Some(&instance),
                                                    &name,
                                                )
                                                .map_err(|e| ksamods_ops::text::error(&e))
                                            },
                                            window,
                                            cx,
                                        )
                                    }),
                            )
                        })
                        .child(
                            Button::new(id)
                                .label(t!("instances.rename").to_string())
                                .outline()
                                .disabled(changing)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.ask_rename(kind, name.clone(), window, cx)
                                })),
                        )
                        .child(
                            Button::new((id.0, i + 20_000))
                                .label(t!("instances.share").to_string())
                                .outline()
                                .disabled(changing)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    crate::share_dialog::share(
                                        this.tasks.clone(),
                                        share_instance.clone(),
                                        kind,
                                        share_name.clone(),
                                        window,
                                        cx,
                                    )
                                })),
                        )
                        .child(
                            Button::new((id.0, i + 10_000))
                                .icon(IconName::Folder)
                                .ghost()
                                .tooltip(t!("instances.open_folder_short").to_string())
                                .on_click(move |_, _, cx| cx.open_with_system(&dir)),
                        )
                })
                .collect();
            let body = if rows.is_empty() {
                card(cx).child(
                    div()
                        .px_4()
                        .py_3()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(none.to_string()),
                )
            } else {
                card(cx).children(rows)
            };
            v_flex()
                .gap_2()
                .child(section_label(label.to_string(), cx))
                .child(body)
        };
        v_flex()
            .gap_6()
            .child(section(Kind::Save, saves, cx))
            .child(section(Kind::Vehicle, vehicles, cx))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(t!("instances.user_data_hint").to_string()),
            )
            .into_any_element()
    }

    fn render_backups(
        &mut self,
        instance: &str,
        changing: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let days = prefs::get(cx).backups_days();
        let kept = if days == 0 {
            t!("instances.kept_forever").to_string()
        } else {
            t!("instances.kept_days", count = days).to_string()
        };
        let top = h_flex()
            .gap_4()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(format!("{} {kept}", t!("instances.backups_made"))),
            )
            .child({
                let instance = instance.to_string();
                Button::new("backup-now")
                    .flex_none()
                    .icon(IconName::Plus)
                    .label(t!("instances.backup_now").to_string())
                    .primary()
                    .disabled(changing)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        actions::backup_now(&this.tasks, instance.clone(), cx)
                    }))
            });
        let backups = self
            .backups
            .as_ref()
            .filter(|(i, _)| i == instance)
            .map(|(_, b)| b.clone());
        let Some(backups) = backups else {
            return v_flex().gap_4().child(top).into_any_element();
        };
        if backups.is_empty() {
            return v_flex()
                .gap_4()
                .child(top)
                .child(
                    Empty::new().header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child(t!("instances.no_backups").to_string()))
                            .description(
                                EmptyDescription::new()
                                    .child(t!("instances.no_backups_hint").to_string()),
                            ),
                    ),
                )
                .into_any_element();
        }
        let header = h_flex()
            .px_4()
            .py_2()
            .gap_3()
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(div().flex_1().child(t!("instances.col_backup").to_string()))
            .child(
                div()
                    .w(px(130.))
                    .child(t!("instances.col_contains").to_string()),
            )
            .child(div().w(px(70.)).child(t!("instances.col_size").to_string()))
            .child(div().w(px(176.)));
        let rows: Vec<_> = backups
            .into_iter()
            .enumerate()
            .map(|(i, (b, folders))| {
                let reason = match b.reason.as_str() {
                    "update" => t!("backup.reason_update"),
                    "pack-update" => t!("backup.reason_pack_update"),
                    "remove" => t!("backup.reason_remove"),
                    "loader" => t!("backup.reason_loader"),
                    "restore" => t!("backup.reason_restore"),
                    "manual" => t!("backup.reason_manual"),
                    other => other.to_string().into(),
                };
                let mut contains = vec![t!("instances.contains_mod_list").to_string()];
                contains.extend(folders.iter().map(|f| match *f {
                    "saves" => t!("instances.contains_saves").to_string(),
                    _ => t!("instances.contains_vehicles").to_string(),
                }));
                let (restore_name, delete_name) = (b.name.clone(), b.name.clone());
                let folder = b.path.parent().map(Path::to_path_buf);
                let instance = instance.to_string();
                h_flex()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(reason.to_string()),
                            )
                            .child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!(
                                        "{} · {}",
                                        b.name,
                                        ago_text(b.created_at).to_lowercase()
                                    )),
                            ),
                    )
                    .child(div().w(px(130.)).child(contains.join(", ")))
                    .child(div().w(px(70.)).child(ksamods_ops::size_text(b.size)))
                    .child(
                        h_flex()
                            .w(px(176.))
                            .gap_1()
                            .justify_end()
                            .child(
                                Button::new(("restore", i))
                                    .icon(IconName::RotateCcw)
                                    .label(t!("instances.restore").to_string())
                                    .outline()
                                    .disabled(changing)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.preview_restore(restore_name.clone(), window, cx)
                                    })),
                            )
                            .children(folder.map(|dir| {
                                Button::new(("backup-folder", i))
                                    .icon(IconName::Folder)
                                    .ghost()
                                    .tooltip(t!("instances.open_backups_folder").to_string())
                                    .on_click(move |_, _, cx| cx.open_with_system(&dir))
                            }))
                            .child(
                                Button::new(("delete-backup", i))
                                    .icon(IconName::Trash)
                                    .ghost()
                                    .disabled(changing)
                                    .tooltip(t!("instances.delete_backup").to_string())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        actions::delete_backup(
                                            &this.tasks,
                                            instance.clone(),
                                            delete_name.clone(),
                                            cx,
                                        )
                                    })),
                            ),
                    )
            })
            .collect();
        v_flex()
            .gap_4()
            .child(top)
            .child(card(cx).child(header).children(rows))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(t!("instances.restore_hint").to_string()),
            )
            .into_any_element()
    }

    fn render_launch(
        &mut self,
        inst: &Instance,
        changing: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let pin = inst.file.loader.clone();
        let index = self.updates().map(|u| u.index.clone());
        // Every loader in the index with its newest releases, to pin one.
        let loaders: Vec<(String, Vec<String>)> = index
            .as_ref()
            .map(|index| {
                index
                    .listings
                    .iter()
                    .filter(|l| {
                        l.authored.as_ref().is_some_and(|a| {
                            a.content_type
                                == ksamods_ops::ksamods_core::model::ContentType::ModLoader
                        })
                    })
                    .map(|l| {
                        let mut v: Vec<_> = l
                            .releases
                            .iter()
                            .filter(|r| !r.yanked)
                            .filter_map(|r| {
                                Some((
                                    ksamods_ops::ksamods_core::semver::Version::parse(&r.version)
                                        .ok()?,
                                    r.version.clone(),
                                ))
                            })
                            .collect();
                        v.sort_by(|a, b| b.0.cmp(&a.0));
                        (
                            l.id.clone(),
                            v.into_iter().map(|(_, s)| s).take(10).collect(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let loader_label = match &pin {
            Some(p) => format!("{} {}", p.id, p.version),
            None => t!("instances.loader_automatic").to_string(),
        };
        let loader_id = pin.as_ref().map_or_else(
            || t!("instances.loader_generic").to_string(),
            |p| p.id.clone(),
        );
        let tasks = self.tasks.clone();
        let instance = inst.name.clone();
        let loader_menu = Button::new("loader")
            .outline()
            .label(loader_label)
            .dropdown_caret(true)
            .disabled(changing)
            .dropdown_menu(move |menu, _, _| {
                let set = |p: Option<(String, String)>| {
                    let (tasks, instance) = (tasks.clone(), instance.clone());
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        actions::set_loader(&tasks, instance.clone(), p.clone(), cx)
                    }
                };
                let menu = menu.item(
                    PopupMenuItem::new(t!("instances.loader_automatic").to_string())
                        .checked(pin.is_none())
                        .on_click(set(None)),
                );
                loaders
                    .iter()
                    .fold(menu.scrollable(true), |menu, (id, versions)| {
                        versions
                            .iter()
                            .fold(menu.separator().label(id.clone()), |menu, v| {
                                let on = pin.as_ref().is_some_and(|p| {
                                    p.id.eq_ignore_ascii_case(id) && &p.version == v
                                });
                                menu.item(
                                    PopupMenuItem::new(format!("{id} {v}"))
                                        .checked(on)
                                        .on_click(set(Some((id.clone(), v.clone())))),
                                )
                            })
                    })
            });

        let launch = card(cx)
            .child(card_row(
                t!("instances.mod_loader").to_string(),
                Some(
                    t!("instances.mod_loader_hint", loader = loader_id)
                        .to_string()
                        .into(),
                ),
                loader_menu,
                true,
                cx,
            ))
            .child(
                v_flex()
                    .gap_1()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(t!("instances.launch_args").to_string())
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(t!("instances.launch_args_hint").to_string()),
                    )
                    .child(
                        div()
                            .pt_2()
                            .font_family(theme.mono_font_family.clone())
                            .child(Input::new(&self.args).disabled(changing)),
                    ),
            );

        let preset_menu = |id: &'static str, label: String, apply: bool| {
            let (tasks, instance, presets) =
                (self.tasks.clone(), inst.name.clone(), self.presets.clone());
            Button::new(id)
                .outline()
                .label(label)
                .dropdown_caret(true)
                .disabled(self.presets.is_empty() || (apply && changing))
                .dropdown_menu(move |menu, _, _| {
                    presets.iter().fold(menu, |menu, name| {
                        let (tasks, instance, name) =
                            (tasks.clone(), instance.clone(), name.clone());
                        menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, _, cx| {
                            if apply {
                                actions::apply_preset(&tasks, instance.clone(), name.clone(), cx)
                            } else {
                                actions::delete_preset(&tasks, name.clone(), cx)
                            }
                        }))
                    })
                })
        };
        let presets_controls = h_flex()
            .gap_2()
            .child(preset_menu(
                "apply-preset",
                t!("instances.preset_apply").to_string(),
                true,
            ))
            .child(
                Button::new("save-preset")
                    .label(t!("instances.preset_save").to_string())
                    .outline()
                    .on_click(cx.listener(|this, _, window, cx| this.ask_save_preset(window, cx))),
            )
            .child(preset_menu(
                "delete-preset",
                t!("instances.preset_delete").to_string(),
                false,
            ));
        let game_settings = card(cx)
            .child(card_row(
                t!("instances.copy_settings", name = inst.name).to_string(),
                Some(t!("instances.copy_settings_hint").to_string().into()),
                Button::new("copy-settings")
                    .label(t!("instances.copy_settings_button").to_string())
                    .outline()
                    .on_click(
                        cx.listener(|this, _, window, cx| this.ask_copy_settings(window, cx)),
                    ),
                true,
                cx,
            ))
            .child(card_row(
                t!("instances.presets").to_string(),
                Some(t!("instances.presets_hint").to_string().into()),
                presets_controls,
                false,
                cx,
            ));

        let name = inst.name.clone();
        let manage = card(cx)
            .child(card_row(
                t!("instances.duplicate").to_string(),
                Some(t!("instances.duplicate_hint").to_string().into()),
                Button::new("duplicate")
                    .label(t!("instances.duplicate_button").to_string())
                    .outline()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        actions::duplicate(&this.tasks, name.clone(), cx)
                    })),
                true,
                cx,
            ))
            .child(card_row(
                t!("instances.export_list").to_string(),
                Some(t!("instances.export_hint").to_string().into()),
                Button::new("export")
                    .icon(IconName::FileOutput)
                    .label(t!("instances.export_button").to_string())
                    .outline()
                    .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
                false,
                cx,
            ))
            .child(card_row(
                t!("instances.delete_named", name = inst.name).to_string(),
                Some(t!("instances.delete_hint").to_string().into()),
                Button::new("delete")
                    .label(t!("instances.delete_button").to_string())
                    .danger()
                    .outline()
                    .disabled(changing)
                    .on_click(cx.listener(|this, _, window, cx| this.ask_delete(window, cx))),
                false,
                cx,
            ));

        v_flex()
            .gap_6()
            .child(launch)
            .child(
                v_flex()
                    .gap_2()
                    .child(section_label(
                        t!("instances.section_game_settings").to_string(),
                        cx,
                    ))
                    .child(game_settings),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(section_label(
                        t!("instances.section_instance").to_string(),
                        cx,
                    ))
                    .child(manage),
            )
            .into_any_element()
    }
}

impl Render for Instances {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let detail = self.render_detail(window, cx);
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
                    .child(self.render_list(cx))
                    .child(detail),
            )
    }
}

/// "21:31" in UTC.
// ponytail: std has no local UTC offset; chrono or time would add a
// dependency, so this shows UTC until one is approved.
fn time_of_day(at: u64) -> String {
    let secs = at % 86_400;
    format!("{:02}:{:02}", secs / 3600, secs % 3600 / 60)
}

/// Each line, the level it has itself (none for a continuation), and the
/// level it shows with (a continuation keeps the one before). Lines with no
/// level count as info.
fn leveled(text: &str) -> Vec<(&str, Option<Level>, Level)> {
    let mut last = Level::Info;
    text.lines()
        .map(|line| {
            let (_, own, _) = parse_line(line);
            let own = own.map(|l| if l == Level::Plain { Level::Info } else { l });
            let shows = own.unwrap_or(last);
            last = shows;
            (line, own, shows)
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Level {
    Error,
    Warn,
    Info,
    Debug,
    /// No level given.
    Plain,
}

/// A log line as (time, level, message). Understands the game's
/// `21:24:15  WARN text` (also with milliseconds) and loaders'
/// `StarMap info: 'text'`. An indented line (a stack trace) continues the
/// line before, so it has no level; anything else is info.
fn parse_line(line: &str) -> (Option<&str>, Option<Level>, &str) {
    if line.starts_with([' ', '\t']) {
        return (None, None, line);
    }
    let is_time = |t: &str| {
        let b = t.as_bytes();
        b.len() >= 8
            && b[2] == b':'
            && b[5] == b':'
            && b[..8]
                .iter()
                .enumerate()
                .all(|(i, c)| i % 3 == 2 || c.is_ascii_digit())
    };
    let (time, rest) = match line.split_once(' ') {
        // Seconds are enough to read a session by.
        Some((t, rest)) if is_time(t) => (Some(&t[..8]), rest.trim_start()),
        _ => (None, line),
    };
    let level_of = |word: &str| match word.trim_end_matches(':').to_ascii_lowercase().as_str() {
        "error" | "fatal" | "critical" | "fail" => Some(Level::Error),
        "warn" | "warning" => Some(Level::Warn),
        "info" => Some(Level::Info),
        "debug" | "trace" | "verbose" => Some(Level::Debug),
        _ => None,
    };
    // The level is the first word, or the second after a source name.
    let mut words = rest.splitn(3, ' ');
    let (first, second) = (words.next().unwrap_or(""), words.next());
    if let Some(level) = level_of(first) {
        return (time, Some(level), rest[first.len()..].trim_start());
    }
    if let Some(second) = second.filter(|w| w.ends_with(':'))
        && let Some(level) = level_of(second)
    {
        return (time, Some(level), rest);
    }
    (time, Some(Level::Plain), rest)
}

/// The log's lines, each coloured by its level; a continuation line keeps
/// the colour of the line it continues.
fn log_lines(lines: &[&str], theme: &gpui_kit::component::Theme) -> Vec<AnyElement> {
    let mut last = Level::Plain;
    lines
        .iter()
        .map(|line| {
            let (time, level, message) = parse_line(line);
            let tag = level.map(|l| match l {
                Level::Error => ("ERROR", theme.danger),
                Level::Warn => ("WARN", theme.warning),
                Level::Info => ("INFO", theme.info),
                Level::Debug => ("DEBUG", theme.muted_foreground),
                Level::Plain => ("", theme.muted_foreground),
            });
            let level = level.unwrap_or(last);
            last = level;
            let color = match level {
                Level::Error => theme.danger,
                Level::Warn => theme.warning,
                Level::Debug => theme.muted_foreground,
                Level::Info | Level::Plain => theme.foreground,
            };
            h_flex()
                .items_start()
                .gap_2()
                .py(px(1.))
                .child(
                    div()
                        .w(px(72.))
                        .flex_none()
                        .text_color(theme.muted_foreground)
                        .child(time.unwrap_or("").to_string()),
                )
                .child(
                    div()
                        .w(px(52.))
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .children(tag.map(|(t, c)| div().text_color(c).child(t))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_color(color)
                        .child(message.to_string()),
                )
                .into_any_element()
        })
        .collect()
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

/// One line on what a save holds: `In-game 1d 02:03:04 · Gemini7, Rocket
/// in low orbit of Earth · Kittens out: 3`.
fn save_summary(d: &ksamods_ops::ksamods_game::save::Details) -> String {
    use ksamods_ops::ksamods_game::save::{Vessel, words};
    let mut parts = vec![t!("instances.save_time", time = d.time.short()).to_string()];
    let crafts: Vec<&Vessel> = d.vessels.iter().filter(|v| !v.kitten).collect();
    if let Some(first) = crafts.first() {
        let shown = 3;
        let mut names = crafts
            .iter()
            .take(shown)
            .map(|v| v.name.clone())
            .collect::<Vec<_>>()
            .join(", ");
        if crafts.len() > shown {
            names = t!(
                "instances.save_more",
                names = names,
                count = crafts.len() - shown
            )
            .to_string();
        }
        // Where they are, when they're all in one place.
        let place = |v: &Vessel| (v.region.clone(), v.body.clone());
        match place(first) {
            (Some(r), Some(b)) if crafts.iter().all(|v| place(v) == place(first)) => {
                let r = words(&r).to_lowercase();
                parts.push(
                    t!(
                        "instances.save_crafts_at",
                        names = names,
                        region = r,
                        body = b
                    )
                    .to_string(),
                )
            }
            _ => parts.push(names),
        }
    }
    let kittens = d.vessels.iter().filter(|v| v.kitten).count();
    if kittens > 0 {
        parts.push(t!("instances.save_kittens", count = kittens).to_string());
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::{Level, parse_line};

    #[test]
    fn reads_game_and_loader_lines() {
        use Level::*;
        assert_eq!(
            parse_line("21:24:15  WARN settings file not found"),
            (Some("21:24:15"), Some(Warn), "settings file not found")
        );
        assert_eq!(
            parse_line("16:51:25.129 ERROR could not patch"),
            (Some("16:51:25"), Some(Error), "could not patch")
        );
        assert_eq!(
            parse_line("StarMap info: 'Loaded mod: X'"),
            (None, Some(Info), "StarMap info: 'Loaded mod: X'")
        );
        assert_eq!(parse_line("StarMap error: boom").1, Some(Error));
        assert_eq!(parse_line("   at System.Foo()").1, None);
        assert_eq!(parse_line("2026-12-04 16:51:22 began").1, Some(Plain));
        assert_eq!(parse_line(""), (None, Some(Plain), ""));
    }
}

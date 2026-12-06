//! Discover: search the index, filter, and open a mod's page.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::carousel::{
    Carousel, CarouselContent, CarouselItem, CarouselNext, CarouselPrevious, CarouselState,
};
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::list::{List, ListDelegate, ListEvent, ListItem, ListState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IndexPath, Selectable, Sizable, WindowExt, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ksamods_ops::ksamods_core::channel::{self, Channel};
use ksamods_ops::ksamods_core::compat::{self, Compat};
use ksamods_ops::ksamods_core::deeplink::Link;
use ksamods_ops::ksamods_core::model::{
    Authored, ContentType, Image, Index, Listing, Pack, PackVersion, Release,
};
use ksamods_ops::ksamods_core::resolve;
use ksamods_ops::ksamods_core::search;
use ksamods_ops::ksamods_index::{MAX_AGE, Policy};
use ksamods_ops::shared;
use ksamods_ops::site::Rating;
use ksamods_ops::user_data::Kind;
use ksamods_ops::{env, size_text};
use rust_i18n::t;

use crate::images::{Images, Slot};
use crate::tasks::{Finished, Tasks};
use crate::{actions, prefs, preview};

/// What the page needs from disk and the network, loaded off the UI thread.
struct Data {
    index: Index,
    /// Lower-case ids of the active instance's mods.
    installed: BTreeSet<String>,
    /// The instance Install acts on.
    active: Option<String>,
    /// Every instance's name, for "Into".
    instances: Vec<String>,
    game_revision: Option<u64>,
    channel: Channel,
    /// From their own snapshots (RFC 0094); empty when those failed to load.
    vehicles: Vec<Listing>,
    saves: Vec<Listing>,
}

impl Data {
    fn load() -> Result<(Data, Option<String>), String> {
        let stale = std::sync::Mutex::new(None);
        let loaded = env::load_index(Policy::IfOlderThan(MAX_AGE), &|e| {
            if let ksamods_ops::Event::IndexStale(reason) = e {
                *stale.lock().unwrap() = Some(reason);
            }
        })
        .map_err(|e| ksamods_ops::text::error(&e))?;
        let (settings, _) = env::load_settings().map_err(|e| ksamods_ops::text::error(&e))?;
        // No library or instance yet just means nothing is installed.
        let instance = env::library(&settings)
            .and_then(|lib| env::instance(&settings, &lib, None))
            .ok();
        let installed = instance
            .as_ref()
            .map(|i| i.file.mods.keys().map(|k| k.to_lowercase()).collect())
            .unwrap_or_default();
        let active = instance.map(|i| i.name);
        let instances = ksamods_ops::instances::list()
            .map(|l| l.instances.into_iter().map(|i| i.name).collect())
            .unwrap_or_default();
        let game_revision = env::game(&settings)
            .and_then(|g| g.version)
            .map(|v| v.revision);
        let shared = |kind| {
            shared::load(kind, Policy::IfOlderThan(MAX_AGE)).unwrap_or_else(|e| {
                tracing::warn!(error = %e, "couldn't load the shared snapshot");
                Vec::new()
            })
        };
        let data = Data {
            index: loaded.index,
            installed,
            active,
            instances,
            game_revision,
            channel: settings.channel,
            vehicles: shared(Kind::Vehicle),
            saves: shared(Kind::Save),
        };
        Ok((data, stale.into_inner().unwrap()))
    }

    fn latest<'a>(&self, listing: &'a Listing) -> Option<&'a Release> {
        channel::latest(listing, self.channel)
    }

    fn compat(&self, listing: &Listing) -> Compat {
        self.latest(listing)
            .map_or(Compat::Incompatible, |r| compat::of(r, self.game_revision))
    }

    fn is_installed(&self, listing: &Listing) -> bool {
        self.installed.contains(&listing.id.to_lowercase())
    }
}

/// A listing's icon, a skeleton while it loads, or a plain tile without one.
fn icon(images: &Entity<Images>, listing: &Listing, size: Pixels, cx: &mut App) -> AnyElement {
    let image = listing
        .authored
        .as_ref()
        .and_then(|a| a.images.as_ref()?.icon.clone());
    let slot = match image {
        Some(image) => images.update(cx, |images, cx| images.get(&image, cx)),
        None => Slot::Failed,
    };
    match slot {
        Slot::Ready(path) => img(path).size(size).rounded_md().into_any_element(),
        Slot::Loading => Skeleton::new().size(size).rounded_md().into_any_element(),
        Slot::Failed => h_flex()
            .size(size)
            .rounded_md()
            .justify_center()
            .bg(cx.theme().muted)
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(IconName::Package))
            .into_any_element(),
    }
}

/// How the mods list is ordered when nothing is searched for.
#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Updated,
    Downloads,
    Rating,
    Name,
}

impl Sort {
    const ALL: [Sort; 4] = [Sort::Updated, Sort::Downloads, Sort::Rating, Sort::Name];

    fn label(self) -> String {
        match self {
            Sort::Updated => t!("discover.sort_updated"),
            Sort::Downloads => t!("discover.sort_downloads"),
            Sort::Rating => t!("discover.sort_rating"),
            Sort::Name => t!("discover.sort_name"),
        }
        .to_string()
    }
}

/// The first tag of a listing, shown after its version.
fn first_tag(listing: &Listing) -> Option<String> {
    listing.authored.as_ref()?.tags.first().cloned()
}

/// The list's rows: the mods that match the search and filters.
pub struct Mods {
    data: Option<Rc<Data>>,
    loading: bool,
    query: String,
    hide_installed: bool,
    hide_incompatible: bool,
    /// Only mods with this tag.
    tag: Option<String>,
    sort: Sort,
    /// Positions in `data.index.listings`, in search order.
    visible: Vec<usize>,
    selected: Option<usize>,
    images: Entity<Images>,
    tasks: Entity<Tasks>,
    /// Cards instead of rows: each list row then holds `columns` cards.
    grid: bool,
    columns: usize,
    /// Cards open the mod page themselves; the list only knows rows.
    discover: WeakEntity<Discover>,
    /// From ksamods.gg, by mod id.
    ratings: Rc<BTreeMap<String, Rating>>,
}

/// The narrowest a card gets, gap included.
const CARD_MIN: f32 = 260.;

impl Mods {
    /// The rating and downloads, for rows and cards.
    fn facts(&self, listing: &Listing) -> Vec<String> {
        let rating = self.ratings.get(&listing.id).map(crate::site::stars);
        let downloads = listing
            .downloads
            .as_ref()
            .filter(|d| d.total > 0)
            .map(|d| t!("show.downloads", count = d.total).to_string());
        rating.into_iter().chain(downloads).collect()
    }

    /// What a row or card offers: Install, Open when it's installed, or
    /// how far its install is.
    fn action(&self, data: &Data, pos: usize, cx: &mut App) -> AnyElement {
        let listing = &data.index.listings[pos];
        if let Some(progress) = self.tasks.read(cx).progress_of(&listing.id) {
            let muted = cx.theme().muted_foreground;
            return v_flex()
                .w(px(150.))
                .gap_1()
                .child(
                    h_flex()
                        .justify_between()
                        .text_sm()
                        .child(t!("discover.installing").to_string())
                        .children(
                            progress.map(|p| {
                                div().text_color(muted).child(format!("{:.0}%", p * 100.))
                            }),
                        ),
                )
                .child(
                    Progress::new(("progress", pos))
                        .value(progress.unwrap_or(0.) * 100.)
                        .loading(progress.is_none()),
                )
                .into_any_element();
        }
        let discover = self.discover.clone();
        if data.is_installed(listing) {
            return Button::new(("open", pos))
                .outline()
                .label(t!("discover.open").to_string())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    discover.update(cx, |d, cx| d.open(pos, cx)).ok();
                })
                .into_any_element();
        }
        Button::new(("install", pos))
            .outline()
            .icon(IconName::Plus)
            .label(t!("discover.install").to_string())
            .disabled(data.active.is_none())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                discover.update(cx, |d, cx| d.install(pos, window, cx)).ok();
            })
            .into_any_element()
    }

    fn card(&self, data: &Data, pos: usize, cx: &mut App) -> AnyElement {
        let listing = &data.index.listings[pos];
        let version = data.latest(listing).map(|r| r.version.clone());
        let summary = listing
            .authored
            .as_ref()
            .map(|a| a.summary.clone())
            .unwrap_or_default();
        let cover = listing.authored.as_ref().and_then(|a| {
            gallery(a)
                .into_iter()
                .next()
                .or_else(|| a.images.as_ref()?.description.first().cloned())
        });
        let cover = match cover {
            Some(image) => match self.images.update(cx, |images, cx| images.get(&image, cx)) {
                Slot::Ready(path) => img(path)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
                Slot::Loading => Skeleton::new().size_full().into_any_element(),
                Slot::Failed => div().into_any_element(),
            },
            None => h_flex()
                .size_full()
                .justify_center()
                .child(icon(&self.images, listing, px(48.), cx))
                .into_any_element(),
        };
        let action = if data.is_installed(listing)
            && self.tasks.read(cx).progress_of(&listing.id).is_none()
        {
            Tag::success()
                .outline()
                .rounded_full()
                .child(t!("discover.installed").to_string())
                .into_any_element()
        } else {
            self.action(data, pos, cx)
        };
        let discover = self.discover.clone();
        let facts = self.facts(listing);
        let theme = cx.theme();
        let (muted, foreground, border, hover, tile) = (
            theme.muted_foreground,
            theme.foreground,
            theme.border,
            theme.tokens.list_hover,
            theme.secondary,
        );
        v_flex()
            .id(("card", pos))
            .flex_1()
            .min_w_0()
            // The list makes every row as tall as the first, so cards are fixed.
            .h(px(250.))
            .overflow_hidden()
            .border_1()
            .border_color(border)
            .rounded_lg()
            .text_color(foreground)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                discover.update(cx, |d, cx| d.open(pos, cx)).ok();
            })
            .child(
                div()
                    .h(px(104.))
                    .w_full()
                    .bg(tile)
                    .overflow_hidden()
                    .child(cover),
            )
            .child(
                v_flex()
                    .flex_1()
                    .p_3()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(listing.name().to_string()),
                            )
                            .children(version.map(|v| div().text_xs().text_color(muted).child(v))),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(40.))
                            .overflow_hidden()
                            .text_sm()
                            .text_color(muted)
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(summary),
                    )
                    .child(div().flex_1())
                    .child(
                        h_flex()
                            .justify_between()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(
                                        first_tag(listing)
                                            .into_iter()
                                            .chain(facts)
                                            .collect::<Vec<_>>()
                                            .join(" · "),
                                    ),
                            )
                            .child(action),
                    ),
            )
            .into_any_element()
    }

    fn refilter(&mut self) {
        self.visible = match &self.data {
            None => Vec::new(),
            Some(data) => {
                let all = &data.index.listings;
                let mut found: Vec<usize> = search::search(&data.index, &self.query)
                    .into_iter()
                    .filter(|l| {
                        l.authored.as_ref().map(|a| a.content_type) == Some(ContentType::Mod)
                    })
                    .filter(|l| !(self.hide_installed && data.is_installed(l)))
                    .filter(|l| !(self.hide_incompatible && data.compat(l) == Compat::Incompatible))
                    .filter(|l| {
                        self.tag.as_ref().is_none_or(|tag| {
                            l.authored.as_ref().is_some_and(|a| a.tags.contains(tag))
                        })
                    })
                    // ponytail: linear lookup back to the position, fine for
                    // hundreds of listings; keep positions in search() if it grows.
                    .filter_map(|l| all.iter().position(|x| std::ptr::eq(x, l)))
                    .collect();
                // A search keeps its own order: best match first.
                if self.query.trim().is_empty() {
                    match self.sort {
                        Sort::Name => found.sort_by_key(|&i| all[i].name().to_lowercase()),
                        Sort::Updated => {
                            found.sort_by(|&a, &b| all[b].updated_at.cmp(&all[a].updated_at))
                        }
                        Sort::Downloads => found.sort_by_key(|&i| {
                            std::cmp::Reverse(all[i].downloads.as_ref().map_or(0, |d| d.total))
                        }),
                        // Best average first, more ratings breaking ties; unrated last.
                        Sort::Rating => found.sort_by(|&a, &b| {
                            let key = |i: usize| {
                                self.ratings
                                    .get(&all[i].id)
                                    .map_or((0., 0), |r| (r.average, r.count))
                            };
                            let ((av_a, n_a), (av_b, n_b)) = (key(a), key(b));
                            av_b.total_cmp(&av_a).then(n_b.cmp(&n_a))
                        }),
                    }
                }
                found
            }
        };
        self.selected = None;
    }

    /// How many mods there are before filters: the "of 42".
    fn total(&self) -> usize {
        self.data.as_ref().map_or(0, |d| {
            d.index
                .listings
                .iter()
                .filter(|l| {
                    !l.is_delisted()
                        && l.authored.as_ref().map(|a| a.content_type) == Some(ContentType::Mod)
                })
                .count()
        })
    }

    /// The most used tags, most used first.
    fn top_tags(&self, n: usize) -> Vec<String> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for a in data
            .index
            .listings
            .iter()
            .filter_map(|l| l.authored.as_ref())
        {
            if a.content_type == ContentType::Mod {
                for tag in &a.tags {
                    *counts.entry(tag.as_str()).or_default() += 1;
                }
            }
        }
        let mut tags: Vec<(&str, usize)> = counts.into_iter().collect();
        tags.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        tags.into_iter()
            .take(n)
            .map(|(t, _)| t.to_string())
            .collect()
    }
}

impl ListDelegate for Mods {
    type Item = ListItem;

    fn perform_search(
        &mut self,
        query: &str,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.query = query.to_string();
        self.refilter();
        cx.notify();
        Task::ready(())
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        if self.grid {
            self.visible.len().div_ceil(self.columns)
        } else {
            self.visible.len()
        }
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let data = self.data.clone()?;
        if self.grid {
            let start = ix.row * self.columns;
            let row = self.visible.get(start..)?;
            let row = &row[..row.len().min(self.columns)];
            let cards: Vec<AnyElement> = row.iter().map(|&pos| self.card(&data, pos, cx)).collect();
            // Fillers keep a short last row's cards as wide as the others.
            let fillers = (cards.len()..self.columns).map(|_| div().flex_1().min_w_0());
            // Disabled: the cards take the clicks, not the row.
            return Some(
                ListItem::new(ix).disabled(true).px_0().child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .py_1p5()
                        .items_start()
                        .children(cards)
                        .children(fillers),
                ),
            );
        }
        let pos = *self.visible.get(ix.row)?;
        let listing = &data.index.listings[pos];
        let version = data.latest(listing).map(|r| r.version.clone());
        let summary = listing
            .authored
            .as_ref()
            .map(|a| a.summary.clone())
            .unwrap_or_default();
        let installed_in = data.active.clone().filter(|_| data.is_installed(listing));
        let incompatible = data.compat(listing) == Compat::Incompatible;
        let action = self.action(&data, pos, cx);
        let facts = self.facts(listing);
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        Some(
            ListItem::new(ix)
                .selected(self.selected == Some(ix.row))
                .border_b_1()
                .border_color(border)
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .py_2()
                        .child(icon(&self.images, listing, px(44.), cx))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(listing.name().to_string()),
                                        )
                                        .children(
                                            version.map(|v| {
                                                div().text_xs().text_color(muted).child(v)
                                            }),
                                        )
                                        .children(first_tag(listing).into_iter().chain(facts).map(
                                            |t| {
                                                div()
                                                    .text_sm()
                                                    .text_color(muted)
                                                    .child(format!("· {t}"))
                                            },
                                        ))
                                        .children(installed_in.map(|name| {
                                            Tag::success().outline().rounded_full().small().child(
                                                t!("discover.installed_in", name = name)
                                                    .to_string(),
                                            )
                                        }))
                                        .children(incompatible.then(|| {
                                            Tag::danger()
                                                .outline()
                                                .rounded_full()
                                                .small()
                                                .child(t!("discover.incompatible").to_string())
                                        })),
                                )
                                .child(div().text_sm().text_color(muted).truncate().child(summary)),
                        )
                        .child(action),
                ),
        )
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = ix.map(|ix| ix.row);
    }

    fn loading(&self, _: &App) -> bool {
        self.loading
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        Empty::new().header(
            EmptyHeader::new()
                .title(EmptyTitle::new().child(t!("discover.none").to_string()))
                .description(EmptyDescription::new().child(t!("discover.none_hint").to_string())),
        )
    }
}

enum Status {
    Loading,
    Failed(String),
    Ready { stale: Option<String> },
}

/// The open mod page.
struct Page {
    pos: usize,
    gallery: Entity<CarouselState>,
    tab: PageTab,
    /// The instance Install goes into, when not the active one.
    into: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum PageTab {
    Overview,
    Changelog,
    Versions,
}

/// Discover's tabs.
#[derive(Clone, Copy, PartialEq)]
enum View {
    Mods,
    Packs,
    Vehicles,
    Saves,
}

actions!(discover, [FocusSearch]);

/// Ctrl+F (Cmd+F on macOS) jumps to the search box.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(SEARCH_KEY, FocusSearch, Some("Discover"))]);
}

const SEARCH_KEY: &str = if cfg!(target_os = "macos") {
    "cmd-f"
} else {
    "ctrl-f"
};

pub struct Discover {
    list: Entity<ListState<Mods>>,
    search: Entity<InputState>,
    status: Status,
    page: Option<Page>,
    images: Entity<Images>,
    tasks: Entity<Tasks>,
    view: View,
    /// Packs whose cards show each mod's pinned version.
    open_packs: BTreeSet<String>,
    /// The name a vehicle or save installs as when its own is taken.
    install_as: Entity<InputState>,
    install_as_error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Discover {
    pub fn new(
        images: Entity<Images>,
        tasks: Entity<Tasks>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mods = Mods {
            data: None,
            loading: true,
            query: String::new(),
            hide_installed: false,
            hide_incompatible: false,
            tag: None,
            sort: Sort::Updated,
            visible: Vec::new(),
            selected: None,
            images: images.clone(),
            tasks: tasks.clone(),
            grid: prefs::get(cx).discover_grid,
            columns: 1,
            discover: cx.weak_entity(),
            ratings: crate::site::get(cx).ratings.clone(),
        };
        let list = cx.new(|cx| ListState::new(mods, window, cx));
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("discover.search").to_string()));
        let subscriptions = vec![
            cx.subscribe_in(&list, window, |this, list, event: &ListEvent, _, cx| {
                if let ListEvent::Confirm(ix) = event {
                    let mods = list.read(cx).delegate();
                    // In the grid a row is several mods; the cards open them.
                    let pos = (!mods.grid)
                        .then(|| mods.visible.get(ix.row).copied())
                        .flatten();
                    if let Some(pos) = pos {
                        this.open(pos, cx);
                    }
                }
            }),
            cx.subscribe(&search, |this, search, e: &InputEvent, cx| {
                if let InputEvent::Change = e {
                    let query = search.read(cx).value().to_string();
                    this.update_mods(cx, |m| m.query = query);
                }
            }),
            cx.observe(&images, |this, _, cx| {
                this.list.update(cx, |_, cx| cx.notify());
                cx.notify();
            }),
            // New ratings, follows or notifications from ksamods.gg.
            cx.observe_global::<crate::site::Site>(|this, cx| {
                let ratings = crate::site::get(cx).ratings.clone();
                this.update_mods(cx, |m| m.ratings = ratings);
            }),
            // Installs, removals and a new active instance change the tags.
            cx.subscribe(&tasks, |this, _, _: &Finished, cx| this.reload(cx)),
            cx.observe(&tasks, |this, _, cx| {
                this.list.update(cx, |_, cx| cx.notify());
                cx.notify();
            }),
        ];
        let install_as = cx.new(|cx| InputState::new(window, cx));
        let mut this = Self {
            install_as,
            install_as_error: None,
            list,
            search,
            status: Status::Loading,
            page: None,
            view: View::Mods,
            open_packs: BTreeSet::new(),
            images,
            tasks,
            _subscriptions: subscriptions,
        };
        this.reload(cx);
        this
    }

    /// Whether the index is in, so [`Discover::show`] can find a mod.
    pub fn is_loaded(&self, cx: &App) -> bool {
        self.data(cx).is_some()
    }

    fn data(&self, cx: &App) -> Option<Rc<Data>> {
        self.list.read(cx).delegate().data.clone()
    }

    /// Reads the index (refreshing it when old) and the active instance again.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.status = Status::Loading;
        self.update_mods(cx, |m| m.loading = true);
        let task = cx.background_spawn(async { Data::load() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let data = match result {
                    Ok((data, stale)) => {
                        this.status = Status::Ready { stale };
                        Some(Rc::new(data))
                    }
                    Err(error) => {
                        tracing::error!(%error, "couldn't load the index");
                        this.status = Status::Failed(error);
                        None
                    }
                };
                this.update_mods(cx, |m| {
                    m.loading = false;
                    if data.is_some() {
                        m.data = data;
                    }
                });
            });
        })
        .detach();
    }

    /// Changes the list's settings, then filters again.
    fn update_mods(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Mods)) {
        self.list.update(cx, |list, cx| {
            let mods = list.delegate_mut();
            change(mods);
            mods.refilter();
            cx.notify();
        });
        cx.notify();
    }

    /// Opens mod `id`'s page, on its changelog when asked; false when the
    /// index isn't loaded or doesn't list it.
    pub fn show(&mut self, id: &str, changelog: bool, cx: &mut Context<Self>) -> bool {
        let Some(pos) = self.data(cx).and_then(|d| {
            d.index
                .listings
                .iter()
                .position(|l| l.id.eq_ignore_ascii_case(id))
        }) else {
            return false;
        };
        self.view = View::Mods;
        self.open(pos, cx);
        if changelog && let Some(page) = &mut self.page {
            page.tab = PageTab::Changelog;
        }
        true
    }

    /// Opens what a `ksamods://` link names: a mod's page, a pack's card in
    /// Packs, or a vehicle or save found by its id in their tab. False when
    /// the index doesn't have it (or isn't in yet).
    pub fn show_link(&mut self, link: &Link, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (view, id) = match link {
            Link::Mod(id) => return self.show(id, false, cx),
            Link::Instance(_) => return false,
            Link::Pack(id) => (View::Packs, id),
            Link::Vehicle(id) => (View::Vehicles, id),
            Link::Save(id) => (View::Saves, id),
        };
        let Some(data) = self.data(cx) else {
            return false;
        };
        let found = match view {
            View::Packs => data.index.pack(id).map(|p| p.id.clone()),
            View::Vehicles => data
                .vehicles
                .iter()
                .find(|l| l.id.eq_ignore_ascii_case(id))
                .map(|l| l.id.clone()),
            _ => data
                .saves
                .iter()
                .find(|l| l.id.eq_ignore_ascii_case(id))
                .map(|l| l.id.clone()),
        };
        let Some(id) = found else {
            return false;
        };
        self.page = None;
        self.view = view;
        if view == View::Packs {
            // ponytail: expands the pack's card in place; scroll to it if the
            // pack list grows long.
            self.open_packs.insert(id);
        } else {
            self.search.update(cx, |s, cx| s.set_value(id, window, cx));
        }
        cx.notify();
        true
    }

    /// Shows the Packs tab.
    pub fn show_packs(&mut self, cx: &mut Context<Self>) {
        self.page = None;
        self.view = View::Packs;
        cx.notify();
    }

    fn open(&mut self, pos: usize, cx: &mut Context<Self>) {
        let count = self
            .data(cx)
            .and_then(|d| Some(gallery(d.index.listings[pos].authored.as_ref()?).len()))
            .unwrap_or(0);
        self.page = Some(Page {
            pos,
            gallery: cx.new(|_| CarouselState::new(count)),
            tab: PageTab::Overview,
            into: None,
        });
        cx.notify();
    }

    /// Where each `ksa-image:<id>` in the description (RFC 0058) is cached;
    /// missing ones are still loading or failed.
    fn description_images(&self, a: &Authored, cx: &mut Context<Self>) -> HashMap<String, PathBuf> {
        let mut found = HashMap::new();
        for image in a.images.iter().flat_map(|i| &i.description) {
            if let Some(id) = &image.id
                && let Slot::Ready(path) =
                    self.images.update(cx, |images, cx| images.get(image, cx))
            {
                found.insert(id.clone(), path);
            }
        }
        found
    }

    /// Shows the install plan for the mod at `pos`, then installs it into
    /// `into` (the active instance when `None`) once confirmed.
    fn install_into(
        &mut self,
        pos: usize,
        into: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(data) = self.data(cx) else { return };
        let id = data.index.listings[pos].id.clone();
        self.install_want_into(pos, id, into, window, cx);
    }

    /// Installs a specific release, `id@version`, into the page's instance.
    fn install_want(
        &mut self,
        pos: usize,
        want: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let into = self.page.as_ref().and_then(|p| p.into.clone());
        self.install_want_into(pos, want, into, window, cx);
    }

    fn install_want_into(
        &mut self,
        pos: usize,
        id: String,
        into: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(data) = self.data(cx) else { return };
        let Some(instance) = into.or_else(|| data.active.clone()) else {
            return;
        };
        let name = data.index.listings[pos].name().to_string();
        let words = preview::Words {
            title: t!("plan.install_title", id = name, name = instance).to_string(),
            ok: t!("discover.install").to_string(),
            nothing: Some(t!("plan.nothing_to_do", name = instance).to_string()),
        };
        let plan = {
            let (instance, id) = (instance.clone(), id.clone());
            move || actions::plan_install(&instance, &id)
        };
        let tasks = self.tasks.clone();
        preview::show(window, cx, words, plan, move |cx| {
            actions::install(&tasks, instance.clone(), id.clone(), cx)
        });
    }

    fn install(&mut self, pos: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.install_into(pos, None, window, cx);
    }

    fn render_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // ponytail: the page's width from the window less the kit sidebar's
        // default width and our padding; measure the element if the sidebar
        // ever resizes.
        let width = f32::from(window.viewport_size().width) - 255. - 64.;
        let columns = ((width / CARD_MIN) as usize).max(1);
        let theme = cx.theme().clone();
        let (hide_installed, hide_incompatible, grid, tag, sort, shown, total, tags, packs_count) = {
            let m = self.list.read(cx).delegate();
            (
                m.hide_installed,
                m.hide_incompatible,
                m.grid,
                m.tag.clone(),
                m.sort,
                m.visible.len(),
                m.total(),
                m.top_tags(8),
                m.data
                    .as_ref()
                    .map(|d| d.index.packs.iter().filter(|p| !p.is_delisted()).count()),
            )
        };
        let active = self.data(cx).and_then(|d| d.active.clone());
        if grid && self.list.read(cx).delegate().columns != columns {
            self.list.update(cx, |list, cx| {
                list.delegate_mut().columns = columns;
                cx.notify();
            });
        }
        let alert = match &self.status {
            Status::Failed(e) => Some(Alert::error(
                "index-failed",
                t!("discover.failed", error = e).to_string(),
            )),
            Status::Ready {
                stale: Some(reason),
            } => Some(Alert::warning(
                "index-stale",
                t!("index.stale", reason = reason).to_string(),
            )),
            _ => None,
        };
        let subtitle = active.map(|name| {
            crate::ui::label_value(t!("discover.installs_into").to_string(), name, cx)
                .into_any_element()
        });
        let header = crate::ui::page_header(
            t!("nav.discover").to_string(),
            subtitle,
            Button::new("reload")
                .icon(IconName::RefreshCw)
                .label(t!("discover.reload").to_string())
                .ghost()
                .loading(matches!(self.status, Status::Loading))
                .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
            cx,
        );
        let view = self.view;
        let tabs = TabBar::new("discover-tabs")
            .underline()
            .selected_index(view as usize)
            .child(crate::ui::tab(
                t!("discover.tab_mods").to_string(),
                (view != View::Mods).then_some(total),
                cx,
            ))
            .child(crate::ui::tab(
                t!("discover.tab_packs").to_string(),
                packs_count,
                cx,
            ))
            .child(crate::ui::tab(
                t!("discover.tab_vehicles").to_string(),
                self.data(cx).map(|d| d.vehicles.len()),
                cx,
            ))
            .child(crate::ui::tab(
                t!("discover.tab_saves").to_string(),
                self.data(cx).map(|d| d.saves.len()),
                cx,
            ))
            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                this.view = match ix {
                    0 => View::Mods,
                    1 => View::Packs,
                    2 => View::Vehicles,
                    _ => View::Saves,
                };
                cx.notify();
            }));

        let body = match view {
            View::Mods => {
                let weak = cx.weak_entity();
                let sort_menu = Button::new("sort")
                    .outline()
                    .icon(IconName::ListFilter)
                    .label(sort.label())
                    .dropdown_caret(true)
                    .dropdown_menu(move |menu, _, _| {
                        Sort::ALL.iter().fold(menu, |menu, &s| {
                            let weak = weak.clone();
                            menu.item(PopupMenuItem::new(s.label()).checked(s == sort).on_click(
                                move |_, _, cx| {
                                    weak.update(cx, |d, cx| d.update_mods(cx, |m| m.sort = s))
                                        .ok();
                                },
                            ))
                        })
                    });
                let on = hide_installed as usize + hide_incompatible as usize;
                let weak = cx.weak_entity();
                let filters_menu = Button::new("filters")
                    .outline()
                    .icon(IconName::Funnel)
                    .label(if on > 0 {
                        t!("discover.filters_on", count = on).to_string()
                    } else {
                        t!("discover.filters").to_string()
                    })
                    .dropdown_caret(true)
                    .dropdown_menu(move |menu, _, _| {
                        let (a, b) = (weak.clone(), weak.clone());
                        menu.item(
                            PopupMenuItem::new(t!("discover.hide_installed").to_string())
                                .checked(hide_installed)
                                .on_click(move |_, _, cx| {
                                    a.update(cx, |d, cx| {
                                        d.update_mods(cx, |m| m.hide_installed = !hide_installed)
                                    })
                                    .ok();
                                }),
                        )
                        .item(
                            PopupMenuItem::new(t!("discover.hide_incompatible").to_string())
                                .checked(hide_incompatible)
                                .on_click(move |_, _, cx| {
                                    b.update(cx, |d, cx| {
                                        d.update_mods(cx, |m| {
                                            m.hide_incompatible = !hide_incompatible
                                        })
                                    })
                                    .ok();
                                }),
                        )
                    });
                let view_button = |id: &'static str, icon: IconName, tip: String, on: bool| {
                    Button::new(id)
                        .icon(icon)
                        .ghost()
                        .selected(grid == on)
                        .tooltip(tip)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.update_mods(cx, |m| m.grid = on);
                            // Not worth a toast: the view still switches, it just
                            // isn't remembered (Settings shows a broken file).
                            if let Err(error) = prefs::update(cx, |s| s.discover_grid = on) {
                                tracing::warn!(%error, "couldn't save the Discover view");
                            }
                        }))
                };
                let toolbar = h_flex()
                    .gap_2()
                    .child(
                        div().flex_1().child(
                            Input::new(&self.search)
                                .prefix(
                                    Icon::new(IconName::Search).text_color(theme.muted_foreground),
                                )
                                .suffix(Kbd::new(Keystroke::parse(SEARCH_KEY).expect("valid")))
                                .cleanable(true),
                        ),
                    )
                    .child(sort_menu)
                    .child(filters_menu)
                    .child(
                        h_flex()
                            .p_0p5()
                            .rounded_md()
                            .border_1()
                            .border_color(theme.border)
                            .child(view_button(
                                "view-list",
                                IconName::LayoutList,
                                t!("discover.view_list").to_string(),
                                false,
                            ))
                            .child(view_button(
                                "view-grid",
                                IconName::LayoutGrid,
                                t!("discover.view_grid").to_string(),
                                true,
                            )),
                    );
                let mut hiding = Vec::new();
                if hide_installed {
                    hiding.push(t!("discover.hiding_installed").to_string());
                }
                if hide_incompatible {
                    hiding.push(t!("discover.hiding_incompatible").to_string());
                }
                let count =
                    std::iter::once(t!("discover.shown", shown = shown, total = total).to_string())
                        .chain(hiding)
                        .collect::<Vec<_>>()
                        .join(" · ");
                let chips = h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        crate::ui::chip(
                            "tag-all",
                            t!("discover.tag_all").to_string(),
                            tag.is_none(),
                            cx,
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| this.update_mods(cx, |m| m.tag = None)),
                        ),
                    )
                    .children(tags.into_iter().enumerate().map(|(i, t)| {
                        let picked = tag.as_deref() == Some(t.as_str());
                        let chosen = t.clone();
                        crate::ui::chip(("tag", i), t, picked, cx).on_click(cx.listener(
                            move |this, _, _, cx| {
                                let chosen = (!picked).then(|| chosen.clone());
                                this.update_mods(cx, |m| m.tag = chosen);
                            },
                        ))
                    }));
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .child(toolbar)
                    .child(
                        h_flex().justify_between().gap_4().child(chips).child(
                            div()
                                .flex_none()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(count),
                        ),
                    )
                    .child(List::new(&self.list).flex_1())
                    .into_any_element()
            }
            View::Packs => self.render_packs(cx),
            View::Vehicles => self.render_shared(Kind::Vehicle, cx),
            View::Saves => self.render_shared(Kind::Save, cx),
        };
        v_flex()
            .size_full()
            .key_context("Discover")
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.search.update(cx, |s, cx| s.focus(window, cx));
            }))
            .child(
                v_flex()
                    .px_6()
                    .pt_5()
                    .gap_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(header)
                    .child(tabs),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .px_6()
                    .py_4()
                    .gap_3()
                    .children(alert)
                    .child(body),
            )
    }

    /// The packs in the index, newest version each. Few enough for a plain
    /// column; a pack becomes a new instance.
    fn render_packs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(data) = self.data(cx) else {
            return Skeleton::new().h(px(120.)).w_full().into_any_element();
        };
        let theme = cx.theme().clone();
        let packs: Vec<(&Pack, &PackVersion)> = data
            .index
            .packs
            .iter()
            .filter(|p| !p.is_delisted())
            .filter_map(|p| Some((p, p.newest()?)))
            .collect();
        if packs.is_empty() {
            return Empty::new()
                .header(
                    EmptyHeader::new().title(EmptyTitle::new().child(t!("pack.none").to_string())),
                )
                .into_any_element();
        }
        let header = div()
            .text_color(theme.muted_foreground)
            .child(t!("discover.packs_intro").to_string());
        let cards = packs.into_iter().enumerate().map(|(i, (pack, v))| {
            let a = &v.authored;
            let newer = resolve::newer_members(&data.index, v);
            let open = self.open_packs.contains(&pack.id);
            let size: u64 = a
                .mods
                .iter()
                .filter_map(|m| {
                    let l = data.index.listing(&m.id)?;
                    l.releases.iter().find(|r| r.version == m.version)
                })
                .map(|r| r.download.size)
                .sum();
            let chips = a.mods.iter().enumerate().map(|(j, m)| {
                let name = data
                    .index
                    .listing(&m.id)
                    .map_or(m.id.clone(), |l| l.name().to_string());
                let older = resolve::has_newer(&data.index, &m.id, &m.version);
                let id = m.id.clone();
                h_flex()
                    .id(("pack-mod", i * 1000 + j))
                    .gap_2()
                    .px_3()
                    .py_1()
                    .rounded_full()
                    .border_1()
                    .border_color(theme.border)
                    .text_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.secondary))
                    .child(name)
                    .when(open, |c| {
                        c.child(
                            div()
                                .text_color(theme.muted_foreground)
                                .child(m.version.clone()),
                        )
                    })
                    .when(older, |c| {
                        c.child(div().size(px(8.)).rounded_full().bg(theme.warning))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.show(&id, false, cx);
                        cx.notify();
                    }))
            });
            let view_mods = {
                let id = pack.id.clone();
                cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                    if !this.open_packs.remove(&id) {
                        this.open_packs.insert(id.clone());
                    }
                    cx.notify();
                })
            };
            let warning = (newer > 0).then(|| {
                let text = if newer == a.mods.len() {
                    t!("discover.pack_older_all", count = newer)
                } else {
                    t!("discover.pack_older", count = newer, total = a.mods.len())
                };
                h_flex()
                    .gap_2()
                    .text_sm()
                    .text_color(theme.warning)
                    .child(Icon::new(IconName::TriangleAlert).small())
                    .child(text.to_string())
            });
            let make = {
                let (id, version, name) = (pack.id.clone(), a.version.clone(), a.name.clone());
                let tasks = self.tasks.clone();
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    let words = preview::Words {
                        title: t!("discover.pack_title", name = name).to_string(),
                        ok: t!("discover.pack_ok").to_string(),
                        nothing: None,
                    };
                    let plan = {
                        let (id, version) = (id.clone(), version.clone());
                        move || actions::plan_new_pack(&id, &version)
                    };
                    let (tasks, id, version, name) =
                        (tasks.clone(), id.clone(), version.clone(), name.clone());
                    preview::show(window, cx, words, plan, move |cx| {
                        actions::install_pack(&tasks, id.clone(), version.clone(), name.clone(), cx)
                    });
                }
            };
            let byline = format!(
                "{} · {}{}",
                t!("discover.by", authors = a.authors.join(", ")),
                crate::ui::mod_count(a.mods.len()),
                if size > 0 {
                    format!(" · {}", size_text(size))
                } else {
                    String::new()
                },
            );
            v_flex()
                .gap_3()
                .p_5()
                .border_1()
                .border_color(theme.border)
                .rounded_lg()
                .child(
                    h_flex()
                        .gap_2()
                        .items_start()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_baseline()
                                        .child(
                                            div()
                                                .text_lg()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(a.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(theme.muted_foreground)
                                                .child(a.version.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(theme.muted_foreground)
                                        .child(byline),
                                ),
                        )
                        .child(
                            Button::new(("view-mods", i))
                                .label(t!("discover.pack_view").to_string())
                                .outline()
                                .small()
                                .selected(open)
                                .on_click(view_mods),
                        )
                        .child(
                            Button::new(("make-instance", i))
                                .icon(IconName::Plus)
                                .label(t!("discover.pack_ok").to_string())
                                .primary()
                                .small()
                                .on_click(make),
                        ),
                )
                .child(div().child(a.summary.clone()))
                .child(h_flex().gap_2().flex_wrap().children(chips))
                .children(warning)
        });
        v_flex()
            .id("packs")
            .flex_1()
            .gap_3()
            .child(header)
            .children(cards)
            .overflow_y_scrollbar()
            .into_any_element()
    }

    /// The index's vehicles or saves as cards, each with what it needs and
    /// an Install into the active instance.
    fn render_shared(&mut self, kind: Kind, cx: &mut Context<Self>) -> AnyElement {
        let Some(data) = self.data(cx) else {
            return Skeleton::new().h(px(120.)).w_full().into_any_element();
        };
        let theme = cx.theme().clone();
        let listings = match kind {
            Kind::Vehicle => &data.vehicles,
            Kind::Save => &data.saves,
        };
        if listings.is_empty() {
            return Empty::new()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(t!("discover.shared_none").to_string()))
                        .description(
                            EmptyDescription::new().child(t!("discover.shared_hint").to_string()),
                        ),
                )
                .into_any_element();
        }
        let query = self.search.read(cx).value().to_string();
        let hits = search::search_in(listings, &query);
        let cards: Vec<AnyElement> = hits
            .into_iter()
            .enumerate()
            .filter_map(|(i, listing)| {
                let a = listing.authored.as_ref()?;
                let release = data.latest(listing)?;
                let needs: Vec<String> = release
                    .dependencies
                    .iter()
                    .filter_map(|d| d.id.clone())
                    .collect();
                let byline = format!(
                    "{} · {} · {}",
                    t!("discover.by", authors = a.authors.join(", ")),
                    release.version,
                    size_text(release.download.size)
                );
                let install = {
                    let id = listing.id.clone();
                    let name = shared::own_name(listing);
                    cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
                        this.install_shared(kind, id.clone(), name.clone(), window, cx)
                    })
                };
                let preview = (kind == Kind::Vehicle).then(|| {
                    let (id, release, title) = (
                        listing.id.clone(),
                        release.clone(),
                        t!("preview.title", name = a.name).to_string(),
                    );
                    let instance = data.active.clone();
                    move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        let (id, release, instance) =
                            (id.clone(), release.clone(), instance.clone());
                        crate::vehicle_view::open(
                            title.clone(),
                            move || {
                                ksamods_ops::preview::listed(instance.as_deref(), &id, &release)
                                    .map_err(|e| ksamods_ops::text::error(&e))
                            },
                            window,
                            cx,
                        )
                    }
                });
                let icon = icon(&self.images, listing, px(48.), cx);
                Some(
                    h_flex()
                        .gap_4()
                        .p_4()
                        .items_start()
                        .border_1()
                        .border_color(theme.border)
                        .rounded_lg()
                        .child(icon)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(a.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(theme.muted_foreground)
                                        .child(byline),
                                )
                                .child(div().child(a.summary.clone()))
                                .when(!needs.is_empty(), |c| {
                                    c.child(
                                        div().text_sm().text_color(theme.muted_foreground).child(
                                            t!("discover.shared_needs", mods = needs.join(", "))
                                                .to_string(),
                                        ),
                                    )
                                }),
                        )
                        .when_some(preview, |row, preview| {
                            row.child(
                                Button::new(("preview-shared", i))
                                    .label(t!("preview.button").to_string())
                                    .outline()
                                    .small()
                                    .disabled(data.active.is_none())
                                    .on_click(preview),
                            )
                        })
                        .child(
                            Button::new(("install-shared", i))
                                .icon(IconName::Plus)
                                .label(t!("discover.install").to_string())
                                .primary()
                                .small()
                                .disabled(data.active.is_none())
                                .on_click(install),
                        )
                        .into_any_element(),
                )
            })
            .collect();
        v_flex()
            .id("shared")
            .flex_1()
            .gap_3()
            .child(Input::new(&self.search))
            .children(cards)
            .overflow_y_scrollbar()
            .into_any_element()
    }

    /// Installs a vehicle or save into the active instance, first asking for
    /// another name when its own is taken there (RFC 0085 install step 4).
    fn install_shared(
        &mut self,
        kind: Kind,
        id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(instance) = self.data(cx).and_then(|d| d.active.clone()) else {
            return;
        };
        if shared::check_name(Some(&instance), kind, &name).is_ok() {
            actions::install_shared(&self.tasks, instance, kind, id, None, cx);
            return;
        }
        self.install_as_error = None;
        self.install_as.update(cx, |input, cx| {
            input.set_value(format!("{name} 2"), window, cx);
            input.focus(window, cx);
        });
        let this = cx.entity().downgrade();
        let input = self.install_as.clone();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let error = this
                .upgrade()
                .and_then(|this| this.read(cx).install_as_error.clone());
            let (this, instance, id) = (this.clone(), instance.clone(), id.clone());
            alert
                .title(t!("discover.shared_taken", name = name).to_string())
                .child(
                    v_flex().gap_2().child(Input::new(&input)).child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().danger)
                            .when(error.is_none(), |d| {
                                d.text_color(cx.theme().muted_foreground)
                            })
                            .child(
                                error.unwrap_or_else(|| {
                                    t!("discover.shared_taken_hint").to_string()
                                }),
                            ),
                    ),
                )
                .confirm()
                .ok_text(t!("discover.install").to_string())
                .on_ok(move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        let to = this.install_as.read(cx).value().to_string();
                        match shared::check_name(Some(&instance), kind, &to) {
                            Ok(()) => {
                                actions::install_shared(
                                    &this.tasks,
                                    instance.clone(),
                                    kind,
                                    id.clone(),
                                    Some(to),
                                    cx,
                                );
                                true
                            }
                            Err(e) => {
                                this.install_as_error = Some(ksamods_ops::text::error(&e));
                                window.refresh();
                                false
                            }
                        }
                    })
                    .unwrap_or(true)
                })
        });
    }

    /// The side panel's Install: into the picked instance, with the loader
    /// note, or what's happening instead.
    fn install_panel(&self, data: &Data, page: &Page, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let listing = &data.index.listings[page.pos];
        let into = page.into.clone().or_else(|| data.active.clone());
        let pos = page.pos;
        let progress = self.tasks.read(cx).progress_of(&listing.id);
        let installed_in_active = into == data.active && data.is_installed(listing);
        let main: AnyElement = if let Some(progress) = progress {
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .justify_between()
                        .text_sm()
                        .child(t!("discover.installing").to_string())
                        .children(progress.map(|p| format!("{:.0}%", p * 100.))),
                )
                .child(
                    Progress::new("page-progress")
                        .value(progress.unwrap_or(0.) * 100.)
                        .loading(progress.is_none()),
                )
                .into_any_element()
        } else if installed_in_active {
            Button::new("installed")
                .w_full()
                .outline()
                .icon(IconName::Check)
                .label(t!("discover.installed").to_string())
                .disabled(true)
                .into_any_element()
        } else {
            let target = into.clone();
            Button::new("install")
                .w_full()
                .primary()
                .icon(IconName::Plus)
                .label(t!("discover.install").to_string())
                .disabled(into.is_none())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.install_into(pos, target.clone(), window, cx)
                }))
                .into_any_element()
        };
        let names = data.instances.clone();
        let chosen = into.clone();
        let weak = cx.weak_entity();
        let picker = Button::new("into")
            .w_full()
            .outline()
            .label(match &into {
                Some(name) => t!("discover.into", name = name).to_string(),
                None => t!("discover.no_instance").to_string(),
            })
            .dropdown_caret(true)
            .disabled(names.is_empty())
            .dropdown_menu(move |menu, _, _| {
                names.iter().fold(menu, |menu, n| {
                    let (weak, n2) = (weak.clone(), n.clone());
                    menu.item(
                        PopupMenuItem::new(n.clone())
                            .checked(chosen.as_ref() == Some(n))
                            .on_click(move |_, _, cx| {
                                weak.update(cx, |d, cx| {
                                    if let Some(page) = d.page.as_mut() {
                                        page.into = Some(n2.clone());
                                    }
                                    cx.notify();
                                })
                                .ok();
                            }),
                    )
                })
            });
        let loader_note = data
            .latest(listing)
            .and_then(|r| r.loader.as_ref())
            .map(|l| {
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(t!("discover.loader_note", loader = l.id).to_string())
            });
        crate::ui::card(cx)
            .p_4()
            .gap_3()
            .child(main)
            .child(picker)
            .children(loader_note)
            .into_any_element()
    }

    fn render_page(&mut self, page: &Page, cx: &mut Context<Self>) -> AnyElement {
        let Some(data) = self.data(cx) else {
            return div().into_any_element();
        };
        let listing = &data.index.listings[page.pos];
        let Some(a) = listing.authored.as_ref() else {
            return div().into_any_element();
        };
        let theme = cx.theme().clone();
        let release = data.latest(listing);

        // Details: label on the left, value on the right, a line between.
        let mut details: Vec<(String, String)> = Vec::new();
        if let Some(r) = release {
            details.push((t!("discover.version").to_string(), r.version.clone()));
            if let Some(d) = &r.release_date {
                // RFC 3339; the day is enough here.
                details.push((
                    t!("discover.released").to_string(),
                    d.get(..10).unwrap_or(d).to_string(),
                ));
            }
            details.push((
                t!("discover.game").to_string(),
                match (&r.game_min, &r.game_max) {
                    (Some(min), Some(max)) => format!("{min} – {max}"),
                    (Some(min), None) => format!("{min}+"),
                    _ => t!("discover.game_any").to_string(),
                },
            ));
            if let Some(l) = &r.loader {
                details.push((t!("discover.loader").to_string(), l.id.clone()));
            }
            details.push((
                t!("discover.download_size").to_string(),
                size_text(r.download.size),
            ));
            if let Some(size) = r.install_size {
                details.push((t!("discover.install_size").to_string(), size_text(size)));
            }
        }
        if let Some(license) = &a.license {
            details.push((t!("discover.license").to_string(), license.clone()));
        }
        let details =
            crate::ui::card(cx)
                .px_4()
                .py_2()
                .children(details.into_iter().enumerate().map(|(i, (label, value))| {
                    h_flex()
                        .justify_between()
                        .py_2()
                        .when(i > 0, |this| this.border_t_1().border_color(theme.border))
                        .child(div().text_color(theme.muted_foreground).child(label))
                        .child(div().child(value))
                }));
        let links = (!a.links.is_empty()).then(|| {
            crate::ui::card(cx)
                .p_2()
                .children(a.links.iter().enumerate().map(|(i, (label, url))| {
                    let url = url.clone();
                    Button::new(("link", i))
                        .ghost()
                        .icon(IconName::ExternalLink)
                        .label(capitalized(label))
                        .justify_start()
                        .on_click(move |_, _, cx| cx.open_url(&url))
                }))
        });
        let side = v_flex()
            .w(px(300.))
            .flex_none()
            .gap_4()
            .child(self.install_panel(&data, page, cx))
            .child(details)
            .children(links);

        let main = match page.tab {
            PageTab::Overview => self.overview(a, listing, page, cx),
            PageTab::Changelog => self.changelog(listing, cx),
            PageTab::Versions => self.versions(&data, listing, cx),
        };

        let author = a.authors.join(", ");
        v_flex()
            .id("mod-page")
            .size_full()
            .child(
                v_flex()
                    .px_6()
                    .pt_4()
                    .gap_4()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .id("breadcrumb")
                            .gap_2()
                            .text_color(theme.muted_foreground)
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme.foreground))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.page = None;
                                cx.notify();
                            }))
                            .child(Icon::new(IconName::ArrowLeft))
                            .child(format!(
                                "{} / {}",
                                t!("nav.discover"),
                                t!("discover.tab_mods")
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_4()
                            .items_start()
                            .child(icon(&self.images, listing, px(64.), cx))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_2xl()
                                            .font_weight(FontWeight::BOLD)
                                            .child(a.name.clone()),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .flex_wrap()
                                            .text_sm()
                                            .text_color(theme.muted_foreground)
                                            .child(t!("discover.by", authors = author).to_string())
                                            .children(a.tags.iter().map(|t| {
                                                Tag::secondary()
                                                    .outline()
                                                    .rounded_full()
                                                    .small()
                                                    .child(t.clone())
                                            }))
                                            .children(
                                                (data.compat(listing) == Compat::Incompatible)
                                                    .then(|| {
                                                        Tag::danger()
                                                            .outline()
                                                            .rounded_full()
                                                            .small()
                                                            .child(
                                                                t!("discover.incompatible")
                                                                    .to_string(),
                                                            )
                                                    }),
                                            ),
                                    )
                                    .child(div().child(a.summary.clone()))
                                    .child(self.social(listing, cx)),
                            ),
                    )
                    .child(
                        TabBar::new("page-tabs")
                            .underline()
                            .selected_index(page.tab as usize)
                            .child(crate::ui::tab(
                                t!("discover.overview").to_string(),
                                None,
                                cx,
                            ))
                            .child(crate::ui::tab(
                                t!("discover.changelog").to_string(),
                                None,
                                cx,
                            ))
                            .child(crate::ui::tab(
                                t!("discover.versions").to_string(),
                                Some(listing.releases.len()),
                                cx,
                            ))
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                if let Some(page) = this.page.as_mut() {
                                    page.tab = match ix {
                                        0 => PageTab::Overview,
                                        1 => PageTab::Changelog,
                                        _ => PageTab::Versions,
                                    };
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .id("page-body")
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .gap_6()
                    .px_6()
                    .py_5()
                    .child(v_flex().flex_1().min_w_0().gap_4().child(main))
                    .child(side)
                    .overflow_y_scrollbar(),
            )
            .into_any_element()
    }

    /// The mod's rating on ksamods.gg, and buttons to rate and follow it.
    fn social(&self, listing: &Listing, cx: &mut Context<Self>) -> AnyElement {
        let site = crate::site::get(cx);
        let rating = site
            .ratings
            .get(&listing.id)
            .map_or_else(|| t!("site.not_rated").to_string(), crate::site::stars);
        let rate = match site.mine.get(&listing.id) {
            Some(mine) => t!("site.your_rating", stars = mine.rating).to_string(),
            None => t!("site.rate").to_string(),
        };
        let following = site.follows.contains(&listing.id);
        let (id, id2, name) = (
            listing.id.clone(),
            listing.id.clone(),
            listing.name().to_string(),
        );
        h_flex()
            .gap_2()
            .pt_1()
            .text_sm()
            .child(div().text_color(cx.theme().muted_foreground).child(rating))
            .child(Button::new("rate").small().outline().label(rate).on_click(
                move |_, window, cx| crate::site::ask_rating(id.clone(), name.clone(), window, cx),
            ))
            .child(
                Button::new("follow")
                    .small()
                    .outline()
                    .icon(IconName::Bell)
                    .label(if following {
                        t!("site.following").to_string()
                    } else {
                        t!("site.follow").to_string()
                    })
                    .on_click(move |_, window, cx| {
                        crate::site::toggle_follow(id2.clone(), window, cx)
                    }),
            )
            .into_any_element()
    }

    /// The gallery with thumbnails under it, then the description.
    fn overview(
        &mut self,
        a: &Authored,
        listing: &Listing,
        page: &Page,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let images = gallery(a);
        let selected = page.gallery.read(cx).selected_index().unwrap_or(0);
        let slots: Vec<Slot> = images
            .iter()
            .map(|image| self.images.update(cx, |images, cx| images.get(image, cx)))
            .collect();
        let picture = |slot: &Slot, fit: ObjectFit| match slot {
            Slot::Ready(path) => img(path.clone())
                .size_full()
                .object_fit(fit)
                .into_any_element(),
            Slot::Loading => Skeleton::new().size_full().into_any_element(),
            Slot::Failed => div().into_any_element(),
        };
        let slides: Vec<CarouselItem> = slots
            .iter()
            .enumerate()
            .map(|(i, slot)| {
                CarouselItem::new(("slide", i), i, &page.gallery)
                    .child(picture(slot, ObjectFit::Contain))
            })
            .collect();
        let thumbs = (slots.len() > 1).then(|| {
            h_flex()
                .gap_2()
                .children(slots.iter().enumerate().map(|(i, slot)| {
                    let state = page.gallery.clone();
                    div()
                        .id(("thumb", i))
                        .flex_1()
                        .h(px(64.))
                        .max_w(px(120.))
                        .rounded_md()
                        .overflow_hidden()
                        .bg(theme.secondary)
                        .border_2()
                        .border_color(if i == selected {
                            theme.foreground
                        } else {
                            theme.transparent
                        })
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            state.update(cx, |s, cx| {
                                s.select_index(i, cx);
                            });
                        })
                        .child(picture(slot, ObjectFit::Cover))
                }))
        });
        let description = a.description.clone().map(|d| {
            let found = self.description_images(a, cx);
            let key = format!("description-{}-{}", listing.id, found.len());
            // A client shows no other image in a description (RFC 0058).
            TextView::markdown(SharedString::from(key), d).image_source(move |uri| {
                match uri.strip_prefix("ksa-image:").and_then(|id| found.get(id)) {
                    Some(path) => ImageSource::from(path.clone()),
                    None => ImageSource::from(""),
                }
            })
        });
        v_flex()
            .gap_3()
            .children((!slides.is_empty()).then(|| {
                Carousel::new("gallery", &page.gallery)
                    .w_full()
                    .h(px(320.))
                    .rounded_lg()
                    .bg(theme.secondary)
                    .child(
                        CarouselContent::new(&page.gallery)
                            .h_full()
                            .children(slides),
                    )
                    .child(CarouselPrevious::new(&page.gallery))
                    .child(CarouselNext::new(&page.gallery))
            }))
            .children(thumbs)
            .children(description)
            .into_any_element()
    }

    /// Each release's notes, newest first.
    fn changelog(&mut self, listing: &Listing, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut releases: Vec<&Release> = listing.releases.iter().collect();
        releases.sort_by(|a, b| b.release_date.cmp(&a.release_date));
        let any = releases
            .iter()
            .any(|r| r.changelog_text.is_some() || r.changelog.is_some());
        if !any {
            return Empty::new()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(t!("discover.no_changelog").to_string())),
                )
                .into_any_element();
        }
        v_flex()
            .gap_5()
            .children(releases.into_iter().enumerate().map(|(i, r)| {
                let date = r
                    .release_date
                    .as_deref()
                    .map(|d| d.get(..10).unwrap_or(d).to_string());
                let link = r.changelog.clone();
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(r.version.clone()),
                            )
                            .children(date.map(|d| {
                                div().text_sm().text_color(theme.muted_foreground).child(d)
                            }))
                            .children(link.map(|url| {
                                Button::new(("notes", i))
                                    .ghost()
                                    .small()
                                    .icon(IconName::ExternalLink)
                                    .on_click(move |_, _, cx| cx.open_url(&url))
                            })),
                    )
                    .children(r.changelog_text.clone().map(|text| {
                        TextView::markdown(
                            SharedString::from(format!("changelog-{}-{}", listing.id, r.version)),
                            text,
                        )
                    }))
            }))
            .into_any_element()
    }

    /// Every release: version, date, game builds, and Install for that one.
    fn versions(&mut self, data: &Data, listing: &Listing, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut releases: Vec<&Release> = listing.releases.iter().collect();
        releases.sort_by(|a, b| b.release_date.cmp(&a.release_date));
        let pos = data
            .index
            .listings
            .iter()
            .position(|l| std::ptr::eq(l, listing))
            .unwrap_or(0);
        let header = h_flex()
            .px_4()
            .py_2()
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(div().w(px(120.)).child(t!("discover.version").to_string()))
            .child(div().w(px(120.)).child(t!("discover.released").to_string()))
            .child(div().flex_1().child(t!("discover.game").to_string()));
        crate::ui::card(cx)
            .child(header)
            .children(releases.into_iter().enumerate().map(|(i, r)| {
                let compat = compat::of(r, data.game_revision);
                let want = format!("{}@{}", listing.id, r.version);
                h_flex()
                    .px_4()
                    .py_2()
                    .gap_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .w(px(120.))
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(r.version.clone()),
                            )
                            .children(r.yanked.then(|| {
                                Tag::danger()
                                    .small()
                                    .child(t!("discover.yanked").to_string())
                            })),
                    )
                    .child(
                        div().w(px(120.)).text_color(theme.muted_foreground).child(
                            r.release_date
                                .as_deref()
                                .map(|d| d.get(..10).unwrap_or(d).to_string())
                                .unwrap_or_default(),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_color(if compat == Compat::Incompatible {
                                theme.danger
                            } else {
                                theme.muted_foreground
                            })
                            .child(match (&r.game_min, &r.game_max) {
                                (Some(min), Some(max)) => format!("{min} – {max}"),
                                (Some(min), None) => format!("{min}+"),
                                _ => t!("discover.game_any").to_string(),
                            }),
                    )
                    .child(
                        Button::new(("install-version", i))
                            .outline()
                            .small()
                            .label(t!("discover.install").to_string())
                            .disabled(data.active.is_none() || r.yanked)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.install_want(pos, want.clone(), window, cx)
                            })),
                    )
            }))
            .into_any_element()
    }
}

impl Render for Discover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.page.take() {
            Some(page) => {
                let element = self.render_page(&page, cx);
                // The back button clears the page during the next event, not now.
                self.page.get_or_insert(page);
                element
            }
            None => self.render_list(window, cx).into_any_element(),
        }
    }
}

/// Whether `text` places the image `id` (as `ksa-image:<id>` in a link target).
fn referenced(text: &str, id: &str) -> bool {
    [")", " "]
        .iter()
        .any(|end| text.contains(&format!("ksa-image:{id}{end}")))
}

/// Description images the description doesn't place itself, for the gallery.
fn gallery(a: &Authored) -> Vec<Image> {
    let text = a.description.as_deref().unwrap_or("");
    a.images
        .iter()
        .flat_map(|i| &i.description)
        .filter(|image| !image.id.as_deref().is_some_and(|id| referenced(text, id)))
        .cloned()
        .collect()
}

/// "homepage" -> "Homepage", for link names from the index.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{gallery, referenced};
    use ksamods_ops::ksamods_core::model::Authored;

    #[test]
    fn gallery_skips_images_the_description_places() {
        let a: Authored = serde_json::from_value(serde_json::json!({
            "spec_version": 1, "id": "M", "type": "mod", "name": "M",
            "authors": ["a"], "summary": "s",
            "description": "![x](ksa-image:a) and ![y](ksa-image:ab \"t\")",
            "images": { "description": [
                { "id": "a", "url": "u", "sha256": "0" },
                { "id": "ab", "url": "u", "sha256": "1" },
                { "id": "b", "url": "u", "sha256": "2" }
            ]}
        }))
        .unwrap();
        assert!(referenced(a.description.as_deref().unwrap(), "a"));
        assert!(!referenced("ksa-image:ab)", "a"));
        let left: Vec<_> = gallery(&a).into_iter().map(|i| i.id.unwrap()).collect();
        assert_eq!(left, ["b"]);
    }
}

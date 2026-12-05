//! Discover: search the index, filter, and open a mod's page.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::carousel::{
    Carousel, CarouselContent, CarouselItem, CarouselNext, CarouselPrevious, CarouselState,
};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::description_list::{DescriptionItem, DescriptionList};
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use gpui_kit::component::list::{List, ListDelegate, ListEvent, ListItem, ListState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IndexPath, Selectable, Sizable, h_flex, v_flex,
};
use gpui_kit::*;
use ksamods_ops::ksamods_core::channel::{self, Channel};
use ksamods_ops::ksamods_core::compat::{self, Compat};
use ksamods_ops::ksamods_core::model::{
    Authored, ContentType, Image, Index, Listing, Pack, PackVersion, Release,
};
use ksamods_ops::ksamods_core::resolve;
use ksamods_ops::ksamods_core::search;
use ksamods_ops::ksamods_index::{MAX_AGE, Policy};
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
    game_revision: Option<u64>,
    channel: Channel,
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
        let game_revision = env::game(&settings)
            .and_then(|g| g.version)
            .map(|v| v.revision);
        let data = Data {
            index: loaded.index,
            installed,
            active,
            game_revision,
            channel: settings.channel,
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

fn badges(data: &Data, listing: &Listing) -> Vec<Tag> {
    let mut tags = Vec::new();
    if data.is_installed(listing) {
        tags.push(Tag::success().child(t!("discover.installed").to_string()));
    }
    match data.compat(listing) {
        Compat::Incompatible => {
            tags.push(Tag::danger().child(t!("discover.incompatible").to_string()))
        }
        Compat::Unknown => tags.push(Tag::warning().child(t!("discover.unknown").to_string())),
        Compat::Compatible => {}
    }
    tags
}

/// The list's rows: the mods that match the search and filters.
pub struct Mods {
    data: Option<Rc<Data>>,
    loading: bool,
    query: String,
    hide_installed: bool,
    hide_incompatible: bool,
    /// Positions in `data.index.listings`, in search order.
    visible: Vec<usize>,
    selected: Option<usize>,
    images: Entity<Images>,
    /// Cards instead of rows: each list row then holds `columns` cards.
    grid: bool,
    columns: usize,
    /// Cards open the mod page themselves; the list only knows rows.
    discover: WeakEntity<Discover>,
}

/// The narrowest a card gets, gap included.
const CARD_MIN: f32 = 260.;

impl Mods {
    fn card(&self, data: &Data, pos: usize, cx: &mut App) -> AnyElement {
        let listing = &data.index.listings[pos];
        let version = data.latest(listing).map(|r| r.version.clone());
        let summary = listing
            .authored
            .as_ref()
            .map(|a| a.summary.clone())
            .unwrap_or_default();
        let discover = self.discover.clone();
        let theme = cx.theme();
        let (muted, foreground, border, hover) = (
            theme.muted_foreground,
            theme.foreground,
            theme.border,
            theme.tokens.list_hover,
        );
        v_flex()
            .id(("card", pos))
            .flex_1()
            .min_w_0()
            // The list makes every row as tall as the first, so cards are fixed.
            .h(px(166.))
            .overflow_hidden()
            .gap_2()
            .p_3()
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
                h_flex()
                    .gap_3()
                    .child(icon(&self.images, listing, px(56.), cx))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(listing.name().to_string()),
                            )
                            .children(version.map(|v| div().text_xs().text_color(muted).child(v))),
                    ),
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
            .child(h_flex().gap_1().flex_wrap().children(badges(data, listing)))
            .into_any_element()
    }

    fn refilter(&mut self) {
        self.visible = match &self.data {
            None => Vec::new(),
            Some(data) => {
                let all = &data.index.listings;
                search::search(&data.index, &self.query)
                    .into_iter()
                    .filter(|l| {
                        l.authored.as_ref().map(|a| a.content_type) == Some(ContentType::Mod)
                    })
                    .filter(|l| !(self.hide_installed && data.is_installed(l)))
                    .filter(|l| !(self.hide_incompatible && data.compat(l) == Compat::Incompatible))
                    // ponytail: linear lookup back to the position, fine for
                    // hundreds of listings; keep positions in search() if it grows.
                    .filter_map(|l| all.iter().position(|x| std::ptr::eq(x, l)))
                    .collect()
            }
        };
        self.selected = None;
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
        let listing = &data.index.listings[*self.visible.get(ix.row)?];
        let version = data.latest(listing).map(|r| r.version.clone());
        let summary = listing
            .authored
            .as_ref()
            .map(|a| a.summary.clone())
            .unwrap_or_default();
        let muted = cx.theme().muted_foreground;
        Some(
            ListItem::new(ix)
                .selected(self.selected == Some(ix.row))
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .py_1()
                        .child(icon(&self.images, listing, px(44.), cx))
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
                                                .child(listing.name().to_string()),
                                        )
                                        .children(
                                            version.map(|v| {
                                                div().text_xs().text_color(muted).child(v)
                                            }),
                                        ),
                                )
                                .child(div().text_sm().text_color(muted).truncate().child(summary)),
                        )
                        .children(badges(&data, listing)),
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
}

pub struct Discover {
    list: Entity<ListState<Mods>>,
    status: Status,
    page: Option<Page>,
    images: Entity<Images>,
    tasks: Entity<Tasks>,
    /// The packs view instead of the mods list.
    packs: bool,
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
            visible: Vec::new(),
            selected: None,
            images: images.clone(),
            grid: prefs::get(cx).discover_grid,
            columns: 1,
            discover: cx.weak_entity(),
        };
        let list = cx.new(|cx| ListState::new(mods, window, cx).searchable(true));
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
            cx.observe(&images, |this, _, cx| {
                this.list.update(cx, |_, cx| cx.notify());
                cx.notify();
            }),
            // Installs, removals and a new active instance change the tags.
            cx.subscribe(&tasks, |this, _, _: &Finished, cx| this.reload(cx)),
            cx.observe(&tasks, |_, _, cx| cx.notify()),
        ];
        let mut this = Self {
            list,
            status: Status::Loading,
            page: None,
            packs: false,
            images,
            tasks,
            _subscriptions: subscriptions,
        };
        this.reload(cx);
        this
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

    fn open(&mut self, pos: usize, cx: &mut Context<Self>) {
        let count = self
            .data(cx)
            .and_then(|d| Some(gallery(d.index.listings[pos].authored.as_ref()?).len()))
            .unwrap_or(0);
        self.page = Some(Page {
            pos,
            gallery: cx.new(|_| CarouselState::new(count)),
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

    /// Install into the active instance, or why that can't happen now.
    fn install_button(
        &self,
        data: &Data,
        listing: &Listing,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let installed = data.is_installed(listing);
        let busy = data
            .active
            .as_deref()
            .is_some_and(|name| self.tasks.read(cx).is_running(&actions::mods_key(name)));
        let button = Button::new("install")
            .icon(IconName::Plus)
            .primary()
            .loading(busy)
            .disabled(installed || busy || data.active.is_none());
        let button = match &data.active {
            None => button
                .label(t!("discover.install").to_string())
                .tooltip(t!("discover.no_instance").to_string()),
            Some(_) if installed => button.label(t!("discover.installed").to_string()),
            Some(name) => {
                let (name, id) = (name.clone(), listing.id.clone());
                button
                    .label(t!("discover.install_into", name = name).to_string())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        actions::install(&this.tasks, name.clone(), id.clone(), cx)
                    }))
            }
        };
        h_flex().child(button)
    }

    fn render_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // ponytail: the page's width from the window less the kit sidebar's
        // default width and our padding; measure the element if the sidebar
        // ever resizes.
        let width = f32::from(window.viewport_size().width) - 255. - 32.;
        let columns = ((width / CARD_MIN) as usize).max(1);
        let (hide_installed, hide_incompatible, grid) = {
            let m = self.list.read(cx).delegate();
            (m.hide_installed, m.hide_incompatible, m.grid)
        };
        if grid && self.list.read(cx).delegate().columns != columns {
            self.list.update(cx, |list, cx| {
                list.delegate_mut().columns = columns;
                cx.notify();
            });
        }
        let view = |id: &'static str, icon: IconName, tip: String, on: bool| {
            Button::new(id)
                .icon(icon)
                .ghost()
                .small()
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
        let packs = self.packs;
        let filters = (!packs).then(|| {
            h_flex()
                .gap_4()
                .child(
                    Checkbox::new("hide-installed")
                        .label(t!("discover.hide_installed").to_string())
                        .checked(hide_installed)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            let checked = *checked;
                            this.update_mods(cx, |m| m.hide_installed = checked);
                        })),
                )
                .child(
                    Checkbox::new("hide-incompatible")
                        .label(t!("discover.hide_incompatible").to_string())
                        .checked(hide_incompatible)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            let checked = *checked;
                            this.update_mods(cx, |m| m.hide_incompatible = checked);
                        })),
                )
        });
        let views = (!packs).then(|| {
            h_flex()
                .child(view(
                    "view-list",
                    IconName::LayoutList,
                    t!("discover.view_list").to_string(),
                    false,
                ))
                .child(view(
                    "view-grid",
                    IconName::LayoutGrid,
                    t!("discover.view_grid").to_string(),
                    true,
                ))
        });
        let body = if packs {
            self.render_packs(cx)
        } else {
            List::new(&self.list)
                .search_placeholder(t!("discover.search").to_string())
                .flex_1()
                .into_any_element()
        };
        v_flex()
            .size_full()
            .gap_3()
            .p_4()
            .children(alert)
            .child(
                h_flex()
                    .gap_6()
                    .child(
                        TabBar::new("discover-tabs")
                            .underline()
                            .selected_index(packs as usize)
                            .child(Tab::new().label(t!("discover.tab_mods").to_string()))
                            .child(Tab::new().label(t!("discover.tab_packs").to_string()))
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.packs = *ix == 1;
                                cx.notify();
                            })),
                    )
                    .children(filters)
                    .child(div().flex_1())
                    .children(views)
                    .child(
                        Button::new("reload")
                            .icon(IconName::RefreshCw)
                            .label(t!("discover.reload").to_string())
                            .ghost()
                            .small()
                            .disabled(matches!(self.status, Status::Loading))
                            .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                    ),
            )
            .child(body)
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
        let cards = packs.into_iter().enumerate().map(|(i, (pack, v))| {
            let a = &v.authored;
            let newer = resolve::newer_members(&data.index, v);
            let members = a
                .mods
                .iter()
                .map(|m| {
                    data.index
                        .listing(&m.id)
                        .map_or(m.id.clone(), |l| l.name().to_string())
                })
                .collect::<Vec<_>>()
                .join(", ");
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
            v_flex()
                .gap_2()
                .p_4()
                .border_1()
                .border_color(theme.border)
                .rounded_lg()
                .child(
                    h_flex()
                        .gap_2()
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
                        )
                        .child(div().flex_1())
                        .child(
                            Button::new(("make-instance", i))
                                .icon(IconName::Plus)
                                .label(t!("discover.pack_ok").to_string())
                                .primary()
                                .small()
                                .on_click(make),
                        ),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(t!("discover.by", authors = a.authors.join(", ")).to_string()),
                )
                .child(div().child(a.summary.clone()))
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(t!("discover.pack_mods", list = members).to_string()),
                )
                .children((newer > 0).then(|| {
                    h_flex().child(
                        Tag::warning().small().child(
                            t!("pack.newer", count = newer, total = a.mods.len()).to_string(),
                        ),
                    )
                }))
        });
        v_flex()
            .id("packs")
            .flex_1()
            .gap_3()
            .children(cards)
            .overflow_y_scrollbar()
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
        let release = data.latest(listing);

        let mut facts = DescriptionList::vertical().columns(3).bordered(true);
        if let Some(r) = release {
            facts = facts
                .item(t!("discover.version").to_string(), r.version.clone(), 1)
                .item(
                    t!("discover.released").to_string(),
                    // RFC 3339; the day is enough here.
                    r.release_date
                        .as_deref()
                        .map(|d| d.get(..10).unwrap_or(d).to_string())
                        .unwrap_or_default(),
                    1,
                )
                .item(
                    t!("discover.game").to_string(),
                    match (&r.game_min, &r.game_max) {
                        (Some(min), Some(max)) => format!("{min} – {max}"),
                        (Some(min), None) => format!("{min}+"),
                        _ => t!("discover.game_any").to_string(),
                    },
                    1,
                )
                .item(
                    t!("discover.download_size").to_string(),
                    size_text(r.download.size),
                    1,
                )
                .item(
                    t!("discover.install_size").to_string(),
                    r.install_size.map(size_text).unwrap_or_default(),
                    1,
                );
        }
        facts = facts.child(
            DescriptionItem::new(t!("discover.license").to_string())
                .value(a.license.clone().unwrap_or_default()),
        );

        let slides: Vec<CarouselItem> = gallery(a)
            .iter()
            .enumerate()
            .map(|(i, image)| {
                let slot = self.images.update(cx, |images, cx| images.get(image, cx));
                let content = match slot {
                    Slot::Ready(path) => img(path)
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .into_any_element(),
                    Slot::Loading => Skeleton::new().size_full().into_any_element(),
                    Slot::Failed => div().into_any_element(),
                };
                CarouselItem::new(("slide", i), i, &page.gallery).child(content)
            })
            .collect();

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
            .id("mod-page")
            .size_full()
            .p_4()
            .gap_4()
            .child(
                h_flex().child(
                    Button::new("back")
                        .icon(IconName::ArrowLeft)
                        .label(t!("discover.back").to_string())
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page = None;
                            cx.notify();
                        })),
                ),
            )
            .child(
                h_flex()
                    .gap_4()
                    .child(icon(&self.images, listing, px(72.), cx))
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::BOLD)
                                    .child(a.name.clone()),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(
                                        t!("discover.by", authors = a.authors.join(", "))
                                            .to_string(),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .flex_wrap()
                                    .children(badges(&data, listing))
                                    .children(
                                        a.tags.iter().map(|t| Tag::secondary().child(t.clone())),
                                    ),
                            ),
                    ),
            )
            .child(self.install_button(&data, listing, cx))
            .child(div().child(a.summary.clone()))
            .child(facts)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .children(a.links.iter().enumerate().map(|(i, (label, url))| {
                        let url = url.clone();
                        Button::new(("link", i))
                            .icon(IconName::ExternalLink)
                            .label(capitalized(label))
                            .outline()
                            .small()
                            .on_click(move |_, _, cx| cx.open_url(&url))
                    })),
            )
            .children((!slides.is_empty()).then(|| {
                Carousel::new("gallery", &page.gallery)
                    .w_full()
                    .h(px(360.))
                    .child(
                        CarouselContent::new(&page.gallery)
                            .h_full()
                            .children(slides),
                    )
                    .child(CarouselPrevious::new(&page.gallery))
                    .child(CarouselNext::new(&page.gallery))
            }))
            .children(description)
            .overflow_y_scrollbar()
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

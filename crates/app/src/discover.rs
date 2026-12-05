//! Discover: search the index, filter, and open a mod's page.

use std::collections::BTreeSet;
use std::ops::Range;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{ActiveTheme, Disableable};
use gpui_kit::*;
use ksamods_ops::ksamods_core::channel::{self, Channel};
use ksamods_ops::ksamods_core::compat::{self, Compat};
use ksamods_ops::ksamods_core::model::{ContentType, Image, Index, Listing, Release};
use ksamods_ops::ksamods_core::search;
use ksamods_ops::ksamods_index::{MAX_AGE, Policy};
use ksamods_ops::{env, size_text};
use rust_i18n::t;

use crate::images::Images;

const ROW_HEIGHT: f32 = 64.;

/// What the page needs from disk and the network, loaded off the UI thread.
struct Data {
    index: Index,
    /// Lower-case ids of the active instance's mods.
    installed: BTreeSet<String>,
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
        .map_err(|e| e.to_string())?;
        let (settings, _) = env::load_settings().map_err(|e| e.to_string())?;
        // No library or instance yet just means nothing is installed.
        let installed = env::library(&settings)
            .and_then(|lib| env::instance(&settings, &lib, None))
            .map(|i| i.file.mods.keys().map(|k| k.to_lowercase()).collect())
            .unwrap_or_default();
        let game_revision = env::game(&settings)
            .and_then(|g| g.version)
            .map(|v| v.revision);
        let data = Data {
            index: loaded.index,
            installed,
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

enum Status {
    Loading,
    Failed(String),
    Ready { stale: Option<String> },
}

pub struct Discover {
    data: Option<Data>,
    status: Status,
    query: Entity<InputState>,
    hide_installed: bool,
    hide_incompatible: bool,
    /// Positions in `data.index.listings`, in search order.
    visible: Vec<usize>,
    /// The listing whose page is open.
    open: Option<usize>,
    images: Entity<Images>,
    _subscriptions: Vec<Subscription>,
}

impl Discover {
    pub fn new(images: Entity<Images>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("discover.search").to_string()));
        let subscriptions = vec![
            cx.subscribe_in(&query, window, |this, _, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    this.refilter(cx);
                }
            }),
            cx.observe(&images, |_, _, cx| cx.notify()),
        ];
        let mut this = Self {
            data: None,
            status: Status::Loading,
            query,
            hide_installed: false,
            hide_incompatible: false,
            visible: Vec::new(),
            open: None,
            images,
            _subscriptions: subscriptions,
        };
        this.reload(cx);
        this
    }

    /// Reads the index (refreshing it when old) and the active instance again.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.status = Status::Loading;
        let task = cx.background_spawn(async { Data::load() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((data, stale)) => {
                        this.data = Some(data);
                        this.status = Status::Ready { stale };
                    }
                    Err(error) => {
                        tracing::error!(%error, "couldn't load the index");
                        this.status = Status::Failed(error);
                    }
                }
                this.refilter(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        self.visible = match &self.data {
            None => Vec::new(),
            Some(data) => {
                let all = &data.index.listings;
                search::search(&data.index, &query)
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
        cx.notify();
    }

    fn icon(&self, listing: &Listing, size: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let path = listing
            .authored
            .as_ref()
            .and_then(|a| a.images.as_ref()?.icon.as_ref())
            .and_then(|image| self.image(image, cx));
        match path {
            Some(path) => img(path).size(size).rounded_md().into_any_element(),
            None => div()
                .size(size)
                .rounded_md()
                .bg(cx.theme().muted)
                .into_any_element(),
        }
    }

    fn image(&self, image: &Image, cx: &mut Context<Self>) -> Option<std::path::PathBuf> {
        self.images.update(cx, |images, cx| images.get(image, cx))
    }

    fn render_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let rows: Vec<(usize, &Listing)> = range
            .map(|i| (self.visible[i], &data.index.listings[self.visible[i]]))
            .collect();
        let mut out = Vec::with_capacity(rows.len());
        for (pos, listing) in rows {
            let installed = data.is_installed(listing);
            let compat = data.compat(listing);
            let version = data.latest(listing).map(|r| r.version.clone());
            let summary = listing
                .authored
                .as_ref()
                .map(|a| a.summary.clone())
                .unwrap_or_default();
            let name = listing.name().to_string();
            let icon = self.icon(listing, px(44.), cx);
            out.push(
                div()
                    .id(pos)
                    .h(px(ROW_HEIGHT))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().accent))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open = Some(pos);
                        cx.notify();
                    }))
                    .child(icon)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                                    .children(version.map(|v| {
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(v)
                                    })),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate()
                                    .child(summary),
                            ),
                    )
                    .children(
                        installed
                            .then(|| Tag::success().child(t!("discover.installed").to_string())),
                    )
                    .children(
                        (compat == Compat::Incompatible)
                            .then(|| Tag::danger().child(t!("discover.incompatible").to_string())),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    fn render_list(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let status = match &self.status {
            Status::Loading => Some(t!("discover.loading").to_string()),
            Status::Failed(e) => Some(t!("discover.failed", error = e).to_string()),
            Status::Ready {
                stale: Some(reason),
            } => Some(t!("index.stale", reason = reason).to_string()),
            Status::Ready { stale: None } if self.visible.is_empty() => {
                Some(t!("discover.none").to_string())
            }
            Status::Ready { .. } => None,
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(Input::new(&self.query))
            .child(
                div()
                    .flex()
                    .gap_4()
                    .items_center()
                    .child(
                        Checkbox::new("hide-installed")
                            .label(t!("discover.hide_installed").to_string())
                            .checked(self.hide_installed)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.hide_installed = *checked;
                                this.refilter(cx);
                            })),
                    )
                    .child(
                        Checkbox::new("hide-incompatible")
                            .label(t!("discover.hide_incompatible").to_string())
                            .checked(self.hide_incompatible)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.hide_incompatible = *checked;
                                this.refilter(cx);
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("reload")
                            .label(t!("discover.reload").to_string())
                            .ghost()
                            .disabled(matches!(self.status, Status::Loading))
                            .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                    ),
            )
            .children(status.map(|s| {
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(s)
            }))
            .child(
                uniform_list(
                    "mods",
                    self.visible.len(),
                    cx.processor(|this, range, _, cx| this.render_rows(range, cx)),
                )
                .flex_1(),
            )
    }

    fn render_page(&mut self, pos: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(data) = &self.data else {
            return div().into_any_element();
        };
        let listing = &data.index.listings[pos];
        let Some(a) = listing.authored.as_ref() else {
            return div().into_any_element();
        };
        let release = data.latest(listing);
        let installed = data.is_installed(listing);
        let compat = data.compat(listing);

        let mut facts: Vec<(String, String)> = Vec::new();
        if let Some(r) = release {
            facts.push((t!("discover.version").to_string(), r.version.clone()));
            if let Some(date) = &r.release_date {
                // RFC 3339; the day is enough here.
                let day = date.get(..10).unwrap_or(date);
                facts.push((t!("discover.released").to_string(), day.to_string()));
            }
            facts.push((
                t!("discover.download_size").to_string(),
                size_text(r.download.size),
            ));
            if let Some(size) = r.install_size {
                facts.push((t!("discover.install_size").to_string(), size_text(size)));
            }
            facts.push((
                t!("discover.game").to_string(),
                match (&r.game_min, &r.game_max) {
                    (Some(min), Some(max)) => format!("{min} – {max}"),
                    (Some(min), None) => format!("{min}+"),
                    _ => t!("discover.game_any").to_string(),
                },
            ));
        }
        if let Some(license) = &a.license {
            facts.push((t!("discover.license").to_string(), license.clone()));
        }

        let name = a.name.clone();
        let authors = a.authors.join(", ");
        let summary = a.summary.clone();
        let description = a.description.clone();
        let tags = a.tags.clone();
        let links: Vec<(String, String)> = a
            .links
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let gallery: Vec<Image> = a
            .images
            .as_ref()
            .map(|i| i.description.clone())
            .unwrap_or_default();
        let id = listing.id.clone();
        let listing = listing.clone();

        let icon = self.icon(&listing, px(72.), cx);
        let pictures: Vec<AnyElement> = gallery
            .iter()
            .filter_map(|image| self.image(image, cx))
            .map(|path| {
                img(path)
                    .max_w(px(480.))
                    .max_h(px(320.))
                    .rounded_md()
                    .into_any_element()
            })
            .collect();

        div()
            .id("mod-page")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div().flex().child(
                    Button::new("back")
                        .label(t!("discover.back").to_string())
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open = None;
                            cx.notify();
                        })),
                ),
            )
            .child(
                div().flex().gap_4().items_center().child(icon).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_xl().font_weight(FontWeight::BOLD).child(name))
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(t!("discover.by", authors = authors).to_string()),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .children(installed.then(|| {
                                    Tag::success().child(t!("discover.installed").to_string())
                                }))
                                .children((compat == Compat::Incompatible).then(|| {
                                    Tag::danger().child(t!("discover.incompatible").to_string())
                                }))
                                .children((compat == Compat::Unknown).then(|| {
                                    Tag::warning().child(t!("discover.unknown").to_string())
                                }))
                                .children(tags.into_iter().map(|t| Tag::secondary().child(t))),
                        ),
                ),
            )
            .child(div().child(summary))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x_6()
                    .gap_y_2()
                    .children(facts.into_iter().map(|(label, value)| {
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(label),
                            )
                            .child(value)
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(links.into_iter().enumerate().map(|(i, (label, url))| {
                        Button::new(("link", i))
                            .label(capitalized(&label))
                            .outline()
                            .on_click(move |_, _, cx| cx.open_url(&url))
                    })),
            )
            .children(
                (!pictures.is_empty()).then(|| div().flex().flex_wrap().gap_3().children(pictures)),
            )
            .children(
                description.map(|d| {
                    TextView::markdown(SharedString::from(format!("description-{id}")), d)
                }),
            )
            .into_any_element()
    }
}

impl Render for Discover {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.open {
            Some(pos) => self.render_page(pos, cx),
            None => self.render_list(cx).into_any_element(),
        }
    }
}

/// "homepage" -> "Homepage", for link names from the index.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

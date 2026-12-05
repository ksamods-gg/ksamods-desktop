//! M0 spikes: a background `ureq` fetch of index.json that updates an entity,
//! and a virtualized, filterable list of 500 mods with icons. Replaced by the
//! real Discover screen in M5.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::*;
use rust_i18n::t;
use serde_json::Value;

const INDEX_URL: &str = "https://ksamodding.github.io/content-index-releases/v1/index.json";
const ROWS: usize = 500;
const ROW_HEIGHT: f32 = 56.;

/// Every request needs a deadline: ureq has none by default, and one stalled
/// icon host hung the whole icon task.
fn http() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into()
}

#[derive(Clone)]
struct Row {
    name: SharedString,
    summary: SharedString,
    icon_url: Option<String>,
    icon_sha256: Option<String>,
    icon: Option<PathBuf>,
}

pub struct Discover {
    rows: Vec<Row>,
    visible: Vec<usize>,
    query: Entity<InputState>,
    status: SharedString,
    _subscription: Subscription,
}

impl Discover {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("spike.filter").to_string()));
        let subscription = cx.subscribe_in(&query, window, |this, _, event: &InputEvent, _, cx| {
            if let InputEvent::Change = event {
                this.refilter(cx);
            }
        });

        cx.spawn(async move |this, cx| {
            let started = Instant::now();
            let fetched = cx.background_spawn(async { fetch_rows() }).await;
            let elapsed = started.elapsed().as_millis();
            let icons_to_fetch = this
                .update(cx, |this, cx| {
                    let rows = match fetched {
                        Ok(rows) => rows,
                        Err(error) => {
                            tracing::error!(%error, "index fetch failed");
                            this.status = t!("spike.failed", error = error).to_string().into();
                            cx.notify();
                            return Vec::new();
                        }
                    };
                    this.status = t!("spike.loaded", count = rows.len(), ms = elapsed)
                        .to_string()
                        .into();
                    this.rows = pad_to(rows, ROWS);
                    this.refilter(cx);
                    this.rows
                        .iter()
                        .filter_map(|row| Some((row.icon_url.clone()?, row.icon_sha256.clone()?)))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();

            let icons = cx
                .background_spawn(async move { fetch_icons(icons_to_fetch) })
                .await;
            tracing::info!(
                icons = icons.len(),
                ms = started.elapsed().as_millis() as u64,
                "icons ready"
            );
            let _ = this.update(cx, |this, cx| {
                for row in &mut this.rows {
                    if let Some(sha) = &row.icon_sha256 {
                        row.icon = icons
                            .iter()
                            .find(|(s, _)| s == sha)
                            .map(|(_, path)| path.clone());
                    }
                }
                cx.notify();
            });
        })
        .detach();

        Self {
            rows: Vec::new(),
            visible: Vec::new(),
            query,
            status: t!("spike.loading").to_string().into(),
            _subscription: subscription,
        }
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_lowercase();
        self.visible = (0..self.rows.len())
            .filter(|&i| query.is_empty() || self.rows[i].name.to_lowercase().contains(&query))
            .collect();
        cx.notify();
    }
}

impl Render for Discover {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .child(Input::new(&self.query))
            .child(div().text_sm().child(self.status.clone()))
            .child(
                uniform_list(
                    "mods",
                    self.visible.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                        range
                            .map(|i| render_row(i, &this.rows[this.visible[i]]))
                            .collect::<Vec<_>>()
                    }),
                )
                .flex_1(),
            )
    }
}

fn render_row(index: usize, row: &Row) -> impl IntoElement + use<> {
    let icon = match &row.icon {
        Some(path) => img(path.clone()).size(px(40.)).into_any_element(),
        None => div()
            .size(px(40.))
            .rounded_md()
            .bg(rgb(0x3a3a3a))
            .into_any_element(),
    };
    div()
        .id(index)
        .h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .gap_3()
        .child(icon)
        .child(
            div()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(row.name.clone()),
                )
                .child(div().text_sm().text_ellipsis().child(row.summary.clone())),
        )
}

/// Repeats the listings until there are `count` rows, to test scrolling.
fn pad_to(rows: Vec<Row>, count: usize) -> Vec<Row> {
    if rows.is_empty() {
        return rows;
    }
    (0..count)
        .map(|i| {
            let mut row = rows[i % rows.len()].clone();
            let copy = i / rows.len();
            if copy > 0 {
                row.name = format!("{} #{}", row.name, copy + 1).into();
            }
            row
        })
        .collect()
}

fn fetch_rows() -> Result<Vec<Row>, String> {
    let body = http()
        .get(INDEX_URL)
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| e.to_string())?;
    let index: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    let listings = index["listings"]
        .as_array()
        .ok_or("index.json has no listings")?;
    Ok(listings
        .iter()
        .filter_map(|listing| {
            let authored = listing.get("authored")?;
            let icon = &authored["images"]["icon"];
            Some(Row {
                name: authored["name"].as_str()?.to_string().into(),
                summary: authored["abstract"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
                    .into(),
                icon_url: icon["url"].as_str().map(str::to_string),
                icon_sha256: icon["sha256"].as_str().map(str::to_string),
                icon: None,
            })
        })
        .collect())
}

/// Downloads each icon once into `<app dir>/cache/images/<sha256>`.
/// Spike only: no hash check yet (M5 adds it).
fn fetch_icons(icons: Vec<(String, String)>) -> Vec<(String, PathBuf)> {
    let Ok(dir) = ksamods_store::paths::app_dir().map(|d| d.join("cache").join("images")) else {
        return Vec::new();
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return Vec::new();
    }
    let agent = http();
    let mut done: Vec<(String, PathBuf)> = Vec::new();
    for (url, sha) in icons {
        if done.iter().any(|(s, _)| *s == sha) {
            continue;
        }
        let path = dir.join(&sha);
        if !path.exists() {
            let bytes = agent
                .get(&url)
                .call()
                .and_then(|mut response| response.body_mut().read_to_vec());
            match bytes {
                Ok(bytes) => {
                    let tmp = path.with_extension("tmp");
                    if std::fs::write(&tmp, bytes)
                        .and_then(|_| std::fs::rename(&tmp, &path))
                        .is_err()
                    {
                        continue;
                    }
                }
                Err(error) => {
                    tracing::warn!(%url, %error, "icon download failed");
                    continue;
                }
            }
        }
        done.push((sha, path));
    }
    done
}

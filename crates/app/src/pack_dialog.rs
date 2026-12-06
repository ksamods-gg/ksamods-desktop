//! Publishing an instance's enabled mods as a pack through ksamods.gg (M21):
//! the site's pack form, inside the app. When the instance was made from a
//! pack, the form starts as that pack's next version.

use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ksamods_ops::ksamods_index::{MAX_AGE, Policy};
use ksamods_ops::site::PackForm;
use ksamods_ops::{env, mods, text};
use rust_i18n::t;

use crate::tasks::Tasks;

/// What the form starts with, read off the UI thread.
struct Start {
    instance: String,
    /// (id, version) of the enabled mods.
    mods: Vec<(String, String)>,
    /// Pack ids already in the index: one of them publishes its next version.
    packs: Vec<String>,
    form: PackForm,
}

fn start(instance: &str) -> Result<Start, ksamods_ops::Error> {
    let target = mods::target(Some(instance), false, &|_| {})?;
    let index = env::load_index(Policy::IfOlderThan(MAX_AGE), &|_| {})?.index;
    let mods: Vec<(String, String)> = target
        .instance
        .file
        .mods
        .iter()
        .filter(|(_, m)| m.enabled)
        .map(|(id, m)| (id.clone(), m.version.clone()))
        .collect();
    let mut form = PackForm {
        version: "1.0.0".into(),
        name: target.instance.name.clone(),
        license: "MIT".into(),
        ..Default::default()
    };
    if let Some(newest) = target
        .instance
        .file
        .pack
        .as_ref()
        .and_then(|p| index.pack(&p.id))
        .and_then(|p| p.newest())
    {
        let a = &newest.authored;
        form.id = a.id.clone();
        form.version = next_patch(&a.version);
        form.name = a.name.clone();
        form.authors = a.authors.join(", ");
        form.summary = a.summary.clone();
    }
    Ok(Start {
        instance: target.instance.name,
        mods,
        packs: index.packs.iter().map(|p| p.id.clone()).collect(),
        form,
    })
}

/// `1.2.3` -> `1.2.4`; anything else stays as it is.
fn next_patch(version: &str) -> String {
    let parts: Vec<&str> = version.split('.').collect();
    match parts.as_slice() {
        [a, b, c] => match c.parse::<u64>() {
            Ok(n) => format!("{a}.{b}.{}", n + 1),
            Err(_) => version.to_string(),
        },
        _ => version.to_string(),
    }
}

struct Form {
    start: Start,
    /// Key, label, input.
    fields: Vec<(&'static str, String, Entity<InputState>)>,
    icon: Option<std::path::PathBuf>,
    error: Option<String>,
}

impl Form {
    fn get(&self, key: &str, cx: &App) -> String {
        self.fields
            .iter()
            .find(|(k, _, _)| *k == key)
            .map(|(_, _, input)| input.read(cx).value().trim().to_string())
            .unwrap_or_default()
    }

    fn read(&self, cx: &App) -> Result<PackForm, String> {
        let id = self.get("id", cx);
        let required = [
            "id", "version", "name", "authors", "abstract", "license", "forums",
        ];
        if required.iter().any(|k| self.get(k, cx).is_empty()) {
            return Err(t!("pack_form.need_fields").to_string());
        }
        let existing = self
            .start
            .packs
            .iter()
            .find(|p| p.eq_ignore_ascii_case(&id))
            .cloned();
        let game_min = self.get("game_min", cx);
        Ok(PackForm {
            of: existing,
            id,
            version: self.get("version", cx),
            name: self.get("name", cx),
            authors: self.get("authors", cx),
            summary: self.get("abstract", cx),
            description: self.get("description", cx),
            changelog: self.get("changelog", cx),
            license: self.get("license", cx),
            tags: self
                .get("tags", cx)
                .split(',')
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect(),
            forums: self.get("forums", cx),
            repository: self.get("repository", cx),
            game_min: (!game_min.is_empty()).then_some(game_min),
            mods: self.start.mods.clone(),
        })
    }
}

/// Opens the form for `instance`, signing in to ksamods.gg first if needed.
pub fn open(tasks: Entity<Tasks>, instance: String, window: &mut Window, cx: &mut App) {
    if !ksamods_ops::share::signed_in() {
        crate::share_dialog::sign_in(window, cx, move |window, cx| {
            open(tasks, instance, window, cx)
        });
        return;
    }
    let work = cx.background_spawn(async move { start(&instance) });
    window
        .spawn(cx, async move |cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| match result {
                Err(e) => window.push_notification(Notification::error(text::error(&e)), cx),
                Ok(start) if start.mods.is_empty() => {
                    let line = t!("site.pack_no_mods", name = start.instance);
                    window.push_notification(Notification::error(line.to_string()), cx);
                }
                Ok(start) => show(tasks, start, window, cx),
            });
        })
        .detach();
}

fn show(tasks: Entity<Tasks>, start: Start, window: &mut Window, cx: &mut App) {
    let f = &start.form;
    let values = [
        ("id", t!("pack_form.id"), f.id.clone()),
        ("version", t!("pack_form.version"), f.version.clone()),
        ("name", t!("pack_form.name"), f.name.clone()),
        ("authors", t!("pack_form.authors"), f.authors.clone()),
        ("abstract", t!("pack_form.abstract"), f.summary.clone()),
        ("description", t!("pack_form.description"), String::new()),
        ("changelog", t!("pack_form.changelog"), String::new()),
        ("license", t!("pack_form.license"), f.license.clone()),
        ("tags", t!("pack_form.tags"), String::new()),
        ("forums", t!("pack_form.forums"), String::new()),
        ("repository", t!("pack_form.repository"), String::new()),
        ("game_min", t!("pack_form.game_min"), String::new()),
    ];
    let fields = values
        .into_iter()
        .map(|(key, label, value)| {
            let input = cx.new(|cx| {
                let mut s = InputState::new(window, cx);
                s.set_value(value, window, cx);
                s
            });
            (key, label.to_string(), input)
        })
        .collect();
    let form = cx.new(|_| Form {
        start,
        fields,
        icon: None,
        error: None,
    });
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let f = form.read(cx);
        let theme = cx.theme().clone();
        let mods = f
            .start
            .mods
            .iter()
            .map(|(id, v)| format!("{id} {v}"))
            .collect::<Vec<_>>()
            .join(", ");
        let icon_label = f.icon.as_ref().map_or_else(
            || t!("pack_form.icon").to_string(),
            |p| {
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            },
        );
        let pick = form.clone();
        let body = v_flex()
            .id("pack-form")
            .gap_2()
            .max_h(px(460.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(t!("pack_form.mods", mods = mods).to_string()),
            )
            .when_some(f.error.clone(), |c, e| {
                c.child(div().text_sm().text_color(theme.danger).child(e))
            })
            .children(f.fields.iter().map(|(_, label, input)| {
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(label.clone()),
                    )
                    .child(Input::new(input))
            }))
            .child(
                h_flex().child(
                    Button::new("pack-icon")
                        .outline()
                        .small()
                        .label(icon_label)
                        .on_click(move |_, window, cx| {
                            let pick = pick.clone();
                            let paths = cx.prompt_for_paths(PathPromptOptions {
                                files: true,
                                directories: false,
                                multiple: false,
                                prompt: Some(t!("pack_form.icon").to_string().into()),
                            });
                            window
                                .spawn(cx, async move |cx| {
                                    if let Ok(Ok(Some(mut paths))) = paths.await
                                        && let Some(path) = paths.pop()
                                    {
                                        let _ = cx.update(|window, cx| {
                                            pick.update(cx, |f, _| f.icon = Some(path));
                                            window.refresh();
                                        });
                                    }
                                })
                                .detach();
                        }),
                ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(t!("pack_form.hint").to_string()),
            );
        let (form, tasks) = (form.clone(), tasks.clone());
        alert
            .title(t!("pack_form.title", name = f.start.instance).to_string())
            .width(px(560.))
            .child(body)
            .confirm()
            .ok_text(t!("pack_form.ok").to_string())
            .on_ok(move |_, window, cx| match form.read(cx).read(cx) {
                Err(e) => {
                    form.update(cx, |f, _| f.error = Some(e));
                    window.refresh();
                    false
                }
                Ok(pack) => {
                    let icon = form.read(cx).icon.clone();
                    crate::actions::publish_pack(&tasks, pack, icon, cx);
                    true
                }
            })
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn next_patch_bumps_the_last_number() {
        assert_eq!(super::next_patch("1.2.3"), "1.2.4");
        assert_eq!(super::next_patch("1.2"), "1.2");
    }
}

//! Pieces the pages share, so they look alike (M9).

use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::*;

/// The solid green "Active" tag.
pub fn active_tag(_: &App) -> Tag {
    let green: Hsla = rgb(0x22c55e).into();
    Tag::custom(green, rgb(0x052e16).into(), green)
        .child(rust_i18n::t!("instances.active").to_string())
}

/// A page title with an optional line under it and actions on the right.
pub fn page_header(
    title: impl Into<SharedString>,
    subtitle: Option<AnyElement>,
    actions: impl IntoElement,
    cx: &App,
) -> Div {
    h_flex()
        .w_full()
        .items_start()
        .justify_between()
        .gap_4()
        .child(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_2xl()
                        .font_weight(FontWeight::BOLD)
                        .child(title.into()),
                )
                .children(subtitle.map(|s| {
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(s)
                })),
        )
        .child(actions)
}

/// "GAME & LIBRARY", "TODAY": a small upper-case label over a group.
pub fn section_label(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(text.into().to_uppercase())
}

/// "Installs go into **MP**": muted text with a bold value after it.
pub fn label_value(
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    cx: &App,
) -> Div {
    h_flex()
        .gap_1()
        .child(
            div()
                .text_color(cx.theme().muted_foreground)
                .child(label.into()),
        )
        .child(
            div()
                .text_color(cx.theme().foreground)
                .font_weight(FontWeight::SEMIBOLD)
                .child(value.into()),
        )
}

/// A bordered box with rows split by lines, like the Settings groups.
pub fn card(cx: &App) -> Div {
    v_flex()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary.opacity(0.3))
        .overflow_hidden()
}

/// One row of a `card`: a title and description on the left, a control on
/// the right.
pub fn card_row(
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    control: impl IntoElement,
    first: bool,
    cx: &App,
) -> Div {
    h_flex()
        .w_full()
        .gap_4()
        .px_4()
        .py_3()
        .justify_between()
        .when(!first, |this| {
            this.border_t_1().border_color(cx.theme().border)
        })
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().child(title.into()))
                .children(description.map(|d| {
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(d)
                })),
        )
        .child(control)
}

use gpui_kit::prelude::FluentBuilder as _;

/// A tab label with a muted count after it ("Mods 42").
pub fn tab(
    label: impl Into<SharedString>,
    count: Option<usize>,
    cx: &App,
) -> gpui_kit::component::tab::Tab {
    let tab = gpui_kit::component::tab::Tab::new().label(label.into());
    match count {
        Some(n) => tab.suffix(
            div()
                .text_color(cx.theme().muted_foreground)
                .child(n.to_string()),
        ),
        None => tab,
    }
}

/// A round chip that can be picked, like the tag filters.
pub fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    div()
        .id(id)
        .px_3()
        .py_0p5()
        .rounded_full()
        .border_1()
        .text_sm()
        .cursor_pointer()
        .map(|this| {
            if on {
                this.bg(theme.foreground)
                    .text_color(theme.background)
                    .border_color(theme.foreground)
            } else {
                this.border_color(theme.border)
                    .text_color(theme.foreground)
                    .hover(|s| s.bg(theme.secondary))
            }
        })
        .child(label.into())
}

/// "1 mod", "3 mods".
pub fn mod_count(n: usize) -> String {
    if n == 1 {
        rust_i18n::t!("shell.one_mod").to_string()
    } else {
        rust_i18n::t!("shell.mods", count = n).to_string()
    }
}

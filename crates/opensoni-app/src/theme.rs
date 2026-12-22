//! Colours, type and the small building blocks every layout shares.
//!
//! Values follow the "OpenSoni UI layout options" design: ink background,
//! bone text, pill buttons and rounded cards.

use std::sync::OnceLock;

use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, Hsla, IntoElement, SharedString, Stateful, div,
    prelude::*, px, rgb, rgba, svg,
};

use crate::assets::Icon;

/// Window background.
pub const INK: u32 = 0x0e0e0c;
/// Sidebar, compact column and tray-sized window.
pub const SIDEBAR: u32 = 0x121210;
/// Cards and tiles.
pub const SURFACE: u32 = 0x151513;
/// Segmented control and inset blocks.
pub const INSET: u32 = 0x1b1b18;
/// Slider grooves and off switches.
pub const TRACK: u32 = 0x25241f;
pub const BORDER: u32 = 0x2c2b27;
/// Lines between rows inside a card.
pub const DIVIDER: u32 = 0x22211e;
/// Outlined buttons.
pub const BORDER_STRONG: u32 = 0x46443e;
pub const TEXT: u32 = 0xf2efe8;
pub const MUTED: u32 = 0xaaa69c;
pub const FAINT: u32 = 0x8a867d;
/// The "connected" dot.
pub const LIVE: u32 = 0xff5a3d;
/// Selected navigation item and hover: bone at 9%.
pub const HIGHLIGHT: u32 = 0xf2efe817;

static FONTS: OnceLock<Fonts> = OnceLock::new();

struct Fonts {
    sans: Option<SharedString>,
    mono: Option<SharedString>,
}

/// Picks the design's fonts, or close installed ones; the system font otherwise.
pub fn init(cx: &App) {
    let installed = cx.text_system().all_font_names();
    let pick = |wanted: &[&str]| {
        wanted
            .iter()
            .find(|name| installed.iter().any(|font| font == *name))
            .map(|name| SharedString::from(name.to_string()))
    };
    let _ = FONTS.set(Fonts {
        sans: pick(&["Geist", "Inter", "Noto Sans"]),
        mono: pick(&[
            "Geist Mono",
            "JetBrains Mono",
            "Noto Sans Mono",
            "DejaVu Sans Mono",
        ]),
    });
}

/// Applies the sans font, when one was found.
pub fn sans(element: Div) -> Div {
    match FONTS.get().and_then(|fonts| fonts.sans.clone()) {
        Some(family) => element.font_family(family),
        None => element,
    }
}

/// Applies the monospace font, when one was found.
pub fn mono(element: Div) -> Div {
    match FONTS.get().and_then(|fonts| fonts.mono.clone()) {
        Some(family) => element.font_family(family),
        None => element,
    }
}

/// A small uppercase label above a group, like "NOISE CONTROL".
pub fn eyebrow(text: impl Into<SharedString>) -> Div {
    let text: SharedString = text.into();
    mono(div())
        .text_size(px(11.0))
        .text_color(rgb(FAINT))
        .child(SharedString::from(text.to_uppercase()))
}

/// The orange-red dot that marks a live connection.
pub fn live_dot(live: bool) -> Div {
    div()
        .size(px(7.0))
        .flex_shrink_0()
        .rounded_full()
        .bg(rgb(if live { LIVE } else { BORDER_STRONG }))
}

/// A rounded card with a hairline border.
pub fn card() -> Div {
    div()
        .bg(rgb(SURFACE))
        .border_1()
        .border_color(rgb(BORDER))
        .rounded(px(20.0))
}

pub fn icon(icon: Icon, size: f32, color: impl Into<Hsla>) -> impl IntoElement {
    svg()
        .path(icon.path())
        .size(px(size))
        .flex_shrink_0()
        .text_color(color.into())
}

/// A row: title with an optional explanation on the left, a control on the right.
pub fn row(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w_0()
                .child(div().font_weight(FontWeight::MEDIUM).child(title.into()))
                .when_some(subtitle, |column, subtitle| {
                    column.child(div().text_sm().text_color(rgb(FAINT)).child(subtitle))
                }),
        )
        .child(control)
}

/// A row whose control is too wide to sit beside the title, such as a set of pills.
pub fn stacked(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(div().font_weight(FontWeight::MEDIUM).child(title.into()))
                .when_some(subtitle, |column, subtitle| {
                    column.child(div().text_sm().text_color(rgb(FAINT)).child(subtitle))
                }),
        )
        .child(control)
}

/// Rows separated by thin lines. `inset` pads each row for use inside a card.
pub fn rows(rows: Vec<AnyElement>, inset: bool) -> Div {
    let mut list = div().flex().flex_col();
    for (index, row) in rows.into_iter().enumerate() {
        list = list.child(
            div()
                .when(inset, |d| d.px_6().py(px(16.0)))
                .when(!inset, |d| d.py_3())
                .when(index > 0, |d| d.border_t_1().border_color(rgb(DIVIDER)))
                .child(row),
        );
    }
    list
}

/// A card holding `rows`, or nothing when there are none.
pub fn row_card(items: Vec<AnyElement>) -> Option<Div> {
    (!items.is_empty()).then(|| card().child(rows(items, true)))
}

/// An on/off switch, 44 × 26 like the design.
pub fn switch(id: impl Into<ElementId>, on: bool, enabled: bool) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex_shrink_0()
        .w(px(44.0))
        .h(px(26.0))
        .p(px(3.0))
        .rounded_full()
        .flex()
        .when(on, |d| d.justify_end().bg(rgb(TEXT)))
        .when(!on, |d| d.justify_start().bg(rgb(TRACK)))
        .when(enabled, |d| d.cursor_pointer())
        .when(!enabled, |d| d.opacity(0.5))
        .child(
            div()
                .size(px(20.0))
                .rounded_full()
                .bg(rgb(if on { INK } else { FAINT })),
        )
}

/// A rounded choice button. Selected ones are filled bone.
pub fn pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .h(px(32.0))
        .px(px(14.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .text_sm()
        .whitespace_nowrap()
        .when(selected, |d| {
            d.bg(rgb(TEXT))
                .text_color(rgb(INK))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(!selected, |d| {
            d.border_1()
                .border_color(rgb(BORDER))
                .when(enabled, |d| d.hover(|s| s.bg(rgba(HIGHLIGHT))))
        })
        .when(enabled && !selected, |d| d.cursor_pointer())
        .when(!enabled, |d| d.opacity(0.5))
        .child(label.into())
}

/// A wrapping group of pills.
pub fn pills() -> Div {
    div().flex().flex_wrap().gap(px(6.0))
}

/// One option of a segmented control; see [`segmented`].
pub fn segment(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex_1()
        .h(px(44.0))
        .px_2()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .whitespace_nowrap()
        .when(selected, |d| {
            d.bg(rgb(TEXT))
                .text_color(rgb(INK))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(enabled && !selected, |d| {
            d.cursor_pointer().hover(|s| s.bg(rgba(HIGHLIGHT)))
        })
        .child(label.into())
}

/// The pill-shaped track that holds [`segment`]s side by side.
pub fn segmented() -> Div {
    div()
        .flex()
        .p(px(4.0))
        .gap(px(4.0))
        .bg(rgb(INSET))
        .border_1()
        .border_color(rgb(BORDER))
        .rounded_full()
}

/// A full-height outlined button, like "Compact view".
pub fn outline_button(
    id: impl Into<ElementId>,
    glyph: Option<Icon>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .h(px(44.0))
        .px_5()
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .rounded_full()
        .border_1()
        .border_color(rgb(BORDER_STRONG))
        .text_sm()
        .cursor_pointer()
        .hover(|s| s.bg(rgba(HIGHLIGHT)))
        .when_some(glyph, |d, glyph| d.child(icon(glyph, 16.0, rgb(TEXT))))
        .child(label.into())
}

/// A round 44 px button holding one icon.
pub fn icon_button(id: impl Into<ElementId>, glyph: Icon) -> Stateful<Div> {
    div()
        .id(id.into())
        .size(px(44.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(rgb(BORDER_STRONG))
        .cursor_pointer()
        .hover(|s| s.bg(rgba(HIGHLIGHT)))
        .child(icon(glyph, 18.0, rgb(TEXT)))
}

/// A small round stepper button, `‹` or `›`.
pub fn step_button(id: impl Into<ElementId>, label: &'static str, enabled: bool) -> Stateful<Div> {
    div()
        .id(id.into())
        .size(px(32.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(rgb(BORDER))
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(rgba(HIGHLIGHT)))
        })
        .when(!enabled, |d| d.opacity(0.4))
        .child(label)
}

/// Muted explanatory text under a control.
pub fn hint(text: impl Into<SharedString>) -> Div {
    div().text_sm().text_color(rgb(FAINT)).child(text.into())
}

/// Muted value text on the right of a row.
pub fn value(text: impl Into<SharedString>) -> Div {
    div()
        .text_sm()
        .text_color(rgb(MUTED))
        .whitespace_nowrap()
        .child(text.into())
}

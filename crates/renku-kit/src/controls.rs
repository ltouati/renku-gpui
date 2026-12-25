// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Core Haiku Interface Kit controls (`BSeparatorView`, `BBox`, `BCheckBox`,
//! `BRadioButton`, `BSlider`, keycap, and metadata badge) styled with `HaikuControlLook`.

use crate::theme::{
    B_DARKEN_1_TINT, B_DARKEN_2_TINT, B_DARKEN_3_TINT, B_LIGHTEN_MAX_TINT, HaikuTheme, tint_color,
};
use gpui::{
    Div, InteractiveElement, MouseButton, MouseDownEvent, ParentElement, Styled, Window, div, px,
    rgb,
};

/// Authentic `BSeparatorView` hairline divider.
pub fn renku_separator(theme: &HaikuTheme) -> Div {
    div()
        .w_full()
        .h(px(1.0))
        .bg(rgb(tint_color(theme.panel_bg, B_DARKEN_1_TINT)))
}

/// Authentic `BBox` inset surface card.
pub fn renku_box(theme: &HaikuTheme) -> Div {
    div()
        .w_full()
        .bg(rgb(tint_color(theme.doc_bg, 1.03)))
        .border_1()
        .border_color(rgb(tint_color(theme.panel_bg, B_DARKEN_2_TINT)))
        .rounded(px(2.0))
}

/// Compact beveled metadata badge (e.g. `Application`, `Settings`, `PDF`).
pub fn renku_badge(theme: &HaikuTheme, label: impl Into<String>) -> Div {
    let m = theme.metrics();
    let badge_fs = (m.plain_font - 2.5).max(10.0);
    div()
        .h(px((badge_fs + 10.0).ceil()))
        .px(px(8.0))
        .pb(px(3.0))
        .bg(rgb(theme.control_bg))
        .border_1()
        .border_color(rgb(theme.control_border))
        .rounded(px(2.0))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(badge_fs))
        .text_color(rgb(theme.control_text))
        .child(label.into())
}

/// Compact beveled keyboard shortcut keycap (`Enter`, `Alt+Enter`, `Esc`).
pub fn renku_keycap(theme: &HaikuTheme, label: impl Into<String>) -> Div {
    let m = theme.metrics();
    let cap_fs = m.sub_font;
    div()
        .h(px((cap_fs + 10.0).ceil()))
        .px(px(7.0))
        .pb(px(3.0))
        .bg(rgb(theme.control_bg))
        .border_1()
        .border_color(rgb(theme.control_border))
        .rounded(px(2.0))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(cap_fs))
        .text_color(rgb(theme.control_text))
        .child(label.into())
}

/// Authentic `BCheckBox` with `B_CONTROL_MARK_COLOR` check state.
pub fn renku_checkbox<F>(
    theme: &HaikuTheme,
    label: impl Into<String>,
    checked: bool,
    on_toggle: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let box_sz = (m.plain_font + 2.0).clamp(14.0, 20.0);
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(m.label_spacing))
        .on_mouse_down(MouseButton::Left, on_toggle)
        .child(
            div()
                .w(px(box_sz))
                .h(px(box_sz))
                .pb(px(2.0))
                .bg(rgb(theme.doc_bg))
                .border_1()
                .border_color(rgb(tint_color(theme.panel_bg, B_DARKEN_3_TINT)))
                .rounded(px(2.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(m.sub_font))
                .text_color(rgb(theme.control_mark))
                .child(if checked { "x" } else { "" }),
        )
        .child(
            div()
                .pb(px(2.0))
                .text_size(px(m.plain_font))
                .text_color(rgb(theme.panel_text))
                .child(label.into()),
        )
}

/// Authentic `BRadioButton` with circular dot indicator.
pub fn renku_radio_button<F>(
    theme: &HaikuTheme,
    label: impl Into<String>,
    selected: bool,
    on_select: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let sz = (m.plain_font + 2.0).clamp(14.0, 20.0);
    let dot_sz = (sz * 0.45).round().max(6.0);
    let mut ring = div()
        .w(px(sz))
        .h(px(sz))
        .rounded(px(sz / 2.0))
        .bg(rgb(theme.doc_bg))
        .border_1()
        .border_color(rgb(tint_color(theme.panel_bg, B_DARKEN_3_TINT)))
        .flex()
        .items_center()
        .justify_center();
    if selected {
        ring = ring.child(
            div()
                .w(px(dot_sz))
                .h(px(dot_sz))
                .rounded(px(dot_sz / 2.0))
                .bg(rgb(theme.control_mark)),
        );
    }
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(m.label_spacing))
        .on_mouse_down(MouseButton::Left, on_select)
        .child(ring)
        .child(
            div()
                .pb(px(2.0))
                .text_size(px(m.plain_font))
                .text_color(rgb(theme.panel_text))
                .child(label.into()),
        )
}

/// Authentic `BSlider` horizontal bar with filled `B_CONTROL_HIGHLIGHT_COLOR` track
/// and tactile beveled Haiku thumb.
pub fn renku_slider(theme: &HaikuTheme, fraction: f32, width_px: f32) -> Div {
    let frac = fraction.clamp(0.0, 1.0);
    let fill_w = (width_px * frac).round();
    let thumb_w = 10.0;
    let border_col = tint_color(theme.panel_bg, B_DARKEN_3_TINT);
    let track_bg = tint_color(theme.panel_bg, B_DARKEN_1_TINT);
    let thumb_hi = tint_color(theme.control_bg, B_LIGHTEN_MAX_TINT);

    div()
        .w(px(width_px))
        .h(px(20.0))
        .flex()
        .flex_row()
        .items_center()
        .child(
            div()
                .w(px(fill_w))
                .h(px(6.0))
                .bg(rgb(theme.control_highlight))
                .border_1()
                .border_color(rgb(border_col)),
        )
        .child(
            div()
                .w(px(thumb_w))
                .h(px(18.0))
                .bg(rgb(theme.control_bg))
                .border_1()
                .border_color(rgb(border_col))
                .rounded(px(2.0))
                .child(
                    div()
                        .size_full()
                        .border_t_1()
                        .border_l_1()
                        .border_color(rgb(thumb_hi)),
                ),
        )
        .child(
            div()
                .flex_1()
                .h(px(6.0))
                .bg(rgb(track_bg))
                .border_1()
                .border_color(rgb(border_col)),
        )
}

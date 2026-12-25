// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Core Haiku Interface Kit controls (`BSeparatorView`, `BBox`, `BCheckBox`,
//! `BRadioButton`, `BSlider`, keycap, and metadata badge) styled with `HaikuControlLook`.

use crate::theme::{
    B_DARKEN_1_TINT, B_DARKEN_2_TINT, B_DARKEN_3_TINT, B_LIGHTEN_2_TINT, B_LIGHTEN_MAX_TINT,
    HaikuTheme, lerp_color, tint_color,
};
use gpui::{
    Div, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    Styled, Window, div, px, rgb, rgba,
};

/// Authentic `BSeparatorView` 2px etched hairline divider (dark top, light bottom).
pub fn renku_separator(theme: &HaikuTheme) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .h(px(1.0))
                .bg(rgb(tint_color(theme.panel_bg, 1.24))),
        )
        .child(
            div()
                .w_full()
                .h(px(1.0))
                .bg(rgb(tint_color(theme.panel_bg, 0.55))),
        )
}

/// Authentic `BBox` inset surface card (for preview panels / content boxes).
pub fn renku_box(theme: &HaikuTheme) -> Div {
    div()
        .w_full()
        .bg(rgb(tint_color(theme.doc_bg, 1.03)))
        .border_1()
        .border_color(rgb(tint_color(theme.panel_bg, B_DARKEN_2_TINT)))
        .rounded(px(2.0))
}

/// Authentic Haiku `BBox` with `SetLabel(...)`: `panel_bg` interior, etched
/// groove border, and bold label breaking the top border line.
pub fn renku_labeled_box<C: IntoElement>(
    theme: &HaikuTheme,
    label: Option<&str>,
    content: C,
) -> Div {
    let m = theme.metrics();
    let border_col = tint_color(theme.panel_bg, 1.26);
    let inner_hi = tint_color(theme.panel_bg, 0.65);
    let label_offset = if label.is_some() {
        (m.plain_font * 0.55).round()
    } else {
        0.0
    };

    let mut wrapper = div()
        .w_full()
        .h_full()
        .relative()
        .pt(px(label_offset))
        .flex()
        .flex_col();

    let frame = div()
        .w_full()
        .flex_1()
        .bg(rgb(theme.panel_bg))
        .border_1()
        .border_color(rgb(border_col))
        .rounded(px(2.0))
        .child(
            div()
                .size_full()
                .border_t_1()
                .border_l_1()
                .border_color(rgb(inner_hi))
                .pt(px(m.item_spacing - 2.0))
                .pb(px(m.item_spacing - 4.0))
                .px(px(m.item_spacing))
                .flex()
                .flex_col()
                .child(content),
        );

    wrapper = wrapper.child(frame);

    if let Some(lbl) = label {
        wrapper = wrapper.child(
            div()
                .absolute()
                .top(px(0.0))
                .left(px(10.0))
                .px(px(5.0))
                .bg(rgb(theme.panel_bg))
                .text_size(px(m.plain_font))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme.panel_text))
                .child(lbl.to_string()),
        );
    }

    wrapper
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

/// Pixel-exact geometric diagonal X cross matching `HaikuControlLook::DrawCheckBox`.
fn renku_checkmark_x(color: u32) -> Div {
    let mut grid = div().w(px(12.0)).h(px(12.0)).relative();
    for i in 0..10 {
        let a = i as f32;
        let b = (9 - i) as f32;
        grid = grid
            .child(
                div()
                    .absolute()
                    .left(px(a))
                    .top(px(a))
                    .w(px(3.0))
                    .h(px(3.0))
                    .bg(rgb(color)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(b))
                    .top(px(a))
                    .w(px(3.0))
                    .h(px(3.0))
                    .bg(rgb(color)),
            );
    }
    grid
}

/// Authentic `BCheckBox` with centered pixel-exact `B_CONTROL_MARK_COLOR` cross.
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
    let box_sz = (m.plain_font + 2.0).clamp(16.0, 20.0);
    let mut box_div = div()
        .w(px(box_sz))
        .h(px(box_sz))
        .bg(rgb(theme.doc_bg))
        .border_1()
        .border_color(rgb(tint_color(theme.panel_bg, B_DARKEN_3_TINT)))
        .rounded(px(1.0))
        .flex()
        .items_center()
        .justify_center();
    if checked {
        box_div = box_div.child(renku_checkmark_x(theme.control_mark));
    }
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(m.label_spacing))
        .on_mouse_down(MouseButton::Left, on_toggle)
        .child(box_div)
        .child(
            div()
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
    let sz = (m.plain_font + 2.0).clamp(16.0, 20.0);
    let dot_sz = (sz * 0.45).round().max(7.0);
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
                .text_size(px(m.plain_font))
                .text_color(rgb(theme.panel_text))
                .child(label.into()),
        )
}

/// Authentic Haiku `BSlider` horizontal bar matching `HaikuControlLook::DrawSliderBar`
/// and `DrawSliderThumb`: 5-row recessed groove with bottom highlight, 17x14 beveled
/// gradient thumb with 2px embossed center ridge + drop shadow, and 11 bottom hash marks.
pub fn renku_slider(theme: &HaikuTheme, fraction: f32, width_px: f32) -> Div {
    let frac = fraction.clamp(0.0, 1.0);
    let thumb_w = 17.0;
    let thumb_h = 14.0;
    let fill_w = ((width_px - thumb_w) * frac).round().max(0.0);
    let border_col = tint_color(theme.panel_bg, B_DARKEN_3_TINT);
    let track_bg = tint_color(theme.panel_bg, B_DARKEN_1_TINT);
    let thumb_frame = tint_color(theme.control_bg, 1.62);
    let thumb_top = tint_color(theme.control_bg, 0.68);
    let thumb_bot = tint_color(theme.control_bg, 1.04);
    let thumb_hi = tint_color(theme.control_bg, B_LIGHTEN_MAX_TINT);
    let ridge_dark = tint_color(theme.control_bg, B_DARKEN_2_TINT);
    let ridge_light = tint_color(theme.control_bg, B_LIGHTEN_2_TINT);
    let tick_col = tint_color(theme.panel_bg, 1.28);

    let left_groove = div()
        .w(px(fill_w))
        .h(px(6.0))
        .rounded_l(px(3.0))
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(div().w_full().h(px(1.0)).bg(rgb(0x000000)))
        .child(div().w_full().h(px(1.0)).bg(rgb(0x111111)))
        .child(div().w_full().h(px(1.0)).bg(rgb(0x222222)))
        .child(div().w_full().h(px(1.0)).bg(rgb(0x333333)))
        .child(div().w_full().h(px(1.0)).bg(rgb(0x000000)))
        .child(div().w_full().h(px(1.0)).bg(rgb(0xe5e5e5)));

    let thumb_grad = div()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .children((0..6).map(move |row| {
            let t = row as f32 / 5.0;
            div()
                .w_full()
                .flex_1()
                .bg(rgb(lerp_color(thumb_top, thumb_bot, t)))
        }));

    let thumb = div()
        .pb(px(1.0))
        .pr(px(1.0))
        .bg(rgba(0x0000003c))
        .rounded(px(1.0))
        .child(
            div()
                .w(px(thumb_w))
                .h(px(thumb_h))
                .relative()
                .overflow_hidden()
                .border_1()
                .border_color(rgb(thumb_frame))
                .rounded(px(1.0))
                .child(thumb_grad)
                .child(
                    div()
                        .size_full()
                        .relative()
                        .border_t_1()
                        .border_l_1()
                        .border_color(rgb(thumb_hi))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .child(div().w(px(1.0)).h(px(6.0)).bg(rgb(ridge_dark)))
                        .child(div().w(px(1.0)).h(px(6.0)).bg(rgb(ridge_light))),
                ),
        );

    let bar = div()
        .w(px(width_px))
        .h(px(18.0))
        .flex()
        .flex_row()
        .items_center()
        .child(left_groove)
        .child(thumb)
        .child(
            div()
                .flex_1()
                .h(px(5.0))
                .rounded_r(px(2.0))
                .bg(rgb(track_bg))
                .border_1()
                .border_color(rgb(border_col)),
        );

    let hash_row = div()
        .w(px(width_px))
        .h(px(5.0))
        .px(px(5.0))
        .flex()
        .flex_row()
        .justify_between()
        .children((0..11).map(|_| div().w(px(1.0)).h(px(4.0)).bg(rgb(tick_col))));

    div()
        .w(px(width_px))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(bar)
        .child(hash_row)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowDirection {
    Up,
    Down,
    Left,
    Right,
}

/// Pixel-exact geometric triangle matching `HaikuControlLook::DrawArrowShape()`.
/// Completely font-independent (never renders missing-glyph tofu boxes).
pub fn renku_arrow(direction: ArrowDirection, color: u32) -> Div {
    match direction {
        ArrowDirection::Up => div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .children([1.0, 3.0, 5.0, 7.0, 9.0].into_iter().map(|w| {
                div().w(px(w)).h(px(1.0)).bg(rgb(color))
            })),
        ArrowDirection::Down => div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .children([9.0, 7.0, 5.0, 3.0, 1.0].into_iter().map(|w| {
                div().w(px(w)).h(px(1.0)).bg(rgb(color))
            })),
        ArrowDirection::Right => div()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .children([9.0, 7.0, 5.0, 3.0, 1.0].into_iter().map(|h| {
                div().w(px(1.0)).h(px(h)).bg(rgb(color))
            })),
        ArrowDirection::Left => div()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .children([1.0, 3.0, 5.0, 7.0, 9.0].into_iter().map(|h| {
                div().w(px(1.0)).h(px(h)).bg(rgb(color))
            })),
    }
}

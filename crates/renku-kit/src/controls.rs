// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Core Haiku Interface Kit controls (`BSeparatorView`, `BBox`, `BCheckBox`,
//! `BRadioButton`, `BSlider`, keycap, and metadata badge) styled with `HaikuControlLook`.

use crate::aa::{AaCanvas, cached_aa_image};
use crate::frame::{haiku_gradient_layer, haiku_vertical_gradient};
use crate::theme::{
    B_DARKEN_2_TINT, B_LIGHTEN_2_TINT, ControlState, HaikuTheme, lerp_color, tint_color,
};
use gpui::{
    Div, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    Styled, Window, div, img, px, rgb,
};

/// Authentic `BSeparatorView` 2px etched horizontal hairline divider (dark top, light bottom).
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

/// Authentic `BSeparatorView` 2px etched vertical hairline divider (dark left, light right).
pub fn renku_separator_vertical(theme: &HaikuTheme) -> Div {
    div()
        .h_full()
        .flex()
        .flex_row()
        .child(
            div()
                .h_full()
                .w(px(1.0))
                .bg(rgb(tint_color(theme.panel_bg, 1.24))),
        )
        .child(
            div()
                .h_full()
                .w(px(1.0))
                .bg(rgb(tint_color(theme.panel_bg, 0.55))),
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlignment {
    Left,
    Center,
    Right,
}

/// Authentic Haiku `BStringView` static text label with alignment.
pub fn renku_string_view(
    theme: &HaikuTheme,
    text: impl Into<String>,
    alignment: TextAlignment,
) -> Div {
    let m = theme.metrics();
    let row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .text_size(px(m.plain_font))
        .text_color(rgb(theme.panel_text));
    let row = match alignment {
        TextAlignment::Left => row.justify_start(),
        TextAlignment::Center => row.justify_center(),
        TextAlignment::Right => row.justify_end(),
    };
    row.child(text.into())
}

/// Authentic Haiku `BToolTip` popup (`B_TOOL_TIP_BACKGROUND_COLOR` = `#ffffcc`
/// with 1px dark border and `B_TOOL_TIP_TEXT_COLOR`).
pub fn renku_tooltip(theme: &HaikuTheme, text: impl Into<String>) -> Div {
    let m = theme.metrics();
    div()
        .px(px(6.0))
        .py(px(3.0))
        .bg(rgb(0xffffcc))
        .border_1()
        .border_color(rgb(0x404040))
        .text_size(px(m.sub_font))
        .text_color(rgb(0x000000))
        .child(text.into())
}

/// Authentic Haiku `BBox` (`B_FANCY_BORDER`) matching `HaikuControlLook::DrawGroupFrame`
/// (3 nested 1px etched frames: `1.03/0.80` -> `1.30` -> `0.80/1.03`).
pub fn renku_group_frame<C: IntoElement>(theme: &HaikuTheme, content: C) -> Div {
    let frame_col = tint_color(theme.panel_bg, 1.30);
    let bevel_light = tint_color(theme.panel_bg, 0.80);
    let bevel_shadow = tint_color(theme.panel_bg, 1.03);
    div()
        .size_full()
        .bg(rgb(theme.panel_bg))
        .border_t_1()
        .border_l_1()
        .border_color(rgb(bevel_shadow))
        .child(
            div()
                .size_full()
                .border_b_1()
                .border_r_1()
                .border_color(rgb(bevel_light))
                .child(
                    div()
                        .size_full()
                        .border_1()
                        .border_color(rgb(frame_col))
                        .child(
                            div()
                                .size_full()
                                .border_t_1()
                                .border_l_1()
                                .border_color(rgb(bevel_light))
                                .child(
                                    div()
                                        .size_full()
                                        .border_b_1()
                                        .border_r_1()
                                        .border_color(rgb(bevel_shadow))
                                        .child(content),
                                ),
                        ),
                ),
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

/// Pure-Rust 4×4 supersampled antialiased diagonal X cross matching `HaikuControlLook::DrawCheckBox`.
fn renku_checkmark_x(color: u32) -> Div {
    let key = 0x4348_4b58_0000_0000u64 | (color as u64);
    let sprite = cached_aa_image(key, || {
        let mut c = AaCanvas::new(16, 16, 0x000000, 0);
        c.stroke_line(4.2, 4.2, 11.8, 11.8, 2.55, color);
        c.stroke_line(11.8, 4.2, 4.2, 11.8, 2.55, color);
        c
    });
    div()
        .w(px(16.0))
        .h(px(16.0))
        .child(img(sprite).w(px(16.0)).h(px(16.0)))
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
    renku_checkbox_with_state(theme, label, checked, ControlState::NORMAL, on_toggle)
}

/// Authentic `BCheckBox` with `ControlState` support (normal, focused, disabled).
pub fn renku_checkbox_with_state<F>(
    theme: &HaikuTheme,
    label: impl Into<String>,
    checked: bool,
    state: ControlState,
    on_toggle: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let label_str: String = label.into();
    let box_sz = (m.plain_font + 2.0).clamp(16.0, 20.0);
    let recess_tl = if state.enabled {
        tint_color(theme.panel_bg, 1.074)
    } else {
        theme.panel_bg
    };
    let recess_br = if state.enabled {
        tint_color(theme.panel_bg, 0.60)
    } else {
        theme.panel_bg
    };
    let (box_top, box_bot) = if state.enabled {
        (tint_color(theme.panel_bg, 0.15), tint_color(theme.panel_bg, 0.0))
    } else {
        (tint_color(theme.panel_bg, 0.40), tint_color(theme.panel_bg, 0.20))
    };
    let box_grad = haiku_gradient_layer(haiku_vertical_gradient(
        &[(box_top, 0.0), (box_bot, 255.0)],
        (box_sz as usize).saturating_sub(4).max(4),
    ));
    let box_border_tl = if !state.enabled {
        0xb7b7b7
    } else if state.focused {
        theme.navigation_base
    } else {
        0x818181
    };
    let box_border_br = if !state.enabled {
        0xb7b7b7
    } else if state.focused {
        theme.navigation_base
    } else {
        0x858585
    };
    let mark_col = if state.enabled {
        theme.control_mark
    } else {
        lerp_color(theme.control_mark, theme.panel_bg, 0.60)
    };
    let text_col = if state.enabled {
        theme.panel_text
    } else {
        tint_color(theme.panel_bg, 1.38)
    };

    let mut interior = div()
        .size_full()
        .relative()
        .child(box_grad)
        .child(
            div()
                .size_full()
                .relative()
                .flex()
                .items_center()
                .justify_center(),
        );
    if checked {
        interior = div()
            .size_full()
            .relative()
            .child(haiku_gradient_layer(haiku_vertical_gradient(
                &[(box_top, 0.0), (box_bot, 255.0)],
                (box_sz as usize).saturating_sub(4).max(4),
            )))
            .child(
                div()
                    .size_full()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(renku_checkmark_x(mark_col)),
            );
    }

    let box_div = div()
        .w(px(box_sz))
        .h(px(box_sz))
        .flex_shrink_0()
        .border_t_1()
        .border_l_1()
        .border_color(rgb(recess_tl))
        .child(
            div()
                .size_full()
                .border_b_1()
                .border_r_1()
                .border_color(rgb(recess_br))
                .child(
                    div()
                        .size_full()
                        .border_t_1()
                        .border_l_1()
                        .border_color(rgb(box_border_tl))
                        .child(
                            div()
                                .size_full()
                                .border_b_1()
                                .border_r_1()
                                .border_color(rgb(box_border_br))
                                .child(interior),
                        ),
                ),
        );

    let mut row = div().flex().flex_row().items_center().child(box_div);
    if state.enabled {
        row = row.on_mouse_down(MouseButton::Left, on_toggle);
    }
    if !label_str.is_empty() {
        row = row.gap(px(m.label_spacing)).child(
            div()
                .text_size(px(m.plain_font))
                .text_color(rgb(text_col))
                .child(label_str),
        );
    }
    row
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
    renku_radio_button_with_state(theme, label, selected, ControlState::NORMAL, on_select)
}

/// Authentic `BRadioButton` with `ControlState` support (normal, focused, disabled).
pub fn renku_radio_button_with_state<F>(
    theme: &HaikuTheme,
    label: impl Into<String>,
    selected: bool,
    state: ControlState,
    on_select: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let label_str: String = label.into();
    let sz = (m.plain_font + 2.0).clamp(16.0, 20.0);
    let sz_u32 = sz as u32;
    let (ring_top, ring_bot) = if state.enabled {
        (tint_color(theme.panel_bg, 0.15), tint_color(theme.panel_bg, 0.0))
    } else {
        (tint_color(theme.panel_bg, 0.40), tint_color(theme.panel_bg, 0.20))
    };
    let (border_tl, border_br) = if !state.enabled {
        let c = tint_color(theme.panel_bg, 1.15);
        (c, tint_color(c, 0.80))
    } else if state.focused {
        (theme.navigation_base, theme.navigation_base)
    } else {
        let c = tint_color(theme.panel_bg, 1.45);
        (c, tint_color(c, 0.80))
    };
    let (recess_tl, recess_br) = (
        tint_color(theme.panel_bg, 1.11),
        tint_color(theme.panel_bg, 0.55),
    );
    let dot_col = if state.enabled {
        theme.control_mark
    } else {
        lerp_color(theme.control_mark, theme.panel_bg, 0.60)
    };
    let text_col = if state.enabled {
        theme.panel_text
    } else {
        tint_color(theme.panel_bg, 1.38)
    };

    let key = 0x5241_4449_0000_0000u64
        ^ ((sz_u32 as u64) << 28)
        ^ ((selected as u64) << 27)
        ^ ((state.enabled as u64) << 26)
        ^ ((state.focused as u64) << 25)
        ^ (theme.panel_bg as u64)
        ^ ((dot_col as u64) << 8);
    let panel_bg = theme.panel_bg;
    let enabled = state.enabled;
    let sprite = cached_aa_image(key, move || {
        let mut c = AaCanvas::new(sz_u32, sz_u32, panel_bg, 255);
        let center = sz * 0.5;
        let r_outer = center - 0.05;
        let r_border_out = center - 1.0;
        let r_border_in = center - 2.0;
        if enabled {
            c.stroke_circle_directional(center, center, r_border_out, r_outer, recess_tl, recess_br);
        }
        c.fill_circle_vertical_gradient(
            center,
            center,
            r_border_in + 0.15,
            &[(ring_top, 0.0), (ring_bot, 255.0)],
        );
        c.stroke_circle_directional(center, center, r_border_in, r_border_out, border_tl, border_br);
        if selected {
            c.fill_circle(center, center, (sz * 0.14).max(2.4), dot_col);
        }
        c
    });

    let ring = div()
        .w(px(sz))
        .h(px(sz))
        .flex_shrink_0()
        .child(img(sprite).w(px(sz)).h(px(sz)));

    let mut row = div().flex().flex_row().items_center().child(ring);
    if state.enabled {
        row = row.on_mouse_down(MouseButton::Left, on_select);
    }
    if !label_str.is_empty() {
        row = row.gap(px(m.label_spacing)).child(
            div()
                .text_size(px(m.plain_font))
                .text_color(rgb(text_col))
                .child(label_str),
        );
    }
    row
}

/// Authentic Haiku `BSlider` thumb style (`B_BLOCK_THUMB` vs `B_TRIANGLE_THUMB`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliderThumbStyle {
    Block,
    Triangle,
}

/// Authentic Haiku `BSlider` horizontal bar (enabled).
pub fn renku_slider(theme: &HaikuTheme, fraction: f32, width_px: f32) -> Div {
    renku_slider_with_state(theme, fraction, width_px, ControlState::NORMAL)
}

/// Authentic Haiku `BSlider` horizontal bar with `ControlState` support (normal, disabled).
pub fn renku_slider_with_state(
    theme: &HaikuTheme,
    fraction: f32,
    width_px: f32,
    state: ControlState,
) -> Div {
    renku_slider_full(theme, fraction, width_px, state, SliderThumbStyle::Block, None)
}

/// Authentic Haiku `BSlider` with full `BSlider` options: `ControlState`,
/// `SliderThumbStyle` (`Block` or `Triangle`), and optional `UseFillColor`.
pub fn renku_slider_full(
    theme: &HaikuTheme,
    fraction: f32,
    width_px: f32,
    state: ControlState,
    thumb_style: SliderThumbStyle,
    fill_color: Option<u32>,
) -> Div {
    let frac = fraction.clamp(0.0, 1.0);
    let thumb_w = 17.0;
    let thumb_h = 14.0;
    let thumb_x = ((width_px - thumb_w) * frac).floor().max(0.0);
    let thumb_tl = if state.enabled {
        tint_color(theme.control_bg, 1.60)
    } else {
        tint_color(theme.control_bg, 1.30)
    };
    let thumb_br = if state.enabled {
        tint_color(theme.control_bg, 1.65)
    } else {
        tint_color(theme.control_bg, 1.35)
    };
    let thumb_top = tint_color(theme.control_bg, if state.enabled { 0.68 } else { 0.88 });
    let thumb_bot = tint_color(theme.control_bg, if state.enabled { 1.02 } else { 1.00 });
    let thumb_hi = if state.enabled { 0xf8f8f8 } else { 0xebebeb };
    let thumb_sh = if state.enabled { 0xc6c6c6 } else { 0xdedede };
    let ridge_dark = lerp_color(
        theme.control_bg,
        tint_color(theme.control_bg, B_DARKEN_2_TINT),
        0.5,
    );
    let ridge_light = lerp_color(
        theme.control_bg,
        tint_color(theme.control_bg, B_LIGHTEN_2_TINT),
        0.5,
    );
    let tick_dark = tint_color(theme.panel_bg, if state.enabled { 1.14 } else { 1.07 });
    let tick_light = tint_color(theme.panel_bg, if state.enabled { 0.80 } else { 0.90 });

    // Exact 6-row recessed HaikuControlLook::DrawSliderBar groove (y=4..10)
    let bar_rows: [u32; 6] = if !state.enabled {
        [
            theme.panel_bg,
            0x989898,
            0xc8c8c8,
            0xd0d0d0,
            0xa2a2a2,
            theme.panel_bg,
        ]
    } else {
        [0xc8c8c8, 0x5c5c5c, 0xb6b6b6, 0xc6c6c6, 0x6e6e6e, 0xe5e5e5]
    };
    let bar_w_u32 = (width_px.max(6.0)) as u32;
    let split_x = (2.0 + (width_px - 3.0).max(0.0) * frac).floor();
    let fill_spec = fill_color.map(|fc| {
        let fc_eff = if state.enabled {
            fc
        } else {
            lerp_color(fc, theme.panel_bg, 0.60)
        };
        let fill_top = tint_color(fc_eff, if state.enabled { 1.10 } else { 1.05 });
        let fill_bot = tint_color(fc_eff, if state.enabled { 0.80 } else { 0.90 });
        let fill_grad = haiku_vertical_gradient(&[(fill_top, 0.0), (fill_bot, 255.0)], 2);
        (
            [
                bar_rows[0],
                tint_color(fc_eff, if state.enabled { 1.50 } else { 1.25 }),
                fill_grad[0],
                fill_grad[1],
                tint_color(fc_eff, if state.enabled { 1.40 } else { 1.20 }),
                bar_rows[5],
            ],
            split_x,
        )
    });
    let bar_key = 0x534c_4944_0000_0000u64
        ^ ((bar_w_u32 as u64) << 24)
        ^ ((state.enabled as u64) << 23)
        ^ ((fill_color.unwrap_or(0) as u64) << 4)
        ^ ((fill_spec.map(|(_, fx)| fx as u64).unwrap_or(0)) << 16)
        ^ (theme.panel_bg as u64);
    let panel_bg = theme.panel_bg;
    let bar_sprite = cached_aa_image(bar_key, move || {
        let mut c = AaCanvas::new(bar_w_u32, 6, panel_bg, 255);
        c.draw_slider_pill_bar(bar_rows, fill_spec);
        c
    });
    let bar_groove = div()
        .absolute()
        .top(px(4.0))
        .left(px(0.0))
        .w(px(width_px))
        .h(px(6.0))
        .child(img(bar_sprite).w(px(width_px)).h(px(6.0)));

    let thumb = match thumb_style {
        SliderThumbStyle::Block => {
            let full_thumb = if state.enabled {
                haiku_vertical_gradient(
                    &[
                        (tint_color(theme.control_bg, 0.60), 0.0),
                        (tint_color(theme.control_bg, 0.75), 132.0),
                        (tint_color(theme.control_bg, 0.90), 136.0),
                        (tint_color(theme.control_bg, 1.01), 255.0),
                    ],
                    11,
                )
            } else {
                haiku_vertical_gradient(
                    &[
                        (tint_color(theme.control_bg, 0.80), 0.0),
                        (tint_color(theme.control_bg, 0.875), 132.0),
                        (tint_color(theme.control_bg, 0.95), 136.0),
                        (tint_color(theme.control_bg, 1.005), 255.0),
                    ],
                    11,
                )
            };
            let thumb_grad = haiku_gradient_layer(
                full_thumb.get(1..10).unwrap_or(&full_thumb).to_vec(),
            );

            let shadow_col = if state.enabled { 0xa5a5a5 } else { 0xbebebe };
            div()
                .absolute()
                .top(px(0.0))
                .left(px(thumb_x))
                .w(px(thumb_w))
                .h(px(thumb_h))
                .pb(px(1.0))
                .pr(px(1.0))
                .bg(rgb(shadow_col))
                .child(
                    div()
                        .size_full()
                        .border_t_1()
                        .border_l_1()
                        .border_color(rgb(thumb_tl))
                        .child(
                            div()
                                .size_full()
                                .border_b_1()
                                .border_r_1()
                                .border_color(rgb(thumb_br))
                                .child(
                                    div()
                                        .size_full()
                                        .border_b_1()
                                        .border_r_1()
                                        .border_color(rgb(thumb_sh))
                                        .child(
                                            div()
                                                .size_full()
                                                .border_t_1()
                                                .border_l_1()
                                                .border_color(rgb(thumb_hi))
                                                .child(
                                                    div()
                                                        .size_full()
                                                        .relative()
                                                        .child(thumb_grad)
                                                        .child(
                                                            div()
                                                                .size_full()
                                                                .relative()
                                                                .flex()
                                                                .flex_row()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(div().w(px(1.0)).h(px(7.0)).bg(rgb(ridge_dark)))
                                                                .child(div().w(px(1.0)).h(px(7.0)).bg(rgb(ridge_light))),
                                                        ),
                                                ),
                                        ),
                                ),
                        ),
                )
        }
        SliderThumbStyle::Triangle => {
            // Geometric upward-pointing HaikuControlLook::DrawSliderTriangle thumb
            div()
                .absolute()
                .top(px(8.0))
                .left(px(thumb_x + 2.0))
                .w(px(13.0))
                .h(px(8.0))
                .flex()
                .flex_col()
                .items_center()
                .children([1.0, 3.0, 5.0, 7.0, 9.0, 11.0, 13.0].into_iter().enumerate().map(
                    move |(row, w)| {
                        let c = if row == 0 || row == 6 {
                            thumb_tl
                        } else {
                            lerp_color(thumb_top, thumb_bot, row as f32 / 6.0)
                        };
                        div().w(px(w)).h(px(1.0)).bg(rgb(c))
                    },
                ))
        }
    };

    let hash_span = (width_px - 11.1).max(0.0);
    let hash_row = div()
        .absolute()
        .top(px(19.0))
        .left(px(0.0))
        .w(px(width_px))
        .h(px(5.0))
        .relative()
        .children((0..11).map(move |i| {
            let x = (5.0 + (i as f32) * hash_span / 10.0).floor();
            div()
                .absolute()
                .top(px(0.0))
                .left(px(x))
                .w(px(2.0))
                .h(px(5.0))
                .flex()
                .flex_row()
                .child(div().w(px(1.0)).h_full().bg(rgb(tick_dark)))
                .child(div().w(px(1.0)).h_full().bg(rgb(tick_light)))
        }));

    div()
        .w(px(width_px))
        .h(px(24.0))
        .relative()
        .child(bar_groove)
        .child(thumb)
        .child(hash_row)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowDirection {
    Up,
    Down,
    Left,
    Right,
}

/// Pure-Rust 4×4 supersampled antialiased triangle matching `HaikuControlLook::DrawArrowShape()`.
pub fn renku_arrow(direction: ArrowDirection, color: u32) -> Div {
    let dir_id = match direction {
        ArrowDirection::Up => 0u64,
        ArrowDirection::Down => 1u64,
        ArrowDirection::Left => 2u64,
        ArrowDirection::Right => 3u64,
    };
    let (w, h) = match direction {
        ArrowDirection::Up | ArrowDirection::Down => (9u32, 5u32),
        ArrowDirection::Left | ArrowDirection::Right => (5u32, 9u32),
    };
    let key = 0x4152_5257_0000_0000u64 | (dir_id << 24) | (color as u64);
    let sprite = cached_aa_image(key, move || {
        let mut c = AaCanvas::new(w, h, 0x000000, 0);
        match direction {
            ArrowDirection::Up => c.fill_triangle((4.5, 0.3), (0.3, 4.7), (8.7, 4.7), color),
            ArrowDirection::Down => c.fill_triangle((0.3, 0.3), (8.7, 0.3), (4.5, 4.7), color),
            ArrowDirection::Left => c.fill_triangle((0.3, 4.5), (4.7, 0.3), (4.7, 8.7), color),
            ArrowDirection::Right => c.fill_triangle((0.3, 0.3), (4.7, 4.5), (0.3, 8.7), color),
        }
        c
    });
    div()
        .w(px(w as f32))
        .h(px(h as f32))
        .flex_shrink_0()
        .child(img(sprite).w(px(w as f32)).h(px(h as f32)))
}

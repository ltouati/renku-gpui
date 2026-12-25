// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic `BButton` widget mirroring `HaikuControlLook::_DrawButtonFrame`
//! and `_DrawButtonBackground`.

use crate::theme::{
    B_DARKEN_1_TINT, B_DARKEN_3_TINT, B_LIGHTEN_MAX_TINT, HaikuTheme, lerp_color, tint_color,
};
use gpui::{
    Div, FontWeight, InteractiveElement, MouseButton, MouseDownEvent, ParentElement, Styled,
    Window, div, px, rgb,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    /// Standard beveled Haiku button (`B_CONTROL_BACKGROUND_COLOR`).
    Standard,
    /// Native Haiku `MakeDefault(true)` button: standard beveled button wrapped
    /// in the classic 3px dark-gray default-button frame.
    Default,
    /// Explicit accent / primary button (`B_CONTROL_HIGHLIGHT_COLOR`).
    Primary,
    /// Compact secondary button (e.g. inline Clear / Remove).
    Compact,
}

/// Build an authentic Haiku `BButton` element with `HaikuControlLook` 2-layer bevel,
/// font-proportional BeOS HIG padding, and click handler.
pub fn renku_button<F>(
    theme: &HaikuTheme,
    label: impl Into<String>,
    style: ButtonStyle,
    on_click: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let (base, fg, h, pad_x, fs) = match style {
        ButtonStyle::Primary => (
            theme.control_highlight,
            0xffffff,
            m.button_height,
            m.button_pad_x,
            m.plain_font,
        ),
        ButtonStyle::Standard | ButtonStyle::Default => (
            theme.control_bg,
            theme.control_text,
            m.button_height,
            m.button_pad_x,
            m.plain_font,
        ),
        ButtonStyle::Compact => (
            theme.control_bg,
            theme.control_text,
            (m.sub_font + 13.0).ceil(),
            12.0,
            m.sub_font,
        ),
    };

    let outer_border = tint_color(base, B_DARKEN_3_TINT);
    let bevel_top = tint_color(base, B_LIGHTEN_MAX_TINT);
    let bevel_bottom = tint_color(base, B_DARKEN_1_TINT);
    let surface_top = if style == ButtonStyle::Primary {
        tint_color(base, 0.85)
    } else {
        tint_color(base, 0.78)
    };
    let surface_bottom = if style == ButtonStyle::Primary {
        tint_color(base, 1.05)
    } else {
        tint_color(base, 1.02)
    };

    let grad_bands = 8usize;
    let smooth_grad = div()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .children((0..grad_bands).map(|row| {
            let t = row as f32 / ((grad_bands - 1) as f32);
            div()
                .w_full()
                .flex_1()
                .bg(rgb(lerp_color(surface_top, surface_bottom, t)))
        }));

    let min_w = match style {
        ButtonStyle::Compact => 64.0,
        _ => (74.0 * (m.plain_font / 12.0).max(1.0)).round(),
    };
    let core = div()
        .h(px(h))
        .min_w(px(min_w))
        .rounded(px(2.0))
        .bg(rgb(surface_bottom))
        .border_1()
        .border_color(rgb(outer_border))
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, on_click)
        .child(
            div()
                .size_full()
                .relative()
                .border_b_1()
                .border_r_1()
                .border_color(rgb(bevel_bottom))
                .child(smooth_grad)
                .child(
                    div()
                        .size_full()
                        .relative()
                        .px(px(pad_x))
                        .border_t_1()
                        .border_l_1()
                        .border_color(rgb(bevel_top))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(fs))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(fg))
                        .child(label.into()),
                ),
        );

    if style == ButtonStyle::Default {
        let default_ring = tint_color(theme.panel_bg, 1.32);
        let default_inner = tint_color(theme.panel_bg, 1.16);
        div()
            .p(px(2.0))
            .rounded(px(3.0))
            .bg(rgb(default_inner))
            .border_1()
            .border_color(rgb(default_ring))
            .child(core)
    } else {
        core
    }
}

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic `BButton` widget mirroring `HaikuControlLook::_DrawButtonFrame`
//! and `_DrawButtonBackground`.

use crate::theme::{B_DARKEN_3_TINT, HaikuTheme, tint_color};
use gpui::{
    Div, InteractiveElement, MouseButton, MouseDownEvent, ParentElement, Styled, Window, div, px,
    rgb,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    /// Standard beveled Haiku button (`B_CONTROL_BACKGROUND_COLOR`).
    Standard,
    /// Primary / default action button (`B_CONTROL_HIGHLIGHT_COLOR` with outer default border).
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
        ButtonStyle::Standard => (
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

    // Exact HaikuControlLook::_DrawButtonFrame & _DrawButtonBackground tints:
    // outer border = tint(base, B_DARKEN_3_TINT), top bevel = tint(base, 0.5),
    // bottom/right bevel = tint(base, 1.08), surface = tint(base, 0.96)
    let outer_border = tint_color(base, B_DARKEN_3_TINT);
    let bevel_top = tint_color(base, 0.5);
    let bevel_bottom = tint_color(base, 1.08);
    let surface = if style == ButtonStyle::Primary {
        base
    } else {
        tint_color(base, 0.96)
    };

    div()
        .h(px(h))
        .rounded(px(3.0))
        .bg(rgb(surface))
        .border_1()
        .border_color(rgb(outer_border))
        .on_mouse_down(MouseButton::Left, on_click)
        .child(
            div()
                .size_full()
                .px(px(pad_x))
                .pb(px(4.0))
                .rounded(px(2.0))
                .border_t_1()
                .border_l_1()
                .border_color(rgb(bevel_top))
                .border_b_1()
                .border_r_1()
                .border_color(rgb(bevel_bottom))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(fs))
                .text_color(rgb(fg))
                .child(label.into()),
        )
}

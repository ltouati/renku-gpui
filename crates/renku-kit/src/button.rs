// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic `BButton` widget mirroring `HaikuControlLook::_DrawButtonFrame`
//! and `_DrawButtonBackground` across normal, default, pressed, focused, and
//! disabled states.

use crate::controls::{ArrowDirection, renku_arrow};
use crate::frame::{
    FrameColors, bevel_frame, haiku_gradient_layer, haiku_vertical_gradient, recessed_outer_frame,
};
use crate::theme::{
    ControlLookStyle, ControlState, HaikuTheme, glossy_gradient_color, lerp_color, tint_color,
};
use gpui::{
    Div, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    Styled, Window, div, px, rgb,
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

/// Build an authentic Haiku `BButton` element in its normal enabled state.
pub fn renku_button<F>(
    theme: &HaikuTheme,
    label: impl Into<String>,
    style: ButtonStyle,
    on_click: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    renku_button_with_state(theme, label, style, ControlState::NORMAL, on_click)
}

/// Build an authentic Haiku `BButton` with full `ControlState` support
/// (normal, default, pressed/activated, focused, disabled).
pub fn renku_button_with_state<F>(
    theme: &HaikuTheme,
    label: impl Into<String>,
    style: ButtonStyle,
    state: ControlState,
    on_click: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let (mut base, mut fg, h, pad_x, fs) = match style {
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

    if !state.enabled {
        base = theme.control_bg;
        fg = lerp_color(theme.control_text, theme.control_bg, 0.52);
    }

    let min_w = match style {
        ButtonStyle::Compact => 64.0,
        _ => (74.0 * (m.plain_font / 12.0).max(1.0)).round(),
    };
    let label_el = div()
        .size_full()
        .relative()
        .px(px(pad_x))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(fs))
        .font_weight(FontWeight::NORMAL)
        .text_color(rgb(fg))
        .child(label.into());

    if theme.control_look == ControlLookStyle::Flat {
        let flat_bg = if !state.enabled {
            tint_color(theme.panel_bg, 0.96)
        } else if state.pressed {
            tint_color(base, 1.14)
        } else {
            base
        };
        let flat_border = if !state.enabled {
            tint_color(theme.control_border, 0.85)
        } else if state.focused {
            theme.navigation_base
        } else if style == ButtonStyle::Default {
            theme.control_highlight
        } else {
            theme.control_border
        };
        let mut flat_btn = div()
            .h(px(h))
            .min_w(px(min_w))
            .rounded(px(3.0))
            .bg(rgb(flat_bg))
            .border_1()
            .border_color(rgb(flat_border))
            .child(label_el);
        if state.enabled {
            flat_btn = flat_btn.on_mouse_down(MouseButton::Left, on_click);
        }
        return flat_btn;
    }

    if theme.control_look == ControlLookStyle::Be {
        let be_bg = if state.pressed && state.enabled {
            tint_color(base, 1.15)
        } else {
            base
        };
        let outer_tl = if state.focused && state.enabled {
            theme.navigation_base
        } else if state.pressed && state.enabled {
            tint_color(theme.panel_bg, 1.48)
        } else {
            tint_color(theme.panel_bg, 1.38)
        };
        let outer_br = if state.focused && state.enabled {
            theme.navigation_base
        } else {
            tint_color(theme.panel_bg, 1.48)
        };
        let inner_tl = if state.pressed && state.enabled {
            tint_color(base, 1.25)
        } else {
            lerp_color(base, theme.shine, 0.72)
        };
        let inner_br = if state.pressed && state.enabled {
            lerp_color(base, theme.shine, 0.35)
        } else {
            tint_color(base, 1.25)
        };
        let mut be_btn = div()
            .h(px(h))
            .min_w(px(min_w))
            .bg(rgb(be_bg))
            .child(bevel_frame(
                FrameColors::new(outer_tl, outer_br),
                bevel_frame(FrameColors::new(inner_tl, inner_br), label_el),
            ));
        if state.enabled {
            be_btn = be_btn.on_mouse_down(MouseButton::Left, on_click);
        }
        return if style == ButtonStyle::Default {
            div()
                .p(px(2.0))
                .border_1()
                .border_color(rgb(tint_color(theme.panel_bg, 1.45)))
                .bg(rgb(tint_color(theme.panel_bg, 1.18)))
                .child(be_btn)
        } else {
            be_btn
        };
    }

    let (frame_tl, frame_br) = if !state.enabled {
        (tint_color(theme.panel_bg, 1.125), tint_color(theme.panel_bg, 1.24))
    } else if state.focused {
        (theme.navigation_base, theme.navigation_base)
    } else if state.pressed {
        (tint_color(theme.panel_bg, 1.47), tint_color(theme.panel_bg, 1.33))
    } else if style == ButtonStyle::Default {
        (0x5d5d5d, 0x4a4a4a)
    } else {
        (tint_color(theme.panel_bg, 1.33), tint_color(theme.panel_bg, 1.47))
    };

    let bevel_top = if !state.enabled {
        tint_color(theme.panel_bg, 0.88)
    } else if state.pressed {
        if theme.is_dark() {
            tint_color(base, 1.22)
        } else {
            0xb8b8b8
        }
    } else if theme.is_dark() {
        tint_color(base, 0.72)
    } else {
        0xf8f8f8
    };
    let bevel_bottom = if !state.enabled {
        tint_color(theme.panel_bg, 1.06)
    } else if theme.is_dark() {
        tint_color(base, 1.22)
    } else {
        0xc6c6c6
    };

    let (t0, t1, t2, t3) = if !state.enabled {
        (0.80, 0.875, 0.95, 1.005)
    } else if state.pressed {
        (1.135, 1.12, 1.115, 1.105)
    } else if style == ButtonStyle::Primary {
        (0.82, 0.94, 1.00, 1.06)
    } else {
        (0.60, 0.75, 0.90, 1.01)
    };
    let surface_bottom = tint_color(base, t3);

    let full_rows = (h as usize).saturating_sub(4).max(8);
    let grad_colors = if state.pressed && state.enabled {
        let full = haiku_vertical_gradient(
            &[(tint_color(base, 1.135), 0.0), (tint_color(base, 1.105), 255.0)],
            full_rows,
        );
        full.get(2..).unwrap_or(&full).to_vec()
    } else {
        // HaikuControlLook::_DrawNonFlatButtonBackground computes _MakeButtonGradient
        // over the full h-4 rect before the 1px top/bottom bevels inset it.
        let full = haiku_vertical_gradient(
            &[
                (tint_color(base, t0), 0.0),
                (tint_color(base, t1), 132.0),
                (tint_color(base, t2), 136.0),
                (tint_color(base, t3), 255.0),
            ],
            full_rows,
        );
        full.get(1..full_rows.saturating_sub(1))
            .unwrap_or(&full)
            .to_vec()
    };
    let smooth_grad = haiku_gradient_layer(grad_colors);

    let interior = if state.pressed && state.enabled {
        // Native HaikuControlLook::_DrawButtonBackground (B_ACTIVATED):
        // 2px top/left recessed shadow (0xb8b8b8), 0px bottom/right bevel,
        // linear gradient filling the remaining h-6 rows to the bottom/right frame.
        div()
            .size_full()
            .border_t_2()
            .border_l_2()
            .border_color(rgb(bevel_top))
            .child(
                div()
                    .size_full()
                    .relative()
                    .child(smooth_grad)
                    .child(label_el),
            )
    } else {
        div()
            .size_full()
            .border_b_1()
            .border_r_1()
            .border_color(rgb(bevel_bottom))
            .child(
                div()
                    .size_full()
                    .border_t_1()
                    .border_l_1()
                    .border_color(rgb(bevel_top))
                    .child(
                        div()
                            .size_full()
                            .relative()
                            .child(smooth_grad)
                            .child(label_el),
                    ),
            )
    };

    let mut inner_btn = div()
        .size_full()
        .bg(rgb(surface_bottom))
        .border_t_1()
        .border_l_1()
        .border_color(rgb(frame_tl))
        .overflow_hidden()
        .child(
            div()
                .size_full()
                .border_b_1()
                .border_r_1()
                .border_color(rgb(frame_br))
                .child(interior),
        );
    if state.enabled {
        inner_btn = inner_btn.on_mouse_down(MouseButton::Left, on_click);
    }

    if style == ButtonStyle::Default {
        let default_band = tint_color(theme.panel_bg, 1.20);
        let default_recess_tl = tint_color(theme.panel_bg, 1.33);
        let default_recess_br = tint_color(theme.panel_bg, 1.175);
        div()
            .h(px(h + 6.0))
            .min_w(px(min_w + 6.0))
            .p(px(1.0))
            .bg(rgb(theme.panel_bg))
            .child(
                div()
                    .size_full()
                    .p(px(2.0))
                    .bg(rgb(default_band))
                    .child(
                        div()
                            .size_full()
                            .border_t_1()
                            .border_l_1()
                            .border_color(rgb(default_recess_tl))
                            .child(
                                div()
                                    .size_full()
                                    .border_b_1()
                                    .border_r_1()
                                    .border_color(rgb(default_recess_br))
                                    .child(inner_btn),
                            ),
                    ),
            )
    } else {
        // Exact 1px outer recessed frame matching HaikuControlLook::_DrawOuterResessedFrame
        div()
            .h(px(h))
            .min_w(px(min_w))
            .child(recessed_outer_frame(theme, state.enabled, inner_btn))
    }
}

/// Authentic Haiku `BPictureButton` (`B_ONE_STATE_BUTTON` / `B_TWO_STATE_BUTTON`)
/// hosting arbitrary custom icon/picture content inside a standard Haiku button frame.
pub fn renku_picture_button<C, F>(
    theme: &HaikuTheme,
    width_px: f32,
    height_px: f32,
    state: ControlState,
    content: C,
    on_click: F,
) -> Div
where
    C: IntoElement,
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let base = theme.control_bg;
    let frame_colors = if !state.enabled {
        FrameColors::new(
            tint_color(theme.panel_bg, 1.125),
            tint_color(theme.panel_bg, 1.24),
        )
    } else if state.pressed {
        FrameColors::new(
            tint_color(theme.panel_bg, 1.47),
            tint_color(theme.panel_bg, 1.33),
        )
    } else {
        FrameColors::new(
            tint_color(theme.panel_bg, 1.33),
            tint_color(theme.panel_bg, 1.47),
        )
    };
    let fill = if state.pressed {
        0xc0c0c0
    } else {
        glossy_gradient_color(base, 0.63, 0.76, 0.94, 1.01, 0.4)
    };
    let mut inner = bevel_frame(
        frame_colors,
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(content),
    )
    .bg(rgb(fill));
    if state.enabled {
        inner = inner.on_mouse_down(MouseButton::Left, on_click);
    }
    div()
        .w(px(width_px))
        .h(px(height_px))
        .child(recessed_outer_frame(theme, state.enabled, inner))
}

/// Authentic Haiku split button with popup arrow matching
/// `HaikuControlLook::DrawButtonWithPopUpBackground`.
pub fn renku_button_with_popup<FMain, FPop>(
    theme: &HaikuTheme,
    label: impl Into<String>,
    state: ControlState,
    on_click: FMain,
    on_popup: FPop,
) -> Div
where
    FMain: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    FPop: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let h = m.button_height;
    let arrow_col = if state.enabled { 0x4d4d4d } else { 0x909090 };
    let divider = if state.enabled { 0xc6c6c6 } else { 0xcfcfcf };

    let mut pop = div()
        .w(px(20.0))
        .h_full()
        .border_l_1()
        .border_color(rgb(divider))
        .flex()
        .items_center()
        .justify_center()
        .child(renku_arrow(ArrowDirection::Down, arrow_col));
    if state.enabled {
        pop = pop.on_mouse_down(MouseButton::Left, on_popup);
    }

    div()
        .h(px(h))
        .flex()
        .flex_row()
        .items_center()
        .child(renku_button_with_state(
            theme,
            label,
            ButtonStyle::Standard,
            state,
            on_click,
        ))
        .child(
            div()
                .h(px(h))
                .ml(px(-2.0))
                .bg(rgb(theme.control_bg))
                .border_1()
                .border_color(rgb(if state.enabled { 0x909090 } else { 0xb7b7b7 }))
                .child(pop),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_builds_across_all_styles_and_control_states() {
        let t = HaikuTheme::default();
        let styles = [
            ButtonStyle::Standard,
            ButtonStyle::Default,
            ButtonStyle::Primary,
            ButtonStyle::Compact,
        ];
        let states = [
            ControlState::NORMAL,
            ControlState::FOCUSED,
            ControlState::PRESSED,
            ControlState::DISABLED,
        ];
        for style in styles {
            for state in states {
                let _ = renku_button_with_state(&t, "OK", style, state, |_, _, _| {});
            }
        }
        let _ = renku_button(&t, "Apply", ButtonStyle::Standard, |_, _, _| {});
    }

    #[test]
    fn picture_button_and_split_popup_button_build_across_states() {
        let t = HaikuTheme::default();
        for state in [
            ControlState::NORMAL,
            ControlState::PRESSED,
            ControlState::DISABLED,
        ] {
            let _ = renku_picture_button(&t, 32.0, 28.0, state, div(), |_, _, _| {});
            let _ = renku_button_with_popup(&t, "Export", state, |_, _, _| {}, |_, _, _| {});
        }
    }
}

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BStatusBar` progress indicator matching
//! `HaikuControlLook::DrawStatusBar` (`_FillGlossyGradient(0.55, 0.68, 0.76, 0.90)`
//! and `_FillGradient(0.25, 0.06)`).

use crate::animation::{Motion, RenkuAnimateExt};
use crate::frame::{haiku_gradient_layer, haiku_vertical_gradient};
use crate::theme::{ControlLookStyle, HaikuTheme, tint_color};
use gpui::{Div, ElementId, ParentElement, Styled, div, px, rgb};

/// Default Haiku `B_STATUS_BAR_COLOR` (`rgb(50, 150, 255)`).
pub const B_STATUS_BAR_COLOR: u32 = 0x3296ff;

#[derive(Debug, Clone, PartialEq)]
pub struct StatusBarState {
    pub value: f32,
    pub max_value: f32,
    pub label: String,
    pub trailing_label: String,
}

impl StatusBarState {
    pub fn new(label: impl Into<String>, max_value: f32) -> Self {
        let clean_max = if max_value.is_finite() {
            max_value.max(0.0)
        } else {
            0.0
        };
        Self {
            value: 0.0,
            max_value: clean_max,
            label: label.into(),
            trailing_label: String::new(),
        }
    }

    pub fn with_trailing_label(mut self, trailing: impl Into<String>) -> Self {
        self.trailing_label = trailing.into();
        self
    }

    pub fn fraction(&self) -> f32 {
        if !self.max_value.is_finite() || self.max_value <= 0.0 || !self.value.is_finite() {
            return 0.0;
        }
        (self.value / self.max_value).clamp(0.0, 1.0)
    }

    pub fn set_value(&mut self, value: f32) {
        if !value.is_finite() {
            return;
        }
        let max = if self.max_value.is_finite() {
            self.max_value.max(0.0)
        } else {
            0.0
        };
        self.value = value.clamp(0.0, max);
    }

    pub fn update(&mut self, delta: f32) {
        self.set_value(self.value + delta);
    }

    pub fn reset(&mut self) {
        self.value = 0.0;
    }
}

const MAX_STATUS_BAR_WIDTH_PX: f32 = 100_000.0;

#[inline]
fn sanitize_width_px(width_px: f32) -> f32 {
    if width_px.is_finite() {
        width_px.clamp(0.0, MAX_STATUS_BAR_WIDTH_PX)
    } else {
        0.0
    }
}

#[inline]
fn status_bar_fill_flags(filled_w: f32, width_px: f32) -> (bool, bool) {
    let inner_w = (width_px - 2.0).max(0.0);
    (filled_w >= 2.0, filled_w < inner_w)
}

#[inline]
fn compute_filled_width(frac: f32, width_px: f32) -> f32 {
    if frac <= 0.0 {
        0.0
    } else if frac >= 1.0 {
        (width_px - 1.0).max(0.0)
    } else {
        (((width_px - 1.0).max(0.0) * frac).floor() - 1.0).max(0.0)
    }
}

/// Renders an authentic Haiku `BStatusBar` matching `HaikuControlLook::DrawStatusBar`
/// pixel-for-pixel: 4-stop glossy blue gradient, 4-sided tinted bar border,
/// recessed white track gradient, and 1px shadow edge next to the filled bar.
pub fn renku_status_bar(
    theme: &HaikuTheme,
    state: &StatusBarState,
    width_px: f32,
    bar_color: Option<u32>,
) -> Div {
    let width_px = sanitize_width_px(width_px);
    let m = theme.metrics();
    let fill_col = bar_color.unwrap_or(theme.status_bar);
    let frac = state.fraction();
    let filled_w = compute_filled_width(frac, width_px);
    let bar_h = (m.plain_font + 11.0).clamp(18.0, 29.0);
    let container = build_status_bar_header(theme, state, width_px);
    let bar = build_status_bar_box(
        theme,
        width_px,
        bar_h,
        fill_col,
        frac > 0.0,
        frac < 1.0,
        filled_w,
        false,
    );
    container.child(bar)
}

/// Animated variant of [`renku_status_bar`] whose glossy fill width, recessed
/// track, and outer borders glide smoothly via `Motion::smooth()` whenever
/// `state.value` updates, while matching [`renku_status_bar`] pixel-for-pixel
/// at rest and under reduced motion.
pub fn renku_status_bar_animated(
    id: impl Into<ElementId>,
    theme: &HaikuTheme,
    state: &StatusBarState,
    width_px: f32,
    bar_color: Option<u32>,
) -> Div {
    let width_px = sanitize_width_px(width_px);
    let m = theme.metrics();
    let fill_col = bar_color.unwrap_or(theme.status_bar);
    let frac = state.fraction();
    let filled_w = compute_filled_width(frac, width_px);
    let bar_h = (m.plain_font + 11.0).clamp(18.0, 29.0);
    let target_w = if filled_w >= 2.0 { filled_w } else { 0.0 };
    let theme_copy = *theme;
    let container = build_status_bar_header(theme, state, width_px);

    let bar = div().w(px(width_px)).h(px(bar_h)).animate(
        id,
        target_w,
        Motion::smooth(),
        move |slot, anim_w| {
            let w = anim_w.clamp(0.0, (width_px - 1.0).max(0.0));
            let (has_fill, has_unfilled) = status_bar_fill_flags(w, width_px);
            slot.child(build_status_bar_box(
                &theme_copy,
                width_px,
                bar_h,
                fill_col,
                has_fill || frac > 0.0,
                has_unfilled,
                w,
                true,
            ))
        },
    );
    container.child(bar)
}

fn build_status_bar_header(theme: &HaikuTheme, state: &StatusBarState, width_px: f32) -> Div {
    let m = theme.metrics();
    let mut container = div().w(px(width_px)).flex().flex_col().gap(px(4.0));

    if !state.label.is_empty() || !state.trailing_label.is_empty() {
        container = container.child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(m.plain_font))
                        .text_color(rgb(theme.panel_text))
                        .child(state.label.clone()),
                )
                .child(
                    div()
                        .text_size(px(m.plain_font))
                        .text_color(rgb(theme.panel_text))
                        .child(state.trailing_label.clone()),
                ),
        );
    }
    container
}

#[allow(clippy::too_many_arguments)]
fn build_status_bar_box(
    theme: &HaikuTheme,
    width_px: f32,
    bar_h: f32,
    fill_col: u32,
    show_left_border: bool,
    show_right_border: bool,
    filled_w: f32,
    flex_shrink_zero_fill: bool,
) -> Div {
    let (has_fill, has_unfilled) = status_bar_fill_flags(filled_w, width_px);

    if theme.control_look == ControlLookStyle::Flat {
        let track_bg = if theme.is_dark() {
            tint_color(theme.panel_bg, 0.85)
        } else {
            theme.doc_bg
        };
        let mut bar_row = div().size_full().overflow_hidden().flex().flex_row();
        if has_fill {
            let mut fill = div().w(px(filled_w)).h_full().bg(rgb(fill_col));
            if flex_shrink_zero_fill {
                fill = fill.flex_shrink_0();
            }
            bar_row = bar_row.child(fill);
        }
        if has_unfilled {
            bar_row = bar_row.child(div().flex_1().h_full().bg(rgb(track_bg)));
        }
        return div()
            .w(px(width_px))
            .h(px(bar_h))
            .rounded(px(2.0))
            .border_1()
            .border_color(rgb(theme.control_border))
            .overflow_hidden()
            .child(bar_row);
    }

    if theme.control_look == ControlLookStyle::Be {
        let outer_tl = tint_color(theme.panel_bg, 1.35);
        let outer_br = tint_color(theme.panel_bg, 0.45);
        let fill_hi = tint_color(fill_col, 0.65);
        let fill_lo = tint_color(fill_col, 1.35);
        let mut bar_row = div()
            .size_full()
            .bg(rgb(theme.doc_bg))
            .overflow_hidden()
            .flex()
            .flex_row();
        if has_fill {
            let mut fill = div()
                .w(px(filled_w))
                .h_full()
                .bg(rgb(fill_col))
                .border_t_1()
                .border_l_1()
                .border_color(rgb(fill_hi))
                .child(
                    div()
                        .size_full()
                        .border_b_1()
                        .border_r_1()
                        .border_color(rgb(fill_lo)),
                );
            if flex_shrink_zero_fill {
                fill = fill.flex_shrink_0();
            }
            bar_row = bar_row.child(fill);
        }
        return div()
            .w(px(width_px))
            .h(px(bar_h))
            .border_t_1()
            .border_l_1()
            .border_color(rgb(outer_tl))
            .child(
                div()
                    .size_full()
                    .border_b_1()
                    .border_r_1()
                    .border_color(rgb(outer_br))
                    .child(bar_row),
            );
    }

    // Exact HaikuControlLook::DrawStatusBar border colors:
    let outer_tl = tint_color(theme.panel_bg, 1.005);
    let outer_br = tint_color(theme.panel_bg, 0.38);
    let track_tl = tint_color(theme.panel_bg, 1.30);
    let track_br = tint_color(theme.panel_bg, 1.20);
    let filled_tl_border = tint_color(fill_col, 1.20);
    let filled_br_border = tint_color(fill_col, 1.45);
    let track_top = tint_color(theme.panel_bg, 0.25);
    let track_bot = tint_color(theme.panel_bg, 0.06);
    let edge_shadow = tint_color(theme.panel_bg, 0.50);

    let inner_h = (bar_h - 4.0).max(8.0) as usize;
    let mut bar_row = div().size_full().overflow_hidden().flex().flex_row();

    if has_fill {
        let filled_colors = haiku_vertical_gradient(
            &[
                (tint_color(fill_col, 0.55), 0.0),
                (tint_color(fill_col, 0.68), 132.0),
                (tint_color(fill_col, 0.76), 136.0),
                (tint_color(fill_col, 0.90), 255.0),
            ],
            inner_h,
        );
        let filled_grad = div()
            .size_full()
            .relative()
            .child(haiku_gradient_layer(filled_colors));

        let mut bar_fill = div()
            .w(px(filled_w))
            .h_full()
            .border_b_1()
            .border_r_1()
            .border_color(rgb(filled_br_border))
            .child(
                div()
                    .size_full()
                    .border_t_1()
                    .border_l_1()
                    .border_color(rgb(filled_tl_border))
                    .child(filled_grad),
            );
        if flex_shrink_zero_fill {
            bar_fill = bar_fill.flex_shrink_0();
        }
        bar_row = bar_row.child(bar_fill);
    }

    if has_unfilled {
        let unfilled_colors = haiku_vertical_gradient(
            &[(track_top, 0.0), (track_bot, 255.0)],
            inner_h,
        );
        let unfilled_grad = div()
            .size_full()
            .relative()
            .child(haiku_gradient_layer(unfilled_colors));

        let unfilled = div()
            .flex_1()
            .h_full()
            .border_t_1()
            .border_color(rgb(track_tl))
            .child(
                div()
                    .size_full()
                    .border_r_1()
                    .border_b_1()
                    .border_color(rgb(track_br))
                    .child(if has_fill {
                        div()
                            .size_full()
                            .border_l_1()
                            .border_color(rgb(edge_shadow))
                            .child(unfilled_grad)
                    } else {
                        div()
                            .size_full()
                            .border_l_1()
                            .border_color(rgb(track_tl))
                            .child(unfilled_grad)
                    }),
            );
        bar_row = bar_row.child(unfilled);
    }

    let mut outer = div()
        .w(px(width_px))
        .h(px(bar_h))
        .border_t_1()
        .border_color(rgb(outer_tl));
    if show_left_border {
        outer = outer.border_l_1();
    }
    let mut inner_outer = div()
        .size_full()
        .border_b_1()
        .border_color(rgb(outer_br));
    if show_right_border {
        inner_outer = inner_outer.border_r_1();
    }
    outer.child(inner_outer.child(bar_row))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_bar_clamps_values_and_computes_fraction() {
        let mut bar = StatusBarState::new("Downloading package...", 200.0);
        assert_eq!(bar.fraction(), 0.0);

        bar.set_value(50.0);
        assert!((bar.fraction() - 0.25).abs() < 1e-5);

        bar.update(300.0);
        assert_eq!(bar.value, 200.0);
        assert_eq!(bar.fraction(), 1.0);

        bar.update(-500.0);
        assert_eq!(bar.value, 0.0);
        assert_eq!(bar.fraction(), 0.0);

        bar.set_value(100.0);
        bar.reset();
        assert_eq!(bar.value, 0.0);
    }

    #[test]
    fn zero_max_value_never_produces_nan() {
        let bar = StatusBarState::new("Idle", 0.0);
        assert_eq!(bar.fraction(), 0.0);
    }

    #[test]
    fn status_bar_handles_negative_max_trailing_label_and_renders_all_fill_levels() {
        let neg = StatusBarState::new("Bad", -50.0).with_trailing_label("0%");
        assert_eq!(neg.max_value, 0.0);
        assert_eq!(neg.fraction(), 0.0);
        assert_eq!(neg.trailing_label, "0%");

        let t = HaikuTheme::default();
        for val in [0.0, 0.1, 50.0, 100.0] {
            let mut sb = StatusBarState::new("Installing", 100.0).with_trailing_label("OK");
            sb.set_value(val);
            let _ = renku_status_bar(&t, &sb, 260.0, None);
            let _ = renku_status_bar(&t, &sb, 0.0, Some(0x22aa44));
        }
        let bare = StatusBarState::new("", 100.0);
        let _ = renku_status_bar(&t, &bare, 200.0, None);
    }

    #[test]
    fn status_bar_fill_flags_eliminate_stub_below_2px_and_preserve_track_until_full() {
        assert_eq!(status_bar_fill_flags(0.0, 200.0), (false, true));
        assert_eq!(status_bar_fill_flags(1.9, 200.0), (false, true));
        assert_eq!(status_bar_fill_flags(2.0, 200.0), (true, true));
        assert_eq!(status_bar_fill_flags(197.9, 200.0), (true, true));
        assert_eq!(status_bar_fill_flags(198.0, 200.0), (true, false));
        assert_eq!(sanitize_width_px(f32::NAN), 0.0);
        assert_eq!(sanitize_width_px(-20.0), 0.0);
        assert_eq!(sanitize_width_px(f32::INFINITY), 0.0);
        assert_eq!(sanitize_width_px(240.0), 240.0);
    }
}

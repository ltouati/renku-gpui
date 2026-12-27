// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BSplitView` and `HaikuControlLook::DrawSplitter`
//! (horizontal or vertical split pane with the classic 3px knurled dot handle).

use crate::theme::{HaikuTheme, tint_color};
use gpui::{Div, IntoElement, ParentElement, Styled, div, px, rgb};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplitViewState {
    pub orientation: Orientation,
    /// Fraction of primary pane (`0.05..=0.95`).
    pub ratio: f32,
    pub splitter_size: f32,
    pub pressed: bool,
}

const MAX_SPLITTER_DOTS: usize = 2048;

impl SplitViewState {
    pub fn new(orientation: Orientation, ratio: f32) -> Self {
        let clean_ratio = if ratio.is_finite() {
            ratio.clamp(0.05, 0.95)
        } else {
            0.5
        };
        Self {
            orientation,
            ratio: clean_ratio,
            splitter_size: 7.0,
            pressed: false,
        }
    }

    pub fn set_ratio(&mut self, ratio: f32) {
        if ratio.is_finite() {
            self.ratio = ratio.clamp(0.05, 0.95);
        }
    }

    pub fn adjust(&mut self, delta: f32) {
        if delta.is_finite() {
            self.set_ratio(self.ratio + delta);
        }
    }
}

/// Renders an authentic Haiku splitter handle matching `HaikuControlLook::DrawSplitter`:
/// `panel_bg` background (`B_DARKEN_1_TINT` when pressed), raised 1px bevel, and
/// centered repeating 3px dot-grip pattern (`shadow` / `light`).
pub fn renku_splitter(
    theme: &HaikuTheme,
    orientation: Orientation,
    length_px: f32,
    thickness_px: f32,
    pressed: bool,
) -> Div {
    let bg = if pressed {
        tint_color(theme.panel_bg, 1.074)
    } else {
        theme.panel_bg
    };
    let light = tint_color(bg, 0.60);
    let shadow = tint_color(bg, 1.21);
    let clean_len = if length_px.is_finite() && length_px > 0.0 {
        length_px.min((MAX_SPLITTER_DOTS as f32) * 3.0)
    } else {
        0.0
    };
    let dot_count = ((clean_len / 3.0).floor() as usize).min(MAX_SPLITTER_DOTS);

    match orientation {
        // Horizontal SplitView splits left|right -> vertical splitter bar
        Orientation::Horizontal => {
            let dots = div()
                .flex()
                .flex_col()
                .items_center()
                .justify_start()
                .children((0..dot_count).map(move |_| {
                    div()
                        .w(px(2.0))
                        .h(px(3.0))
                        .flex()
                        .flex_col()
                        .child(div().w(px(2.0)).h(px(1.0)).bg(rgb(bg)))
                        .child(
                            div()
                                .w(px(2.0))
                                .h(px(1.0))
                                .flex()
                                .flex_row()
                                .child(div().w(px(1.0)).h(px(1.0)).bg(rgb(shadow)))
                                .child(div().w(px(1.0)).h(px(1.0)).bg(rgb(bg))),
                        )
                        .child(
                            div()
                                .w(px(2.0))
                                .h(px(1.0))
                                .flex()
                                .flex_row()
                                .child(div().w(px(1.0)).h(px(1.0)).bg(rgb(bg)))
                                .child(div().w(px(1.0)).h(px(1.0)).bg(rgb(light))),
                        )
                }));
            div()
                .w(px(thickness_px))
                .h(px(length_px))
                .flex_shrink_0()
                .bg(rgb(bg))
                .flex()
                .flex_col()
                .items_center()
                .justify_start()
                .child(dots)
        }
        // Vertical SplitView splits top/bottom -> horizontal splitter bar
        Orientation::Vertical => {
            let dots = div()
                .flex()
                .flex_row()
                .items_center()
                .justify_start()
                .children((0..dot_count).map(move |_| {
                    div()
                        .w(px(3.0))
                        .h(px(2.0))
                        .flex()
                        .flex_row()
                        .child(div().w(px(1.0)).h(px(2.0)).bg(rgb(bg)))
                        .child(
                            div()
                                .w(px(1.0))
                                .h(px(2.0))
                                .flex()
                                .flex_col()
                                .child(div().w(px(1.0)).h(px(1.0)).bg(rgb(shadow)))
                                .child(div().w(px(1.0)).h(px(1.0)).bg(rgb(bg))),
                        )
                        .child(
                            div()
                                .w(px(1.0))
                                .h(px(2.0))
                                .flex()
                                .flex_col()
                                .child(div().w(px(1.0)).h(px(1.0)).bg(rgb(bg)))
                                .child(div().w(px(1.0)).h(px(1.0)).bg(rgb(light))),
                        )
                }));
            div()
                .w(px(length_px))
                .h(px(thickness_px))
                .flex_shrink_0()
                .bg(rgb(bg))
                .flex()
                .flex_row()
                .items_center()
                .justify_start()
                .child(dots)
        }
    }
}

/// Renders a two-pane `BSplitView` with an authentic Haiku splitter handle.
pub fn renku_split_view<A: IntoElement, B: IntoElement>(
    theme: &HaikuTheme,
    state: &SplitViewState,
    total_px: f32,
    cross_px: f32,
    first: A,
    second: B,
) -> Div {
    let usable = (total_px - state.splitter_size).max(0.0);
    let first_px = (usable * state.ratio).round();
    let splitter = renku_splitter(
        theme,
        state.orientation,
        cross_px,
        state.splitter_size,
        state.pressed,
    );

    match state.orientation {
        Orientation::Horizontal => div()
            .w(px(total_px))
            .h(px(cross_px))
            .flex()
            .flex_row()
            .child(div().w(px(first_px)).h_full().overflow_hidden().child(first))
            .child(splitter)
            .child(div().flex_1().h_full().overflow_hidden().child(second)),
        Orientation::Vertical => div()
            .w(px(cross_px))
            .h(px(total_px))
            .flex()
            .flex_col()
            .child(div().w_full().h(px(first_px)).overflow_hidden().child(first))
            .child(splitter)
            .child(div().w_full().flex_1().overflow_hidden().child(second)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_view_clamps_ratio_within_safe_bounds() {
        let mut s = SplitViewState::new(Orientation::Horizontal, 0.4);
        assert!((s.ratio - 0.4).abs() < 1e-5);

        s.adjust(10.0);
        assert!((s.ratio - 0.95).abs() < 1e-5);

        s.adjust(-10.0);
        assert!((s.ratio - 0.05).abs() < 1e-5);
    }

    #[test]
    fn split_view_and_splitter_build_for_both_orientations_and_pressed_states() {
        let t = HaikuTheme::default();
        for orientation in [Orientation::Horizontal, Orientation::Vertical] {
            let mut st = SplitViewState::new(orientation, 0.5);
            st.set_ratio(0.3);
            assert!((st.ratio - 0.3).abs() < 1e-5);
            let _ = renku_split_view(&t, &st, 400.0, 200.0, div(), div());
            st.pressed = true;
            let _ = renku_splitter(&t, orientation, 0.0, 7.0, true);
            let _ = renku_split_view(&t, &st, 4.0, 100.0, div(), div());
        }
    }
}

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BStatusBar` progress indicator matching
//! `HaikuControlLook::DrawStatusBar`.

use crate::theme::{HaikuTheme, tint_color};
use gpui::{Div, ParentElement, Styled, div, px, rgb};

/// Default Haiku `B_STATUS_BAR_COLOR` (`rgb(80, 150, 255)`).
pub const B_STATUS_BAR_COLOR: u32 = 0x5096ff;

#[derive(Debug, Clone, PartialEq)]
pub struct StatusBarState {
    pub value: f32,
    pub max_value: f32,
    pub label: String,
    pub trailing_label: String,
}

impl StatusBarState {
    pub fn new(label: impl Into<String>, max_value: f32) -> Self {
        Self {
            value: 0.0,
            max_value: max_value.max(0.0),
            label: label.into(),
            trailing_label: String::new(),
        }
    }

    pub fn with_trailing_label(mut self, trailing: impl Into<String>) -> Self {
        self.trailing_label = trailing.into();
        self
    }

    pub fn fraction(&self) -> f32 {
        if self.max_value <= 0.0 {
            return 0.0;
        }
        (self.value / self.max_value).clamp(0.0, 1.0)
    }

    pub fn set_value(&mut self, value: f32) {
        self.value = value.clamp(0.0, self.max_value);
    }

    pub fn update(&mut self, delta: f32) {
        self.set_value(self.value + delta);
    }

    pub fn reset(&mut self) {
        self.value = 0.0;
    }
}

/// Renders an authentic Haiku `BStatusBar` matching `HaikuControlLook::DrawStatusBar`.
pub fn renku_status_bar(
    theme: &HaikuTheme,
    state: &StatusBarState,
    width_px: f32,
    bar_color: Option<u32>,
) -> Div {
    let m = theme.metrics();
    let fill_col = bar_color.unwrap_or(B_STATUS_BAR_COLOR);
    let frac = state.fraction();
    let inner_w = (width_px - 2.0).max(0.0);
    let filled_w = (inner_w * frac).round();
    let bar_h = (m.plain_font + 4.0).clamp(14.0, 22.0);

    let outer_border = tint_color(theme.panel_bg, 1.30);
    let unfilled_bg = tint_color(theme.panel_bg, 0.25);
    let filled_border = tint_color(fill_col, 1.25);
    let filled_hi = tint_color(fill_col, 0.55);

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
                        .pb(px(2.0))
                        .text_size(px(m.plain_font))
                        .text_color(rgb(theme.panel_text))
                        .child(state.label.clone()),
                )
                .child(
                    div()
                        .pb(px(2.0))
                        .text_size(px(m.sub_font))
                        .text_color(rgb(tint_color(theme.panel_text, 0.65)))
                        .child(state.trailing_label.clone()),
                ),
        );
    }

    let mut bar = div()
        .w(px(width_px))
        .h(px(bar_h))
        .bg(rgb(unfilled_bg))
        .border_1()
        .border_color(rgb(outer_border))
        .rounded(px(2.0))
        .overflow_hidden()
        .flex()
        .flex_row();

    if filled_w >= 1.0 {
        bar = bar.child(
            div()
                .w(px(filled_w))
                .h_full()
                .bg(rgb(fill_col))
                .border_r_1()
                .border_color(rgb(filled_border))
                .child(
                    div()
                        .w_full()
                        .h(px(2.0))
                        .bg(rgb(filled_hi)),
                ),
        );
    }

    container.child(bar)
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
}

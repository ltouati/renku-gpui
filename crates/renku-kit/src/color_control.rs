// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BColorControl` (32-bit RGB ramp picker with live preview
//! swatch, R/G/B ramp bars with selectors, and numeric R/G/B fields).

use crate::frame::recessed_outer_frame;
use crate::theme::{ControlState, HaikuTheme};
use gpui::{Div, ParentElement, Styled, div, px, rgb};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorControlState {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl ColorControlState {
    pub fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn from_rgb_u32(color: u32) -> Self {
        Self {
            r: ((color >> 16) & 0xff) as u8,
            g: ((color >> 8) & 0xff) as u8,
            b: (color & 0xff) as u8,
        }
    }

    pub fn to_rgb_u32(&self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    pub fn set_channel(&mut self, channel: usize, value: u8) {
        match channel {
            0 => self.r = value,
            1 => self.g = value,
            2 => self.b = value,
            _ => {}
        }
    }
}

/// Renders an authentic Haiku 32-bit `BColorControl`: preview swatch on the
/// left, 3 horizontal R/G/B 32-step color ramps in the middle with indicator
/// rings, and R/G/B numeric value boxes on the right.
pub fn renku_color_control(
    theme: &HaikuTheme,
    state: &ColorControlState,
    ctrl_state: ControlState,
) -> Div {
    let m = theme.metrics();
    let frame_col = if ctrl_state.enabled { 0x818181 } else { 0xb7b7b7 };
    let swatch_col = state.to_rgb_u32();

    let swatch = div()
        .w(px(56.0))
        .h(px(64.0))
        .flex_shrink_0()
        .child(recessed_outer_frame(
            theme,
            ctrl_state.enabled,
            div()
                .size_full()
                .border_1()
                .border_color(rgb(frame_col))
                .bg(rgb(swatch_col)),
        ));

    let ramp_w = 192.0f32;
    let steps = 32usize;
    let make_ramp = |channel: usize, val: u8, label: &str| {
        let marker_x = ((val as f32 / 255.0) * (ramp_w - 6.0)).round();
        let bars = div()
            .size_full()
            .flex()
            .flex_row()
            .children((0..steps).map(move |i| {
                let c = ((i * 255) / (steps - 1)) as u32;
                let col = match channel {
                    0 => c << 16,
                    1 => c << 8,
                    _ => c,
                };
                div().flex_1().h_full().bg(rgb(col))
            }));

        let ramp = div()
            .w(px(ramp_w))
            .h(px(16.0))
            .relative()
            .border_1()
            .border_color(rgb(frame_col))
            .child(bars)
            .child(
                div()
                    .absolute()
                    .top(px(2.0))
                    .left(px(marker_x))
                    .w(px(6.0))
                    .h(px(10.0))
                    .border_1()
                    .border_color(rgb(0xffffff))
                    .bg(rgb(0x000000)),
            );

        let val_box = div()
            .w(px(46.0))
            .h(px(20.0))
            .px(px(4.0))
            .bg(rgb(if ctrl_state.enabled { theme.doc_bg } else { 0xe9e9e9 }))
            .border_1()
            .border_color(rgb(frame_col))
            .flex()
            .items_center()
            .justify_end()
            .text_size(px(m.sub_font))
            .text_color(rgb(if ctrl_state.enabled {
                theme.doc_text
            } else {
                0x707070
            }))
            .child(format!("{val}"));

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(ramp)
            .child(
                div()
                    .w(px(14.0))
                    .text_size(px(m.sub_font))
                    .text_color(rgb(theme.panel_text))
                    .child(label.to_string()),
            )
            .child(val_box)
    };

    let ramps = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(make_ramp(0, state.r, "R:"))
        .child(make_ramp(1, state.g, "G:"))
        .child(make_ramp(2, state.b, "B:"));

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .child(swatch)
        .child(ramps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_control_round_trips_rgb_u32() {
        let mut c = ColorControlState::from_rgb_u32(0x3296ff);
        assert_eq!((c.r, c.g, c.b), (0x32, 0x96, 0xff));
        c.set_channel(0, 0x10);
        assert_eq!(c.to_rgb_u32(), 0x1096ff);
    }

    #[test]
    fn color_control_updates_all_channels_ignores_oob_and_renders() {
        let mut c = ColorControlState::new(0, 0, 0);
        c.set_channel(0, 10);
        c.set_channel(1, 20);
        c.set_channel(2, 30);
        c.set_channel(99, 255); // OOB ignored
        assert_eq!((c.r, c.g, c.b), (10, 20, 30));
        assert_eq!(c.to_rgb_u32(), 0x0a141e);

        let t = HaikuTheme::default();
        let _ = renku_color_control(&t, &c, ControlState::NORMAL);
        let _ = renku_color_control(&t, &c, ControlState::DISABLED);
    }
}

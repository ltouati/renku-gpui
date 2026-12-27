// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BChannelSlider` (multi-channel audio/mixer slider with
//! recessed vertical or horizontal channel grooves and beveled thumbs).

use crate::split_view::Orientation;
use crate::theme::{ControlState, HaikuTheme, tint_color};
use gpui::{Div, ParentElement, Styled, div, px, rgb};

/// Base multi-channel control contract mirroring Haiku's `BChannelControl` (`ChannelControl.h`).
pub trait ChannelControl {
    fn count_channels(&self) -> usize;
    fn channel_value(&self, channel: usize) -> Option<f32>;
    fn set_channel_value(&mut self, channel: usize, value: f32);
    fn limits(&self) -> (f32, f32);
    fn set_limits(&mut self, min: f32, max: f32);
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChannelSliderState {
    pub channels: Vec<f32>,
    pub orientation: Orientation,
    pub min_limit: f32,
    pub max_limit: f32,
}

impl ChannelSliderState {
    pub fn new(channels: Vec<f32>, orientation: Orientation) -> Self {
        Self {
            channels: channels
                .into_iter()
                .map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 })
                .collect(),
            orientation,
            min_limit: 0.0,
            max_limit: 1.0,
        }
    }

    pub fn set_channel(&mut self, idx: usize, value: f32) {
        self.set_channel_value(idx, value);
    }

    fn sanitized_limits(&self) -> (f32, f32) {
        let lo = if self.min_limit.is_finite() {
            self.min_limit
        } else {
            0.0
        };
        let hi = if self.max_limit.is_finite() {
            self.max_limit
        } else {
            lo
        };
        if lo <= hi { (lo, hi) } else { (hi, lo) }
    }

    /// Returns channel value normalized to `0.0..=1.0` relative to `[min_limit, max_limit]`.
    pub fn normalized_value(&self, idx: usize) -> f32 {
        let Some(val) = self.channels.get(idx).copied() else {
            return 0.0;
        };
        if !val.is_finite() {
            return 0.0;
        }
        let (lo, hi) = self.sanitized_limits();
        let span = hi - lo;
        if span <= 0.0 || !span.is_finite() {
            return 0.0;
        }
        ((val - lo) / span).clamp(0.0, 1.0)
    }
}

impl ChannelControl for ChannelSliderState {
    fn count_channels(&self) -> usize {
        self.channels.len()
    }

    fn channel_value(&self, channel: usize) -> Option<f32> {
        self.channels.get(channel).copied()
    }

    fn set_channel_value(&mut self, channel: usize, value: f32) {
        let (lo, hi) = self.sanitized_limits();
        self.min_limit = lo;
        self.max_limit = hi;
        if let Some(slot) = self.channels.get_mut(channel)
            && value.is_finite()
        {
            *slot = value.clamp(lo, hi);
        }
    }

    fn limits(&self) -> (f32, f32) {
        (self.min_limit, self.max_limit)
    }

    fn set_limits(&mut self, min: f32, max: f32) {
        let clean_min = if min.is_finite() { min } else { 0.0 };
        let clean_max = if max.is_finite() { max } else { clean_min };
        let (lo, hi) = if clean_min <= clean_max {
            (clean_min, clean_max)
        } else {
            (clean_max, clean_min)
        };
        self.min_limit = lo;
        self.max_limit = hi;
        for ch in &mut self.channels {
            *ch = if ch.is_finite() { ch.clamp(lo, hi) } else { lo };
        }
    }
}

/// Renders an authentic Haiku `BChannelSlider` (multi-channel recessed grooves
/// with blue fill bar and classic beveled thumbs).
pub fn renku_channel_slider(
    theme: &HaikuTheme,
    state: &ChannelSliderState,
    length_px: f32,
    ctrl_state: ControlState,
) -> Div {
    let length_px = if length_px.is_finite() {
        length_px.clamp(16.0, 4096.0)
    } else {
        16.0
    };
    let groove_border = if ctrl_state.enabled { 0x6e6e6e } else { 0xa4a4a4 };
    let groove_bg = if ctrl_state.enabled { 0xb6b6b6 } else { 0xd0d0d0 };
    let fill_col = if ctrl_state.enabled {
        theme.control_highlight
    } else {
        tint_color(theme.panel_bg, 1.15)
    };
    let thumb_border = if ctrl_state.enabled { 0x585858 } else { 0xa4a4a4 };
    let thumb_bg = theme.control_bg;

    match state.orientation {
        Orientation::Vertical => {
            let mut row = div().flex().flex_row().items_center().gap(px(8.0));
            for idx in 0..state.channels.len() {
                let frac = state.normalized_value(idx);
                let fill_h = ((length_px - 10.0) * frac).round().max(0.0);
                let thumb_y = (length_px - 10.0 - fill_h).max(0.0);
                row = row.child(
                    div()
                        .w(px(16.0))
                        .h(px(length_px))
                        .relative()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .w(px(6.0))
                                .h_full()
                                .bg(rgb(groove_bg))
                                .border_1()
                                .border_color(rgb(groove_border))
                                .flex()
                                .flex_col()
                                .justify_end()
                                .child(div().w_full().h(px(fill_h)).bg(rgb(fill_col))),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(thumb_y))
                                .left(px(0.0))
                                .w(px(16.0))
                                .h(px(10.0))
                                .bg(rgb(thumb_bg))
                                .border_1()
                                .border_color(rgb(thumb_border)),
                        ),
                );
            }
            row
        }
        Orientation::Horizontal => {
            let mut col = div().flex().flex_col().gap(px(6.0));
            for idx in 0..state.channels.len() {
                let frac = state.normalized_value(idx);
                let fill_w = ((length_px - 10.0) * frac).round().max(0.0);
                col = col.child(
                    div()
                        .w(px(length_px))
                        .h(px(16.0))
                        .relative()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .w_full()
                                .h(px(6.0))
                                .bg(rgb(groove_bg))
                                .border_1()
                                .border_color(rgb(groove_border))
                                .child(div().w(px(fill_w)).h_full().bg(rgb(fill_col))),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(fill_w))
                                .top(px(0.0))
                                .w(px(10.0))
                                .h(px(16.0))
                                .bg(rgb(thumb_bg))
                                .border_1()
                                .border_color(rgb(thumb_border)),
                        ),
                );
            }
            col
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_slider_clamps_channel_values() {
        let mut cs = ChannelSliderState::new(vec![0.5, 1.5, -0.2], Orientation::Vertical);
        assert_eq!(cs.channels, vec![0.5, 1.0, 0.0]);
        cs.set_channel(0, 0.75);
        assert!((cs.channels[0] - 0.75).abs() < 1e-5);

        cs.set_limits(10.0, 110.0);
        cs.set_channel_value(0, 60.0);
        assert!((cs.normalized_value(0) - 0.5).abs() < 1e-5);
        cs.set_limits(5.0, 5.0);
        assert_eq!(cs.normalized_value(0), 0.0);
    }

    #[test]
    fn channel_control_trait_inverted_limits_oob_and_rendering() {
        let mut cs = ChannelSliderState::new(vec![0.2, 0.8], Orientation::Horizontal);
        assert_eq!(cs.count_channels(), 2);
        assert_eq!(cs.channel_value(99), None);
        assert_eq!(cs.normalized_value(99), 0.0);
        cs.set_channel_value(99, 0.5); // OOB no-op

        // Inverted limits normalize to (lo, hi) and clamp channels into range
        cs.set_limits(100.0, 20.0);
        assert_eq!(cs.limits(), (20.0, 100.0));
        assert_eq!(cs.channel_value(0), Some(20.0));
        assert_eq!(cs.normalized_value(0), 0.0);

        // Directly mutated inverted public limits never panic in set_channel_value
        cs.min_limit = 80.0;
        cs.max_limit = 10.0;
        cs.set_channel_value(0, 45.0);
        assert_eq!(cs.limits(), (10.0, 80.0));
        assert_eq!(cs.channel_value(0), Some(45.0));

        let t = HaikuTheme::default();
        for orientation in [Orientation::Horizontal, Orientation::Vertical] {
            cs.orientation = orientation;
            let _ = renku_channel_slider(&t, &cs, 120.0, ControlState::NORMAL);
            let _ = renku_channel_slider(&t, &cs, f32::NAN, ControlState::DISABLED);
        }
    }
}

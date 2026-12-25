// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! DRY `HaikuControlLook` framing primitives (`_DrawOuterResessedFrame` and
//! 2-tone 1px bevel frames) shared across all `renku-kit` controls.

use crate::theme::{HaikuTheme, tint_color};
use gpui::{Div, IntoElement, ParentElement, Styled, div, rgb};

/// Exact top-left and bottom-right colors for `HaikuControlLook::_DrawOuterResessedFrame`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameColors {
    pub top_left: u32,
    pub bottom_right: u32,
}

impl FrameColors {
    pub const fn new(top_left: u32, bottom_right: u32) -> Self {
        Self {
            top_left,
            bottom_right,
        }
    }

    pub const fn uniform(color: u32) -> Self {
        Self {
            top_left: color,
            bottom_right: color,
        }
    }

    /// Computes exact `HaikuControlLook::_DrawOuterResessedFrame` colors
    /// (`tint(panel_bg, 1.074)` TL / `tint(panel_bg, 0.62)` BR when enabled,
    /// flat `panel_bg` when disabled).
    pub fn outer_recessed(theme: &HaikuTheme, enabled: bool) -> Self {
        if enabled {
            Self::new(
                tint_color(theme.panel_bg, 1.074),
                tint_color(theme.panel_bg, 0.60),
            )
        } else {
            Self::uniform(theme.panel_bg)
        }
    }
}

/// Wraps `inner` in a 1px 2-tone bevel frame (`top_left` on top & left edges,
/// `bottom_right` on bottom & right edges).
pub fn bevel_frame<C: IntoElement>(colors: FrameColors, inner: C) -> Div {
    div()
        .size_full()
        .border_t_1()
        .border_l_1()
        .border_color(rgb(colors.top_left))
        .child(
            div()
                .size_full()
                .border_b_1()
                .border_r_1()
                .border_color(rgb(colors.bottom_right))
                .child(inner),
        )
}

/// Wraps `inner` in `HaikuControlLook::_DrawOuterResessedFrame`.
pub fn recessed_outer_frame<C: IntoElement>(theme: &HaikuTheme, enabled: bool, inner: C) -> Div {
    bevel_frame(FrameColors::outer_recessed(theme, enabled), inner)
}

/// Exact port of Haiku `Painter::_MakeGradient` (`Painter.cpp:2254`) for
/// vertical `BGradientLinear` fills. Stop offsets are in `0.0..=255.0`.
pub fn haiku_vertical_gradient(stops: &[(u32, f32)], count: usize) -> Vec<u32> {
    if count == 0 || stops.is_empty() {
        return Vec::new();
    }
    let mut colors = vec![stops[0].0; count];
    let n = count as i32;
    let mut index = ((count as f32) * stops[0].1 / 255.0 + 0.5).floor() as i32;
    if index > n {
        index = n;
    }
    if index > 0 {
        for c in colors.iter_mut().take(index as usize) {
            *c = stops[0].0;
        }
    }
    let mut from_col = stops[0].0;
    for &(to_col, to_off) in stops.iter().skip(1) {
        let mut offset = (((count - 1) as f32) * to_off / 255.0 + 0.5).floor() as i32;
        if offset > n - 1 {
            offset = n - 1;
        }
        let dist = offset - index;
        if dist >= 0 {
            let start = index.max(0);
            let stop = offset.min(n - 1);
            let fr = ((from_col >> 16) & 0xff) as f32;
            let fg = ((from_col >> 8) & 0xff) as f32;
            let fb = (from_col & 0xff) as f32;
            let tr = ((to_col >> 16) & 0xff) as f32;
            let tg = ((to_col >> 8) & 0xff) as f32;
            let tb = (to_col & 0xff) as f32;
            for i in start..=stop {
                let f = (offset - i) as f32 / (dist + 1) as f32;
                let t = 1.0 - f;
                let r = (fr * f + tr * t + 0.5).floor().clamp(0.0, 255.0) as u32;
                let g = (fg * f + tg * t + 0.5).floor().clamp(0.0, 255.0) as u32;
                let b = (fb * f + tb * t + 0.5).floor().clamp(0.0, 255.0) as u32;
                colors[i as usize] = (r << 16) | (g << 8) | b;
            }
        }
        index = offset + 1;
        from_col = to_col;
    }
    colors
}

/// Renders an exact 1px-per-row vertical gradient layer from `haiku_vertical_gradient`.
pub fn haiku_gradient_layer(colors: Vec<u32>) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .children(colors.into_iter().map(|c| div().w_full().flex_1().bg(rgb(c))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outer_recessed_colors_match_haiku_control_look_enabled_and_disabled() {
        let theme = HaikuTheme::default();
        let enabled = FrameColors::outer_recessed(&theme, true);
        assert_eq!(enabled.top_left, 0xc8c8c8);
        assert_eq!(enabled.bottom_right, 0xe7e7e7);

        let disabled = FrameColors::outer_recessed(&theme, false);
        assert_eq!(disabled.top_left, theme.panel_bg);
        assert_eq!(disabled.bottom_right, theme.panel_bg);
    }

    #[test]
    fn vertical_gradient_matches_haiku_painter_make_gradient() {
        // menubar_normal: 26 rows from tint(216, 0.69)=228 to tint(216, 1.03)=209
        let g = haiku_vertical_gradient(&[(0xe4e4e4, 0.0), (0xd1d1d1, 255.0)], 26);
        assert_eq!(g.len(), 26);
        assert_eq!(g[0], 0xe3e3e3); // 227 (exact Painter.cpp f = 25/26)
        assert_eq!(g[25], 0xd1d1d1); // 209
    }
}

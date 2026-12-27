// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! DRY `HaikuControlLook` framing primitives (`_DrawOuterResessedFrame` and
//! 2-tone 1px bevel frames) shared across all `renku-kit` controls.

use crate::theme::{HaikuTheme, tint_color};
use gpui::{Div, IntoElement, ParentElement, Styled, div, rgb};
use std::simd::prelude::*;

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

#[inline]
fn sanitize_stop_offset(off: f32) -> f32 {
    if off.is_nan() {
        0.0
    } else {
        off.clamp(0.0, 255.0)
    }
}

/// Maximum vertical gradient strip count (prevents OOM from huge callers).
const MAX_GRADIENT_STEPS: usize = 8192;

/// Exact port of Haiku `Painter::_MakeGradient` (`Painter.cpp:2254`) for
/// vertical `BGradientLinear` fills, vectorized 4 rows at a time via `f32x4`
/// SIMD. Stop offsets are in `0.0..=255.0`.
pub fn haiku_vertical_gradient(stops: &[(u32, f32)], count: usize) -> Vec<u32> {
    if count == 0 || stops.is_empty() {
        return Vec::new();
    }
    let count = count.min(MAX_GRADIENT_STEPS);
    let mut colors = vec![stops[0].0; count];
    let n = count as i32;
    let first_off = sanitize_stop_offset(stops[0].1);
    let mut index = (((count as f32) * first_off / 255.0 + 0.5).floor() as i32).clamp(0, n);
    if index > 0 {
        for c in colors.iter_mut().take(index as usize) {
            *c = stops[0].0;
        }
    }
    let zero = f32x4::splat(0.0);
    let max255 = f32x4::splat(255.0);
    let half = f32x4::splat(0.5);
    let one = f32x4::splat(1.0);
    let lane_step = f32x4::from_array([0.0, 1.0, 2.0, 3.0]);

    let mut from_col = stops[0].0;
    for &(to_col, raw_to_off) in stops.iter().skip(1) {
        let to_off = sanitize_stop_offset(raw_to_off);
        let offset =
            ((((count - 1) as f32) * to_off / 255.0 + 0.5).floor() as i32).clamp(0, n - 1);
        let dist = offset - index;
        if dist >= 0 {
            let start = index.max(0);
            let stop = offset.min(n - 1);
            let inv_denom = f32x4::splat((dist + 1) as f32);
            let off_v = f32x4::splat(offset as f32);
            let fr = f32x4::splat(((from_col >> 16) & 0xff) as f32);
            let fg = f32x4::splat(((from_col >> 8) & 0xff) as f32);
            let fb = f32x4::splat((from_col & 0xff) as f32);
            let tr = f32x4::splat(((to_col >> 16) & 0xff) as f32);
            let tg = f32x4::splat(((to_col >> 8) & 0xff) as f32);
            let tb = f32x4::splat((to_col & 0xff) as f32);

            let mut i = start;
            while i + 3 <= stop {
                let iv = f32x4::splat(i as f32) + lane_step;
                let f = (off_v - iv) / inv_denom;
                let t = one - f;
                // Values >= 0 clamped to [0, 255]: cast::<u32>() matches floor() identically.
                let rv: [u32; 4] = (fr * f + tr * t + half).simd_clamp(zero, max255).cast::<u32>().to_array();
                let gv: [u32; 4] = (fg * f + tg * t + half).simd_clamp(zero, max255).cast::<u32>().to_array();
                let bv: [u32; 4] = (fb * f + tb * t + half).simd_clamp(zero, max255).cast::<u32>().to_array();
                let base = i as usize;
                for k in 0..4 {
                    colors[base + k] = (rv[k] << 16) | (gv[k] << 8) | bv[k];
                }
                i += 4;
            }
            let fr_s = ((from_col >> 16) & 0xff) as f32;
            let fg_s = ((from_col >> 8) & 0xff) as f32;
            let fb_s = (from_col & 0xff) as f32;
            let tr_s = ((to_col >> 16) & 0xff) as f32;
            let tg_s = ((to_col >> 8) & 0xff) as f32;
            let tb_s = (to_col & 0xff) as f32;
            while i <= stop {
                let f = (offset - i) as f32 / (dist + 1) as f32;
                let t = 1.0 - f;
                let r = (fr_s * f + tr_s * t + 0.5).floor().clamp(0.0, 255.0) as u32;
                let g = (fg_s * f + tg_s * t + 0.5).floor().clamp(0.0, 255.0) as u32;
                let b = (fb_s * f + tb_s * t + 0.5).floor().clamp(0.0, 255.0) as u32;
                colors[i as usize] = (r << 16) | (g << 8) | b;
                i += 1;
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

    #[test]
    fn simd_vertical_gradient_is_bit_exact_with_scalar_across_lengths_and_stops() {
        let scalar_grad = |stops: &[(u32, f32)], count: usize| -> Vec<u32> {
            if count == 0 || stops.is_empty() {
                return Vec::new();
            }
            let mut colors = vec![stops[0].0; count];
            let n = count as i32;
            let mut index = ((count as f32) * stops[0].1 / 255.0 + 0.5).floor() as i32;
            if index > n {
                index = n;
            }
            for c in colors.iter_mut().take(index.max(0) as usize) {
                *c = stops[0].0;
            }
            let mut from_col = stops[0].0;
            for &(to_col, to_off) in stops.iter().skip(1) {
                let offset = ((((count - 1) as f32) * to_off / 255.0 + 0.5).floor() as i32).min(n - 1);
                let dist = offset - index;
                if dist >= 0 {
                    let fr = ((from_col >> 16) & 0xff) as f32;
                    let fg = ((from_col >> 8) & 0xff) as f32;
                    let fb = (from_col & 0xff) as f32;
                    let tr = ((to_col >> 16) & 0xff) as f32;
                    let tg = ((to_col >> 8) & 0xff) as f32;
                    let tb = (to_col & 0xff) as f32;
                    for i in index.max(0)..=offset.min(n - 1) {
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
        };

        let glossy = [
            (0xf6f6f6, 0.0),
            (0xefefef, 132.0),
            (0xeaeaea, 136.0),
            (0xe4e4e4, 255.0),
        ];
        for count in [1, 2, 3, 4, 5, 7, 11, 26, 40] {
            assert_eq!(
                haiku_vertical_gradient(&glossy, count),
                scalar_grad(&glossy, count),
                "mismatch at count={count}"
            );
        }
    }

    #[test]
    fn vertical_gradient_handles_empty_single_leading_offset_and_clamped_stops() {
        assert!(haiku_vertical_gradient(&[], 10).is_empty());
        assert!(haiku_vertical_gradient(&[(0xffffff, 0.0)], 0).is_empty());

        let single_row = haiku_vertical_gradient(&[(0x112233, 0.0), (0x445566, 255.0)], 1);
        assert_eq!(single_row.len(), 1);

        let single_stop = haiku_vertical_gradient(&[(0xabcdef, 0.0)], 5);
        assert_eq!(single_stop, vec![0xabcdef; 5]);

        // Non-zero leading stop fills preceding rows with stops[0]
        let leading = haiku_vertical_gradient(&[(0xff0000, 128.0), (0x0000ff, 255.0)], 10);
        assert_eq!(leading.len(), 10);
        assert_eq!(leading[0], 0xff0000);
        assert_eq!(leading[9], 0x0000ff);

        // Out-of-range offsets (>255 or negative) never panic
        let clamped = haiku_vertical_gradient(&[(0x000000, -50.0), (0xffffff, 500.0)], 8);
        assert_eq!(clamped.len(), 8);
    }

    #[test]
    fn vertical_gradient_is_monotonic_ascending_and_descending() {
        let asc = haiku_vertical_gradient(&[(0x101010, 0.0), (0xf0f0f0, 255.0)], 16);
        for pair in asc.windows(2) {
            assert!((pair[0] & 0xff) <= (pair[1] & 0xff));
        }
        let desc = haiku_vertical_gradient(&[(0xf0f0f0, 0.0), (0x101010, 255.0)], 16);
        for pair in desc.windows(2) {
            assert!((pair[0] & 0xff) >= (pair[1] & 0xff));
        }
    }

    #[test]
    fn frame_helpers_build_for_light_and_dark_themes() {
        let dark = HaikuTheme {
            panel_bg: 0x2a2a2a,
            ..Default::default()
        };
        let fc = FrameColors::outer_recessed(&dark, true);
        assert_ne!(fc.top_left, fc.bottom_right);
        assert_eq!(FrameColors::uniform(0x123456), FrameColors::new(0x123456, 0x123456));
        let _ = bevel_frame(fc, div());
        let _ = recessed_outer_frame(&dark, true, div());
        let _ = haiku_gradient_layer(vec![0x111111, 0x222222]);
    }

    #[test]
    fn vertical_gradient_handles_nan_and_infinite_offsets_without_overflow() {
        let g = haiku_vertical_gradient(
            &[(0x000000, f32::NEG_INFINITY), (0xffffff, f32::INFINITY)],
            12,
        );
        assert_eq!(g.len(), 12);
        let g_nan = haiku_vertical_gradient(&[(0x112233, f32::NAN), (0x445566, f32::NAN)], 8);
        assert_eq!(g_nan.len(), 8);
    }
}

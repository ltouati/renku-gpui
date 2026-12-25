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
                tint_color(theme.panel_bg, 0.62),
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
}

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BDragger` replicant drag-handle widget (`Dragger.h`):
//! the classic 8×8 Haiku replicant corner grip square.

use crate::theme::{HaikuTheme, tint_color};
use gpui::{Div, ParentElement, Styled, div, px, rgb};

/// Renders the classic Haiku `BDragger` replicant handle (`8×8` beveled square
/// with inner dot grip).
pub fn renku_dragger(theme: &HaikuTheme, active: bool) -> Div {
    let border = tint_color(theme.panel_bg, 1.38);
    let hi = tint_color(theme.panel_bg, 0.50);
    let fill = if active {
        theme.control_highlight
    } else {
        theme.control_bg
    };
    let dot = if active { 0xffffff } else { tint_color(theme.panel_bg, 1.45) };

    div()
        .w(px(8.0))
        .h(px(8.0))
        .flex_shrink_0()
        .bg(rgb(fill))
        .border_1()
        .border_color(rgb(border))
        .child(
            div()
                .size_full()
                .border_t_1()
                .border_l_1()
                .border_color(rgb(hi))
                .flex()
                .items_center()
                .justify_center()
                .child(div().w(px(2.0)).h(px(2.0)).bg(rgb(dot))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragger_builds_for_normal_and_active_states() {
        let t = HaikuTheme::default();
        let _normal = renku_dragger(&t, false);
        let _active = renku_dragger(&t, true);
    }
}

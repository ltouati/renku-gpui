// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BScrollView` matching `HaikuControlLook::DrawScrollViewFrame`
//! with `B_NO_BORDER`, `B_PLAIN_BORDER`, and `B_FANCY_BORDER`, optional
//! horizontal/vertical `BScrollBar`s, and the bottom-right scroll corner.

use crate::frame::recessed_outer_frame;
use crate::scrollbar::{ScrollBarState, renku_horizontal_scrollbar, renku_vertical_scrollbar};
use crate::theme::{B_DARKEN_2_TINT, ControlState, HaikuTheme, tint_color};
use gpui::{Div, IntoElement, ParentElement, Styled, div, px, rgb};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderStyle {
    /// `B_NO_BORDER`
    NoBorder,
    /// `B_PLAIN_BORDER` (1px dark border)
    Plain,
    /// `B_FANCY_BORDER` (1px outer recessed frame + 1px dark/focus border)
    Fancy,
}

/// Renders an authentic Haiku `BScrollView` container around `content` with
/// optional vertical and horizontal `BScrollBar`s.
pub fn renku_scroll_view<C: IntoElement>(
    theme: &HaikuTheme,
    border_style: BorderStyle,
    state: ControlState,
    v_scroll: Option<(&ScrollBarState, f32)>,
    h_scroll: Option<(&ScrollBarState, f32)>,
    content: C,
) -> Div {
    let m = theme.metrics();
    let breadth = m.scrollbar_breadth;
    let frame_col = if state.focused && state.enabled {
        theme.navigation_base
    } else {
        tint_color(theme.panel_bg, B_DARKEN_2_TINT)
    };

    let has_v = v_scroll.is_some();

    let mut top_row = div()
        .w_full()
        .flex_1()
        .flex()
        .flex_row()
        .overflow_hidden()
        .child(div().flex_1().h_full().overflow_hidden().child(content));

    if let Some((vs, vh)) = v_scroll {
        top_row = top_row.child(renku_vertical_scrollbar(
            theme,
            vs,
            vh,
            |_, _, _| {},
            |_, _, _| {},
            |_, _, _| {},
        ));
    }

    let mut body = div().size_full().flex().flex_col().child(top_row);

    if let Some((hs, hw)) = h_scroll {
        let mut bottom_row = div()
            .w_full()
            .h(px(breadth))
            .flex()
            .flex_row()
            .child(renku_horizontal_scrollbar(
                theme,
                hs,
                hw,
                |_, _, _| {},
                |_, _, _| {},
                |_, _, _| {},
            ));
        if has_v {
            bottom_row = bottom_row.child(
                div()
                    .w(px(breadth))
                    .h(px(breadth))
                    .flex_shrink_0()
                    .bg(rgb(theme.panel_bg)),
            );
        }
        body = body.child(bottom_row);
    }

    match border_style {
        BorderStyle::NoBorder => body,
        BorderStyle::Plain => div()
            .size_full()
            .border_1()
            .border_color(rgb(frame_col))
            .child(body),
        BorderStyle::Fancy => {
            let framed = div()
                .size_full()
                .border_1()
                .border_color(rgb(frame_col))
                .child(body);
            recessed_outer_frame(theme, state.enabled, framed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn border_style_variants_are_distinct() {
        assert_ne!(BorderStyle::NoBorder, BorderStyle::Plain);
        assert_ne!(BorderStyle::Plain, BorderStyle::Fancy);
    }

    #[test]
    fn scroll_view_builds_with_all_border_styles_and_scrollbar_combinations() {
        let t = HaikuTheme::default();
        let vs = ScrollBarState::with_bounds(40, 10);
        let hs = ScrollBarState::with_bounds(80, 20);
        for style in [BorderStyle::NoBorder, BorderStyle::Plain, BorderStyle::Fancy] {
            for state in [
                ControlState::NORMAL,
                ControlState::FOCUSED,
                ControlState::DISABLED,
            ] {
                let _ = renku_scroll_view(&t, style, state, None, None, div());
                let _ = renku_scroll_view(&t, style, state, Some((&vs, 160.0)), None, div());
                let _ = renku_scroll_view(&t, style, state, None, Some((&hs, 220.0)), div());
                let _ = renku_scroll_view(
                    &t,
                    style,
                    state,
                    Some((&vs, 160.0)),
                    Some((&hs, 220.0)),
                    div(),
                );
            }
        }
    }
}

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic `BScrollBar` state & widget mirroring `src/kits/interface/ScrollBar.cpp`
//! and `HaikuControlLook::DrawScrollBar*`:
//! - Proportional thumb with `min_knob_size * (plain_font / 12.0)`
//! - Double-arrow / single-arrow mode from `get_scroll_bar_info()`
//! - Interactive thumb drag (`begin_drag` / `drag_to` / `end_drag`)
//! - Clickable track page-up/page-down & arrow buttons

use crate::controls::{ArrowDirection, renku_arrow};
use crate::theme::{
    B_DARKEN_3_TINT, B_LIGHTEN_2_TINT, ControlLookStyle, HaikuTheme, tint_color,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    Div, InteractiveElement, MouseButton, MouseDownEvent, ParentElement, Styled, Window, div, px,
    rgb,
};

/// Renders the optional Haiku `scroll_bar_info::knob` grip ornament
/// (`0 = None`, `1 = Dots`, `2 = Lines`) centered inside a scrollbar thumb.
fn scrollbar_knob_grip(knob_style: u32, vertical: bool, thumb_bg: u32) -> Option<Div> {
    if knob_style == 0 {
        return None;
    }
    let grip_dark = tint_color(thumb_bg, 1.32);
    let grip_light = tint_color(thumb_bg, 0.72);
    if knob_style == 1 {
        // Classic Haiku/BeOS square dot at thumb center
        return Some(
            div()
                .w(px(4.0))
                .h(px(4.0))
                .bg(rgb(grip_dark))
                .border_b_1()
                .border_r_1()
                .border_color(rgb(grip_light)),
        );
    }
    // Style 2: 3 parallel grip lines
    let mut group = if vertical {
        div().flex().flex_col().items_center().gap(px(2.0))
    } else {
        div().flex().flex_row().items_center().gap(px(2.0))
    };
    for _ in 0..3 {
        let bar = if vertical {
            div().w(px(6.0)).h(px(1.0)).bg(rgb(grip_dark))
        } else {
            div().w(px(1.0)).h(px(6.0)).bg(rgb(grip_dark))
        };
        group = group.child(bar);
    }
    Some(group)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScrollBarState {
    pub offset: usize,
    pub total_items: usize,
    pub visible_items: usize,
    drag_anchor_y: Option<f32>,
    drag_anchor_offset: usize,
}

impl ScrollBarState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_bounds(total_items: usize, visible_items: usize) -> Self {
        let mut s = Self::default();
        s.update_bounds(total_items, visible_items);
        s
    }

    pub fn update_bounds(&mut self, total_items: usize, visible_items: usize) {
        self.total_items = total_items;
        self.visible_items = visible_items.max(1);
        self.clamp();
    }

    pub fn max_offset(&self) -> usize {
        self.total_items.saturating_sub(self.visible_items)
    }

    pub fn is_scrollable(&self) -> bool {
        self.total_items > self.visible_items
    }

    pub fn clamp(&mut self) {
        let max = self.max_offset();
        if self.offset > max {
            self.offset = max;
        }
    }

    pub fn scroll_by(&mut self, delta: isize) {
        let max = self.max_offset();
        self.offset = self.offset.saturating_add_signed(delta).min(max);
    }

    pub fn ensure_visible(&mut self, index: usize) {
        if index < self.offset {
            self.offset = index;
        } else if self.visible_items > 0
            && index >= self.offset.saturating_add(self.visible_items)
        {
            self.offset = index.saturating_add(1).saturating_sub(self.visible_items);
        }
        self.clamp();
    }

    pub fn begin_drag(&mut self, mouse_y: f32) {
        if mouse_y.is_finite() {
            self.drag_anchor_y = Some(mouse_y);
            self.drag_anchor_offset = self.offset;
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.drag_anchor_y.is_some()
    }

    pub fn end_drag(&mut self) {
        self.drag_anchor_y = None;
    }

    /// Update scroll offset while dragging the thumb across `travel_px` available pixels.
    pub fn drag_to(&mut self, mouse_y: f32, travel_px: f32) -> bool {
        let Some(anchor_y) = self.drag_anchor_y else {
            return false;
        };
        let max = self.max_offset();
        if max == 0
            || !mouse_y.is_finite()
            || !anchor_y.is_finite()
            || !travel_px.is_finite()
            || travel_px <= 1.0
        {
            return false;
        }
        let dy = mouse_y - anchor_y;
        let scaled = ((dy / travel_px) * (max as f32)).round();
        let delta_items = if scaled.is_finite() {
            scaled.clamp(isize::MIN as f32, isize::MAX as f32) as isize
        } else if scaled.is_sign_positive() {
            isize::MAX
        } else {
            isize::MIN
        };
        let next = self
            .drag_anchor_offset
            .saturating_add_signed(delta_items)
            .min(max);
        if next != self.offset {
            self.offset = next;
            true
        } else {
            false
        }
    }

    /// Compute `(thumb_top, thumb_height, travel_px)` for a track of height `track_h`.
    pub fn thumb_geometry(&self, track_h: f32, proportional: bool, min_knob: f32) -> (f32, f32, f32) {
        let min_k = if min_knob.is_finite() && min_knob > 0.0 {
            min_knob
        } else {
            15.0
        };
        let track = if track_h.is_finite() {
            track_h.max(min_k)
        } else {
            min_k
        };
        let thumb_h = if proportional && self.total_items > 0 {
            ((self.visible_items as f32 / self.total_items as f32) * track).clamp(min_k, track)
        } else {
            (min_k * 1.6).min(track)
        };
        let travel = (track - thumb_h).max(0.0);
        let max = self.max_offset();
        let top = if max == 0 {
            0.0
        } else {
            (self.offset.min(max) as f32 / max as f32) * travel
        };
        (top, thumb_h, travel)
    }
}

#[inline]
fn safe_page_step(visible_items: usize) -> isize {
    visible_items.clamp(1, isize::MAX as usize) as isize
}

/// Render an authentic Haiku vertical `BScrollBar` matching `HaikuControlLook`.
#[allow(clippy::too_many_arguments)]
pub fn renku_vertical_scrollbar<FStep, FPage, FThumb>(
    theme: &HaikuTheme,
    state: &ScrollBarState,
    total_height: f32,
    on_step: FStep,
    on_page: FPage,
    on_thumb_down: FThumb,
) -> Div
where
    FStep: Fn(isize, &mut Window, &mut gpui::App) + Clone + 'static,
    FPage: Fn(isize, &mut Window, &mut gpui::App) + Clone + 'static,
    FThumb: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let breadth = m.scrollbar_breadth;
    let arrow_count = if theme.double_arrows { 4.0 } else { 2.0 };
    let total_height = if total_height.is_finite() {
        total_height.max(0.0)
    } else {
        0.0
    };
    let track_h = (total_height - arrow_count * breadth).max(m.min_knob_size);
    let (thumb_top, thumb_h, _travel) =
        state.thumb_geometry(track_h, theme.proportional_scrollbar, m.min_knob_size);

    let track_bg = tint_color(theme.panel_bg, 1.12);
    let border_col = tint_color(theme.panel_bg, B_DARKEN_3_TINT);
    let thumb_bg = tint_color(theme.scrollbar_thumb, 0.55);
    let thumb_hi = tint_color(thumb_bg, B_LIGHTEN_2_TINT);
    let arrow_bg = tint_color(theme.control_bg, 0.90);
    let arrow_fg = theme.control_text;
    let page = safe_page_step(state.visible_items);

    let make_arrow = |dir: ArrowDirection, delta: isize, cb: FStep| {
        div()
            .w_full()
            .h(px(breadth))
            .bg(rgb(arrow_bg))
            .border_b_1()
            .border_color(rgb(border_col))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, move |_ev, win, cx| {
                cb(delta, win, cx);
            })
            .child(renku_arrow(dir, arrow_fg))
    };

    let page_up = on_page.clone();
    let page_dn = on_page;

    let mut bar = div()
        .w(px(breadth))
        .h_full()
        .bg(rgb(track_bg))
        .border_l_1()
        .border_color(rgb(border_col))
        .flex()
        .flex_col()
        .child(make_arrow(ArrowDirection::Up, -1, on_step.clone()));

    if theme.double_arrows {
        bar = bar.child(make_arrow(ArrowDirection::Down, 1, on_step.clone()));
    }

    bar = bar.child(
        div()
            .flex_1()
            .w_full()
            .bg(rgb(track_bg))
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .h(px(thumb_top))
                    .on_mouse_down(MouseButton::Left, move |_ev, win, cx| {
                        page_up(-page, win, cx);
                    }),
            )
            .child(
                div()
                    .w_full()
                    .h(px(thumb_h))
                    .bg(rgb(thumb_bg))
                    .border_1()
                    .border_color(rgb(border_col))
                    .on_mouse_down(MouseButton::Left, on_thumb_down)
                    .child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(theme.control_look != ControlLookStyle::Flat, |d| {
                                d.border_t_1().border_l_1().border_color(rgb(thumb_hi))
                            })
                            .children(scrollbar_knob_grip(theme.knob_style, true, thumb_bg)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .on_mouse_down(MouseButton::Left, move |_ev, win, cx| {
                        page_dn(page, win, cx);
                    }),
            ),
    );

    if theme.double_arrows {
        bar = bar.child(make_arrow(ArrowDirection::Up, -1, on_step.clone()));
    }
    bar.child(make_arrow(ArrowDirection::Down, 1, on_step))
}

/// Render an authentic Haiku horizontal `BScrollBar` matching `HaikuControlLook`.
#[allow(clippy::too_many_arguments)]
pub fn renku_horizontal_scrollbar<FStep, FPage, FThumb>(
    theme: &HaikuTheme,
    state: &ScrollBarState,
    total_width: f32,
    on_step: FStep,
    on_page: FPage,
    on_thumb_down: FThumb,
) -> Div
where
    FStep: Fn(isize, &mut Window, &mut gpui::App) + Clone + 'static,
    FPage: Fn(isize, &mut Window, &mut gpui::App) + Clone + 'static,
    FThumb: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let breadth = m.scrollbar_breadth;
    let arrow_count = if theme.double_arrows { 4.0 } else { 2.0 };
    let total_width = if total_width.is_finite() {
        total_width.max(0.0)
    } else {
        0.0
    };
    let track_w = (total_width - arrow_count * breadth).max(m.min_knob_size);
    let (thumb_left, thumb_w, _travel) =
        state.thumb_geometry(track_w, theme.proportional_scrollbar, m.min_knob_size);

    let track_bg = tint_color(theme.panel_bg, 1.12);
    let border_col = tint_color(theme.panel_bg, B_DARKEN_3_TINT);
    let thumb_bg = tint_color(theme.scrollbar_thumb, 0.55);
    let thumb_hi = tint_color(thumb_bg, B_LIGHTEN_2_TINT);
    let arrow_bg = tint_color(theme.control_bg, 0.90);
    let arrow_fg = theme.control_text;
    let page = safe_page_step(state.visible_items);

    let make_arrow = |dir: ArrowDirection, delta: isize, cb: FStep| {
        div()
            .w(px(breadth))
            .h_full()
            .bg(rgb(arrow_bg))
            .border_r_1()
            .border_color(rgb(border_col))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, move |_ev, win, cx| {
                cb(delta, win, cx);
            })
            .child(renku_arrow(dir, arrow_fg))
    };

    let page_lt = on_page.clone();
    let page_rt = on_page;

    let mut bar = div()
        .w_full()
        .h(px(breadth))
        .bg(rgb(track_bg))
        .border_t_1()
        .border_color(rgb(border_col))
        .flex()
        .flex_row()
        .child(make_arrow(ArrowDirection::Left, -1, on_step.clone()));

    if theme.double_arrows {
        bar = bar.child(make_arrow(ArrowDirection::Right, 1, on_step.clone()));
    }

    bar = bar.child(
        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_row()
            .child(
                div()
                    .w(px(thumb_left))
                    .h_full()
                    .on_mouse_down(MouseButton::Left, move |_ev, win, cx| {
                        page_lt(-page, win, cx);
                    }),
            )
            .child(
                div()
                    .w(px(thumb_w))
                    .h_full()
                    .bg(rgb(thumb_bg))
                    .border_1()
                    .border_color(rgb(border_col))
                    .on_mouse_down(MouseButton::Left, on_thumb_down)
                    .child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(theme.control_look != ControlLookStyle::Flat, |d| {
                                d.border_t_1().border_l_1().border_color(rgb(thumb_hi))
                            })
                            .children(scrollbar_knob_grip(theme.knob_style, false, thumb_bg)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, move |_ev, win, cx| {
                        page_rt(page, win, cx);
                    }),
            ),
    );

    if theme.double_arrows {
        bar = bar.child(make_arrow(ArrowDirection::Left, -1, on_step.clone()));
    }
    bar.child(make_arrow(ArrowDirection::Right, 1, on_step))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_drag_and_ensure_visible_match_bscrollbar_behavior() {
        let mut sb = ScrollBarState::new();
        sb.update_bounds(20, 5);
        assert!(sb.is_scrollable());
        assert_eq!(sb.max_offset(), 15);

        let (top0, h, travel) = sb.thumb_geometry(200.0, true, 15.0);
        assert_eq!(top0, 0.0);
        assert!((h - 50.0).abs() < 0.01);
        assert!((travel - 150.0).abs() < 0.01);

        sb.begin_drag(100.0);
        assert!(sb.drag_to(150.0, travel)); // 1/3 down -> offset 5
        assert_eq!(sb.offset, 5);
        sb.end_drag();
        assert!(!sb.is_dragging());

        sb.ensure_visible(18);
        assert_eq!(sb.offset, 14);
    }

    #[test]
    fn scroll_by_ensure_visible_and_non_scrollable_edge_cases() {
        let mut sb = ScrollBarState::with_bounds(5, 10);
        assert!(!sb.is_scrollable());
        assert_eq!(sb.max_offset(), 0);
        sb.scroll_by(50);
        assert_eq!(sb.offset, 0);
        sb.scroll_by(-50);
        assert_eq!(sb.offset, 0);

        // Dragging without begin_drag or when non-scrollable returns false
        assert!(!sb.drag_to(100.0, 200.0));
        sb.begin_drag(50.0);
        assert!(!sb.drag_to(100.0, 200.0));

        // Scrollable bounds: scroll_by, ensure_visible up & down, tiny travel_px
        sb.update_bounds(30, 5);
        sb.scroll_by(10);
        assert_eq!(sb.offset, 10);
        sb.ensure_visible(2);
        assert_eq!(sb.offset, 2);
        sb.begin_drag(0.0);
        assert!(!sb.drag_to(10.0, 0.5)); // travel_px <= 1.0 rejected
    }

    #[test]
    fn thumb_geometry_handles_fixed_knob_empty_list_and_tiny_track() {
        let empty = ScrollBarState::with_bounds(0, 5);
        let (top, h, travel) = empty.thumb_geometry(100.0, true, 15.0);
        assert_eq!(top, 0.0);
        assert!((h - 24.0).abs() < 0.01);
        assert!((travel - 76.0).abs() < 0.01);

        let sb = ScrollBarState::with_bounds(100, 10);
        let (_t, fixed_h, _tr) = sb.thumb_geometry(100.0, false, 15.0);
        assert!((fixed_h - 24.0).abs() < 0.01);

        // Track smaller than min_knob clamps cleanly without negative travel
        let (t2, h2, tr2) = sb.thumb_geometry(5.0, true, 15.0);
        assert_eq!(t2, 0.0);
        assert_eq!(h2, 15.0);
        assert_eq!(tr2, 0.0);
    }

    #[test]
    fn vertical_and_horizontal_scrollbars_build_single_and_double_arrow_modes() {
        let sb = ScrollBarState::with_bounds(50, 10);
        for double_arrows in [false, true] {
            let t = HaikuTheme {
                double_arrows,
                ..Default::default()
            };
            let _ = renku_vertical_scrollbar(&t, &sb, 200.0, |_, _, _| {}, |_, _, _| {}, |_, _, _| {});
            let _ = renku_horizontal_scrollbar(&t, &sb, 200.0, |_, _, _| {}, |_, _, _| {}, |_, _, _| {});
        }
        // Regression for GP-M6: huge visible_items never wraps negative or overflows `-page`
        assert_eq!(safe_page_step(0), 1);
        assert_eq!(safe_page_step(usize::MAX), isize::MAX);
        assert_eq!(-safe_page_step(usize::MAX), -isize::MAX);
        assert_eq!(safe_page_step((isize::MAX as usize) + 1), isize::MAX);
        assert_eq!(-safe_page_step((isize::MAX as usize) + 1), -isize::MAX);
        let huge = ScrollBarState::with_bounds(usize::MAX, usize::MAX);
        let t = HaikuTheme::default();
        let _ = renku_vertical_scrollbar(&t, &huge, f32::NAN, |_, _, _| {}, |_, _, _| {}, |_, _, _| {});
        let _ = renku_horizontal_scrollbar(&t, &huge, f32::NAN, |_, _, _| {}, |_, _, _| {}, |_, _, _| {});
    }
}

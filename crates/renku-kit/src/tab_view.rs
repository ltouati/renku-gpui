// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BTabView` (full-width recessed tab frame, flush inactive tabs,
//! and seamless active tab) matching `HaikuControlLook::DrawTabFrame`,
//! `DrawActiveTab`, and `DrawInactiveTab`.

use crate::animation::{Curve, KeyframeTimeline, RenkuAnimateExt, ms};
use crate::frame::{haiku_gradient_layer, haiku_vertical_gradient};
use crate::theme::{ControlLookStyle, HaikuTheme, tint_color};
use gpui::{
    Div, ElementId, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    Styled, Window, div, px, rgb,
};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabViewState {
    pub tabs: Vec<String>,
    pub selected: usize,
}

impl TabViewState {
    pub fn new(tabs: Vec<String>) -> Self {
        Self { tabs, selected: 0 }
    }

    pub fn select(&mut self, index: usize) {
        if self.tabs.is_empty() {
            self.selected = 0;
        } else {
            self.selected = index.min(self.tabs.len() - 1);
        }
    }

    pub fn select_next(&mut self) {
        if !self.tabs.is_empty() {
            self.selected = (self.selected + 1) % self.tabs.len();
        }
    }

    pub fn select_prev(&mut self) {
        if !self.tabs.is_empty() {
            self.selected = if self.selected == 0 {
                self.tabs.len() - 1
            } else {
                self.selected - 1
            };
        }
    }

    pub fn active_label(&self) -> Option<&str> {
        self.tabs.get(self.selected).map(String::as_str)
    }
}

/// Renders a single Haiku `BTab` matching `HaikuControlLook::DrawActiveTab` or
/// `DrawInactiveTab`.
pub fn renku_tab<F>(
    theme: &HaikuTheme,
    label: impl Into<String>,
    active: bool,
    on_click: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let recess_tl = if theme.is_dark() {
        tint_color(theme.panel_bg, 1.15)
    } else {
        0xd1d1d1
    };
    let recess_br = if theme.is_dark() {
        tint_color(theme.panel_bg, 0.85)
    } else {
        0xdfdfdf
    };
    let frame_border = if theme.is_dark() {
        theme.control_border
    } else {
        0x979797
    };
    let active_top = tint_color(theme.panel_bg, 0.75);
    let active_bot = tint_color(theme.panel_bg, 1.03);
    let active_bevel_tl = tint_color(theme.panel_bg, 0.60);
    let active_bevel_br = tint_color(theme.panel_bg, 1.07);
    let inactive_top = tint_color(theme.panel_bg, 1.12);
    let inactive_bot = tint_color(theme.panel_bg, 1.08);
    let tab_h = (m.plain_font + 18.0).ceil();
    let inactive_h = (tab_h - 4.0).max(20.0);
    let tab_pad_x = (m.plain_font * 0.88).round().max(12.0);
    // HaikuControlLook::DrawActiveTab & DrawInactiveTab both evaluate fillGradient
    // from rect.top+3 to rect.bottom-3 (tab_h - 6 rows).
    let grad_span = (tab_h as usize).saturating_sub(6).max(8);

    if theme.control_look == ControlLookStyle::Flat {
        let label_el = div()
            .size_full()
            .px(px(tab_pad_x))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(m.plain_font))
            .text_color(rgb(theme.panel_text))
            .child(label.into());
        return if active {
            div()
                .h(px(tab_h))
                .w_full()
                .bg(rgb(theme.panel_bg))
                .border_t_2()
                .border_color(rgb(theme.control_highlight))
                .on_mouse_down(MouseButton::Left, on_click)
                .child(
                    div()
                        .size_full()
                        .border_l_1()
                        .border_r_1()
                        .border_color(rgb(theme.control_border))
                        .child(label_el),
                )
        } else {
            div()
                .h(px(tab_h))
                .w_full()
                .pt(px(4.0))
                .flex()
                .flex_col()
                .justify_end()
                .child(
                    div()
                        .h(px(inactive_h))
                        .w_full()
                        .bg(rgb(tint_color(theme.panel_bg, 1.08)))
                        .border_1()
                        .border_color(rgb(theme.control_border))
                        .on_mouse_down(MouseButton::Left, on_click)
                        .child(label_el),
                )
        };
    }

    if theme.control_look == ControlLookStyle::Be {
        let label_el = div()
            .size_full()
            .px(px(tab_pad_x))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(m.plain_font))
            .text_color(rgb(theme.panel_text))
            .child(label.into());
        let bg = if active {
            theme.panel_bg
        } else {
            tint_color(theme.panel_bg, 1.12)
        };
        let hi = tint_color(theme.panel_bg, 0.45);
        let lo = tint_color(theme.panel_bg, 1.38);
        return if active {
            div()
                .h(px(tab_h))
                .w_full()
                .bg(rgb(bg))
                .border_t_1()
                .border_l_1()
                .border_color(rgb(hi))
                .on_mouse_down(MouseButton::Left, on_click)
                .child(
                    div()
                        .size_full()
                        .border_r_1()
                        .border_color(rgb(lo))
                        .child(label_el),
                )
        } else {
            div()
                .h(px(tab_h))
                .w_full()
                .pt(px(4.0))
                .flex()
                .flex_col()
                .justify_end()
                .child(
                    div()
                        .h(px(inactive_h))
                        .w_full()
                        .bg(rgb(bg))
                        .border_t_1()
                        .border_l_1()
                        .border_color(rgb(hi))
                        .on_mouse_down(MouseButton::Left, on_click)
                        .child(
                            div()
                                .size_full()
                                .border_r_1()
                                .border_b_1()
                                .border_color(rgb(lo))
                                .child(label_el),
                        ),
                )
        };
    }

    if active {
        let mut active_rows =
            haiku_vertical_gradient(&[(active_top, 0.0), (active_bot, 255.0)], grad_span);
        active_rows.push(active_bot);
        div()
            .h(px(tab_h))
            .w_full()
            .border_t_1()
            .border_l_1()
            .border_color(rgb(recess_tl))
            .on_mouse_down(MouseButton::Left, on_click)
            .child(
                div()
                    .size_full()
                    .border_b_1()
                    .border_r_1()
                    .border_color(rgb(recess_br))
                    .child(
                        div()
                            .size_full()
                            .border_t_1()
                            .border_l_1()
                            .border_r_1()
                            .border_color(rgb(frame_border))
                            .overflow_hidden()
                            .child(
                                div()
                                    .size_full()
                                    .border_b_1()
                                    .border_r_1()
                                    .border_color(rgb(active_bevel_br))
                                    .child(
                                        div()
                                            .size_full()
                                            .border_t_1()
                                            .border_l_1()
                                            .border_color(rgb(active_bevel_tl))
                                            .child(
                                                div()
                                                    .size_full()
                                                    .relative()
                                                    .child(haiku_gradient_layer(active_rows))
                                                    .child(
                                                        div()
                                                            .size_full()
                                                            .relative()
                                                            .px(px(tab_pad_x))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .text_size(px(m.plain_font))
                                                            .text_color(rgb(theme.panel_text))
                                                            .child(label.into()),
                                                    ),
                                            ),
                                    ),
                            ),
                    ),
            )
    } else {
        // DrawInactiveTab insets rect.top += 4 + 2px frame -> starts at y=6,
        // so slice [3..] of the y=3..32 gradient + 1 clamped bottom row (y=33).
        let full_inactive =
            haiku_vertical_gradient(&[(inactive_top, 0.0), (inactive_bot, 255.0)], grad_span);
        let mut inactive_rows = full_inactive
            .get(3..)
            .unwrap_or(&full_inactive)
            .to_vec();
        inactive_rows.push(inactive_bot);
        div()
            .h(px(tab_h))
            .w_full()
            .pt(px(4.0))
            .flex()
            .flex_col()
            .justify_end()
            .child(
                div()
                    .h(px(inactive_h))
                    .w_full()
                    .border_t_1()
                    .border_l_1()
                    .border_color(rgb(recess_tl))
                    .on_mouse_down(MouseButton::Left, on_click)
                    .child(
                        div()
                            .size_full()
                            .border_b_1()
                            .border_r_1()
                            .border_color(rgb(recess_br))
                            .child(
                                div()
                                    .size_full()
                                    .relative()
                                    .overflow_hidden()
                                    .border_1()
                                    .border_color(rgb(frame_border))
                                    .child(haiku_gradient_layer(inactive_rows))
                                    .child(
                                        div()
                                            .size_full()
                                            .relative()
                                            .px(px(tab_pad_x))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(m.plain_font))
                                            .text_color(rgb(theme.panel_text))
                                            .child(label.into()),
                                    ),
                            ),
                    ),
            )
    }
}

/// Renders the Haiku `BTabView` top tab strip matching `HaikuControlLook::DrawTabFrame`
/// (full-width recessed bar behind all tabs), `DrawActiveTab` (4px taller, seamless
/// merge into `panel_bg`), and `DrawInactiveTab` (flush with 1px divider).
pub fn renku_tab_bar<F>(theme: &HaikuTheme, state: &TabViewState, on_select: F) -> Div
where
    F: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let m = theme.metrics();
    let frame_border = tint_color(theme.panel_bg, 1.30);
    let inactive_top = tint_color(theme.panel_bg, 1.12);
    let inactive_bot = tint_color(theme.panel_bg, 1.08);
    let tab_h = (m.plain_font + 18.0).ceil();
    let inactive_h = (tab_h - 4.0).max(20.0);

    let make_grad = |top_col: u32, bot_col: u32| {
        haiku_gradient_layer(haiku_vertical_gradient(
            &[(top_col, 0.0), (bot_col, 255.0)],
            (inactive_h as usize).saturating_sub(2).max(8),
        ))
    };

    // Full-width recessed bar behind all tabs (DrawTabFrame)
    let mut bar = div()
        .w_full()
        .h(px(tab_h))
        .relative()
        .flex()
        .flex_row()
        .items_end()
        // Left recessed frame spacer matching BTabView
        .child(
            div()
                .w(px(m.window_spacing))
                .h(px(inactive_h))
                .relative()
                .overflow_hidden()
                .border_t_1()
                .border_l_1()
                .border_b_1()
                .border_color(rgb(frame_border))
                .child(make_grad(inactive_top, inactive_bot)),
        );

    for (idx, label) in state.tabs.iter().enumerate() {
        let active = idx == state.selected;
        let cb = on_select.clone();
        bar = bar.child(div().child(renku_tab(
            theme,
            label.clone(),
            active,
            move |ev, window, cx| cb(idx, ev, window, cx),
        )));
    }

    // Trailing full-width recessed bar completing DrawTabFrame
    bar.child(
        div()
            .flex_1()
            .h(px(inactive_h))
            .relative()
            .overflow_hidden()
            .border_t_1()
            .border_r_1()
            .border_b_1()
            .border_color(rgb(frame_border))
            .child(make_grad(inactive_top, inactive_bot)),
    )
}

/// Complete `BTabView`: full-width tab strip + seamlessly joined bordered content container.
pub fn renku_tab_view<F, C>(
    theme: &HaikuTheme,
    state: &TabViewState,
    on_select: F,
    content: C,
) -> Div
where
    F: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
    C: IntoElement,
{
    let frame_border = tint_color(theme.panel_bg, 1.30);
    let inner_hi = tint_color(theme.panel_bg, 0.60);
    let m = theme.metrics();

    div()
        .w_full()
        .flex_1()
        .flex()
        .flex_col()
        .child(renku_tab_bar(theme, state, on_select))
        .child(
            div()
                .w_full()
                .flex_1()
                .bg(rgb(theme.panel_bg))
                .border_l_1()
                .border_r_1()
                .border_b_1()
                .border_color(rgb(frame_border))
                .child(
                    div()
                        .size_full()
                        .border_l_1()
                        .border_color(rgb(inner_hi))
                        .p(px(m.window_spacing))
                        .flex()
                        .flex_col()
                        .child(content),
                ),
        )
}

/// Builds the `(opacity, offset_x)` timeline used by [`renku_tab_view_animated`].
pub(crate) fn tab_switch_timeline() -> KeyframeTimeline<(f32, f32)> {
    KeyframeTimeline::new((1.0_f32, 0.0_f32))
        .then((0.35, 8.0), Duration::ZERO, Curve::Linear)
        .then((1.0, 0.0), ms(150), Curve::EaseOutCubic)
}

/// Animated variant of [`renku_tab_view`] that smoothly fades and glides
/// incoming tab content whenever `state.selected` changes, while staying
/// completely static (and unclipped for popups/tooltips) on initial mount
/// and at rest.
pub fn renku_tab_view_animated<F, C>(
    id: impl Into<ElementId>,
    theme: &HaikuTheme,
    state: &TabViewState,
    on_select: F,
    content: C,
) -> Div
where
    F: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
    C: IntoElement,
{
    let timeline = tab_switch_timeline();
    let content = content.into_any_element();
    let animated_body = div()
        .w_full()
        .flex_1()
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .with_keyframes(id, state.selected, timeline, move |container, (alpha, dx)| {
            if dx.abs() < 0.01 && (alpha - 1.0).abs() < 0.001 {
                container.child(content)
            } else {
                container.overflow_hidden().child(
                    div()
                        .w_full()
                        .flex_1()
                        .min_h(px(0.0))
                        .flex()
                        .flex_col()
                        .relative()
                        .left(px(dx))
                        .opacity(alpha.clamp(0.0, 1.0))
                        .child(content),
                )
            }
        });
    renku_tab_view(theme, state, on_select, animated_body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_selection_clamps_and_cycles_cleanly() {
        let mut tv = TabViewState::new(vec![
            "Controls".into(),
            "Menus & Status".into(),
            "Outline & Alerts".into(),
        ]);
        assert_eq!(tv.active_label(), Some("Controls"));

        tv.select(99);
        assert_eq!(tv.selected, 2);
        assert_eq!(tv.active_label(), Some("Outline & Alerts"));

        tv.select_next();
        assert_eq!(tv.selected, 0);

        tv.select_prev();
        assert_eq!(tv.selected, 2);
    }

    #[test]
    fn empty_tab_view_handles_navigation_safely() {
        let mut tv = TabViewState::new(vec![]);
        assert_eq!(tv.active_label(), None);
        tv.select(0);
        tv.select_next();
        tv.select_prev();
        assert_eq!(tv.selected, 0);
    }

    #[test]
    fn single_tab_cycles_and_tab_bar_and_view_build_cleanly() {
        let mut single = TabViewState::new(vec!["Only".into()]);
        single.select_next();
        assert_eq!(single.selected, 0);
        single.select_prev();
        assert_eq!(single.selected, 0);

        let t = HaikuTheme::default();
        let _ = renku_tab(&t, "Active", true, |_, _, _| {});
        let _ = renku_tab(&t, "Inactive", false, |_, _, _| {});
        let _ = renku_tab_view(&t, &single, |_, _, _, _| {}, div());
        let empty = TabViewState::new(vec![]);
        let _ = renku_tab_bar(&t, &empty, |_, _, _, _| {});
    }

    #[test]
    fn tab_switch_timeline_rests_at_identity_and_glides_cleanly_on_switch() {
        let tl = tab_switch_timeline();
        assert_eq!(tl.start_value(), (1.0, 0.0));
        assert_eq!(tl.end_value(), (1.0, 0.0));
        assert_eq!(tl.total_duration(), ms(150));

        let (a0, dx0) = tl.sample(Duration::ZERO);
        assert!((a0 - 0.35).abs() < 1e-4, "expected 0.35 at t=0, got {a0}");
        assert!((dx0 - 8.0).abs() < 1e-4, "expected 8.0 at t=0, got {dx0}");

        let (a_mid, dx_mid) = tl.sample(ms(75));
        assert!(a_mid > 0.35 && a_mid < 1.0);
        assert!(dx_mid > 0.0 && dx_mid < 8.0);

        let (a_end, dx_end) = tl.sample(ms(150));
        assert!((a_end - 1.0).abs() < 1e-4);
        assert!(dx_end.abs() < 1e-4);
    }
}

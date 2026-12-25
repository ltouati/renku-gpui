// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BTabView` (full-width recessed tab frame + flush inactive tabs
//! + seamless active tab) matching `HaikuControlLook::DrawTabFrame`,
//! `DrawActiveTab`, and `DrawInactiveTab`.

use crate::theme::{HaikuTheme, lerp_color, tint_color};
use gpui::{
    Div, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Styled,
    Window, div, px, rgb,
};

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

/// Renders the Haiku `BTabView` top tab strip matching `HaikuControlLook::DrawTabFrame`
/// (full-width recessed bar behind all tabs), `DrawActiveTab` (4px taller, seamless
/// merge into `panel_bg`), and `DrawInactiveTab` (flush with 1px divider).
pub fn renku_tab_bar<F>(theme: &HaikuTheme, state: &TabViewState, on_select: F) -> Div
where
    F: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let m = theme.metrics();
    let frame_border = tint_color(theme.panel_bg, 1.30);
    let active_top = tint_color(theme.panel_bg, 0.77);
    let active_bot = tint_color(theme.panel_bg, 1.03);
    let active_bevel = tint_color(theme.panel_bg, 0.60);
    let inactive_top = tint_color(theme.panel_bg, 1.12);
    let inactive_bot = tint_color(theme.panel_bg, 1.08);
    let inactive_bevel = tint_color(theme.panel_bg, 1.16);
    let tab_h = (m.plain_font + 18.0).ceil();
    let inactive_h = (tab_h - 4.0).max(20.0);
    let tab_pad_x = (m.plain_font * 0.88).round().max(12.0);

    let make_grad = |top_col: u32, bot_col: u32| {
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .children((0..8).map(move |row| {
                let t = row as f32 / 7.0;
                div()
                    .w_full()
                    .flex_1()
                    .bg(rgb(lerp_color(top_col, bot_col, t)))
            }))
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
        let tab = if active {
            div()
                .h(px(tab_h))
                .relative()
                .overflow_hidden()
                .border_t_1()
                .border_l_1()
                .border_r_1()
                .border_color(rgb(frame_border))
                .rounded_tl(px(3.0))
                .rounded_tr(px(3.0))
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cb(idx, ev, window, cx);
                })
                .child(make_grad(active_top, active_bot))
                .child(
                    div()
                        .size_full()
                        .relative()
                        .px(px(tab_pad_x))
                        .border_t_1()
                        .border_l_1()
                        .border_color(rgb(active_bevel))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(m.plain_font))
                        .text_color(rgb(theme.panel_text))
                        .child(label.clone()),
                )
        } else {
            div()
                .h(px(inactive_h))
                .relative()
                .overflow_hidden()
                .border_t_1()
                .border_r_1()
                .border_b_1()
                .border_color(rgb(frame_border))
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cb(idx, ev, window, cx);
                })
                .child(make_grad(inactive_top, inactive_bot))
                .child(
                    div()
                        .size_full()
                        .relative()
                        .px(px(tab_pad_x))
                        .border_t_1()
                        .border_color(rgb(inactive_bevel))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(m.plain_font))
                        .text_color(rgb(theme.panel_text))
                        .child(label.clone()),
                )
        };
        bar = bar.child(tab);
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
}

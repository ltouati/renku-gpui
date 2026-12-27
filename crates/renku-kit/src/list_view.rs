// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BListView` (`B_SINGLE_SELECTION_LIST` & `B_MULTIPLE_SELECTION_LIST`)
//! with `BStringItem` rows, `B_LIST_SELECTED_BACKGROUND_COLOR`, and `BScrollView` framing.

use crate::scroll_view::{BorderStyle, renku_scroll_view};
use crate::scrollbar::ScrollBarState;
use crate::theme::{ControlState, HaikuTheme};
use gpui::{
    Div, InteractiveElement, MouseButton, MouseDownEvent, ParentElement, Styled, Window, div, px,
    rgb,
};

/// SOLID base item contract mirroring Haiku's `BListItem` (`ListItem.h`).
pub trait ListItem {
    fn text(&self) -> &str;
    fn is_enabled(&self) -> bool {
        true
    }
    fn outline_level(&self) -> u32 {
        0
    }
}

/// Standard text list item mirroring Haiku's `BStringItem` (`StringItem.h`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringItem {
    pub text: String,
    pub enabled: bool,
    pub outline_level: u32,
}

impl StringItem {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            enabled: true,
            outline_level: 0,
        }
    }
}

impl ListItem for StringItem {
    fn text(&self) -> &str {
        &self.text
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn outline_level(&self) -> u32 {
        self.outline_level
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListSelectionMode {
    Single,
    Multiple,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListViewState {
    pub items: Vec<String>,
    pub selected: Vec<usize>,
    pub mode: ListSelectionMode,
    pub scroll: ScrollBarState,
}

impl ListViewState {
    pub fn new(items: Vec<String>, mode: ListSelectionMode, visible_rows: usize) -> Self {
        let count = items.len();
        Self {
            items,
            selected: Vec::new(),
            mode,
            scroll: ScrollBarState::with_bounds(count, visible_rows),
        }
    }

    pub fn is_selected(&self, index: usize) -> bool {
        self.selected.contains(&index)
    }

    pub fn select(&mut self, index: usize, extend: bool) {
        if index >= self.items.len() {
            return;
        }
        match self.mode {
            ListSelectionMode::Single => {
                self.selected.clear();
                self.selected.push(index);
            }
            ListSelectionMode::Multiple => {
                if extend {
                    if let Some(pos) = self.selected.iter().position(|&i| i == index) {
                        self.selected.remove(pos);
                    } else {
                        self.selected.push(index);
                        self.selected.sort_unstable();
                    }
                } else {
                    self.selected.clear();
                    self.selected.push(index);
                }
            }
        }
        self.scroll.ensure_visible(index);
    }

    pub fn select_next(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let next = self
            .selected
            .last()
            .map(|&i| (i + 1).min(self.items.len() - 1))
            .unwrap_or(0);
        self.select(next, false);
    }

    pub fn select_prev(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let prev = self
            .selected
            .last()
            .map(|&i| i.saturating_sub(1))
            .unwrap_or(0);
        self.select(prev, false);
    }

    pub fn deselect_all(&mut self) {
        self.selected.clear();
    }
}

/// Renders an authentic Haiku `BListView` wrapped in a `BScrollView` frame.
pub fn renku_list_view<F>(
    theme: &HaikuTheme,
    state: &ListViewState,
    width_px: f32,
    height_px: f32,
    ctrl_state: ControlState,
    on_select: F,
) -> Div
where
    F: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let m = theme.metrics();
    let row_h = (m.plain_font + 6.0).ceil();
    let start = state.scroll.offset.min(state.items.len());
    let end = start
        .saturating_add(state.scroll.visible_items)
        .min(state.items.len());

    let mut rows = div()
        .size_full()
        .bg(rgb(theme.list_bg))
        .flex()
        .flex_col();

    for idx in start..end {
        let selected = state.is_selected(idx);
        let bg = if selected {
            theme.list_selected_bg
        } else {
            theme.list_bg
        };
        let fg = if selected {
            theme.list_selected_text
        } else {
            theme.list_text
        };
        let cb = on_select.clone();
        rows = rows.child(
            div()
                .w_full()
                .h(px(row_h))
                .px(px(6.0))
                .bg(rgb(bg))
                .flex()
                .items_center()
                .text_size(px(m.plain_font))
                .text_color(rgb(fg))
                .overflow_hidden()
                .whitespace_nowrap()
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cb(idx, ev, window, cx);
                })
                .child(state.items[idx].clone()),
        );
    }

    let v_scroll = if state.items.len() > state.scroll.visible_items {
        Some((&state.scroll, height_px - 4.0))
    } else {
        None
    };

    div().w(px(width_px)).h(px(height_px)).child(renku_scroll_view(
        theme,
        BorderStyle::Fancy,
        ctrl_state,
        v_scroll,
        None,
        rows,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_view_handles_single_and_multiple_selection() {
        let mut single = ListViewState::new(
            vec!["Alpha".into(), "Beta".into(), "Gamma".into()],
            ListSelectionMode::Single,
            2,
        );
        single.select(0, false);
        single.select(2, true);
        assert_eq!(single.selected, vec![2]);
        single.select_prev();
        assert_eq!(single.selected, vec![1]);

        let mut multi = ListViewState::new(
            vec!["One".into(), "Two".into(), "Three".into()],
            ListSelectionMode::Multiple,
            3,
        );
        multi.select(0, false);
        multi.select(2, true);
        assert_eq!(multi.selected, vec![0, 2]);
        multi.select(0, true);
        assert_eq!(multi.selected, vec![2]);
    }

    #[test]
    fn list_view_handles_empty_oob_navigation_deselect_and_string_item() {
        let item = StringItem::new("Readme.md");
        assert_eq!(item.text(), "Readme.md");
        assert!(item.is_enabled());
        assert_eq!(item.outline_level(), 0);

        let mut empty = ListViewState::new(vec![], ListSelectionMode::Single, 4);
        empty.select(0, false);
        empty.select_next();
        empty.select_prev();
        assert!(empty.selected.is_empty());

        let mut lv = ListViewState::new(
            vec!["A".into(), "B".into(), "C".into(), "D".into()],
            ListSelectionMode::Single,
            2,
        );
        lv.select(99, false); // OOB ignored
        assert!(lv.selected.is_empty());
        lv.select_next(); // selects 0 when empty
        assert_eq!(lv.selected, vec![0]);
        lv.select_prev(); // clamps at 0
        assert_eq!(lv.selected, vec![0]);
        lv.deselect_all();
        assert!(lv.selected.is_empty());

        let t = HaikuTheme::default();
        let _ = renku_list_view(&t, &lv, 200.0, 120.0, ControlState::NORMAL, |_, _, _, _| {});
    }
}

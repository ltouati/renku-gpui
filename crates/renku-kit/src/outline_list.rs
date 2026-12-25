// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BOutlineListView` collapsible tree list.

use crate::controls::{ArrowDirection, renku_arrow};
use crate::theme::{HaikuTheme, tint_color};
use gpui::{
    Div, InteractiveElement, MouseButton, MouseDownEvent, ParentElement, Styled, Window, div, px,
    rgb,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineNode {
    pub label: String,
    pub subtitle: String,
    pub level: usize,
    pub expanded: bool,
}

impl OutlineNode {
    pub fn new(label: impl Into<String>, level: usize, expanded: bool) -> Self {
        Self {
            label: label.into(),
            subtitle: String::new(),
            level,
            expanded,
        }
    }

    pub fn with_subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineListState {
    pub nodes: Vec<OutlineNode>,
    pub selected: Option<usize>,
}

impl OutlineListState {
    pub fn new(nodes: Vec<OutlineNode>) -> Self {
        let selected = if nodes.is_empty() { None } else { Some(0) };
        Self { nodes, selected }
    }

    pub fn has_children(&self, index: usize) -> bool {
        let Some(cur) = self.nodes.get(index) else {
            return false;
        };
        self.nodes
            .get(index + 1)
            .is_some_and(|next| next.level > cur.level)
    }

    pub fn visible_indices(&self) -> Vec<usize> {
        let mut visible = Vec::with_capacity(self.nodes.len());
        let mut hidden_above_level: Option<usize> = None;

        for (idx, node) in self.nodes.iter().enumerate() {
            if let Some(collapsed_level) = hidden_above_level {
                if node.level > collapsed_level {
                    continue;
                }
                hidden_above_level = None;
            }
            visible.push(idx);
            if !node.expanded && self.has_children(idx) {
                hidden_above_level = Some(node.level);
            }
        }
        visible
    }

    pub fn toggle_expand(&mut self, index: usize) {
        if !self.has_children(index) {
            return;
        }
        self.nodes[index].expanded = !self.nodes[index].expanded;
        if let Some(sel) = self.selected {
            let visible = self.visible_indices();
            if !visible.contains(&sel) {
                self.selected = Some(index);
            }
        }
    }

    pub fn select(&mut self, index: usize) {
        if index < self.nodes.len() {
            self.selected = Some(index);
        }
    }

    pub fn select_next(&mut self) {
        let visible = self.visible_indices();
        if visible.is_empty() {
            self.selected = None;
            return;
        }
        let next = match self.selected.and_then(|s| visible.iter().position(|&v| v == s)) {
            Some(pos) => visible[(pos + 1).min(visible.len() - 1)],
            None => visible[0],
        };
        self.selected = Some(next);
    }

    pub fn select_prev(&mut self) {
        let visible = self.visible_indices();
        if visible.is_empty() {
            self.selected = None;
            return;
        }
        let prev = match self.selected.and_then(|s| visible.iter().position(|&v| v == s)) {
            Some(pos) => visible[pos.saturating_sub(1)],
            None => visible[0],
        };
        self.selected = Some(prev);
    }
}

/// Renders an authentic Haiku `BOutlineListView` with clickable disclosure latches
/// (`>` / `v`) and `B_LIST_SELECTED_BACKGROUND_COLOR` selection highlights.
pub fn renku_outline_list<FT, FS>(
    theme: &HaikuTheme,
    state: &OutlineListState,
    on_toggle: FT,
    on_select: FS,
) -> Div
where
    FT: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
    FS: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let m = theme.metrics();
    let row_h = (m.plain_font + 12.0).ceil();
    let latch_col = tint_color(theme.list_text, 0.55);
    let sub_col = tint_color(theme.list_text, 0.50);

    let visible = state.visible_indices();

    div()
        .w_full()
        .bg(rgb(theme.list_bg))
        .flex()
        .flex_col()
        .overflow_hidden()
        .children(visible.into_iter().map(|idx| {
            let node = &state.nodes[idx];
            let has_kids = state.has_children(idx);
            let is_selected = state.selected == Some(idx);
            let bg = if is_selected {
                theme.list_selected_bg
            } else {
                theme.list_bg
            };
            let fg = if is_selected {
                theme.list_selected_text
            } else {
                theme.list_text
            };
            let indent_px = (node.level as f32) * 18.0 + 8.0;
            let toggle_cb = on_toggle.clone();
            let select_cb = on_select.clone();

            let mut latch_box = div()
                .w(px(16.0))
                .h_full()
                .flex()
                .items_center()
                .justify_center();
            if has_kids {
                let dir = if node.expanded {
                    ArrowDirection::Down
                } else {
                    ArrowDirection::Right
                };
                latch_box = latch_box
                    .child(renku_arrow(dir, latch_col))
                    .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                        cx.stop_propagation();
                        toggle_cb(idx, ev, window, cx);
                    });
            }

            let mut row = div()
                .w_full()
                .h(px(row_h))
                .pl(px(indent_px))
                .pr(px(10.0))
                .bg(rgb(bg))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    select_cb(idx, ev, window, cx);
                })
                .child(latch_box)
                .child(
                    div()
                        .flex_1()
                        .text_size(px(m.plain_font))
                        .text_color(rgb(fg))
                        .whitespace_nowrap()
                        .child(node.label.clone()),
                );

            if !node.subtitle.is_empty() {
                row = row.child(
                    div()
                        .text_size(px(m.sub_font))
                        .text_color(rgb(sub_col))
                        .whitespace_nowrap()
                        .child(node.subtitle.clone()),
                );
            }
            row
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tree() -> OutlineListState {
        OutlineListState::new(vec![
            OutlineNode::new("RenkuOS", 0, true),     // 0
            OutlineNode::new("system", 1, true),      // 1
            OutlineNode::new("apps", 2, true),        // 2
            OutlineNode::new("preferences", 2, true), // 3
            OutlineNode::new("home", 1, false),       // 4 (collapsed)
            OutlineNode::new("Desktop", 2, true),     // 5 (hidden)
            OutlineNode::new("Documents", 2, true),   // 6 (hidden)
            OutlineNode::new("Trash", 0, true),       // 7
        ])
    }

    #[test]
    fn visible_indices_respect_collapsed_subtrees_at_any_depth() {
        let mut tree = sample_tree();
        assert!(tree.has_children(0));
        assert!(tree.has_children(1));
        assert!(!tree.has_children(2));
        assert!(tree.has_children(4));
        assert!(!tree.has_children(7));

        assert_eq!(tree.visible_indices(), vec![0, 1, 2, 3, 4, 7]);

        // Expand `home` (index 4)
        tree.toggle_expand(4);
        assert_eq!(tree.visible_indices(), vec![0, 1, 2, 3, 4, 5, 6, 7]);

        // Collapse root `RenkuOS` (index 0) hides all level >= 1 descendants
        tree.select(5);
        tree.toggle_expand(0);
        assert_eq!(tree.visible_indices(), vec![0, 7]);
        // Selection moves up to collapsed ancestor so it stays visible
        assert_eq!(tree.selected, Some(0));
    }

    #[test]
    fn keyboard_navigation_walks_only_visible_nodes() {
        let mut tree = sample_tree();
        tree.select(4);
        tree.select_next();
        assert_eq!(tree.selected, Some(7));
        tree.select_prev();
        assert_eq!(tree.selected, Some(4));
    }

    #[test]
    fn outline_list_handles_empty_tree_leaf_toggles_subtitles_and_rendering() {
        let mut empty = OutlineListState::new(vec![]);
        assert_eq!(empty.selected, None);
        assert!(empty.visible_indices().is_empty());
        empty.select(0);
        empty.select_next();
        empty.select_prev();
        empty.toggle_expand(0);
        assert_eq!(empty.selected, None);

        let mut tree = sample_tree();
        tree.nodes[0] = tree.nodes[0].clone().with_subtitle("root");
        // Leaf toggle & OOB toggle are no-ops
        tree.toggle_expand(2);
        tree.toggle_expand(999);
        assert!(tree.nodes[2].expanded);
        tree.select(999); // OOB ignored

        let t = HaikuTheme::default();
        let _ = renku_outline_list(&t, &tree, |_, _, _, _| {}, |_, _, _, _| {});
    }
}

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku multi-line `BTextView` wrapped in `BScrollView`.

use crate::scroll_view::{BorderStyle, renku_scroll_view};
use crate::scrollbar::ScrollBarState;
use crate::theme::{ControlState, HaikuTheme};
use gpui::{Div, ParentElement, Styled, div, px, rgb};

#[derive(Debug, Clone, PartialEq)]
pub struct TextViewState {
    pub lines: Vec<String>,
    pub cursor_line: usize,
    pub cursor_col: usize,
    pub editable: bool,
    pub scroll: ScrollBarState,
}

impl TextViewState {
    pub fn new(text: &str, visible_lines: usize) -> Self {
        let lines: Vec<String> = if text.is_empty() {
            vec![String::new()]
        } else {
            text.lines().map(String::from).collect()
        };
        let last_line = lines.len().saturating_sub(1);
        let last_col = lines.get(last_line).map(|l| l.chars().count()).unwrap_or(0);
        let total = lines.len();
        Self {
            lines,
            cursor_line: last_line,
            cursor_col: last_col,
            editable: true,
            scroll: ScrollBarState::with_bounds(total, visible_lines),
        }
    }

    fn ensure_valid_cursor(&mut self) {
        if self.lines.is_empty() {
            self.lines.push(String::new());
            self.cursor_line = 0;
            self.cursor_col = 0;
        } else if self.cursor_line >= self.lines.len() {
            self.cursor_line = self.lines.len() - 1;
            self.cursor_col = self.lines[self.cursor_line].chars().count();
        }
    }

    pub fn insert_newline(&mut self) {
        if !self.editable {
            return;
        }
        self.ensure_valid_cursor();
        let line = &mut self.lines[self.cursor_line];
        let byte_idx = line
            .char_indices()
            .nth(self.cursor_col)
            .map(|(b, _)| b)
            .unwrap_or(line.len());
        let tail = line.split_off(byte_idx);
        self.cursor_line += 1;
        self.cursor_col = 0;
        self.lines.insert(self.cursor_line, tail);
        self.scroll
            .update_bounds(self.lines.len(), self.scroll.visible_items);
        self.scroll.ensure_visible(self.cursor_line);
    }

    pub fn insert_str(&mut self, s: &str) {
        if !self.editable {
            return;
        }
        self.ensure_valid_cursor();
        let line = &mut self.lines[self.cursor_line];
        let byte_idx = line
            .char_indices()
            .nth(self.cursor_col)
            .map(|(b, _)| b)
            .unwrap_or(line.len());
        line.insert_str(byte_idx, s);
        self.cursor_col += s.chars().count();
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }
}

/// Renders an authentic Haiku multi-line `BTextView` inside a `BScrollView`.
pub fn renku_text_view(
    theme: &HaikuTheme,
    state: &TextViewState,
    width_px: f32,
    height_px: f32,
    ctrl_state: ControlState,
) -> Div {
    let m = theme.metrics();
    let line_h = (m.plain_font + 4.0).ceil();
    let bg = if ctrl_state.enabled {
        theme.doc_bg
    } else {
        0xe9e9e9
    };
    let fg = if ctrl_state.enabled {
        theme.doc_text
    } else {
        0x707070
    };

    let start = state.scroll.offset.min(state.lines.len());
    let end = start
        .saturating_add(state.scroll.visible_items)
        .min(state.lines.len());
    let mut content = div()
        .size_full()
        .p(px(6.0))
        .bg(rgb(bg))
        .flex()
        .flex_col();

    for line in &state.lines[start..end] {
        content = content.child(
            div()
                .w_full()
                .h(px(line_h))
                .text_size(px(m.plain_font))
                .text_color(rgb(fg))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(line.clone()),
        );
    }

    let v_scroll = if state.lines.len() > state.scroll.visible_items {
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
        content,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_view_splits_lines_and_inserts_text() {
        let mut tv = TextViewState::new("Hello\nRenkuOS", 4);
        assert_eq!(tv.lines.len(), 2);
        tv.insert_str("!");
        tv.insert_newline();
        tv.insert_str("Line 3");
        assert_eq!(tv.text(), "Hello\nRenkuOS!\nLine 3");
    }

    #[test]
    fn text_view_handles_empty_lines_or_stale_cursor_without_panicking() {
        let mut tv = TextViewState::new("Hello", 4);
        tv.lines.clear();
        tv.cursor_line = 99;
        tv.insert_str("Safe");
        tv.insert_newline();
        assert_eq!(tv.text(), "Safe\n");
    }

    #[test]
    fn text_view_respects_readonly_and_splits_multibyte_utf8_midline() {
        let mut ro = TextViewState::new("Locked", 4);
        ro.editable = false;
        ro.insert_str("Nope");
        ro.insert_newline();
        assert_eq!(ro.text(), "Locked");

        let mut utf8 = TextViewState::new("héllo", 4);
        utf8.cursor_col = 2; // right after 'é'
        utf8.insert_newline();
        assert_eq!(utf8.lines, vec!["hé".to_string(), "llo".to_string()]);

        let empty = TextViewState::new("", 4);
        assert_eq!(empty.lines, vec![String::new()]);
    }

    #[test]
    fn text_view_builds_with_and_without_scrollbar_and_disabled_state() {
        let t = HaikuTheme::default();
        let short = TextViewState::new("One\nTwo", 5);
        let long = TextViewState::new("1\n2\n3\n4\n5\n6", 3);
        let _ = renku_text_view(&t, &short, 240.0, 120.0, ControlState::NORMAL);
        let _ = renku_text_view(&t, &long, 240.0, 120.0, ControlState::DISABLED);
    }
}

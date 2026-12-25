// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic `BTextControl` / `BTextView` state & widget with:
//! - Full cursor editing (`Left`, `Right`, `Home`, `End`, `Backspace`, `Delete`, insert at cursor)
//! - 500 ms `BTextView::Pulse()` blinking caret (resets solid on any edit/move)
//! - Exact `HaikuControlLook::DrawTextControlBorder` 2-layer inset 3D border + focus ring

use crate::theme::{
    B_DARKEN_1_TINT, B_DARKEN_4_TINT, B_LIGHTEN_MAX_TINT, HaikuTheme, tint_color,
};
use gpui::{Div, ParentElement, Styled, div, prelude::FluentBuilder, px, rgb};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct TextInputState {
    text: String,
    cursor_chars: usize,
    last_activity: Instant,
}

impl Default for TextInputState {
    fn default() -> Self {
        Self::new("")
    }
}

impl TextInputState {
    pub fn new(initial: impl Into<String>) -> Self {
        let text = initial.into();
        let cursor_chars = text.chars().count();
        Self {
            text,
            cursor_chars,
            last_activity: Instant::now(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn cursor_char_index(&self) -> usize {
        self.cursor_chars
    }

    pub fn caret_visible(&self) -> bool {
        (self.last_activity.elapsed().as_millis() / 500) % 2 == 0
    }

    fn byte_index_of_char(&self, char_idx: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(self.text.len())
    }

    pub fn insert_str(&mut self, s: &str) {
        let byte_pos = self.byte_index_of_char(self.cursor_chars);
        self.text.insert_str(byte_pos, s);
        self.cursor_chars += s.chars().count();
        self.last_activity = Instant::now();
    }

    pub fn backspace(&mut self) -> bool {
        if self.cursor_chars == 0 {
            return false;
        }
        let end = self.byte_index_of_char(self.cursor_chars);
        let start = self.byte_index_of_char(self.cursor_chars - 1);
        self.text.replace_range(start..end, "");
        self.cursor_chars -= 1;
        self.last_activity = Instant::now();
        true
    }

    pub fn delete(&mut self) -> bool {
        let total = self.text.chars().count();
        if self.cursor_chars >= total {
            return false;
        }
        let start = self.byte_index_of_char(self.cursor_chars);
        let end = self.byte_index_of_char(self.cursor_chars + 1);
        self.text.replace_range(start..end, "");
        self.last_activity = Instant::now();
        true
    }

    pub fn move_left(&mut self) {
        self.cursor_chars = self.cursor_chars.saturating_sub(1);
        self.last_activity = Instant::now();
    }

    pub fn move_right(&mut self) {
        let total = self.text.chars().count();
        self.cursor_chars = (self.cursor_chars + 1).min(total);
        self.last_activity = Instant::now();
    }

    pub fn move_home(&mut self) {
        self.cursor_chars = 0;
        self.last_activity = Instant::now();
    }

    pub fn move_end(&mut self) {
        self.cursor_chars = self.text.chars().count();
        self.last_activity = Instant::now();
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor_chars = 0;
        self.last_activity = Instant::now();
    }

    pub fn split_at_cursor(&self) -> (&str, &str) {
        let byte_pos = self.byte_index_of_char(self.cursor_chars);
        self.text.split_at(byte_pos)
    }
}

/// Render an authentic Haiku `BTextControl` with `HaikuControlLook::DrawTextControlBorder`
/// (2-layer inset 3D frame + `B_KEYBOARD_NAVIGATION_COLOR` focus ring) and 500 ms blinking caret.
pub fn renku_text_control(
    theme: &HaikuTheme,
    state: &TextInputState,
    placeholder: &str,
    font_size: f32,
    focused: bool,
    trailing: Option<Div>,
) -> Div {
    let outer_tl = tint_color(theme.panel_bg, B_DARKEN_1_TINT);
    let outer_br = tint_color(theme.panel_bg, B_LIGHTEN_MAX_TINT);
    let inner_border = if focused {
        theme.navigation_base
    } else {
        tint_color(theme.panel_bg, B_DARKEN_4_TINT)
    };
    let caret_visible = focused && state.caret_visible();
    let (before, after) = state.split_at_cursor();

    let field_content = if state.is_empty() {
        div()
            .flex_1()
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .child(
                div()
                    .w(px(1.5))
                    .h(px(font_size + 2.0))
                    .when(caret_visible, |c| c.bg(rgb(theme.doc_text)))
                    .mr(px(3.0)),
            )
            .child(
                div()
                    .whitespace_nowrap()
                    .pb(px(3.0))
                    .text_size(px(font_size - 1.0))
                    .text_color(rgb(tint_color(theme.doc_text, 0.52)))
                    .child(placeholder.to_string()),
            )
    } else {
        div()
            .flex_1()
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .child(
                div()
                    .whitespace_nowrap()
                    .pb(px(3.0))
                    .text_size(px(font_size))
                    .text_color(rgb(theme.doc_text))
                    .child(before.to_string()),
            )
            .child(
                div()
                    .w(px(1.5))
                    .h(px(font_size + 2.0))
                    .when(caret_visible, |c| c.bg(rgb(theme.doc_text)))
                    .mx(px(1.0)),
            )
            .when(!after.is_empty(), |row| {
                row.child(
                    div()
                        .whitespace_nowrap()
                        .pb(px(3.0))
                        .text_size(px(font_size))
                        .text_color(rgb(theme.doc_text))
                        .child(after.to_string()),
                )
            })
    };

    let mut inner = div()
        .size_full()
        .px(px(10.0))
        .bg(rgb(theme.doc_bg))
        .border_1()
        .border_color(rgb(inner_border))
        .rounded(px(1.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(field_content);

    if let Some(el) = trailing {
        inner = inner.child(el);
    }

    div()
        .w_full()
        .h(px((font_size + 22.0).ceil()))
        .border_t_1()
        .border_l_1()
        .border_color(rgb(outer_tl))
        .border_b_1()
        .border_r_1()
        .border_color(rgb(outer_br))
        .rounded(px(2.0))
        .child(inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supports_mid_string_cursor_editing_and_navigation() {
        let mut s = TextInputState::new("helo");
        s.move_left();
        s.insert_str("l");
        assert_eq!(s.text(), "hello");
        assert_eq!(s.cursor_char_index(), 4);

        s.move_home();
        assert_eq!(s.cursor_char_index(), 0);
        s.delete();
        assert_eq!(s.text(), "ello");

        s.move_end();
        s.backspace();
        assert_eq!(s.text(), "ell");
    }
}

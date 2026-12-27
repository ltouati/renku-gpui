// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic `BTextControl` / `BTextView` state & widget with:
//! - Full cursor editing (`Left`, `Right`, `Home`, `End`, `Backspace`, `Delete`, insert at cursor)
//! - 500 ms `BTextView::Pulse()` blinking caret (resets solid on any edit/move)
//! - Exact `HaikuControlLook::DrawTextControlBorder` 2-layer inset 3D border + focus ring

use crate::frame::{FrameColors, bevel_frame, recessed_outer_frame};
use crate::theme::{ControlState, HaikuTheme, tint_color};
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
        (self.last_activity.elapsed().as_millis() % 1000) < 650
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

    /// Overwrites the full allocated UTF-8 byte buffer with zeroes before
    /// releasing it so sensitive inputs (e.g. Wi-Fi passphrases) do not linger
    /// in heap memory or spare capacity after edits.
    pub fn zeroize_clear(&mut self) {
        let mut bytes = std::mem::take(&mut self.text).into_bytes();
        let cap = bytes.capacity();
        bytes.clear();
        bytes.resize(cap, 0);
        std::hint::black_box(bytes.as_slice());
        drop(bytes);
        self.cursor_chars = 0;
        self.last_activity = Instant::now();
    }

    pub fn delete_to_start(&mut self) -> bool {
        if self.cursor_chars == 0 {
            return false;
        }
        let end = self.byte_index_of_char(self.cursor_chars);
        self.text.replace_range(0..end, "");
        self.cursor_chars = 0;
        self.last_activity = Instant::now();
        true
    }

    pub fn delete_to_end(&mut self) -> bool {
        let total = self.text.chars().count();
        if self.cursor_chars >= total {
            return false;
        }
        let start = self.byte_index_of_char(self.cursor_chars);
        self.text.truncate(start);
        self.last_activity = Instant::now();
        true
    }

    pub fn delete_prev_word(&mut self) -> bool {
        if self.cursor_chars == 0 {
            return false;
        }
        let end = self.byte_index_of_char(self.cursor_chars);
        let prefix = &self.text[..end];
        let mut iter = prefix.char_indices().rev().peekable();
        let mut removed_chars = 0usize;
        let mut start = end;
        while let Some(&(idx, ch)) = iter.peek() {
            if !ch.is_whitespace() {
                break;
            }
            start = idx;
            removed_chars += 1;
            iter.next();
        }
        while let Some(&(idx, ch)) = iter.peek() {
            if ch.is_whitespace() {
                break;
            }
            start = idx;
            removed_chars += 1;
            iter.next();
        }
        if removed_chars == 0 {
            return false;
        }
        self.text.replace_range(start..end, "");
        self.cursor_chars = self.cursor_chars.saturating_sub(removed_chars);
        self.last_activity = Instant::now();
        true
    }

    /// Inserts pasted text normalized to a single line (newlines/tabs become
    /// single spaces; non-printable control characters are stripped).
    pub fn insert_sanitized_single_line(&mut self, s: &str) -> bool {
        let mut clean = String::with_capacity(s.len());
        let mut prev_space = false;
        for ch in s.chars() {
            if ch == '\r' || ch == '\n' || ch == '\t' {
                if !prev_space && !clean.is_empty() {
                    clean.push(' ');
                    prev_space = true;
                }
            } else if !ch.is_control() {
                clean.push(ch);
                prev_space = ch == ' ';
            }
        }
        let trimmed = clean.trim_end();
        if trimmed.is_empty() {
            return false;
        }
        self.insert_str(trimmed);
        true
    }

    pub fn split_at_cursor(&self) -> (&str, &str) {
        let byte_pos = self.byte_index_of_char(self.cursor_chars);
        self.text.split_at(byte_pos)
    }
}

/// Render an authentic Haiku `BTextControl` with `HaikuControlLook::DrawTextControlBorder`.
pub fn renku_text_control(
    theme: &HaikuTheme,
    state: &TextInputState,
    placeholder: &str,
    font_size: f32,
    focused: bool,
    trailing: Option<Div>,
) -> Div {
    let ctrl_state = if focused {
        ControlState::FOCUSED
    } else {
        ControlState::NORMAL
    };
    renku_text_control_with_state(theme, state, placeholder, font_size, ctrl_state, trailing)
}

/// Render an authentic Haiku `BTextControl` with full `ControlState` support
/// (normal, focused, disabled).
pub fn renku_text_control_with_state(
    theme: &HaikuTheme,
    state: &TextInputState,
    placeholder: &str,
    font_size: f32,
    ctrl_state: ControlState,
    trailing: Option<Div>,
) -> Div {
    let inner_colors = if !ctrl_state.enabled {
        FrameColors::uniform(0xb7b7b7)
    } else if ctrl_state.focused {
        FrameColors::uniform(theme.navigation_base)
    } else {
        FrameColors::new(0x818181, 0x858585)
    };
    let bg_col = if ctrl_state.enabled {
        theme.doc_bg
    } else {
        0xe9e9e9
    };
    let fg_col = if ctrl_state.enabled {
        theme.doc_text
    } else {
        tint_color(theme.panel_bg, 1.38)
    };
    let caret_visible = ctrl_state.enabled && ctrl_state.focused && state.caret_visible();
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
                    .w(px(1.0))
                    .h(px(font_size + 2.0))
                    .when(caret_visible, |c| c.bg(rgb(theme.doc_text)))
                    .mr(px(2.0)),
            )
            .child(
                div()
                    .whitespace_nowrap()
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
                    .text_size(px(font_size))
                    .text_color(rgb(fg_col))
                    .child(before.to_string()),
            )
            .child(
                div()
                    .w(px(1.0))
                    .h(px(font_size + 2.0))
                    .when(caret_visible, |c| c.bg(rgb(theme.doc_text)))
                    .mx(px(1.0)),
            )
            .when(!after.is_empty(), |row| {
                row.child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(font_size))
                        .text_color(rgb(fg_col))
                        .child(after.to_string()),
                )
            })
    };

    let mut inner = div()
        .size_full()
        .px(px(10.0))
        .bg(rgb(bg_col))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .text_color(rgb(fg_col))
        .child(field_content);

    if let Some(el) = trailing {
        inner = inner.child(el);
    }

    div()
        .w_full()
        .h(px((font_size + 14.0).ceil()))
        .child(recessed_outer_frame(
            theme,
            ctrl_state.enabled,
            bevel_frame(inner_colors, inner),
        ))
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

    #[test]
    fn text_input_handles_multibyte_utf8_boundaries_and_empty_noop() {
        let mut s = TextInputState::default();
        assert!(s.is_empty());
        assert!(!s.backspace());
        assert!(!s.delete());
        assert_eq!(s.split_at_cursor(), ("", ""));

        s.insert_str("café 🚀");
        assert_eq!(s.cursor_char_index(), 6);
        assert!(s.caret_visible());

        s.move_left();
        assert_eq!(s.split_at_cursor(), ("café ", "🚀"));
        assert!(s.delete());
        assert_eq!(s.text(), "café ");

        s.move_left();
        assert!(s.backspace());
        assert_eq!(s.text(), "caf ");
        s.clear();
        assert!(s.is_empty());
        assert_eq!(s.cursor_char_index(), 0);
    }

    #[test]
    fn text_control_builds_for_empty_populated_focused_disabled_and_trailing() {
        let t = HaikuTheme::default();
        let empty = TextInputState::new("");
        let filled = TextInputState::new("hello world");
        for state in [
            ControlState::NORMAL,
            ControlState::FOCUSED,
            ControlState::DISABLED,
        ] {
            let _ = renku_text_control_with_state(&t, &empty, "Search...", 12.0, state, None);
            let _ = renku_text_control_with_state(
                &t,
                &filled,
                "Search...",
                12.0,
                state,
                Some(div()),
            );
        }
        let _ = renku_text_control(&t, &filled, "", 12.0, true, None);
        let _ = renku_text_control(&t, &empty, "Hint", 12.0, false, None);
    }

    #[test]
    fn supports_word_line_deletes_and_single_line_sanitized_paste() {
        let mut s = TextInputState::new("alpha beta   gamma");
        assert!(s.delete_prev_word());
        assert_eq!(s.text(), "alpha beta   ");
        assert!(s.delete_prev_word());
        assert_eq!(s.text(), "alpha ");

        s.insert_str("delta epsilon");
        // Cursor at end; move left over "epsilon" (7 chars)
        for _ in 0..7 {
            s.move_left();
        }
        assert!(s.delete_to_end());
        assert_eq!(s.text(), "alpha delta ");
        assert!(!s.delete_to_end());

        s.move_left();
        assert!(s.delete_to_start());
        assert_eq!(s.text(), " ");
        assert!(!s.delete_to_start());

        s.clear();
        assert!(s.insert_sanitized_single_line("line1\r\nline2\t#336698\x07"));
        assert_eq!(s.text(), "line1 line2 #336698");
        assert!(!s.insert_sanitized_single_line("\r\n\x00"));

        let mut secret = TextInputState::new("super-secret-passphrase");
        secret.backspace();
        secret.zeroize_clear();
        assert!(secret.is_empty());
        assert_eq!(secret.cursor_char_index(), 0);
    }
}

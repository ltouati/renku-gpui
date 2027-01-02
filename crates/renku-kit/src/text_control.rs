// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BTextControl` / `BTextView` state & widgets with:
//! - Full cursor & selection editing (`Left`, `Right`, `Home`, `End`, word jump,
//!   `Shift` selection extension, double-click word select, triple-click select-all,
//!   proportional-font mouse click & drag selection via `WindowTextSystem::layout_line`)
//! - 500 ms `BTextView::Pulse()` blinking caret (solid on edit/move, hidden while
//!   text is selected, event-driven 0 Hz idle scheduling via `ensure_caret_blink`)
//! - Bounded Undo/Redo stack (`Alt+Z` / `Shift+Alt+Z` / `Ctrl+Z` / `Ctrl+Y`) with
//!   full buffer zeroization in `zeroize_clear`
//! - Native Haiku `BTextView::_ShowContextMenu` right-click dropdown
//!   (`Undo`, `Redo`, `Cut`, `Copy`, `Paste`, `Select all`)
//! - Exact `HaikuControlLook::DrawTextControlBorder` 2-layer inset 3D border + focus ring

use crate::frame::{FrameColors, bevel_frame, recessed_outer_frame};
use crate::menu::{MenuItem, renku_popup_menu_items};
use crate::theme::{ControlState, HaikuTheme, tint_color};
use gpui::{
    App, ClipboardItem, Context, CursorStyle, Div, ElementId, Hsla, InteractiveElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement,
    Stateful, Styled, Task, TextRun, Window, canvas, div, prelude::FluentBuilder, px, rgb,
};
use std::cell::Cell;
use std::fmt;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Native Haiku `BTextView::Pulse()` caret blink half-period (500,000 µs).
pub const CARET_BLINK_INTERVAL_MS: u64 = 500;

/// Small cushion added to the scheduled blink timer so minor OS wakeup jitter
/// never wakes up 1 ms before the 500 ms phase flip boundary.
const CARET_BLINK_JITTER_CUSHION_MS: u64 = 2;

/// Lightweight, single-timer 500 ms Haiku `BTextView::Pulse()` caret blink
/// state. Guarantees at most one active GPUI `Task` even under rapid keystroke
/// floods, cancels automatically on `disarm()` or drop (0 Hz idle CPU), and
/// clears pending state inside the timer callback so OS timer jitter can never
/// freeze blinking.
#[derive(Debug)]
pub struct CaretBlinkState {
    last_activity: Instant,
    blink_pending: Rc<Cell<bool>>,
    blink_task: Option<Task<()>>,
}

impl Clone for CaretBlinkState {
    fn clone(&self) -> Self {
        Self {
            last_activity: self.last_activity,
            blink_pending: Rc::new(Cell::new(false)),
            blink_task: None,
        }
    }
}

impl Default for CaretBlinkState {
    fn default() -> Self {
        Self::new()
    }
}

impl CaretBlinkState {
    pub fn new() -> Self {
        Self {
            last_activity: Instant::now(),
            blink_pending: Rc::new(Cell::new(false)),
            blink_task: None,
        }
    }

    /// Evaluates Haiku's 500 ms `BTextView::Pulse()` caret visibility at `elapsed_ms`.
    pub fn is_visible_at(&self, elapsed_ms: u128) -> bool {
        ((elapsed_ms / u128::from(CARET_BLINK_INTERVAL_MS)) % 2) == 0
    }

    pub fn is_visible(&self) -> bool {
        self.is_visible_at(self.last_activity.elapsed().as_millis())
    }

    /// Returns `true` while a blink flip timer is currently armed.
    pub fn is_timer_armed(&self) -> bool {
        self.blink_pending.get()
    }

    /// Computes remaining duration until strictly past the next 500 ms phase flip.
    pub fn next_blink_delay(&self) -> Duration {
        let elapsed_ms = self.last_activity.elapsed().as_millis();
        let interval = u128::from(CARET_BLINK_INTERVAL_MS);
        let cushion = u128::from(CARET_BLINK_JITTER_CUSHION_MS);
        let rem = (interval - (elapsed_ms % interval) + cushion)
            .clamp(16, interval + cushion) as u64;
        Duration::from_millis(rem)
    }

    /// Resets the blink phase to solid visible without spawning a duplicate
    /// timer task (at most one timer ever remains active under rapid typing).
    pub fn reset(&mut self) {
        self.last_activity = Instant::now();
    }

    /// Cancels any armed blink timer immediately (0 Hz idle CPU).
    pub fn disarm(&mut self) {
        self.blink_task = None;
        self.blink_pending.set(false);
    }

    /// Ensures a single event-driven timer is armed while `active` is true, or
    /// disarms immediately (0 Hz) when `active` is false.
    pub fn ensure<V: 'static>(&mut self, active: bool, cx: &mut Context<V>) {
        if !active {
            self.disarm();
            return;
        }
        if self.blink_pending.get() {
            return;
        }
        let delay = self.next_blink_delay();
        self.blink_pending.set(true);
        let pending = self.blink_pending.clone();
        self.blink_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            pending.set(false);
            let _ = this.update(cx, |_v, cx| {
                cx.notify();
            });
        }));
    }
}

/// Maximum undo snapshots retained per `TextInputState`.
const MAX_UNDO_HISTORY: usize = 64;

/// Context menu actions matching Haiku `BTextView::_ShowContextMenu`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextContextAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// Localizable labels for the native Haiku `BTextView` right-click context menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextContextMenuLabels {
    pub undo: String,
    pub redo: String,
    pub cut: String,
    pub copy: String,
    pub paste: String,
    pub select_all: String,
}

impl Default for TextContextMenuLabels {
    fn default() -> Self {
        Self {
            undo: "Undo".to_string(),
            redo: "Redo".to_string(),
            cut: "Cut".to_string(),
            copy: "Copy".to_string(),
            paste: "Paste".to_string(),
            select_all: "Select all".to_string(),
        }
    }
}

/// Outcome returned by [`TextInputState::handle_key_down`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextInputKeyResult {
    /// Key was not consumed by text editing (e.g. `Enter`, `Escape`, `Tab`, `Up`, `Down`).
    Ignored,
    /// Caret or selection moved (view should redraw; text unchanged).
    CursorMoved,
    /// Text content changed (view should redraw and propagate change).
    TextChanged,
}

fn zeroize_string(s: &mut String) {
    let mut bytes = std::mem::take(s).into_bytes();
    let cap = bytes.capacity();
    bytes.clear();
    bytes.resize(cap, 0);
    std::hint::black_box(bytes.as_slice());
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Measures the exact character index nearest to horizontal offset `rel_x` (relative
/// to the text origin) using GPUI's proportional-font `WindowTextSystem::layout_line`,
/// matching Haiku's `BTextView::OffsetAt(BPoint)`.
pub fn char_index_for_x(text: &str, font_size: f32, rel_x: f32, window: &Window) -> usize {
    if text.is_empty() || !rel_x.is_finite() || rel_x <= 0.0 {
        return 0;
    }
    let font = window.text_style().font();
    let run = TextRun {
        len: text.len(),
        font,
        color: Hsla::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let layout = window
        .text_system()
        .layout_line(text, px(font_size), &[run], None);
    let byte_idx = layout.closest_index_for_x(px(rel_x)).min(text.len());
    let safe_byte = text.floor_char_boundary(byte_idx);
    text[..safe_byte].chars().count()
}

pub struct TextInputState {
    text: String,
    masked: bool,
    cursor_chars: usize,
    selection_anchor: Option<usize>,
    undo_stack: Vec<(String, usize)>,
    redo_stack: Vec<(String, usize)>,
    blink: CaretBlinkState,
    dragging_selection: bool,
    context_menu_pos: Option<(f32, f32)>,
    text_origin_x: Rc<Cell<f32>>,
}

impl fmt::Debug for TextInputState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("TextInputState");
        if self.masked {
            s.field("text", &"[REDACTED]")
                .field("masked", &true)
                .field("char_count", &self.char_count());
        } else {
            s.field("text", &self.text)
                .field("masked", &false)
                .field("undo_len", &self.undo_stack.len())
                .field("redo_len", &self.redo_stack.len());
        }
        s.field("cursor_chars", &self.cursor_chars)
            .field("selection_anchor", &self.selection_anchor)
            .finish()
    }
}

impl Drop for TextInputState {
    fn drop(&mut self) {
        if self.masked {
            self.zeroize_clear();
        }
    }
}

impl Clone for TextInputState {
    fn clone(&self) -> Self {
        Self {
            text: self.text.clone(),
            masked: self.masked,
            cursor_chars: self.cursor_chars,
            selection_anchor: self.selection_anchor,
            undo_stack: self.undo_stack.clone(),
            redo_stack: self.redo_stack.clone(),
            blink: self.blink.clone(),
            dragging_selection: self.dragging_selection,
            context_menu_pos: self.context_menu_pos,
            text_origin_x: Rc::new(Cell::new(self.text_origin_x.get())),
        }
    }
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
            masked: false,
            cursor_chars,
            selection_anchor: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            blink: CaretBlinkState::new(),
            dragging_selection: false,
            context_menu_pos: None,
            text_origin_x: Rc::new(Cell::new(f32::NAN)),
        }
    }

    /// Creates a hardened password input state: redacts `Debug`, zeroizes on
    /// `Drop`, disables undo snapshots, blocks clipboard Copy/Cut and
    /// word-boundary jumps, and hit-tests against `•` bullet widths.
    pub fn new_password() -> Self {
        let mut s = Self::new("");
        s.masked = true;
        s
    }

    pub fn is_masked(&self) -> bool {
        self.masked
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn char_count(&self) -> usize {
        self.text.chars().count()
    }

    pub fn cursor_char_index(&self) -> usize {
        self.cursor_chars
    }

    pub fn has_selection(&self) -> bool {
        self.selection_anchor
            .is_some_and(|anchor| anchor != self.cursor_chars)
    }

    /// Returns ordered `(start_char, end_char)` when a non-empty selection is active.
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let anchor = self.selection_anchor?;
        if anchor == self.cursor_chars {
            return None;
        }
        let total = self.char_count();
        let a = anchor.min(total);
        let b = self.cursor_chars.min(total);
        if a < b { Some((a, b)) } else { Some((b, a)) }
    }

    pub fn selected_text(&self) -> &str {
        let Some((start, end)) = self.selection_range() else {
            return "";
        };
        let s = self.byte_index_of_char(start);
        let e = self.byte_index_of_char(end);
        &self.text[s..e]
    }

    /// Splits text into `(before, selected, after)` slices for rendering.
    /// When no selection is active, `selected` is `""` and `before`/`after` split at the caret.
    pub fn split_for_render(&self) -> (&str, &str, &str) {
        if let Some((start, end)) = self.selection_range() {
            let sb = self.byte_index_of_char(start);
            let eb = self.byte_index_of_char(end);
            (&self.text[..sb], &self.text[sb..eb], &self.text[eb..])
        } else {
            let (before, after) = self.split_at_cursor();
            (before, "", after)
        }
    }

    /// Returns masked (`•`) `(before, selected, after)` strings preserving exact
    /// cursor and selection character positions without exposing plaintext.
    pub fn split_masked_for_render(&self) -> (String, String, String) {
        let (before, selected, after) = self.split_for_render();
        (
            "•".repeat(before.chars().count()),
            "•".repeat(selected.chars().count()),
            "•".repeat(after.chars().count()),
        )
    }

    /// Evaluates Haiku's 500 ms `BTextView::Pulse()` caret visibility at `elapsed_ms`.
    pub fn caret_visible_at(&self, elapsed_ms: u128) -> bool {
        if self.has_selection() {
            return false;
        }
        self.blink.is_visible_at(elapsed_ms)
    }

    pub fn caret_visible(&self) -> bool {
        if self.has_selection() {
            return false;
        }
        self.blink.is_visible()
    }

    /// Computes remaining duration until strictly past the next 500 ms caret
    /// blink phase flip.
    pub fn next_blink_delay(&self) -> Duration {
        self.blink.next_blink_delay()
    }

    pub fn reset_caret_blink(&mut self) {
        self.blink.reset();
    }

    /// Schedules a single event-driven timer for the next 500 ms caret phase flip
    /// while `focused && !self.has_selection()`. Consumes 0 Hz when unfocused or
    /// when text is selected, and never spawns duplicate timers under rapid typing.
    pub fn ensure_caret_blink<V: 'static>(&mut self, focused: bool, cx: &mut Context<V>) {
        self.blink.ensure(focused && !self.has_selection(), cx);
    }

    fn byte_index_of_char(&self, char_idx: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(self.text.len())
    }

    fn push_undo_snapshot(&mut self) {
        if self.masked {
            return;
        }
        if self
            .undo_stack
            .last()
            .is_some_and(|(prev, _)| prev == &self.text)
        {
            return;
        }
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            let mut dropped = self.undo_stack.remove(0);
            zeroize_string(&mut dropped.0);
        }
        self.undo_stack.push((self.text.clone(), self.cursor_chars));
        for (mut s, _) in self.redo_stack.drain(..) {
            zeroize_string(&mut s);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some((prev_text, prev_cursor)) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack
            .push((std::mem::replace(&mut self.text, prev_text), self.cursor_chars));
        self.cursor_chars = prev_cursor.min(self.char_count());
        self.selection_anchor = None;
        self.reset_caret_blink();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some((next_text, next_cursor)) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack
            .push((std::mem::replace(&mut self.text, next_text), self.cursor_chars));
        self.cursor_chars = next_cursor.min(self.char_count());
        self.selection_anchor = None;
        self.reset_caret_blink();
        true
    }

    pub fn clear_selection(&mut self) {
        self.selection_anchor = None;
    }

    pub fn set_cursor(&mut self, char_idx: usize, extend_selection: bool) {
        let clamped = char_idx.min(self.char_count());
        if extend_selection {
            if self.selection_anchor.is_none() {
                self.selection_anchor = Some(self.cursor_chars);
            }
            self.cursor_chars = clamped;
            if self.selection_anchor == Some(self.cursor_chars) {
                self.selection_anchor = None;
            }
        } else {
            self.cursor_chars = clamped;
            self.selection_anchor = None;
        }
        self.reset_caret_blink();
    }

    pub fn select_range(&mut self, start_char: usize, end_char: usize) {
        let total = self.char_count();
        let s = start_char.min(total);
        let e = end_char.min(total);
        if s == e {
            self.cursor_chars = s;
            self.selection_anchor = None;
        } else {
            self.selection_anchor = Some(s);
            self.cursor_chars = e;
        }
        self.reset_caret_blink();
    }

    pub fn select_all(&mut self) {
        let total = self.char_count();
        if total == 0 {
            self.cursor_chars = 0;
            self.selection_anchor = None;
        } else {
            self.selection_anchor = Some(0);
            self.cursor_chars = total;
        }
        self.reset_caret_blink();
    }

    /// Selects the word (or whitespace/punctuation run) around `char_idx`,
    /// matching Haiku `BTextView` double-click selection.
    pub fn select_word_at(&mut self, char_idx: usize) {
        if self.masked {
            self.select_all();
            return;
        }
        let chars: Vec<char> = self.text.chars().collect();
        if chars.is_empty() {
            self.cursor_chars = 0;
            self.selection_anchor = None;
            return;
        }
        let idx = char_idx.min(chars.len().saturating_sub(1));
        let target = chars[idx];
        let class = |c: char| -> u8 {
            if c.is_whitespace() {
                0
            } else if is_word_char(c) {
                1
            } else {
                2
            }
        };
        let want = class(target);
        let mut start = idx;
        while start > 0 && class(chars[start - 1]) == want {
            start -= 1;
        }
        let mut end = idx + 1;
        while end < chars.len() && class(chars[end]) == want {
            end += 1;
        }
        self.select_range(start, end);
    }

    fn delete_selection_inner(&mut self) -> bool {
        let Some((start, end)) = self.selection_range() else {
            return false;
        };
        let sb = self.byte_index_of_char(start);
        let eb = self.byte_index_of_char(end);
        self.text.replace_range(sb..eb, "");
        self.cursor_chars = start;
        self.selection_anchor = None;
        true
    }

    pub fn delete_selection(&mut self) -> bool {
        if !self.has_selection() {
            return false;
        }
        self.push_undo_snapshot();
        self.delete_selection_inner();
        self.reset_caret_blink();
        true
    }

    pub fn copy(&self) -> Option<String> {
        if self.masked {
            return None;
        }
        let sel = self.selected_text();
        (!sel.is_empty()).then(|| sel.to_string())
    }

    pub fn cut(&mut self) -> Option<String> {
        if self.masked {
            return None;
        }
        let copied = self.copy()?;
        self.delete_selection();
        Some(copied)
    }

    pub fn insert_str(&mut self, s: &str) {
        if s.is_empty() && !self.has_selection() {
            return;
        }
        self.push_undo_snapshot();
        self.delete_selection_inner();
        let byte_pos = self.byte_index_of_char(self.cursor_chars);
        self.text.insert_str(byte_pos, s);
        self.cursor_chars += s.chars().count();
        self.reset_caret_blink();
    }

    pub fn backspace(&mut self) -> bool {
        if self.has_selection() {
            return self.delete_selection();
        }
        if self.cursor_chars == 0 {
            return false;
        }
        self.push_undo_snapshot();
        let end = self.byte_index_of_char(self.cursor_chars);
        let start = self.byte_index_of_char(self.cursor_chars - 1);
        self.text.replace_range(start..end, "");
        self.cursor_chars -= 1;
        self.reset_caret_blink();
        true
    }

    pub fn delete(&mut self) -> bool {
        if self.has_selection() {
            return self.delete_selection();
        }
        let total = self.char_count();
        if self.cursor_chars >= total {
            return false;
        }
        self.push_undo_snapshot();
        let start = self.byte_index_of_char(self.cursor_chars);
        let end = self.byte_index_of_char(self.cursor_chars + 1);
        self.text.replace_range(start..end, "");
        self.reset_caret_blink();
        true
    }

    pub fn move_left(&mut self) {
        self.move_left_with_shift(false);
    }

    pub fn move_left_with_shift(&mut self, shift: bool) {
        if !shift && let Some((start, _)) = self.selection_range() {
            self.set_cursor(start, false);
            return;
        }
        let next = self.cursor_chars.saturating_sub(1);
        self.set_cursor(next, shift);
    }

    pub fn move_right(&mut self) {
        self.move_right_with_shift(false);
    }

    pub fn move_right_with_shift(&mut self, shift: bool) {
        if !shift && let Some((_, end)) = self.selection_range() {
            self.set_cursor(end, false);
            return;
        }
        let total = self.char_count();
        let next = (self.cursor_chars + 1).min(total);
        self.set_cursor(next, shift);
    }

    pub fn move_home(&mut self) {
        self.move_home_with_shift(false);
    }

    pub fn move_home_with_shift(&mut self, shift: bool) {
        self.set_cursor(0, shift);
    }

    pub fn move_end(&mut self) {
        self.move_end_with_shift(false);
    }

    pub fn move_end_with_shift(&mut self, shift: bool) {
        let total = self.char_count();
        self.set_cursor(total, shift);
    }

    pub fn move_word_left(&mut self, shift: bool) {
        if self.masked {
            self.move_home_with_shift(shift);
            return;
        }
        let chars: Vec<char> = self.text.chars().collect();
        let mut idx = self.cursor_chars.min(chars.len());
        while idx > 0 && !is_word_char(chars[idx - 1]) {
            idx -= 1;
        }
        while idx > 0 && is_word_char(chars[idx - 1]) {
            idx -= 1;
        }
        self.set_cursor(idx, shift);
    }

    pub fn move_word_right(&mut self, shift: bool) {
        if self.masked {
            self.move_end_with_shift(shift);
            return;
        }
        let chars: Vec<char> = self.text.chars().collect();
        let len = chars.len();
        let mut idx = self.cursor_chars.min(len);
        while idx < len && is_word_char(chars[idx]) {
            idx += 1;
        }
        while idx < len && !is_word_char(chars[idx]) {
            idx += 1;
        }
        self.set_cursor(idx, shift);
    }

    pub fn clear(&mut self) {
        if !self.text.is_empty() {
            self.push_undo_snapshot();
        }
        self.text.clear();
        self.cursor_chars = 0;
        self.selection_anchor = None;
        self.reset_caret_blink();
    }

    /// Overwrites the full allocated UTF-8 byte buffer (including undo/redo
    /// history) with zeroes before releasing it so sensitive inputs (e.g.
    /// Wi-Fi passphrases or passwords) do not linger in heap memory.
    pub fn zeroize_clear(&mut self) {
        zeroize_string(&mut self.text);
        for (mut s, _) in self.undo_stack.drain(..) {
            zeroize_string(&mut s);
        }
        for (mut s, _) in self.redo_stack.drain(..) {
            zeroize_string(&mut s);
        }
        self.cursor_chars = 0;
        self.selection_anchor = None;
        self.dragging_selection = false;
        self.context_menu_pos = None;
        self.reset_caret_blink();
    }

    pub fn delete_to_start(&mut self) -> bool {
        if self.has_selection() {
            return self.delete_selection();
        }
        if self.cursor_chars == 0 {
            return false;
        }
        self.push_undo_snapshot();
        let end = self.byte_index_of_char(self.cursor_chars);
        self.text.replace_range(0..end, "");
        self.cursor_chars = 0;
        self.reset_caret_blink();
        true
    }

    pub fn delete_to_end(&mut self) -> bool {
        if self.has_selection() {
            return self.delete_selection();
        }
        let total = self.char_count();
        if self.cursor_chars >= total {
            return false;
        }
        self.push_undo_snapshot();
        let start = self.byte_index_of_char(self.cursor_chars);
        self.text.truncate(start);
        self.reset_caret_blink();
        true
    }

    pub fn delete_prev_word(&mut self) -> bool {
        if self.masked {
            return self.delete_to_start();
        }
        if self.has_selection() {
            return self.delete_selection();
        }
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
        self.push_undo_snapshot();
        self.text.replace_range(start..end, "");
        self.cursor_chars = self.cursor_chars.saturating_sub(removed_chars);
        self.reset_caret_blink();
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

    pub fn context_menu_pos(&self) -> Option<(f32, f32)> {
        self.context_menu_pos
    }

    pub fn open_context_menu(&mut self, x: f32, y: f32) {
        if x.is_finite() && y.is_finite() {
            self.context_menu_pos = Some((x.max(4.0), y.max(4.0)));
        }
    }

    pub fn close_context_menu(&mut self) {
        self.context_menu_pos = None;
    }

    pub fn is_dragging_selection(&self) -> bool {
        self.dragging_selection
    }

    /// Builds the exact native Haiku `BTextView::_ShowContextMenu` item list
    /// (`Undo`, `Redo`, `---`, `Cut`, `Copy`, `Paste`, `---`, `Select all`).
    pub fn context_menu_items(
        &self,
        editable: bool,
        has_clipboard: bool,
        labels: &TextContextMenuLabels,
    ) -> Vec<(MenuItem, Option<TextContextAction>)> {
        let has_sel = self.has_selection();
        let all_selected = self
            .selection_range()
            .is_some_and(|(s, e)| s == 0 && e == self.char_count());
        vec![
            (
                MenuItem::action(&labels.undo)
                    .with_shortcut("Alt+Z")
                    .with_enabled(editable && self.can_undo()),
                Some(TextContextAction::Undo),
            ),
            (
                MenuItem::action(&labels.redo)
                    .with_shortcut("Shift+Alt+Z")
                    .with_enabled(editable && self.can_redo()),
                Some(TextContextAction::Redo),
            ),
            (MenuItem::Separator, None),
            (
                MenuItem::action(&labels.cut)
                    .with_shortcut("Alt+X")
                    .with_enabled(editable && has_sel && !self.masked),
                Some(TextContextAction::Cut),
            ),
            (
                MenuItem::action(&labels.copy)
                    .with_shortcut("Alt+C")
                    .with_enabled(has_sel && !self.masked),
                Some(TextContextAction::Copy),
            ),
            (
                MenuItem::action(&labels.paste)
                    .with_shortcut("Alt+V")
                    .with_enabled(editable && has_clipboard),
                Some(TextContextAction::Paste),
            ),
            (MenuItem::Separator, None),
            (
                MenuItem::action(&labels.select_all)
                    .with_shortcut("Alt+A")
                    .with_enabled(!self.is_empty() && !all_selected),
                Some(TextContextAction::SelectAll),
            ),
        ]
    }

    /// Applies a context menu action, returning `(text_changed, optional_clipboard_write)`.
    pub fn apply_context_action(
        &mut self,
        action: TextContextAction,
        clipboard_text: Option<&str>,
    ) -> (bool, Option<String>) {
        self.context_menu_pos = None;
        match action {
            TextContextAction::Undo => (self.undo(), None),
            TextContextAction::Redo => (self.redo(), None),
            TextContextAction::Cut => match self.cut() {
                Some(s) => (true, Some(s)),
                None => (false, None),
            },
            TextContextAction::Copy => (false, self.copy()),
            TextContextAction::Paste => {
                let changed = clipboard_text
                    .is_some_and(|t| self.insert_sanitized_single_line(t));
                (changed, None)
            }
            TextContextAction::SelectAll => {
                self.select_all();
                (false, None)
            }
        }
    }

    fn hit_test_x(&self, font_size: f32, rel_x: f32, window: &Window) -> usize {
        if self.masked {
            let bullets = "•".repeat(self.char_count());
            char_index_for_x(&bullets, font_size, rel_x, window)
        } else {
            char_index_for_x(&self.text, font_size, rel_x, window)
        }
    }

    /// Handles left-click caret placement, `Shift+Click` selection extension,
    /// double-click word selection, triple-click select-all, and drag-select start.
    pub fn handle_mouse_down(&mut self, ev: &MouseDownEvent, font_size: f32, window: &Window) {
        self.context_menu_pos = None;
        let mx: f32 = ev.position.x.into();
        let origin_x = self.text_origin_x.get();
        let idx = if origin_x.is_finite() && mx.is_finite() {
            self.hit_test_x(font_size, mx - origin_x, window)
        } else {
            self.char_count()
        };

        match ev.click_count {
            c if c >= 3 => {
                self.select_all();
                self.dragging_selection = false;
            }
            2 => {
                self.select_word_at(idx);
                self.dragging_selection = false;
            }
            _ => {
                self.set_cursor(idx, ev.modifiers.shift);
                self.dragging_selection = true;
            }
        }
    }

    /// Extends drag selection while left button is held. Returns `true` if cursor/selection changed.
    pub fn handle_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        font_size: f32,
        window: &Window,
    ) -> bool {
        if !self.dragging_selection {
            return false;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.dragging_selection = false;
            return false;
        }
        let mx: f32 = ev.position.x.into();
        let origin_x = self.text_origin_x.get();
        if !(origin_x.is_finite() && mx.is_finite()) {
            return false;
        }
        let idx = self.hit_test_x(font_size, mx - origin_x, window);
        if idx == self.cursor_chars {
            return false;
        }
        self.set_cursor(idx, true);
        true
    }

    pub fn handle_mouse_up(&mut self) {
        self.dragging_selection = false;
    }

    /// Unified native Haiku keyboard handler for single-line `BTextControl` inputs
    /// (`Left`/`Right`/`Home`/`End`, `Shift` selection, `Ctrl/Alt` word jumps,
    /// `Alt/Ctrl + A/C/X/V/Z`, `Shift+Alt+Z`/`Ctrl+Y`, `Backspace`/`Delete`, and typing).
    pub fn handle_key_down(&mut self, ev: &KeyDownEvent, cx: &mut App) -> TextInputKeyResult {
        let key = ev.keystroke.key.as_str();
        let mods = &ev.keystroke.modifiers;
        let cmd_mod = mods.alt || mods.control || mods.platform;

        if cmd_mod {
            match key {
                "a" => {
                    self.select_all();
                    return TextInputKeyResult::CursorMoved;
                }
                "c" => {
                    if let Some(txt) = self.copy() {
                        cx.write_to_clipboard(ClipboardItem::new_string(txt));
                    }
                    return TextInputKeyResult::CursorMoved;
                }
                "x" => {
                    if let Some(txt) = self.cut() {
                        cx.write_to_clipboard(ClipboardItem::new_string(txt));
                        return TextInputKeyResult::TextChanged;
                    }
                    return TextInputKeyResult::CursorMoved;
                }
                "v" => {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(txt) = item.text()
                        && self.insert_sanitized_single_line(&txt)
                    {
                        return TextInputKeyResult::TextChanged;
                    }
                    return TextInputKeyResult::CursorMoved;
                }
                "z" if mods.shift => {
                    return if self.redo() {
                        TextInputKeyResult::TextChanged
                    } else {
                        TextInputKeyResult::CursorMoved
                    };
                }
                "z" => {
                    return if self.undo() {
                        TextInputKeyResult::TextChanged
                    } else {
                        TextInputKeyResult::CursorMoved
                    };
                }
                "y" => {
                    return if self.redo() {
                        TextInputKeyResult::TextChanged
                    } else {
                        TextInputKeyResult::CursorMoved
                    };
                }
                "left" => {
                    self.move_word_left(mods.shift);
                    return TextInputKeyResult::CursorMoved;
                }
                "right" => {
                    self.move_word_right(mods.shift);
                    return TextInputKeyResult::CursorMoved;
                }
                "u" if mods.control => {
                    return if self.delete_to_start() {
                        TextInputKeyResult::TextChanged
                    } else {
                        TextInputKeyResult::CursorMoved
                    };
                }
                "k" if mods.control => {
                    return if self.delete_to_end() {
                        TextInputKeyResult::TextChanged
                    } else {
                        TextInputKeyResult::CursorMoved
                    };
                }
                "w" if mods.control => {
                    return if self.delete_prev_word() {
                        TextInputKeyResult::TextChanged
                    } else {
                        TextInputKeyResult::CursorMoved
                    };
                }
                _ => return TextInputKeyResult::Ignored,
            }
        }

        match key {
            "left" => {
                self.move_left_with_shift(mods.shift);
                TextInputKeyResult::CursorMoved
            }
            "right" => {
                self.move_right_with_shift(mods.shift);
                TextInputKeyResult::CursorMoved
            }
            "home" => {
                self.move_home_with_shift(mods.shift);
                TextInputKeyResult::CursorMoved
            }
            "end" => {
                self.move_end_with_shift(mods.shift);
                TextInputKeyResult::CursorMoved
            }
            "backspace" => {
                if self.backspace() {
                    TextInputKeyResult::TextChanged
                } else {
                    TextInputKeyResult::CursorMoved
                }
            }
            "delete" => {
                if self.delete() {
                    TextInputKeyResult::TextChanged
                } else {
                    TextInputKeyResult::CursorMoved
                }
            }
            "enter" | "return" | "escape" | "up" | "down" | "pageup" | "pagedown" | "tab" => {
                TextInputKeyResult::Ignored
            }
            _ => {
                if let Some(ch) = ev.keystroke.key_char.as_deref()
                    && !ch.is_empty()
                    && ch.chars().all(|c| !c.is_control())
                {
                    self.insert_str(ch);
                    TextInputKeyResult::TextChanged
                } else {
                    TextInputKeyResult::Ignored
                }
            }
        }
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
/// (normal, focused, disabled), blinking caret, and native selection highlight.
pub fn renku_text_control_with_state(
    theme: &HaikuTheme,
    state: &TextInputState,
    placeholder: &str,
    font_size: f32,
    ctrl_state: ControlState,
    trailing: Option<Div>,
) -> Div {
    render_text_control_inner(
        theme,
        state,
        placeholder,
        font_size,
        ctrl_state,
        trailing,
        false,
    )
}

/// Render an authentic Haiku masked password `BTextControl` with `•` bullets,
/// 500 ms blinking caret, native selection highlight, and focus ring.
pub fn renku_password_control(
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
    renku_password_control_with_state(theme, state, placeholder, font_size, ctrl_state, trailing)
}

/// Render an authentic Haiku masked password `BTextControl` with full
/// `ControlState` support (normal, focused, disabled) and 500 ms blinking caret.
pub fn renku_password_control_with_state(
    theme: &HaikuTheme,
    state: &TextInputState,
    placeholder: &str,
    font_size: f32,
    ctrl_state: ControlState,
    trailing: Option<Div>,
) -> Div {
    render_text_control_inner(
        theme,
        state,
        placeholder,
        font_size,
        ctrl_state,
        trailing,
        true,
    )
}

fn render_text_control_inner(
    theme: &HaikuTheme,
    state: &TextInputState,
    placeholder: &str,
    font_size: f32,
    ctrl_state: ControlState,
    trailing: Option<Div>,
    masked: bool,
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
    let has_sel = ctrl_state.enabled && ctrl_state.focused && state.has_selection();
    let caret_visible =
        ctrl_state.enabled && ctrl_state.focused && !has_sel && state.caret_visible();
    let (before, selected, after) = if masked {
        state.split_masked_for_render()
    } else {
        let (b, s, a) = state.split_for_render();
        (b.to_string(), s.to_string(), a.to_string())
    };
    let origin_slot = state.text_origin_x.clone();

    let origin_tracker = canvas(
        move |bounds, _w, _cx| {
            let x: f32 = bounds.origin.x.into();
            origin_slot.set(x);
        },
        |_bounds, (), _w, _cx| {},
    )
    .absolute()
    .inset_0();

    let field_content = if state.is_empty() {
        div()
            .flex_1()
            .min_w_0()
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .child(origin_tracker)
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(1.5))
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
    } else if has_sel {
        div()
            .flex_1()
            .min_w_0()
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .child(origin_tracker)
            .when(!before.is_empty(), |row| {
                row.child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(font_size))
                        .text_color(rgb(fg_col))
                        .child(before),
                )
            })
            .child(
                div()
                    .whitespace_nowrap()
                    .bg(rgb(theme.list_selected_bg))
                    .text_size(px(font_size))
                    .text_color(rgb(theme.list_selected_text))
                    .child(selected),
            )
            .when(!after.is_empty(), |row| {
                row.child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(font_size))
                        .text_color(rgb(fg_col))
                        .child(after),
                )
            })
    } else {
        div()
            .flex_1()
            .min_w_0()
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .child(origin_tracker)
            .when(!before.is_empty(), |row| {
                row.child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(font_size))
                        .text_color(rgb(fg_col))
                        .child(before),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(1.5))
                    .h(px(font_size + 2.0))
                    .when(caret_visible, |c| c.bg(rgb(theme.doc_text))),
            )
            .when(!after.is_empty(), |row| {
                row.child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(font_size))
                        .text_color(rgb(fg_col))
                        .child(after),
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
        .when(ctrl_state.enabled, |d| d.cursor(CursorStyle::IBeam))
        .child(recessed_outer_frame(
            theme,
            ctrl_state.enabled,
            bevel_frame(inner_colors, inner),
        ))
}

/// Interactive Haiku `BTextControl` wiring left-click/drag/double/triple-click
/// selection and right-click context menu opening cleanly onto `renku_text_control_with_state`.
#[allow(clippy::too_many_arguments)]
pub fn renku_text_control_interactive<FL, FM, FU, FR>(
    id: impl Into<ElementId>,
    theme: &HaikuTheme,
    state: &TextInputState,
    placeholder: &str,
    font_size: f32,
    ctrl_state: ControlState,
    trailing: Option<Div>,
    on_left_down: FL,
    on_mouse_move: FM,
    on_left_up: FU,
    on_right_down: FR,
) -> Stateful<Div>
where
    FL: Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    FM: Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static,
    FU: Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
    FR: Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
{
    let base = renku_text_control_with_state(theme, state, placeholder, font_size, ctrl_state, trailing);
    let mut wrap = div().id(id).w_full().child(base);
    if ctrl_state.enabled {
        wrap = wrap
            .on_mouse_down(MouseButton::Left, on_left_down)
            .on_mouse_move(on_mouse_move)
            .on_mouse_up(MouseButton::Left, on_left_up)
            .on_mouse_down(MouseButton::Right, on_right_down);
    }
    wrap
}

/// Renders the native Haiku `BTextView::_ShowContextMenu` dropdown popup with an
/// occluding dismiss backdrop when `state.context_menu_pos()` is `Some((x, y))`.
#[allow(clippy::too_many_arguments)]
pub fn renku_text_context_menu<FD, FA>(
    theme: &HaikuTheme,
    state: &TextInputState,
    editable: bool,
    has_clipboard: bool,
    labels: &TextContextMenuLabels,
    on_dismiss: FD,
    on_action: FA,
) -> Option<Div>
where
    FD: Fn(&MouseDownEvent, &mut Window, &mut App) + Clone + 'static,
    FA: Fn(TextContextAction, &mut Window, &mut App) + Clone + 'static,
{
    let (x, y) = state.context_menu_pos()?;
    let pairs = state.context_menu_items(editable, has_clipboard, labels);
    let items: Vec<MenuItem> = pairs.iter().map(|(m, _)| m.clone()).collect();
    let actions: Vec<Option<TextContextAction>> = pairs.into_iter().map(|(_, a)| a).collect();
    let dismiss_r = on_dismiss.clone();
    let width = (theme.plain_font_size * 15.5).clamp(176.0, 260.0);

    Some(
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("renku-text-ctx-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, on_dismiss)
                    .on_mouse_down(MouseButton::Right, dismiss_r),
            )
            .child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .child(renku_popup_menu_items(
                        theme,
                        &items,
                        None,
                        width,
                        move |idx, _ev, window, cx| {
                            if let Some(Some(act)) = actions.get(idx).copied() {
                                on_action(act, window, cx);
                            }
                        },
                    )),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_menu_enabled(item: &MenuItem) -> bool {
        match item {
            MenuItem::Action { enabled, .. } | MenuItem::Submenu { enabled, .. } => *enabled,
            MenuItem::Separator => false,
        }
    }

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
        let mut filled = TextInputState::new("hello world");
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
        filled.select_range(0, 5);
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

    #[test]
    fn supports_selection_word_select_and_selection_replacement() {
        let mut s = TextInputState::new("Hello RenkuOS world");
        assert!(!s.has_selection());
        assert_eq!(s.split_for_render(), ("Hello RenkuOS world", "", ""));

        // Shift+Left selects trailing characters
        for _ in 0..5 {
            s.move_left_with_shift(true);
        }
        assert!(s.has_selection());
        assert_eq!(s.selected_text(), "world");
        assert_eq!(s.split_for_render(), ("Hello RenkuOS ", "world", ""));
        // Haiku BTextView hides blinking caret while a selection is active
        assert!(!s.caret_visible());

        // Typing replaces active selection
        s.insert_str("Haiku");
        assert_eq!(s.text(), "Hello RenkuOS Haiku");
        assert!(!s.has_selection());
        assert!(s.caret_visible());

        // Double-click word selection
        s.select_word_at(8); // inside "RenkuOS"
        assert_eq!(s.selected_text(), "RenkuOS");

        // Non-shift Left collapses selection to start
        s.move_left();
        assert!(!s.has_selection());
        assert_eq!(s.cursor_char_index(), 6);

        // Select all & Cut/Copy
        s.select_all();
        assert_eq!(s.selected_text(), "Hello RenkuOS Haiku");
        assert_eq!(s.copy().as_deref(), Some("Hello RenkuOS Haiku"));
        assert_eq!(s.cut().as_deref(), Some("Hello RenkuOS Haiku"));
        assert!(s.is_empty());
    }

    #[test]
    fn supports_word_navigation_and_undo_redo_with_secret_zeroize() {
        let mut s = TextInputState::new("one two three");
        s.move_word_left(false);
        assert_eq!(s.cursor_char_index(), 8); // start of "three"
        s.move_word_left(true);
        assert_eq!(s.selected_text(), "two ");
        s.insert_str("TWO ");
        assert_eq!(s.text(), "one TWO three");

        assert!(s.can_undo());
        assert!(!s.can_redo());
        assert!(s.undo());
        assert_eq!(s.text(), "one two three");
        assert!(s.can_redo());
        assert!(s.redo());
        assert_eq!(s.text(), "one TWO three");

        // zeroize_clear must wipe undo/redo history too
        s.zeroize_clear();
        assert!(!s.can_undo());
        assert!(!s.can_redo());
    }

    #[test]
    fn haiku_context_menu_items_and_actions_match_btextview_rules() {
        let mut s = TextInputState::new("RenkuOS");
        let labels = TextContextMenuLabels::default();

        // No undo, no selection, clipboard empty
        let items = s.context_menu_items(true, false, &labels);
        assert_eq!(items.len(), 8); // Undo, Redo, Sep, Cut, Copy, Paste, Sep, Select all
        assert!(!is_menu_enabled(&items[0].0)); // Undo
        assert!(!is_menu_enabled(&items[1].0)); // Redo
        assert!(!is_menu_enabled(&items[3].0)); // Cut
        assert!(!is_menu_enabled(&items[4].0)); // Copy
        assert!(!is_menu_enabled(&items[5].0)); // Paste
        assert!(is_menu_enabled(&items[7].0)); // Select all

        // Select all via context menu -> Cut/Copy enabled, Select all disabled
        let (changed, clip) = s.apply_context_action(TextContextAction::SelectAll, None);
        assert!(!changed);
        assert!(clip.is_none());
        let items2 = s.context_menu_items(true, true, &labels);
        assert!(is_menu_enabled(&items2[3].0)); // Cut
        assert!(is_menu_enabled(&items2[4].0)); // Copy
        assert!(is_menu_enabled(&items2[5].0)); // Paste
        assert!(!is_menu_enabled(&items2[7].0)); // Select all (already all selected)

        // Cut via context menu copies text and empties input
        let (changed, clip) = s.apply_context_action(TextContextAction::Cut, None);
        assert!(changed);
        assert_eq!(clip.as_deref(), Some("RenkuOS"));
        assert!(s.is_empty());

        // Paste via context menu inserts sanitized single line
        let (changed, _) = s.apply_context_action(TextContextAction::Paste, Some("Haiku\nOS"));
        assert!(changed);
        assert_eq!(s.text(), "Haiku OS");

        // Undo via context menu restores previous state
        let (changed, _) = s.apply_context_action(TextContextAction::Undo, None);
        assert!(changed);
        assert!(s.is_empty());

        // Context menu renders cleanly when opened
        s.open_context_menu(24.0, 48.0);
        let t = HaikuTheme::default();
        assert!(renku_text_context_menu(&t, &s, true, true, &labels, |_, _, _| {}, |_, _, _| {}).is_some());
    }

    #[test]
    fn caret_blink_follows_haiku_500ms_pulse_cadence() {
        let mut blink = CaretBlinkState::new();
        assert!(blink.is_visible_at(0));
        assert!(blink.is_visible_at(499));
        assert!(!blink.is_visible_at(500));
        assert!(!blink.is_visible_at(999));
        assert!(blink.is_visible_at(1000));

        // Resetting on rapid typing does NOT clear `blink_pending`, preventing
        // unbounded timer task floods, while `disarm()` clears it immediately.
        blink.blink_pending.set(true);
        let cloned = blink.clone();
        assert!(!cloned.is_timer_armed());
        blink.reset();
        assert!(blink.is_timer_armed());
        assert!(blink.is_visible());
        blink.disarm();
        assert!(!blink.is_timer_armed());

        // `next_blink_delay` includes a small positive cushion past the 500 ms flip.
        let delay = blink.next_blink_delay();
        assert!(delay >= Duration::from_millis(16));
        assert!(
            delay <= Duration::from_millis(CARET_BLINK_INTERVAL_MS + CARET_BLINK_JITTER_CUSHION_MS)
        );
    }

    #[test]
    fn password_control_masks_text_preserves_cursor_and_selection_and_blinks() {
        let mut s = TextInputState::new_password();
        s.insert_str("héllo world");
        assert!(s.is_masked());
        // Debug never leaks plaintext password.
        let dbg = format!("{s:?}");
        assert!(!dbg.contains("héllo") && !dbg.contains("world"));
        assert!(dbg.contains("[REDACTED]"));
        // Undo history is disabled for passwords.
        assert!(!s.can_undo());

        s.move_left();
        s.move_left();
        assert_eq!(
            s.split_masked_for_render(),
            ("•••••••••".to_string(), String::new(), "••".to_string())
        );

        s.move_left_with_shift(true);
        assert_eq!(
            s.split_masked_for_render(),
            ("••••••••".to_string(), "•".to_string(), "••".to_string())
        );
        assert!(!s.caret_visible());
        // Copy and Cut are blocked on password fields.
        assert!(s.copy().is_none());
        assert!(s.cut().is_none());
        // Double-click word select treats password as opaque whole token.
        s.select_word_at(2);
        assert_eq!(s.selection_range(), Some((0, 11)));
        // Context menu disables Copy and Cut on masked inputs.
        let labels = TextContextMenuLabels::default();
        let items = s.context_menu_items(true, true, &labels);
        assert!(items.iter().all(|(item, act)| {
            !matches!(act, Some(TextContextAction::Copy | TextContextAction::Cut))
                || matches!(item, MenuItem::Action { enabled: false, .. })
        }));

        s.move_right();
        assert!(s.caret_visible());

        let t = HaikuTheme::default();
        let _ = renku_password_control(&t, &s, "Password", 12.0, true, None);
        let _ = renku_password_control_with_state(
            &t,
            &TextInputState::new_password(),
            "Password",
            12.0,
            ControlState::FOCUSED,
            None,
        );
        let _ = renku_password_control_with_state(
            &t,
            &s,
            "Password",
            12.0,
            ControlState::DISABLED,
            None,
        );
    }
}

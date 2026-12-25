// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BAlert` modal dialog with left icon stripe, bold title,
//! body message, and up to 3 action buttons.

use crate::button::{ButtonStyle, renku_button};
use crate::theme::{B_DARKEN_1_TINT, B_DARKEN_3_TINT, B_LIGHTEN_MAX_TINT, HaikuTheme, tint_color};
use gpui::{Div, MouseDownEvent, ParentElement, Styled, Window, div, px, rgb, rgba};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertType {
    Empty,
    Info,
    Idea,
    Warning,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertState {
    pub visible: bool,
    pub alert_type: AlertType,
    pub title: String,
    pub message: String,
    pub buttons: Vec<String>,
    pub default_button: usize,
    pub last_result: Option<usize>,
}

impl AlertState {
    pub fn new(
        alert_type: AlertType,
        title: impl Into<String>,
        message: impl Into<String>,
        buttons: Vec<String>,
    ) -> Self {
        let default_button = buttons.len().saturating_sub(1);
        Self {
            visible: false,
            alert_type,
            title: title.into(),
            message: message.into(),
            buttons,
            default_button,
            last_result: None,
        }
    }

    pub fn show(&mut self) {
        self.visible = true;
        self.last_result = None;
    }

    pub fn dismiss(&mut self, button_index: usize) {
        self.visible = false;
        self.last_result = Some(button_index);
    }

    pub fn cancel(&mut self) {
        self.dismiss(0);
    }

    pub fn confirm_default(&mut self) {
        self.dismiss(self.default_button);
    }
}

/// Renders an authentic Haiku `BAlert` dialog card (with the classic left
/// vertical tinted icon stripe, bold title, message, and bottom-right action row)
/// centered inside a dimmed modal overlay.
pub fn renku_alert_modal<F>(theme: &HaikuTheme, state: &AlertState, on_button: F) -> Div
where
    F: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let m = theme.metrics();
    let stripe_bg = tint_color(theme.panel_bg, B_DARKEN_1_TINT);
    let border = tint_color(theme.panel_bg, B_DARKEN_3_TINT);
    let inner_hi = tint_color(theme.panel_bg, B_LIGHTEN_MAX_TINT);

    let (badge_bg, badge_fg, badge_glyph) = match state.alert_type {
        AlertType::Empty => (stripe_bg, theme.panel_text, ""),
        AlertType::Info => (0x336698, 0xffffff, "i"),
        AlertType::Idea => (0xd9a300, 0x000000, "*"),
        AlertType::Warning => (0xe6a100, 0x000000, "!"),
        AlertType::Stop => (0xc83232, 0xffffff, "X"),
    };

    let mut btn_row = div()
        .w_full()
        .pt(px(m.item_spacing))
        .flex()
        .flex_row()
        .items_center()
        .justify_end()
        .gap(px(m.label_spacing));

    for (idx, label) in state.buttons.iter().enumerate() {
        let style = if idx == state.default_button {
            ButtonStyle::Default
        } else {
            ButtonStyle::Standard
        };
        let cb = on_button.clone();
        btn_row = btn_row.child(renku_button(theme, label.clone(), style, move |ev, w, cx| {
            cb(idx, ev, w, cx);
        }));
    }

    let stripe = div()
        .w(px(36.0))
        .bg(rgb(stripe_bg))
        .pt(px(14.0))
        .flex()
        .flex_col()
        .items_end()
        .child(if state.alert_type != AlertType::Empty {
            div()
                .mr(px(-14.0))
                .w(px(28.0))
                .h(px(28.0))
                .rounded(px(14.0))
                .bg(rgb(badge_bg))
                .border_1()
                .border_color(rgb(tint_color(badge_bg, 1.35)))
                .pb(px(2.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(m.plain_font))
                .text_color(rgb(badge_fg))
                .child(badge_glyph)
        } else {
            div()
        });

    let dialog_w = (m.plain_font * 31.0).max(480.0);
    let mut right_col = div()
        .flex_1()
        .min_w(px(0.0))
        .pl(px(24.0))
        .pr(px(m.window_spacing))
        .py(px(m.window_spacing))
        .flex()
        .flex_col()
        .gap(px(m.label_spacing));

    if !state.title.is_empty() {
        right_col = right_col.child(
            div()
                .w_full()
                .text_size(px(m.plain_font))
                .text_color(rgb(theme.panel_text))
                .child(state.title.clone()),
        );
    }
    right_col = right_col
        .child(
            div()
                .w_full()
                .text_size(px(m.plain_font))
                .text_color(rgb(theme.panel_text))
                .child(state.message.clone()),
        )
        .child(btn_row);

    // Classic Haiku double-beveled modal window frame with subtle outer shadow
    let dialog = div()
        .pb(px(4.0))
        .pr(px(4.0))
        .bg(rgba(0x00000024))
        .rounded(px(3.0))
        .child(
            div()
                .w(px(dialog_w))
                .bg(rgb(tint_color(theme.panel_bg, 0.72)))
                .p(px(3.0))
                .border_1()
                .border_color(rgb(border))
                .rounded(px(2.0))
                .child(
                    div()
                        .w_full()
                        .bg(rgb(theme.panel_bg))
                        .border_1()
                        .border_color(rgb(tint_color(theme.panel_bg, 1.25)))
                        .overflow_hidden()
                        .child(
                            div()
                                .w_full()
                                .border_t_1()
                                .border_l_1()
                                .border_color(rgb(inner_hi))
                                .flex()
                                .flex_row()
                                .child(stripe)
                                .child(right_col),
                        ),
                ),
        );

    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(dialog)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alert_show_confirm_and_cancel_lifecycle() {
        let mut alert = AlertState::new(
            AlertType::Warning,
            "Discard unsaved changes?",
            "Your edits will be lost if you close this window.",
            vec!["Cancel".into(), "Discard".into()],
        );
        assert!(!alert.visible);
        assert_eq!(alert.default_button, 1);

        alert.show();
        assert!(alert.visible);
        assert_eq!(alert.last_result, None);

        alert.confirm_default();
        assert!(!alert.visible);
        assert_eq!(alert.last_result, Some(1));

        alert.show();
        alert.cancel();
        assert!(!alert.visible);
        assert_eq!(alert.last_result, Some(0));
    }
}

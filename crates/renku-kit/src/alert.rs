// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BAlert` modal dialog with left icon stripe, bold title,
//! body message, and up to 3 action buttons.

use crate::animation::{Edge, Motion, RenkuAnimateExt, Transition, ms};
use crate::button::{ButtonStyle, renku_button};
use crate::theme::{
    B_DARKEN_1_TINT, B_DARKEN_3_TINT, B_LIGHTEN_MAX_TINT, HaikuTheme, load_system_icon, tint_color,
};
use gpui::{
    Div, ElementId, InteractiveElement, MouseDownEvent, ParentElement, Styled, Window, div, img, px,
    rgb, rgba,
};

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
/// centered inside a full-window overlay.
pub fn renku_alert_modal<F>(theme: &HaikuTheme, state: &AlertState, on_button: F) -> Div
where
    F: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let dialog = build_alert_dialog(theme, state, on_button);
    div()
        .absolute()
        .inset_0()
        .pt(px(80.0))
        .flex()
        .items_start()
        .justify_center()
        .child(dialog)
}

fn build_alert_dialog<F>(theme: &HaikuTheme, state: &AlertState, on_button: F) -> Div
where
    F: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let m = theme.metrics();
    let stripe_bg = tint_color(theme.panel_bg, B_DARKEN_1_TINT);
    let border = tint_color(theme.panel_bg, B_DARKEN_3_TINT);
    let inner_hi = tint_color(theme.panel_bg, B_LIGHTEN_MAX_TINT);

    let icon_name = match state.alert_type {
        AlertType::Empty => None,
        AlertType::Info => Some("dialog-information"),
        AlertType::Idea => Some("dialog-idea"),
        AlertType::Warning => Some("dialog-warning"),
        AlertType::Stop => Some("dialog-error"),
    };
    let icon_sz = (32.0 * (m.plain_font / 12.0).max(1.0)).round() as u32;
    let icon_f = icon_sz as f32;
    let native_icon = icon_name.and_then(|name| load_system_icon(name, icon_sz));

    let mut btn_row = div()
        .w_full()
        .pt(px(10.0))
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

    let stripe_w = (icon_f * 0.85).round().max(36.0);
    let stripe = div()
        .w(px(stripe_w))
        .bg(rgb(stripe_bg))
        .pt(px(12.0))
        .flex()
        .flex_col()
        .items_end()
        .child(if let Some(icon_img) = native_icon {
            div()
                .mr(px(-(icon_f * 0.45).round()))
                .w(px(icon_f))
                .h(px(icon_f))
                .child(img(icon_img).w(px(icon_f)).h(px(icon_f)))
        } else {
            div()
        });

    let dialog_w = (m.plain_font * 28.8).round().max(440.0);
    let mut right_col = div()
        .flex_1()
        .min_w(px(0.0))
        .pl(px((icon_f * 0.65).round().max(24.0)))
        .pr(px(14.0))
        .py(px(11.0))
        .flex()
        .flex_col()
        .gap(px(6.0));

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
    div()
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
        )
}

/// Animated macOS-sheet variant of [`renku_alert_modal`]: blocks pointer
/// events behind the modal via `.occlude()`, fades in a subtle backdrop scrim
/// over 160 ms, and slides only the dialog card down with `Motion::snappy()`.
pub fn renku_alert_modal_animated<F>(
    id: impl Into<ElementId>,
    theme: &HaikuTheme,
    state: &AlertState,
    on_button: F,
) -> Div
where
    F: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let base_id: ElementId = id.into();
    let dialog = build_alert_dialog(theme, state, on_button);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .child(
            div()
                .absolute()
                .inset_0()
                .bg(rgba(0x0000001c))
                .with_appear_transition(
                    (base_id.clone(), "scrim"),
                    Transition::opacity(),
                    Motion::ease_out(ms(160)),
                ),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .pt(px(80.0))
                .flex()
                .items_start()
                .justify_center()
                .child(dialog.with_appear_transition(
                    (base_id, "card"),
                    Transition::move_edge(Edge::Top, 16.0).combined(Transition::opacity()),
                    Motion::snappy(),
                )),
        )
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

    #[test]
    fn alert_empty_buttons_and_all_alert_types_render_cleanly() {
        let mut empty = AlertState::new(AlertType::Empty, "", "Bare notice", vec![]);
        assert_eq!(empty.default_button, 0);
        empty.show();
        empty.dismiss(2);
        assert_eq!(empty.last_result, Some(2));
        assert!(!empty.visible);

        let t = HaikuTheme::default();
        for kind in [
            AlertType::Empty,
            AlertType::Info,
            AlertType::Idea,
            AlertType::Warning,
            AlertType::Stop,
        ] {
            let st = AlertState::new(kind, "Title", "Body text", vec!["Cancel".into(), "OK".into()]);
            let _ = renku_alert_modal(&t, &st, |_, _, _, _| {});
        }
    }
}

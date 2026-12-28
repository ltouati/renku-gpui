// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Reusable RenkuOS / Haiku custom modal dialog primitive (`renku_dialog_modal`
//! and `renku_dialog_modal_animated`) supporting arbitrary GPUI body content
//! (inputs, PIN digit boxes, forms), inline validation errors, `.occlude()`
//! pointer blocking, and native `renku_button` footer actions.

use crate::animation::{Edge, Motion, RenkuAnimateExt, Transition, ms};
use crate::button::{ButtonStyle, renku_button_with_state};
use crate::theme::{
    B_DARKEN_3_TINT, B_LIGHTEN_MAX_TINT, ControlState, HaikuTheme, lerp_color, tint_color,
};
use gpui::{
    Div, ElementId, FontWeight, InteractiveElement, IntoElement, MouseDownEvent, ParentElement,
    Styled, Window, div, px, rgb, rgba,
};

pub const DIALOG_DEFAULT_WIDTH: f32 = 360.0;
pub const DIALOG_MIN_WIDTH: f32 = 260.0;
pub const DIALOG_MAX_WIDTH: f32 = 720.0;

/// Footer action button specification for a [`DialogSpec`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogAction {
    pub label: String,
    pub style: ButtonStyle,
    pub enabled: bool,
}

impl DialogAction {
    pub fn standard(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            style: ButtonStyle::Standard,
            enabled: true,
        }
    }

    pub fn default_action(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            style: ButtonStyle::Default,
            enabled: true,
        }
    }

    pub fn primary(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            style: ButtonStyle::Primary,
            enabled: true,
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// Configuration for a custom modal dialog rendered by [`renku_dialog_modal`]
/// or [`renku_dialog_modal_animated`].
#[derive(Debug, Clone, PartialEq)]
pub struct DialogSpec {
    pub title: String,
    pub subtitle: Option<String>,
    pub error: Option<String>,
    pub width: f32,
    pub actions: Vec<DialogAction>,
}

impl DialogSpec {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            subtitle: None,
            error: None,
            width: DIALOG_DEFAULT_WIDTH,
            actions: Vec::new(),
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        let s = subtitle.into();
        self.subtitle = (!s.is_empty()).then_some(s);
        self
    }

    pub fn error(mut self, error: Option<String>) -> Self {
        self.error = error.filter(|s| !s.is_empty());
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = sanitize_dialog_width(width);
        self
    }

    pub fn action(mut self, action: DialogAction) -> Self {
        self.actions.push(action);
        self
    }

    pub fn clamped_width(&self) -> f32 {
        sanitize_dialog_width(self.width)
    }
}

fn sanitize_dialog_width(width: f32) -> f32 {
    if !width.is_finite() {
        return DIALOG_DEFAULT_WIDTH;
    }
    width.clamp(DIALOG_MIN_WIDTH, DIALOG_MAX_WIDTH)
}

fn dialog_subtitle_color(theme: &HaikuTheme) -> u32 {
    lerp_color(theme.panel_text, theme.panel_bg, 0.35)
}

fn build_dialog_card<F>(
    theme: &HaikuTheme,
    spec: &DialogSpec,
    body: impl IntoElement,
    on_action: F,
) -> Div
where
    F: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let m = theme.metrics();
    let dark = theme.is_dark();
    let card_bg = theme.panel_bg;
    let border = tint_color(theme.panel_bg, B_DARKEN_3_TINT);
    let inner_hi = tint_color(theme.panel_bg, B_LIGHTEN_MAX_TINT);
    let muted = dialog_subtitle_color(theme);
    let (err_bg, err_fg, err_border) = if dark {
        (0x3a1c20, 0xff7b84, 0xd64550)
    } else {
        (0xfdecee, 0xb42318, 0xd92d20)
    };

    let mut content = div()
        .w_full()
        .min_w(px(0.0))
        .p(px(18.0))
        .flex()
        .flex_col()
        .gap(px(14.0));

    if !spec.title.is_empty() || spec.subtitle.is_some() {
        let mut header = div().w_full().min_w(px(0.0)).flex().flex_col().gap(px(4.0));
        if !spec.title.is_empty() {
            header = header.child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .text_size(px((m.plain_font + 2.0).max(14.0)))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.panel_text))
                    .child(spec.title.clone()),
            );
        }
        if let Some(sub) = &spec.subtitle {
            header = header.child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .text_size(px(m.sub_font))
                    .text_color(rgb(muted))
                    .child(sub.clone()),
            );
        }
        content = content.child(header);
    }

    content = content.child(body);

    if let Some(err) = &spec.error {
        content = content.child(
            div()
                .w_full()
                .min_w(px(0.0))
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(6.0))
                .bg(rgb(err_bg))
                .border_1()
                .border_color(rgb(err_border))
                .text_size(px(m.sub_font))
                .text_color(rgb(err_fg))
                .child(err.clone()),
        );
    }

    if !spec.actions.is_empty() {
        let mut footer = div()
            .w_full()
            .pt(px(4.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap(px(m.label_spacing));

        for (idx, action) in spec.actions.iter().enumerate() {
            let cb = on_action.clone();
            let ctrl_state = if action.enabled {
                ControlState::NORMAL
            } else {
                ControlState::DISABLED
            };
            let is_enabled = action.enabled;
            footer = footer.child(renku_button_with_state(
                theme,
                action.label.clone(),
                action.style,
                ctrl_state,
                move |ev, w, cx| {
                    if is_enabled {
                        cb(idx, ev, w, cx);
                    }
                },
            ));
        }
        content = content.child(footer);
    }

    let font_scale = (m.plain_font / 12.0).max(1.0);
    let dialog_w = (spec.clamped_width() * font_scale)
        .round()
        .clamp(DIALOG_MIN_WIDTH, DIALOG_MAX_WIDTH);
    div()
        .max_w_full()
        .max_h_full()
        .pb(px(4.0))
        .pr(px(4.0))
        .bg(rgba(0x0000002e))
        .rounded(px(10.0))
        .child(
            div()
                .w(px(dialog_w))
                .max_w_full()
                .bg(rgb(card_bg))
                .border_1()
                .border_color(rgb(border))
                .rounded(px(10.0))
                .overflow_hidden()
                .child(
                    div()
                        .w_full()
                        .border_t_1()
                        .border_l_1()
                        .border_color(rgb(inner_hi))
                        .rounded(px(9.0))
                        .child(content),
                ),
        )
}

/// Renders a custom modal dialog with arbitrary `body` content centered inside
/// a full-window `.occlude()` overlay.
pub fn renku_dialog_modal<F>(
    theme: &HaikuTheme,
    spec: &DialogSpec,
    body: impl IntoElement,
    on_action: F,
) -> Div
where
    F: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let card = build_dialog_card(theme, spec, body, on_action);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgba(0x00000058))
        .flex()
        .items_center()
        .justify_center()
        .p(px(16.0))
        .child(card)
}

/// Animated macOS/RenkuOS sheet variant of [`renku_dialog_modal`]: blocks
/// pointer events behind the dialog via `.occlude()`, fades in a backdrop scrim
/// over 160 ms, and slides the dialog card smoothly with `Motion::snappy()`.
pub fn renku_dialog_modal_animated<F>(
    id: impl Into<ElementId>,
    theme: &HaikuTheme,
    spec: &DialogSpec,
    body: impl IntoElement,
    on_action: F,
) -> Div
where
    F: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let base_id: ElementId = id.into();
    let card = build_dialog_card(theme, spec, body, on_action);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .child(
            div()
                .absolute()
                .inset_0()
                .bg(rgba(0x00000058))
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
                .p(px(16.0))
                .flex()
                .items_center()
                .justify_center()
                .child(card.with_appear_transition(
                    (base_id, "card"),
                    Transition::move_edge(Edge::Top, 14.0).combined(Transition::opacity()),
                    Motion::snappy(),
                )),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_dialog_width_against_non_finite_and_extreme_values() {
        assert_eq!(DialogSpec::new("T").clamped_width(), DIALOG_DEFAULT_WIDTH);
        assert_eq!(DialogSpec::new("T").width(f32::NAN).clamped_width(), DIALOG_DEFAULT_WIDTH);
        assert_eq!(
            DialogSpec::new("T").width(f32::INFINITY).clamped_width(),
            DIALOG_DEFAULT_WIDTH
        );
        assert_eq!(DialogSpec::new("T").width(10.0).clamped_width(), DIALOG_MIN_WIDTH);
        assert_eq!(DialogSpec::new("T").width(9999.0).clamped_width(), DIALOG_MAX_WIDTH);
        assert_eq!(DialogSpec::new("T").width(400.0).clamped_width(), 400.0);
    }

    #[test]
    fn renders_custom_dialog_static_and_animated_in_light_and_dark_themes() {
        let spec = DialogSpec::new("Enter AirPlay PIN")
            .subtitle("Enter the 4-digit code shown on Bureau")
            .error(Some("Incorrect PIN — please try again.".into()))
            .width(340.0)
            .action(DialogAction::standard("Cancel"))
            .action(DialogAction::primary("Pair").with_enabled(false));

        for theme in [HaikuTheme::light(), HaikuTheme::dark()] {
            let sub_col = dialog_subtitle_color(&theme);
            let title_lum = crate::theme::relative_luminance(theme.panel_text);
            let sub_lum = crate::theme::relative_luminance(sub_col);
            let bg_lum = crate::theme::relative_luminance(theme.panel_bg);
            // Subtitle luminance must lie strictly between title and panel background in both themes.
            assert!(
                (sub_lum - bg_lum).abs() < (title_lum - bg_lum).abs(),
                "subtitle must be muted toward panel_bg (dark={})",
                theme.is_dark()
            );

            let _ = renku_dialog_modal(&theme, &spec, div().child("1 2 3 4"), |_, _, _, _| {});
            let _ = renku_dialog_modal_animated(
                "test-pin-dialog",
                &theme,
                &spec,
                div().child("1 2 3 4"),
                |_, _, _, _| {},
            );
        }
    }
}

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BAboutWindow` (`AboutWindow.h`) layout:
//! classic left stripe with application icon, bold title + version,
//! copyright notice, description, authors/credits, and Close button.

use crate::button::{ButtonStyle, renku_button};
use crate::controls::renku_separator;
use crate::theme::{HaikuTheme, tint_color};
use gpui::{
    Div, FontWeight, IntoElement, MouseDownEvent, ParentElement, Styled, Window, div, px, rgb,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AboutInfo {
    pub app_name: String,
    pub version: String,
    pub copyright: String,
    pub description: String,
    pub authors: Vec<String>,
}

impl AboutInfo {
    pub fn new(app_name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            app_name: app_name.into(),
            version: version.into(),
            copyright: String::new(),
            description: String::new(),
            authors: Vec::new(),
        }
    }

    pub fn with_copyright(mut self, copyright: impl Into<String>) -> Self {
        self.copyright = copyright.into();
        self
    }

    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    pub fn with_authors(mut self, authors: Vec<String>) -> Self {
        self.authors = authors;
        self
    }
}

/// Renders an authentic Haiku `BAboutWindow` panel (DRY-composed with
/// `renku_button` and `renku_separator`).
pub fn renku_about_window<I, F>(
    theme: &HaikuTheme,
    info: &AboutInfo,
    icon: Option<I>,
    on_close: F,
) -> Div
where
    I: IntoElement,
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let stripe_bg = tint_color(theme.panel_bg, 1.12);

    let mut stripe = div()
        .w(px(54.0))
        .h_full()
        .flex_shrink_0()
        .bg(rgb(stripe_bg))
        .pt(px(16.0))
        .flex()
        .flex_col()
        .items_center();
    if let Some(ic) = icon {
        stripe = stripe.child(ic);
    }

    let mut body = div()
        .flex_1()
        .h_full()
        .p(px(m.window_spacing))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_baseline()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(m.plain_font + 4.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.panel_text))
                        .child(info.app_name.clone()),
                )
                .child(
                    div()
                        .text_size(px(m.sub_font))
                        .text_color(rgb(tint_color(theme.panel_text, 0.55)))
                        .child(info.version.clone()),
                ),
        );

    if !info.copyright.is_empty() {
        body = body.child(
            div()
                .text_size(px(m.sub_font))
                .text_color(rgb(theme.panel_text))
                .child(info.copyright.clone()),
        );
    }

    if !info.description.is_empty() {
        body = body.child(
            div()
                .text_size(px(m.plain_font))
                .text_color(rgb(theme.panel_text))
                .child(info.description.clone()),
        );
    }

    if !info.authors.is_empty() {
        body = body.child(renku_separator(theme)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(m.sub_font))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.panel_text))
                        .child("Written by:"),
                )
                .children(info.authors.iter().map(|a| {
                    div()
                        .pl(px(10.0))
                        .text_size(px(m.sub_font))
                        .text_color(rgb(theme.panel_text))
                        .child(a.clone())
                })),
        );
    }

    body = body.child(div().flex_1()).child(
        div()
            .w_full()
            .flex()
            .flex_row()
            .justify_end()
            .child(renku_button(theme, "Close", ButtonStyle::Default, on_close)),
    );

    div()
        .w(px(420.0))
        .min_h(px(220.0))
        .bg(rgb(theme.panel_bg))
        .border_1()
        .border_color(rgb(tint_color(theme.panel_bg, 1.38)))
        .flex()
        .flex_row()
        .child(stripe)
        .child(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_info_builder_populates_fields() {
        let info = AboutInfo::new("Spotlight", "0.1.0")
            .with_copyright("Copyright 2026 RenkuOS")
            .with_description("Instant BFS search launcher.")
            .with_authors(vec!["RenkuOS Contributors".into()]);
        assert_eq!(info.app_name, "Spotlight");
        assert_eq!(info.version, "0.1.0");
        assert_eq!(info.authors.len(), 1);
    }

    #[test]
    fn about_window_builds_for_minimal_and_complete_metadata() {
        let t = HaikuTheme::default();
        let minimal = AboutInfo::new("Minimal", "1.0");
        let _ = renku_about_window::<Div, _>(&t, &minimal, None, |_, _, _| {});

        let full = AboutInfo::new("Gallery", "0.2.0")
            .with_copyright("Copyright 2026")
            .with_description("Interface Kit showcase")
            .with_authors(vec!["Alice".into(), "Bob".into()]);
        let _ = renku_about_window(&t, &full, Some(div()), |_, _, _| {});
    }
}

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BMenuField` and `BPopUpMenu` matching
//! `HaikuControlLook::DrawMenuFieldBackground`, `DrawMenuBackground`, and
//! `DrawMenuItemBackground`.

use crate::controls::{ArrowDirection, renku_arrow};
use crate::theme::{
    B_DARKEN_1_TINT, B_DARKEN_3_TINT, B_LIGHTEN_MAX_TINT, HaikuTheme, lerp_color, tint_color,
};
use gpui::{
    Div, InteractiveElement, MouseButton, MouseDownEvent, ParentElement, Styled, Window, div, px,
    rgb,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuItem {
    Action { label: String, enabled: bool },
    Separator,
}

impl MenuItem {
    pub fn action(label: impl Into<String>) -> Self {
        Self::Action {
            label: label.into(),
            enabled: true,
        }
    }

    pub fn disabled(label: impl Into<String>) -> Self {
        Self::Action {
            label: label.into(),
            enabled: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuFieldState {
    pub items: Vec<MenuItem>,
    pub selected: usize,
    pub open: bool,
}

impl MenuFieldState {
    pub fn new(items: Vec<MenuItem>) -> Self {
        Self {
            items,
            selected: 0,
            open: false,
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn select(&mut self, index: usize) -> bool {
        match self.items.get(index) {
            Some(MenuItem::Action { enabled: true, .. }) => {
                self.selected = index;
                self.open = false;
                true
            }
            _ => false,
        }
    }

    pub fn selected_label(&self) -> &str {
        match self.items.get(self.selected) {
            Some(MenuItem::Action { label, .. }) => label.as_str(),
            _ => "",
        }
    }
}

/// Renders an authentic Haiku `BMenuField` (optional left label + beveled selector
/// with right-hand dropdown indicator) plus its inline `BPopUpMenu` when open.
pub fn renku_menu_field<FT, FS>(
    theme: &HaikuTheme,
    label: Option<&str>,
    state: &MenuFieldState,
    min_width_px: f32,
    on_toggle: FT,
    on_select: FS,
) -> Div
where
    FT: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    FS: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let m = theme.metrics();
    let border = tint_color(theme.panel_bg, 1.30);
    let inner_hi = tint_color(theme.control_bg, B_LIGHTEN_MAX_TINT);
    let inner_sh = tint_color(theme.control_bg, B_DARKEN_1_TINT);
    let arrow_col = tint_color(theme.control_text, 0.72);
    let field_h = (m.plain_font + 16.0).ceil();

    let mut row = div().flex().flex_row().items_start().gap(px(m.label_spacing));

    if let Some(lbl) = label {
        row = row.child(
            div()
                .h(px(field_h))
                .flex()
                .items_center()
                .text_size(px(m.plain_font))
                .text_color(rgb(theme.panel_text))
                .child(lbl.to_string()),
        );
    }

    let surf_top = tint_color(theme.control_bg, 0.70);
    let surf_bot = tint_color(theme.control_bg, 1.03);
    let grad = div()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .children((0..8).map(move |row| {
            let t = row as f32 / 7.0;
            div()
                .w_full()
                .flex_1()
                .bg(rgb(lerp_color(surf_top, surf_bot, t)))
        }));

    let button_box = div()
        .w(px(min_width_px))
        .h(px(field_h))
        .relative()
        .overflow_hidden()
        .border_1()
        .border_color(rgb(border))
        .rounded(px(3.0))
        .on_mouse_down(MouseButton::Left, on_toggle)
        .child(grad)
        .child(
            div()
                .size_full()
                .relative()
                .border_t_1()
                .border_l_1()
                .border_color(rgb(inner_hi))
                .flex()
                .flex_row()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .px(px(10.0))
                        .text_size(px(m.plain_font))
                        .text_color(rgb(theme.control_text))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(state.selected_label().to_string()),
                )
                .child(div().w(px(1.0)).h_full().bg(rgb(inner_sh)))
                .child(
                    div()
                        .w(px(18.0))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(renku_arrow(ArrowDirection::Down, arrow_col)),
                ),
        );

    let mut col = div().flex().flex_col().gap(px(2.0)).child(button_box);
    if state.open {
        col = col.child(renku_popup_menu(theme, state, min_width_px, on_select));
    }

    row.child(col)
}

/// Renders an authentic Haiku `BPopUpMenu` panel matching `DrawMenuBackground`
/// and `DrawMenuItemBackground`.
pub fn renku_popup_menu<FS>(
    theme: &HaikuTheme,
    state: &MenuFieldState,
    width_px: f32,
    on_select: FS,
) -> Div
where
    FS: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let m = theme.metrics();
    let menu_bg = tint_color(theme.panel_bg, 0.92);
    let menu_border = tint_color(theme.panel_bg, B_DARKEN_3_TINT);
    let bevel_hi = tint_color(menu_bg, 0.60);
    let sep_col = tint_color(menu_bg, 1.20);
    let item_h = (m.plain_font + 10.0).ceil();

    let mut list = div()
        .w(px(width_px))
        .bg(rgb(menu_bg))
        .border_1()
        .border_color(rgb(menu_border))
        .rounded(px(2.0))
        .child(
            div()
                .w_full()
                .border_t_1()
                .border_l_1()
                .border_color(rgb(bevel_hi))
                .py(px(3.0))
                .flex()
                .flex_col()
                .children(state.items.iter().enumerate().map(|(idx, item)| match item {
                    MenuItem::Separator => div()
                        .w_full()
                        .py(px(3.0))
                        .px(px(6.0))
                        .child(div().w_full().h(px(1.0)).bg(rgb(sep_col))),
                    MenuItem::Action { label, enabled } => {
                        let is_selected = idx == state.selected;
                        let bg = if is_selected {
                            theme.list_selected_bg
                        } else {
                            menu_bg
                        };
                        let fg = if !enabled {
                            tint_color(theme.panel_text, 0.45)
                        } else if is_selected {
                            theme.list_selected_text
                        } else {
                            theme.panel_text
                        };
                        let cb = on_select.clone();
                        let row = div()
                            .w_full()
                            .h(px(item_h))
                            .px(px(8.0))
                            .bg(rgb(bg))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .w(px(14.0))
                                    .pb(px(2.0))
                                    .text_size(px(m.sub_font))
                                    .text_color(rgb(theme.control_mark))
                                    .child(if is_selected { "*" } else { "" }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .pb(px(2.0))
                                    .text_size(px(m.plain_font))
                                    .text_color(rgb(fg))
                                    .whitespace_nowrap()
                                    .child(label.clone()),
                            );
                        if *enabled {
                            row.on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                                cb(idx, ev, window, cx);
                            })
                        } else {
                            row
                        }
                    }
                })),
        );
    list = list.flex().flex_col();
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_field_selects_only_enabled_actions_and_closes_popup() {
        let mut mf = MenuFieldState::new(vec![
            MenuItem::action("Standard (1x)"),
            MenuItem::action("HiDPI (2x)"),
            MenuItem::Separator,
            MenuItem::disabled("Experimental (3x)"),
        ]);
        assert_eq!(mf.selected_label(), "Standard (1x)");
        assert!(!mf.open);

        mf.toggle();
        assert!(mf.open);

        // Separator and disabled items cannot be selected
        assert!(!mf.select(2));
        assert!(!mf.select(3));
        assert_eq!(mf.selected, 0);
        assert!(mf.open);

        // Enabled action selects and closes popup
        assert!(mf.select(1));
        assert_eq!(mf.selected, 1);
        assert_eq!(mf.selected_label(), "HiDPI (2x)");
        assert!(!mf.open);
    }
}

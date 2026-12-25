// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BMenuBar` matching `HaikuControlLook::DrawMenuBarBackground`
//! and `DrawMenuItemBackground`.

use crate::frame::{haiku_gradient_layer, haiku_vertical_gradient};
use crate::menu::{MenuFieldState, MenuItem, renku_popup_menu};
use crate::theme::{HaikuTheme, tint_color};
use gpui::{
    Div, InteractiveElement, MouseButton, MouseDownEvent, ParentElement, Styled, Window, div, px,
    rgb,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopMenu {
    pub title: String,
    pub items: Vec<MenuItem>,
}

impl TopMenu {
    pub fn new(title: impl Into<String>, items: Vec<MenuItem>) -> Self {
        Self {
            title: title.into(),
            items,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuBarState {
    pub menus: Vec<TopMenu>,
    pub open_menu: Option<usize>,
}

impl MenuBarState {
    pub fn new(menus: Vec<TopMenu>) -> Self {
        Self {
            menus,
            open_menu: None,
        }
    }

    pub fn toggle(&mut self, index: usize) {
        if index >= self.menus.len() {
            return;
        }
        if self.open_menu == Some(index) {
            self.open_menu = None;
        } else {
            self.open_menu = Some(index);
        }
    }

    pub fn close(&mut self) {
        self.open_menu = None;
    }

    pub fn hover_switch(&mut self, index: usize) {
        if self.open_menu.is_some() && index < self.menus.len() {
            self.open_menu = Some(index);
        }
    }
}

/// Renders an authentic Haiku `BMenuBar` matching `HaikuControlLook::DrawMenuBarBackground`:
/// top bevel `0.50`, left bevel `0.70`, bottom/right bevel `1.08`, linear gradient `0.69 -> 1.03`,
/// and `B_MENU_SELECTED_BACKGROUND_COLOR` highlight for the active menu.
pub fn renku_menu_bar<FT, FS>(
    theme: &HaikuTheme,
    state: &MenuBarState,
    on_toggle_menu: FT,
    on_select_item: FS,
) -> Div
where
    FT: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
    FS: Fn(usize, usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let m = theme.metrics();
    let base = theme.panel_bg;
    let bevel_top = tint_color(base, 0.50);
    let bevel_bot = tint_color(base, 1.08);
    let grad_top = tint_color(base, 0.69);
    let grad_bot = tint_color(base, 1.03);
    let bar_h = (m.plain_font + 10.0).ceil();

    let rows = (bar_h as usize).saturating_sub(2).max(1);
    let grad = haiku_gradient_layer(haiku_vertical_gradient(
        &[(grad_top, 0.0), (grad_bot, 255.0)],
        rows,
    ));

    let mut items_row = div()
        .size_full()
        .relative()
        .px(px(4.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0));

    for (menu_idx, menu) in state.menus.iter().enumerate() {
        let is_open = state.open_menu == Some(menu_idx);
        let toggle_cb = on_toggle_menu.clone();
        let select_cb = on_select_item.clone();

        let mut item_el = div()
            .h_full()
            .px(px(10.0))
            .flex()
            .items_center()
            .text_size(px(m.plain_font))
            .text_color(rgb(if is_open {
                theme.list_selected_text
            } else {
                theme.panel_text
            }))
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                toggle_cb(menu_idx, ev, window, cx);
            })
            .child(menu.title.clone());

        if is_open {
            item_el = item_el.bg(rgb(theme.list_selected_bg));
        }

        let mut slot = div().h_full().relative().child(item_el);
        if is_open {
            let popup_state = MenuFieldState {
                items: menu.items.clone(),
                selected: usize::MAX,
                open: true,
            };
            slot = slot.child(
                div()
                    .absolute()
                    .top(px(bar_h))
                    .left(px(0.0))
                    .child(renku_popup_menu(
                        theme,
                        &popup_state,
                        180.0,
                        move |item_idx, ev, window, cx| {
                            select_cb(menu_idx, item_idx, ev, window, cx);
                        },
                    )),
            );
        }

        items_row = items_row.child(slot);
    }

    div()
        .w_full()
        .h(px(bar_h))
        .border_t_1()
        .border_color(rgb(bevel_top))
        .child(
            div()
                .size_full()
                .relative()
                .border_b_1()
                .border_color(rgb(bevel_bot))
                .child(grad)
                .child(items_row),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_bar_toggles_switches_and_closes_menus() {
        let mut bar = MenuBarState::new(vec![
            TopMenu::new("File", vec![MenuItem::action("New"), MenuItem::action("Quit")]),
            TopMenu::new("Edit", vec![MenuItem::action("Copy")]),
        ]);
        assert_eq!(bar.open_menu, None);

        bar.toggle(0);
        assert_eq!(bar.open_menu, Some(0));

        bar.hover_switch(1);
        assert_eq!(bar.open_menu, Some(1));

        bar.toggle(1);
        assert_eq!(bar.open_menu, None);

        // Hover switching does nothing when closed
        bar.hover_switch(0);
        assert_eq!(bar.open_menu, None);

        bar.toggle(99);
        assert_eq!(bar.open_menu, None);
    }

    #[test]
    fn menu_bar_close_oob_hover_and_rendering_open_dropdown() {
        let mut bar = MenuBarState::new(vec![
            TopMenu::new("File", vec![MenuItem::action("Open"), MenuItem::Separator]),
            TopMenu::new("Help", vec![MenuItem::action("About")]),
        ]);
        bar.toggle(0);
        bar.hover_switch(99); // OOB ignored, menu 0 stays open
        assert_eq!(bar.open_menu, Some(0));

        let t = HaikuTheme::default();
        let _ = renku_menu_bar(&t, &bar, |_, _, _, _| {}, |_, _, _, _, _| {});

        bar.close();
        assert_eq!(bar.open_menu, None);
        let _ = renku_menu_bar(&t, &bar, |_, _, _, _| {}, |_, _, _, _, _| {});
    }
}

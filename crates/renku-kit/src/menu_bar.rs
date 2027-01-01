// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BMenuBar` matching `HaikuControlLook::DrawMenuBarBackground`
//! and `DrawMenuItemBackground`.

use crate::frame::{haiku_gradient_layer, haiku_vertical_gradient};
use crate::menu::{
    MenuItem, menu_dropdown_width, renku_popup_menu_items_animated_with_submenus,
};
use crate::theme::{ControlLookStyle, HaikuTheme, tint_color};
use gpui::{
    Div, ElementId, InteractiveElement, MouseButton, MouseDownEvent, ParentElement,
    StatefulInteractiveElement, Styled, Window, deferred, div, px, rgb,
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

/// Native Haiku `BMenuBar` per-item left/right margin (`MenuBar.cpp`:
/// `lr = be_plain_font->Size() * 2.0f / 3.0f`). Combined with the 1 px
/// inclusive-`BRect` item advance in `BMenu::_ComputeRowLayout`, adjacent menu
/// labels sit `2 * lr + 1` px apart (17 px at 12 pt, 25 px at 18 pt).
pub fn renku_menu_bar_item_padding_x(theme: &HaikuTheme) -> f32 {
    (theme.metrics().menu_font * (2.0 / 3.0)).round()
}

/// Returns the pixel height of a [`renku_menu_bar`] matching Haiku's
/// `BMenuBar::_InitData` (`tb = fontSize / 6`) and `BMenu::_ComputeRowLayout`
/// (`ceil(ascent + descent + 2 * tb) + 1`, where Noto Sans `ascent + descent`
/// scales at `1.362 * fontSize`: 22 px at 12 pt, 32 px at 18 pt).
pub fn renku_menu_bar_height(theme: &HaikuTheme) -> f32 {
    let fs = theme.metrics().menu_font;
    let tb = fs / 6.0;
    (fs * 1.362 + 2.0 * tb).ceil() + 1.0
}

/// Renders a full-viewport transparent click-outside dismissal layer below the
/// menu bar whenever a top-level menu is open. Place as the last child of a
/// root `.relative()` window container so clicking anywhere outside the menu
/// bar or its priority-20 deferred dropdown closes the open menu cleanly.
pub fn renku_menu_bar_backdrop<FD>(
    theme: &HaikuTheme,
    is_open: bool,
    on_dismiss: FD,
) -> Option<Div>
where
    FD: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    if !is_open {
        return None;
    }
    let bar_h = renku_menu_bar_height(theme);
    let dismiss_left = on_dismiss.clone();
    let dismiss_right = on_dismiss.clone();
    let dismiss_mid = on_dismiss;
    Some(
        div()
            .absolute()
            .top(px(bar_h))
            .left_0()
            .right_0()
            .bottom_0()
            .occlude()
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                cx.stop_propagation();
                dismiss_left(ev, window, cx);
            })
            .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                cx.stop_propagation();
                dismiss_right(ev, window, cx);
            })
            .on_mouse_down(MouseButton::Middle, move |ev, window, cx| {
                cx.stop_propagation();
                dismiss_mid(ev, window, cx);
            }),
    )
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
    renku_menu_bar_interactive(
        theme,
        state,
        on_toggle_menu,
        |_, _, _| {},
        on_select_item,
    )
}

/// Interactive Haiku `BMenuBar` with hover-switching across open menus and
/// deferred priority-20 animated dropdown popups (so dropdowns always paint on
/// top of canvas content and occlude clicks behind them).
pub fn renku_menu_bar_interactive<FT, FH, FS>(
    theme: &HaikuTheme,
    state: &MenuBarState,
    on_toggle_menu: FT,
    on_hover_menu: FH,
    on_select_item: FS,
) -> Div
where
    FT: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
    FH: Fn(usize, &mut Window, &mut gpui::App) + Clone + 'static,
    FS: Fn(usize, usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    renku_menu_bar_with_submenus(
        theme,
        state,
        None,
        on_toggle_menu,
        on_hover_menu,
        |_, _, _| {},
        on_select_item,
        |_, _, _, _, _, _| {},
    )
}

/// Interactive Haiku `BMenuBar` with cascading [`MenuItem::Submenu`] support.
#[allow(clippy::too_many_arguments)]
pub fn renku_menu_bar_with_submenus<FT, FH, FHS, FS, FSS>(
    theme: &HaikuTheme,
    state: &MenuBarState,
    open_submenu: Option<usize>,
    on_toggle_menu: FT,
    on_hover_menu: FH,
    on_hover_submenu: FHS,
    on_select_item: FS,
    on_select_subitem: FSS,
) -> Div
where
    FT: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
    FH: Fn(usize, &mut Window, &mut gpui::App) + Clone + 'static,
    FHS: Fn(Option<usize>, &mut Window, &mut gpui::App) + Clone + 'static,
    FS: Fn(usize, usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
    FSS: Fn(usize, usize, usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let m = theme.metrics();
    let base = theme.menu_bg;
    let bevel_top = tint_color(base, 0.50);
    let bevel_bot = tint_color(base, 1.08);
    let grad_top = tint_color(base, 0.69);
    let grad_bot = tint_color(base, 1.03);
    let bar_h = renku_menu_bar_height(theme);
    let item_pad_x = renku_menu_bar_item_padding_x(theme);

    let rows = (bar_h as usize).saturating_sub(2).max(1);
    let grad = haiku_gradient_layer(haiku_vertical_gradient(
        &[(grad_top, 0.0), (grad_bot, 255.0)],
        rows,
    ));

    // Match native BMenuBar::_ComputeRowLayout: item 0 starts flush at x = 0
    // (no outer horizontal bar inset) with a 1 px advance between adjacent items.
    let mut items_row = div()
        .size_full()
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(1.0));

    for (menu_idx, menu) in state.menus.iter().enumerate() {
        let is_open = state.open_menu == Some(menu_idx);
        let toggle_cb = on_toggle_menu.clone();
        let hover_cb = on_hover_menu.clone();
        let select_cb = on_select_item.clone();
        let sel_bg = theme.menu_selected_bg;
        let sel_fg = theme.menu_selected_item_text;

        let mut item_el = div()
            .id(ElementId::Name(format!("menubar-top-{menu_idx}").into()))
            .h_full()
            .px(px(item_pad_x))
            .flex()
            .items_center()
            .cursor_pointer()
            .text_size(px(m.menu_font))
            .text_color(rgb(if is_open {
                theme.menu_selected_item_text
            } else {
                theme.menu_item_text
            }))
            .hover(move |s| s.bg(rgb(sel_bg)).text_color(rgb(sel_fg)))
            .on_hover(move |hovered, window, cx| {
                if *hovered {
                    hover_cb(menu_idx, window, cx);
                }
            })
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                cx.stop_propagation();
                toggle_cb(menu_idx, ev, window, cx);
            })
            .child(menu.title.clone());

        if is_open {
            item_el = item_el.bg(rgb(theme.menu_selected_bg));
        }

        let mut slot = div().h_full().relative().child(item_el);
        if is_open {
            let popup_w = menu_dropdown_width(theme, &menu.items, 180.0);
            let sub_hover_cb = on_hover_submenu.clone();
            let sub_select_cb = on_select_subitem.clone();
            slot = slot.child(
                deferred(
                    div()
                        .absolute()
                        .top(px(bar_h))
                        .left(px(0.0))
                        .occlude()
                        .child(renku_popup_menu_items_animated_with_submenus(
                            ElementId::Name(format!("menubar-popup-{menu_idx}").into()),
                            "menubar-popup",
                            theme,
                            &menu.items,
                            None,
                            open_submenu,
                            popup_w,
                            move |item_idx, ev, window, cx| {
                                select_cb(menu_idx, item_idx, ev, window, cx);
                            },
                            move |sub_idx, window, cx| {
                                sub_hover_cb(sub_idx, window, cx);
                            },
                            move |item_idx, sub_idx, ev, window, cx| {
                                sub_select_cb(menu_idx, item_idx, sub_idx, ev, window, cx);
                            },
                        )),
                )
                .with_priority(20),
            );
        }

        items_row = items_row.child(slot);
    }

    if theme.control_look == ControlLookStyle::Flat {
        return div()
            .w_full()
            .h(px(bar_h))
            .bg(rgb(base))
            .border_b_1()
            .border_color(rgb(theme.control_border))
            .child(items_row);
    }

    if theme.control_look == ControlLookStyle::Be {
        return div()
            .w_full()
            .h(px(bar_h))
            .bg(rgb(base))
            .border_t_1()
            .border_color(rgb(tint_color(base, 0.45)))
            .child(
                div()
                    .size_full()
                    .border_b_1()
                    .border_color(rgb(tint_color(base, 1.32)))
                    .child(items_row),
            );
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
        assert!(renku_menu_bar_backdrop(&t, true, |_, _, _| {}).is_some());
        assert!(renku_menu_bar_backdrop(&t, false, |_, _, _| {}).is_none());
        assert!(renku_menu_bar_height(&t) >= 20.0);

        bar.close();
        assert_eq!(bar.open_menu, None);
        let _ = renku_menu_bar_interactive(
            &t,
            &bar,
            |_, _, _, _| {},
            |_, _, _| {},
            |_, _, _, _, _| {},
        );
        bar.toggle(0);
        let _ = renku_menu_bar_with_submenus(
            &t,
            &bar,
            Some(0),
            |_, _, _, _| {},
            |_, _, _| {},
            |_, _, _| {},
            |_, _, _, _, _| {},
            |_, _, _, _, _, _| {},
        );
    }

    #[test]
    fn menu_bar_metrics_match_native_haiku_bmenubar_across_font_sizes() {
        let mut t = HaikuTheme::default();
        for (font_size, expected_h, expected_lr) in [
            (12.0_f32, 22.0_f32, 8.0_f32),
            (14.0, 25.0, 9.0),
            (16.0, 29.0, 11.0),
            (18.0, 32.0, 12.0),
            (24.0, 42.0, 16.0),
        ] {
            t.plain_font_size = font_size;
            assert_eq!(
                renku_menu_bar_height(&t),
                expected_h,
                "bar height mismatch at font_size={font_size}"
            );
            assert_eq!(
                renku_menu_bar_item_padding_x(&t),
                expected_lr,
                "item horizontal padding mismatch at font_size={font_size}"
            );
        }
    }
}

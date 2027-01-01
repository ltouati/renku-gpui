// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BMenuField` and `BPopUpMenu` matching
//! `HaikuControlLook::DrawMenuFieldBackground`, `DrawMenuBackground`, and
//! `DrawMenuItemBackground`.

use crate::aa::{AaCanvas, aa_cache_key, cached_aa_image};
use crate::animation::{Edge, Motion, RenkuAnimateExt, Transition, ms};
use crate::controls::{ArrowDirection, renku_arrow};
use crate::frame::{haiku_gradient_layer, haiku_vertical_gradient, recessed_outer_frame};
use crate::theme::{
    B_DARKEN_3_TINT, ControlLookStyle, ControlState, HaikuTheme, lerp_color, tint_color,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    Div, ElementId, InteractiveElement, MouseButton, MouseDownEvent, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, img, px, rgb,
};
use std::rc::Rc;

/// Pure-Rust 4×4 supersampled antialiased menu checkmark (zero font-glyph dependency,
/// preventing missing-glyph tofu boxes on Haiku Noto Sans).
fn renku_menu_checkmark(color: u32) -> Div {
    let key = aa_cache_key(0x4d4e_5543, &color);
    let sprite = cached_aa_image(key, || {
        let mut c = AaCanvas::new(14, 14, 0x000000, 0);
        c.stroke_line(2.6, 7.2, 5.6, 10.4, 2.0, color);
        c.stroke_line(5.6, 10.4, 11.4, 3.6, 2.0, color);
        c
    });
    div()
        .w(px(14.0))
        .h(px(14.0))
        .child(img(sprite).w(px(14.0)).h(px(14.0)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuItem {
    Action {
        label: String,
        enabled: bool,
        shortcut: Option<String>,
        checked: bool,
    },
    Submenu {
        label: String,
        enabled: bool,
        items: Vec<MenuItem>,
    },
    Separator,
}

impl MenuItem {
    pub fn action(label: impl Into<String>) -> Self {
        Self::Action {
            label: label.into(),
            enabled: true,
            shortcut: None,
            checked: false,
        }
    }

    pub fn submenu(label: impl Into<String>, items: Vec<MenuItem>) -> Self {
        Self::Submenu {
            label: label.into(),
            enabled: true,
            items,
        }
    }

    pub fn disabled(label: impl Into<String>) -> Self {
        Self::Action {
            label: label.into(),
            enabled: false,
            shortcut: None,
            checked: false,
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        match &mut self {
            Self::Action { enabled: e, .. } | Self::Submenu { enabled: e, .. } => {
                *e = enabled;
            }
            Self::Separator => {}
        }
        self
    }

    pub fn with_shortcut(mut self, shortcut: impl Into<String>) -> Self {
        if let Self::Action {
            shortcut: ref mut s,
            ..
        } = self
        {
            let val = shortcut.into();
            *s = (!val.is_empty()).then_some(val);
        }
        self
    }

    pub fn with_checked(mut self, checked: bool) -> Self {
        if let Self::Action {
            checked: ref mut c, ..
        } = self
        {
            *c = checked;
        }
        self
    }
}

/// Estimates pixel width of `text` using Haiku font metrics, weighting wide
/// East Asian / CJK code points at ~1.05 em so Japanese/Chinese/Korean menu
/// labels never overflow dropdown borders.
fn estimated_menu_text_width(text: &str, font_px: f32) -> f32 {
    let narrow = (font_px * 0.62).max(6.5);
    let wide = (font_px * 1.05).max(11.0);
    text.chars()
        .map(|c| if c as u32 >= 0x1100 { wide } else { narrow })
        .sum()
}

/// Computes a comfortable dropdown width in pixels that fits the longest label
/// and optional keyboard shortcut without clipping in any locale (including CJK).
pub fn menu_dropdown_width(theme: &HaikuTheme, items: &[MenuItem], min_width_px: f32) -> f32 {
    let m = theme.metrics();
    let min_w = if min_width_px.is_finite() {
        min_width_px.max(160.0)
    } else {
        160.0
    };
    let mut best = min_w;
    for item in items {
        match item {
            MenuItem::Action {
                label, shortcut, ..
            } => {
                let label_px = estimated_menu_text_width(label, m.menu_font);
                let sc_px = shortcut
                    .as_ref()
                    .map(|s| estimated_menu_text_width(s, m.sub_font) + 24.0)
                    .unwrap_or(0.0);
                // 16px checkmark + 6px gap + 16px horizontal padding + 16px breathing room
                let row_px = (54.0 + label_px + sc_px).ceil();
                if row_px > best {
                    best = row_px;
                }
            }
            MenuItem::Submenu { label, .. } => {
                let label_px = estimated_menu_text_width(label, m.menu_font);
                // 16px checkmark + 6px gap + 16px horizontal padding + 24px chevron room
                let row_px = (62.0 + label_px).ceil();
                if row_px > best {
                    best = row_px;
                }
            }
            MenuItem::Separator => {}
        }
    }
    best.min(480.0)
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

/// Renders an authentic Haiku `BMenuField` in its normal enabled state.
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
    renku_menu_field_with_state(
        theme,
        label,
        state,
        min_width_px,
        ControlState::NORMAL,
        on_toggle,
        on_select,
    )
}

/// Renders an authentic Haiku `BMenuField` with full `ControlState` support
/// (normal, focused, disabled) and 4-stop glossy HaikuControlLook gradient.
pub fn renku_menu_field_with_state<FT, FS>(
    theme: &HaikuTheme,
    label: Option<&str>,
    state: &MenuFieldState,
    min_width_px: f32,
    ctrl_state: ControlState,
    on_toggle: FT,
    on_select: FS,
) -> Div
where
    FT: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    FS: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let m = theme.metrics();
    let (frame_tl, frame_br) = if !ctrl_state.enabled {
        (tint_color(theme.panel_bg, 1.125), tint_color(theme.panel_bg, 1.24))
    } else if ctrl_state.focused {
        (theme.navigation_base, theme.navigation_base)
    } else {
        (tint_color(theme.panel_bg, 1.33), tint_color(theme.panel_bg, 1.47))
    };
    let base = theme.control_bg;
    let ind_base = if ctrl_state.enabled {
        tint_color(base, 1.12)
    } else {
        tint_color(base, 1.05)
    };
    let (left_hi, left_sh, ind_hi, ind_sh) = if ctrl_state.enabled {
        (
            tint_color(base, 0.30),
            tint_color(base, 1.03),
            tint_color(ind_base, 0.30),
            tint_color(ind_base, 1.03),
        )
    } else {
        (
            tint_color(base, 0.70),
            tint_color(base, 1.01),
            tint_color(ind_base, 0.70),
            tint_color(ind_base, 1.01),
        )
    };
    let divider_col = if theme.is_dark() {
        theme.control_border
    } else if ctrl_state.enabled {
        0xc6c6c6
    } else {
        0xdedede
    };
    let arrow_col = if ctrl_state.enabled {
        tint_color(base, 1.65)
    } else {
        tint_color(base, 1.35)
    };
    let text_col = if ctrl_state.enabled {
        theme.control_text
    } else {
        tint_color(theme.panel_bg, 1.38)
    };
    let field_h = (m.plain_font + 16.0).ceil();

    let mut row = div().flex().flex_row().items_start().gap(px(m.label_spacing));

    if let Some(lbl) = label {
        row = row.child(
            div()
                .h(px(field_h))
                .flex()
                .items_center()
                .text_size(px(m.plain_font))
                .text_color(rgb(text_col))
                .child(lbl.to_string()),
        );
    }

    let (t0, t1, t2, t3) = if ctrl_state.enabled {
        (0.60, 0.75, 0.90, 1.01)
    } else {
        (0.80, 0.875, 0.95, 1.005)
    };
    let full_rows = (field_h as usize).saturating_sub(4).max(8);
    let make_btn_grad = |bcol: u32| {
        let full = haiku_vertical_gradient(
            &[
                (tint_color(bcol, t0), 0.0),
                (tint_color(bcol, t1), 132.0),
                (tint_color(bcol, t2), 136.0),
                (tint_color(bcol, t3), 255.0),
            ],
            full_rows,
        );
        haiku_gradient_layer(
            full.get(1..full_rows.saturating_sub(1))
                .unwrap_or(&full)
                .to_vec(),
        )
    };

    let left_pane = div()
        .flex_1()
        .h_full()
        .border_b_1()
        .border_color(rgb(left_sh))
        .child(
            div()
                .size_full()
                .border_t_1()
                .border_l_1()
                .border_color(rgb(left_hi))
                .child(
                    div()
                        .size_full()
                        .relative()
                        .child(make_btn_grad(base))
                        .child(
                            div()
                                .size_full()
                                .relative()
                                .px(px(10.0))
                                .flex()
                                .items_center()
                                .text_size(px(m.plain_font))
                                .text_color(rgb(text_col))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(state.selected_label().to_string()),
                        ),
                ),
        );

    let right_pane = div()
        .w(px(15.0))
        .h_full()
        .border_b_1()
        .border_r_1()
        .border_color(rgb(ind_sh))
        .child(
            div()
                .size_full()
                .border_t_1()
                .border_color(rgb(ind_hi))
                .child(
                    div()
                        .size_full()
                        .relative()
                        .child(make_btn_grad(ind_base))
                        .child(
                            div()
                                .size_full()
                                .relative()
                                .pt(px(2.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(renku_arrow(ArrowDirection::Down, arrow_col)),
                        ),
                ),
        );

    let mut inner_box = div()
        .size_full()
        .border_t_1()
        .border_l_1()
        .border_color(rgb(frame_tl))
        .overflow_hidden()
        .child(
            div()
                .size_full()
                .border_b_1()
                .border_r_1()
                .border_color(rgb(frame_br))
                .flex()
                .flex_row()
                .child(left_pane)
                .child(div().w(px(1.0)).h_full().bg(rgb(divider_col)))
                .child(right_pane),
        );
    let button_box = if theme.control_look == ControlLookStyle::Flat {
        let flat_border = if ctrl_state.focused && ctrl_state.enabled {
            theme.navigation_base
        } else {
            theme.control_border
        };
        let mut flat_box = div()
            .w(px(min_width_px))
            .h(px(field_h))
            .rounded(px(3.0))
            .bg(rgb(base))
            .border_1()
            .border_color(rgb(flat_border))
            .flex()
            .flex_row()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .text_size(px(m.menu_font))
                    .text_color(rgb(text_col))
                    .whitespace_nowrap()
                    .child(state.selected_label().to_string()),
            )
            .child(div().w(px(1.0)).h_full().bg(rgb(divider_col)))
            .child(
                div()
                    .w(px(18.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(renku_arrow(ArrowDirection::Down, arrow_col)),
            );
        if ctrl_state.enabled {
            flat_box = flat_box.on_mouse_down(MouseButton::Left, on_toggle);
        }
        flat_box
    } else {
        if ctrl_state.enabled {
            inner_box = inner_box.on_mouse_down(MouseButton::Left, on_toggle);
        }
        div()
            .w(px(min_width_px))
            .h(px(field_h))
            .child(recessed_outer_frame(theme, ctrl_state.enabled, inner_box))
    };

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
    renku_popup_menu_items(theme, &state.items, Some(state.selected), width_px, on_select)
}

/// Slice-backed `BPopUpMenu` renderer (avoids cloning `Vec<MenuItem>` in
/// `renku_menu_bar` dropdowns).
pub fn renku_popup_menu_items<FS>(
    theme: &HaikuTheme,
    items: &[MenuItem],
    selected: Option<usize>,
    width_px: f32,
    on_select: FS,
) -> Div
where
    FS: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    renku_popup_menu_items_with_submenus(
        "popup-root",
        theme,
        items,
        selected,
        None,
        width_px,
        on_select,
        |_, _, _| {},
        |_, _, _, _, _| {},
    )
}

type SelectItemCb = Rc<dyn Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App)>;
type HoverSubmenuCb = Rc<dyn Fn(Option<usize>, &mut Window, &mut gpui::App)>;
type SelectSubitemCb = Rc<dyn Fn(usize, usize, &MouseDownEvent, &mut Window, &mut gpui::App)>;

/// Slice-backed `BPopUpMenu` renderer with cascading submenu support.
///
/// Hovering (or clicking) a [`MenuItem::Submenu`] row invokes
/// `on_hover_submenu(Some(item_idx), ...)` and renders its child menu beside
/// the parent row; hovering any non-submenu row invokes
/// `on_hover_submenu(None, ...)` to close any open child submenu.
#[allow(clippy::too_many_arguments)]
pub fn renku_popup_menu_items_with_submenus<FS, FH, FSS>(
    id_prefix: &'static str,
    theme: &HaikuTheme,
    items: &[MenuItem],
    selected: Option<usize>,
    open_submenu: Option<usize>,
    width_px: f32,
    on_select: FS,
    on_hover_submenu: FH,
    on_select_subitem: FSS,
) -> Div
where
    FS: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    FH: Fn(Option<usize>, &mut Window, &mut gpui::App) + 'static,
    FSS: Fn(usize, usize, &MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    render_popup_menu_impl(
        id_prefix,
        theme,
        items,
        selected,
        open_submenu,
        width_px,
        Rc::new(on_select),
        Some(Rc::new(on_hover_submenu)),
        Some(Rc::new(on_select_subitem)),
    )
}

#[allow(clippy::too_many_arguments)]
fn render_popup_menu_impl(
    id_prefix: &'static str,
    theme: &HaikuTheme,
    items: &[MenuItem],
    selected: Option<usize>,
    open_submenu: Option<usize>,
    width_px: f32,
    on_select: SelectItemCb,
    on_hover_submenu: Option<HoverSubmenuCb>,
    on_select_subitem: Option<SelectSubitemCb>,
) -> Div {
    let m = theme.metrics();
    let menu_bg = if theme.control_look == ControlLookStyle::Flat {
        theme.menu_bg
    } else {
        tint_color(theme.menu_bg, 0.92)
    };
    let menu_border = if theme.control_look == ControlLookStyle::Flat {
        theme.control_border
    } else {
        tint_color(theme.menu_bg, B_DARKEN_3_TINT)
    };
    let bevel_hi = tint_color(menu_bg, 0.60);
    let sep_col = tint_color(menu_bg, 1.20);
    let disabled_fg = lerp_color(theme.menu_item_text, menu_bg, 0.55);
    let shortcut_fg = lerp_color(theme.menu_item_text, menu_bg, 0.42);
    let item_h = (m.menu_font + 10.0).ceil();
    let final_w = menu_dropdown_width(theme, items, width_px);
    let popup_radius = match theme.control_look {
        ControlLookStyle::Be => 0.0,
        ControlLookStyle::Haiku | ControlLookStyle::Flat => 3.0,
    };

    let mut list = div()
        .w(px(final_w))
        .bg(rgb(menu_bg))
        .border_1()
        .border_color(rgb(menu_border))
        .rounded(px(popup_radius))
        .shadow_md()
        .child(
            div()
                .w_full()
                .when(theme.control_look != ControlLookStyle::Flat, |d| {
                    d.border_t_1().border_l_1().border_color(rgb(bevel_hi))
                })
                .py(px(3.0))
                .flex()
                .flex_col()
                .children(items.iter().enumerate().map(|(idx, item)| match item {
                    MenuItem::Separator => div()
                        .w_full()
                        .py(px(3.0))
                        .px(px(6.0))
                        .child(div().w_full().h(px(1.0)).bg(rgb(sep_col))),
                    MenuItem::Action {
                        label,
                        enabled,
                        shortcut,
                        checked,
                    } => {
                        let is_selected = selected == Some(idx);
                        let show_mark = *checked || is_selected;
                        let bg = if is_selected {
                            theme.menu_selected_bg
                        } else {
                            menu_bg
                        };
                        let fg = if !enabled {
                            disabled_fg
                        } else if is_selected {
                            theme.menu_selected_item_text
                        } else {
                            theme.menu_item_text
                        };
                        let mark_fg = if !enabled {
                            disabled_fg
                        } else if is_selected {
                            theme.menu_selected_item_text
                        } else {
                            theme.control_mark
                        };
                        let sc_fg = if !enabled {
                            disabled_fg
                        } else if is_selected {
                            theme.menu_selected_item_text
                        } else {
                            shortcut_fg
                        };
                        let cb = Rc::clone(&on_select);
                        let hover_clear = on_hover_submenu.clone();
                        let row = div()
                            .id(ElementId::Name(format!("{id_prefix}-item-{idx}").into()))
                            .w_full()
                            .h(px(item_h))
                            .px(px(8.0))
                            .bg(rgb(bg))
                            .when(is_selected && theme.menu_selected_border != bg, |d| {
                                d.border_t_1()
                                    .border_b_1()
                                    .border_color(rgb(theme.menu_selected_border))
                            })
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .on_hover(move |hovered, window, cx| {
                                if *hovered
                                    && let Some(ref f) = hover_clear
                                {
                                    f(None, window, cx);
                                }
                            })
                            .child(
                                div()
                                    .w(px(14.0))
                                    .h(px(14.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .children(show_mark.then(|| renku_menu_checkmark(mark_fg))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .pb(px(1.0))
                                    .text_size(px(m.menu_font))
                                    .text_color(rgb(fg))
                                    .whitespace_nowrap()
                                    .child(label.clone()),
                            )
                            .children(shortcut.as_ref().map(|sc| {
                                div()
                                    .ml(px(16.0))
                                    .pb(px(1.0))
                                    .text_size(px(m.sub_font))
                                    .text_color(rgb(sc_fg))
                                    .whitespace_nowrap()
                                    .child(sc.clone())
                            }));
                        let row = if *enabled {
                            let sel_bg = theme.menu_selected_bg;
                            let sel_fg = theme.menu_selected_item_text;
                            row.cursor_pointer()
                                .hover(move |s| s.bg(rgb(sel_bg)).text_color(rgb(sel_fg)))
                                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                                    cx.stop_propagation();
                                    cb(idx, ev, window, cx);
                                })
                        } else {
                            row.on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                        };
                        div().w_full().child(row)
                    }
                    MenuItem::Submenu {
                        label,
                        enabled,
                        items: sub_items,
                    } => {
                        let is_sub_open = *enabled && open_submenu == Some(idx);
                        let bg = if is_sub_open {
                            theme.menu_selected_bg
                        } else {
                            menu_bg
                        };
                        let fg = if !enabled {
                            disabled_fg
                        } else if is_sub_open {
                            theme.menu_selected_item_text
                        } else {
                            theme.menu_item_text
                        };
                        let arrow_fg = if !enabled {
                            disabled_fg
                        } else if is_sub_open {
                            theme.menu_selected_item_text
                        } else {
                            shortcut_fg
                        };
                        let hover_open = on_hover_submenu.clone();
                        let click_open = on_hover_submenu.clone();
                        let sel_bg = theme.menu_selected_bg;
                        let sel_fg = theme.menu_selected_item_text;

                        let row_inner = div()
                            .id(ElementId::Name(format!("{id_prefix}-sub-{idx}").into()))
                            .w_full()
                            .h(px(item_h))
                            .px(px(8.0))
                            .bg(rgb(bg))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(div().w(px(14.0)).h(px(14.0)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .pb(px(1.0))
                                    .text_size(px(m.menu_font))
                                    .text_color(rgb(fg))
                                    .whitespace_nowrap()
                                    .child(label.clone()),
                            )
                            .child(
                                div()
                                    .ml(px(12.0))
                                    .w(px(10.0))
                                    .h(px(12.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(renku_arrow(ArrowDirection::Right, arrow_fg)),
                            );

                        let row_interactive = if *enabled {
                            row_inner
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(sel_bg)).text_color(rgb(sel_fg)))
                                .on_hover(move |hovered, window, cx| {
                                    if *hovered
                                        && let Some(ref f) = hover_open
                                    {
                                        f(Some(idx), window, cx);
                                    }
                                })
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cx.stop_propagation();
                                    if let Some(ref f) = click_open {
                                        f(Some(idx), window, cx);
                                    }
                                })
                        } else {
                            let hover_clear = on_hover_submenu.clone();
                            row_inner
                                .on_hover(move |hovered, window, cx| {
                                    if *hovered
                                        && let Some(ref f) = hover_clear
                                    {
                                        f(None, window, cx);
                                    }
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                        };

                        let mut wrapper = div().w_full().relative().child(row_interactive);
                        if is_sub_open {
                            let sub_cb = on_select_subitem.clone();
                            let sub_w = menu_dropdown_width(theme, sub_items, 200.0);
                            let leaf_cb: SelectItemCb = Rc::new(move |sub_idx, ev, window, cx| {
                                if let Some(ref f) = sub_cb {
                                    f(idx, sub_idx, ev, window, cx);
                                }
                            });
                            // BeOS Dano ZSnake: join submenu flush to the highlighted parent
                            // item across the seam with a matching selected-row bridge.
                            let (sub_left, sub_top) = if theme.zsnake_menus {
                                (final_w - 1.0, -3.0)
                            } else {
                                (final_w - 2.0, -4.0)
                            };
                            if theme.zsnake_menus {
                                wrapper = wrapper.child(
                                    div()
                                        .absolute()
                                        .top(px(0.0))
                                        .left(px(final_w - 3.0))
                                        .w(px(4.0))
                                        .h(px(item_h))
                                        .bg(rgb(theme.menu_selected_bg)),
                                );
                            }
                            wrapper = wrapper.child(
                                div()
                                    .absolute()
                                    .top(px(sub_top))
                                    .left(px(sub_left))
                                    .occlude()
                                    .child(render_popup_menu_impl(
                                        "popup-sub",
                                        theme,
                                        sub_items,
                                        None,
                                        None,
                                        sub_w,
                                        leaf_cb,
                                        None,
                                        None,
                                    )),
                            );
                        }
                        wrapper
                    }
                })),
        );
    list = list.flex().flex_col();
    list
}

/// Animated dropdown variant of [`renku_popup_menu`] with a crisp 120 ms
/// top-edge glide and fade-in.
pub fn renku_popup_menu_animated<FS>(
    id: impl Into<ElementId>,
    theme: &HaikuTheme,
    state: &MenuFieldState,
    width_px: f32,
    on_select: FS,
) -> Div
where
    FS: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    renku_popup_menu_items_animated(
        id,
        theme,
        &state.items,
        Some(state.selected),
        width_px,
        on_select,
    )
}

/// Animated dropdown variant of [`renku_popup_menu_items`].
pub fn renku_popup_menu_items_animated<FS>(
    id: impl Into<ElementId>,
    theme: &HaikuTheme,
    items: &[MenuItem],
    selected: Option<usize>,
    width_px: f32,
    on_select: FS,
) -> Div
where
    FS: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    renku_popup_menu_items_animated_with_submenus(
        id,
        "popup-anim",
        theme,
        items,
        selected,
        None,
        width_px,
        on_select,
        |_, _, _| {},
        |_, _, _, _, _| {},
    )
}

/// Animated dropdown variant of [`renku_popup_menu_items_with_submenus`].
#[allow(clippy::too_many_arguments)]
pub fn renku_popup_menu_items_animated_with_submenus<FS, FH, FSS>(
    id: impl Into<ElementId>,
    id_prefix: &'static str,
    theme: &HaikuTheme,
    items: &[MenuItem],
    selected: Option<usize>,
    open_submenu: Option<usize>,
    width_px: f32,
    on_select: FS,
    on_hover_submenu: FH,
    on_select_subitem: FSS,
) -> Div
where
    FS: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
    FH: Fn(Option<usize>, &mut Window, &mut gpui::App) + Clone + 'static,
    FSS: Fn(usize, usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let width_px = if width_px.is_finite() {
        width_px.clamp(0.0, 100_000.0)
    } else {
        0.0
    };
    let final_w = menu_dropdown_width(theme, items, width_px);
    let menu = renku_popup_menu_items_with_submenus(
        id_prefix,
        theme,
        items,
        selected,
        open_submenu,
        final_w,
        on_select,
        on_hover_submenu,
        on_select_subitem,
    );
    div().w(px(final_w)).child(menu.with_appear_transition(
        id,
        Transition::move_edge(Edge::Top, 6.0).combined(Transition::opacity()),
        Motion::ease_out(ms(120)),
    ))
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

    #[test]
    fn menu_field_handles_empty_oob_close_and_renders_open_and_disabled() {
        let mut empty = MenuFieldState::new(vec![]);
        assert_eq!(empty.selected_label(), "");
        assert!(!empty.select(0));
        empty.toggle();
        assert!(empty.open);
        empty.close();
        assert!(!empty.open);

        let mut mf = MenuFieldState::new(vec![
            MenuItem::action("Light"),
            MenuItem::Separator,
            MenuItem::disabled("Dark"),
        ]);
        assert!(!mf.select(99));
        mf.toggle();

        let t = HaikuTheme::default();
        for state in [
            ControlState::NORMAL,
            ControlState::FOCUSED,
            ControlState::DISABLED,
        ] {
            let _ = renku_menu_field_with_state(
                &t,
                Some("Theme:"),
                &mf,
                180.0,
                state,
                |_, _, _| {},
                |_, _, _, _| {},
            );
        }
        let _ = renku_menu_field(&t, None, &mf, 160.0, |_, _, _| {}, |_, _, _, _| {});
    }

    #[test]
    fn menu_item_builders_and_dropdown_width_scale_for_shortcuts() {
        let item = MenuItem::action("Export as PNG…")
            .with_shortcut("Shift+Alt+E")
            .with_checked(true)
            .with_enabled(false);
        assert_eq!(
            item,
            MenuItem::Action {
                label: "Export as PNG…".into(),
                enabled: false,
                shortcut: Some("Shift+Alt+E".into()),
                checked: true,
            }
        );

        let light = HaikuTheme::light();
        let dark = HaikuTheme::dark();
        let items = vec![
            MenuItem::action("Open…").with_shortcut("Alt+O"),
            MenuItem::action("Export as WebP Image…").with_shortcut("Shift+Alt+W"),
            MenuItem::Separator,
            MenuItem::disabled("Delete Page").with_checked(false),
        ];
        let w = menu_dropdown_width(&light, &items, 180.0);
        assert!(w > 180.0 && w <= 480.0);
        // CJK wide-character width must scale above narrow Latin estimate
        let ja_items = vec![MenuItem::disabled("最近使ったドキュメントはありません")];
        let ja_w = menu_dropdown_width(&light, &ja_items, 200.0);
        assert!(ja_w >= 260.0, "expected CJK menu width >= 260, got {ja_w}");
        // Non-finite min_width_px must not poison width calculation
        assert!(menu_dropdown_width(&light, &items, f32::NAN).is_finite());
        let _ = renku_popup_menu_items(&light, &items, None, 180.0, |_, _, _, _| {});
        let _ = renku_popup_menu_items(&dark, &items, None, 180.0, |_, _, _, _| {});

        let sub = MenuItem::submenu(
            "Open Recent",
            vec![
                MenuItem::action("report.pdf"),
                MenuItem::Separator,
                MenuItem::action("Clear Recent"),
            ],
        );
        assert!(matches!(sub, MenuItem::Submenu { enabled: true, .. }));
        let disabled_sub = sub.clone().with_enabled(false);
        assert!(matches!(
            disabled_sub,
            MenuItem::Submenu { enabled: false, .. }
        ));
        let with_sub = vec![MenuItem::action("Open…"), sub];
        let _ = renku_popup_menu_items_with_submenus(
            "test-sub",
            &light,
            &with_sub,
            None,
            Some(1),
            180.0,
            |_, _, _, _| {},
            |_, _, _| {},
            |_, _, _, _, _| {},
        );
    }
}

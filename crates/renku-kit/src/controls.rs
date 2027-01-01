// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Core Haiku Interface Kit controls (`BSeparatorView`, `BBox`, `BCheckBox`,
//! `BRadioButton`, `BSlider`, keycap, and metadata badge) styled with `HaikuControlLook`.

use crate::aa::{AaCanvas, aa_cache_key, cached_aa_image};
use crate::frame::{
    FrameColors, bevel_frame, haiku_gradient_layer, haiku_vertical_gradient, recessed_outer_frame,
};
use crate::theme::{
    B_DARKEN_2_TINT, B_LIGHTEN_2_TINT, ControlLookStyle, ControlState, HaikuTheme, lerp_color,
    tint_color,
};
use gpui::{
    Div, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    Styled, Window, div, img, px, relative, rgb,
};

/// Authentic `BSeparatorView` 2px etched horizontal hairline divider (dark top, light bottom).
pub fn renku_separator(theme: &HaikuTheme) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .h(px(1.0))
                .bg(rgb(tint_color(theme.panel_bg, 1.24))),
        )
        .child(
            div()
                .w_full()
                .h(px(1.0))
                .bg(rgb(tint_color(theme.panel_bg, 0.55))),
        )
}

/// Authentic `BSeparatorView` 2px etched vertical hairline divider (dark left, light right).
pub fn renku_separator_vertical(theme: &HaikuTheme) -> Div {
    div()
        .h_full()
        .flex()
        .flex_row()
        .child(
            div()
                .h_full()
                .w(px(1.0))
                .bg(rgb(tint_color(theme.panel_bg, 1.24))),
        )
        .child(
            div()
                .h_full()
                .w(px(1.0))
                .bg(rgb(tint_color(theme.panel_bg, 0.55))),
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlignment {
    Left,
    Center,
    Right,
}

/// Authentic Haiku `BStringView` static text label with alignment.
pub fn renku_string_view(
    theme: &HaikuTheme,
    text: impl Into<String>,
    alignment: TextAlignment,
) -> Div {
    let m = theme.metrics();
    let row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .text_size(px(m.plain_font))
        .text_color(rgb(theme.panel_text));
    let row = match alignment {
        TextAlignment::Left => row.justify_start(),
        TextAlignment::Center => row.justify_center(),
        TextAlignment::Right => row.justify_end(),
    };
    row.child(text.into())
}

/// Authentic Haiku `BToolTip` popup using live `B_TOOL_TIP_BACKGROUND_COLOR`
/// and `B_TOOL_TIP_TEXT_COLOR` from `HaikuTheme`.
pub fn renku_tooltip(theme: &HaikuTheme, text: impl Into<String>) -> Div {
    let m = theme.metrics();
    let border_col = if theme.is_dark() {
        theme.control_border
    } else {
        lerp_color(theme.tooltip_bg, theme.shadow, 0.72)
    };
    div()
        .px(px(6.0))
        .py(px(3.0))
        .bg(rgb(theme.tooltip_bg))
        .border_1()
        .border_color(rgb(border_col))
        .text_size(px(m.sub_font))
        .text_color(rgb(theme.tooltip_text))
        .child(text.into())
}

/// Visual state for a native Haiku hyperlink (`B_LINK_*_COLOR`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LinkState {
    #[default]
    Normal,
    Visited,
    Active,
}

/// Interactive hyperlink control honoring `B_LINK_TEXT_COLOR`,
/// `B_LINK_HOVER_COLOR`, `B_LINK_VISITED_COLOR`, and `B_LINK_ACTIVE_COLOR`.
pub fn renku_link<F>(
    theme: &HaikuTheme,
    label: impl Into<String>,
    state: LinkState,
    on_click: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let fg = match state {
        LinkState::Normal => theme.link_text,
        LinkState::Visited => theme.link_visited,
        LinkState::Active => theme.link_active,
    };
    let hover_fg = theme.link_hover;
    div()
        .cursor_pointer()
        .underline()
        .text_size(px(m.plain_font))
        .text_color(rgb(fg))
        .hover(move |s| s.text_color(rgb(hover_fg)))
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label.into())
}

/// Authentic Haiku `BBox` (`B_FANCY_BORDER`) matching `HaikuControlLook::DrawGroupFrame`
/// (3 nested 1px etched frames: `1.03/0.80` -> `1.30` -> `0.80/1.03`).
pub fn renku_group_frame<C: IntoElement>(theme: &HaikuTheme, content: C) -> Div {
    let frame_col = tint_color(theme.panel_bg, 1.30);
    let bevel_light = tint_color(theme.panel_bg, 0.80);
    let bevel_shadow = tint_color(theme.panel_bg, 1.03);
    div()
        .size_full()
        .bg(rgb(theme.panel_bg))
        .border_t_1()
        .border_l_1()
        .border_color(rgb(bevel_shadow))
        .child(
            div()
                .size_full()
                .border_b_1()
                .border_r_1()
                .border_color(rgb(bevel_light))
                .child(
                    div()
                        .size_full()
                        .border_1()
                        .border_color(rgb(frame_col))
                        .child(
                            div()
                                .size_full()
                                .border_t_1()
                                .border_l_1()
                                .border_color(rgb(bevel_light))
                                .child(
                                    div()
                                        .size_full()
                                        .border_b_1()
                                        .border_r_1()
                                        .border_color(rgb(bevel_shadow))
                                        .child(content),
                                ),
                        ),
                ),
        )
}

/// Authentic `BBox` inset surface card (for preview panels / content boxes).
pub fn renku_box(theme: &HaikuTheme) -> Div {
    div()
        .w_full()
        .bg(rgb(tint_color(theme.doc_bg, 1.03)))
        .border_1()
        .border_color(rgb(tint_color(theme.panel_bg, B_DARKEN_2_TINT)))
        .rounded(px(2.0))
}

/// Authentic Haiku `BBox` with `SetLabel(...)`: `panel_bg` interior, etched
/// groove border, and bold label breaking the top border line.
pub fn renku_labeled_box<C: IntoElement>(
    theme: &HaikuTheme,
    label: Option<&str>,
    content: C,
) -> Div {
    let m = theme.metrics();
    let border_col = tint_color(theme.panel_bg, 1.26);
    let inner_hi = tint_color(theme.panel_bg, 0.65);
    let label_offset = if label.is_some() {
        (m.plain_font * 0.55).round()
    } else {
        0.0
    };

    let mut wrapper = div()
        .w_full()
        .h_full()
        .relative()
        .pt(px(label_offset))
        .flex()
        .flex_col();

    let frame = div()
        .w_full()
        .flex_1()
        .bg(rgb(theme.panel_bg))
        .border_1()
        .border_color(rgb(border_col))
        .rounded(px(2.0))
        .child(
            div()
                .size_full()
                .border_t_1()
                .border_l_1()
                .border_color(rgb(inner_hi))
                .pt(px(m.item_spacing - 2.0))
                .pb(px(m.item_spacing - 4.0))
                .px(px(m.item_spacing))
                .flex()
                .flex_col()
                .child(content),
        );

    wrapper = wrapper.child(frame);

    if let Some(lbl) = label {
        wrapper = wrapper.child(
            div()
                .absolute()
                .top(px(0.0))
                .left(px(10.0))
                .px(px(5.0))
                .bg(rgb(theme.panel_bg))
                .text_size(px(m.plain_font))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme.panel_text))
                .child(lbl.to_string()),
        );
    }

    wrapper
}

/// Compact beveled metadata badge (e.g. `Application`, `Settings`, `PDF`).
pub fn renku_badge(theme: &HaikuTheme, label: impl Into<String>) -> Div {
    let m = theme.metrics();
    let badge_fs = (m.plain_font - 2.5).max(10.0);
    div()
        .h(px((badge_fs + 10.0).ceil()))
        .px(px(8.0))
        .pb(px(3.0))
        .bg(rgb(theme.control_bg))
        .border_1()
        .border_color(rgb(theme.control_border))
        .rounded(px(2.0))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(badge_fs))
        .text_color(rgb(theme.control_text))
        .child(label.into())
}

/// Compact beveled keyboard shortcut keycap (`Enter`, `Alt+Enter`, `Esc`).
pub fn renku_keycap(theme: &HaikuTheme, label: impl Into<String>) -> Div {
    let m = theme.metrics();
    let cap_fs = m.sub_font;
    div()
        .h(px((cap_fs + 10.0).ceil()))
        .px(px(7.0))
        .pb(px(3.0))
        .bg(rgb(theme.control_bg))
        .border_1()
        .border_color(rgb(theme.control_border))
        .rounded(px(2.0))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(cap_fs))
        .text_color(rgb(theme.control_text))
        .child(label.into())
}

/// Pure-Rust 4×4 supersampled antialiased diagonal X cross matching `HaikuControlLook::DrawCheckBox`.
fn renku_checkmark_x(color: u32) -> Div {
    let key = aa_cache_key(0x4348_4b58, &color);
    let sprite = cached_aa_image(key, || {
        let mut c = AaCanvas::new(16, 16, 0x000000, 0);
        c.stroke_line(4.2, 4.2, 11.8, 11.8, 2.55, color);
        c.stroke_line(11.8, 4.2, 4.2, 11.8, 2.55, color);
        c
    });
    div()
        .w(px(16.0))
        .h(px(16.0))
        .child(img(sprite).w(px(16.0)).h(px(16.0)))
}

/// Authentic `BCheckBox` with centered pixel-exact `B_CONTROL_MARK_COLOR` cross.
pub fn renku_checkbox<F>(
    theme: &HaikuTheme,
    label: impl Into<String>,
    checked: bool,
    on_toggle: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    renku_checkbox_with_state(theme, label, checked, ControlState::NORMAL, on_toggle)
}

/// Authentic `BCheckBox` with `ControlState` support (normal, focused, disabled).
pub fn renku_checkbox_with_state<F>(
    theme: &HaikuTheme,
    label: impl Into<String>,
    checked: bool,
    state: ControlState,
    on_toggle: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let label_str: String = label.into();
    let box_sz = (m.plain_font + 2.0).clamp(16.0, 20.0);
    let (box_top, box_bot) = if state.enabled {
        (tint_color(theme.panel_bg, 0.15), tint_color(theme.panel_bg, 0.0))
    } else {
        (tint_color(theme.panel_bg, 0.40), tint_color(theme.panel_bg, 0.20))
    };
    let box_grad = haiku_gradient_layer(haiku_vertical_gradient(
        &[(box_top, 0.0), (box_bot, 255.0)],
        (box_sz as usize).saturating_sub(4).max(4),
    ));
    let box_border = if !state.enabled {
        FrameColors::uniform(0xb7b7b7)
    } else if state.focused {
        FrameColors::uniform(theme.navigation_base)
    } else {
        FrameColors::new(0x818181, 0x858585)
    };
    let mark_col = if state.enabled {
        theme.control_mark
    } else {
        lerp_color(theme.control_mark, theme.panel_bg, 0.60)
    };
    let text_col = if state.enabled {
        theme.panel_text
    } else {
        tint_color(theme.panel_bg, 1.38)
    };

    let mut center_slot = div()
        .size_full()
        .relative()
        .flex()
        .items_center()
        .justify_center();
    if checked {
        center_slot = center_slot.child(renku_checkmark_x(mark_col));
    }
    let box_div = if theme.control_look == ControlLookStyle::Flat {
        let flat_bg = if state.enabled {
            theme.doc_bg
        } else {
            tint_color(theme.panel_bg, 0.92)
        };
        let flat_border = if state.focused && state.enabled {
            theme.navigation_base
        } else {
            theme.control_border
        };
        div()
            .w(px(box_sz))
            .h(px(box_sz))
            .flex_shrink_0()
            .rounded(px(2.0))
            .bg(rgb(flat_bg))
            .border_1()
            .border_color(rgb(flat_border))
            .flex()
            .items_center()
            .justify_center()
            .child(center_slot)
    } else if theme.control_look == ControlLookStyle::Be {
        let be_tl = if state.focused && state.enabled {
            theme.navigation_base
        } else {
            tint_color(theme.panel_bg, 1.40)
        };
        let be_br = if state.focused && state.enabled {
            theme.navigation_base
        } else {
            tint_color(theme.panel_bg, 0.40)
        };
        div()
            .w(px(box_sz))
            .h(px(box_sz))
            .flex_shrink_0()
            .bg(rgb(theme.doc_bg))
            .child(bevel_frame(FrameColors::new(be_tl, be_br), center_slot))
    } else {
        let interior = div().size_full().relative().child(box_grad).child(center_slot);
        div()
            .w(px(box_sz))
            .h(px(box_sz))
            .flex_shrink_0()
            .child(recessed_outer_frame(
                theme,
                state.enabled,
                bevel_frame(box_border, interior),
            ))
    };

    let mut row = div().flex().flex_row().items_center().child(box_div);
    if state.enabled {
        row = row.on_mouse_down(MouseButton::Left, on_toggle);
    }
    if !label_str.is_empty() {
        row = row.gap(px(m.label_spacing)).child(
            div()
                .text_size(px(m.plain_font))
                .text_color(rgb(text_col))
                .child(label_str),
        );
    }
    row
}

/// Authentic `BRadioButton` with circular dot indicator.
pub fn renku_radio_button<F>(
    theme: &HaikuTheme,
    label: impl Into<String>,
    selected: bool,
    on_select: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    renku_radio_button_with_state(theme, label, selected, ControlState::NORMAL, on_select)
}

/// Authentic `BRadioButton` with `ControlState` support (normal, focused, disabled).
pub fn renku_radio_button_with_state<F>(
    theme: &HaikuTheme,
    label: impl Into<String>,
    selected: bool,
    state: ControlState,
    on_select: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let label_str: String = label.into();
    let sz = (m.plain_font + 2.0).clamp(16.0, 20.0);
    let sz_u32 = sz as u32;
    let (ring_top, ring_bot) = if state.enabled {
        (tint_color(theme.panel_bg, 0.15), tint_color(theme.panel_bg, 0.0))
    } else {
        (tint_color(theme.panel_bg, 0.40), tint_color(theme.panel_bg, 0.20))
    };
    let (border_tl, border_br) = if !state.enabled {
        let c = tint_color(theme.panel_bg, 1.15);
        (c, tint_color(c, 0.80))
    } else if state.focused {
        (theme.navigation_base, theme.navigation_base)
    } else {
        let c = tint_color(theme.panel_bg, 1.45);
        (c, tint_color(c, 0.80))
    };
    let (recess_tl, recess_br) = (
        tint_color(theme.panel_bg, 1.11),
        tint_color(theme.panel_bg, 0.55),
    );
    let dot_col = if state.enabled {
        theme.control_mark
    } else {
        lerp_color(theme.control_mark, theme.panel_bg, 0.60)
    };
    let text_col = if state.enabled {
        theme.panel_text
    } else {
        tint_color(theme.panel_bg, 1.38)
    };

    let key = aa_cache_key(
        0x5241_4449,
        &(
            sz_u32,
            selected,
            state.enabled,
            state.focused,
            theme.panel_bg,
            theme.navigation_base,
            dot_col,
        ),
    );
    let panel_bg = theme.panel_bg;
    let enabled = state.enabled;
    let sprite = cached_aa_image(key, move || {
        let mut c = AaCanvas::new(sz_u32, sz_u32, panel_bg, 255);
        let center = sz * 0.5;
        let r_outer = center - 0.05;
        let r_border_out = center - 1.0;
        let r_border_in = center - 2.0;
        if enabled {
            c.stroke_circle_directional(center, center, r_border_out, r_outer, recess_tl, recess_br);
        }
        c.fill_circle_vertical_gradient(
            center,
            center,
            r_border_in + 0.15,
            &[(ring_top, 0.0), (ring_bot, 255.0)],
        );
        c.stroke_circle_directional(center, center, r_border_in, r_border_out, border_tl, border_br);
        if selected {
            c.fill_circle(center, center, (sz * 0.14).max(2.4), dot_col);
        }
        c
    });

    let ring = div()
        .w(px(sz))
        .h(px(sz))
        .flex_shrink_0()
        .child(img(sprite).w(px(sz)).h(px(sz)));

    let mut row = div().flex().flex_row().items_center().child(ring);
    if state.enabled {
        row = row.on_mouse_down(MouseButton::Left, on_select);
    }
    if !label_str.is_empty() {
        row = row.gap(px(m.label_spacing)).child(
            div()
                .text_size(px(m.plain_font))
                .text_color(rgb(text_col))
                .child(label_str),
        );
    }
    row
}

/// Interactive slider state supporting click-to-jump, smooth thumb dragging,
/// and keyboard stepping (mirroring `ScrollBarState`).
#[derive(Debug, Clone, PartialEq)]
pub struct SliderState {
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub dragging: bool,
    pub track_left: f32,
    pub track_width: f32,
    pub thumb_width: f32,
}

impl Default for SliderState {
    fn default() -> Self {
        Self::new(0.0)
    }
}

impl SliderState {
    pub fn new(value: f32) -> Self {
        Self::with_limits(value, 0.0, 1.0)
    }

    pub fn with_limits(value: f32, min: f32, max: f32) -> Self {
        let clean_min = if min.is_finite() { min } else { 0.0 };
        let clean_max = if max.is_finite() { max } else { clean_min };
        let (lo, hi) = if clean_min <= clean_max {
            (clean_min, clean_max)
        } else {
            (clean_max, clean_min)
        };
        let clamped = if value.is_finite() {
            value.clamp(lo, hi)
        } else {
            lo
        };
        Self {
            value: clamped,
            min: lo,
            max: hi,
            dragging: false,
            track_left: 0.0,
            track_width: 200.0,
            thumb_width: 16.0,
        }
    }

    fn sanitized_limits(&self) -> (f32, f32) {
        let lo = if self.min.is_finite() { self.min } else { 0.0 };
        let hi = if self.max.is_finite() { self.max } else { lo };
        if lo <= hi { (lo, hi) } else { (hi, lo) }
    }

    /// Returns `value` normalized to `0.0..=1.0`.
    pub fn normalized(&self) -> f32 {
        let (lo, hi) = self.sanitized_limits();
        let span = hi - lo;
        if !span.is_finite() || span <= 0.0 || !self.value.is_finite() {
            return 0.0;
        }
        ((self.value - lo) / span).clamp(0.0, 1.0)
    }

    /// Updates `value` from a normalized `0.0..=1.0` fraction.
    pub fn set_normalized(&mut self, fraction: f32) -> f32 {
        if !fraction.is_finite() {
            return self.value;
        }
        let (lo, hi) = self.sanitized_limits();
        self.min = lo;
        self.max = hi;
        let frac = fraction.clamp(0.0, 1.0);
        let raw = lo + (hi - lo) * frac;
        self.value = if raw.is_finite() {
            raw.clamp(lo, hi)
        } else {
            hi
        };
        self.value
    }

    pub fn set_value(&mut self, value: f32) {
        if value.is_finite() {
            let (lo, hi) = self.sanitized_limits();
            self.min = lo;
            self.max = hi;
            self.value = value.clamp(lo, hi);
        }
    }

    /// Maps a window-relative pointer X coordinate onto `0.0..=1.0` aligned to
    /// the slider thumb center so grabbing the thumb tracks 1:1 with zero jump.
    pub fn fraction_for_x(&self, mouse_x: f32) -> f32 {
        let usable = (self.track_width - self.thumb_width).max(1.0);
        let origin = self.track_left + self.thumb_width * 0.5;
        ((mouse_x - origin) / usable).clamp(0.0, 1.0)
    }

    /// Starts a click-and-drag gesture at `mouse_x`, snapping to the clicked
    /// position and recording track geometry for subsequent `drag_to` updates.
    pub fn begin_drag(
        &mut self,
        mouse_x: f32,
        track_left: f32,
        track_width: f32,
        thumb_width: f32,
    ) -> f32 {
        self.track_left = if track_left.is_finite() { track_left } else { 0.0 };
        self.track_width = if track_width.is_finite() {
            track_width.max(1.0)
        } else {
            1.0
        };
        self.thumb_width = if thumb_width.is_finite() {
            thumb_width.clamp(0.0, self.track_width)
        } else {
            0.0
        };
        self.dragging = true;
        if mouse_x.is_finite() {
            let frac = self.fraction_for_x(mouse_x);
            self.set_normalized(frac);
        }
        self.value
    }

    /// Updates the slider smoothly while `dragging` is active. Returns
    /// `Some(new_value)` if valid while dragging, or `None` otherwise.
    pub fn drag_to(&mut self, mouse_x: f32) -> Option<f32> {
        if !self.dragging || !mouse_x.is_finite() {
            return None;
        }
        let frac = self.fraction_for_x(mouse_x);
        Some(self.set_normalized(frac))
    }

    pub fn end_drag(&mut self) {
        self.dragging = false;
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    /// Steps the slider value by `delta` (clamped to `[min, max]`).
    pub fn step_by(&mut self, delta: f32) -> f32 {
        if delta.is_finite() {
            let (lo, hi) = self.sanitized_limits();
            self.min = lo;
            self.max = hi;
            let cur = if self.value.is_finite() {
                self.value
            } else {
                lo
            };
            let next = cur + delta;
            self.value = if next.is_finite() {
                next.clamp(lo, hi)
            } else if delta.is_sign_positive() {
                hi
            } else {
                lo
            };
        }
        self.value
    }
}

/// Authentic Haiku `BSlider` thumb style (`B_BLOCK_THUMB` vs `B_TRIANGLE_THUMB`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliderThumbStyle {
    Block,
    Triangle,
}

/// Authentic Haiku `BSlider` horizontal bar (enabled).
pub fn renku_slider(theme: &HaikuTheme, fraction: f32, width_px: f32) -> Div {
    renku_slider_with_state(theme, fraction, width_px, ControlState::NORMAL)
}

/// Authentic Haiku `BSlider` horizontal bar with `ControlState` support (normal, disabled).
pub fn renku_slider_with_state(
    theme: &HaikuTheme,
    fraction: f32,
    width_px: f32,
    state: ControlState,
) -> Div {
    renku_slider_full(theme, fraction, width_px, state, SliderThumbStyle::Block, None)
}

/// Authentic Haiku `BSlider` with full `BSlider` options: `ControlState`,
/// `SliderThumbStyle` (`Block` or `Triangle`), and optional `UseFillColor`.
pub fn renku_slider_full(
    theme: &HaikuTheme,
    fraction: f32,
    width_px: f32,
    state: ControlState,
    thumb_style: SliderThumbStyle,
    fill_color: Option<u32>,
) -> Div {
    let frac = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let width_px = if width_px.is_finite() {
        width_px.clamp(0.0, 4096.0)
    } else {
        0.0
    };
    let thumb_w = 17.0;
    let thumb_h = 14.0;
    let thumb_x = ((width_px - thumb_w) * frac).floor().max(0.0);
    let thumb_tl = if state.enabled {
        tint_color(theme.control_bg, 1.60)
    } else {
        tint_color(theme.control_bg, 1.30)
    };
    let thumb_br = if state.enabled {
        tint_color(theme.control_bg, 1.65)
    } else {
        tint_color(theme.control_bg, 1.35)
    };
    let thumb_top = tint_color(theme.control_bg, if state.enabled { 0.68 } else { 0.88 });
    let thumb_bot = tint_color(theme.control_bg, if state.enabled { 1.02 } else { 1.00 });
    let is_dark = theme.is_dark();
    let thumb_hi = if is_dark {
        if state.enabled { 0x626262 } else { 0x484848 }
    } else if state.enabled {
        0xf8f8f8
    } else {
        0xebebeb
    };
    let thumb_sh = if is_dark {
        if state.enabled { 0x262626 } else { 0x303030 }
    } else if state.enabled {
        0xc6c6c6
    } else {
        0xdedede
    };
    let ridge_dark = lerp_color(
        theme.control_bg,
        tint_color(theme.control_bg, B_DARKEN_2_TINT),
        0.5,
    );
    let ridge_light = lerp_color(
        theme.control_bg,
        tint_color(theme.control_bg, B_LIGHTEN_2_TINT),
        0.5,
    );
    let tick_dark = tint_color(theme.panel_bg, if state.enabled { 1.14 } else { 1.07 });
    let tick_light = tint_color(theme.panel_bg, if state.enabled { 0.80 } else { 0.90 });

    // Exact 6-row recessed HaikuControlLook::DrawSliderBar groove (y=4..10)
    let bar_rows: [u32; 6] = if is_dark {
        if !state.enabled {
            [theme.panel_bg, 0x3c3c3c, 0x282828, 0x2a2a2a, 0x3e3e3e, theme.panel_bg]
        } else {
            [theme.panel_bg, 0x161616, 0x1f1f1f, 0x242424, 0x484848, theme.panel_bg]
        }
    } else if !state.enabled {
        [
            theme.panel_bg,
            0x989898,
            0xc8c8c8,
            0xd0d0d0,
            0xa2a2a2,
            theme.panel_bg,
        ]
    } else {
        [0xc8c8c8, 0x5c5c5c, 0xb6b6b6, 0xc6c6c6, 0x6e6e6e, 0xe5e5e5]
    };
    let bar_w_u32 = (width_px.clamp(6.0, 4096.0)) as u32;
    let split_x = (2.0 + (width_px - 3.0).max(0.0) * frac).floor().clamp(0.0, width_px);
    let panel_bg = theme.panel_bg;
    // Cache only the static unfilled groove (1 atlas sprite per width/theme)
    // and, when `fill_color` is set, a single static 100%-filled groove clipped
    // to `split_x` via GPUI `overflow_hidden`, eliminating per-drag-pixel GPU
    // atlas sprite churn.
    let unfilled_key = aa_cache_key(0x534c_4944, &(bar_w_u32, state.enabled, panel_bg));
    let unfilled_sprite = cached_aa_image(unfilled_key, move || {
        let mut c = AaCanvas::new(bar_w_u32, 6, panel_bg, 255);
        c.draw_slider_pill_bar(bar_rows, None);
        c
    });
    let mut bar_groove = div()
        .absolute()
        .top(px(4.0))
        .left(px(0.0))
        .w(px(width_px))
        .h(px(6.0))
        .child(img(unfilled_sprite).w(px(width_px)).h(px(6.0)));

    if let Some(fc) = fill_color
        && split_x > 0.0
    {
        let fc_eff = if state.enabled {
            fc
        } else {
            lerp_color(fc, panel_bg, 0.60)
        };
        let fill_top = tint_color(fc_eff, if state.enabled { 1.10 } else { 1.05 });
        let fill_bot = tint_color(fc_eff, if state.enabled { 0.80 } else { 0.90 });
        let fill_grad = haiku_vertical_gradient(&[(fill_top, 0.0), (fill_bot, 255.0)], 2);
        let fill_r0 = fill_grad.first().copied().unwrap_or(fill_top);
        let fill_r1 = fill_grad.get(1).copied().unwrap_or(fill_bot);
        let fill_rows = [
            bar_rows[0],
            tint_color(fc_eff, if state.enabled { 1.50 } else { 1.25 }),
            fill_r0,
            fill_r1,
            tint_color(fc_eff, if state.enabled { 1.40 } else { 1.20 }),
            bar_rows[5],
        ];
        let filled_key = aa_cache_key(0x534c_4946, &(bar_w_u32, state.enabled, fc, panel_bg));
        let filled_sprite = cached_aa_image(filled_key, move || {
            let mut c = AaCanvas::new(bar_w_u32, 6, panel_bg, 255);
            c.draw_slider_pill_bar(bar_rows, Some((fill_rows, bar_w_u32 as f32 + 1.0)));
            c
        });
        let clip_w = if frac >= 0.999 { width_px } else { split_x };
        bar_groove = bar_groove.child(
            div()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .w(px(clip_w))
                .h(px(6.0))
                .overflow_hidden()
                .child(img(filled_sprite).w(px(width_px)).h(px(6.0))),
        );
    }

    let thumb = match thumb_style {
        SliderThumbStyle::Block => {
            let full_thumb = if state.enabled {
                haiku_vertical_gradient(
                    &[
                        (tint_color(theme.control_bg, 0.60), 0.0),
                        (tint_color(theme.control_bg, 0.75), 132.0),
                        (tint_color(theme.control_bg, 0.90), 136.0),
                        (tint_color(theme.control_bg, 1.01), 255.0),
                    ],
                    11,
                )
            } else {
                haiku_vertical_gradient(
                    &[
                        (tint_color(theme.control_bg, 0.80), 0.0),
                        (tint_color(theme.control_bg, 0.875), 132.0),
                        (tint_color(theme.control_bg, 0.95), 136.0),
                        (tint_color(theme.control_bg, 1.005), 255.0),
                    ],
                    11,
                )
            };
            let thumb_grad = haiku_gradient_layer(
                full_thumb.get(1..10).unwrap_or(&full_thumb).to_vec(),
            );

            let shadow_col = if is_dark {
                0x1c1c1c
            } else if state.enabled {
                0xa5a5a5
            } else {
                0xbebebe
            };
            div()
                .absolute()
                .top(px(0.0))
                .left(px(thumb_x))
                .w(px(thumb_w))
                .h(px(thumb_h))
                .pb(px(1.0))
                .pr(px(1.0))
                .bg(rgb(shadow_col))
                .child(
                    div()
                        .size_full()
                        .border_t_1()
                        .border_l_1()
                        .border_color(rgb(thumb_tl))
                        .child(
                            div()
                                .size_full()
                                .border_b_1()
                                .border_r_1()
                                .border_color(rgb(thumb_br))
                                .child(
                                    div()
                                        .size_full()
                                        .border_b_1()
                                        .border_r_1()
                                        .border_color(rgb(thumb_sh))
                                        .child(
                                            div()
                                                .size_full()
                                                .border_t_1()
                                                .border_l_1()
                                                .border_color(rgb(thumb_hi))
                                                .child(
                                                    div()
                                                        .size_full()
                                                        .relative()
                                                        .child(thumb_grad)
                                                        .child(
                                                            div()
                                                                .size_full()
                                                                .relative()
                                                                .flex()
                                                                .flex_row()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(div().w(px(1.0)).h(px(7.0)).bg(rgb(ridge_dark)))
                                                                .child(div().w(px(1.0)).h(px(7.0)).bg(rgb(ridge_light))),
                                                        ),
                                                ),
                                        ),
                                ),
                        ),
                )
        }
        SliderThumbStyle::Triangle => {
            // Geometric upward-pointing HaikuControlLook::DrawSliderTriangle thumb
            div()
                .absolute()
                .top(px(8.0))
                .left(px(thumb_x + 2.0))
                .w(px(13.0))
                .h(px(8.0))
                .flex()
                .flex_col()
                .items_center()
                .children([1.0, 3.0, 5.0, 7.0, 9.0, 11.0, 13.0].into_iter().enumerate().map(
                    move |(row, w)| {
                        let c = if row == 0 || row == 6 {
                            thumb_tl
                        } else {
                            lerp_color(thumb_top, thumb_bot, row as f32 / 6.0)
                        };
                        div().w(px(w)).h(px(1.0)).bg(rgb(c))
                    },
                ))
        }
    };

    let hash_span = (width_px - 11.1).max(0.0);
    let hash_row = div()
        .absolute()
        .top(px(19.0))
        .left(px(0.0))
        .w(px(width_px))
        .h(px(5.0))
        .relative()
        .children((0..11).map(move |i| {
            let x = (5.0 + (i as f32) * hash_span / 10.0).floor();
            div()
                .absolute()
                .top(px(0.0))
                .left(px(x))
                .w(px(2.0))
                .h(px(5.0))
                .flex()
                .flex_row()
                .child(div().w(px(1.0)).h_full().bg(rgb(tick_dark)))
                .child(div().w(px(1.0)).h_full().bg(rgb(tick_light)))
        }));

    div()
        .w(px(width_px))
        .h(px(24.0))
        .relative()
        .child(bar_groove)
        .child(thumb)
        .child(hash_row)
}

/// Interactive authentic Haiku `BSlider` wired to `SliderState` + `on_mouse_down`
/// (pair with `on_mouse_move` -> `state.drag_to(x)` and `on_mouse_up` -> `state.end_drag()`
/// on the enclosing view for smooth 60/120Hz dragging).
#[allow(clippy::too_many_arguments)]
pub fn renku_slider_interactive<F>(
    theme: &HaikuTheme,
    state: &SliderState,
    width_px: f32,
    ctrl_state: ControlState,
    thumb_style: SliderThumbStyle,
    fill_color: Option<u32>,
    on_mouse_down: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let base = renku_slider_full(
        theme,
        state.normalized(),
        width_px,
        ctrl_state,
        thumb_style,
        fill_color,
    );
    if ctrl_state.enabled {
        base.cursor_pointer()
            .on_mouse_down(MouseButton::Left, on_mouse_down)
    } else {
        base
    }
}

/// Interactive theme-aware continuous pill slider (for Control Center, Media
/// controls, and Settings) with full-area `on_mouse_down` click-and-drag
/// capture and a visible active halo while the thumb button is grabbed.
pub fn renku_smooth_slider<F>(
    theme: &HaikuTheme,
    state: &SliderState,
    width_px: f32,
    fill_color: u32,
    ctrl_state: ControlState,
    on_mouse_down: F,
) -> Div
where
    F: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let is_dark = theme.is_dark();
    let frac = state.normalized();
    let track_w = if width_px.is_finite() {
        width_px.clamp(32.0, 4096.0)
    } else {
        32.0
    };
    let thumb_d = 18.0;
    let thumb_x = ((track_w - thumb_d) * frac).clamp(0.0, track_w - thumb_d);

    let track_bg = if is_dark { 0x222222 } else { 0xd2d2d2 };
    let track_border = if is_dark { 0x4c4c4c } else { 0xb5b5b5 };
    let active_fill = if ctrl_state.enabled {
        fill_color
    } else {
        lerp_color(fill_color, track_bg, 0.55)
    };
    let thumb_bg = if is_dark {
        if state.dragging { 0xffffff } else { 0xe2e2e2 }
    } else if state.dragging {
        0xf0f6fc
    } else {
        0xffffff
    };
    let thumb_border = if state.dragging {
        active_fill
    } else if is_dark {
        0x707070
    } else {
        0x828282
    };

    let thumb = if state.dragging {
        div()
            .absolute()
            .top(px(3.0))
            .left(px(thumb_x))
            .w(px(thumb_d))
            .h(px(thumb_d))
            .rounded(px(thumb_d * 0.5))
            .bg(rgb(thumb_bg))
            .border_2()
            .border_color(rgb(thumb_border))
    } else {
        div()
            .absolute()
            .top(px(3.0))
            .left(px(thumb_x))
            .w(px(thumb_d))
            .h(px(thumb_d))
            .rounded(px(thumb_d * 0.5))
            .bg(rgb(thumb_bg))
            .border_1()
            .border_color(rgb(thumb_border))
    };

    let slider = div()
        .relative()
        .w(px(track_w))
        .h(px(24.0))
        .flex()
        .items_center()
        .child(
            div()
                .w_full()
                .h(px(8.0))
                .rounded(px(4.0))
                .bg(rgb(track_bg))
                .border_1()
                .border_color(rgb(track_border))
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(frac))
                        .rounded(px(3.0))
                        .bg(rgb(active_fill)),
                ),
        )
        .child(thumb);

    if ctrl_state.enabled {
        slider
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, on_mouse_down)
    } else {
        slider
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowDirection {
    Up,
    Down,
    Left,
    Right,
}

/// Pure-Rust 4×4 supersampled antialiased triangle matching `HaikuControlLook::DrawArrowShape()`.
pub fn renku_arrow(direction: ArrowDirection, color: u32) -> Div {
    let dir_id = match direction {
        ArrowDirection::Up => 0u64,
        ArrowDirection::Down => 1u64,
        ArrowDirection::Left => 2u64,
        ArrowDirection::Right => 3u64,
    };
    let (w, h) = match direction {
        ArrowDirection::Up | ArrowDirection::Down => (9u32, 5u32),
        ArrowDirection::Left | ArrowDirection::Right => (5u32, 9u32),
    };
    let key = aa_cache_key(0x4152_5257, &(dir_id, color));
    let sprite = cached_aa_image(key, move || {
        let mut c = AaCanvas::new(w, h, 0x000000, 0);
        match direction {
            ArrowDirection::Up => c.fill_triangle((4.5, 0.3), (0.3, 4.7), (8.7, 4.7), color),
            ArrowDirection::Down => c.fill_triangle((0.3, 0.3), (8.7, 0.3), (4.5, 4.7), color),
            ArrowDirection::Left => c.fill_triangle((0.3, 4.5), (4.7, 0.3), (4.7, 8.7), color),
            ArrowDirection::Right => c.fill_triangle((0.3, 0.3), (4.7, 4.5), (0.3, 8.7), color),
        }
        c
    });
    div()
        .w(px(w as f32))
        .h(px(h as f32))
        .flex_shrink_0()
        .child(img(sprite).w(px(w as f32)).h(px(h as f32)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separators_labels_boxes_tooltips_badges_and_keycaps_build_cleanly() {
        let t = HaikuTheme::default();
        let _ = renku_separator(&t);
        let _ = renku_separator_vertical(&t);
        for align in [
            TextAlignment::Left,
            TextAlignment::Center,
            TextAlignment::Right,
        ] {
            let _ = renku_string_view(&t, "Status", align);
        }
        let _ = renku_tooltip(&t, "Helpful hint");
        let _ = renku_group_frame(&t, div());
        let _ = renku_box(&t);
        let _ = renku_labeled_box(&t, Some("Appearance"), div());
        let _ = renku_labeled_box(&t, None, div());
        let _ = renku_badge(&t, "Application");
        let _ = renku_keycap(&t, "Alt+Space");
    }

    #[test]
    fn checkbox_and_radio_build_across_all_states_and_labels() {
        let t = HaikuTheme::default();
        let states = [
            ControlState::NORMAL,
            ControlState::FOCUSED,
            ControlState::DISABLED,
        ];
        for state in states {
            for checked in [false, true] {
                let _ = renku_checkbox_with_state(&t, "Option", checked, state, |_, _, _| {});
                let _ = renku_checkbox_with_state(&t, "", checked, state, |_, _, _| {});
                let _ = renku_radio_button_with_state(&t, "Choice", checked, state, |_, _, _| {});
                let _ = renku_radio_button_with_state(&t, "", checked, state, |_, _, _| {});
            }
        }
        let _ = renku_checkbox(&t, "Default", true, |_, _, _| {});
        let _ = renku_radio_button(&t, "Default", false, |_, _, _| {});
    }

    #[test]
    fn slider_handles_extreme_fractions_widths_thumb_styles_and_fill_colors() {
        let t = HaikuTheme::default();
        for frac in [f32::NAN, f32::NEG_INFINITY, -5.0, 0.0, 0.5, 1.0, 99.0, f32::INFINITY] {
            for width in [f32::NAN, f32::NEG_INFINITY, -10.0, 0.0, 6.0, 240.0, f32::INFINITY] {
                for style in [SliderThumbStyle::Block, SliderThumbStyle::Triangle] {
                    let _ = renku_slider_full(
                        &t,
                        frac,
                        width,
                        ControlState::NORMAL,
                        style,
                        Some(0x3296ff),
                    );
                    let _ = renku_slider_full(
                        &t,
                        frac,
                        width,
                        ControlState::DISABLED,
                        style,
                        None,
                    );
                }
            }
        }
        let _ = renku_slider(&t, 0.42, 200.0);
        let _ = renku_slider_with_state(&t, 0.42, 200.0, ControlState::DISABLED);

        // Mutated inverted/NaN public bounds on SliderState never panic in clamp
        let mut s = SliderState::new(0.5);
        s.min = 10.0;
        s.max = 2.0;
        s.set_value(5.0);
        assert_eq!((s.min, s.max, s.value), (2.0, 10.0, 5.0));
        s.min = f32::NAN;
        s.max = f32::INFINITY;
        assert_eq!(s.normalized(), 0.0);
        let _ = s.step_by(1.0);
        let _ = renku_smooth_slider(&t, &s, f32::NAN, 0x336698, ControlState::NORMAL, |_, _, _| {});
        let _ = renku_smooth_slider(&t, &s, -25.0, 0x336698, ControlState::NORMAL, |_, _, _| {});
    }

    #[test]
    fn slider_state_tracks_click_drag_bounds_and_stepping_cleanly() {
        let mut s = SliderState::new(0.25);
        assert!(!s.is_dragging());
        assert_eq!(s.normalized(), 0.25);

        // Track from x=20..220 (width=200), thumb=16 => usable center travel 28..212 (184px)
        let v_mid = s.begin_drag(120.0, 20.0, 200.0, 16.0);
        assert!(s.is_dragging());
        assert!((v_mid - 0.5).abs() < 0.01, "expected ~0.5, got {v_mid}");

        // Dragging smoothly right to track right edge clamps cleanly to 1.0
        assert_eq!(s.drag_to(500.0), Some(1.0));
        assert_eq!(s.normalized(), 1.0);

        // Dragging left past track start clamps cleanly to 0.0
        assert_eq!(s.drag_to(-50.0), Some(0.0));
        assert_eq!(s.normalized(), 0.0);

        // Non-finite drag coordinate is ignored safely
        assert_eq!(s.drag_to(f32::NAN), None);

        s.end_drag();
        assert!(!s.is_dragging());
        assert_eq!(s.drag_to(120.0), None);

        // Step clamping
        assert!((s.step_by(0.1) - 0.1).abs() < 1e-5);
        assert_eq!(s.step_by(-1.0), 0.0);
    }

    #[test]
    fn interactive_and_smooth_sliders_build_in_light_and_dark_themes() {
        for theme in [HaikuTheme::default(), HaikuTheme::dark()] {
            let mut st = SliderState::new(0.6);
            st.dragging = true;
            let _ = renku_slider_interactive(
                &theme,
                &st,
                280.0,
                ControlState::NORMAL,
                SliderThumbStyle::Block,
                Some(0x336698),
                |_, _, _| {},
            );
            let _ = renku_smooth_slider(
                &theme,
                &st,
                280.0,
                0x336698,
                ControlState::NORMAL,
                |_, _, _| {},
            );
            let _ = renku_smooth_slider(
                &theme,
                &st,
                280.0,
                0x336698,
                ControlState::DISABLED,
                |_, _, _| {},
            );
        }
    }

    #[test]
    fn arrows_render_for_all_four_directions() {
        for dir in [
            ArrowDirection::Up,
            ArrowDirection::Down,
            ArrowDirection::Left,
            ArrowDirection::Right,
        ] {
            let _ = renku_arrow(dir, 0x333333);
        }
    }
}

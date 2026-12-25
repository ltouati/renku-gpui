// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BSpinner` and `BDecimalSpinner` (numeric `BTextControl`
//! paired with stacked beveled Up/Down stepper arrow buttons).

use crate::controls::{ArrowDirection, renku_arrow};
use crate::theme::{ControlState, HaikuTheme, glossy_gradient_color, tint_color};
use gpui::{
    Div, InteractiveElement, MouseButton, MouseDownEvent, ParentElement, Styled, Window, div, px,
    rgb,
};

#[derive(Debug, Clone, PartialEq)]
pub struct SpinnerState {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub precision: usize,
}

impl SpinnerState {
    pub fn integer(value: i64, min: i64, max: i64) -> Self {
        Self {
            value: (value.clamp(min, max)) as f64,
            min: min as f64,
            max: max as f64,
            step: 1.0,
            precision: 0,
        }
    }

    pub fn decimal(value: f64, min: f64, max: f64, step: f64, precision: usize) -> Self {
        Self {
            value: value.clamp(min, max),
            min,
            max,
            step: step.abs().max(1e-9),
            precision,
        }
    }

    pub fn increment(&mut self) {
        self.value = (self.value + self.step).clamp(self.min, self.max);
    }

    pub fn decrement(&mut self) {
        self.value = (self.value - self.step).clamp(self.min, self.max);
    }

    pub fn formatted(&self) -> String {
        if self.precision == 0 {
            format!("{}", self.value.round() as i64)
        } else {
            format!("{:.*}", self.precision, self.value)
        }
    }
}

/// Renders an authentic Haiku `BSpinner` / `BDecimalSpinner`.
pub fn renku_spinner<FInc, FDec>(
    theme: &HaikuTheme,
    state: &SpinnerState,
    width_px: f32,
    ctrl_state: ControlState,
    on_increment: FInc,
    on_decrement: FDec,
) -> Div
where
    FInc: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    FDec: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
{
    let m = theme.metrics();
    let h = (m.plain_font + 14.0).ceil();
    let recess_tl = if ctrl_state.enabled {
        tint_color(theme.panel_bg, 1.074)
    } else {
        theme.panel_bg
    };
    let recess_br = if ctrl_state.enabled {
        tint_color(theme.panel_bg, 0.62)
    } else {
        theme.panel_bg
    };
    let (inner_tl, inner_br) = if !ctrl_state.enabled {
        (0xb7b7b7, 0xb7b7b7)
    } else if ctrl_state.focused {
        (theme.navigation_base, theme.navigation_base)
    } else {
        (0x818181, 0x858585)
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
    let arrow_col = if ctrl_state.enabled { 0x333333 } else { 0x909090 };
    let btn_border = if ctrl_state.enabled { 0x909090 } else { 0xb7b7b7 };
    let btn_bg = glossy_gradient_color(theme.control_bg, 0.63, 0.76, 0.94, 1.01, 0.35);

    let make_step_btn = |dir: ArrowDirection, cb: Box<dyn Fn(&MouseDownEvent, &mut Window, &mut gpui::App)>| {
        let mut b = div()
            .w(px(18.0))
            .flex_1()
            .bg(rgb(btn_bg))
            .border_l_1()
            .border_color(rgb(btn_border))
            .flex()
            .items_center()
            .justify_center()
            .child(renku_arrow(dir, arrow_col));
        if ctrl_state.enabled {
            b = b.on_mouse_down(MouseButton::Left, move |ev, win, cx| cb(ev, win, cx));
        }
        b
    };

    let stepper = div()
        .w(px(18.0))
        .h_full()
        .flex()
        .flex_col()
        .child(
            make_step_btn(ArrowDirection::Up, Box::new(on_increment))
                .border_b_1()
                .border_color(rgb(btn_border)),
        )
        .child(make_step_btn(ArrowDirection::Down, Box::new(on_decrement)));

    let inner = div()
        .size_full()
        .bg(rgb(bg_col))
        .flex()
        .flex_row()
        .items_center()
        .child(
            div()
                .flex_1()
                .px(px(8.0))
                .text_size(px(m.plain_font))
                .text_color(rgb(fg_col))
                .child(state.formatted()),
        )
        .child(stepper);

    div()
        .w(px(width_px))
        .h(px(h))
        .border_t_1()
        .border_l_1()
        .border_color(rgb(recess_tl))
        .child(
            div()
                .size_full()
                .border_b_1()
                .border_r_1()
                .border_color(rgb(recess_br))
                .child(
                    div()
                        .size_full()
                        .border_t_1()
                        .border_l_1()
                        .border_color(rgb(inner_tl))
                        .child(
                            div()
                                .size_full()
                                .border_b_1()
                                .border_r_1()
                                .border_color(rgb(inner_br))
                                .child(inner),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_and_decimal_spinners_clamp_and_format() {
        let mut s = SpinnerState::integer(9, 0, 10);
        s.increment();
        s.increment();
        assert_eq!(s.formatted(), "10");
        s.decrement();
        assert_eq!(s.formatted(), "9");

        let mut d = SpinnerState::decimal(1.25, 0.0, 2.0, 0.25, 2);
        d.increment();
        assert_eq!(d.formatted(), "1.50");
    }
}

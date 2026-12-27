// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BSpinner` and `BDecimalSpinner` (numeric `BTextControl`
//! paired with stacked beveled Up/Down stepper arrow buttons).

use crate::controls::{ArrowDirection, renku_arrow};
use crate::frame::{FrameColors, bevel_frame, recessed_outer_frame};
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

const MAX_SPINNER_PRECISION: usize = 16;

impl SpinnerState {
    pub fn integer(value: i64, min: i64, max: i64) -> Self {
        let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
        Self {
            value: value.clamp(lo, hi) as f64,
            min: lo as f64,
            max: hi as f64,
            step: 1.0,
            precision: 0,
        }
    }

    pub fn decimal(value: f64, min: f64, max: f64, step: f64, precision: usize) -> Self {
        let lo = if min.is_finite() { min } else { 0.0 };
        let hi = if max.is_finite() { max } else { lo };
        let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
        let val = if value.is_finite() {
            value.clamp(lo, hi)
        } else {
            lo
        };
        let clean_step = if step.is_finite() {
            step.abs().max(1e-9)
        } else {
            1.0
        };
        Self {
            value: val,
            min: lo,
            max: hi,
            step: clean_step,
            precision: precision.min(MAX_SPINNER_PRECISION),
        }
    }

    fn sanitized_limits(&self) -> (f64, f64) {
        let lo = if self.min.is_finite() { self.min } else { 0.0 };
        let hi = if self.max.is_finite() { self.max } else { lo };
        if lo <= hi { (lo, hi) } else { (hi, lo) }
    }

    pub fn increment(&mut self) {
        let (lo, hi) = self.sanitized_limits();
        self.min = lo;
        self.max = hi;
        let step = if self.step.is_finite() {
            self.step.abs()
        } else {
            1.0
        };
        let cur = if self.value.is_finite() { self.value } else { lo };
        let next = cur + step;
        self.value = if next.is_finite() {
            next.clamp(lo, hi)
        } else {
            hi
        };
    }

    pub fn decrement(&mut self) {
        let (lo, hi) = self.sanitized_limits();
        self.min = lo;
        self.max = hi;
        let step = if self.step.is_finite() {
            self.step.abs()
        } else {
            1.0
        };
        let cur = if self.value.is_finite() { self.value } else { lo };
        let next = cur - step;
        self.value = if next.is_finite() {
            next.clamp(lo, hi)
        } else {
            lo
        };
    }

    pub fn formatted(&self) -> String {
        let prec = self.precision.min(MAX_SPINNER_PRECISION);
        let val = if self.value.is_finite() {
            self.value
        } else {
            0.0
        };
        if prec == 0 {
            format!("{}", val.round() as i64)
        } else {
            format!("{:.*}", prec, val)
        }
    }
}

type StepClickFn = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut gpui::App)>;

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
    let width_px = if width_px.is_finite() {
        width_px.clamp(36.0, 4096.0)
    } else {
        36.0
    };
    let h = (m.plain_font + 14.0).ceil();
    let inner_colors = if !ctrl_state.enabled {
        FrameColors::uniform(0xb7b7b7)
    } else if ctrl_state.focused {
        FrameColors::uniform(theme.navigation_base)
    } else {
        FrameColors::new(0x818181, 0x858585)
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

    let make_step_btn = |dir: ArrowDirection, cb: StepClickFn| {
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
        .child(recessed_outer_frame(
            theme,
            ctrl_state.enabled,
            bevel_frame(inner_colors, inner),
        ))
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

    #[test]
    fn spinner_normalizes_inverted_bounds_without_panicking() {
        let s = SpinnerState::integer(5, 10, 0);
        assert_eq!((s.min, s.max, s.value), (0.0, 10.0, 5.0));

        let d = SpinnerState::decimal(5.0, 10.0, 0.0, -0.5, 1);
        assert_eq!((d.min, d.max, d.value), (0.0, 10.0, 5.0));
    }

    #[test]
    fn spinner_handles_non_finite_inputs_and_renders_all_states() {
        let mut s = SpinnerState::decimal(f64::NAN, f64::NEG_INFINITY, f64::INFINITY, f64::NAN, 2);
        assert!(s.value.is_finite());
        assert_eq!(s.formatted(), "0.00");
        s.increment();
        assert_eq!(s.formatted(), "0.00"); // clamped to [0, 0]

        let mut int_s = SpinnerState::integer(0, 0, 5);
        int_s.decrement();
        assert_eq!(int_s.formatted(), "0");

        // Directly mutated inverted public min/max bounds never panic in increment/decrement
        int_s.min = 10.0;
        int_s.max = 2.0;
        int_s.increment();
        assert_eq!((int_s.min, int_s.max), (2.0, 10.0));
        assert!(int_s.value >= 2.0 && int_s.value <= 10.0);

        let t = HaikuTheme::default();
        for state in [
            ControlState::NORMAL,
            ControlState::FOCUSED,
            ControlState::DISABLED,
        ] {
            let _ = renku_spinner(&t, &int_s, 110.0, state, |_, _, _| {}, |_, _, _| {});
        }
        let _ = renku_spinner(&t, &int_s, f32::NAN, ControlState::NORMAL, |_, _, _| {}, |_, _, _| {});
    }
}

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BOptionControl` trait and `BOptionPopUp` widget
//! (`OptionControl.h` / `OptionPopUp.h`), DRY-composed on top of `BMenuField`.

use crate::control::Control;
use crate::menu::{MenuFieldState, MenuItem, renku_menu_field_with_state};
use crate::theme::{ControlState, HaikuTheme};
use gpui::{Div, MouseDownEvent, Window};

/// Base contract for Haiku `BOptionControl` (`OptionControl.h`).
/// Object-safe (`dyn OptionControl`).
pub trait OptionControl: Control {
    fn add_option(&mut self, name: &str, value: i32);
    fn count_options(&self) -> usize;
    fn selected_option(&self) -> Option<(&str, i32)>;
    fn select_option_for(&mut self, value: i32) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionEntry {
    pub name: String,
    pub value: i32,
}

/// Stateful model for Haiku's `BOptionPopUp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionPopUpState {
    label: String,
    options: Vec<OptionEntry>,
    selected_index: Option<usize>,
    enabled: bool,
    pub open: bool,
}

impl OptionPopUpState {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            options: Vec::new(),
            selected_index: None,
            enabled: true,
            open: false,
        }
    }

    pub fn toggle(&mut self) {
        if self.enabled {
            self.open = !self.open;
        }
    }

    pub fn select_index(&mut self, index: usize) -> bool {
        if index < self.options.len() {
            self.selected_index = Some(index);
            self.open = false;
            true
        } else {
            false
        }
    }

    fn to_menu_field_state(&self) -> MenuFieldState {
        MenuFieldState {
            items: self
                .options
                .iter()
                .map(|o| MenuItem::action(o.name.clone()))
                .collect(),
            selected: self.selected_index.unwrap_or(0),
            open: self.open,
        }
    }
}

impl Control for OptionPopUpState {
    fn label(&self) -> &str {
        &self.label
    }

    fn set_label(&mut self, label: &str) {
        self.label = label.to_string();
    }

    fn value(&self) -> i32 {
        self.selected_option().map(|(_, v)| v).unwrap_or(0)
    }

    fn set_value(&mut self, value: i32) {
        self.select_option_for(value);
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.open = false;
        }
    }
}

impl OptionControl for OptionPopUpState {
    fn add_option(&mut self, name: &str, value: i32) {
        self.options.push(OptionEntry {
            name: name.to_string(),
            value,
        });
        if self.selected_index.is_none() {
            self.selected_index = Some(0);
        }
    }

    fn count_options(&self) -> usize {
        self.options.len()
    }

    fn selected_option(&self) -> Option<(&str, i32)> {
        self.selected_index
            .and_then(|i| self.options.get(i))
            .map(|e| (e.name.as_str(), e.value))
    }

    fn select_option_for(&mut self, value: i32) -> bool {
        if let Some(idx) = self.options.iter().position(|e| e.value == value) {
            self.selected_index = Some(idx);
            self.open = false;
            true
        } else {
            false
        }
    }
}

/// Renders an authentic Haiku `BOptionPopUp` by delegating to `renku_menu_field_with_state`.
pub fn renku_option_popup<FT, FS>(
    theme: &HaikuTheme,
    state: &OptionPopUpState,
    min_width_px: f32,
    on_toggle: FT,
    on_select: FS,
) -> Div
where
    FT: Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    FS: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let mf = state.to_menu_field_state();
    let label = if state.label.is_empty() {
        None
    } else {
        Some(state.label.as_str())
    };
    let ctrl_state = ControlState {
        enabled: state.enabled,
        focused: false,
        pressed: false,
    };
    renku_menu_field_with_state(theme, label, &mf, min_width_px, ctrl_state, on_toggle, on_select)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_popup_selects_by_value_and_honors_control_trait() {
        let mut op = OptionPopUpState::new("Scale:");
        op.add_option("100%", 100);
        op.add_option("150%", 150);
        op.add_option("200%", 200);

        assert_eq!(op.count_options(), 3);
        assert_eq!(op.selected_option(), Some(("100%", 100)));
        assert_eq!(op.value(), 100);

        assert!(op.select_option_for(200));
        assert_eq!(op.selected_option(), Some(("200%", 200)));
        assert_eq!(op.value(), 200);

        assert!(!op.select_option_for(999));
        op.set_value(150);
        assert_eq!(op.selected_option(), Some(("150%", 150)));
    }

    #[test]
    fn option_popup_empty_disable_closes_popup_and_renders() {
        let mut op = OptionPopUpState::new("");
        assert_eq!(op.selected_option(), None);
        assert_eq!(op.value(), 0);
        assert!(!op.select_index(0));

        op.set_label("Refresh:");
        assert_eq!(op.label(), "Refresh:");
        op.add_option("60 Hz", 60);
        op.add_option("120 Hz", 120);
        assert!(op.select_index(1));
        assert!(!op.select_index(99));

        op.toggle();
        assert!(op.open);
        op.set_enabled(false);
        assert!(!op.is_enabled());
        assert!(!op.open);
        op.toggle(); // disabled toggle is a no-op
        assert!(!op.open);

        let t = HaikuTheme::default();
        let _ = renku_option_popup(&t, &op, 160.0, |_, _, _| {}, |_, _, _, _| {});
    }
}

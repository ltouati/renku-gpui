// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! SOLID base `Control` trait mirroring Haiku's `BControl` (`Control.h`).

use crate::theme::ControlState;

/// Standard Haiku `B_CONTROL_OFF` value.
pub const B_CONTROL_OFF: i32 = 0;
/// Standard Haiku `B_CONTROL_ON` value.
pub const B_CONTROL_ON: i32 = 1;
/// Standard Haiku `B_CONTROL_PARTIALLY_ON` value.
pub const B_CONTROL_PARTIALLY_ON: i32 = 2;

/// Base contract shared by interactive Haiku controls (`BControl`).
/// Object-safe (`dyn Control`) for polymorphic control collections.
pub trait Control {
    fn label(&self) -> &str;
    fn set_label(&mut self, label: &str);
    fn value(&self) -> i32;
    fn set_value(&mut self, value: i32);
    fn is_enabled(&self) -> bool;
    fn set_enabled(&mut self, enabled: bool);

    fn control_state(&self) -> ControlState {
        ControlState {
            enabled: self.is_enabled(),
            focused: false,
            pressed: false,
        }
    }
}

/// Stateful model for a `BCheckBox` implementing `Control`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckBoxState {
    label: String,
    value: i32,
    enabled: bool,
}

impl CheckBoxState {
    pub fn new(label: impl Into<String>, checked: bool) -> Self {
        Self {
            label: label.into(),
            value: if checked { B_CONTROL_ON } else { B_CONTROL_OFF },
            enabled: true,
        }
    }

    pub fn is_checked(&self) -> bool {
        self.value != B_CONTROL_OFF
    }

    pub fn toggle(&mut self) {
        if self.enabled {
            self.value = if self.is_checked() {
                B_CONTROL_OFF
            } else {
                B_CONTROL_ON
            };
        }
    }
}

impl Control for CheckBoxState {
    fn label(&self) -> &str {
        &self.label
    }

    fn set_label(&mut self, label: &str) {
        self.label = label.to_string();
    }

    fn value(&self) -> i32 {
        self.value
    }

    fn set_value(&mut self, value: i32) {
        self.value = value;
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkbox_state_honors_bcontrol_contract() {
        let mut cb = CheckBoxState::new("Enable HiDPI", false);
        assert_eq!(cb.label(), "Enable HiDPI");
        assert_eq!(cb.value(), B_CONTROL_OFF);
        assert!(cb.is_enabled());

        cb.toggle();
        assert_eq!(cb.value(), B_CONTROL_ON);
        assert!(cb.is_checked());

        cb.set_enabled(false);
        cb.toggle();
        assert_eq!(cb.value(), B_CONTROL_ON);
        assert!(!cb.control_state().enabled);
    }

    #[test]
    fn checkbox_supports_partially_on_label_updates_and_dyn_control() {
        let mut cb = CheckBoxState::new("Initial", false);
        cb.set_label("Renamed");
        cb.set_value(B_CONTROL_PARTIALLY_ON);
        assert_eq!(cb.label(), "Renamed");
        assert!(cb.is_checked());

        // Toggling from partially-on transitions to off
        cb.toggle();
        assert_eq!(cb.value(), B_CONTROL_OFF);
        assert!(!cb.is_checked());

        // Verify trait-object (LSP) dispatch
        let dyn_ctrl: &mut dyn Control = &mut cb;
        dyn_ctrl.set_value(B_CONTROL_ON);
        assert_eq!(dyn_ctrl.value(), B_CONTROL_ON);
        assert!(dyn_ctrl.control_state().enabled);
    }
}

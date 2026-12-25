// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic RenkuOS / Haiku Interface Kit widgets for GPUI.
//!
//! Mirrors `HaikuControlLook`, `BButton`, `BTextControl`, `BScrollBar`,
//! `BListView`, `BCheckBox`, `BRadioButton`, `BSlider`, `BBox`, and
//! `BSeparatorView` using exact `InterfaceDefs.h` tint math and live
//! system `ui_color` / `be_plain_font` / `scroll_bar_info` queries.

pub mod button;
pub mod controls;
pub mod scrollbar;
pub mod text_control;
pub mod theme;

pub use button::{ButtonStyle, renku_button};
pub use controls::{
    renku_badge, renku_box, renku_checkbox, renku_keycap, renku_radio_button, renku_separator,
    renku_slider,
};
pub use scrollbar::{ScrollBarState, renku_vertical_scrollbar};
pub use text_control::{TextInputState, renku_text_control};
pub use theme::{
    B_DARKEN_1_TINT, B_DARKEN_2_TINT, B_DARKEN_3_TINT, B_DARKEN_4_TINT, B_DARKEN_MAX_TINT,
    B_LIGHTEN_1_TINT, B_LIGHTEN_2_TINT, B_LIGHTEN_MAX_TINT, ControlLookMetrics, HaikuTheme,
    IconCache, tint_color,
};

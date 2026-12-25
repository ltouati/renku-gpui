// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic RenkuOS / Haiku Interface Kit widgets for GPUI.
//!
//! Mirrors `HaikuControlLook`, `BButton`, `BTextControl`, `BScrollBar`,
//! `BListView`, `BCheckBox`, `BRadioButton`, `BSlider`, `BBox`, and
//! `BSeparatorView` using exact `InterfaceDefs.h` tint math and live
//! system `ui_color` / `be_plain_font` / `scroll_bar_info` queries.

pub mod alert;
pub mod button;
pub mod controls;
pub mod menu;
pub mod outline_list;
pub mod scrollbar;
pub mod status_bar;
pub mod tab_view;
pub mod text_control;
pub mod theme;

pub use alert::{AlertState, AlertType, renku_alert_modal};
pub use button::{ButtonStyle, renku_button, renku_button_with_state};
pub use controls::{
    ArrowDirection, renku_arrow, renku_badge, renku_box, renku_checkbox, renku_checkbox_with_state,
    renku_keycap, renku_labeled_box, renku_radio_button, renku_radio_button_with_state,
    renku_separator, renku_slider, renku_slider_with_state,
};
pub use menu::{
    MenuFieldState, MenuItem, renku_menu_field, renku_menu_field_with_state, renku_popup_menu,
};
pub use outline_list::{OutlineListState, OutlineNode, renku_outline_list};
pub use scrollbar::{ScrollBarState, renku_vertical_scrollbar};
pub use status_bar::{B_STATUS_BAR_COLOR, StatusBarState, renku_status_bar};
pub use tab_view::{TabViewState, renku_tab, renku_tab_bar, renku_tab_view};
pub use text_control::{TextInputState, renku_text_control, renku_text_control_with_state};
pub use theme::{
    B_DARKEN_1_TINT, B_DARKEN_2_TINT, B_DARKEN_3_TINT, B_DARKEN_4_TINT, B_DARKEN_MAX_TINT,
    B_LIGHTEN_1_TINT, B_LIGHTEN_2_TINT, B_LIGHTEN_MAX_TINT, ControlLookMetrics, ControlState,
    HaikuTheme, IconCache, tint_color,
};

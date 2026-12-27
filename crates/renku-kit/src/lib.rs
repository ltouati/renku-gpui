// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

#![forbid(unsafe_code)]
#![feature(portable_simd)]

//! Authentic RenkuOS / Haiku Interface Kit widgets for GPUI.
//!
//! Mirrors `HaikuControlLook`, `BButton`, `BTextControl`, `BScrollBar`,
//! `BListView`, `BCheckBox`, `BRadioButton`, `BSlider`, `BBox`, and
//! `BSeparatorView` using exact `InterfaceDefs.h` tint math and live
//! system `ui_color` / `be_plain_font` / `scroll_bar_info` queries.

pub mod aa;
pub mod about_window;
pub mod alert;
pub mod button;
pub mod card_view;
pub mod channel_slider;
pub mod color_control;
pub mod column_list;
pub mod control;
pub mod controls;
pub mod dragger;
pub mod frame;
pub mod layout;
pub mod list_view;
pub mod menu;
pub mod menu_bar;
pub mod option_popup;
pub mod os_util;
pub mod outline_list;
pub mod scroll_view;
pub mod scrollbar;
pub mod spinner;
pub mod split_view;
pub mod status_bar;
pub mod tab_view;
pub mod text_control;
pub mod text_view;
pub mod theme;

pub use aa::{
    AaCanvas, AaImageCache, MAX_AA_CACHE_ENTRIES, MAX_AA_CANVAS_DIM, aa_cache_key, cached_aa_image,
};
pub use about_window::{AboutInfo, renku_about_window};
pub use alert::{AlertState, AlertType, renku_alert_modal};
pub use button::{
    ButtonStyle, renku_button, renku_button_with_popup, renku_button_with_state,
    renku_picture_button,
};
pub use card_view::{CardViewState, renku_card_view};
pub use channel_slider::{ChannelControl, ChannelSliderState, renku_channel_slider};
pub use color_control::{ColorControlState, renku_color_control};
pub use column_list::{ColumnListState, ColumnSpec, SortOrder, renku_column_list_view};
pub use control::{
    B_CONTROL_OFF, B_CONTROL_ON, B_CONTROL_PARTIALLY_ON, CheckBoxState, Control,
};
pub use controls::{
    ArrowDirection, SliderState, SliderThumbStyle, TextAlignment, renku_arrow, renku_badge,
    renku_box, renku_checkbox, renku_checkbox_with_state, renku_group_frame, renku_keycap,
    renku_labeled_box, renku_radio_button, renku_radio_button_with_state, renku_separator,
    renku_separator_vertical, renku_slider, renku_slider_full, renku_slider_interactive,
    renku_slider_with_state, renku_smooth_slider, renku_string_view, renku_tooltip,
};
pub use dragger::renku_dragger;
pub use frame::{
    FrameColors, bevel_frame, haiku_gradient_layer, haiku_vertical_gradient, recessed_outer_frame,
};
pub use layout::{
    Alignment, HAlignment, VAlignment, renku_grid_view, renku_group_view, renku_space_glue,
    renku_space_strut,
};
pub use list_view::{ListItem, ListSelectionMode, ListViewState, StringItem, renku_list_view};
pub use menu::{
    MenuFieldState, MenuItem, renku_menu_field, renku_menu_field_with_state, renku_popup_menu,
};
pub use menu_bar::{MenuBarState, TopMenu, renku_menu_bar};
pub use option_popup::{OptionControl, OptionEntry, OptionPopUpState, renku_option_popup};
pub use os_util::{
    atomic_write_private, create_private_dir_all, read_bounded_file_nofollow, safe_locale_code,
    user_home_dir,
};
pub use outline_list::{OutlineListState, OutlineNode, renku_outline_list};
pub use scroll_view::{BorderStyle, renku_scroll_view};
pub use scrollbar::{ScrollBarState, renku_horizontal_scrollbar, renku_vertical_scrollbar};
pub use spinner::{SpinnerState, renku_spinner};
pub use split_view::{Orientation, SplitViewState, renku_split_view, renku_splitter};
pub use status_bar::{B_STATUS_BAR_COLOR, StatusBarState, renku_status_bar};
pub use tab_view::{TabViewState, renku_tab, renku_tab_bar, renku_tab_view};
pub use text_control::{TextInputState, renku_text_control, renku_text_control_with_state};
pub use text_view::{TextViewState, renku_text_view};
pub use theme::{
    AccentPreset, AppearanceMode, AutoSchedule, B_DARKEN_1_TINT, B_DARKEN_2_TINT, B_DARKEN_3_TINT,
    B_DARKEN_4_TINT, B_DARKEN_MAX_TINT, B_LIGHTEN_1_TINT, B_LIGHTEN_2_TINT, B_LIGHTEN_MAX_TINT,
    ControlLookMetrics, ControlState, HaikuTheme, IconCache, MAX_ICON_SIZE, SystemIconCache,
    apply_system_appearance, relative_luminance, resolve_appearance_theme, tint_color,
    validated_icon_buf_len, wcag_contrast_ratio,
};

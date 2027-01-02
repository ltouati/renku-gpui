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
pub mod animation;
pub mod button;
pub mod card_view;
pub mod channel_slider;
pub mod color_control;
pub mod column_list;
pub mod control;
pub mod controls;
pub mod dialog;
pub mod dragger;
pub mod fast_image;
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
    drain_evicted_aa_images,
};
pub use about_window::{AboutInfo, renku_about_window};
pub use alert::{AlertState, AlertType, renku_alert_modal, renku_alert_modal_animated};
pub use animation::{
    AnimColor, AnimRect, Animatable, Animated, AnimatedElement, AnimationTx, Curve, Edge,
    KeyframeSegment, KeyframeTimeline, Motion, MotionKind, PhaseSequence, RenkuAnimateExt,
    RepeatMode, Spring, Transition, with_animation,
};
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
    ArrowDirection, LinkState, SliderState, SliderThumbStyle, TextAlignment, renku_arrow,
    renku_badge, renku_box, renku_checkbox, renku_checkbox_with_state, renku_group_frame,
    renku_keycap, renku_labeled_box, renku_link, renku_radio_button, renku_radio_button_with_state,
    renku_separator, renku_separator_vertical, renku_slider, renku_slider_full,
    renku_slider_interactive, renku_slider_with_state, renku_smooth_slider, renku_string_view,
    renku_tooltip,
};
pub use dialog::{
    DIALOG_DEFAULT_WIDTH, DIALOG_MAX_WIDTH, DIALOG_MIN_WIDTH, DialogAction, DialogSpec,
    renku_dialog_modal, renku_dialog_modal_animated,
};
pub use dragger::renku_dragger;
pub use fast_image::{
    FastDecodeLimits, FastDecodedImage, FastJpegOutcome, PixelOrder, blend_4ch_fixed,
    fit_within_bounds, resize_4ch_bilinear, select_jpeg_scale, swap_rb_4ch_in_place,
    try_decode_jpeg, try_decode_jpeg_fit, try_decode_jpeg_with_target,
};
pub use frame::{
    FrameColors, bevel_frame, haiku_gradient_layer, haiku_vertical_gradient, recessed_outer_frame,
};
pub use layout::{
    Alignment, HAlignment, VAlignment, renku_grid_view, renku_group_view, renku_space_glue,
    renku_space_strut,
};
pub use list_view::{ListItem, ListSelectionMode, ListViewState, StringItem, renku_list_view};
pub use menu::{
    MenuFieldState, MenuItem, menu_dropdown_width, renku_menu_field, renku_menu_field_with_state,
    renku_popup_menu, renku_popup_menu_animated, renku_popup_menu_items,
    renku_popup_menu_items_animated,
};
pub use menu_bar::{
    MenuBarState, TopMenu, renku_menu_bar, renku_menu_bar_backdrop, renku_menu_bar_height,
    renku_menu_bar_interactive, renku_menu_bar_item_padding_x, renku_menu_bar_with_submenus,
};
pub use option_popup::{OptionControl, OptionEntry, OptionPopUpState, renku_option_popup};
pub use os_util::{
    atomic_write_private, create_private_dir_all, create_private_new_file, detect_system_locale,
    format_localized_single_pass, open_private_file_trunc, parse_haiku_locale_settings,
    read_bounded_bytes_nofollow, read_bounded_file_nofollow, safe_locale_code, user_home_dir,
};
pub use outline_list::{OutlineListState, OutlineNode, renku_outline_list};
pub use scroll_view::{BorderStyle, renku_scroll_view};
pub use scrollbar::{ScrollBarState, renku_horizontal_scrollbar, renku_vertical_scrollbar};
pub use spinner::{SpinnerState, renku_spinner};
pub use split_view::{Orientation, SplitViewState, renku_split_view, renku_splitter};
pub use status_bar::{
    B_STATUS_BAR_COLOR, StatusBarState, renku_status_bar, renku_status_bar_animated,
};
pub use tab_view::{
    TabViewState, renku_tab, renku_tab_bar, renku_tab_view, renku_tab_view_animated,
};
pub use text_control::{
    CARET_BLINK_INTERVAL_MS, CaretBlinkState, TextContextAction, TextContextMenuLabels,
    TextInputKeyResult, TextInputState, char_index_for_x, renku_password_control,
    renku_password_control_with_state, renku_text_context_menu, renku_text_control,
    renku_text_control_interactive, renku_text_control_with_state,
};
pub use text_view::{TextViewState, renku_text_view};
pub use theme::{
    AccentPreset, AppearanceMode, AutoSchedule, B_DARKEN_1_TINT, B_DARKEN_2_TINT, B_DARKEN_3_TINT,
    B_DARKEN_4_TINT, B_DARKEN_MAX_TINT, B_LIGHTEN_1_TINT, B_LIGHTEN_2_TINT, B_LIGHTEN_MAX_TINT,
    ControlLookMetrics, ControlLookStyle, ControlState, HaikuTheme, HintingMode, IconCache,
    MAX_ICON_SIZE, SystemIconCache, apply_system_appearance, drain_evicted_system_icons,
    relative_luminance, resolve_appearance_theme, tint_color, validated_icon_buf_len,
    wcag_contrast_ratio,
};

/// Flushes any evicted `renku-kit` AA sprites and system icons (from both the
/// global caches and optional GPUI `Global` `AaImageCache` / `SystemIconCache`)
/// through `window.drop_image(...)` so GPU atlas tiles are reclaimed promptly.
pub fn flush_evicted_kit_images(window: &mut gpui::Window, cx: &mut gpui::App) {
    for img in drain_evicted_aa_images() {
        let _ = window.drop_image(img);
    }
    for img in drain_evicted_system_icons() {
        let _ = window.drop_image(img);
    }
    if cx.has_global::<AaImageCache>() {
        let evicted = cx.global_mut::<AaImageCache>().take_evicted();
        for img in evicted {
            let _ = window.drop_image(img);
        }
    }
    if cx.has_global::<SystemIconCache>() {
        let evicted = cx.global_mut::<SystemIconCache>().take_evicted();
        for img in evicted {
            let _ = window.drop_image(img);
        }
    }
}

#[cfg(test)]
mod hardening_tests {
    use super::*;

    #[test]
    fn widgets_tolerate_non_finite_and_extreme_bounds_without_panic_or_oom() {
        // ScrollBarState overflow & NaN safety
        let mut sb = ScrollBarState::with_bounds(usize::MAX, 10);
        sb.scroll_by(isize::MAX);
        sb.scroll_by(isize::MIN);
        sb.ensure_visible(usize::MAX);
        sb.begin_drag(f32::NAN);
        assert!(!sb.is_dragging());
        sb.begin_drag(10.0);
        assert!(!sb.drag_to(f32::NAN, 100.0));
        assert!(!sb.drag_to(20.0, f32::NAN));
        let (top, h, travel) = sb.thumb_geometry(f32::NAN, true, f32::NAN);
        assert!(top.is_finite() && h.is_finite() && travel.is_finite());

        // SliderState NaN limits & begin_drag
        let mut sl = SliderState::with_limits(f32::NAN, f32::NAN, f32::INFINITY);
        assert!(sl.value.is_finite() && sl.min.is_finite() && sl.max.is_finite());
        let v = sl.begin_drag(f32::NAN, f32::NAN, f32::NAN, f32::NAN);
        assert!(v.is_finite());

        // ChannelSliderState NaN limits
        let mut cs = ChannelSliderState::new(vec![f32::NAN, 0.5], Orientation::Horizontal);
        cs.set_limits(f32::NAN, f32::INFINITY);
        cs.set_channel_value(0, f32::NAN);
        assert!(cs.normalized_value(0).is_finite());

        // StatusBarState NaN max_value & value
        let mut st = StatusBarState::new("Work", f32::NAN);
        st.set_value(f32::NAN);
        st.set_value(50.0);
        assert_eq!(st.fraction(), 0.0);

        // SplitViewState & renku_splitter infinite length cap
        let sv = SplitViewState::new(Orientation::Horizontal, f32::NAN);
        assert!(sv.ratio.is_finite());
        let theme = HaikuTheme::default();
        let _ = renku_splitter(&theme, Orientation::Horizontal, f32::INFINITY, 7.0, false);

        // Gradient cap prevents multi-GiB allocation
        let grad = haiku_vertical_gradient(&[(0x112233, 0.0), (0x445566, 255.0)], usize::MAX);
        assert_eq!(grad.len(), 8192);

        // SpinnerState extreme precision cap
        let sp = SpinnerState::decimal(1.2345, 0.0, 10.0, 0.1, 1_000_000);
        assert!(sp.formatted().len() < 32);
    }
}

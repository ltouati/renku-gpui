// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

#![forbid(unsafe_code)]

//! Integration tests exercising public `renku-kit` API contracts, polymorphic
//! traits (`Control`, `OptionControl`, `ChannelControl`, `ListItem`), theme
//! scaling (Light/Dark + 1x/HiDPI), and full-page widget composition.

use gpui::{Div, div};
use renku_kit::{
    AboutInfo, AlertState, AlertType, Alignment, ArrowDirection, B_CONTROL_OFF, B_CONTROL_ON,
    B_STATUS_BAR_COLOR, BorderStyle, ButtonStyle, CardViewState, ChannelControl,
    ChannelSliderState, CheckBoxState, ColorControlState, ColumnListState, ColumnSpec, Control,
    ControlState, HaikuTheme, ListItem, ListSelectionMode, ListViewState, MenuBarState,
    MenuFieldState, MenuItem, OptionControl, OptionPopUpState, Orientation, OutlineListState,
    OutlineNode, ScrollBarState, SliderThumbStyle, SpinnerState, SplitViewState, StatusBarState,
    StringItem, TabViewState, TextAlignment, TextInputState, TextViewState, TopMenu,
    renku_about_window, renku_alert_modal, renku_arrow, renku_badge, renku_box, renku_button,
    renku_button_with_popup, renku_button_with_state, renku_card_view, renku_channel_slider,
    renku_checkbox_with_state, renku_color_control, renku_column_list_view, renku_dragger,
    renku_grid_view, renku_group_frame, renku_group_view, renku_keycap, renku_labeled_box,
    renku_list_view, renku_menu_bar, renku_menu_field_with_state, renku_option_popup,
    renku_outline_list, renku_picture_button, renku_radio_button_with_state, renku_scroll_view,
    renku_separator, renku_separator_vertical, renku_slider_full, renku_space_glue,
    renku_space_strut, renku_spinner, renku_split_view, renku_status_bar, renku_string_view,
    renku_tab_view, renku_text_control_with_state, renku_text_view, renku_tooltip, tint_color,
};

fn dark_theme() -> HaikuTheme {
    HaikuTheme {
        panel_bg: 0x2c2e33,
        panel_text: 0xf0f2f5,
        doc_bg: 0x1e2024,
        doc_text: 0xf0f2f5,
        control_bg: 0x3a3d44,
        control_text: 0xf0f2f5,
        list_bg: 0x1e2024,
        list_selected_bg: 0x336698,
        list_text: 0xf0f2f5,
        list_selected_text: 0xffffff,
        plain_font_size: 16.0,
        bold_font_size: 16.0,
        double_arrows: true,
        ..Default::default()
    }
}

#[test]
fn polymorphic_control_collection_honors_bcontrol_contract() {
    let mut cb = CheckBoxState::new("Auto-mount", false);
    let mut op = OptionPopUpState::new("Scale");
    op.add_option("1x", 1);
    op.add_option("2x", 2);

    let mut controls: Vec<&mut dyn Control> = vec![&mut cb, &mut op];
    for ctrl in &mut controls {
        assert!(ctrl.is_enabled());
        ctrl.set_enabled(false);
        assert!(!ctrl.is_enabled());
        assert!(!ctrl.control_state().enabled);
        ctrl.set_enabled(true);
    }

    controls[0].set_value(B_CONTROL_ON);
    controls[1].set_value(2);
    assert_eq!(controls[0].value(), B_CONTROL_ON);
    assert_eq!(controls[1].value(), 2);
    controls[0].set_value(B_CONTROL_OFF);
    assert_eq!(controls[0].value(), B_CONTROL_OFF);
}

#[test]
fn polymorphic_option_channel_and_list_item_traits_work_through_dyn() {
    let mut op = OptionPopUpState::new("Theme");
    let dyn_op: &mut dyn OptionControl = &mut op;
    dyn_op.add_option("Light", 10);
    dyn_op.add_option("Dark", 20);
    assert_eq!(dyn_op.count_options(), 2);
    assert!(dyn_op.select_option_for(20));
    assert_eq!(dyn_op.selected_option(), Some(("Dark", 20)));

    let mut ch = ChannelSliderState::new(vec![0.0, 0.5, 1.0], Orientation::Vertical);
    let dyn_ch: &mut dyn ChannelControl = &mut ch;
    dyn_ch.set_limits(-10.0, 10.0);
    dyn_ch.set_channel_value(1, 5.0);
    assert_eq!(dyn_ch.count_channels(), 3);
    assert_eq!(dyn_ch.limits(), (-10.0, 10.0));
    assert_eq!(dyn_ch.channel_value(1), Some(5.0));

    let item = StringItem::new("Tracker");
    let dyn_item: &dyn ListItem = &item;
    assert_eq!(dyn_item.text(), "Tracker");
    assert!(dyn_item.is_enabled());
    assert_eq!(dyn_item.outline_level(), 0);
}

#[test]
fn full_interface_kit_composition_builds_in_light_and_dark_themes() {
    for theme in [HaikuTheme::default(), dark_theme()] {
        let menu_bar = MenuBarState::new(vec![
            TopMenu::new("File", vec![MenuItem::action("New"), MenuItem::Separator]),
            TopMenu::new("Edit", vec![MenuItem::disabled("Undo")]),
        ]);
        let mf = MenuFieldState::new(vec![MenuItem::action("Standard"), MenuItem::action("HiDPI")]);
        let mut op = OptionPopUpState::new("Output:");
        op.add_option("Built-in", 0);
        let mut status = StatusBarState::new("Sync", 100.0).with_trailing_label("68%");
        status.set_value(68.0);
        let input = TextInputState::new("RenkuOS");
        let tv = TextViewState::new("Line 1\nLine 2\nLine 3", 2);
        let lv = ListViewState::new(
            vec!["Deskbar".into(), "Tracker".into()],
            ListSelectionMode::Multiple,
            2,
        );
        let clv = ColumnListState::new(
            vec![ColumnSpec::new("App", 120.0), ColumnSpec::new("PID", 60.0)],
            vec![vec!["app_server".into(), "42".into()]],
            4,
        );
        let outline = OutlineListState::new(vec![
            OutlineNode::new("boot", 0, true),
            OutlineNode::new("system", 1, false),
        ]);
        let spin = SpinnerState::decimal(1.5, 0.5, 4.0, 0.25, 2);
        let split = SplitViewState::new(Orientation::Horizontal, 0.4);
        let cards = CardViewState::new(2);
        let tabs = TabViewState::new(vec!["General".into(), "Advanced".into()]);
        let color = ColorControlState::from_rgb_u32(B_STATUS_BAR_COLOR);
        let ch = ChannelSliderState::new(vec![0.4, 0.8], Orientation::Vertical);
        let sb = ScrollBarState::with_bounds(20, 5);
        let alert = AlertState::new(AlertType::Info, "Ready", "All checks pass.", vec!["OK".into()]);
        let about = AboutInfo::new("RenkuKit", "0.1.0");

        let controls_panel = renku_group_view(
            Orientation::Vertical,
            6.0,
            vec![
                renku_menu_bar(&theme, &menu_bar, |_, _, _, _| {}, |_, _, _, _, _| {}),
                renku_button(&theme, "Apply", ButtonStyle::Default, |_, _, _| {}),
                renku_button_with_state(
                    &theme,
                    "Reset",
                    ButtonStyle::Primary,
                    ControlState::FOCUSED,
                    |_, _, _| {},
                ),
                renku_picture_button(&theme, 28.0, 28.0, ControlState::NORMAL, div(), |_, _, _| {}),
                renku_button_with_popup(&theme, "More", ControlState::NORMAL, |_, _, _| {}, |_, _, _| {}),
                renku_checkbox_with_state(&theme, "Check", true, ControlState::NORMAL, |_, _, _| {}),
                renku_radio_button_with_state(&theme, "Radio", true, ControlState::NORMAL, |_, _, _| {}),
                renku_slider_full(
                    &theme,
                    0.65,
                    220.0,
                    ControlState::NORMAL,
                    SliderThumbStyle::Block,
                    Some(B_STATUS_BAR_COLOR),
                ),
                renku_status_bar(&theme, &status, 220.0, None),
                renku_text_control_with_state(
                    &theme,
                    &input,
                    "Filter...",
                    theme.plain_font_size,
                    ControlState::FOCUSED,
                    None,
                ),
                renku_menu_field_with_state(
                    &theme,
                    Some("Mode:"),
                    &mf,
                    160.0,
                    ControlState::NORMAL,
                    |_, _, _| {},
                    |_, _, _, _| {},
                ),
                renku_option_popup(&theme, &op, 160.0, |_, _, _| {}, |_, _, _, _| {}),
                renku_spinner(&theme, &spin, 100.0, ControlState::NORMAL, |_, _, _| {}, |_, _, _| {}),
                renku_color_control(&theme, &color, ControlState::NORMAL),
                renku_channel_slider(&theme, &ch, 80.0, ControlState::NORMAL),
                renku_separator(&theme),
                renku_separator_vertical(&theme),
                renku_string_view(&theme, "Label", TextAlignment::Left),
                renku_tooltip(&theme, "Tooltip"),
                renku_badge(&theme, "Kit"),
                renku_keycap(&theme, "Esc"),
                renku_arrow(ArrowDirection::Down, theme.control_text),
                renku_dragger(&theme, true),
                renku_space_glue(),
                renku_space_strut(8.0, 8.0),
                renku_box(&theme),
                renku_group_frame(&theme, div()),
                renku_labeled_box(&theme, Some("Group"), div()),
                renku_grid_view(4.0, 4.0, vec![vec![div(), div()]]),
                renku_list_view(&theme, &lv, 180.0, 80.0, ControlState::NORMAL, |_, _, _, _| {}),
                renku_column_list_view(
                    &theme,
                    &clv,
                    220.0,
                    90.0,
                    ControlState::NORMAL,
                    |_, _, _, _| {},
                    |_, _, _, _| {},
                ),
                renku_outline_list(&theme, &outline, |_, _, _, _| {}, |_, _, _, _| {}),
                renku_text_view(&theme, &tv, 200.0, 80.0, ControlState::NORMAL),
                renku_scroll_view(&theme, BorderStyle::Fancy, ControlState::NORMAL, Some((&sb, 80.0)), None, div()),
                renku_split_view(&theme, &split, 240.0, 80.0, div(), div()),
                renku_card_view(&cards, vec![div(), div()]),
                renku_alert_modal(&theme, &alert, |_, _, _, _| {}),
                renku_about_window::<Div, _>(&theme, &about, None, |_, _, _| {}),
            ],
        );
        let _root = renku_tab_view(&theme, &tabs, |_, _, _, _| {}, controls_panel);
        assert_eq!(Alignment::CENTER.horizontal, renku_kit::HAlignment::Center);
        assert_ne!(tint_color(theme.panel_bg, 0.5), tint_color(theme.panel_bg, 1.5));
    }
}

#[test]
fn scrollbar_and_list_view_stay_synchronized_during_scrolling() {
    let items: Vec<String> = (0..25).map(|i| format!("Entry {i}")).collect();
    let mut lv = ListViewState::new(items, ListSelectionMode::Single, 5);

    for i in 0..25 {
        lv.select(i, false);
        assert!(lv.is_selected(i));
        assert!(i >= lv.scroll.offset && i < lv.scroll.offset + lv.scroll.visible_items);
    }
    for i in (0..25).rev() {
        lv.select(i, false);
        assert!(i >= lv.scroll.offset && i < lv.scroll.offset + lv.scroll.visible_items);
    }
}

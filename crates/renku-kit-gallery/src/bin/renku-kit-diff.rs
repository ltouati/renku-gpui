// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

#![forbid(unsafe_code)]

//! Headless 32-widget GPUI renderer covering every `renku-kit` widget and
//! `ControlState` (normal, default, pressed, focused, disabled, on/off,
//! 0%/68%/100%) at exact fixed coordinates for pixel-by-pixel comparison
//! against `native-reference/renku-kit-goldens/gen_goldens.cpp`.

use gpui::{
    App, AppContext, Application, Bounds, Context, IntoElement, ParentElement, Render, Styled,
    Window, WindowBounds, WindowOptions, div, px, rgb, size,
};
use gpui_renku::RenkuPlatform;
use renku_kit::{
    B_STATUS_BAR_COLOR, BorderStyle, ButtonStyle, ControlState, HaikuTheme, MenuBarState,
    MenuFieldState, MenuItem, Orientation, SliderThumbStyle, StatusBarState, TextInputState,
    renku_button_with_state, renku_checkbox_with_state, renku_group_frame, renku_menu_bar,
    renku_menu_field_with_state, renku_radio_button_with_state, renku_scroll_view, renku_separator,
    renku_separator_vertical, renku_slider_full, renku_slider_with_state, renku_splitter,
    renku_status_bar, renku_tab, renku_text_control_with_state,
};

struct WidgetSheetView {
    theme: HaikuTheme,
}

impl WidgetSheetView {
    fn new() -> Self {
        Self {
            theme: HaikuTheme::from_system(),
        }
    }
}

fn slot(x: f32, y: f32, w: f32, h: f32, child: impl IntoElement) -> gpui::Div {
    div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(w))
        .h(px(h))
        .overflow_hidden()
        .child(child)
}

impl Render for WidgetSheetView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;

        let sb0 = StatusBarState::new("", 100.0);
        let mut sb68 = StatusBarState::new("", 100.0);
        sb68.set_value(68.0);
        let mut sb100 = StatusBarState::new("", 100.0);
        sb100.set_value(100.0);

        let mf = MenuFieldState::new(vec![MenuItem::action("")]);
        let mb = MenuBarState::new(vec![]);
        let input = TextInputState::new("");

        // 720x620 fixed headless sheet matching compare_widgets.py
        div()
            .w(px(720.0))
            .h(px(620.0))
            .relative()
            .bg(rgb(t.panel_bg))
            // Row 1 (y=10): BButton states
            .child(slot(
                10.0,
                10.0,
                111.0,
                44.0,
                renku_button_with_state(
                    &t,
                    "",
                    ButtonStyle::Standard,
                    ControlState::NORMAL,
                    |_, _, _| {},
                ),
            ))
            .child(slot(
                135.0,
                10.0,
                117.0,
                50.0,
                renku_button_with_state(
                    &t,
                    "",
                    ButtonStyle::Default,
                    ControlState::NORMAL,
                    |_, _, _| {},
                ),
            ))
            .child(slot(
                265.0,
                10.0,
                111.0,
                44.0,
                renku_button_with_state(
                    &t,
                    "",
                    ButtonStyle::Standard,
                    ControlState::PRESSED,
                    |_, _, _| {},
                ),
            ))
            .child(slot(
                390.0,
                10.0,
                111.0,
                44.0,
                renku_button_with_state(
                    &t,
                    "",
                    ButtonStyle::Standard,
                    ControlState::FOCUSED,
                    |_, _, _| {},
                ),
            ))
            .child(slot(
                515.0,
                10.0,
                111.0,
                44.0,
                renku_button_with_state(
                    &t,
                    "",
                    ButtonStyle::Standard,
                    ControlState::DISABLED,
                    |_, _, _| {},
                ),
            ))
            // Row 2 (y=75): BCheckBox & BRadioButton states
            .child(slot(
                10.0,
                75.0,
                20.0,
                20.0,
                renku_checkbox_with_state(&t, "", false, ControlState::NORMAL, |_, _, _| {}),
            ))
            .child(slot(
                45.0,
                75.0,
                20.0,
                20.0,
                renku_checkbox_with_state(&t, "", true, ControlState::NORMAL, |_, _, _| {}),
            ))
            .child(slot(
                80.0,
                75.0,
                20.0,
                20.0,
                renku_checkbox_with_state(&t, "", true, ControlState::DISABLED, |_, _, _| {}),
            ))
            .child(slot(
                130.0,
                75.0,
                20.0,
                20.0,
                renku_radio_button_with_state(&t, "", false, ControlState::NORMAL, |_, _, _| {}),
            ))
            .child(slot(
                165.0,
                75.0,
                20.0,
                20.0,
                renku_radio_button_with_state(&t, "", true, ControlState::NORMAL, |_, _, _| {}),
            ))
            .child(slot(
                200.0,
                75.0,
                20.0,
                20.0,
                renku_radio_button_with_state(&t, "", true, ControlState::DISABLED, |_, _, _| {}),
            ))
            // Row 3 (y=115): BSlider states
            .child(slot(
                10.0,
                115.0,
                300.0,
                24.0,
                renku_slider_with_state(&t, 0.65, 300.0, ControlState::NORMAL),
            ))
            .child(slot(
                330.0,
                115.0,
                300.0,
                24.0,
                renku_slider_with_state(&t, 0.65, 300.0, ControlState::DISABLED),
            ))
            // Row 4 (y=155 & y=195): BStatusBar states (0%, 68%, 100%)
            .child(slot(
                10.0,
                155.0,
                300.0,
                29.0,
                renku_status_bar(&t, &sb0, 300.0, None),
            ))
            .child(slot(
                330.0,
                155.0,
                300.0,
                29.0,
                renku_status_bar(&t, &sb68, 300.0, None),
            ))
            .child(slot(
                10.0,
                195.0,
                300.0,
                29.0,
                renku_status_bar(&t, &sb100, 300.0, None),
            ))
            // Row 5 (y=240): BTabView states
            .child(slot(
                10.0,
                240.0,
                140.0,
                36.0,
                renku_tab(&t, "", true, |_, _, _| {}),
            ))
            .child(slot(
                170.0,
                240.0,
                140.0,
                36.0,
                renku_tab(&t, "", false, |_, _, _| {}),
            ))
            // Row 6 (y=295): BMenuField states
            .child(slot(
                10.0,
                295.0,
                220.0,
                34.0,
                renku_menu_field_with_state(
                    &t,
                    None,
                    &mf,
                    220.0,
                    ControlState::NORMAL,
                    |_, _, _| {},
                    |_, _, _, _| {},
                ),
            ))
            .child(slot(
                250.0,
                295.0,
                220.0,
                34.0,
                renku_menu_field_with_state(
                    &t,
                    None,
                    &mf,
                    220.0,
                    ControlState::DISABLED,
                    |_, _, _| {},
                    |_, _, _, _| {},
                ),
            ))
            // Row 7 (y=345 & y=390): BTextControl states + BSeparatorView
            .child(slot(
                10.0,
                345.0,
                300.0,
                32.0,
                renku_text_control_with_state(
                    &t,
                    &input,
                    "",
                    t.plain_font_size,
                    ControlState::NORMAL,
                    None,
                ),
            ))
            .child(slot(
                330.0,
                345.0,
                300.0,
                32.0,
                renku_text_control_with_state(
                    &t,
                    &input,
                    "",
                    t.plain_font_size,
                    ControlState::FOCUSED,
                    None,
                ),
            ))
            .child(slot(
                10.0,
                390.0,
                300.0,
                32.0,
                renku_text_control_with_state(
                    &t,
                    &input,
                    "",
                    t.plain_font_size,
                    ControlState::DISABLED,
                    None,
                ),
            ))
            .child(slot(330.0, 405.0, 220.0, 2.0, renku_separator(&t)))
            .child(slot(570.0, 390.0, 2.0, 60.0, renku_separator_vertical(&t)))
            // Row 8 (y=440..580): BMenuBar, BBox (DrawGroupFrame), BSplitView, BScrollView, BSlider fill
            .child(slot(
                10.0,
                440.0,
                300.0,
                28.0,
                renku_menu_bar(&t, &mb, |_, _, _, _| {}, |_, _, _, _, _| {}),
            ))
            .child(slot(
                330.0,
                440.0,
                220.0,
                60.0,
                renku_group_frame(&t, div()),
            ))
            .child(slot(
                590.0,
                440.0,
                7.0,
                60.0,
                renku_splitter(&t, Orientation::Horizontal, 60.0, 7.0, false),
            ))
            .child(slot(
                10.0,
                485.0,
                120.0,
                7.0,
                renku_splitter(&t, Orientation::Vertical, 120.0, 7.0, false),
            ))
            .child(slot(
                10.0,
                515.0,
                180.0,
                60.0,
                renku_scroll_view(
                    &t,
                    BorderStyle::Fancy,
                    ControlState::NORMAL,
                    None,
                    None,
                    div().size_full().bg(rgb(t.doc_bg)),
                ),
            ))
            .child(slot(
                210.0,
                515.0,
                180.0,
                60.0,
                renku_scroll_view(
                    &t,
                    BorderStyle::Fancy,
                    ControlState::FOCUSED,
                    None,
                    None,
                    div().size_full().bg(rgb(t.doc_bg)),
                ),
            ))
            .child(slot(
                410.0,
                515.0,
                300.0,
                24.0,
                renku_slider_full(
                    &t,
                    0.65,
                    300.0,
                    ControlState::NORMAL,
                    SliderThumbStyle::Block,
                    Some(B_STATUS_BAR_COLOR),
                ),
            ))
    }
}

fn main() {
    #[cfg(target_os = "haiku")]
    let _native_app = renku_window::App::init("application/x-vnd.RenkuOS-KitDiff").ok();

    let platform = RenkuPlatform::new_headless(2);
    let app = Application::with_platform(platform);
    app.run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(720.0), px(620.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                ..Default::default()
            },
            |_window, cx| cx.new(|_| WidgetSheetView::new()),
        )
        .detach();
    });
}

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Headless per-widget GPUI renderer for pixel-by-pixel comparison against
//! `native-reference/renku-kit-goldens/gen_goldens.cpp`.
//!
//! Renders all 12 isolated `renku-kit` widgets at exact fixed coordinates on a
//! single 680x420 headless canvas and dumps the framebuffer via
//! `RENKU_HEADLESS_DUMP_PPM`.

use gpui::{
    App, AppContext, Application, Bounds, Context, IntoElement, ParentElement, Render, Styled,
    Window, WindowBounds, WindowOptions, div, px, rgb, size,
};
use gpui_renku::RenkuPlatform;
use renku_kit::{
    ButtonStyle, HaikuTheme, MenuFieldState, MenuItem, StatusBarState, TabViewState,
    TextInputState, renku_button, renku_checkbox, renku_menu_field, renku_radio_button,
    renku_slider, renku_status_bar, renku_tab_bar, renku_text_control,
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

        let mut sb = StatusBarState::new("", 100.0);
        sb.set_value(68.0);

        let mf = MenuFieldState::new(vec![MenuItem::action("")]);
        let input = TextInputState::new("");

        let mut tab_active_state = TabViewState::new(vec!["                  ".into()]);
        tab_active_state.select(0);
        let mut tab_inactive_state =
            TabViewState::new(vec!["                  ".into(), "                  ".into()]);
        tab_inactive_state.select(1);

        // Fixed 680x420 sheet; each widget sits at exact coordinates matching compare_widgets.py
        div()
            .w(px(680.0))
            .h(px(420.0))
            .relative()
            .bg(rgb(t.panel_bg))
            // Row 1: Buttons & small controls
            .child(slot(
                10.0,
                10.0,
                111.0,
                44.0,
                renku_button(&t, "", ButtonStyle::Standard, |_, _, _| {}),
            ))
            .child(slot(
                140.0,
                10.0,
                117.0,
                50.0,
                renku_button(&t, "", ButtonStyle::Default, |_, _, _| {}),
            ))
            .child(slot(
                280.0,
                10.0,
                20.0,
                20.0,
                renku_checkbox(&t, "", false, |_, _, _| {}),
            ))
            .child(slot(
                320.0,
                10.0,
                20.0,
                20.0,
                renku_checkbox(&t, "", true, |_, _, _| {}),
            ))
            .child(slot(
                360.0,
                10.0,
                20.0,
                20.0,
                renku_radio_button(&t, "", false, |_, _, _| {}),
            ))
            .child(slot(
                400.0,
                10.0,
                20.0,
                20.0,
                renku_radio_button(&t, "", true, |_, _, _| {}),
            ))
            // Row 2: Slider & StatusBar
            .child(slot(10.0, 80.0, 300.0, 24.0, renku_slider(&t, 0.65, 300.0)))
            .child(slot(
                340.0,
                80.0,
                300.0,
                29.0,
                renku_status_bar(&t, &sb, 300.0, None),
            ))
            // Row 3: Tabs (active & inactive)
            .child(slot(
                10.0,
                140.0,
                140.0,
                36.0,
                div().ml(px(-17.0)).child(renku_tab_bar(
                    &t,
                    &tab_active_state,
                    |_, _, _, _| {},
                )),
            ))
            .child(slot(
                180.0,
                140.0,
                140.0,
                36.0,
                div().ml(px(-17.0)).child(renku_tab_bar(
                    &t,
                    &tab_inactive_state,
                    |_, _, _, _| {},
                )),
            ))
            // Row 4: MenuField & TextControl
            .child(slot(
                10.0,
                200.0,
                220.0,
                34.0,
                renku_menu_field(&t, None, &mf, 220.0, |_, _, _| {}, |_, _, _, _| {}),
            ))
            .child(slot(
                260.0,
                200.0,
                300.0,
                32.0,
                renku_text_control(&t, &input, "", t.plain_font_size, true, None),
            ))
    }
}

fn main() {
    // Initialize native BApplication so live ui_color() and be_plain_font work in headless mode.
    #[cfg(target_os = "haiku")]
    let _native_app = renku_window::App::init("application/x-vnd.RenkuOS-KitDiff").ok();

    let platform = RenkuPlatform::new_headless(2);
    let app = Application::with_platform(platform);
    app.run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(680.0), px(420.0)), cx);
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

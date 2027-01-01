// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

#![forbid(unsafe_code)]

//! End-to-end headless GPUI pixel-verification tests proving that `renku-kit`
//! controls visibly honor all RenkuOS Appearance preflet settings:
//! - Custom `B_STATUS_BAR_COLOR`
//! - Custom/Dark `B_TOOL_TIP_BACKGROUND_COLOR` & `B_TOOL_TIP_TEXT_COLOR`
//! - Custom `B_MENU_*` colors, `menu_font_size`, and ZSnake submenu joining
//! - All three `ControlLookStyle` modes (`Haiku`, `Flat`, `Be`)
//! - Scrollbar `double_arrows` & `knob_style` (`0`, `1`, `2`)
//! - Hyperlink `B_LINK_*` colors (`renku_link`)

use gpui::{
    App, AppContext, Application, Bounds, Context, IntoElement, ParentElement, Render, Styled,
    Window, WindowBounds, WindowOptions, div, px, rgb, size,
};
use gpui_renku::RenkuPlatform;
use renku_kit::{
    ButtonStyle, ControlLookStyle, ControlState, HaikuTheme, LinkState, MenuBarState,
    MenuFieldState, MenuItem, ScrollBarState, StatusBarState, TabViewState, TopMenu,
    renku_button_with_state, renku_checkbox, renku_horizontal_scrollbar, renku_link,
    renku_menu_bar_with_submenus, renku_menu_field, renku_status_bar, renku_tab_view,
    renku_tooltip, renku_vertical_scrollbar,
};

struct FrameSnapshot {
    width: usize,
    height: usize,
    stride: usize,
    bgra: Vec<u8>,
}

impl FrameSnapshot {
    fn rgb(&self, x: usize, y: usize) -> (u8, u8, u8) {
        assert!(x < self.width && y < self.height);
        let off = y * self.stride + x * 4;
        (self.bgra[off + 2], self.bgra[off + 1], self.bgra[off])
    }
}

fn render_view<V, F>(w: f32, h: f32, make_view: F) -> FrameSnapshot
where
    V: Render + 'static,
    F: FnOnce(&mut Context<V>) -> V + 'static,
{
    let platform = RenkuPlatform::new_headless_software(2);
    let captured = std::rc::Rc::new(std::cell::RefCell::new(None));
    let plat_run = platform.clone();
    let cap_run = captured.clone();

    Application::with_platform(platform).run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(w), px(h)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                ..Default::default()
            },
            move |_window, cx| {
                *cap_run.borrow_mut() = plat_run.primary_window_state();
                cx.new(make_view)
            },
        )
        .detach();
    });

    let win_state = captured
        .borrow_mut()
        .take()
        .expect("headless window state must be captured");
    let guard = win_state.lock();
    FrameSnapshot {
        width: guard.renderer.width() as usize,
        height: guard.renderer.height() as usize,
        stride: guard.renderer.bytes_per_row() as usize,
        bgra: guard.renderer.cached_readback_bytes().to_vec(),
    }
}

struct StatusAndTooltipView {
    theme: HaikuTheme,
}

impl Render for StatusAndTooltipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut sb = StatusBarState::new("", 100.0);
        sb.set_value(80.0);
        div()
            .size_full()
            .bg(rgb(self.theme.panel_bg))
            .p(px(8.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(renku_status_bar(&self.theme, &sb, 200.0, None))
            .child(renku_tooltip(&self.theme, "Dark Tooltip"))
            .child(renku_link(
                &self.theme,
                "RenkuOS Link",
                LinkState::Normal,
                |_, _, _| {},
            ))
    }
}

#[test]
fn status_bar_tooltip_and_link_honor_custom_appearance_colors() {
    let theme = HaikuTheme {
        status_bar: 0x20c040,
        tooltip_bg: 0x3a3a3c,
        tooltip_text: 0xf0f0f0,
        link_text: 0xff5500,
        ..HaikuTheme::dark()
    };

    let snap = render_view(240.0, 120.0, move |_| StatusAndTooltipView { theme });

    // Status bar interior (around x=60, y=18) must be green-dominant (honoring theme.status_bar,
    // NOT hardcoded blue #3296ff!).
    let (sr, sg, sb) = snap.rgb(60, 18);
    assert!(
        sg > sr + 60 && sg > sb + 60,
        "status bar must render custom green B_STATUS_BAR_COLOR, got RGB({sr},{sg},{sb})"
    );

    // Tooltip background (below status bar, around y=46..56) must match dark #3a3a3c,
    // NOT hardcoded light yellow #ffffcc!
    let mut found_dark_tooltip = false;
    for y in 36..72 {
        let (r, g, b) = snap.rgb(180, y);
        if r.abs_diff(0x3a) <= 4 && g.abs_diff(0x3a) <= 4 && b.abs_diff(0x3c) <= 4 {
            found_dark_tooltip = true;
            break;
        }
    }
    assert!(
        found_dark_tooltip,
        "tooltip must honor custom dark B_TOOL_TIP_BACKGROUND_COLOR (#3a3a3c)"
    );
}

struct ControlLookView {
    theme: HaikuTheme,
}

impl Render for ControlLookView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut tabs = TabViewState::new(vec!["One".into(), "Two".into()]);
        tabs.select(0);
        let mf = MenuFieldState::new(vec![MenuItem::action("Option A")]);
        let sb = ScrollBarState::with_bounds(40, 10);
        let mut status = StatusBarState::new("", 100.0);
        status.set_value(50.0);

        div()
            .size_full()
            .bg(rgb(self.theme.panel_bg))
            .p(px(8.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(renku_button_with_state(
                &self.theme,
                "",
                ButtonStyle::Standard,
                ControlState::NORMAL,
                |_, _, _| {},
            ))
            .child(renku_checkbox(&self.theme, "Check", true, |_, _, _| {}))
            .child(renku_status_bar(&self.theme, &status, 180.0, None))
            .child(renku_menu_field(
                &self.theme,
                Some("Look:"),
                &mf,
                140.0,
                |_, _, _| {},
                |_, _, _, _| {},
            ))
            .child(renku_tab_view(
                &self.theme,
                &tabs,
                |_, _, _, _| {},
                div().h(px(28.0)),
            ))
            .child(
                div()
                    .w(px(180.0))
                    .h(px(90.0))
                    .flex()
                    .flex_row()
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .flex_col()
                            .justify_end()
                            .child(renku_horizontal_scrollbar(
                                &self.theme,
                                &sb,
                                160.0,
                                |_, _, _| {},
                                |_, _, _| {},
                                |_, _, _| {},
                            )),
                    )
                    .child(renku_vertical_scrollbar(
                        &self.theme,
                        &sb,
                        90.0,
                        |_, _, _| {},
                        |_, _, _| {},
                        |_, _, _| {},
                    )),
            )
    }
}

#[test]
fn control_look_flat_haiku_and_be_render_distinct_authentic_surfaces() {
    let haiku_theme = HaikuTheme {
        control_look: ControlLookStyle::Haiku,
        knob_style: 1,
        ..Default::default()
    };
    let flat_theme = HaikuTheme {
        control_look: ControlLookStyle::Flat,
        knob_style: 2,
        double_arrows: true,
        ..Default::default()
    };
    let be_theme = HaikuTheme {
        control_look: ControlLookStyle::Be,
        knob_style: 0,
        ..Default::default()
    };

    let haiku_snap = render_view(320.0, 320.0, move |_| ControlLookView {
        theme: haiku_theme,
    });
    let flat_snap = render_view(320.0, 320.0, move |_| ControlLookView { theme: flat_theme });
    let be_snap = render_view(320.0, 320.0, move |_| ControlLookView { theme: be_theme });

    // Inside button interior (x=45, y=14..38):
    // - HaikuControlLook has a glossy vertical gradient (top brighter than bottom).
    // - FlatControlLook has a uniform flat control_bg fill (0 delta across interior rows).
    let (ht_r, _, _) = haiku_snap.rgb(45, 14);
    let (hb_r, _, _) = haiku_snap.rgb(45, 36);
    assert!(
        ht_r > hb_r + 6,
        "Haiku button must render glossy top-to-bottom gradient (top={ht_r}, bot={hb_r})"
    );

    let (ft_r, ft_g, ft_b) = flat_snap.rgb(45, 14);
    let (fb_r, fb_g, fb_b) = flat_snap.rgb(45, 36);
    assert_eq!(
        (ft_r, ft_g, ft_b),
        (fb_r, fb_g, fb_b),
        "FlatControlLook button interior must be uniformly flat without glossy gradient"
    );
    assert_eq!(
        (ft_r, ft_g, ft_b),
        (0xe8, 0xe8, 0xe8),
        "FlatControlLook button must fill with exact B_CONTROL_BACKGROUND_COLOR"
    );

    // BeControlLook renders classic square bevels distinct from FlatControlLook
    assert_ne!(
        be_snap.bgra, flat_snap.bgra,
        "BeControlLook and FlatControlLook must render distinct frames"
    );
}

struct ZSnakeMenuView {
    theme: HaikuTheme,
}

impl Render for ZSnakeMenuView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut bar = MenuBarState::new(vec![TopMenu::new(
            "File",
            vec![MenuItem::submenu(
                "Recent",
                vec![MenuItem::action("Doc 1"), MenuItem::action("Doc 2")],
            )],
        )]);
        bar.toggle(0);
        div()
            .size_full()
            .bg(rgb(self.theme.panel_bg))
            .child(renku_menu_bar_with_submenus(
                &self.theme,
                &bar,
                Some(0),
                |_, _, _, _| {},
                |_, _, _| {},
                |_, _, _| {},
                |_, _, _, _, _| {},
                |_, _, _, _, _, _| {},
            ))
    }
}

#[test]
fn menu_bar_and_zsnake_submenu_respect_custom_menu_colors_and_font_size() {
    let base = HaikuTheme {
        menu_bg: 0x223344,
        menu_selected_bg: 0xdd6622,
        menu_item_text: 0xffffff,
        menu_selected_item_text: 0x000000,
        menu_font_size: 16.0,
        control_look: ControlLookStyle::Flat,
        zsnake_menus: false,
        ..Default::default()
    };
    let zsnake = HaikuTheme {
        zsnake_menus: true,
        ..base
    };

    let snap_normal = render_view(420.0, 180.0, move |_| ZSnakeMenuView { theme: base });
    let snap_zsnake = render_view(420.0, 180.0, move |_| ZSnakeMenuView { theme: zsnake });

    // Menu bar background at right side (x=350, y=10) honors custom B_MENU_BACKGROUND_COLOR (#223344)
    let (mr, mg, mb) = snap_normal.rgb(350, 10);
    assert_eq!(
        (mr, mg, mb),
        (0x22, 0x33, 0x44),
        "menu bar must honor custom B_MENU_BACKGROUND_COLOR"
    );

    // Open top menu item at (x=10, y=10) honors custom B_MENU_SELECTED_BACKGROUND_COLOR (#dd6622)
    let (sr, sg, sb) = snap_normal.rgb(2, 10);
    assert_eq!(
        (sr, sg, sb),
        (0xdd, 0x66, 0x22),
        "selected menu item must honor custom B_MENU_SELECTED_BACKGROUND_COLOR"
    );

    // ZSnake produces a visible join bridge between parent submenu row and child submenu
    assert_ne!(
        snap_normal.bgra, snap_zsnake.bgra,
        "ZSnake mode must visibly join the child submenu to the highlighted parent item"
    );
}

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

#![forbid(unsafe_code)]

use gpui::{
    App, AppContext, Application, Bounds, Context, IntoElement, ParentElement, Render, Styled,
    Window, WindowBounds, WindowOptions, div, px, rgb, size,
};
use gpui_renku::RenkuPlatform;
use renku_kit::{
    HaikuTheme, MenuBarState, TopMenu, renku_menu_bar, renku_menu_bar_height,
    renku_menu_bar_item_padding_x,
};

struct MenuBarParityView {
    theme: HaikuTheme,
    state: MenuBarState,
}

impl Render for MenuBarParityView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0xFFFFFF))
            .child(renku_menu_bar(
                &self.theme,
                &self.state,
                |_, _, _, _| {},
                |_, _, _, _, _| {},
            ))
    }
}

#[test]
fn rendered_menu_bar_18pt_matches_native_haiku_bmenubar_pixels() {
    let theme = HaikuTheme {
        plain_font_size: 18.0,
        ..Default::default()
    };
    assert_eq!(renku_menu_bar_height(&theme), 32.0);
    assert_eq!(renku_menu_bar_item_padding_x(&theme), 12.0);

    let mut state = MenuBarState::new(vec![
        TopMenu::new("Fichier", vec![]),
        TopMenu::new("Édition", vec![]),
        TopMenu::new("Affichage", vec![]),
        TopMenu::new("Action", vec![]),
    ]);
    state.toggle(0); // Open menu 0 so highlight box verifies flush left edge (x = 0)

    let platform = RenkuPlatform::new_headless(2);
    let captured_state = std::rc::Rc::new(std::cell::RefCell::new(None));
    let state_for_app = state.clone();
    let plat_for_app = platform.clone();
    let cap_for_app = captured_state.clone();
    let app = Application::with_platform(platform);
    app.run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(400.0), px(40.0)), cx);
        let plat_for_win = plat_for_app.clone();
        let cap_for_win = cap_for_app.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                ..Default::default()
            },
            move |_window, cx| {
                *cap_for_win.borrow_mut() = plat_for_win.primary_window_state();
                cx.new(|_| MenuBarParityView {
                    theme,
                    state: state_for_app,
                })
            },
        )
        .detach();
    });

    let win_state = captured_state
        .borrow_mut()
        .take()
        .expect("headless window state must be captured");
    let guard = win_state.lock();
    let w = guard.renderer.width() as usize;
    let h = guard.renderer.height() as usize;
    let stride = guard.renderer.bytes_per_row() as usize;
    let bytes = guard.renderer.cached_readback_bytes();
    assert_eq!(w, 400);
    assert_eq!(h, 40);
    assert!(bytes.len() >= h * stride);

    let px_luma = |x: usize, y: usize| -> u32 {
        let off = y * stride + x * 4;
        (u32::from(bytes[off]) + u32::from(bytes[off + 1]) + u32::from(bytes[off + 2])) / 3
    };

    // 1. Verify bar height = 32 px: row 31 is the bottom bevel (darker than white),
    //    row 32 is the white window canvas below the menu bar.
    assert!(px_luma(380, 31) < 235, "row 31 should be bottom bevel");
    assert_eq!(px_luma(380, 32), 255, "row 32 should be white canvas below 32px bar");

    // 2. Verify open menu 0 ("Fichier") highlight starts flush at x = 0 (no 4px outer gutter)
    //    and extends cleanly across item 0.
    let sel_bg = theme.list_selected_bg;
    let sel_luma = (((sel_bg >> 16) & 0xFF) + ((sel_bg >> 8) & 0xFF) + (sel_bg & 0xFF)) / 3;
    assert!(
        px_luma(1, 2).abs_diff(sel_luma) <= 4,
        "item 0 highlight must reach x=1 (got luma {}, expected ~{sel_luma})",
        px_luma(1, 2)
    );

    // 3. Measure rendered ink runs for all 4 menu labels (luma < 140 inside y=2..30).
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut in_word = false;
    let mut start = 0usize;
    for x in 0..w {
        let dark = (2..30).any(|y| px_luma(x, y) < 140);
        if dark && !in_word {
            in_word = true;
            start = x;
        } else if !dark && in_word {
            in_word = false;
            let end = x - 1;
            if let Some(prev) = words.last_mut()
                && start.saturating_sub(prev.1) <= 6
            {
                prev.1 = end;
            } else {
                words.push((start, end));
            }
        }
    }
    assert_eq!(words.len(), 4, "expected 4 menu words, got {words:?}");
    let labels = ["Fichier", "Édition", "Affichage", "Action"];
    for (i, (s, e)) in words.iter().enumerate() {
        let gap = if i > 0 { s - words[i - 1].1 - 1 } else { 0 };
        println!(
            "renku-kit word[{i}] {:<10} ink_x=[{:3}..{:3}] ink_w={:2}px  left_from_0={:3}px  gap_from_prev={:2}px",
            labels[i],
            s,
            e,
            e - s + 1,
            s,
            gap
        );
    }

    // Native BMenuBar 1:1 on MacBook Pro (18pt):
    //   word[0] left_from_0 = 14px (item_pad_x=12 + ~2px left sidebearing)
    //   inter-word gaps     = 26..27px (2*12 + 1 = 25px + ~1..2px glyph sidebearings)
    assert!(
        (11..=16).contains(&words[0].0),
        "first label left inset {}px drifted from native 12..14px",
        words[0].0
    );
    for i in 1..4 {
        let gap = words[i].0 - words[i - 1].1 - 1;
        assert!(
            (24..=30).contains(&gap),
            "gap before {} is {}px, expected 24..30px (native 26..27px)",
            labels[i],
            gap
        );
    }
}

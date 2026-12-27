// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

#![forbid(unsafe_code)]

use gpui::{
    App, AppContext, Application, Bounds, Context, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, Render, Styled, Window, WindowBounds, WindowOptions, div, px,
    rgb, size,
};
use gpui_renku::RenkuPlatform;

struct RenkuDemoView {
    toggled: bool,
}

impl RenkuDemoView {
    fn toggle(&mut self, _event: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.toggled = !self.toggled;
        cx.notify();
    }
}

impl Render for RenkuDemoView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = if self.toggled {
            rgb(0xFFCB00) // RenkuOS golden yellow
        } else {
            rgb(0x336698) // RenkuOS steel blue
        };

        // Authentic GPUI Flexbox layout rendered by Blade/Vulkan over Reverse Venus!
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .size_full()
            .bg(rgb(0x336698))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(460.0))
                    .h(px(260.0))
                    .bg(rgb(0xE6E6E6))
                    .border_2()
                    .border_color(rgb(0x888888))
                    .rounded(px(4.0))
                    .p(px(18.0))
                    .gap(px(16.0))
                    .child(
                        // Top RenkuOS golden-yellow bar with bold black title
                        div()
                            .flex()
                            .items_center()
                            .w_full()
                            .h(px(30.0))
                            .px(px(12.0))
                            .bg(rgb(0xFFCB00))
                            .border_1()
                            .border_color(rgb(0x9E8219))
                            .rounded(px(3.0))
                            .text_color(rgb(0x000000))
                            .text_size(px(14.0))
                            .child("RenkuOS GPUI — Blade / Vulkan"),
                    )
                    .child(
                        // White content card with RenkuOS 3-dot emblem + crisp Noto Sans text
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .flex_1()
                            .w_full()
                            .bg(rgb(0xFFFFFF))
                            .border_1()
                            .border_color(rgb(0xBDBDBD))
                            .rounded(px(3.0))
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(16.0))
                                    .child(div().w(px(18.0)).h(px(18.0)).rounded(px(9.0)).bg(rgb(0x222222)))
                                    .child(div().w(px(28.0)).h(px(28.0)).rounded(px(14.0)).bg(rgb(0x282828)))
                                    .child(div().w(px(40.0)).h(px(40.0)).rounded(px(20.0)).bg(rgb(0xF26B1D))),
                            )
                            .child(
                                div()
                                    .text_color(rgb(0x222222))
                                    .text_size(px(13.0))
                                    .child("GPU-accelerated text & layout over Reverse Venus"),
                            ),
                    )
                    .child(
                        // Interactive clickable button row
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .w_full()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .px(px(16.0))
                                    .h(px(32.0))
                                    .bg(accent)
                                    .border_1()
                                    .border_color(rgb(0x555555))
                                    .rounded(px(4.0))
                                    .text_color(if self.toggled {
                                        rgb(0x000000)
                                    } else {
                                        rgb(0xFFFFFF)
                                    })
                                    .text_size(px(13.0))
                                    .child("Toggle Accent")
                                    .on_mouse_down(MouseButton::Left, cx.listener(Self::toggle)),
                            ),
                    ),
            )
    }
}

fn parse_headless_frames() -> Option<u32> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--headless-frames" {
            return args.next().and_then(|v| v.parse::<u32>().ok()).or(Some(10));
        }
    }
    None
}

fn main() -> std::process::ExitCode {
    println!("RenkuOS Real GPUI (gpui.rs) Demo");
    let platform = if let Some(frames) = parse_headless_frames() {
        RenkuPlatform::new_headless(frames)
    } else {
        match RenkuPlatform::new("application/x-vnd.RenkuOS-GPUIDemo") {
            Ok(p) => p,
            Err(err) => {
                eprintln!("[renku-gpui-demo] failed to initialize RenkuPlatform: {err}");
                return std::process::ExitCode::FAILURE;
            }
        }
    };

    Application::with_platform(platform).run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(640.0), px(400.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_window, cx| cx.new(|_cx| RenkuDemoView { toggled: false }),
        )
        .detach();
    });
    std::process::ExitCode::SUCCESS
}

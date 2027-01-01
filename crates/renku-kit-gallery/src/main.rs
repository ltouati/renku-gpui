// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

#![forbid(unsafe_code)]

//! Interactive gallery showcasing all `renku-kit` Interface Kit widgets
//! (`BTabView`, `BButton`, `BTextControl`, `BCheckBox`, `BRadioButton`,
//! `BSlider`, `BStatusBar`, `BMenuField`, `BPopUpMenu`, `BOutlineListView`,
//! `BScrollBar`, `BBox`, `BSeparatorView`, `BAlert`) using live Haiku system colors.

use gpui::{
    App, AppContext, Application, Bounds, ClipboardItem, Context, FocusHandle, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Render, ScrollEvent, Styled, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, px, rgb, size,
};
use gpui_renku::RenkuPlatform;
use renku_kit::{
    AlertState, AlertType, B_DARKEN_2_TINT, ButtonStyle, ControlState, HaikuTheme, MenuFieldState,
    MenuItem, OutlineListState, OutlineNode, ScrollBarState, StatusBarState, TabViewState,
    TextContextMenuLabels, TextInputKeyResult, TextInputState, renku_alert_modal, renku_button,
    renku_checkbox, renku_labeled_box, renku_menu_field, renku_outline_list, renku_radio_button,
    renku_separator, renku_slider, renku_status_bar, renku_tab_view, renku_text_context_menu,
    renku_text_control_interactive, renku_vertical_scrollbar, tint_color,
};

struct GalleryApp {
    theme: HaikuTheme,
    focus_handle: FocusHandle,
    tabs: TabViewState,
    input: TextInputState,
    button_clicks: usize,
    check_antialias: bool,
    check_live_query: bool,
    radio_choice: usize,
    slider_val: f32,
    status_bar: StatusBarState,
    menu_field: MenuFieldState,
    outline: OutlineListState,
    scroll_items: Vec<String>,
    scroll_selected: usize,
    scrollbar: ScrollBarState,
    alert: AlertState,
    last_alert_summary: String,
    no_text: bool,
}

impl GalleryApp {
    fn new(
        initial_tab: usize,
        show_alert: bool,
        open_menu: bool,
        no_text: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let t_str = |s: &str| -> String {
            if no_text {
                String::new()
            } else {
                s.to_string()
            }
        };
        let theme = HaikuTheme::from_system();
        let mut tabs = TabViewState::new(if no_text {
            vec![
                "                       ".into(),
                "                    ".into(),
                "                      ".into(),
            ]
        } else {
            vec![
                "Controls & Input".into(),
                "Menus & Lists".into(),
                "Alerts & Dialogs".into(),
            ]
        });
        tabs.select(initial_tab);

        let mut input = TextInputState::new(t_str("Hello from RenkuOS!"));
        input.move_end();

        let mut status_bar = StatusBarState::new(t_str("Installing renku_spotlight.hpkg..."), 100.0)
            .with_trailing_label(t_str("68%"));
        status_bar.set_value(68.0);

        let mut menu_field = MenuFieldState::new(vec![
            MenuItem::action("Standard (1x)"),
            MenuItem::action("HiDPI (2x)"),
            MenuItem::action("Ultra HiDPI (2.5x)"),
            MenuItem::Separator,
            MenuItem::disabled("Experimental (3x)"),
        ]);
        menu_field.select(1);
        menu_field.open = open_menu;

        let outline = OutlineListState::new(vec![
            OutlineNode::new("RenkuOS", 0, true),
            OutlineNode::new("system", 1, true),
            OutlineNode::new("apps", 2, true),
            OutlineNode::new("preferences", 2, true),
            OutlineNode::new("home", 1, true),
            OutlineNode::new("Desktop", 2, true),
            OutlineNode::new("Documents", 2, false),
            OutlineNode::new("Notes.txt", 3, true),
            OutlineNode::new("Trash", 0, true),
        ]);

        let scroll_items: Vec<String> = (1..=18)
            .map(|i| format!("Interface Kit Sample Row #{i:02}"))
            .collect();
        let mut scrollbar = ScrollBarState::new();
        scrollbar.update_bounds(scroll_items.len(), 13);

        let mut alert = AlertState::new(
            AlertType::Warning,
            "",
            "Applying a new ControlLook theme requires restarting active desktop views.",
            vec!["Cancel".into(), "Apply Later".into(), "Restart".into()],
        );
        if show_alert {
            alert.show();
        }

        Self {
            theme,
            focus_handle: cx.focus_handle(),
            tabs,
            input,
            button_clicks: 0,
            check_antialias: true,
            check_live_query: false,
            radio_choice: 1,
            slider_val: 0.65,
            status_bar,
            menu_field,
            outline,
            scroll_items,
            scroll_selected: 0,
            scrollbar,
            alert,
            last_alert_summary: "No alert dismissed yet.".into(),
            no_text,
        }
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        if self.alert.visible {
            match key {
                "escape" => {
                    self.alert.cancel();
                    self.last_alert_summary = "Dismissed via Esc (Cancel)".into();
                    cx.notify();
                }
                "enter" => {
                    let btn_idx = self.alert.default_button;
                    let lbl = self
                        .alert
                        .buttons
                        .get(btn_idx)
                        .cloned()
                        .unwrap_or_default();
                    self.alert.confirm_default();
                    self.last_alert_summary = format!("Confirmed default: {lbl}");
                    cx.notify();
                }
                _ => {}
            }
            return;
        }

        if self.tabs.selected == 0 {
            if key == "escape" && self.input.context_menu_pos().is_some() {
                self.input.close_context_menu();
                cx.notify();
                return;
            }
            if self.input.handle_key_down(ev, cx) != TextInputKeyResult::Ignored {
                self.input.close_context_menu();
                cx.notify();
            }
        }
    }

    fn on_scroll(&mut self, ev: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.selected != 1 {
            return;
        }
        let dy = match ev.delta {
            gpui::ScrollDelta::Lines(p) => p.y,
            gpui::ScrollDelta::Pixels(p) => f32::from(p.y) / 24.0,
        };
        if dy > 0.0 {
            self.scrollbar.scroll_by(-1);
            cx.notify();
        } else if dy < 0.0 {
            self.scrollbar.scroll_by(1);
            cx.notify();
        }
    }

    fn on_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = self.theme.metrics();
        if self.input.handle_mouse_move(ev, m.plain_font, window) {
            cx.notify();
        }
        if self.scrollbar.is_dragging() {
            let row_h = (m.plain_font + 12.0).ceil();
            let total_h = row_h * (self.scrollbar.visible_items as f32);
            let arrow_count = if self.theme.double_arrows { 4.0 } else { 2.0 };
            let track_h = (total_h - arrow_count * m.scrollbar_breadth).max(m.min_knob_size);
            let (_, _, travel) = self.scrollbar.thumb_geometry(
                track_h,
                self.theme.proportional_scrollbar,
                m.min_knob_size,
            );
            self.scrollbar.drag_to(f32::from(ev.position.y), travel);
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, _ev: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.input.is_dragging_selection() {
            self.input.handle_mouse_up();
            cx.notify();
        }
        if self.scrollbar.is_dragging() {
            self.scrollbar.end_drag();
            cx.notify();
        }
    }

    fn render_tab_controls(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let m = t.metrics();
        let sub_fg = tint_color(t.panel_text, 0.65);
        let no_text = self.no_text;
        let lbl = |s: String| -> String { if no_text { String::new() } else { s } };

        let font_sz = m.plain_font;
        let text_ctrl = renku_text_control_interactive(
            "gallery-text-input",
            &t,
            &self.input,
            if no_text { "" } else { "Type text here..." },
            font_sz,
            ControlState::FOCUSED,
            None,
            cx.listener(move |this, ev, window, cx| {
                this.input.handle_mouse_down(ev, font_sz, window);
                cx.notify();
            }),
            cx.listener(move |this, ev, window, cx| {
                if this.input.handle_mouse_move(ev, font_sz, window) {
                    cx.notify();
                }
            }),
            cx.listener(|this, _ev, _window, cx| {
                this.input.handle_mouse_up();
                cx.notify();
            }),
            cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                this.input
                    .open_context_menu(f32::from(ev.position.x), f32::from(ev.position.y));
                cx.notify();
            }),
        );

        let clear_btn = renku_button(
            &t,
            lbl("Clear".into()),
            ButtonStyle::Standard,
            cx.listener(|this, _, _, cx| {
                this.input.clear();
                cx.notify();
            }),
        );

        let primary_btn = renku_button(
            &t,
            lbl(format!("Primary ({})", self.button_clicks)),
            ButtonStyle::Default,
            cx.listener(|this, _, _, cx| {
                this.button_clicks += 1;
                cx.notify();
            }),
        );
        let std_btn = renku_button(
            &t,
            lbl("Standard".into()),
            ButtonStyle::Standard,
            cx.listener(|this, _, _, cx| {
                this.button_clicks += 1;
                cx.notify();
            }),
        );
        let compact_btn = renku_button(
            &t,
            lbl("Compact".into()),
            ButtonStyle::Standard,
            cx.listener(|this, _, _, cx| {
                this.button_clicks = 0;
                cx.notify();
            }),
        );

        let cb1 = renku_checkbox(
            &t,
            lbl("Subpixel antialiasing".into()),
            self.check_antialias,
            cx.listener(|this, _, _, cx| {
                this.check_antialias = !this.check_antialias;
                cx.notify();
            }),
        );
        let cb2 = renku_checkbox(
            &t,
            lbl("Live BFS query indexing".into()),
            self.check_live_query,
            cx.listener(|this, _, _, cx| {
                this.check_live_query = !this.check_live_query;
                cx.notify();
            }),
        );

        let r0 = renku_radio_button(
            &t,
            lbl("Haiku Light".into()),
            self.radio_choice == 0,
            cx.listener(|this, _, _, cx| {
                this.radio_choice = 0;
                cx.notify();
            }),
        );
        let r1 = renku_radio_button(
            &t,
            lbl("Renku Default".into()),
            self.radio_choice == 1,
            cx.listener(|this, _, _, cx| {
                this.radio_choice = 1;
                cx.notify();
            }),
        );
        let r2 = renku_radio_button(
            &t,
            lbl("Dark Slate".into()),
            self.radio_choice == 2,
            cx.listener(|this, _, _, cx| {
                this.radio_choice = 2;
                cx.notify();
            }),
        );

        let slider_dec = renku_button(
            &t,
            "-",
            ButtonStyle::Compact,
            cx.listener(|this, _, _, cx| {
                this.slider_val = (this.slider_val - 0.1).clamp(0.0, 1.0);
                cx.notify();
            }),
        );
        let slider_inc = renku_button(
            &t,
            "+",
            ButtonStyle::Compact,
            cx.listener(|this, _, _, cx| {
                this.slider_val = (this.slider_val + 0.1).clamp(0.0, 1.0);
                cx.notify();
            }),
        );

        let bar_dec = renku_button(
            &t,
            lbl("-15%".into()),
            ButtonStyle::Standard,
            cx.listener(|this, _, _, cx| {
                this.status_bar.update(-15.0);
                this.status_bar.trailing_label = format!("{}%", this.status_bar.value.round() as i32);
                cx.notify();
            }),
        );
        let bar_inc = renku_button(
            &t,
            lbl("+15%".into()),
            ButtonStyle::Standard,
            cx.listener(|this, _, _, cx| {
                this.status_bar.update(15.0);
                this.status_bar.trailing_label = format!("{}%", this.status_bar.value.round() as i32);
                cx.notify();
            }),
        );

        let _ = (sub_fg, slider_dec, slider_inc);

        let mut slider_col = div().w_full().flex().flex_col().gap(px(4.0));
        if !no_text {
            slider_col = slider_col.child(
                div()
                    .pb(px(2.0))
                    .text_size(px(m.plain_font))
                    .text_color(rgb(t.panel_text))
                    .child(format!(
                        "BSlider: {}%",
                        (self.slider_val * 100.0).round() as i32
                    )),
            );
        }
        slider_col = slider_col.child(renku_slider(&t, self.slider_val, 820.0));

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(m.item_spacing))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(m.label_spacing))
                    .child(div().flex_1().child(text_ctrl))
                    .child(clear_btn),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(m.label_spacing))
                    .child(primary_btn)
                    .child(std_btn)
                    .child(compact_btn),
            )
            .child(renku_separator(&t))
            .child(
                div()
                    .w_full()
                    .h(px(if no_text { 154.0 } else { 160.0 }))
                    .flex()
                    .flex_row()
                    .gap(px(m.window_spacing))
                    .child(
                        div().flex_1().h_full().child(renku_labeled_box(
                            &t,
                            if no_text { None } else { Some("BCheckBox") },
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(m.label_spacing))
                                .child(cb1)
                                .child(cb2),
                        )),
                    )
                    .child(
                        div().flex_1().h_full().child(renku_labeled_box(
                            &t,
                            if no_text { None } else { Some("BRadioButton") },
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(m.label_spacing))
                                .child(r0)
                                .child(r1)
                                .child(r2),
                        )),
                    ),
            )
            .child(slider_col)
            .child(
                div()
                    .w_full()
                    .mt(px(if no_text { -8.0 } else { -2.0 }))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(m.label_spacing))
                    .child(renku_status_bar(&t, &self.status_bar, 588.0, None))
                    .child(bar_dec)
                    .child(bar_inc),
            )
    }

    fn render_tab_menus_and_lists(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let m = t.metrics();

        let entity = cx.entity().clone();
        let e_menu = entity.clone();
        let menu = renku_menu_field(
            &t,
            Some("Display scale:"),
            &self.menu_field,
            292.0,
            cx.listener(|this, _, _, cx| {
                this.menu_field.toggle();
                cx.notify();
            }),
            move |idx, _, _, cx| {
                e_menu.update(cx, |this, cx| {
                    this.menu_field.select(idx);
                    cx.notify();
                });
            },
        );

        let e_toggle = entity.clone();
        let e_select = entity.clone();
        let outline = renku_outline_list(
            &t,
            &self.outline,
            move |idx, _, _, cx| {
                e_toggle.update(cx, |this, cx| {
                    this.outline.toggle_expand(idx);
                    cx.notify();
                });
            },
            move |idx, _, _, cx| {
                e_select.update(cx, |this, cx| {
                    this.outline.select(idx);
                    cx.notify();
                });
            },
        );

        let border = tint_color(t.panel_bg, B_DARKEN_2_TINT);
        let row_h = (m.plain_font + 11.0).ceil();
        let visible_rows = self.scrollbar.visible_items;
        let offset = self.scrollbar.offset;

        let list_rows = div()
            .flex_1()
            .bg(rgb(t.list_bg))
            .flex()
            .flex_col()
            .children(
                self.scroll_items
                    .iter()
                    .enumerate()
                    .skip(offset)
                    .take(visible_rows)
                    .map(|(idx, text)| {
                        let sel = idx == self.scroll_selected;
                        let bg = if sel { t.list_selected_bg } else { t.list_bg };
                        let fg = if sel {
                            t.list_selected_text
                        } else {
                            t.list_text
                        };
                        div()
                            .w_full()
                            .h(px(row_h))
                            .px(px(10.0))
                            .bg(rgb(bg))
                            .flex()
                            .items_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.scroll_selected = idx;
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .text_size(px(m.plain_font))
                                    .text_color(rgb(fg))
                                    .whitespace_nowrap()
                                    .child(text.clone()),
                            )
                    }),
            );

        let track_h = row_h * (visible_rows as f32);
        let e_step = entity.clone();
        let e_page = entity.clone();
        let sb = renku_vertical_scrollbar(
            &t,
            &self.scrollbar,
            track_h,
            move |delta, _, cx| {
                e_step.update(cx, |this, cx| {
                    this.scrollbar.scroll_by(delta);
                    cx.notify();
                });
            },
            move |dir, _, cx| {
                e_page.update(cx, |this, cx| {
                    let page = this.scrollbar.visible_items as isize;
                    this.scrollbar.scroll_by(dir * page);
                    cx.notify();
                });
            },
            cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                this.scrollbar.begin_drag(f32::from(ev.position.y));
                cx.notify();
            }),
        );

        let scrollable_box = div()
            .w_full()
            .h(px(track_h + 2.0))
            .border_1()
            .border_color(rgb(border))
            .rounded(px(2.0))
            .flex()
            .flex_row()
            .overflow_hidden()
            .child(list_rows)
            .child(sb);

        let mut outline_sb_state = ScrollBarState::new();
        outline_sb_state.update_bounds(self.outline.visible_indices().len(), visible_rows);
        let outline_sb = renku_vertical_scrollbar(
            &t,
            &outline_sb_state,
            track_h,
            |_, _, _| {},
            |_, _, _| {},
            |_, _, _| {},
        );
        let outline_box = div()
            .w_full()
            .h(px(track_h + 2.0))
            .bg(rgb(t.list_bg))
            .border_1()
            .border_color(rgb(border))
            .rounded(px(2.0))
            .flex()
            .flex_row()
            .overflow_hidden()
            .child(div().flex_1().h_full().child(outline))
            .child(outline_sb);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(m.item_spacing))
            .child(menu)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(m.window_spacing))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(m.plain_font))
                                    .text_color(rgb(t.panel_text))
                                    .child("BOutlineListView (click > / v to collapse)"),
                            )
                            .child(outline_box),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(m.plain_font))
                                    .text_color(rgb(t.panel_text))
                                    .child("BListView + BScrollBar (drag thumb or scroll)"),
                            )
                            .child(scrollable_box),
                    ),
            )
    }

    fn render_tab_alerts(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let m = t.metrics();

        let make_trigger = |label: &'static str, kind: AlertType, title: &'static str, msg: &'static str| {
            renku_button(
                &t,
                label,
                if kind == AlertType::Warning {
                    ButtonStyle::Default
                } else {
                    ButtonStyle::Standard
                },
                cx.listener(move |this, _, _, cx| {
                    this.alert = AlertState::new(
                        kind,
                        title,
                        msg,
                        vec!["Cancel".into(), "OK".into()],
                    );
                    this.alert.show();
                    cx.notify();
                }),
            )
        };

        let _ = &self.last_alert_summary;
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(m.item_spacing))
            .child(
                div()
                    .text_size(px(m.plain_font))
                    .text_color(rgb(t.panel_text))
                    .child("Trigger authentic Haiku BAlert dialogs with left icon stripe:"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(m.label_spacing))
                    .child(make_trigger(
                        "Info Alert",
                        AlertType::Info,
                        "Package Installed",
                        "RenkuSpotLight 0.1.0 is now active in Deskbar.",
                    ))
                    .child(make_trigger(
                        "Idea Alert",
                        AlertType::Idea,
                        "Tip: Global Shortcut",
                        "Press Alt+Space anywhere on the desktop to summon Spotlight.",
                    ))
                    .child(make_trigger(
                        "Warning Alert",
                        AlertType::Warning,
                        "Restart app_server?",
                        "Applying a new ControlLook theme requires restarting active views.",
                    ))
                    .child(make_trigger(
                        "Stop Alert",
                        AlertType::Stop,
                        "Permission Denied",
                        "Cannot write to read-only /boot/system/apps volume.",
                    )),
            )
    }
}

impl Render for GalleryApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        renku_kit::flush_evicted_kit_images(window, cx);
        self.input
            .ensure_caret_blink(self.tabs.selected == 0 && !self.alert.visible, cx);
        let t = self.theme;
        let m = t.metrics();

        let body = match self.tabs.selected {
            0 => div().w_full().child(self.render_tab_controls(cx)),
            1 => div().w_full().child(self.render_tab_menus_and_lists(cx)),
            _ => div().w_full().child(self.render_tab_alerts(cx)),
        };

        let e_tab = cx.entity().clone();
        let tab_view = renku_tab_view(
            &t,
            &self.tabs,
            move |idx, _, _, cx| {
                e_tab.update(cx, |this, cx| {
                    this.tabs.select(idx);
                    this.menu_field.close();
                    cx.notify();
                });
            },
            body,
        );

        let mut root = div()
            .size_full()
            .relative()
            .bg(rgb(t.panel_bg))
            .p(px(m.window_spacing))
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(tab_view);

        if self.tabs.selected == 0 && !self.alert.visible {
            let has_clip = cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .is_some_and(|s| !s.is_empty());
            let labels = TextContextMenuLabels::default();
            let e_dismiss = cx.entity().clone();
            let e_act = cx.entity().clone();
            if let Some(ctx_menu) = renku_text_context_menu(
                &t,
                &self.input,
                true,
                has_clip,
                &labels,
                move |_ev, _w, cx| {
                    e_dismiss.update(cx, |this, cx| {
                        this.input.close_context_menu();
                        cx.notify();
                    });
                },
                move |action, _w, cx| {
                    let clip = cx.read_from_clipboard().and_then(|item| item.text());
                    let write_clip = e_act.update(cx, |this, cx| {
                        let (_changed, out_clip) =
                            this.input.apply_context_action(action, clip.as_deref());
                        cx.notify();
                        out_clip
                    });
                    if let Some(text) = write_clip {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                },
            ) {
                root = root.child(ctx_menu);
            }
        }

        if self.alert.visible {
            let e_alert = cx.entity().clone();
            root = root.child(renku_alert_modal(
                &t,
                &self.alert,
                move |idx, _, _, cx| {
                    e_alert.update(cx, |this, cx| {
                        let lbl = this
                            .alert
                            .buttons
                            .get(idx)
                            .cloned()
                            .unwrap_or_else(|| format!("Button {idx}"));
                        this.alert.dismiss(idx);
                        this.last_alert_summary = format!("Clicked \"{lbl}\" (index {idx})");
                        cx.notify();
                    });
                },
            ));
        }

        root
    }
}

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let mut initial_tab = 0usize;
    let mut show_alert = false;
    let mut open_menu = false;
    let mut borderless = false;
    let mut no_text = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--tab" if i + 1 < args.len() => {
                initial_tab = args[i + 1].parse().unwrap_or(0);
                i += 2;
            }
            "--show-alert" => {
                show_alert = true;
                i += 1;
            }
            "--open-menu" => {
                open_menu = true;
                i += 1;
            }
            "--borderless" => {
                borderless = true;
                i += 1;
            }
            "--no-text" => {
                no_text = true;
                i += 1;
            }
            _ => i += 1,
        }
    }

    let platform = match RenkuPlatform::new("application/x-vnd.RenkuOS-KitGallery") {
        Ok(p) => p,
        Err(err) => {
            eprintln!("[renku-kit-gallery] failed to initialize RenkuPlatform: {err}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let app = Application::with_platform(platform);
    app.run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(900.0), px(580.0)), cx);
        let titlebar = if borderless {
            None
        } else {
            Some(TitlebarOptions {
                title: Some("RenkuOS Interface Kit Gallery".into()),
                ..Default::default()
            })
        };
        let task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar,
                ..Default::default()
            },
            move |window, cx| {
                let view = cx.new(|cx| {
                    GalleryApp::new(initial_tab, show_alert, open_menu, no_text, cx)
                });
                let view_app = view.clone();
                window
                    .observe_window_appearance(move |_win, cx| {
                        view_app.update(cx, |this, cx| {
                            this.theme = HaikuTheme::from_system();
                            cx.notify();
                        });
                    })
                    .detach();
                let focus = view.read(cx).focus_handle.clone();
                window.focus(&focus, cx);
                view
            },
        );
        cx.spawn(async move |_| {
            if let Err(err) = task.await {
                eprintln!("[renku-kit-gallery] open_window failed: {err:?}");
            }
        })
        .detach();
    });
    std::process::ExitCode::SUCCESS
}

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BColumnListView` (sortable multi-column table with beveled
//! column headers, sort direction arrow, and `BScrollView` framing — matching
//! Tracker and ActivityMonitor).

use crate::controls::{ArrowDirection, renku_arrow};
use crate::scroll_view::{BorderStyle, renku_scroll_view};
use crate::scrollbar::ScrollBarState;
use crate::theme::{B_DARKEN_2_TINT, ControlState, HaikuTheme, lerp_color, tint_color};
use gpui::{
    Div, InteractiveElement, MouseButton, MouseDownEvent, ParentElement, Styled, Window, div, px,
    rgb,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Ascending,
    Descending,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColumnSpec {
    pub title: String,
    pub width_px: f32,
}

impl ColumnSpec {
    pub fn new(title: impl Into<String>, width_px: f32) -> Self {
        Self {
            title: title.into(),
            width_px,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColumnListState {
    pub columns: Vec<ColumnSpec>,
    pub rows: Vec<Vec<String>>,
    pub selected_row: Option<usize>,
    pub sort_column: Option<usize>,
    pub sort_order: SortOrder,
    pub scroll: ScrollBarState,
}

impl ColumnListState {
    pub fn new(columns: Vec<ColumnSpec>, rows: Vec<Vec<String>>, visible_rows: usize) -> Self {
        let count = rows.len();
        Self {
            columns,
            rows,
            selected_row: None,
            sort_column: Some(0),
            sort_order: SortOrder::Ascending,
            scroll: ScrollBarState::with_bounds(count, visible_rows),
        }
    }

    pub fn sort_by(&mut self, col_idx: usize) {
        if col_idx >= self.columns.len() {
            return;
        }
        if self.sort_column == Some(col_idx) {
            self.sort_order = match self.sort_order {
                SortOrder::Ascending => SortOrder::Descending,
                SortOrder::Descending => SortOrder::Ascending,
            };
        } else {
            self.sort_column = Some(col_idx);
            self.sort_order = SortOrder::Ascending;
        }
        let order = self.sort_order;
        self.rows.sort_by(|a, b| {
            let va = a.get(col_idx).map(String::as_str).unwrap_or("");
            let vb = b.get(col_idx).map(String::as_str).unwrap_or("");
            match order {
                SortOrder::Ascending => va.cmp(vb),
                SortOrder::Descending => vb.cmp(va),
            }
        });
    }

    pub fn select(&mut self, row_idx: usize) {
        if row_idx < self.rows.len() {
            self.selected_row = Some(row_idx);
            self.scroll.ensure_visible(row_idx);
        }
    }
}

/// Renders an authentic Haiku `BColumnListView` with beveled column headers,
/// sort arrow indicator, selectable rows, and optional vertical `BScrollBar`.
pub fn renku_column_list_view<FH, FR>(
    theme: &HaikuTheme,
    state: &ColumnListState,
    width_px: f32,
    height_px: f32,
    ctrl_state: ControlState,
    on_header_click: FH,
    on_row_click: FR,
) -> Div
where
    FH: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
    FR: Fn(usize, &MouseDownEvent, &mut Window, &mut gpui::App) + Clone + 'static,
{
    let m = theme.metrics();
    let header_h = (m.sub_font + 12.0).ceil();
    let row_h = (m.plain_font + 6.0).ceil();
    let hdr_top = tint_color(theme.panel_bg, 0.72);
    let hdr_bot = tint_color(theme.panel_bg, 1.04);
    let hdr_border = tint_color(theme.panel_bg, B_DARKEN_2_TINT);
    let hdr_hi = tint_color(theme.panel_bg, 0.55);

    let mut header_row = div()
        .w_full()
        .h(px(header_h))
        .border_b_1()
        .border_color(rgb(hdr_border))
        .flex()
        .flex_row();

    for (col_idx, col) in state.columns.iter().enumerate() {
        let cb = on_header_click.clone();
        let grad = div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .children((0..6).map(move |r| {
                let t = r as f32 / 5.0;
                div()
                    .w_full()
                    .flex_1()
                    .bg(rgb(lerp_color(hdr_top, hdr_bot, t)))
            }));

        let mut cell = div()
            .w(px(col.width_px))
            .h_full()
            .relative()
            .overflow_hidden()
            .border_r_1()
            .border_color(rgb(hdr_border))
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                cb(col_idx, ev, window, cx);
            })
            .child(grad);

        let mut content = div()
            .size_full()
            .relative()
            .px(px(6.0))
            .border_t_1()
            .border_l_1()
            .border_color(rgb(hdr_hi))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .text_size(px(m.sub_font))
            .text_color(rgb(theme.panel_text))
            .child(col.title.clone());

        if state.sort_column == Some(col_idx) {
            let dir = match state.sort_order {
                SortOrder::Ascending => ArrowDirection::Down,
                SortOrder::Descending => ArrowDirection::Up,
            };
            content = content.child(renku_arrow(dir, tint_color(theme.panel_text, 0.7)));
        }

        cell = cell.child(content);
        header_row = header_row.child(cell);
    }
    header_row = header_row.child(div().flex_1().h_full().bg(rgb(hdr_bot)));

    let start = state.scroll.offset.min(state.rows.len());
    let end = start
        .saturating_add(state.scroll.visible_items)
        .min(state.rows.len());
    let mut body = div().w_full().flex_1().bg(rgb(theme.list_bg)).flex().flex_col();

    for row_idx in start..end {
        let selected = state.selected_row == Some(row_idx);
        let bg = if selected {
            theme.list_selected_bg
        } else {
            theme.list_bg
        };
        let fg = if selected {
            theme.list_selected_text
        } else {
            theme.list_text
        };
        let cb = on_row_click.clone();
        let row_data = &state.rows[row_idx];
        let mut row_el = div()
            .w_full()
            .h(px(row_h))
            .bg(rgb(bg))
            .flex()
            .flex_row()
            .items_center()
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                cb(row_idx, ev, window, cx);
            });

        for (col_idx, col) in state.columns.iter().enumerate() {
            let val = row_data.get(col_idx).cloned().unwrap_or_default();
            row_el = row_el.child(
                div()
                    .w(px(col.width_px))
                    .h_full()
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(m.plain_font))
                    .text_color(rgb(fg))
                    .child(val),
            );
        }
        body = body.child(row_el);
    }

    let table = div()
        .size_full()
        .flex()
        .flex_col()
        .child(header_row)
        .child(body);

    let v_scroll = if state.rows.len() > state.scroll.visible_items {
        Some((&state.scroll, height_px - 4.0))
    } else {
        None
    };

    div().w(px(width_px)).h(px(height_px)).child(renku_scroll_view(
        theme,
        BorderStyle::Fancy,
        ctrl_state,
        v_scroll,
        None,
        table,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_list_sorts_ascending_and_descending() {
        let mut table = ColumnListState::new(
            vec![ColumnSpec::new("Name", 140.0), ColumnSpec::new("Size", 80.0)],
            vec![
                vec!["zeta.txt".into(), "4 KB".into()],
                vec!["alpha.txt".into(), "12 KB".into()],
            ],
            5,
        );
        // Column 0 starts Ascending -> toggling flips to Descending
        table.sort_by(0);
        assert_eq!(table.sort_order, SortOrder::Descending);
        assert_eq!(table.rows[0][0], "zeta.txt");

        table.sort_by(0);
        assert_eq!(table.sort_order, SortOrder::Ascending);
        assert_eq!(table.rows[0][0], "alpha.txt");
    }

    #[test]
    fn column_list_handles_jagged_rows_oob_sort_selection_and_rendering() {
        let mut table = ColumnListState::new(
            vec![ColumnSpec::new("Name", 120.0), ColumnSpec::new("Type", 90.0)],
            vec![
                vec!["b.rs".into(), "Rust".into()],
                vec!["a.rs".into()], // jagged row missing col 1
                vec!["c.rs".into(), "App".into()],
            ],
            2,
        );
        table.sort_by(99); // OOB no-op
        assert_eq!(table.sort_column, Some(0));

        // Sort by column 1 where missing cell defaults to ""
        table.sort_by(1);
        assert_eq!(table.sort_column, Some(1));
        assert_eq!(table.sort_order, SortOrder::Ascending);
        assert_eq!(table.rows[0][0], "a.rs");

        table.select(99); // OOB ignored
        assert_eq!(table.selected_row, None);
        table.select(2);
        assert_eq!(table.selected_row, Some(2));
        assert_eq!(table.scroll.offset, 1);

        let t = HaikuTheme::default();
        let _ = renku_column_list_view(
            &t,
            &table,
            260.0,
            120.0,
            ControlState::NORMAL,
            |_, _, _, _| {},
            |_, _, _, _| {},
        );
    }
}

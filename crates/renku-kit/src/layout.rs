// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku Interface Kit layout primitives:
//! - `Alignment` (`BAlignment` / `B_ALIGN_*`)
//! - `renku_group_view` (`BGroupView` / `BGroupLayout`)
//! - `renku_grid_view` (`BGridView` / `BGridLayout`)
//! - `renku_space_glue` & `renku_space_strut` (`BSpaceLayoutItem`)

use crate::split_view::Orientation;
use gpui::{Div, IntoElement, ParentElement, Styled, div, px};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HAlignment {
    Left,
    Center,
    Right,
    UseFullWidth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VAlignment {
    Top,
    Middle,
    Bottom,
    UseFullHeight,
}

/// Haiku `BAlignment` (`Alignment.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Alignment {
    pub horizontal: HAlignment,
    pub vertical: VAlignment,
}

impl Alignment {
    pub const fn new(horizontal: HAlignment, vertical: VAlignment) -> Self {
        Self {
            horizontal,
            vertical,
        }
    }

    pub const TOP_LEFT: Self = Self::new(HAlignment::Left, VAlignment::Top);
    pub const CENTER: Self = Self::new(HAlignment::Center, VAlignment::Middle);
    pub const FILL: Self = Self::new(HAlignment::UseFullWidth, VAlignment::UseFullHeight);
}

/// Haiku `BSpaceLayoutItem::CreateGlue()` flexible spacer.
pub fn renku_space_glue() -> Div {
    div().flex_1()
}

/// Haiku `BSpaceLayoutItem::CreateHorizontalStrut()` / `CreateVerticalStrut()`.
pub fn renku_space_strut(width_px: f32, height_px: f32) -> Div {
    div().w(px(width_px)).h(px(height_px)).flex_shrink_0()
}

/// Authentic Haiku `BGroupView` (`GroupView.h`) arranging children horizontally
/// or vertically with uniform Haiku spacing.
pub fn renku_group_view<I, C>(orientation: Orientation, spacing_px: f32, children: I) -> Div
where
    I: IntoIterator<Item = C>,
    C: IntoElement,
{
    let base = match orientation {
        Orientation::Horizontal => div().flex().flex_row().items_center(),
        Orientation::Vertical => div().flex().flex_col(),
    };
    base.gap(px(spacing_px)).children(children)
}

/// Authentic Haiku `BGridView` (`GridView.h`) arranging rows of cells with
/// uniform horizontal and vertical spacing.
pub fn renku_grid_view<R, C>(
    h_spacing_px: f32,
    v_spacing_px: f32,
    rows: R,
) -> Div
where
    R: IntoIterator<Item = Vec<C>>,
    C: IntoElement,
{
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(v_spacing_px))
        .children(rows.into_iter().map(move |cells| {
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(h_spacing_px))
                .children(cells)
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alignment_presets_match_haiku_constants() {
        assert_eq!(Alignment::TOP_LEFT.horizontal, HAlignment::Left);
        assert_eq!(Alignment::TOP_LEFT.vertical, VAlignment::Top);
        assert_eq!(Alignment::CENTER.horizontal, HAlignment::Center);
        assert_eq!(Alignment::FILL.vertical, VAlignment::UseFullHeight);
    }

    #[test]
    fn group_grid_and_spacers_build_for_empty_and_populated_layouts() {
        let _ = renku_space_glue();
        let _ = renku_space_strut(12.0, 8.0);
        let _ = renku_group_view(Orientation::Horizontal, 6.0, [div(), div()]);
        let _ = renku_group_view(Orientation::Vertical, 8.0, Vec::<Div>::new());
        let _ = renku_grid_view(6.0, 4.0, vec![vec![div(), div()], vec![div()]]);
        let _ = renku_grid_view::<Vec<Vec<Div>>, Div>(4.0, 4.0, vec![]);
    }
}

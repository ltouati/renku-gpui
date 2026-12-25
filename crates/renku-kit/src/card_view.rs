// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Authentic Haiku `BCardView` / `BCardLayout` page container.

use gpui::{Div, IntoElement, ParentElement, Styled, div};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardViewState {
    pub visible_index: usize,
    pub count: usize,
}

impl CardViewState {
    pub fn new(count: usize) -> Self {
        Self {
            visible_index: 0,
            count,
        }
    }

    pub fn set_visible(&mut self, index: usize) {
        if self.count == 0 {
            self.visible_index = 0;
        } else {
            self.visible_index = index.min(self.count - 1);
        }
    }
}

/// Renders the active card of a `BCardView`.
pub fn renku_card_view<C: IntoElement>(
    state: &CardViewState,
    mut cards: Vec<C>,
) -> Div {
    let mut container = div().size_full().flex().flex_col();
    if state.visible_index < cards.len() {
        let card = cards.swap_remove(state.visible_index);
        container = container.child(card);
    }
    container
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_view_clamps_visible_index() {
        let mut cv = CardViewState::new(3);
        cv.set_visible(10);
        assert_eq!(cv.visible_index, 2);
        cv.set_visible(1);
        assert_eq!(cv.visible_index, 1);
    }
}

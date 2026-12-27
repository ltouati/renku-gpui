// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! SwiftUI-inspired declarative animation sugar for RenkuOS GPUI apps.
//!
//! Built directly on GPUI's native analytical spring math and
//! `window.with_element_state` persistence with `#![forbid(unsafe_code)]`,
//! exclusive Rust ownership (no `Arc<Mutex>` / `Rc<RefCell>`), automatic
//! `cx.reduce_motion()` handling, and zero idle CPU when animations settle.
//!
//! # Quick Start
//!
//! **1. Declarative element modifiers (SwiftUI `.animation(_:value:)`):**
//! ```no_run
//! use gpui::{ParentElement, Styled, div, px};
//! use renku_kit::animation::{Edge, Motion, RenkuAnimateExt, Transition, ms};
//!
//! fn card(visible: bool, active: bool) -> impl gpui::IntoElement {
//!     let pop_in = Transition::move_edge(Edge::Top, 16.0).combined(Transition::opacity());
//!     div()
//!         .w(px(260.0))
//!         .animated("card", Motion::snappy())
//!         .opacity(if visible { 1.0 } else { 0.0 })
//!         .offset(if visible { (0.0, 0.0) } else { (-20.0, 0.0) })
//!         .motion(Motion::ease_out(ms(160)))
//!         .bg(if active { 0x336698_u32 } else { 0xEBEBEB_u32 })
//!         .transition(visible, pop_in)
//!         .child("Hello RenkuOS")
//! }
//! ```
//!
//! **2. View-owned state + `with_animation` (SwiftUI `@State` + `withAnimation`):**
//! ```
//! use renku_kit::animation::{Animated, Motion, with_animation};
//!
//! let mut drawer_x = Animated::new(-280.0_f32);
//! let mut scrim = Animated::new(0.0_f32);
//! with_animation(Motion::snappy(), |anim| {
//!     anim.set(&mut drawer_x, 0.0);
//!     anim.set(&mut scrim, 0.42);
//! });
//! ```
//!
//! **3. Declarative keyframes & custom animatable structs:**
//! ```
//! use renku_kit::animation::{Curve, ms};
//! use renku_kit::{animatable_struct, keyframes};
//!
//! animatable_struct! {
//!     pub struct SlidePose {
//!         pub offset_x: f32,
//!         pub opacity: f32,
//!     }
//! }
//!
//! let exit = keyframes![
//!     0.0_f32,
//!     to -340.0_f32 over ms(220) with Curve::EaseOutCubic,
//!     hold ms(180),
//! ];
//! assert_eq!(exit.total_duration(), ms(400));
//! ```

mod animatable;
mod curve;
mod element;
mod timeline;
mod value;

pub use animatable::{AnimColor, AnimRect, Animatable, MAX_ANIM_CHANNELS, sanitize_channel};
pub use curve::{
    Curve, MAX_ANIM_DURATION_SECS, Motion, MotionKind, RepeatMode, Spring, ms, secs,
};
pub use element::{AnimatedElement, RenkuAnimateExt};
pub use timeline::{Edge, KeyframeSegment, KeyframeTimeline, PhaseSequence, Transition};
pub use value::{Animated, AnimationTx, with_animation};

pub use crate::{animatable_struct, keyframes};

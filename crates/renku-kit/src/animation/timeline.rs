// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Declarative [`KeyframeTimeline`], [`PhaseSequence`], [`Transition`], and
//! the [`keyframes!`] macro.

use std::time::{Duration, Instant};

use gpui::{AbsoluteLength, DefiniteLength, Length, Position, Styled, px};
use smallvec::SmallVec;

use super::animatable::{Animatable, MAX_ANIM_CHANNELS};
use super::curve::{Curve, MAX_ANIM_DURATION, Motion, sanitize_duration, sanitize_finite};
use super::value::Animated;

const MAX_KEYFRAME_SEGMENTS: usize = 256;
pub(crate) const MAX_PHASE_COUNT: usize = 64;
const MAX_TRANSITION_EFFECTS: usize = 16;
pub(crate) const MAX_LAYOUT_PX: f32 = 1_000_000.0;

/// Single timed segment inside a [`KeyframeTimeline`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyframeSegment<T: Animatable> {
    pub to: T,
    pub duration: Duration,
    pub curve: Curve,
}

/// Multi-segment timed keyframe timeline mirroring SwiftUI's `KeyframeTrack`.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframeTimeline<T: Animatable> {
    start: T,
    segments: Vec<KeyframeSegment<T>>,
    total_duration: Duration,
    repeating: bool,
    autoreverses: bool,
}

impl<T: Animatable> KeyframeTimeline<T> {
    /// Starts a new timeline anchored at `initial`.
    pub fn new(initial: T) -> Self {
        Self {
            start: initial,
            segments: Vec::new(),
            total_duration: Duration::ZERO,
            repeating: false,
            autoreverses: false,
        }
    }

    /// Appends a segment interpolating to `to` over `duration` using `curve`.
    pub fn then(mut self, to: T, duration: Duration, curve: Curve) -> Self {
        if self.segments.len() >= MAX_KEYFRAME_SEGMENTS {
            return self;
        }
        let remaining = MAX_ANIM_DURATION.saturating_sub(self.total_duration);
        let duration = sanitize_duration(duration, remaining);
        self.total_duration = self.total_duration.saturating_add(duration);
        self.segments.push(KeyframeSegment {
            to,
            duration,
            curve: curve.sanitized(),
        });
        self
    }

    /// Holds the current end value steady for `duration`.
    pub fn hold(self, duration: Duration) -> Self {
        let last = self.end_value();
        self.then(last, duration, Curve::Linear)
    }

    /// Builds a timeline from normalized stops `(progress_0_to_1, value, curve)`
    /// distributed across `total_duration`.
    ///
    /// Stops are stably sorted by clamped progress, and leading/trailing gaps
    /// (`p0 > 0.0` or `p_last < 1.0`) hold the start/end values so the total
    /// timeline duration matches `total_duration`.
    pub fn from_normalized(total_duration: Duration, stops: &[(f32, T, Curve)]) -> Option<Self> {
        if stops.is_empty() {
            return None;
        }
        let total = sanitize_duration(total_duration, MAX_ANIM_DURATION);
        let mut sorted: Vec<(f32, T, Curve)> = stops
            .iter()
            .take(MAX_KEYFRAME_SEGMENTS.saturating_sub(2))
            .map(|&(p, v, c)| (sanitize_finite(p, 0.0).clamp(0.0, 1.0), v, c.sanitized()))
            .collect();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));

        let total_nanos = total.as_nanos();
        let nanos_at = |p: f32| -> u128 {
            ((total_nanos as f64) * (p as f64)).round().clamp(0.0, total_nanos as f64) as u128
        };

        let first = sorted[0];
        let mut timeline = Self::new(first.1);
        let mut prev_nanos = 0u128;

        let first_nanos = nanos_at(first.0);
        if first_nanos > 0 {
            timeline = timeline.hold(Duration::from_nanos(first_nanos as u64));
            prev_nanos = first_nanos;
        }

        for &(p, value, curve) in sorted.iter().skip(1) {
            let cur_nanos = nanos_at(p).max(prev_nanos);
            let seg_dur = Duration::from_nanos((cur_nanos - prev_nanos) as u64);
            timeline = timeline.then(value, seg_dur, curve);
            prev_nanos = cur_nanos;
        }

        if total_nanos > prev_nanos {
            timeline = timeline.hold(Duration::from_nanos((total_nanos - prev_nanos) as u64));
        }

        Some(timeline)
    }

    /// Enables or disables infinite looping.
    pub const fn repeat(mut self, repeating: bool) -> Self {
        self.repeating = repeating;
        self
    }

    /// When repeating, reverses direction on alternating cycles.
    pub const fn autoreverses(mut self, autoreverses: bool) -> Self {
        self.autoreverses = autoreverses;
        self
    }

    #[inline]
    pub const fn is_repeating(&self) -> bool {
        self.repeating
    }

    #[inline]
    pub const fn total_duration(&self) -> Duration {
        self.total_duration
    }

    #[inline]
    pub fn start_value(&self) -> T {
        self.start
    }

    #[inline]
    pub fn end_value(&self) -> T {
        self.segments.last().map_or(self.start, |seg| seg.to)
    }

    /// Returns `true` once a non-repeating timeline has reached its total duration.
    #[inline]
    pub fn is_finished(&self, elapsed: Duration) -> bool {
        if self.repeating && !self.total_duration.is_zero() {
            return false;
        }
        elapsed >= self.total_duration
    }

    /// Evaluates the timeline at `elapsed`.
    ///
    /// Repeating timelines reduce modulo period in exact integer nanoseconds
    /// so long-running desktop loops never lose precision.
    pub fn sample(&self, elapsed: Duration) -> T {
        if self.segments.is_empty() || self.total_duration.is_zero() {
            return self.end_value();
        }

        let total_nanos = self.total_duration.as_nanos();
        if total_nanos == 0 {
            return self.end_value();
        }

        let local_nanos = if self.repeating {
            let period_nanos = if self.autoreverses {
                total_nanos.saturating_mul(2)
            } else {
                total_nanos
            };
            let wrapped = elapsed.as_nanos() % period_nanos;
            if self.autoreverses && wrapped > total_nanos {
                period_nanos - wrapped
            } else {
                wrapped
            }
        } else {
            let e = elapsed.as_nanos();
            if e >= total_nanos {
                return self.end_value();
            }
            e
        };

        self.sample_local_nanos(local_nanos)
    }

    /// Evaluates a single non-wrapping pass at normalized progress `0.0..=1.0`.
    pub fn sample_normalized(&self, progress: f32) -> T {
        if self.segments.is_empty() || self.total_duration.is_zero() {
            return self.end_value();
        }
        let p = sanitize_finite(progress, 0.0).clamp(0.0, 1.0);
        if p <= 0.0 {
            return self.start_value();
        }
        if p >= 1.0 {
            return self.end_value();
        }
        let total_nanos = self.total_duration.as_nanos();
        let local_nanos = ((total_nanos as f64) * (p as f64))
            .round()
            .clamp(0.0, total_nanos as f64) as u128;
        self.sample_local_nanos(local_nanos)
    }

    fn sample_local_nanos(&self, local_nanos: u128) -> T {
        let mut cursor_nanos = 0u128;
        let mut prev_val = self.start;
        for seg in &self.segments {
            let seg_nanos = seg.duration.as_nanos();
            if seg_nanos == 0 {
                prev_val = seg.to;
                continue;
            }
            let seg_end = cursor_nanos.saturating_add(seg_nanos);
            if local_nanos <= seg_end {
                let u = ((local_nanos - cursor_nanos) as f64 / seg_nanos as f64).clamp(0.0, 1.0);
                let eased = seg.curve.sample(u as f32);
                return prev_val.lerp(&seg.to, eased);
            }
            cursor_nanos = seg_end;
            prev_val = seg.to;
        }
        self.end_value()
    }
}

/// Declarative keyframe builder supporting SwiftUI sequential tracks and
/// normalized stop tables.
///
/// Sequential form:
/// ```
/// use renku_kit::animation::{Curve, ms};
/// use renku_kit::keyframes;
///
/// let exit = keyframes![
///     0.0_f32,
///     to -340.0_f32 over ms(220) with Curve::EaseOutCubic,
///     hold ms(180),
/// ];
/// assert_eq!(exit.total_duration(), ms(400));
/// ```
///
/// Normalized-stop form (`with Curve`, defaulting to `Curve::EaseInOut`):
/// ```
/// use renku_kit::animation::{Curve, ms};
/// use renku_kit::keyframes;
///
/// let pulse = keyframes! {
///     duration: ms(300),
///     0.0 => 0.0_f32,
///     0.5 => 1.0_f32 with Curve::EaseOut,
///     1.0 => 0.0_f32 with Curve::EaseIn,
/// };
/// assert_eq!(pulse.total_duration(), ms(300));
/// ```
#[macro_export]
macro_rules! keyframes {
    // Normalized stops form (requires at least one stop syntactically):
    // keyframes! { duration: ms(400), 0.0 => start, 0.5 => mid with Curve::EaseOut, 1.0 => end }
    (
        duration: $dur:expr,
        $p0:expr => $($rest:tt)+
    ) => {{
        let mut stops = ::std::vec::Vec::new();
        $crate::keyframes!(@norm_val stops, $p0, [] $($rest)+);
        let fallback = stops[0].1;
        $crate::animation::KeyframeTimeline::from_normalized($dur, &stops)
            .unwrap_or_else(|| $crate::animation::KeyframeTimeline::new(fallback))
    }};

    // Sequential segment form (supports single value with optional trailing comma):
    // keyframes![initial, to v1 over d1 with c1, to v2 over d2, hold d3]
    ($initial:expr $(, $($rest:tt)* )?) => {{
        let timeline = $crate::animation::KeyframeTimeline::new($initial);
        $crate::keyframes!(@seq timeline $(, $($rest)* )?)
    }};

    (@norm_parse $stops:ident,) => {};
    (@norm_parse $stops:ident) => {};
    (@norm_parse $stops:ident, $p:expr => $($rest:tt)+) => {
        $crate::keyframes!(@norm_val $stops, $p, [] $($rest)+);
    };
    (@norm_val $stops:ident, $p:expr, [$($val:tt)+] with $curve:expr $(, $($rest:tt)*)?) => {
        $stops.push(($p, $($val)+, $curve));
        $crate::keyframes!(@norm_parse $stops, $($($rest)*)?);
    };
    (@norm_val $stops:ident, $p:expr, [$($val:tt)+] , $($rest:tt)*) => {
        $stops.push(($p, $($val)+, $crate::animation::Curve::EaseInOut));
        $crate::keyframes!(@norm_parse $stops, $($rest)*);
    };
    (@norm_val $stops:ident, $p:expr, [$($val:tt)+]) => {
        $stops.push(($p, $($val)+, $crate::animation::Curve::EaseInOut));
    };
    (@norm_val $stops:ident, $p:expr, [$($val:tt)*] $head:tt $($rest:tt)*) => {
        $crate::keyframes!(@norm_val $stops, $p, [$($val)* $head] $($rest)*);
    };

    (@seq $tl:ident) => { $tl };
    (@seq $tl:ident,) => { $tl };
    (@seq $tl:ident, to $($rest:tt)+) => {
        $crate::keyframes!(@to_acc $tl [] $($rest)+)
    };
    (@seq $tl:ident, hold $dur:expr $(, $($rest:tt)*)?) => {{
        let $tl = $tl.hold($dur);
        $crate::keyframes!(@seq $tl $(, $($rest)*)?)
    }};

    (@to_acc $tl:ident [$($val:tt)+] over $($rest:tt)+) => {
        $crate::keyframes!(@over_acc $tl [$($val)+] [] $($rest)+)
    };
    (@to_acc $tl:ident [$($val:tt)*] $head:tt $($rest:tt)+) => {
        $crate::keyframes!(@to_acc $tl [$($val)* $head] $($rest)+)
    };

    (@over_acc $tl:ident [$($val:tt)+] [$($dur:tt)+] with $curve:expr $(, $($rest:tt)*)?) => {{
        let $tl = $tl.then($($val)+, $($dur)+, $curve);
        $crate::keyframes!(@seq $tl $(, $($rest)*)?)
    }};
    (@over_acc $tl:ident [$($val:tt)+] [$($dur:tt)+] , $($rest:tt)*) => {{
        let $tl = $tl.then($($val)+, $($dur)+, $crate::animation::Curve::EaseInOut);
        $crate::keyframes!(@seq $tl, $($rest)*)
    }};
    (@over_acc $tl:ident [$($val:tt)+] [$($dur:tt)+]) => {{
        $tl.then($($val)+, $($dur)+, $crate::animation::Curve::EaseInOut)
    }};
    (@over_acc $tl:ident [$($val:tt)+] [$($dur:tt)*] $head:tt $($rest:tt)*) => {
        $crate::keyframes!(@over_acc $tl [$($val)+] [$($dur)* $head] $($rest)*)
    };
}

/// Ordered multi-phase runner mirroring SwiftUI's `PhaseAnimator`.
///
/// Steps through `phases[0] -> phases[1] -> ... -> phases[n - 1]`, advancing
/// seamlessly across instant or duplicate phases and wrapping cleanly when
/// [`PhaseSequence::repeat_forever`] is enabled.
#[derive(Debug, Clone)]
pub struct PhaseSequence<T: Animatable> {
    phases: Vec<(T, Motion)>,
    current_index: usize,
    target_index: usize,
    animator: Animated<T>,
    running: bool,
    repeat_forever: bool,
    just_completed: bool,
}

impl<T: Animatable> PhaseSequence<T> {
    /// Creates a sequence from `phases` sharing `default_motion`.
    pub fn new(phases: impl IntoIterator<Item = T>, default_motion: Motion) -> Self {
        Self::with_phase_motions(phases.into_iter().map(|p| (p, default_motion)))
    }

    /// Creates a sequence where each target phase specifies its own [`Motion`].
    pub fn with_phase_motions(phases: impl IntoIterator<Item = (T, Motion)>) -> Self {
        let collected: Vec<(T, Motion)> = phases.into_iter().take(MAX_PHASE_COUNT).collect();
        let initial = collected
            .first()
            .map(|(v, _)| *v)
            .unwrap_or_else(|| T::from_channels(&[0.0; MAX_ANIM_CHANNELS]));
        Self {
            phases: collected,
            current_index: 0,
            target_index: 0,
            animator: Animated::new(initial),
            running: false,
            repeat_forever: false,
            just_completed: false,
        }
    }

    /// Configures whether the sequence loops cleanly back through all phases.
    pub const fn repeat_forever(mut self, repeat: bool) -> Self {
        self.repeat_forever = repeat;
        self
    }

    /// Begins stepping through the phase sequence from phase 0.
    pub fn start(&mut self) {
        self.just_completed = false;
        if self.phases.len() < 2 {
            self.running = false;
            return;
        }
        self.current_index = 0;
        self.target_index = 0;
        self.animator.snap_to(self.phases[0].0);
        self.running = true;
        self.advance_to_next_active(None);
    }

    /// Alias for [`PhaseSequence::start`] that resets back to phase 0.
    #[inline]
    pub fn restart(&mut self) {
        self.start();
    }

    /// Index of the phase currently being transitioned from (or resting on).
    #[inline]
    pub const fn current_index(&self) -> usize {
        self.current_index
    }

    #[inline]
    pub fn value(&self) -> T {
        self.animator.value()
    }

    #[inline]
    pub fn is_animating(&self) -> bool {
        self.running && self.animator.is_animating()
    }

    /// Returns `true` once when the final phase settles.
    #[inline]
    pub fn take_completed(&mut self) -> bool {
        let done = self.just_completed;
        self.just_completed = false;
        done
    }

    /// Advances the phase sequence using an explicit clock (deterministic tests).
    pub fn sample_at(&mut self, now: Instant, reduce_motion: bool) -> T {
        if !self.running || self.phases.len() < 2 {
            return self.animator.value();
        }
        if reduce_motion {
            let rest_idx = if self.repeat_forever {
                0
            } else {
                self.phases.len() - 1
            };
            self.current_index = rest_idx;
            self.target_index = rest_idx;
            let rest_val = self.phases[rest_idx].0;
            self.animator.snap_to(rest_val);
            self.running = false;
            self.just_completed = !self.repeat_forever;
            return rest_val;
        }

        let _ = self.animator.sample_at(now, false);
        if self.animator.is_settled() {
            self.advance_to_next_active(Some(now));
        }
        self.animator.value()
    }

    /// Advances using GPUI's clock, honors `cx.reduce_motion()`, and requests frames while active.
    pub fn sample(&mut self, window: &gpui::Window, cx: &gpui::App) -> T {
        let now = cx.background_executor().now();
        let val = self.sample_at(now, cx.reduce_motion());
        if self.is_animating() {
            window.request_animation_frame();
        }
        val
    }

    /// Advances across any settled, instant, or duplicate-valued phases within a
    /// strict `phases.len()` step bound until an active transition starts or the
    /// sequence finishes cleanly.
    fn advance_to_next_active(&mut self, stamp_now: Option<Instant>) {
        let len = self.phases.len();
        for _ in 0..len {
            let arrived = self.target_index;
            let next_target = if arrived + 1 < len {
                arrived + 1
            } else if self.repeat_forever {
                0
            } else {
                self.current_index = arrived;
                self.running = false;
                self.just_completed = true;
                return;
            };

            self.current_index = arrived;
            self.target_index = next_target;
            let (target_val, motion) = self.phases[next_target];
            self.animator.animate_to(target_val, motion);
            if let Some(now) = stamp_now {
                let _ = self.animator.sample_at(now, false);
            }
            if self.animator.is_animating() {
                return;
            }
        }
        // All phases are identical or instant: stop cleanly instead of spinning RAF.
        self.current_index = self.target_index;
        self.running = false;
        self.just_completed = !self.repeat_forever;
    }
}

/// Screen or container edge used by [`Transition::move_edge`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Leading,
    Trailing,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum TransitionEffect {
    Opacity { min_alpha: f32 },
    MoveEdge { edge: Edge, distance: f32 },
    Offset { x: f32, y: f32 },
    CollapseHeight { expanded_height: f32 },
    CollapseWidth { expanded_width: f32 },
}

impl TransitionEffect {
    fn apply<E: Styled>(self, el: E, progress: f32, is_settled: bool) -> E {
        let hidden_factor = 1.0 - progress;
        match self {
            Self::Opacity { min_alpha } => {
                let floor = sanitize_finite(min_alpha, 0.0).clamp(0.0, 1.0);
                let p = sanitize_finite(progress, 1.0).clamp(0.0, 1.0);
                let alpha = floor + (1.0 - floor) * p;
                apply_opacity_factor(el, alpha)
            }
            Self::MoveEdge { edge, distance } => {
                let d = sanitize_finite(distance, 0.0).clamp(-10_000.0, 10_000.0) * hidden_factor;
                let (dx, dy) = match edge {
                    Edge::Top => (0.0, -d),
                    Edge::Bottom => (0.0, d),
                    Edge::Leading => (-d, 0.0),
                    Edge::Trailing => (d, 0.0),
                };
                apply_offset(el, dx, dy)
            }
            Self::Offset { x, y } => apply_offset(
                el,
                sanitize_finite(x, 0.0).clamp(-10_000.0, 10_000.0) * hidden_factor,
                sanitize_finite(y, 0.0).clamp(-10_000.0, 10_000.0) * hidden_factor,
            ),
            Self::CollapseHeight { expanded_height } => {
                if is_settled && progress >= 0.9999 {
                    el
                } else {
                    let max_h = sanitize_finite(expanded_height, 0.0).clamp(0.0, 20_000.0);
                    let h = (max_h * progress.clamp(0.0, 1.0)).max(0.0);
                    el.h(px(h)).overflow_hidden()
                }
            }
            Self::CollapseWidth { expanded_width } => {
                if is_settled && progress >= 0.9999 {
                    el
                } else {
                    let max_w = sanitize_finite(expanded_width, 0.0).clamp(0.0, 20_000.0);
                    let w = (max_w * progress.clamp(0.0, 1.0)).max(0.0);
                    el.w(px(w)).overflow_hidden()
                }
            }
        }
    }
}

/// Composable, flat, stack-safe presentation transition mirroring SwiftUI's
/// `AnyTransition`.
///
/// Progress `1.0` represents the fully presented (identity) state; `0.0`
/// represents the hidden/dismissed state. Backed by bounded inline effect lists
/// (zero recursion, zero heap trees, immune to stack-overflow or $O(2^d)$ DoS).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Transition {
    insertion: SmallVec<[TransitionEffect; 2]>,
    removal: SmallVec<[TransitionEffect; 2]>,
}

impl Transition {
    /// No visual change.
    pub fn identity() -> Self {
        Self::default()
    }

    fn single(effect: TransitionEffect) -> Self {
        let mut insertion = SmallVec::new();
        insertion.push(effect);
        let mut removal = SmallVec::new();
        removal.push(effect);
        Self { insertion, removal }
    }

    /// Fades opacity between `0.0` (hidden) and `1.0` (presented).
    pub fn opacity() -> Self {
        Self::opacity_from(0.0)
    }

    /// Fades opacity between `min_alpha` (`0.0..=1.0`, clamped) and `1.0` so
    /// subpage or content swaps stay legible on Frame 0 instead of flashing blank.
    ///
    /// Symmetric across insertion and removal (`min_alpha <-> 1.0`); wrap with
    /// [`Transition::asymmetric`] if removal should fade all the way to `0.0`.
    pub fn opacity_from(min_alpha: f32) -> Self {
        Self::single(TransitionEffect::Opacity {
            min_alpha: sanitize_finite(min_alpha, 0.0).clamp(0.0, 1.0),
        })
    }

    /// Translates in from or out toward `edge` by `distance` logical pixels.
    pub fn move_edge(edge: Edge, distance: f32) -> Self {
        Self::single(TransitionEffect::MoveEdge {
            edge,
            distance: sanitize_finite(distance, 0.0).clamp(-10_000.0, 10_000.0),
        })
    }

    /// SwiftUI-style `.slide`: inserts from `Leading` and removes toward `Trailing`.
    pub fn slide(distance: f32) -> Self {
        Self::asymmetric(
            Self::move_edge(Edge::Leading, distance),
            Self::move_edge(Edge::Trailing, distance),
        )
    }

    /// Translates by `(x, y)` logical pixels when hidden.
    pub fn offset(x: f32, y: f32) -> Self {
        Self::single(TransitionEffect::Offset {
            x: sanitize_finite(x, 0.0).clamp(-10_000.0, 10_000.0),
            y: sanitize_finite(y, 0.0).clamp(-10_000.0, 10_000.0),
        })
    }

    /// Collapses height smoothly between `0.0` and `expanded_height` with overflow clipping.
    pub fn collapse_height(expanded_height: f32) -> Self {
        Self::single(TransitionEffect::CollapseHeight {
            expanded_height: sanitize_finite(expanded_height, 0.0).clamp(0.0, 20_000.0),
        })
    }

    /// Collapses width smoothly between `0.0` and `expanded_width` with overflow clipping.
    pub fn collapse_width(expanded_width: f32) -> Self {
        Self::single(TransitionEffect::CollapseWidth {
            expanded_width: sanitize_finite(expanded_width, 0.0).clamp(0.0, 20_000.0),
        })
    }

    /// Combines two transitions (like SwiftUI `.move(edge: .top).combined(with: .opacity)`).
    ///
    /// Bounded to [`MAX_TRANSITION_EFFECTS`] per direction so repeated combination
    /// stays $O(1)$ in memory and CPU.
    pub fn combined(mut self, other: Transition) -> Self {
        for eff in other.insertion {
            if self.insertion.len() >= MAX_TRANSITION_EFFECTS {
                break;
            }
            self.insertion.push(eff);
        }
        for eff in other.removal {
            if self.removal.len() >= MAX_TRANSITION_EFFECTS {
                break;
            }
            self.removal.push(eff);
        }
        self
    }

    /// Uses different transitions for insertion (`visible: false -> true`) and removal.
    pub fn asymmetric(insertion: Transition, removal: Transition) -> Self {
        Self {
            insertion: insertion.insertion,
            removal: removal.removal,
        }
    }

    /// Applies this transition to `el` at presentation `progress` (`0.0` hidden .. `1.0` shown).
    pub fn apply<E: Styled>(&self, el: E, progress: f32, inserting: bool) -> E {
        let is_settled = progress.is_finite() && progress >= 0.9999;
        self.apply_with_settled(el, progress, inserting, is_settled)
    }

    pub(crate) fn apply_with_settled<E: Styled>(
        &self,
        mut el: E,
        progress: f32,
        inserting: bool,
        is_settled: bool,
    ) -> E {
        let p = sanitize_finite(progress, if inserting { 1.0 } else { 0.0 }).clamp(-0.5, 1.5);
        let effects = if inserting {
            &self.insertion
        } else {
            &self.removal
        };
        for &effect in effects {
            el = effect.apply(el, p, is_settled);
        }
        el
    }
}

/// Applies an additive `(dx, dy)` pixel offset while preserving `Position::Absolute`,
/// right/bottom pixel anchors, and non-pixel (`relative`/`rems`) insets.
pub(crate) fn apply_offset<E: Styled>(mut el: E, dx: f32, dy: f32) -> E {
    let dx = sanitize_finite(dx, 0.0).clamp(-MAX_LAYOUT_PX, MAX_LAYOUT_PX);
    let dy = sanitize_finite(dy, 0.0).clamp(-MAX_LAYOUT_PX, MAX_LAYOUT_PX);
    if dx == 0.0 && dy == 0.0 {
        return el;
    }
    if el.style().position.is_none() {
        el.style().position = Some(Position::Relative);
    }
    if dx != 0.0 {
        match (el.style().inset.left, el.style().inset.right) {
            (Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(p)))), _) => {
                let base = sanitize_finite(p.as_f32(), 0.0) as f64;
                let next = (base + dx as f64).clamp(-(MAX_LAYOUT_PX as f64), MAX_LAYOUT_PX as f64);
                el = el.left(px(next as f32));
            }
            (None, Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(r))))) => {
                let base = sanitize_finite(r.as_f32(), 0.0) as f64;
                let next = (base - dx as f64).clamp(-(MAX_LAYOUT_PX as f64), MAX_LAYOUT_PX as f64);
                el = el.right(px(next as f32));
            }
            (None, None) => {
                el = el.left(px(dx));
            }
            (Some(_), _) | (None, Some(_)) => {}
        }
    }
    if dy != 0.0 {
        match (el.style().inset.top, el.style().inset.bottom) {
            (Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(p)))), _) => {
                let base = sanitize_finite(p.as_f32(), 0.0) as f64;
                let next = (base + dy as f64).clamp(-(MAX_LAYOUT_PX as f64), MAX_LAYOUT_PX as f64);
                el = el.top(px(next as f32));
            }
            (None, Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(b))))) => {
                let base = sanitize_finite(b.as_f32(), 0.0) as f64;
                let next = (base - dy as f64).clamp(-(MAX_LAYOUT_PX as f64), MAX_LAYOUT_PX as f64);
                el = el.bottom(px(next as f32));
            }
            (None, None) => {
                el = el.top(px(dy));
            }
            (Some(_), _) | (None, Some(_)) => {}
        }
    }
    el
}

/// Multiplies `factor` into any existing element opacity (`0.0..=1.0`).
pub(crate) fn apply_opacity_factor<E: Styled>(mut el: E, factor: f32) -> E {
    let f = sanitize_finite(factor, 1.0).clamp(0.0, 1.0);
    let combined = match el.style().opacity {
        Some(prev) if prev.is_finite() => (prev * f).clamp(0.0, 1.0),
        _ => f,
    };
    el.opacity(combined)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::curve::ms;
    use gpui::{div, relative, rems};

    #[test]
    fn collapse_height_keeps_clip_while_animating_and_releases_when_settled() {
        let tx = Transition::collapse_height(100.0);

        // Overshooting spring (not yet settled) keeps height constraint -> zero flicker
        let mut overshooting = tx.apply_with_settled(div(), 1.03, true, false);
        assert_eq!(
            overshooting.style().size.height,
            Some(Length::Definite(DefiniteLength::Absolute(
                AbsoluteLength::Pixels(px(100.0))
            )))
        );

        // Once settled at 1.0, natural layout height is restored
        let mut rest = tx.apply_with_settled(div(), 1.0, true, true);
        assert!(rest.style().size.height.is_none());
    }

    #[test]
    fn offset_preserves_absolute_right_bottom_relative_and_rems_insets() {
        let combined =
            Transition::move_edge(Edge::Top, 20.0).combined(Transition::offset(10.0, 0.0));
        let mut el = combined.apply(div().absolute().left(px(100.0)).top(px(50.0)), 0.0, true);
        assert_eq!(el.style().position, Some(Position::Absolute));
        assert_eq!(
            el.style().inset.left,
            Some(Length::Definite(DefiniteLength::Absolute(
                AbsoluteLength::Pixels(px(110.0))
            )))
        );
        assert_eq!(
            el.style().inset.top,
            Some(Length::Definite(DefiniteLength::Absolute(
                AbsoluteLength::Pixels(px(30.0))
            )))
        );

        // Right-anchored overlay shifts right inset instead of setting left (no stretch)
        let mut right_el = apply_offset(div().absolute().right(px(16.0)), 10.0, 0.0);
        assert!(right_el.style().inset.left.is_none());
        assert_eq!(
            right_el.style().inset.right,
            Some(Length::Definite(DefiniteLength::Absolute(
                AbsoluteLength::Pixels(px(6.0))
            )))
        );

        // Relative / rems insets are never clobbered — at rest or mid-motion
        let mut rel_rest = apply_offset(div().absolute().left(relative(0.5)).top(rems(2.0)), 0.0, 0.0);
        assert_eq!(rel_rest.style().inset.left, Some(relative(0.5).into()));
        assert_eq!(rel_rest.style().inset.top, Some(rems(2.0).into()));

        let mut rel_moved =
            apply_offset(div().absolute().left(relative(0.5)).top(rems(2.0)), 12.0, -8.0);
        assert_eq!(rel_moved.style().inset.left, Some(relative(0.5).into()));
        assert_eq!(rel_moved.style().inset.top, Some(rems(2.0).into()));
    }

    #[test]
    fn phase_sequence_repeat_forever_cycles_all_phases_and_handles_instants() {
        let t0 = Instant::now();

        // 2-phase loop: 0 -> 1 -> 0 -> 1 continuously
        let mut two = PhaseSequence::new([0.0_f32, 1.0], Motion::linear(ms(100))).repeat_forever(true);
        two.start();
        let _ = two.sample_at(t0, false);
        assert!((two.sample_at(t0 + ms(100), false) - 1.0).abs() < 1e-2);
        assert!(two.is_animating());
        assert!((two.sample_at(t0 + ms(150), false) - 0.5).abs() < 1e-2);
        assert!((two.sample_at(t0 + ms(200), false) - 0.0).abs() < 1e-2);
        assert!(two.is_animating(), "2-phase repeat_forever must not deadlock at 0");
        assert!((two.sample_at(t0 + ms(250), false) - 0.5).abs() < 1e-2);

        // 3-phase loop (last != first): 0 -> 50 -> 100 -> 0 -> 50 (never skips 50!)
        let mut three =
            PhaseSequence::new([0.0_f32, 50.0, 100.0], Motion::linear(ms(100))).repeat_forever(true);
        three.start();
        let _ = three.sample_at(t0, false);
        let _ = three.sample_at(t0 + ms(100), false); // at 50
        let _ = three.sample_at(t0 + ms(200), false); // at 100
        let _ = three.sample_at(t0 + ms(300), false); // back at 0
        let mid_cycle2 = three.sample_at(t0 + ms(350), false); // 0 -> 50 halfway = 25
        assert!((mid_cycle2 - 25.0).abs() < 1e-2, "mid_cycle2={mid_cycle2}");

        // Duplicate consecutive phases + instant phase never stall
        let mut with_dups = PhaseSequence::with_phase_motions([
            (0.0_f32, Motion::instant()),
            (50.0, Motion::instant()),
            (50.0, Motion::linear(ms(100))),
            (100.0, Motion::linear(ms(100))),
        ]);
        with_dups.start();
        assert!(with_dups.is_animating());
        let _ = with_dups.sample_at(t0, false);
        assert!((with_dups.sample_at(t0 + ms(50), false) - 75.0).abs() < 1e-2);
        assert!((with_dups.sample_at(t0 + ms(100), false) - 100.0).abs() < 1e-2);
        assert!(with_dups.take_completed());

        // Trailing instant phase returns updated final value on the completion frame
        let mut trailing_instant = PhaseSequence::with_phase_motions([
            (0.0_f32, Motion::instant()),
            (50.0, Motion::linear(ms(100))),
            (100.0, Motion::instant()),
        ]);
        trailing_instant.start();
        let _ = trailing_instant.sample_at(t0, false);
        let done_val = trailing_instant.sample_at(t0 + ms(100), false);
        assert_eq!(done_val, 100.0);
        assert!(!trailing_instant.is_animating());
        assert!(trailing_instant.take_completed());
    }

    #[test]
    fn phase_sequence_with_reduce_motion_snaps_to_final_phase() {
        let mut seq = PhaseSequence::new([0.0_f32, 50.0, 100.0], Motion::linear(ms(100)));
        seq.start();
        let val = seq.sample_at(Instant::now(), true);
        assert_eq!(val, 100.0);
        assert!(!seq.is_animating());
        assert!(seq.take_completed());
    }

    #[test]
    fn keyframe_timeline_preserves_precision_over_30_days_and_sample_normalized_one() {
        let looping = KeyframeTimeline::new(0.0_f32)
            .then(100.0, ms(1000), Curve::Linear)
            .repeat(true);
        // 30 days + 250ms => exact 25.0 (no f32 uptime drift!)
        let thirty_days = Duration::from_secs(30 * 86_400) + ms(250);
        let v = looping.sample(thirty_days);
        assert!((v - 25.0).abs() < 1e-2, "30-day looped value drifted: {v}");

        // sample_normalized(1.0) returns end_value() even on repeating timelines
        assert_eq!(looping.sample_normalized(1.0), 100.0);
        assert_eq!(looping.sample_normalized(0.0), 0.0);

        // Unsorted + non-0/non-1 stops sort stably and preserve total duration
        let stops = [
            (0.75, 100.0_f32, Curve::Linear),
            (0.25, 0.0_f32, Curve::Linear),
        ];
        let tl = KeyframeTimeline::from_normalized(ms(400), &stops).unwrap();
        assert_eq!(tl.total_duration(), ms(400));
        assert_eq!(tl.sample(ms(50)), 0.0); // leading hold
        assert!((tl.sample(ms(200)) - 50.0).abs() < 1e-2);
        assert_eq!(tl.sample(ms(350)), 100.0); // trailing hold

        // Segment cap invariant: sum of segments never exceeds MAX_ANIM_DURATION
        let capped = KeyframeTimeline::new(0.0_f32)
            .then(50.0, Duration::from_secs(3000), Curve::Linear)
            .then(100.0, Duration::from_secs(3000), Curve::Linear);
        assert_eq!(capped.total_duration(), MAX_ANIM_DURATION);
        let mid_second = capped.sample(Duration::from_secs(3300));
        assert!((mid_second - 75.0).abs() < 1e-1, "mid_second={mid_second}");
    }

    #[test]
    fn transition_exponential_combine_stays_flat_and_stack_safe() {
        let mut t = Transition::opacity().combined(Transition::offset(4.0, 2.0));
        for _ in 0..24 {
            t = t.clone().combined(t);
        }
        assert!(t.insertion.len() <= MAX_TRANSITION_EFFECTS);
        assert!(t.removal.len() <= MAX_TRANSITION_EFFECTS);
        let _ = t.apply(div(), 0.5, true);
    }

    #[test]
    fn transition_opacity_from_starts_at_floor_and_reaches_full_opacity() {
        let tx = Transition::opacity_from(0.55);
        let mut at_start = tx.apply(div(), 0.0, true);
        let mut at_mid = tx.apply(div(), 0.5, true);
        let mut at_end = tx.apply(div(), 1.0, true);
        assert!((at_start.style().opacity.unwrap() - 0.55).abs() < 1e-4);
        assert!((at_mid.style().opacity.unwrap() - 0.775).abs() < 1e-4);
        assert!((at_end.style().opacity.unwrap() - 1.0).abs() < 1e-4);

        // NaN, negative, and > 1.0 floors clamp cleanly into [0.0, 1.0]
        assert_eq!(
            Transition::opacity_from(f32::NAN).apply(div(), 0.0, true).style().opacity,
            Some(0.0)
        );
        assert_eq!(
            Transition::opacity_from(-0.5).apply(div(), 0.0, true).style().opacity,
            Some(0.0)
        );
        assert_eq!(
            Transition::opacity_from(1.8).apply(div(), 0.0, true).style().opacity,
            Some(1.0)
        );
        // Spring overshoot/undershoot and infinities clamp cleanly into [min_alpha, 1.0]
        assert!((tx.apply(div(), -0.2, true).style().opacity.unwrap() - 0.55).abs() < 1e-4);
        assert!((tx.apply(div(), 1.2, true).style().opacity.unwrap() - 1.0).abs() < 1e-4);
        assert_eq!(
            Transition::opacity_from(f32::INFINITY).apply(div(), 0.0, true).style().opacity,
            Some(0.0)
        );
        assert_eq!(
            Transition::opacity_from(f32::NEG_INFINITY).apply(div(), 0.0, true).style().opacity,
            Some(0.0)
        );
        // Existing Transition::opacity() remains 0.0 -> 1.0
        assert_eq!(
            Transition::opacity().apply(div(), 0.0, true).style().opacity,
            Some(0.0)
        );
    }
}

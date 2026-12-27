// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Ownership-clean stateful animation values (`Animated<T>`) and SwiftUI-style
//! `with_animation(motion, |anim| { ... })` transaction scopes.

use std::marker::PhantomData;
use std::time::{Duration, Instant};

use gpui::SpringState;

use super::animatable::{Animatable, MAX_ANIM_CHANNELS};
use super::curve::{MAX_ANIM_DURATION, Motion, MotionKind, RepeatMode, sanitize_finite};

const TARGET_EQ_EPSILON: f64 = 1e-6;
const TIMING_COMPLETE_EPSILON: f64 = 1e-9;
const DEFAULT_SPRING_REL_EPSILON: f64 = 1e-3;
const MIN_AUTO_SPRING_EPSILON: f32 = 1e-4;
const MAX_AUTO_SPRING_EPSILON: f32 = 0.05;
const MAX_SPRING_CYCLE_SECS: f64 = 120.0;

/// Shared multi-channel animation state machine backing both [`Animated<T>`]
/// and GPUI element-state animations.
#[derive(Debug, Clone)]
pub(crate) struct ChannelAnimator {
    channels: usize,
    current: [f64; MAX_ANIM_CHANNELS],
    velocity: [f32; MAX_ANIM_CHANNELS],
    from: [f64; MAX_ANIM_CHANNELS],
    target: [f64; MAX_ANIM_CHANNELS],
    /// Last declaratively requested target (preserved across `finish_at` so
    /// completed even-count autoreversing element tracks never re-trigger).
    synced_target: [f64; MAX_ANIM_CHANNELS],
    motion: Motion,
    last_sample_at: Option<Instant>,
    accumulated_secs: f64,
    wall_elapsed_secs: f64,
    delay_remaining: Duration,
    warmup_remaining: u8,
    completed_cycles: u32,
    reversed: bool,
    active: bool,
    just_completed: bool,
}

impl ChannelAnimator {
    #[inline]
    pub(crate) fn clamped_channels(raw: usize) -> usize {
        raw.clamp(1, MAX_ANIM_CHANNELS)
    }

    pub(crate) fn new(channels: usize, initial: [f32; MAX_ANIM_CHANNELS]) -> Self {
        let channels = Self::clamped_channels(channels);
        let initial = sanitize_channels_f64(channels, initial, [0.0; MAX_ANIM_CHANNELS]);
        Self {
            channels,
            current: initial,
            velocity: [0.0; MAX_ANIM_CHANNELS],
            from: initial,
            target: initial,
            synced_target: initial,
            motion: Motion::snappy(),
            last_sample_at: None,
            accumulated_secs: 0.0,
            wall_elapsed_secs: 0.0,
            delay_remaining: Duration::ZERO,
            warmup_remaining: 0,
            completed_cycles: 0,
            reversed: false,
            active: false,
            just_completed: false,
        }
    }

    #[inline]
    pub(crate) fn channels(&self) -> usize {
        self.channels
    }

    #[inline]
    pub(crate) fn current_channels(&self) -> [f32; MAX_ANIM_CHANNELS] {
        f64_to_f32_channels(self.channels, &self.current)
    }

    #[inline]
    pub(crate) fn target_channels(&self) -> [f32; MAX_ANIM_CHANNELS] {
        f64_to_f32_channels(self.channels, &self.target)
    }

    #[inline]
    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    #[inline]
    pub(crate) fn take_completed(&mut self) -> bool {
        let done = self.just_completed;
        self.just_completed = false;
        done
    }

    pub(crate) fn snap_to(&mut self, value: [f32; MAX_ANIM_CHANNELS]) {
        let clean = sanitize_channels_f64(self.channels, value, self.current);
        self.current = clean;
        self.from = clean;
        self.target = clean;
        self.synced_target = clean;
        self.velocity = [0.0; MAX_ANIM_CHANNELS];
        self.last_sample_at = None;
        self.accumulated_secs = 0.0;
        self.wall_elapsed_secs = 0.0;
        self.delay_remaining = Duration::ZERO;
        self.warmup_remaining = 0;
        self.completed_cycles = 0;
        self.reversed = false;
        self.active = false;
        self.just_completed = false;
    }

    /// Declarative per-render synchronization for GPUI element tracks.
    ///
    /// Strictly idempotent when `(target, motion)` has not changed — including
    /// after completion of even-count autoreversing `repeat_count` animations —
    /// and advances any in-flight motion to `now` *before* retargeting.
    pub(crate) fn sync_target_at(
        &mut self,
        now: Instant,
        target: [f32; MAX_ANIM_CHANNELS],
        motion: Motion,
        reduce_motion: bool,
    ) {
        let clean_target = sanitize_channels_f64(self.channels, target, self.current);
        let target_changed = self.differs_from(&self.synced_target, &clean_target);
        if !target_changed && (!self.active || self.motion == motion) {
            return;
        }
        if self.active {
            let _ = self.sample_at(now, reduce_motion);
        }
        self.synced_target = clean_target;
        self.start_transition(clean_target, motion);
    }

    /// Imperative retargeting for view-owned [`Animated<T>`] values.
    pub(crate) fn animate_to(&mut self, target: [f32; MAX_ANIM_CHANNELS], motion: Motion) {
        let clean_target = sanitize_channels_f64(self.channels, target, self.current);
        let target_changed = self.differs_from(&self.target, &clean_target);
        if !target_changed
            && motion.repeat_mode() == RepeatMode::Once
            && (!self.active || self.motion == motion)
        {
            return;
        }
        self.synced_target = clean_target;
        self.start_transition(clean_target, motion);
    }

    fn start_transition(&mut self, clean_target: [f64; MAX_ANIM_CHANNELS], motion: Motion) {
        if matches!(motion.kind(), MotionKind::Instant)
            || matches!(motion.repeat_mode(), RepeatMode::Count { count: 0, .. })
        {
            let changed = self.differs_from(&self.current, &clean_target);
            self.current = clean_target;
            self.from = clean_target;
            self.target = clean_target;
            self.velocity = [0.0; MAX_ANIM_CHANNELS];
            self.last_sample_at = None;
            self.accumulated_secs = 0.0;
            self.wall_elapsed_secs = 0.0;
            self.delay_remaining = Duration::ZERO;
            self.warmup_remaining = 0;
            self.completed_cycles = 0;
            self.reversed = false;
            self.active = false;
            self.just_completed = changed;
            return;
        }

        let preserve_spring_momentum = self.active
            && matches!(self.motion.kind(), MotionKind::Spring(_))
            && matches!(motion.kind(), MotionKind::Spring(_))
            && motion.delay_duration().is_zero()
            && motion.warmup_frame_count() == 0;

        self.from = self.current;
        self.target = clean_target;
        self.motion = motion;
        self.accumulated_secs = 0.0;
        self.wall_elapsed_secs = 0.0;
        self.delay_remaining = motion.delay_duration();
        self.warmup_remaining = motion.warmup_frame_count();
        self.completed_cycles = 0;
        self.reversed = false;
        self.just_completed = false;

        if !preserve_spring_momentum {
            self.velocity = [0.0; MAX_ANIM_CHANNELS];
            self.last_sample_at = None;
        }

        // Never spin no-op repeat frames when displacement and velocity are both zero.
        let needs_motion =
            self.differs_from(&self.current, &self.target) || preserve_spring_momentum;
        self.active = needs_motion;
    }

    pub(crate) fn animate_from_to(
        &mut self,
        from: [f32; MAX_ANIM_CHANNELS],
        target: [f32; MAX_ANIM_CHANNELS],
        motion: Motion,
    ) {
        self.snap_to(from);
        let clean_target = sanitize_channels_f64(self.channels, target, self.current);
        self.synced_target = clean_target;
        self.start_transition(clean_target, motion);
    }

    pub(crate) fn sample_at(
        &mut self,
        now: Instant,
        reduce_motion: bool,
    ) -> [f32; MAX_ANIM_CHANNELS] {
        if !self.active {
            return self.current_channels();
        }

        if reduce_motion
            || matches!(self.motion.kind(), MotionKind::Instant)
            || matches!(
                self.motion.repeat_mode(),
                RepeatMode::Count { count: 0, .. }
            )
        {
            let endpoint = self.settled_endpoint();
            self.finish_at(endpoint);
            return self.current_channels();
        }

        let raw_dt = match self.last_sample_at {
            None => {
                // First render stamps t0 lazily at start pose; warmup_remaining is
                // consumed on subsequent post-mount intervals so warmup_frames(1)
                // actually absorbs a Frame 1 -> Frame 2 GPU upload stall.
                self.last_sample_at = Some(now);
                return self.current_channels();
            }
            Some(prev) => {
                self.last_sample_at = Some(now);
                if self.warmup_remaining > 0 {
                    self.warmup_remaining -= 1;
                    return self.current_channels();
                }
                now.saturating_duration_since(prev)
            }
        };

        let mut dt_dur = raw_dt.min(MAX_ANIM_DURATION);
        if let Some(cap) = self.motion.max_step_duration() {
            dt_dur = dt_dur.min(cap);
        }

        if !self.delay_remaining.is_zero() {
            if dt_dur <= self.delay_remaining {
                self.delay_remaining = self.delay_remaining.saturating_sub(dt_dur);
                return self.current_channels();
            }
            dt_dur = dt_dur.saturating_sub(self.delay_remaining);
            self.delay_remaining = Duration::ZERO;
        }

        let wall_dt = dt_dur.as_secs_f64();
        let scaled_dt = wall_dt * (self.motion.speed_factor() as f64);
        match self.motion.kind() {
            MotionKind::Instant => {
                self.finish_at(self.target);
            }
            MotionKind::Timing { curve, duration } => {
                self.step_timing(curve, duration.as_secs_f64(), scaled_dt);
            }
            MotionKind::Spring(spring) => {
                self.step_spring(spring.to_gpui_config(), scaled_dt, wall_dt);
            }
        }
        self.current_channels()
    }

    fn step_timing(&mut self, curve: super::curve::Curve, duration_secs: f64, scaled_dt: f64) {
        if !duration_secs.is_finite() || duration_secs <= 0.0 {
            let endpoint = self.settled_endpoint();
            self.finish_at(endpoint);
            return;
        }

        self.accumulated_secs += scaled_dt;

        match self.motion.repeat_mode() {
            RepeatMode::Once => {
                let u = self.accumulated_secs / duration_secs;
                if u + TIMING_COMPLETE_EPSILON >= 1.0 {
                    self.finish_at(self.target);
                } else {
                    let eased = curve.sample(u as f32);
                    self.interpolate_from_to(eased);
                }
            }
            RepeatMode::Count {
                count,
                autoreverses,
            } => {
                let total_cycles = self.accumulated_secs / duration_secs;
                if total_cycles + TIMING_COMPLETE_EPSILON >= count as f64 {
                    let endpoint = self.settled_endpoint();
                    self.finish_at(endpoint);
                } else {
                    let u = cycle_phase(total_cycles, autoreverses);
                    self.interpolate_from_to(curve.sample(u));
                }
            }
            RepeatMode::Forever { autoreverses } => {
                let period = if autoreverses {
                    2.0 * duration_secs
                } else {
                    duration_secs
                };
                if period > 0.0 {
                    self.accumulated_secs = self.accumulated_secs.rem_euclid(period);
                }
                let u = cycle_phase(self.accumulated_secs / duration_secs, autoreverses);
                self.interpolate_from_to(curve.sample(u));
            }
        }
    }

    fn step_spring(&mut self, config: gpui::SpringConfig, scaled_dt: f64, wall_dt: f64) {
        let goal = if self.reversed {
            self.from
        } else {
            self.target
        };
        self.accumulated_secs += scaled_dt;
        self.wall_elapsed_secs += wall_dt;
        let base_eps = self.effective_spring_epsilon();
        let dt_f32 = (scaled_dt as f32).clamp(0.0, MAX_SPRING_CYCLE_SECS as f32);
        let force_ceiling = self.accumulated_secs >= MAX_SPRING_CYCLE_SECS
            || self.wall_elapsed_secs >= MAX_SPRING_CYCLE_SECS;

        let mut all_settled = true;

        for i in 0..self.channels {
            let disp_f64 = self.current[i] - goal[i];
            let chan_eps = base_eps.max((goal[i].abs() * 4.0 * f32::EPSILON as f64) as f32);
            let disp_f32 = disp_f64.clamp(-(f32::MAX as f64), f32::MAX as f64) as f32;

            // Step analytical spring in displacement space around 0.0 so large
            // target coordinates (e.g. 2048px+) never quantize tiny deltas.
            let next = config.step(
                SpringState {
                    position: disp_f32,
                    velocity: self.velocity[i],
                },
                0.0,
                dt_f32,
            );
            let next_disp = sanitize_finite(next.position, 0.0);
            let next_vel = sanitize_finite(next.velocity, 0.0);

            self.current[i] =
                (goal[i] + next_disp as f64).clamp(-(f32::MAX as f64), f32::MAX as f64);
            self.velocity[i] = next_vel;

            let state = SpringState {
                position: next_disp,
                velocity: next_vel,
            };
            if !config.is_settled(state, 0.0, chan_eps) {
                all_settled = false;
            }
        }

        // Provable finite-time termination via bounded (omega, zeta), displacement-
        // space ULP epsilon, and both scaled + wall-clock cycle ceilings.
        if all_settled || force_ceiling {
            self.current = goal;
            self.velocity = [0.0; MAX_ANIM_CHANNELS];
            self.accumulated_secs = 0.0;
            self.wall_elapsed_secs = 0.0;
            match self.motion.repeat_mode() {
                RepeatMode::Once => {
                    self.finish_at(goal);
                }
                RepeatMode::Count {
                    count,
                    autoreverses,
                } => {
                    self.completed_cycles = self.completed_cycles.saturating_add(1);
                    if self.completed_cycles >= count {
                        self.finish_at(goal);
                    } else if autoreverses {
                        self.reversed = !self.reversed;
                    } else {
                        self.current = self.from;
                    }
                }
                RepeatMode::Forever { autoreverses } => {
                    if autoreverses {
                        self.reversed = !self.reversed;
                    } else {
                        self.current = self.from;
                    }
                }
            }
        }
    }

    fn effective_spring_epsilon(&self) -> f32 {
        if let Some(eps) = self.motion.settle_epsilon() {
            return eps;
        }
        let mut max_span = 0.0_f64;
        for i in 0..self.channels {
            let span = (self.target[i] - self.from[i]).abs();
            if span.is_finite() && span > max_span {
                max_span = span;
            }
        }
        ((max_span * DEFAULT_SPRING_REL_EPSILON) as f32)
            .clamp(MIN_AUTO_SPRING_EPSILON, MAX_AUTO_SPRING_EPSILON)
    }

    fn settled_endpoint(&self) -> [f64; MAX_ANIM_CHANNELS] {
        match self.motion.repeat_mode() {
            RepeatMode::Forever { .. } => self.from,
            RepeatMode::Count {
                count,
                autoreverses: true,
            } if count > 0 && count.is_multiple_of(2) => self.from,
            _ => self.target,
        }
    }

    fn interpolate_from_to(&mut self, eased: f32) {
        let e = sanitize_finite(eased, 1.0) as f64;
        for i in 0..self.channels {
            let v = (self.from[i] + (self.target[i] - self.from[i]) * e)
                .clamp(-(f32::MAX as f64), f32::MAX as f64);
            self.current[i] = if v.is_finite() { v } else { self.target[i] };
        }
    }

    fn finish_at(&mut self, endpoint: [f64; MAX_ANIM_CHANNELS]) {
        self.current = endpoint;
        self.from = endpoint;
        self.target = endpoint;
        self.velocity = [0.0; MAX_ANIM_CHANNELS];
        self.accumulated_secs = 0.0;
        self.wall_elapsed_secs = 0.0;
        self.active = false;
        self.just_completed = true;
    }

    fn differs_from(&self, a: &[f64; MAX_ANIM_CHANNELS], b: &[f64; MAX_ANIM_CHANNELS]) -> bool {
        for i in 0..self.channels {
            if (a[i] - b[i]).abs() > TARGET_EQ_EPSILON {
                return true;
            }
        }
        false
    }
}

#[inline]
fn cycle_phase(total_cycles: f64, autoreverses: bool) -> f32 {
    let cycle_idx = total_cycles.floor().max(0.0) as u64;
    let frac = (total_cycles - cycle_idx as f64).clamp(0.0, 1.0);
    let u = if autoreverses && !cycle_idx.is_multiple_of(2) {
        1.0 - frac
    } else {
        frac
    };
    u as f32
}

fn sanitize_channels_f64(
    channels: usize,
    raw: [f32; MAX_ANIM_CHANNELS],
    fallback: [f64; MAX_ANIM_CHANNELS],
) -> [f64; MAX_ANIM_CHANNELS] {
    let mut out = [0.0_f64; MAX_ANIM_CHANNELS];
    for i in 0..channels.min(MAX_ANIM_CHANNELS) {
        let fb = if fallback[i].is_finite() {
            fallback[i]
        } else {
            0.0
        };
        let v = if raw[i].is_finite() {
            raw[i] as f64
        } else {
            fb
        };
        out[i] = if v == 0.0 { 0.0 } else { v };
    }
    out
}

fn f64_to_f32_channels(
    channels: usize,
    src: &[f64; MAX_ANIM_CHANNELS],
) -> [f32; MAX_ANIM_CHANNELS] {
    let mut out = [0.0_f32; MAX_ANIM_CHANNELS];
    for i in 0..channels.min(MAX_ANIM_CHANNELS) {
        let v = src[i].clamp(-(f32::MAX as f64), f32::MAX as f64) as f32;
        out[i] = sanitize_finite(v, 0.0);
    }
    out
}

/// Ownership-clean animated value stored directly in a GPUI view struct.
///
/// Pair with [`with_animation`] in event handlers and [`Animated::sample`] in
/// `render(window, cx)` for SwiftUI `@State` + `withAnimation` ergonomics with
/// zero shared mutable cells (`Arc<Mutex>` / `Rc<RefCell>`).
#[derive(Debug, Clone)]
pub struct Animated<T: Animatable> {
    engine: ChannelAnimator,
    _marker: PhantomData<T>,
}

impl<T: Animatable> Animated<T> {
    /// Creates an animated value initially settled at `initial`.
    pub fn new(initial: T) -> Self {
        let mut channels = [0.0_f32; MAX_ANIM_CHANNELS];
        initial.to_channels(&mut channels);
        Self {
            engine: ChannelAnimator::new(T::CHANNELS, channels),
            _marker: PhantomData,
        }
    }

    /// Returns the last sampled value without advancing time.
    #[inline]
    pub fn value(&self) -> T {
        T::from_channels(&self.engine.current_channels())
    }

    /// Returns the currently targeted end value.
    #[inline]
    pub fn target(&self) -> T {
        T::from_channels(&self.engine.target_channels())
    }

    /// Returns `true` while frames are still needed to reach the target.
    #[inline]
    pub fn is_animating(&self) -> bool {
        self.engine.is_active()
    }

    /// Returns `true` when the animation has settled and requires zero CPU.
    #[inline]
    pub fn is_settled(&self) -> bool {
        !self.engine.is_active()
    }

    /// Returns `true` exactly once after an animation finishes.
    #[inline]
    pub fn take_completed(&mut self) -> bool {
        self.engine.take_completed()
    }

    /// Immediately jumps to `value`, cancelling any active animation and zeroing velocity.
    pub fn snap_to(&mut self, value: T) {
        let mut channels = [0.0_f32; MAX_ANIM_CHANNELS];
        value.to_channels(&mut channels);
        self.engine.snap_to(channels);
    }

    /// Smoothly animates toward `target` with `motion`.
    ///
    /// Spring motions preserve in-flight velocity when retargeted mid-animation;
    /// curve motions begin smoothly from the current value with zero jump.
    pub fn animate_to(&mut self, target: T, motion: Motion) {
        let mut channels = [0.0_f32; MAX_ANIM_CHANNELS];
        target.to_channels(&mut channels);
        self.engine.animate_to(channels, motion);
    }

    /// Starts a fresh animation from `from` to `target`, resetting any prior velocity.
    pub fn animate_from_to(&mut self, from: T, target: T, motion: Motion) {
        let mut from_ch = [0.0_f32; MAX_ANIM_CHANNELS];
        let mut target_ch = [0.0_f32; MAX_ANIM_CHANNELS];
        from.to_channels(&mut from_ch);
        target.to_channels(&mut target_ch);
        self.engine.animate_from_to(from_ch, target_ch, motion);
    }

    /// Advances the animation to `now` using an explicit clock (ideal for tests).
    pub fn sample_at(&mut self, now: Instant, reduce_motion: bool) -> T {
        let channels = self.engine.sample_at(now, reduce_motion);
        T::from_channels(&channels)
    }

    /// Advances using GPUI's executor clock, honors `cx.reduce_motion()`, and
    /// schedules `window.request_animation_frame()` while active.
    pub fn sample(&mut self, window: &gpui::Window, cx: &gpui::App) -> T {
        let now = cx.background_executor().now();
        let value = self.sample_at(now, cx.reduce_motion());
        if self.engine.is_active() {
            window.request_animation_frame();
        }
        value
    }
}

impl<T: Animatable + Default> Default for Animated<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

/// Transaction handle passed to [`with_animation`] closures.
#[derive(Debug, Clone, Copy)]
pub struct AnimationTx {
    motion: Motion,
}

impl AnimationTx {
    /// Returns the default [`Motion`] of this transaction.
    #[inline]
    pub const fn motion(&self) -> Motion {
        self.motion
    }

    /// Animates `animated` to `target` using this transaction's [`Motion`].
    #[inline]
    pub fn set<T: Animatable>(&self, animated: &mut Animated<T>, target: T) {
        animated.animate_to(target, self.motion);
    }

    /// Animates `animated` from `from` to `target` using this transaction's [`Motion`].
    #[inline]
    pub fn set_from<T: Animatable>(&self, animated: &mut Animated<T>, from: T, target: T) {
        animated.animate_from_to(from, target, self.motion);
    }

    /// Animates `animated` to `target` using a custom override [`Motion`].
    #[inline]
    pub fn set_with<T: Animatable>(&self, animated: &mut Animated<T>, target: T, motion: Motion) {
        animated.animate_to(target, motion);
    }

    /// Snaps `animated` immediately to `target` without animating.
    #[inline]
    pub fn snap<T: Animatable>(&self, animated: &mut Animated<T>, target: T) {
        animated.snap_to(target);
    }
}

/// SwiftUI-style `withAnimation(...) { ... }` scope applying a shared [`Motion`]
/// to one or more [`Animated<T>`] view fields.
///
/// ```
/// use renku_kit::animation::{Animated, Motion, with_animation};
///
/// let mut x = Animated::new(-24.0_f32);
/// let mut alpha = Animated::new(0.0_f32);
/// with_animation(Motion::snappy(), |anim| {
///     anim.set(&mut x, 0.0);
///     anim.set(&mut alpha, 1.0);
/// });
/// assert!(x.is_animating() && alpha.is_animating());
/// ```
#[inline]
pub fn with_animation<R>(motion: Motion, f: impl FnOnce(&AnimationTx) -> R) -> R {
    let tx = AnimationTx { motion };
    f(&tx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::curve::{Spring, ms, secs};

    #[test]
    fn spring_repeat_count_autoreverses_and_settles_and_allows_subsequent_retarget() {
        let mut anim = Animated::new(0.0_f32);
        let t0 = Instant::now();
        anim.animate_to(10.0, Motion::spring(ms(80), 0.0).repeat_count(2, true));
        let _ = anim.sample_at(t0, false);

        let mut now = t0;
        let mut saw_peak = false;
        for _ in 0..200 {
            now += ms(16);
            let v = anim.sample_at(now, false);
            if v > 9.0 {
                saw_peak = true;
            }
            if anim.is_settled() {
                break;
            }
        }
        assert!(saw_peak, "should reach peak before reversing");
        assert!(anim.is_settled(), "2-cycle spring must settle");
        assert!((anim.value() - 0.0).abs() < 1e-2);
        assert!((anim.target() - 0.0).abs() < 1e-2);
        assert!(anim.take_completed());

        // Subsequent animate_to(10.0) must NOT be swallowed as a no-op!
        anim.animate_to(10.0, Motion::snappy());
        assert!(anim.is_animating());
    }

    #[test]
    fn repeating_forever_curve_wraps_without_precision_drift() {
        let mut anim = Animated::new(0.0_f32);
        let t0 = Instant::now();
        anim.animate_to(100.0, Motion::linear(ms(100)).repeat_forever(false));
        let _ = anim.sample_at(t0, false);
        let v = anim.sample_at(t0 + secs(10.0) + ms(25), false);
        assert!(anim.is_animating());
        assert!((v - 25.0).abs() < 1e-1, "v={v}");
    }

    #[test]
    fn springs_settle_at_large_coordinates_and_extreme_physics_configs() {
        let cases: &[(f32, f32, Motion)] = &[
            (2048.0, 2048.05, Motion::gentle()),
            (0.0, 1_048_576.0, Motion::snappy()),
            (0.0, 1e8, Motion::smooth()),
            (0.0, 100.0, Motion::spring_with(Spring::physics(0.1, 1e5, 0.01))),
            (0.0, 100.0, Motion::spring_with(Spring::physics(1e6, 0.05, 1e3))),
            (0.0, 100.0, Motion::spring(secs(60.0), 0.99).speed(0.01)),
            (0.0, 100.0, Motion::spring(secs(60.0), -0.99).speed(0.01)),
        ];

        for &(start, end, motion) in cases {
            let mut anim = Animated::new(start);
            let t0 = Instant::now();
            anim.animate_to(end, motion);
            let _ = anim.sample_at(t0, false);

            let mut now = t0;
            // Advance at 60 FPS up to 10 minutes simulated (extreme slow spring ceiling)
            for step in 0..8000 {
                let dt = if step < 600 { ms(16) } else { secs(2.0) };
                now += dt;
                let v = anim.sample_at(now, false);
                assert!(v.is_finite());
                if anim.is_settled() {
                    break;
                }
            }
            assert!(
                anim.is_settled(),
                "spring ({start} -> {end}, {motion:?}) failed to settle (val={})",
                anim.value()
            );
            assert!((anim.value() - end).abs() <= end.abs() * 1e-4 + 1e-2);
        }
    }

    #[test]
    fn warmup_frames_one_absorbs_frame_one_to_two_stall() {
        let mut anim = Animated::new(0.0_f32);
        let t0 = Instant::now();
        anim.animate_to(100.0, Motion::linear(ms(200)).warmup_frames(1));
        assert_eq!(anim.sample_at(t0, false), 0.0); // Frame 1 (mount)
        assert_eq!(anim.sample_at(t0 + ms(250), false), 0.0); // Frame 2 stall absorbed!
        let v = anim.sample_at(t0 + ms(350), false); // 100ms past warmup => 50%
        assert!((v - 50.0).abs() < 1e-2, "v={v}");
    }

    #[test]
    fn zero_delta_repeat_forever_does_not_spin_raf() {
        let mut anim = Animated::new(1.0_f32);
        anim.animate_to(1.0, Motion::linear(ms(200)).repeat_forever(true));
        assert!(anim.is_settled());
    }

    #[test]
    fn spring_does_not_teleport_on_nanosecond_render_interval_mid_flight() {
        let mut anim = Animated::new(0.0_f32);
        let t0 = Instant::now();
        anim.animate_to(300.0, Motion::snappy());
        let _ = anim.sample_at(t0, false);

        let mid_t = t0 + ms(40);
        let mid_v = anim.sample_at(mid_t, false);
        assert!(mid_v > 5.0 && mid_v < 290.0, "mid_v={mid_v}");
        assert!(anim.is_animating());

        // Sub-microsecond back-to-back render must NOT prematurely snap to 300.0
        let v_ns = anim.sample_at(mid_t + Duration::from_nanos(2), false);
        assert!(anim.is_animating(), "2ns render interval must not kill in-flight spring");
        assert!((v_ns - mid_v).abs() < 1.0, "v_ns={v_ns}, mid_v={mid_v}");

        let v_us = anim.sample_at(mid_t + Duration::from_micros(1), false);
        assert!(anim.is_animating(), "1us render interval must not kill in-flight spring");
        assert!((v_us - mid_v).abs() < 1.0, "v_us={v_us}, mid_v={mid_v}");
    }
}

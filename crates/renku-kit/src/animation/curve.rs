// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Timing curves, SwiftUI-inspired perceptual springs, and [`Motion`] specifications.

use std::f32::consts::TAU;
use std::time::Duration;

/// Upper bound on any animation duration or delay to prevent numeric overflow.
pub const MAX_ANIM_DURATION_SECS: f32 = 3600.0;
pub(crate) const MAX_ANIM_DURATION: Duration = Duration::from_secs(3600);
const MIN_MAX_STEP: Duration = Duration::from_millis(1);
const MAX_SPRING_DURATION: Duration = Duration::from_secs(60);
const MIN_SPRING_DURATION_SECS: f32 = 0.01;
const MAX_SPRING_DURATION_SECS: f32 = 60.0;
const MIN_SPRING_OMEGA: f32 = TAU / MAX_SPRING_DURATION_SECS;
const MAX_SPRING_OMEGA: f32 = TAU / MIN_SPRING_DURATION_SECS;
const MIN_DAMPING_FRACTION: f32 = 0.05;
const MAX_DAMPING_FRACTION: f32 = 10.0;
const MIN_BOUNCE: f32 = -0.95;
const MAX_BOUNCE: f32 = 0.95;
const MIN_SPEED_FACTOR: f32 = 0.01;
const MAX_SPEED_FACTOR: f32 = 100.0;
const MIN_EPSILON: f32 = 1e-6;
const MAX_EPSILON: f32 = 100.0;
const MAX_BEZIER_Y: f32 = 10.0;

/// Concise duration helper in milliseconds (e.g. `ms(220)`).
#[inline]
pub const fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

/// Concise duration helper in fractional seconds (e.g. `secs(0.35)`).
///
/// Non-finite or negative values clamp safely to `Duration::ZERO`; huge values
/// clamp to [`MAX_ANIM_DURATION_SECS`].
#[inline]
pub fn secs(seconds: f32) -> Duration {
    if !seconds.is_finite() || seconds <= 0.0 {
        Duration::ZERO
    } else {
        Duration::from_secs_f64((seconds as f64).min(MAX_ANIM_DURATION_SECS as f64))
    }
}

#[inline]
pub(crate) fn sanitize_finite(value: f32, fallback: f32) -> f32 {
    let out = if value.is_finite() {
        value
    } else if fallback.is_finite() {
        fallback
    } else {
        0.0
    };
    if out == 0.0 { 0.0 } else { out }
}

#[inline]
pub(crate) fn sanitize_duration(duration: Duration, max: Duration) -> Duration {
    duration.min(max)
}

/// Timing curve mapping normalized progress `0.0..=1.0` to eased progress.
///
/// Output may overshoot `0.0..=1.0` for curves like [`Curve::EaseOutBack`] or
/// custom [`Curve::CubicBezier`] curves.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Curve {
    Linear,
    /// CoreAnimation / SwiftUI `.easeIn`: `cubic-bezier(0.42, 0.0, 1.0, 1.0)`.
    EaseIn,
    /// CoreAnimation / SwiftUI `.easeOut`: `cubic-bezier(0.0, 0.0, 0.58, 1.0)`.
    EaseOut,
    /// CoreAnimation / SwiftUI `.easeInOut`: `cubic-bezier(0.42, 0.0, 0.58, 1.0)`.
    #[default]
    EaseInOut,
    EaseInQuad,
    EaseOutQuad,
    EaseInOutQuad,
    EaseInCubic,
    EaseOutCubic,
    EaseInOutCubic,
    EaseOutQuint,
    /// Decelerates with a subtle overshoot at the end.
    EaseOutBack,
    /// Arbitrary cubic-bezier `(x1, y1, x2, y2)` timing curve.
    CubicBezier(f32, f32, f32, f32),
}

impl Curve {
    /// Returns a canonical finite representation so `PartialEq` is reflexive.
    #[inline]
    pub fn sanitized(self) -> Self {
        match self {
            Self::CubicBezier(x1, y1, x2, y2) => Self::CubicBezier(
                sanitize_finite(x1, 0.0).clamp(0.0, 1.0),
                sanitize_finite(y1, 0.0).clamp(-MAX_BEZIER_Y, MAX_BEZIER_Y),
                sanitize_finite(x2, 1.0).clamp(0.0, 1.0),
                sanitize_finite(y2, 1.0).clamp(-MAX_BEZIER_Y, MAX_BEZIER_Y),
            ),
            other => other,
        }
    }

    /// Evaluates the curve at normalized time `t` (`0.0..=1.0`).
    ///
    /// Non-finite inputs return `0.0`; inputs outside `0.0..=1.0` are clamped.
    pub fn sample(self, t: f32) -> f32 {
        if !t.is_finite() {
            return 0.0;
        }
        let t = t.clamp(0.0, 1.0);
        if t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        match self {
            Self::Linear => t,
            Self::EaseIn => solve_cubic_bezier(0.42, 0.0, 1.0, 1.0, t),
            Self::EaseOut => solve_cubic_bezier(0.0, 0.0, 0.58, 1.0, t),
            Self::EaseInOut => solve_cubic_bezier(0.42, 0.0, 0.58, 1.0, t),
            Self::EaseInQuad => t * t,
            Self::EaseOutQuad => {
                let inv = 1.0 - t;
                1.0 - inv * inv
            }
            Self::EaseInOutQuad => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    let inv = -2.0 * t + 2.0;
                    1.0 - (inv * inv) * 0.5
                }
            }
            Self::EaseInCubic => t * t * t,
            Self::EaseOutCubic => {
                let inv = 1.0 - t;
                1.0 - inv * inv * inv
            }
            Self::EaseInOutCubic => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    let inv = -2.0 * t + 2.0;
                    1.0 - (inv * inv * inv) * 0.5
                }
            }
            Self::EaseOutQuint => {
                let inv = 1.0 - t;
                let inv2 = inv * inv;
                1.0 - inv2 * inv2 * inv
            }
            Self::EaseOutBack => {
                const C1: f32 = 1.70158;
                const C3: f32 = C1 + 1.0;
                let u = t - 1.0;
                1.0 + C3 * u * u * u + C1 * u * u
            }
            Self::CubicBezier(x1, y1, x2, y2) => solve_cubic_bezier(x1, y1, x2, y2, t),
        }
    }
}

/// Evaluates `cubic-bezier(x1, y1, x2, y2)` at `x = t` using safeguarded
/// Newton-Raphson with guaranteed bisection fallback.
fn solve_cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let x1 = sanitize_finite(x1, 0.0).clamp(0.0, 1.0);
    let x2 = sanitize_finite(x2, 1.0).clamp(0.0, 1.0);
    let y1 = sanitize_finite(y1, 0.0).clamp(-MAX_BEZIER_Y, MAX_BEZIER_Y);
    let y2 = sanitize_finite(y2, 1.0).clamp(-MAX_BEZIER_Y, MAX_BEZIER_Y);

    let ax = 3.0 * x1 - 3.0 * x2 + 1.0;
    let bx = 3.0 * x2 - 6.0 * x1;
    let cx = 3.0 * x1;

    let ay = 3.0 * y1 - 3.0 * y2 + 1.0;
    let by = 3.0 * y2 - 6.0 * y1;
    let cy = 3.0 * y1;

    let sample_x = |u: f32| ((ax * u + bx) * u + cx) * u;
    let sample_dx = |u: f32| (3.0 * ax * u + 2.0 * bx) * u + cx;
    let sample_y = |u: f32| ((ay * u + by) * u + cy) * u;

    let mut lo = 0.0_f32;
    let mut hi = 1.0_f32;
    let mut u = t;

    for _ in 0..8 {
        let err = sample_x(u) - t;
        if err.abs() < 1e-6 {
            return sample_y(u);
        }
        if err < 0.0 {
            lo = lo.max(u);
        } else {
            hi = hi.min(u);
        }
        let d = sample_dx(u);
        if d.abs() < 1e-6 {
            break;
        }
        let next = u - err / d;
        if next <= lo || next >= hi {
            u = 0.5 * (lo + hi);
        } else {
            u = next;
        }
    }

    for _ in 0..20 {
        let mid = 0.5 * (lo + hi);
        let err = sample_x(mid) - t;
        if err.abs() < 1e-6 || (hi - lo) < 1e-6 {
            return sample_y(mid);
        }
        if err < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }

    sample_y(0.5 * (lo + hi))
}

/// Damped harmonic spring using SwiftUI's perceptual `(duration, bounce)` model,
/// directly convertible to [`gpui::SpringConfig`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    stiffness: f32,
    damping: f32,
    mass: f32,
}

impl Spring {
    /// Creates a spring from perceptual settling `duration` and `bounce`
    /// (mirroring SwiftUI `Spring(duration:bounce:)`).
    ///
    /// - `bounce == 0.0`: critically damped (smooth, zero overshoot).
    /// - `bounce > 0.0` (up to `0.95`): underdamped (playful overshoot).
    /// - `bounce < 0.0` (down to `-0.95`): overdamped (heavily damped).
    pub fn new(duration: Duration, bounce: f32) -> Self {
        let d = sanitize_duration(duration, MAX_SPRING_DURATION)
            .as_secs_f32()
            .clamp(MIN_SPRING_DURATION_SECS, MAX_SPRING_DURATION_SECS);
        let b = sanitize_finite(bounce, 0.0).clamp(MIN_BOUNCE, MAX_BOUNCE);
        let omega = TAU / d;
        let zeta = if b >= 0.0 {
            1.0 - b
        } else {
            (1.0 / (1.0 + b)).min(MAX_DAMPING_FRACTION)
        };
        Self {
            stiffness: omega * omega,
            damping: 2.0 * zeta * omega,
            mass: 1.0,
        }
    }

    /// Creates a spring using classic SwiftUI `(response, dampingFraction)`.
    pub fn response_damping(response: Duration, damping_fraction: f32) -> Self {
        let r = sanitize_duration(response, MAX_SPRING_DURATION)
            .as_secs_f32()
            .clamp(MIN_SPRING_DURATION_SECS, MAX_SPRING_DURATION_SECS);
        let zeta =
            sanitize_finite(damping_fraction, 1.0).clamp(MIN_DAMPING_FRACTION, MAX_DAMPING_FRACTION);
        let omega = TAU / r;
        Self {
            stiffness: omega * omega,
            damping: 2.0 * zeta * omega,
            mass: 1.0,
        }
    }

    /// Creates a spring directly from physical `(stiffness, damping, mass)` values.
    ///
    /// Parameters are clamped so the resulting angular frequency and damping ratio
    /// remain finite, strictly positive, and guaranteed to settle in finite time.
    pub fn physics(stiffness: f32, damping: f32, mass: f32) -> Self {
        let mass = sanitize_finite(mass, 1.0).clamp(0.01, 1e3);
        let raw_stiffness = sanitize_finite(stiffness, 300.0).clamp(1e-4, 1e9);
        let omega = (raw_stiffness / mass)
            .sqrt()
            .clamp(MIN_SPRING_OMEGA, MAX_SPRING_OMEGA);
        let clamped_stiffness = omega * omega * mass;
        let critical_damping = 2.0 * (clamped_stiffness * mass).sqrt();
        let min_damping = critical_damping * MIN_DAMPING_FRACTION;
        let max_damping = critical_damping * MAX_DAMPING_FRACTION;
        let clamped_damping =
            sanitize_finite(damping, critical_damping).clamp(min_damping, max_damping);
        Self {
            stiffness: clamped_stiffness,
            damping: clamped_damping,
            mass,
        }
    }

    /// Crisp spring with subtle rebound for menus, popovers, and controls.
    pub fn snappy() -> Self {
        Self::new(ms(280), 0.12)
    }

    /// Critically damped smooth spring with zero overshoot for panels and drawers.
    pub fn smooth() -> Self {
        Self::new(ms(350), 0.0)
    }

    /// Playful spring with noticeable bounce for emphasis, badges, and cards.
    pub fn bouncy() -> Self {
        Self::new(ms(450), 0.30)
    }

    /// Calm, zero-overshoot spring for large layout or workspace transitions.
    pub fn gentle() -> Self {
        Self::new(ms(500), 0.0)
    }

    /// Tight, low-latency spring suited for direct pointer/hover tracking.
    pub fn interactive() -> Self {
        Self::new(ms(160), 0.14)
    }

    #[inline]
    pub fn stiffness(self) -> f32 {
        self.stiffness
    }

    #[inline]
    pub fn damping(self) -> f32 {
        self.damping
    }

    #[inline]
    pub fn mass(self) -> f32 {
        self.mass
    }

    /// Converts into GPUI's native [`gpui::SpringConfig`].
    #[inline]
    pub fn to_gpui_config(self) -> gpui::SpringConfig {
        gpui::SpringConfig::new(self.stiffness, self.damping, self.mass)
    }
}

impl Default for Spring {
    fn default() -> Self {
        Self::snappy()
    }
}

impl From<Spring> for gpui::SpringConfig {
    fn from(spring: Spring) -> Self {
        spring.to_gpui_config()
    }
}

/// Repetition policy for a [`Motion`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepeatMode {
    /// Play a single forward cycle and settle.
    #[default]
    Once,
    /// Play `count` cycles (`0` snaps immediately; `autoreverses` alternates direction).
    Count { count: u32, autoreverses: bool },
    /// Repeat indefinitely until retargeted, cancelled, or reduced-motion is enabled.
    Forever { autoreverses: bool },
}

/// Underlying interpolation strategy of a [`Motion`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MotionKind {
    /// Instant zero-duration snap (SwiftUI `nil` animation).
    Instant,
    /// Duration-based curve interpolation.
    Timing { curve: Curve, duration: Duration },
    /// Velocity-preserving analytical damped spring.
    Spring(Spring),
}

/// Declarative animation specification mirroring SwiftUI's `Animation`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    kind: MotionKind,
    delay: Duration,
    speed: f32,
    repeat: RepeatMode,
    warmup_frames: u8,
    max_step: Option<Duration>,
    epsilon: Option<f32>,
}

impl Motion {
    const fn from_kind(kind: MotionKind) -> Self {
        Self {
            kind,
            delay: Duration::ZERO,
            speed: 1.0,
            repeat: RepeatMode::Once,
            warmup_frames: 0,
            max_step: None,
            epsilon: None,
        }
    }

    /// Instant snap with no intermediate frames (like SwiftUI `withAnimation(nil)`).
    pub const fn instant() -> Self {
        Self::from_kind(MotionKind::Instant)
    }

    /// Duration-based timing curve animation.
    pub fn curve(curve: Curve, duration: Duration) -> Self {
        let d = sanitize_duration(duration, MAX_ANIM_DURATION);
        if d.is_zero() {
            Self::instant()
        } else {
            Self::from_kind(MotionKind::Timing {
                curve: curve.sanitized(),
                duration: d,
            })
        }
    }

    pub fn linear(duration: Duration) -> Self {
        Self::curve(Curve::Linear, duration)
    }

    pub fn ease_in(duration: Duration) -> Self {
        Self::curve(Curve::EaseIn, duration)
    }

    pub fn ease_out(duration: Duration) -> Self {
        Self::curve(Curve::EaseOut, duration)
    }

    pub fn ease_in_out(duration: Duration) -> Self {
        Self::curve(Curve::EaseInOut, duration)
    }

    pub fn ease_out_cubic(duration: Duration) -> Self {
        Self::curve(Curve::EaseOutCubic, duration)
    }

    pub fn ease_out_quint(duration: Duration) -> Self {
        Self::curve(Curve::EaseOutQuint, duration)
    }

    pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, duration: Duration) -> Self {
        Self::curve(Curve::CubicBezier(x1, y1, x2, y2), duration)
    }

    /// SwiftUI perceptual spring: `Motion::spring(secs(0.35), 0.2)`.
    pub fn spring(duration: Duration, bounce: f32) -> Self {
        Self::from_kind(MotionKind::Spring(Spring::new(duration, bounce)))
    }

    pub const fn spring_with(spring: Spring) -> Self {
        Self::from_kind(MotionKind::Spring(spring))
    }

    pub fn snappy() -> Self {
        Self::spring_with(Spring::snappy())
    }

    pub fn smooth() -> Self {
        Self::spring_with(Spring::smooth())
    }

    pub fn bouncy() -> Self {
        Self::spring_with(Spring::bouncy())
    }

    pub fn gentle() -> Self {
        Self::spring_with(Spring::gentle())
    }

    pub fn interactive() -> Self {
        Self::spring_with(Spring::interactive())
    }

    /// Delays the start of the motion by `delay`.
    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = sanitize_duration(delay, MAX_ANIM_DURATION);
        self
    }

    /// Scales playback rate (`2.0` runs twice as fast; `0.5` runs at half speed).
    pub fn speed(mut self, factor: f32) -> Self {
        self.speed = sanitize_finite(factor, 1.0).clamp(MIN_SPEED_FACTOR, MAX_SPEED_FACTOR);
        self
    }

    /// Repeats `count` cycles (`autoreverses = true` alternates forward/reverse).
    pub const fn repeat_count(mut self, count: u32, autoreverses: bool) -> Self {
        self.repeat = RepeatMode::Count {
            count,
            autoreverses,
        };
        self
    }

    /// Repeats indefinitely (`autoreverses = true` ping-pongs smoothly).
    pub const fn repeat_forever(mut self, autoreverses: bool) -> Self {
        self.repeat = RepeatMode::Forever { autoreverses };
        self
    }

    /// Holds the initial pose across `frames` post-mount frame intervals so
    /// Frame-1 GPU uploads or atlas warmups never skip the start of an enter animation.
    pub const fn warmup_frames(mut self, frames: u8) -> Self {
        self.warmup_frames = frames;
        self
    }

    /// Clamps per-frame `dt` so a single compositor or upload hiccup never
    /// teleports the animation across the screen in one frame. Non-zero values
    /// are clamped to at least 1 ms.
    pub fn max_step(mut self, max_step: Duration) -> Self {
        let clamped = sanitize_duration(max_step, MAX_ANIM_DURATION);
        self.max_step = if clamped.is_zero() {
            None
        } else {
            Some(clamped.max(MIN_MAX_STEP))
        };
        self
    }

    /// Overrides the settling tolerance for spring animations. Non-positive or
    /// non-finite values reset back to automatic scale-aware tolerance.
    pub fn epsilon(mut self, epsilon: f32) -> Self {
        self.epsilon = if epsilon.is_finite() && epsilon > 0.0 {
            Some(epsilon.clamp(MIN_EPSILON, MAX_EPSILON))
        } else {
            None
        };
        self
    }

    #[inline]
    pub const fn kind(&self) -> MotionKind {
        self.kind
    }

    #[inline]
    pub const fn delay_duration(&self) -> Duration {
        self.delay
    }

    #[inline]
    pub const fn speed_factor(&self) -> f32 {
        self.speed
    }

    #[inline]
    pub const fn repeat_mode(&self) -> RepeatMode {
        self.repeat
    }

    #[inline]
    pub const fn warmup_frame_count(&self) -> u8 {
        self.warmup_frames
    }

    #[inline]
    pub const fn max_step_duration(&self) -> Option<Duration> {
        self.max_step
    }

    #[inline]
    pub const fn settle_epsilon(&self) -> Option<f32> {
        self.epsilon
    }
}

impl Default for Motion {
    fn default() -> Self {
        Self::snappy()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cubic_bezier_is_monotonic_for_standard_curves() {
        for curve in [Curve::EaseIn, Curve::EaseOut, Curve::EaseInOut] {
            let mut prev = 0.0_f32;
            for i in 0..=100 {
                let y = curve.sample(i as f32 / 100.0);
                assert!(
                    y + 1e-4 >= prev,
                    "{curve:?} dipped at step {i}: {prev} -> {y}"
                );
                prev = y;
            }
        }
    }

    #[test]
    fn zero_duration_timing_degrades_to_instant() {
        assert_eq!(Motion::linear(Duration::ZERO).kind(), MotionKind::Instant);
        assert_eq!(Motion::ease_out(secs(-1.0)).kind(), MotionKind::Instant);
        assert_eq!(Motion::ease_in(secs(f32::NAN)).kind(), MotionKind::Instant);
    }

    #[test]
    fn motion_cubic_bezier_sanitizes_nan_so_equality_is_reflexive() {
        let m = Motion::cubic_bezier(f32::NAN, f32::INFINITY, -5.0, f32::NEG_INFINITY, ms(200));
        assert_eq!(m, m);
    }

    #[test]
    fn spring_physics_clamps_extreme_damping_ratio_to_settling_band() {
        for s in [
            Spring::physics(0.1, 1e5, 0.01),
            Spring::physics(1e6, 0.05, 1e3),
        ] {
            let (omega, zeta) = s.to_gpui_config().canonical();
            assert!((MIN_SPRING_OMEGA - 1e-3..=MAX_SPRING_OMEGA + 1e-3).contains(&omega));
            assert!((MIN_DAMPING_FRACTION - 1e-3..=MAX_DAMPING_FRACTION + 1e-3).contains(&zeta));
        }
    }

    #[test]
    fn max_step_enforces_one_millisecond_floor_for_non_zero_inputs() {
        assert_eq!(Motion::snappy().max_step(Duration::ZERO).max_step_duration(), None);
        assert_eq!(
            Motion::snappy().max_step(Duration::from_nanos(1)).max_step_duration(),
            Some(ms(1))
        );
        assert_eq!(Motion::snappy().max_step(ms(32)).max_step_duration(), Some(ms(32)));
    }
}

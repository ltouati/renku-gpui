// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Stack-allocated [`Animatable`] value trait, [`AnimColor`], [`AnimRect`],
//! and the [`animatable_struct!`] macro.

use super::curve::sanitize_finite;

/// Maximum scalar `f32` channels supported by a single [`Animatable`] value.
pub const MAX_ANIM_CHANNELS: usize = 8;

/// Sanitizes an `f32` channel value for macro-generated [`Animatable`] impls.
#[doc(hidden)]
#[inline]
pub fn sanitize_channel(value: f32) -> f32 {
    sanitize_finite(value, 0.0)
}

/// Value that can be interpolated smoothly across curves and multi-channel springs.
///
/// Channel encoding uses a fixed stack buffer ([`MAX_ANIM_CHANNELS`]) so springs
/// preserve independent per-channel velocity with zero heap allocations.
pub trait Animatable: Copy + PartialEq + 'static {
    /// Number of active scalar channels in `1..=MAX_ANIM_CHANNELS`.
    const CHANNELS: usize;

    /// Encodes `self` into `out[0..Self::CHANNELS]`.
    fn to_channels(&self, out: &mut [f32; MAX_ANIM_CHANNELS]);

    /// Reconstructs `Self` from `channels[0..Self::CHANNELS]`.
    fn from_channels(channels: &[f32; MAX_ANIM_CHANNELS]) -> Self;

    /// Linearly interpolates between `self` (`t = 0.0`) and `other` (`t = 1.0`).
    ///
    /// Extrapolation (`t < 0.0` or `t > 1.0`) is preserved for overshoot curves.
    /// Intermediate math runs in `f64` to prevent overflow on extreme finite values.
    fn lerp(&self, other: &Self, t: f32) -> Self {
        let t64 = sanitize_finite(t, 0.0) as f64;
        let mut a = [0.0_f32; MAX_ANIM_CHANNELS];
        let mut b = [0.0_f32; MAX_ANIM_CHANNELS];
        self.to_channels(&mut a);
        other.to_channels(&mut b);
        let mut out = [0.0_f32; MAX_ANIM_CHANNELS];
        let count = Self::CHANNELS.min(MAX_ANIM_CHANNELS);
        for i in 0..count {
            let a64 = sanitize_finite(a[i], 0.0) as f64;
            let b64 = sanitize_finite(b[i], 0.0) as f64;
            let blended = (a64 + (b64 - a64) * t64).clamp(-(f32::MAX as f64), f32::MAX as f64);
            out[i] = sanitize_finite(blended as f32, b64 as f32);
        }
        Self::from_channels(&out)
    }

    /// Maximum per-channel absolute difference between `self` and `other`.
    fn distance(&self, other: &Self) -> f32 {
        let mut a = [0.0_f32; MAX_ANIM_CHANNELS];
        let mut b = [0.0_f32; MAX_ANIM_CHANNELS];
        self.to_channels(&mut a);
        other.to_channels(&mut b);
        let count = Self::CHANNELS.min(MAX_ANIM_CHANNELS);
        let mut max_diff = 0.0_f64;
        for i in 0..count {
            let a64 = sanitize_finite(a[i], 0.0) as f64;
            let b64 = sanitize_finite(b[i], 0.0) as f64;
            let d = (a64 - b64).abs();
            if d.is_finite() && d > max_diff {
                max_diff = d;
            }
        }
        max_diff.min(f32::MAX as f64) as f32
    }
}

impl Animatable for f32 {
    const CHANNELS: usize = 1;

    #[inline]
    fn to_channels(&self, out: &mut [f32; MAX_ANIM_CHANNELS]) {
        out[0] = sanitize_finite(*self, 0.0);
    }

    #[inline]
    fn from_channels(channels: &[f32; MAX_ANIM_CHANNELS]) -> Self {
        sanitize_finite(channels[0], 0.0)
    }
}

impl Animatable for gpui::Pixels {
    const CHANNELS: usize = 1;

    #[inline]
    fn to_channels(&self, out: &mut [f32; MAX_ANIM_CHANNELS]) {
        out[0] = sanitize_finite(self.as_f32(), 0.0);
    }

    #[inline]
    fn from_channels(channels: &[f32; MAX_ANIM_CHANNELS]) -> Self {
        gpui::px(sanitize_finite(channels[0], 0.0))
    }
}

impl Animatable for gpui::Rems {
    const CHANNELS: usize = 1;

    #[inline]
    fn to_channels(&self, out: &mut [f32; MAX_ANIM_CHANNELS]) {
        out[0] = sanitize_finite(self.0, 0.0);
    }

    #[inline]
    fn from_channels(channels: &[f32; MAX_ANIM_CHANNELS]) -> Self {
        gpui::Rems(sanitize_finite(channels[0], 0.0))
    }
}

impl Animatable for (f32, f32) {
    const CHANNELS: usize = 2;

    #[inline]
    fn to_channels(&self, out: &mut [f32; MAX_ANIM_CHANNELS]) {
        out[0] = sanitize_finite(self.0, 0.0);
        out[1] = sanitize_finite(self.1, 0.0);
    }

    #[inline]
    fn from_channels(channels: &[f32; MAX_ANIM_CHANNELS]) -> Self {
        (
            sanitize_finite(channels[0], 0.0),
            sanitize_finite(channels[1], 0.0),
        )
    }
}

impl Animatable for (gpui::Pixels, gpui::Pixels) {
    const CHANNELS: usize = 2;

    #[inline]
    fn to_channels(&self, out: &mut [f32; MAX_ANIM_CHANNELS]) {
        out[0] = sanitize_finite(self.0.as_f32(), 0.0);
        out[1] = sanitize_finite(self.1.as_f32(), 0.0);
    }

    #[inline]
    fn from_channels(channels: &[f32; MAX_ANIM_CHANNELS]) -> Self {
        (
            gpui::px(sanitize_finite(channels[0], 0.0)),
            gpui::px(sanitize_finite(channels[1], 0.0)),
        )
    }
}

impl Animatable for [f32; 2] {
    const CHANNELS: usize = 2;

    #[inline]
    fn to_channels(&self, out: &mut [f32; MAX_ANIM_CHANNELS]) {
        out[0] = sanitize_finite(self[0], 0.0);
        out[1] = sanitize_finite(self[1], 0.0);
    }

    #[inline]
    fn from_channels(channels: &[f32; MAX_ANIM_CHANNELS]) -> Self {
        [
            sanitize_finite(channels[0], 0.0),
            sanitize_finite(channels[1], 0.0),
        ]
    }
}

impl Animatable for [f32; 3] {
    const CHANNELS: usize = 3;

    #[inline]
    fn to_channels(&self, out: &mut [f32; MAX_ANIM_CHANNELS]) {
        out[0] = sanitize_finite(self[0], 0.0);
        out[1] = sanitize_finite(self[1], 0.0);
        out[2] = sanitize_finite(self[2], 0.0);
    }

    #[inline]
    fn from_channels(channels: &[f32; MAX_ANIM_CHANNELS]) -> Self {
        [
            sanitize_finite(channels[0], 0.0),
            sanitize_finite(channels[1], 0.0),
            sanitize_finite(channels[2], 0.0),
        ]
    }
}

impl Animatable for [f32; 4] {
    const CHANNELS: usize = 4;

    #[inline]
    fn to_channels(&self, out: &mut [f32; MAX_ANIM_CHANNELS]) {
        out[0] = sanitize_finite(self[0], 0.0);
        out[1] = sanitize_finite(self[1], 0.0);
        out[2] = sanitize_finite(self[2], 0.0);
        out[3] = sanitize_finite(self[3], 0.0);
    }

    #[inline]
    fn from_channels(channels: &[f32; MAX_ANIM_CHANNELS]) -> Self {
        [
            sanitize_finite(channels[0], 0.0),
            sanitize_finite(channels[1], 0.0),
            sanitize_finite(channels[2], 0.0),
            sanitize_finite(channels[3], 0.0),
        ]
    }
}

impl Animatable for gpui::Rgba {
    const CHANNELS: usize = 4;

    #[inline]
    fn to_channels(&self, out: &mut [f32; MAX_ANIM_CHANNELS]) {
        out[0] = sanitize_finite(self.r, 0.0).clamp(0.0, 1.0);
        out[1] = sanitize_finite(self.g, 0.0).clamp(0.0, 1.0);
        out[2] = sanitize_finite(self.b, 0.0).clamp(0.0, 1.0);
        out[3] = sanitize_finite(self.a, 1.0).clamp(0.0, 1.0);
    }

    #[inline]
    fn from_channels(channels: &[f32; MAX_ANIM_CHANNELS]) -> Self {
        gpui::Rgba {
            r: sanitize_finite(channels[0], 0.0).clamp(0.0, 1.0),
            g: sanitize_finite(channels[1], 0.0).clamp(0.0, 1.0),
            b: sanitize_finite(channels[2], 0.0).clamp(0.0, 1.0),
            a: sanitize_finite(channels[3], 1.0).clamp(0.0, 1.0),
        }
    }
}

/// Animatable RGBA color bridging RenkuOS `0xRRGGBB` theme colors and GPUI fills.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AnimColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl AnimColor {
    /// Creates an opaque color from a `0xRRGGBB` hex integer (matching `HaikuTheme`).
    #[inline]
    pub fn rgb(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as f32 / 255.0,
            g: ((hex >> 8) & 0xFF) as f32 / 255.0,
            b: (hex & 0xFF) as f32 / 255.0,
            a: 1.0,
        }
    }

    /// Creates a color from a `0xRRGGBBAA` hex integer.
    #[inline]
    pub fn rgba(hex: u32) -> Self {
        Self {
            r: ((hex >> 24) & 0xFF) as f32 / 255.0,
            g: ((hex >> 16) & 0xFF) as f32 / 255.0,
            b: ((hex >> 8) & 0xFF) as f32 / 255.0,
            a: (hex & 0xFF) as f32 / 255.0,
        }
    }

    /// Creates a color from normalized `0.0..=1.0` RGBA components.
    #[inline]
    pub fn from_rgba_f32(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self {
            r: sanitize_finite(r, 0.0).clamp(0.0, 1.0),
            g: sanitize_finite(g, 0.0).clamp(0.0, 1.0),
            b: sanitize_finite(b, 0.0).clamp(0.0, 1.0),
            a: sanitize_finite(a, 1.0).clamp(0.0, 1.0),
        }
    }

    /// Returns a copy with alpha replaced by `alpha` (`0.0..=1.0`).
    #[inline]
    pub fn with_alpha(mut self, alpha: f32) -> Self {
        self.a = sanitize_finite(alpha, 1.0).clamp(0.0, 1.0);
        self
    }

    #[inline]
    pub fn to_rgba(self) -> gpui::Rgba {
        gpui::Rgba {
            r: sanitize_finite(self.r, 0.0).clamp(0.0, 1.0),
            g: sanitize_finite(self.g, 0.0).clamp(0.0, 1.0),
            b: sanitize_finite(self.b, 0.0).clamp(0.0, 1.0),
            a: sanitize_finite(self.a, 1.0).clamp(0.0, 1.0),
        }
    }

    #[inline]
    pub fn to_hsla(self) -> gpui::Hsla {
        self.to_rgba().into()
    }

    /// Encodes the RGB channels as `0xRRGGBB` using nearest-integer rounding.
    #[inline]
    pub fn to_hex_rgb(self) -> u32 {
        let r = (sanitize_finite(self.r, 0.0).clamp(0.0, 1.0) * 255.0).round() as u32;
        let g = (sanitize_finite(self.g, 0.0).clamp(0.0, 1.0) * 255.0).round() as u32;
        let b = (sanitize_finite(self.b, 0.0).clamp(0.0, 1.0) * 255.0).round() as u32;
        (r << 16) | (g << 8) | b
    }

    /// Encodes all four channels as `0xRRGGBBAA` using nearest-integer rounding.
    #[inline]
    pub fn to_hex_rgba(self) -> u32 {
        let r = (sanitize_finite(self.r, 0.0).clamp(0.0, 1.0) * 255.0).round() as u32;
        let g = (sanitize_finite(self.g, 0.0).clamp(0.0, 1.0) * 255.0).round() as u32;
        let b = (sanitize_finite(self.b, 0.0).clamp(0.0, 1.0) * 255.0).round() as u32;
        let a = (sanitize_finite(self.a, 1.0).clamp(0.0, 1.0) * 255.0).round() as u32;
        (r << 24) | (g << 16) | (b << 8) | a
    }
}

impl From<u32> for AnimColor {
    #[inline]
    fn from(hex: u32) -> Self {
        Self::rgb(hex)
    }
}

impl From<gpui::Rgba> for AnimColor {
    #[inline]
    fn from(c: gpui::Rgba) -> Self {
        Self::from_rgba_f32(c.r, c.g, c.b, c.a)
    }
}

impl From<AnimColor> for gpui::Rgba {
    #[inline]
    fn from(c: AnimColor) -> Self {
        c.to_rgba()
    }
}

impl From<AnimColor> for gpui::Hsla {
    #[inline]
    fn from(c: AnimColor) -> Self {
        c.to_hsla()
    }
}

impl Animatable for AnimColor {
    const CHANNELS: usize = 4;

    #[inline]
    fn to_channels(&self, out: &mut [f32; MAX_ANIM_CHANNELS]) {
        out[0] = sanitize_finite(self.r, 0.0).clamp(0.0, 1.0);
        out[1] = sanitize_finite(self.g, 0.0).clamp(0.0, 1.0);
        out[2] = sanitize_finite(self.b, 0.0).clamp(0.0, 1.0);
        out[3] = sanitize_finite(self.a, 1.0).clamp(0.0, 1.0);
    }

    #[inline]
    fn from_channels(channels: &[f32; MAX_ANIM_CHANNELS]) -> Self {
        Self::from_rgba_f32(channels[0], channels[1], channels[2], channels[3])
    }
}

/// Animatable rectangle `(x, y, w, h)` for smooth window/frame morphing.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AnimRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl AnimRect {
    #[inline]
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
}

impl Animatable for AnimRect {
    const CHANNELS: usize = 4;

    #[inline]
    fn to_channels(&self, out: &mut [f32; MAX_ANIM_CHANNELS]) {
        out[0] = sanitize_finite(self.x, 0.0);
        out[1] = sanitize_finite(self.y, 0.0);
        out[2] = sanitize_finite(self.w, 0.0);
        out[3] = sanitize_finite(self.h, 0.0);
    }

    #[inline]
    fn from_channels(channels: &[f32; MAX_ANIM_CHANNELS]) -> Self {
        Self {
            x: sanitize_finite(channels[0], 0.0),
            y: sanitize_finite(channels[1], 0.0),
            w: sanitize_finite(channels[2], 0.0),
            h: sanitize_finite(channels[3], 0.0),
        }
    }
}

/// Declares a struct of `f32` fields (up to [`MAX_ANIM_CHANNELS`]) and
/// automatically derives `Debug`, `Clone`, `Copy`, `PartialEq`, and [`Animatable`].
///
/// ```
/// use renku_kit::animatable_struct;
/// use renku_kit::animation::Animatable;
///
/// animatable_struct! {
///     pub struct ToastPose {
///         pub offset_x: f32,
///         pub opacity: f32,
///     }
/// }
///
/// let a = ToastPose { offset_x: 0.0, opacity: 1.0 };
/// let b = ToastPose { offset_x: -100.0, opacity: 0.0 };
/// let mid = a.lerp(&b, 0.5);
/// assert_eq!(mid.offset_x, -50.0);
/// ```
#[macro_export]
macro_rules! animatable_struct {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $(
                $(#[$field_meta:meta])*
                $fvis:vis $field:ident : f32
            ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq)]
        $vis struct $name {
            $(
                $(#[$field_meta])*
                $fvis $field: f32,
            )+
        }

        impl $crate::animation::Animatable for $name {
            const CHANNELS: usize = {
                let mut count = 0usize;
                $(
                    let _ = stringify!($field);
                    count += 1;
                )+
                assert!(
                    count <= $crate::animation::MAX_ANIM_CHANNELS,
                    "animatable_struct! supports at most MAX_ANIM_CHANNELS (8) f32 fields"
                );
                count
            };

            #[inline]
            fn to_channels(&self, out: &mut [f32; $crate::animation::MAX_ANIM_CHANNELS]) {
                let mut idx = 0usize;
                $(
                    out[idx] = $crate::animation::sanitize_channel(self.$field);
                    idx += 1;
                )+
                let _ = idx;
            }

            #[inline]
            fn from_channels(channels: &[f32; $crate::animation::MAX_ANIM_CHANNELS]) -> Self {
                let mut idx = 0usize;
                $(
                    let $field = $crate::animation::sanitize_channel(channels[idx]);
                    idx += 1;
                )+
                let _ = idx;
                Self { $($field),+ }
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extreme_finite_lerp_and_distance_never_overflow_to_zero_or_nan() {
        let a = -f32::MAX;
        let b = f32::MAX;
        assert_eq!(a.distance(&b), f32::MAX);
        assert_eq!(a.lerp(&b, 0.0), a);
        assert_eq!(a.lerp(&b, 0.5), 0.0);
        assert_eq!(a.lerp(&b, 1.0), b);
    }
}

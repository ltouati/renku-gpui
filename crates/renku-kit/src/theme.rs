// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Exact Haiku / RenkuOS `InterfaceDefs.h` tint math, live `ui_color` palette,
//! `HaikuControlLook` spacing metrics, and HVIF icon cache.

use gpui::RenderImage;
use image::{Frame, RgbaImage};
use smallvec::smallvec;
use std::collections::HashMap;
use std::path::Path;
use std::simd::prelude::*;
use std::sync::Arc;

pub use renku_window::{MAX_ICON_SIZE, validated_icon_buf_len};

// Exact tint constants from headers/os/interface/InterfaceDefs.h
pub const B_LIGHTEN_MAX_TINT: f32 = 0.0;
pub const B_LIGHTEN_2_TINT: f32 = 0.385;
pub const B_LIGHTEN_1_TINT: f32 = 0.590;
pub const B_NO_TINT: f32 = 1.0;
pub const B_DARKEN_1_TINT: f32 = 1.147;
pub const B_DARKEN_2_TINT: f32 = 1.295;
pub const B_DARKEN_3_TINT: f32 = 1.407;
pub const B_DARKEN_4_TINT: f32 = 1.555;
pub const B_DARKEN_MAX_TINT: f32 = 2.0;

#[inline]
fn rgb_to_f32x4(color: u32) -> f32x4 {
    f32x4::from_array([
        ((color >> 16) & 0xff) as f32,
        ((color >> 8) & 0xff) as f32,
        (color & 0xff) as f32,
        0.0,
    ])
}

#[inline]
fn f32x4_to_rgb(v: f32x4) -> u32 {
    let bytes: [u8; 4] = v
        .simd_clamp(f32x4::splat(0.0), f32x4::splat(255.0))
        .cast::<u8>()
        .to_array();
    ((bytes[0] as u32) << 16) | ((bytes[1] as u32) << 8) | (bytes[2] as u32)
}

/// Exact Haiku `tint_color(rgb_color, float)` formula from `InterfaceDefs.cpp`,
/// vectorized across RGB channels using `f32x4` SIMD:
/// `LIGHTEN(x) = (uint8)(255.0f - (255.0f - x) * tint)`
/// `DARKEN(x)  = (uint8)(x * (2.0f - tint))`
pub fn tint_color(color: u32, tint: f32) -> u32 {
    if tint.is_nan() {
        return color;
    }
    let c = rgb_to_f32x4(color);
    let out = if tint < 1.0 {
        let max_v = f32x4::splat(255.0);
        max_v - (max_v - c) * f32x4::splat(tint)
    } else {
        c * f32x4::splat(2.0 - tint)
    };
    f32x4_to_rgb(out)
}

/// Linearly interpolate between two `0xRRGGBB` colors (`t` in `0.0..=1.0`)
/// using Haiku `BGradientLinear` integer truncation, vectorized across RGB via `f32x4`.
pub fn lerp_color(a: u32, b: u32, t: f32) -> u32 {
    if t.is_nan() {
        return a;
    }
    let t_v = f32x4::splat(t.clamp(0.0, 1.0));
    let ca = rgb_to_f32x4(a);
    let cb = rgb_to_f32x4(b);
    f32x4_to_rgb(ca + (cb - ca) * t_v)
}

/// Sample Haiku's 4-stop `_MakeGlossyGradient(base, top, mid1, mid2, bottom)` at `t in 0.0..=1.0`.
/// Mirrors `HaikuControlLook::_MakeGlossyGradient` (stops at `0, 132, 136, 255`).
pub fn glossy_gradient_color(
    base: u32,
    top_tint: f32,
    mid1_tint: f32,
    mid2_tint: f32,
    bottom_tint: f32,
    t: f32,
) -> u32 {
    const S1: f32 = 132.0 / 255.0;
    const S2: f32 = 136.0 / 255.0;
    let c0 = tint_color(base, top_tint);
    let c1 = tint_color(base, mid1_tint);
    let c2 = tint_color(base, mid2_tint);
    let c3 = tint_color(base, bottom_tint);
    if t <= S1 {
        lerp_color(c0, c1, t / S1)
    } else if t <= S2 {
        lerp_color(c1, c2, (t - S1) / (S2 - S1))
    } else {
        lerp_color(c2, c3, (t - S2) / (1.0 - S2))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlState {
    pub enabled: bool,
    pub focused: bool,
    pub pressed: bool,
}

impl Default for ControlState {
    fn default() -> Self {
        Self {
            enabled: true,
            focused: false,
            pressed: false,
        }
    }
}

impl ControlState {
    pub const NORMAL: Self = Self {
        enabled: true,
        focused: false,
        pressed: false,
    };
    pub const DISABLED: Self = Self {
        enabled: false,
        focused: false,
        pressed: false,
    };
    pub const FOCUSED: Self = Self {
        enabled: true,
        focused: true,
        pressed: false,
    };
    pub const PRESSED: Self = Self {
        enabled: true,
        focused: false,
        pressed: true,
    };
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HaikuTheme {
    pub panel_bg: u32,
    pub panel_text: u32,
    pub doc_bg: u32,
    pub doc_text: u32,
    pub control_bg: u32,
    pub control_text: u32,
    pub control_border: u32,
    pub control_highlight: u32,
    pub control_mark: u32,
    pub navigation_base: u32,
    pub list_bg: u32,
    pub list_selected_bg: u32,
    pub list_text: u32,
    pub list_selected_text: u32,
    pub scrollbar_thumb: u32,
    pub plain_font_size: f32,
    pub bold_font_size: f32,
    pub double_arrows: bool,
    pub proportional_scrollbar: bool,
    pub knob_style: u32,
    pub min_knob_size: u32,
}

impl Default for HaikuTheme {
    fn default() -> Self {
        Self {
            panel_bg: 0xd8d8d8,
            panel_text: 0x000000,
            doc_bg: 0xffffff,
            doc_text: 0x000000,
            control_bg: 0xe8e8e8,
            control_text: 0x000000,
            control_border: 0x9e9e9e,
            control_highlight: 0x336698,
            control_mark: 0x1b528c,
            navigation_base: 0x336698,
            list_bg: 0xffffff,
            list_selected_bg: 0xd4d4d4,
            list_text: 0x000000,
            list_selected_text: 0x000000,
            scrollbar_thumb: 0xd8d8d8,
            plain_font_size: 12.0,
            bold_font_size: 12.0,
            double_arrows: false,
            proportional_scrollbar: true,
            knob_style: 1,
            min_knob_size: 15,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControlLookMetrics {
    pub plain_font: f32,
    pub sub_font: f32,
    pub heading_font: f32,
    pub label_spacing: f32,
    pub item_spacing: f32,
    pub window_spacing: f32,
    pub button_height: f32,
    pub button_pad_x: f32,
    pub scrollbar_breadth: f32,
    pub min_knob_size: f32,
    pub list_row_height: f32,
}

impl HaikuTheme {
    /// Query live configured Haiku/RenkuOS colors, font sizes, and scrollbar preferences.
    pub fn from_system() -> Self {
        if let Some(raw) = renku_window::query_system_theme() {
            return Self {
                panel_bg: raw.panel_bg,
                panel_text: raw.panel_text,
                doc_bg: raw.doc_bg,
                doc_text: raw.doc_text,
                control_bg: raw.control_bg,
                control_text: raw.control_text,
                control_border: raw.control_border,
                control_highlight: raw.control_highlight,
                control_mark: raw.control_mark,
                navigation_base: raw.navigation_base,
                list_bg: raw.list_bg,
                list_selected_bg: raw.list_selected_bg,
                list_text: raw.list_text,
                list_selected_text: raw.list_selected_text,
                scrollbar_thumb: raw.scrollbar_thumb,
                plain_font_size: raw.plain_font_size.clamp(9.0, 24.0),
                bold_font_size: raw.bold_font_size.clamp(9.0, 24.0),
                double_arrows: raw.double_arrows != 0,
                proportional_scrollbar: raw.proportional != 0,
                knob_style: raw.knob_style,
                min_knob_size: raw.min_knob_size.max(9),
            };
        }
        Self::default()
    }

    /// Exact `HaikuControlLook` spacing & sizing metrics derived from `be_plain_font->Size()`.
    pub fn metrics(&self) -> ControlLookMetrics {
        let fs = self.plain_font_size;
        let scale = (fs / 12.0).max(1.0);
        let label_spacing = (fs / 2.0).ceil();
        let item_spacing = (fs * 0.92).round().max(11.0);
        ControlLookMetrics {
            plain_font: fs,
            sub_font: (fs - 2.0).max(10.0),
            heading_font: fs + 4.0,
            label_spacing,
            item_spacing,
            window_spacing: item_spacing,
            button_height: (fs + 26.0).ceil(),
            button_pad_x: (fs * 1.15).ceil().max(14.0),
            scrollbar_breadth: (14.0 * scale).ceil().clamp(14.0, 20.0),
            min_knob_size: ((self.min_knob_size as f32) * scale).ceil().max(15.0),
            list_row_height: (fs * 3.8).ceil().max(52.0),
        }
    }
}

const MAX_ICON_CACHE_ENTRIES: usize = 512;
const MAX_SYSTEM_ICON_CACHE_ENTRIES: usize = 128;

type IconCacheMap = HashMap<(String, u32), Option<Arc<RenderImage>>>;

/// Caches rasterized native Haiku HVIF icons (`Arc<RenderImage>`) by `(path, size)`.
pub struct IconCache {
    cache: IconCacheMap,
}

impl Default for IconCache {
    fn default() -> Self {
        Self::new()
    }
}

impl IconCache {
    pub fn new() -> Self {
        Self {
            cache: HashMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.cache.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }

    pub fn get_or_load(&mut self, path: &Path, size: u32) -> Option<Arc<RenderImage>> {
        let key = (path.display().to_string(), size);
        if let Some(entry) = self.cache.get(&key) {
            return entry.clone();
        }
        let loaded = load_native_icon(path, size);
        if self.cache.len() >= MAX_ICON_CACHE_ENTRIES {
            self.cache.clear();
        }
        self.cache.insert(key, loaded.clone());
        loaded
    }
}

/// Load and cache a native Haiku system HVIF icon by name (e.g. `"dialog-warning"`,
/// `"dialog-information"`, `"dialog-idea"`, `"dialog-error"`) via `BIconUtils::GetSystemIcon`.
pub fn load_system_icon(name: &str, size: u32) -> Option<Arc<RenderImage>> {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<IconCacheMap>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (name.to_string(), size);
    {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get(&key) {
            return entry.clone();
        }
    }
    let loaded = load_native_system_icon(name, size);
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() >= MAX_SYSTEM_ICON_CACHE_ENTRIES {
        guard.clear();
    }
    guard.insert(key, loaded.clone());
    loaded
}

fn bgra_to_render_image(size: u32, bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    let img = RgbaImage::from_raw(size, size, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(img)])))
}

fn load_native_system_icon(name: &str, size: u32) -> Option<Arc<RenderImage>> {
    let bgra = renku_window::load_system_icon_bgra(name, size)?;
    bgra_to_render_image(size, bgra)
}

fn load_native_icon(path: &Path, size: u32) -> Option<Arc<RenderImage>> {
    let bgra = renku_window::load_icon_bgra(path, size)?;
    bgra_to_render_image(size, bgra)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tint_color_matches_haiku_interface_defs_reference_values() {
        // Exact C++ InterfaceDefs.cpp truncation values on panel_bg = 216 (0xD8):
        assert_eq!(tint_color(0xd8d8d8, B_LIGHTEN_MAX_TINT), 0xffffff);
        assert_eq!(tint_color(0xd8d8d8, 0.55), 0xe9e9e9); // (uint8)(255 - 39*0.55) = 233
        assert_eq!(tint_color(0xd8d8d8, 1.03), 0xd1d1d1); // (uint8)(216 * 0.97) = 209
        assert_eq!(tint_color(0xd8d8d8, 1.20), 0xacacac); // (uint8)(216 * 0.80) = 172
        assert_eq!(tint_color(0xd8d8d8, 1.21), 0xaaaaaa); // (uint8)(216 * 0.79) = 170
        assert_eq!(tint_color(0xd8d8d8, B_DARKEN_MAX_TINT), 0x000000);
    }

    #[test]
    fn control_look_metrics_match_haiku_formulas() {
        let mut t = HaikuTheme {
            plain_font_size: 12.0,
            ..Default::default()
        };
        let m12 = t.metrics();
        assert_eq!(m12.label_spacing, 6.0);
        assert_eq!(m12.item_spacing, 11.0);
        assert_eq!(m12.scrollbar_breadth, 14.0);

        t.plain_font_size = 18.0;
        let m18 = t.metrics();
        assert_eq!(m18.label_spacing, 9.0);
        assert_eq!(m18.item_spacing, 17.0);
        assert_eq!(m18.button_height, 44.0);
        assert_eq!(m18.list_row_height, 69.0);
    }

    #[test]
    fn icon_buffer_validation_rejects_zero_and_u32_wraparound_sizes() {
        assert_eq!(validated_icon_buf_len(0), None);
        assert_eq!(validated_icon_buf_len(32), Some(32 * 32 * 4));
        assert_eq!(validated_icon_buf_len(MAX_ICON_SIZE), Some(512 * 512 * 4));
        assert_eq!(validated_icon_buf_len(MAX_ICON_SIZE + 1), None);
        // 32768 * 32768 * 4 wraps to 0 in u32 — must always be rejected
        assert_eq!(validated_icon_buf_len(32_768), None);
        assert_eq!(validated_icon_buf_len(u32::MAX), None);
    }

    #[test]
    fn icon_cache_enforces_upper_bound() {
        let mut cache = IconCache::new();
        for i in 0..(MAX_ICON_CACHE_ENTRIES + 16) {
            let p = Path::new("/nonexistent").join(format!("icon_{i}"));
            let _ = cache.get_or_load(&p, 32);
        }
        assert!(cache.len() <= MAX_ICON_CACHE_ENTRIES);
    }

    #[test]
    fn simd_tint_and_lerp_are_bit_exact_with_scalar_reference() {
        let scalar_tint = |color: u32, tint: f32| -> u32 {
            let ch = |c: u32| -> u32 {
                let cf = c as f32;
                let out = if tint < 1.0 {
                    255.0 - (255.0 - cf) * tint
                } else {
                    cf * (2.0 - tint)
                };
                out.clamp(0.0, 255.0) as u8 as u32
            };
            (ch((color >> 16) & 0xff) << 16) | (ch((color >> 8) & 0xff) << 8) | ch(color & 0xff)
        };
        let scalar_lerp = |a: u32, b: u32, t: f32| -> u32 {
            let t = t.clamp(0.0, 1.0);
            let mix = |shift: u32| -> u32 {
                let ca = ((a >> shift) & 0xff) as f32;
                let cb = ((b >> shift) & 0xff) as f32;
                (ca + (cb - ca) * t).clamp(0.0, 255.0) as u8 as u32
            };
            (mix(16) << 16) | (mix(8) << 8) | mix(0)
        };

        let sample_colors = [0x000000, 0x3296ff, 0x1b528c, 0xd8d8d8, 0xe8e8e8, 0xffffff];
        let sample_tints = [0.0, 0.15, 0.385, 0.59, 0.75, 1.0, 1.074, 1.24, 1.47, 2.0];
        for &c in &sample_colors {
            for &t in &sample_tints {
                assert_eq!(tint_color(c, t), scalar_tint(c, t));
            }
        }
        for &a in &sample_colors {
            for &b in &sample_colors {
                for step in 0..=10 {
                    let t = step as f32 / 10.0;
                    assert_eq!(lerp_color(a, b, t), scalar_lerp(a, b, t));
                }
            }
        }
    }

    #[test]
    fn glossy_gradient_samples_all_segments_and_clamps_t() {
        let base = 0xe8e8e8;
        let top = glossy_gradient_color(base, 0.60, 0.75, 0.90, 1.01, 0.0);
        let mid1 = glossy_gradient_color(base, 0.60, 0.75, 0.90, 1.01, 132.0 / 255.0);
        let mid_seam = glossy_gradient_color(base, 0.60, 0.75, 0.90, 1.01, 134.0 / 255.0);
        let mid2 = glossy_gradient_color(base, 0.60, 0.75, 0.90, 1.01, 136.0 / 255.0);
        let bot = glossy_gradient_color(base, 0.60, 0.75, 0.90, 1.01, 1.0);
        assert_eq!(top, tint_color(base, 0.60));
        assert_eq!(mid1, tint_color(base, 0.75));
        assert_eq!(mid2, tint_color(base, 0.90));
        assert_eq!(bot, tint_color(base, 1.01));
        assert!((top & 0xff) >= (mid1 & 0xff));
        assert!((mid1 & 0xff) >= (mid_seam & 0xff));
        assert!((mid_seam & 0xff) >= (mid2 & 0xff));
        assert!((mid2 & 0xff) >= (bot & 0xff));
        // Out-of-range t clamps safely
        assert_eq!(glossy_gradient_color(base, 0.60, 0.75, 0.90, 1.01, -2.0), top);
        assert_eq!(glossy_gradient_color(base, 0.60, 0.75, 0.90, 1.01, 5.0), bot);
    }

    #[test]
    fn control_state_presets_and_metrics_extreme_clamping() {
        assert_eq!(ControlState::default(), ControlState::NORMAL);
        const {
            assert!(!ControlState::DISABLED.enabled);
            assert!(ControlState::FOCUSED.focused && ControlState::FOCUSED.enabled);
            assert!(ControlState::PRESSED.pressed && ControlState::PRESSED.enabled);
        }

        let tiny = HaikuTheme {
            plain_font_size: 6.0,
            min_knob_size: 4,
            ..Default::default()
        }
        .metrics();
        assert_eq!(tiny.sub_font, 10.0);
        assert_eq!(tiny.scrollbar_breadth, 14.0);
        assert_eq!(tiny.min_knob_size, 15.0);
        assert_eq!(tiny.list_row_height, 52.0);

        let huge = HaikuTheme {
            plain_font_size: 36.0,
            ..Default::default()
        }
        .metrics();
        assert_eq!(huge.scrollbar_breadth, 20.0);
        assert!(huge.button_height > tiny.button_height);
    }

    #[test]
    fn icon_cache_deduplicates_repeated_lookups() {
        let mut cache = IconCache::default();
        assert!(cache.is_empty());
        let p = Path::new("/nonexistent/app");
        let _ = cache.get_or_load(p, 32);
        let _ = cache.get_or_load(p, 32);
        assert_eq!(cache.len(), 1);
        assert!(!cache.is_empty());
    }

    #[test]
    fn tint_and_lerp_handle_nan_deterministically() {
        assert_eq!(tint_color(0x336698, f32::NAN), 0x336698);
        assert_eq!(lerp_color(0x112233, 0x445566, f32::NAN), 0x112233);
    }
}

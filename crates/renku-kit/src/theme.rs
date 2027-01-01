// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Exact Haiku / RenkuOS `InterfaceDefs.h` tint math, live `ui_color` palette,
//! `HaikuControlLook` spacing metrics, and HVIF icon cache.

use gpui::RenderImage;
use image::{Frame, RgbaImage};
use smallvec::smallvec;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::simd::prelude::*;
use std::sync::{Arc, Mutex, OnceLock};

pub use renku_window::{
    ControlLookStyle, HintingMode, MAX_ICON_SIZE, validated_icon_buf_len,
};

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
    pub navigation_pulse: u32,
    pub shine: u32,
    pub shadow: u32,
    pub link_text: u32,
    pub link_hover: u32,
    pub link_visited: u32,
    pub link_active: u32,
    pub menu_bg: u32,
    pub menu_selected_bg: u32,
    pub menu_item_text: u32,
    pub menu_selected_item_text: u32,
    pub menu_selected_border: u32,
    pub list_bg: u32,
    pub list_selected_bg: u32,
    pub list_text: u32,
    pub list_selected_text: u32,
    pub scrollbar_thumb: u32,
    pub tooltip_bg: u32,
    pub tooltip_text: u32,
    pub status_bar: u32,
    pub success: u32,
    pub failure: u32,
    pub window_tab: u32,
    pub window_text: u32,
    pub window_inactive_tab: u32,
    pub window_inactive_text: u32,
    pub window_border: u32,
    pub window_inactive_border: u32,
    pub plain_font_size: f32,
    pub bold_font_size: f32,
    /// `0.0` inherits `plain_font_size`; populated from `be_fixed_font->Size()` by `from_system()`.
    pub fixed_font_size: f32,
    /// `0.0` inherits `plain_font_size`; populated from `menu_info.font_size` by `from_system()`.
    pub menu_font_size: f32,
    pub double_arrows: bool,
    pub proportional_scrollbar: bool,
    pub knob_style: u32,
    pub min_knob_size: u32,
    pub zsnake_menus: bool,
    pub control_look: ControlLookStyle,
    pub subpixel_antialiasing: bool,
    pub hinting_mode: HintingMode,
    pub average_weight: u8,
    pub subpixel_ordering_regular: bool,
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
            navigation_pulse: 0x000000,
            shine: 0xffffff,
            shadow: 0x000000,
            link_text: 0x3366bb,
            link_hover: 0x6698cb,
            link_visited: 0x91709b,
            link_active: 0x798ecb,
            menu_bg: 0xd8d8d8,
            menu_selected_bg: 0xd4d4d4,
            menu_item_text: 0x000000,
            menu_selected_item_text: 0x000000,
            menu_selected_border: 0x000000,
            list_bg: 0xffffff,
            list_selected_bg: 0xd4d4d4,
            list_text: 0x000000,
            list_selected_text: 0x000000,
            scrollbar_thumb: 0xd8d8d8,
            tooltip_bg: 0xffffd8,
            tooltip_text: 0x000000,
            status_bar: 0x3296ff,
            success: 0x2ecc40,
            failure: 0xff2836,
            window_tab: 0xffcb00,
            window_text: 0x000000,
            window_inactive_tab: 0xe8e8e8,
            window_inactive_text: 0x505050,
            window_border: 0xe0e0e0,
            window_inactive_border: 0xe8e8e8,
            plain_font_size: 12.0,
            bold_font_size: 12.0,
            fixed_font_size: 0.0,
            menu_font_size: 0.0,
            double_arrows: false,
            proportional_scrollbar: true,
            knob_style: 1,
            min_knob_size: 15,
            zsnake_menus: false,
            control_look: ControlLookStyle::Haiku,
            subpixel_antialiasing: true,
            hinting_mode: HintingMode::On,
            average_weight: 120,
            subpixel_ordering_regular: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControlLookMetrics {
    pub plain_font: f32,
    pub bold_font: f32,
    pub fixed_font: f32,
    pub menu_font: f32,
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

/// Semantic system-wide appearance mode mirroring RenkuOS `B_APPEARANCE_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppearanceMode {
    #[default]
    Light,
    Dark,
    Auto,
}

impl AppearanceMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Auto => "auto",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }

    pub fn to_raw(self) -> i32 {
        match self {
            Self::Light => 0,
            Self::Dark => 1,
            Self::Auto => 2,
        }
    }

    pub fn from_raw(raw: i32) -> Option<Self> {
        match raw {
            0 => Some(Self::Light),
            1 => Some(Self::Dark),
            2 => Some(Self::Auto),
            _ => None,
        }
    }

    /// Queries the active RenkuOS semantic appearance mode (`ui_appearance_mode()`).
    pub fn from_system() -> Self {
        Self::from_raw(renku_window::query_system_appearance_mode()).unwrap_or(Self::Light)
    }

    /// Applies this semantic mode via `set_ui_appearance_mode()`. Returns `false`
    /// on older builds so callers can fall back to `HaikuTheme::apply_to_system()`.
    pub fn apply_to_system(self) -> bool {
        renku_window::set_system_appearance_mode(self.to_raw())
    }
}

/// Curated RenkuOS accent colors verified to maintain WCAG AA (>= 4.5:1)
/// contrast against white foreground text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccentPreset {
    RenkuBlue,
    Amber,
    Forest,
    Graphite,
    Plum,
}

impl AccentPreset {
    pub const ALL: &'static [Self] = &[
        Self::RenkuBlue,
        Self::Amber,
        Self::Forest,
        Self::Graphite,
        Self::Plum,
    ];

    pub fn rgb(self) -> u32 {
        match self {
            Self::RenkuBlue => 0x336698,
            Self::Amber => 0x9a5b00,
            Self::Forest => 0x2d6e42,
            Self::Graphite => 0x525c66,
            Self::Plum => 0x734691,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::RenkuBlue => "Renku Blue",
            Self::Amber => "Amber",
            Self::Forest => "Forest",
            Self::Graphite => "Graphite",
            Self::Plum => "Plum",
        }
    }
}

/// Local-hour schedule used when `AppearanceMode::Auto` is active.
/// Default: Dark from 19:00 through 06:59, Light from 07:00 through 18:59.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoSchedule {
    pub dark_start_hour: u8,
    pub dark_end_hour: u8,
}

impl Default for AutoSchedule {
    fn default() -> Self {
        Self {
            dark_start_hour: 19,
            dark_end_hour: 7,
        }
    }
}

impl AutoSchedule {
    pub fn is_dark_at(self, local_hour: u8) -> bool {
        let h = local_hour % 24;
        let start = self.dark_start_hour % 24;
        let end = self.dark_end_hour % 24;
        if start == end {
            false
        } else if start > end {
            h >= start || h < end
        } else {
            h >= start && h < end
        }
    }
}

/// Computes sRGB relative luminance per WCAG 2.1 (`0.0` black .. `1.0` white).
pub fn relative_luminance(rgb: u32) -> f64 {
    fn linearize(channel: u8) -> f64 {
        let s = f64::from(channel) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    let r = linearize(((rgb >> 16) & 0xff) as u8);
    let g = linearize(((rgb >> 8) & 0xff) as u8);
    let b = linearize((rgb & 0xff) as u8);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Computes the WCAG 2.1 contrast ratio (`1.0` .. `21.0`) between two `0xRRGGBB` colors.
pub fn wcag_contrast_ratio(fg: u32, bg: u32) -> f64 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// Resolves the canonical `HaikuTheme` for a given `AppearanceMode`, local hour,
/// schedule, and optional accent override without performing side effects.
pub fn resolve_appearance_theme(
    mode: AppearanceMode,
    local_hour: u8,
    schedule: AutoSchedule,
    accent: Option<u32>,
) -> HaikuTheme {
    let dark = match mode {
        AppearanceMode::Light => false,
        AppearanceMode::Dark => true,
        AppearanceMode::Auto => schedule.is_dark_at(local_hour),
    };
    let base = if dark {
        HaikuTheme::dark()
    } else {
        HaikuTheme::light()
    };
    match accent {
        Some(rgb) => base.with_accent(rgb),
        None => base,
    }
}

/// Resolves and applies the system-wide RenkuOS appearance.
/// Prefers native `set_ui_appearance_mode()` / `set_ui_accent_color()` so
/// `app_server` persists semantic mode & accent and syncs `Appearance`, falling
/// back seamlessly to `set_ui_colors()` on older builds.
pub fn apply_system_appearance(
    mode: AppearanceMode,
    local_hour: u8,
    schedule: AutoSchedule,
    accent: Option<u32>,
) -> HaikuTheme {
    if let Some(rgb) = accent {
        let _ = renku_window::set_system_accent_color(rgb);
    }
    if mode.apply_to_system() {
        return HaikuTheme::from_system();
    }
    let theme = resolve_appearance_theme(mode, local_hour, schedule, accent);
    theme.apply_to_system();
    theme
}

impl HaikuTheme {
    /// Canonical RenkuOS curated Light palette (WCAG AA verified).
    pub fn light() -> Self {
        Self::default()
    }

    /// Canonical RenkuOS curated Dark palette (WCAG AA verified, matches
    /// `BPrivate::AppearanceTheme::kCuratedDarkColors` in `libbe.so`).
    pub fn dark() -> Self {
        Self {
            panel_bg: 0x2b2b2b,
            panel_text: 0xececec,
            doc_bg: 0x1e1e1e,
            doc_text: 0xececec,
            control_bg: 0x3c3c3c,
            control_text: 0xf0f0f0,
            control_border: 0x5a5a5a,
            control_highlight: 0x336698,
            control_mark: 0x336698,
            navigation_base: 0x336698,
            navigation_pulse: 0x5588bb,
            shine: 0xffffff,
            shadow: 0x000000,
            link_text: 0x6a9ff5,
            link_hover: 0x8cb8ff,
            link_visited: 0xb191d1,
            link_active: 0x99c2ff,
            menu_bg: 0x2b2b2b,
            menu_selected_bg: 0x336698,
            menu_item_text: 0xececec,
            menu_selected_item_text: 0xffffff,
            menu_selected_border: 0x5a5a5a,
            list_bg: 0x1e1e1e,
            list_selected_bg: 0x336698,
            list_text: 0xececec,
            list_selected_text: 0xffffff,
            scrollbar_thumb: 0x4e4e4e,
            tooltip_bg: 0x3a3a3c,
            tooltip_text: 0xf0f0f0,
            status_bar: 0x3296ff,
            success: 0x2ecc40,
            failure: 0xff453a,
            window_tab: 0x336698,
            window_text: 0xffffff,
            window_inactive_tab: 0x3a3a3c,
            window_inactive_text: 0xd0d0d0,
            window_border: 0x3a3a3c,
            window_inactive_border: 0x3a3a3c,
            ..Self::default()
        }
    }

    /// Toggles system-wide Light <-> Dark appearance, preferring native
    /// `set_ui_appearance_mode()` (preserving the user's chosen accent preset
    /// and keeping `Appearance` in sync) with automatic `set_ui_colors()`
    /// fallback on older builds.
    pub fn toggle_system_light_dark(current_is_dark: bool) -> Self {
        let target_mode = if current_is_dark {
            AppearanceMode::Light
        } else {
            AppearanceMode::Dark
        };
        if target_mode.apply_to_system() {
            return HaikuTheme::from_system();
        }
        let next = if current_is_dark {
            Self::light()
        } else {
            Self::dark()
        };
        next.apply_to_system();
        next
    }

    /// Returns a copy of this theme with the accent color applied to highlight,
    /// control mark, keyboard navigation, and (in dark mode) list selection.
    pub fn with_accent(mut self, accent_rgb: u32) -> Self {
        self.control_highlight = accent_rgb;
        self.navigation_base = accent_rgb;
        if self.is_dark() {
            self.list_selected_bg = accent_rgb;
            self.list_selected_text = 0xffffff;
            self.menu_selected_bg = accent_rgb;
            self.menu_selected_item_text = 0xffffff;
            self.window_tab = accent_rgb;
            self.control_mark = tint_color(accent_rgb, 0.65);
        } else {
            self.control_mark = tint_color(accent_rgb, B_DARKEN_2_TINT);
        }
        self
    }

    /// Returns `true` when panel text is brighter than panel background (mirrors `ui_is_dark()`).
    pub fn is_dark(&self) -> bool {
        relative_luminance(self.panel_text) > relative_luminance(self.panel_bg)
    }

    /// Effective `be_fixed_font` size (falls back to `plain_font_size` when unset/0).
    pub fn effective_fixed_font_size(&self) -> f32 {
        if self.fixed_font_size.is_finite() && self.fixed_font_size > 0.0 {
            self.fixed_font_size.clamp(8.0, 72.0)
        } else if self.plain_font_size.is_finite() {
            self.plain_font_size.clamp(8.0, 72.0)
        } else {
            12.0
        }
    }

    /// Effective `menu_info` font size (falls back to `plain_font_size` when unset/0).
    pub fn effective_menu_font_size(&self) -> f32 {
        if self.menu_font_size.is_finite() && self.menu_font_size > 0.0 {
            self.menu_font_size.clamp(8.0, 72.0)
        } else if self.plain_font_size.is_finite() {
            self.plain_font_size.clamp(8.0, 72.0)
        } else {
            12.0
        }
    }

    /// Converts this theme into the FFI-safe `SystemThemeRaw` layout.
    pub fn to_system_raw(&self) -> renku_window::SystemThemeRaw {
        renku_window::SystemThemeRaw {
            panel_bg: self.panel_bg,
            panel_text: self.panel_text,
            doc_bg: self.doc_bg,
            doc_text: self.doc_text,
            control_bg: self.control_bg,
            control_text: self.control_text,
            control_border: self.control_border,
            control_highlight: self.control_highlight,
            control_mark: self.control_mark,
            navigation_base: self.navigation_base,
            navigation_pulse: self.navigation_pulse,
            shine: self.shine,
            shadow: self.shadow,
            link_text: self.link_text,
            link_hover: self.link_hover,
            link_visited: self.link_visited,
            link_active: self.link_active,
            menu_bg: self.menu_bg,
            menu_selected_bg: self.menu_selected_bg,
            menu_item_text: self.menu_item_text,
            menu_selected_item_text: self.menu_selected_item_text,
            menu_selected_border: self.menu_selected_border,
            list_bg: self.list_bg,
            list_selected_bg: self.list_selected_bg,
            list_text: self.list_text,
            list_selected_text: self.list_selected_text,
            scrollbar_thumb: self.scrollbar_thumb,
            tooltip_bg: self.tooltip_bg,
            tooltip_text: self.tooltip_text,
            status_bar: self.status_bar,
            success: self.success,
            failure: self.failure,
            window_tab: self.window_tab,
            window_text: self.window_text,
            window_inactive_tab: self.window_inactive_tab,
            window_inactive_text: self.window_inactive_text,
            window_border: self.window_border,
            window_inactive_border: self.window_inactive_border,
            plain_font_size: self.plain_font_size,
            bold_font_size: self.bold_font_size,
            fixed_font_size: self.effective_fixed_font_size(),
            menu_font_size: self.effective_menu_font_size(),
            double_arrows: u32::from(self.double_arrows),
            proportional: u32::from(self.proportional_scrollbar),
            knob_style: self.knob_style,
            min_knob_size: self.min_knob_size,
            zsnake: u32::from(self.zsnake_menus),
            control_look: self.control_look as u32,
            subpixel_antialiasing: u32::from(self.subpixel_antialiasing),
            hinting_mode: self.hinting_mode as u32,
            average_weight: u32::from(self.average_weight),
            subpixel_ordering_regular: u32::from(self.subpixel_ordering_regular),
        }
    }

    /// Applies this theme system-wide on RenkuOS via `set_ui_colors()`.
    pub fn apply_to_system(&self) -> bool {
        renku_window::apply_system_theme(&self.to_system_raw(), self.is_dark())
    }

    /// Constructs a `HaikuTheme` from a raw FFI `SystemThemeRaw` snapshot.
    pub fn from_system_raw(raw: renku_window::SystemThemeRaw) -> Self {
        let clamp_font = |v: f32, fallback: f32| -> f32 {
            if v.is_finite() && v > 0.0 {
                v.clamp(9.0, 36.0)
            } else {
                fallback
            }
        };
        let plain = clamp_font(raw.plain_font_size, 12.0);
        Self {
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
            navigation_pulse: raw.navigation_pulse,
            shine: raw.shine,
            shadow: raw.shadow,
            link_text: raw.link_text,
            link_hover: raw.link_hover,
            link_visited: raw.link_visited,
            link_active: raw.link_active,
            menu_bg: raw.menu_bg,
            menu_selected_bg: raw.menu_selected_bg,
            menu_item_text: raw.menu_item_text,
            menu_selected_item_text: raw.menu_selected_item_text,
            menu_selected_border: raw.menu_selected_border,
            list_bg: raw.list_bg,
            list_selected_bg: raw.list_selected_bg,
            list_text: raw.list_text,
            list_selected_text: raw.list_selected_text,
            scrollbar_thumb: raw.scrollbar_thumb,
            tooltip_bg: raw.tooltip_bg,
            tooltip_text: raw.tooltip_text,
            status_bar: raw.status_bar,
            success: raw.success,
            failure: raw.failure,
            window_tab: raw.window_tab,
            window_text: raw.window_text,
            window_inactive_tab: raw.window_inactive_tab,
            window_inactive_text: raw.window_inactive_text,
            window_border: raw.window_border,
            window_inactive_border: raw.window_inactive_border,
            plain_font_size: plain,
            bold_font_size: clamp_font(raw.bold_font_size, plain),
            fixed_font_size: clamp_font(raw.fixed_font_size, plain),
            menu_font_size: clamp_font(raw.menu_font_size, plain),
            double_arrows: raw.double_arrows != 0,
            proportional_scrollbar: raw.proportional != 0,
            knob_style: raw.knob_style,
            min_knob_size: raw.min_knob_size.max(9),
            zsnake_menus: raw.zsnake != 0,
            control_look: ControlLookStyle::from_raw(raw.control_look),
            subpixel_antialiasing: raw.subpixel_antialiasing != 0,
            hinting_mode: HintingMode::from_raw(raw.hinting_mode),
            average_weight: raw.average_weight.min(255) as u8,
            subpixel_ordering_regular: raw.subpixel_ordering_regular != 0,
        }
    }

    /// Query live configured Haiku/RenkuOS colors, font sizes, Look & Feel,
    /// scrollbar preferences, and antialiasing settings.
    pub fn from_system() -> Self {
        if let Some(raw) = renku_window::query_system_theme() {
            return Self::from_system_raw(raw);
        }
        Self::default()
    }

    /// Exact `HaikuControlLook` spacing & sizing metrics derived from `be_plain_font->Size()`.
    pub fn metrics(&self) -> ControlLookMetrics {
        let fs = if self.plain_font_size.is_finite() {
            self.plain_font_size.clamp(8.0, 72.0)
        } else {
            12.0
        };
        let bold_fs = if self.bold_font_size.is_finite() && self.bold_font_size > 0.0 {
            self.bold_font_size.clamp(8.0, 72.0)
        } else {
            fs
        };
        let fixed_fs = self.effective_fixed_font_size();
        let menu_fs = self.effective_menu_font_size();
        let scale = (fs / 12.0).max(1.0);
        let label_spacing = (fs / 2.0).ceil();
        let item_spacing = (fs * 0.92).round().max(11.0);
        ControlLookMetrics {
            plain_font: fs,
            bold_font: bold_fs,
            fixed_font: fixed_fs,
            menu_font: menu_fs,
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
const MAX_PENDING_EVICTED_ICONS: usize = MAX_ICON_CACHE_ENTRIES * 2;

type PathIconCacheMap = HashMap<(PathBuf, u32), Option<Arc<RenderImage>>>;
type SystemIconCacheMap = HashMap<(String, u32), Option<Arc<RenderImage>>>;

/// Caches rasterized native Haiku HVIF icons (`Arc<RenderImage>`) by `(PathBuf, size)`.
/// Preserves raw OS bytes in the key (no lossy UTF-8 collisions) and queues
/// evicted handles for callers to release via `window.drop_image(...)`.
pub struct IconCache {
    cache: PathIconCacheMap,
    evicted: Vec<Arc<RenderImage>>,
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
            evicted: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.cache.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }

    pub fn take_evicted(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.evicted)
    }

    pub fn get_or_load(&mut self, path: &Path, size: u32) -> Option<Arc<RenderImage>> {
        let key = (path.to_path_buf(), size);
        if let Some(entry) = self.cache.get(&key) {
            return entry.clone();
        }
        let loaded = load_native_icon(path, size);
        if self.cache.len() >= MAX_ICON_CACHE_ENTRIES {
            let mut drained: Vec<Arc<RenderImage>> =
                self.cache.drain().filter_map(|(_, v)| v).collect();
            if self.evicted.len().saturating_add(drained.len()) > MAX_PENDING_EVICTED_ICONS {
                self.evicted.clear();
            }
            self.evicted.append(&mut drained);
        }
        self.cache.insert(key, loaded.clone());
        loaded
    }
}

/// Owned, bounded GPUI `Global` cache for native Haiku system HVIF icons
/// (prefer over the process-global `load_system_icon` helper).
#[derive(Default)]
pub struct SystemIconCache {
    cache: SystemIconCacheMap,
    evicted: Vec<Arc<RenderImage>>,
}

impl gpui::Global for SystemIconCache {}

impl SystemIconCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.cache.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }

    pub fn get(&mut self, name: &str, size: u32) -> Option<Arc<RenderImage>> {
        let key = (name.to_string(), size);
        if let Some(entry) = self.cache.get(&key) {
            return entry.clone();
        }
        let loaded = load_native_system_icon(name, size);
        if self.cache.len() >= MAX_SYSTEM_ICON_CACHE_ENTRIES {
            self.evicted
                .extend(self.cache.drain().filter_map(|(_, v)| v));
        }
        self.cache.insert(key, loaded.clone());
        loaded
    }

    pub fn take_evicted(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.evicted)
    }
}

#[derive(Default)]
struct GlobalSystemIconCache {
    entries: SystemIconCacheMap,
    evicted: Vec<Arc<RenderImage>>,
}

fn system_icon_cache() -> &'static Mutex<GlobalSystemIconCache> {
    static CACHE: OnceLock<Mutex<GlobalSystemIconCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(GlobalSystemIconCache::default()))
}

/// Drains evicted handles from `load_system_icon` so windows can release their
/// GPU atlas tiles via `window.drop_image(...)` (`renku_kit::flush_evicted_kit_images`).
pub fn drain_evicted_system_icons() -> Vec<Arc<RenderImage>> {
    let mut guard = system_icon_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    std::mem::take(&mut guard.evicted)
}

/// Load and cache a native Haiku system HVIF icon by name (e.g. `"dialog-warning"`,
/// `"dialog-information"`, `"dialog-idea"`, `"dialog-error"`) via `BIconUtils::GetSystemIcon`.
pub fn load_system_icon(name: &str, size: u32) -> Option<Arc<RenderImage>> {
    let cache = system_icon_cache();
    let key = (name.to_string(), size);
    {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.entries.get(&key) {
            return entry.clone();
        }
    }
    let loaded = load_native_system_icon(name, size);
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if guard.entries.len() >= MAX_SYSTEM_ICON_CACHE_ENTRIES {
        let mut drained: Vec<Arc<RenderImage>> =
            guard.entries.drain().filter_map(|(_, v)| v).collect();
        if guard.evicted.len().saturating_add(drained.len()) > MAX_PENDING_EVICTED_ICONS {
            guard.evicted.clear();
        }
        guard.evicted.append(&mut drained);
    }
    guard.entries.insert(key, loaded.clone());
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
        assert!(cache.take_evicted().is_empty());

        let mut sys = SystemIconCache::new();
        assert!(sys.is_empty());
        for i in 0..(MAX_SYSTEM_ICON_CACHE_ENTRIES + 8) {
            let _ = sys.get(&format!("nonexistent-icon-{i}"), 32);
        }
        assert!(sys.len() <= MAX_SYSTEM_ICON_CACHE_ENTRIES);
        assert!(sys.take_evicted().is_empty());
        assert!(drain_evicted_system_icons().is_empty());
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

    #[test]
    fn canonical_light_and_dark_palettes_meet_wcag_aa_contrast() {
        assert!((wcag_contrast_ratio(0x000000, 0xffffff) - 21.0).abs() < 0.05);
        assert!((wcag_contrast_ratio(0x777777, 0x777777) - 1.0).abs() < 0.01);

        let light = HaikuTheme::light();
        let dark = HaikuTheme::dark();
        assert!(!light.is_dark());
        assert!(dark.is_dark());

        for (name, t) in [("light", light), ("dark", dark)] {
            for (role, fg, bg) in [
                ("panel", t.panel_text, t.panel_bg),
                ("document", t.doc_text, t.doc_bg),
                ("control", t.control_text, t.control_bg),
                ("list", t.list_text, t.list_bg),
                ("list_selected", t.list_selected_text, t.list_selected_bg),
                ("accent_on_white_text", 0xffffff, t.control_highlight),
            ] {
                let ratio = wcag_contrast_ratio(fg, bg);
                assert!(
                    ratio >= 4.5,
                    "{name} palette role `{role}` failed WCAG AA ({ratio:.2}:1 < 4.5:1)"
                );
            }
        }
    }

    #[test]
    fn appearance_mode_schedule_and_accent_presets_resolve_accurately() {
        assert_eq!(AppearanceMode::parse("light"), Some(AppearanceMode::Light));
        assert_eq!(AppearanceMode::parse("DARK"), Some(AppearanceMode::Dark));
        assert_eq!(AppearanceMode::parse("Auto"), Some(AppearanceMode::Auto));
        assert_eq!(AppearanceMode::parse("invalid"), None);

        let sched = AutoSchedule::default(); // 19:00..07:00
        assert!(sched.is_dark_at(22));
        assert!(sched.is_dark_at(0));
        assert!(sched.is_dark_at(6));
        assert!(!sched.is_dark_at(7));
        assert!(!sched.is_dark_at(12));
        assert!(!sched.is_dark_at(18));
        assert!(sched.is_dark_at(19));

        // Daytime schedule (no midnight wrap)
        let day_sched = AutoSchedule {
            dark_start_hour: 10,
            dark_end_hour: 16,
        };
        assert!(day_sched.is_dark_at(12));
        assert!(!day_sched.is_dark_at(20));

        let accent = AccentPreset::Forest.rgb();
        let themed = HaikuTheme::dark().with_accent(accent);
        assert_eq!(themed.control_highlight, accent);
        assert!(wcag_contrast_ratio(0xffffff, accent) >= 4.5);

        let resolved = resolve_appearance_theme(AppearanceMode::Auto, 23, sched, Some(accent));
        assert!(resolved.is_dark());
        assert_eq!(resolved.control_highlight, accent);

        assert_eq!(AppearanceMode::from_raw(AppearanceMode::Light.to_raw()), Some(AppearanceMode::Light));
        assert_eq!(AppearanceMode::from_raw(AppearanceMode::Dark.to_raw()), Some(AppearanceMode::Dark));
        assert_eq!(AppearanceMode::from_raw(AppearanceMode::Auto.to_raw()), Some(AppearanceMode::Auto));
        assert_eq!(AppearanceMode::from_raw(99), None);

        // On non-Haiku host, toggle falls back cleanly to curated Dark/Light palettes.
        let dark = HaikuTheme::toggle_system_light_dark(false);
        assert!(dark.is_dark());
        assert_eq!(dark.panel_bg, 0x2b2b2b);
        assert_eq!(dark.doc_bg, 0x1e1e1e);
        assert_eq!(dark.panel_text, 0xececec);
        let light = HaikuTheme::toggle_system_light_dark(true);
        assert!(!light.is_dark());
    }

    #[test]
    fn full_appearance_theme_roundtrips_all_colors_fonts_look_and_antialiasing() {
        let custom = HaikuTheme {
            panel_bg: 0x24262b,
            panel_text: 0xf1f3f5,
            doc_bg: 0x181a1f,
            doc_text: 0xe8eaed,
            control_bg: 0x32353d,
            control_text: 0xf8f9fa,
            control_border: 0x5c606a,
            control_highlight: 0x2d6e42,
            control_mark: 0x45a066,
            navigation_base: 0x2d6e42,
            navigation_pulse: 0x66cc88,
            shine: 0xfafafa,
            shadow: 0x050505,
            link_text: 0x66aaff,
            link_hover: 0x88ccff,
            link_visited: 0xbb88dd,
            link_active: 0xaaddff,
            menu_bg: 0x202227,
            menu_selected_bg: 0x2d6e42,
            menu_item_text: 0xf0f0f0,
            menu_selected_item_text: 0xffffff,
            menu_selected_border: 0x88ddaa,
            list_bg: 0x181a1f,
            list_selected_bg: 0x2d6e42,
            list_text: 0xe8eaed,
            list_selected_text: 0xffffff,
            scrollbar_thumb: 0x52565e,
            tooltip_bg: 0x33363c,
            tooltip_text: 0xf5f5f5,
            status_bar: 0x22cc55,
            success: 0x34c759,
            failure: 0xff3b30,
            window_tab: 0x2d6e42,
            window_text: 0xffffff,
            window_inactive_tab: 0x34373d,
            window_inactive_text: 0xc0c4cc,
            window_border: 0x444850,
            window_inactive_border: 0x34373d,
            plain_font_size: 16.0,
            bold_font_size: 17.0,
            fixed_font_size: 14.0,
            menu_font_size: 18.0,
            double_arrows: true,
            proportional_scrollbar: false,
            knob_style: 2,
            min_knob_size: 19,
            zsnake_menus: true,
            control_look: ControlLookStyle::Flat,
            subpixel_antialiasing: false,
            hinting_mode: HintingMode::MonospacedOnly,
            average_weight: 185,
            subpixel_ordering_regular: false,
        };
        let raw = custom.to_system_raw();
        let restored = HaikuTheme::from_system_raw(raw);
        assert_eq!(restored, custom);

        let m = restored.metrics();
        assert_eq!(m.plain_font, 16.0);
        assert_eq!(m.bold_font, 17.0);
        assert_eq!(m.fixed_font, 14.0);
        assert_eq!(m.menu_font, 18.0);

        // Unset (0.0) fixed/menu font sizes inherit plain_font_size cleanly
        let inherit = HaikuTheme {
            plain_font_size: 18.0,
            ..Default::default()
        };
        assert_eq!(inherit.metrics().fixed_font, 18.0);
        assert_eq!(inherit.metrics().menu_font, 18.0);
    }
}

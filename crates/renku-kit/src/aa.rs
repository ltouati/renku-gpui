// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Pure-Rust 4×4 supersampled anti-aliasing canvas (`AaCanvas`) for smooth
//! non-axis-aligned Haiku Interface Kit primitives (diagonal `BCheckBox` X,
//! concentric `BRadioButton` rings & dot, and `DrawArrowShape` triangles).
//!
//! Renders to a cached `gpui::RenderImage` (BGRA) displayed via GPUI's native
//! Blade GPU polychrome sprite pipeline — 100% pure Rust, zero C++ dependencies.

use crate::frame::haiku_vertical_gradient;
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use smallvec::smallvec;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::simd::{StdFloat, prelude::*};
use std::sync::{Arc, Mutex, OnceLock};

const SS: usize = 4; // 4x4 = 16 subpixel samples per pixel
const SUBPIXEL_OFFSETS: f32x4 = f32x4::from_array([0.125, 0.375, 0.625, 0.875]);
const SUBPIXEL_Y: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
const INV_SAMPLES: f32 = 1.0 / (SS * SS) as f32;

/// Upper bound on software AA sprite dimensions (matches `ATLAS_DIM = 1024`,
/// capping each canvas at 4 MiB and preventing integer overflow or OOM DoS).
pub const MAX_AA_CANVAS_DIM: u32 = 1024;

/// Maximum number of sprites retained in the global AA sprite cache so
/// interactive drags/resizes cannot grow memory or GPU atlas slots unboundedly.
pub const MAX_AA_CACHE_ENTRIES: usize = 512;

/// Lightweight pure-Rust 2D software canvas with 4×4 supersampled antialiasing.
#[derive(Debug, Clone)]
pub struct AaCanvas {
    pub width: u32,
    pub height: u32,
    /// Premultiplied-free straight RGBA (`[r, g, b, a]`) per pixel.
    pixels: Vec<[u8; 4]>,
}

impl AaCanvas {
    pub fn new(width: u32, height: u32, fill_rgb: u32, alpha: u8) -> Self {
        let w = width.clamp(1, MAX_AA_CANVAS_DIM);
        let h = height.clamp(1, MAX_AA_CANVAS_DIM);
        let len = (w as usize).saturating_mul(h as usize);
        let px = [
            ((fill_rgb >> 16) & 0xff) as u8,
            ((fill_rgb >> 8) & 0xff) as u8,
            (fill_rgb & 0xff) as u8,
            alpha,
        ];
        Self {
            width: w,
            height: h,
            pixels: vec![px; len],
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.width || y >= self.height {
            return [0, 0, 0, 0];
        }
        let idx = (y as usize) * (self.width as usize) + (x as usize);
        self.pixels.get(idx).copied().unwrap_or([0, 0, 0, 0])
    }

    #[inline]
    fn blend_pixel(&mut self, x: u32, y: u32, rgb: u32, cov: f32) {
        if cov <= 0.0 || x >= self.width || y >= self.height {
            return;
        }
        let cov = cov.clamp(0.0, 1.0);
        let sr = ((rgb >> 16) & 0xff) as f32;
        let sg = ((rgb >> 8) & 0xff) as f32;
        let sb = (rgb & 0xff) as f32;
        let idx = (y as usize) * (self.width as usize) + (x as usize);
        let dst = self.pixels[idx];
        if dst[3] == 0 {
            self.pixels[idx] = [
                sr as u8,
                sg as u8,
                sb as u8,
                (cov * 255.0 + 0.5).clamp(0.0, 255.0) as u8,
            ];
        } else {
            // Vectorized 4-channel straight-alpha blend via f32x4 SIMD.
            let src_v = f32x4::from_array([sr, sg, sb, 255.0]);
            let dst_v = f32x4::from_array([
                dst[0] as f32,
                dst[1] as f32,
                dst[2] as f32,
                dst[3] as f32,
            ]);
            let cov_v = f32x4::splat(cov);
            let inv_v = f32x4::splat(1.0 - cov);
            let blended = src_v * cov_v + dst_v * inv_v + f32x4::splat(0.5);
            self.pixels[idx] = blended
                .simd_clamp(f32x4::splat(0.0), f32x4::splat(255.0))
                .cast::<u8>()
                .to_array();
        }
    }

    #[inline]
    fn bbox_range(min_f: f32, max_f: f32, limit: u32) -> (u32, u32) {
        let start = (min_f.floor().max(0.0) as u32).min(limit);
        let end = (max_f.ceil().max(0.0) as u32).min(limit);
        (start, end)
    }

    #[inline]
    fn circle_hits(x: u32, cx: f32, py2: &[f32; 4], r2_v: f32x4) -> u32 {
        let dx = f32x4::splat(x as f32 - cx) + SUBPIXEL_OFFSETS;
        let dx2 = dx * dx;
        let mut hits = 0u32;
        for &dy2 in py2 {
            let mask = (dx2 + f32x4::splat(dy2)).simd_le(r2_v);
            hits += mask.to_bitmask().count_ones();
        }
        hits
    }

    /// Fill a circle with a vertical Haiku gradient (`Painter::_MakeGradient` rows)
    /// spanning `[grad_y0..=grad_y1]` using `f32x4` SIMD 4×4 supersampled coverage.
    pub fn fill_circle_vertical_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        stops: &[(u32, f32)],
    ) {
        if !cx.is_finite() || !cy.is_finite() || !radius.is_finite() || radius <= 0.0 {
            return;
        }
        let y0 = (cy - radius).floor().max(0.0) as usize;
        let y1 = (cy + radius).ceil().min(self.height as f32) as usize;
        let span = y1.saturating_sub(y0).max(1);
        let rows = haiku_vertical_gradient(stops, span);
        if rows.is_empty() {
            return;
        }
        let (x_start, x_end) = Self::bbox_range(cx - radius, cx + radius, self.width);
        let (y_start, y_end) = Self::bbox_range(cy - radius, cy + radius, self.height);
        let r2_v = f32x4::splat(radius * radius);

        for y in y_start..y_end {
            let row_idx = (y as usize).saturating_sub(y0).min(rows.len() - 1);
            let row_col = rows[row_idx];
            let mut py2 = [0.0f32; 4];
            for (i, &oy) in SUBPIXEL_Y.iter().enumerate() {
                let dy = y as f32 + oy - cy;
                py2[i] = dy * dy;
            }
            for x in x_start..x_end {
                let hits = Self::circle_hits(x, cx, &py2, r2_v);
                if hits > 0 {
                    self.blend_pixel(x, y, row_col, hits as f32 * INV_SAMPLES);
                }
            }
        }
    }

    /// Fill a solid antialiased circle using `f32x4` SIMD 4×4 supersampling.
    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: u32) {
        if !cx.is_finite() || !cy.is_finite() || !radius.is_finite() || radius <= 0.0 {
            return;
        }
        let (x_start, x_end) = Self::bbox_range(cx - radius, cx + radius, self.width);
        let (y_start, y_end) = Self::bbox_range(cy - radius, cy + radius, self.height);
        let r2_v = f32x4::splat(radius * radius);

        for y in y_start..y_end {
            let mut py2 = [0.0f32; 4];
            for (i, &oy) in SUBPIXEL_Y.iter().enumerate() {
                let dy = y as f32 + oy - cy;
                py2[i] = dy * dy;
            }
            for x in x_start..x_end {
                let hits = Self::circle_hits(x, cx, &py2, r2_v);
                if hits > 0 {
                    self.blend_pixel(x, y, color, hits as f32 * INV_SAMPLES);
                }
            }
        }
    }

    /// Stroke a directional 2-tone antialiased circular ring (`tl_color` along
    /// top-left normal, `br_color` along bottom-right normal) matching Haiku's
    /// `HaikuControlLook::DrawRadioButton`, vectorized with `f32x4` SIMD.
    pub fn stroke_circle_directional(
        &mut self,
        cx: f32,
        cy: f32,
        r_inner: f32,
        r_outer: f32,
        tl_color: u32,
        br_color: u32,
    ) {
        if !cx.is_finite()
            || !cy.is_finite()
            || !r_inner.is_finite()
            || !r_outer.is_finite()
            || r_outer <= 0.0
        {
            return;
        }
        let r_inner = r_inner.max(0.0);
        if r_outer < r_inner {
            return;
        }
        let (x_start, x_end) = Self::bbox_range(cx - r_outer, cx + r_outer, self.width);
        let (y_start, y_end) = Self::bbox_range(cy - r_outer, cy + r_outer, self.height);
        let r_in2 = f32x4::splat(r_inner * r_inner);
        let r_out2 = f32x4::splat(r_outer * r_outer);
        let eps = f32x4::splat(1e-4);
        let sqrt2 = f32x4::splat(std::f32::consts::SQRT_2);
        let half = f32x4::splat(0.5);
        let zero = f32x4::splat(0.0);
        let one = f32x4::splat(1.0);
        let max255 = f32x4::splat(255.0);

        let tl_v = f32x4::from_array([
            ((tl_color >> 16) & 0xff) as f32,
            ((tl_color >> 8) & 0xff) as f32,
            (tl_color & 0xff) as f32,
            0.0,
        ]);
        let br_v = f32x4::from_array([
            ((br_color >> 16) & 0xff) as f32,
            ((br_color >> 8) & 0xff) as f32,
            (br_color & 0xff) as f32,
            0.0,
        ]);
        let diff_v = br_v - tl_v;

        for y in y_start..y_end {
            for x in x_start..x_end {
                let dx = f32x4::splat(x as f32 - cx) + SUBPIXEL_OFFSETS;
                let dx2 = dx * dx;
                let mut hits = 0u32;
                let mut t_sum = 0.0f32;
                for &oy in &SUBPIXEL_Y {
                    let dy = f32x4::splat(y as f32 + oy - cy);
                    let d2 = dx2 + dy * dy;
                    let mask = d2.simd_ge(r_in2) & d2.simd_le(r_out2);
                    let bits = mask.to_bitmask();
                    if bits != 0 {
                        hits += bits.count_ones();
                        let d = d2.sqrt().simd_max(eps);
                        let diag = (((dx + dy) / (d * sqrt2)) * half + half).simd_clamp(zero, one);
                        t_sum += mask.select(diag, zero).reduce_sum();
                    }
                }
                if hits > 0 {
                    let t = f32x4::splat(t_sum / hits as f32);
                    let rgb: [u32; 4] = (tl_v + diff_v * t + half)
                        .simd_clamp(zero, max255)
                        .cast::<u32>()
                        .to_array();
                    let col = (rgb[0] << 16) | (rgb[1] << 8) | rgb[2];
                    self.blend_pixel(x, y, col, hits as f32 * INV_SAMPLES);
                }
            }
        }
    }

    /// Draw an antialiased line segment with rounded caps using `f32x4` SIMD 4×4 supersampling.
    pub fn stroke_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: u32) {
        if !x0.is_finite()
            || !y0.is_finite()
            || !x1.is_finite()
            || !y1.is_finite()
            || !width.is_finite()
            || width <= 0.0
        {
            return;
        }
        let half = width * 0.5;
        let half2 = f32x4::splat(half * half);
        let vx = x1 - x0;
        let vy = y1 - y0;
        let len2 = (vx * vx + vy * vy).max(1e-6);
        let vx_v = f32x4::splat(vx);
        let vy_v = f32x4::splat(vy);
        let inv_len2 = f32x4::splat(1.0 / len2);
        let x0_v = f32x4::splat(x0);
        let y0_v = f32x4::splat(y0);
        let zero = f32x4::splat(0.0);
        let one = f32x4::splat(1.0);

        let pad = half + 1.0;
        let (x_start, x_end) = Self::bbox_range(x0.min(x1) - pad, x0.max(x1) + pad, self.width);
        let (y_start, y_end) = Self::bbox_range(y0.min(y1) - pad, y0.max(y1) + pad, self.height);

        for y in y_start..y_end {
            for x in x_start..x_end {
                let px = f32x4::splat(x as f32) + SUBPIXEL_OFFSETS;
                let px_x0 = px - x0_v;
                let mut hits = 0u32;
                for &oy in &SUBPIXEL_Y {
                    let py = f32x4::splat(y as f32 + oy);
                    let py_y0 = py - y0_v;
                    let t = ((px_x0 * vx_v + py_y0 * vy_v) * inv_len2).simd_clamp(zero, one);
                    let dx = px - (x0_v + t * vx_v);
                    let dy = py - (y0_v + t * vy_v);
                    let mask = (dx * dx + dy * dy).simd_le(half2);
                    hits += mask.to_bitmask().count_ones();
                }
                if hits > 0 {
                    self.blend_pixel(x, y, color, hits as f32 * INV_SAMPLES);
                }
            }
        }
    }

    /// Fill an antialiased triangle using `f32x4` SIMD 4×4 supersampled edge functions.
    pub fn fill_triangle(&mut self, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), color: u32) {
        if !p0.0.is_finite()
            || !p0.1.is_finite()
            || !p1.0.is_finite()
            || !p1.1.is_finite()
            || !p2.0.is_finite()
            || !p2.1.is_finite()
        {
            return;
        }
        let area = (p2.0 - p0.0) * (p1.1 - p0.1) - (p2.1 - p0.1) * (p1.0 - p0.0);
        if area == 0.0 {
            return;
        }
        let sign = f32x4::splat(if area >= 0.0 { 1.0 } else { -1.0 });
        let zero = f32x4::splat(0.0);

        let e0_dx = f32x4::splat(p1.1 - p0.1);
        let e0_dy = f32x4::splat(p1.0 - p0.0);
        let e1_dx = f32x4::splat(p2.1 - p1.1);
        let e1_dy = f32x4::splat(p2.0 - p1.0);
        let e2_dx = f32x4::splat(p0.1 - p2.1);
        let e2_dy = f32x4::splat(p0.0 - p2.0);
        let p0x = f32x4::splat(p0.0);
        let p0y = f32x4::splat(p0.1);
        let p1x = f32x4::splat(p1.0);
        let p1y = f32x4::splat(p1.1);
        let p2x = f32x4::splat(p2.0);
        let p2y = f32x4::splat(p2.1);

        let min_x = p0.0.min(p1.0).min(p2.0);
        let max_x = p0.0.max(p1.0).max(p2.0);
        let min_y = p0.1.min(p1.1).min(p2.1);
        let max_y = p0.1.max(p1.1).max(p2.1);
        let (x_start, x_end) = Self::bbox_range(min_x, max_x, self.width);
        let (y_start, y_end) = Self::bbox_range(min_y, max_y, self.height);

        for y in y_start..y_end {
            for x in x_start..x_end {
                let px = f32x4::splat(x as f32) + SUBPIXEL_OFFSETS;
                let mut hits = 0u32;
                for &oy in &SUBPIXEL_Y {
                    let py = f32x4::splat(y as f32 + oy);
                    let e0 = ((px - p0x) * e0_dx - (py - p0y) * e0_dy) * sign;
                    let e1 = ((px - p1x) * e1_dx - (py - p1y) * e1_dy) * sign;
                    let e2 = ((px - p2x) * e2_dx - (py - p2y) * e2_dy) * sign;
                    let mask = e0.simd_ge(zero) & e1.simd_ge(zero) & e2.simd_ge(zero);
                    hits += mask.to_bitmask().count_ones();
                }
                if hits > 0 {
                    self.blend_pixel(x, y, color, hits as f32 * INV_SAMPLES);
                }
            }
        }
    }

    /// Render a 6px-tall horizontal Haiku `BSlider` bar matching
    /// `HaikuControlLook::DrawSliderBar` & `_DrawRoundBarCorner`:
    /// 3 concentric vertical-gradient ellipses at left (`x=0..5`) and right
    /// (`x=w-6..w-1`) caps (`edge` -> `frame` -> `fill`) joined by 6 straight
    /// horizontal rows in the middle (`x=3..w-4`), vectorized with `f32x4` SIMD.
    pub fn draw_slider_pill_bar(
        &mut self,
        right_rows: [u32; 6],
        left_fill: Option<([u32; 6], f32)>,
    ) {
        let w = self.width as f32;
        let fill_split = left_fill.map(|(_, sx)| sx).unwrap_or(0.0);
        let left_rows = left_fill.map(|(r, _)| r).unwrap_or(right_rows);

        let paint_cap = |canvas: &mut Self, cx: f32, is_left: bool, rows: [u32; 6]| {
            let x_start = if is_left {
                0u32
            } else {
                (cx.floor() as u32).min(canvas.width)
            };
            let x_end = if is_left {
                (cx.ceil() as u32).min(canvas.width)
            } else {
                canvas.width
            };
            let sign = if is_left { 1.0f32 } else { -1.0f32 };
            let layers = [
                (cx, 3.0f32, 3.0f32, 3.0f32, rows[0], rows[5]),
                (cx + 0.5 * sign, 3.0f32, 2.5f32, 2.0f32, rows[1], rows[4]),
                (cx + 1.0 * sign, 3.0f32, 2.0f32, 1.0f32, rows[2], rows[3]),
            ];
            let one = f32x4::splat(1.0);
            for (lcx, lcy, rx, ry, top_c, bot_c) in layers {
                let tr = ((top_c >> 16) & 0xff) as f32;
                let tg = ((top_c >> 8) & 0xff) as f32;
                let tb = (top_c & 0xff) as f32;
                let br = ((bot_c >> 16) & 0xff) as f32;
                let bg = ((bot_c >> 8) & 0xff) as f32;
                let bb = (bot_c & 0xff) as f32;
                let y_min = lcy - ry;
                let y_span = (2.0 * ry).max(1e-4);
                let lcx_v = f32x4::splat(lcx);
                let inv_rx = f32x4::splat(1.0 / rx);
                let inv_ry = 1.0 / ry;
                for y in 0..canvas.height {
                    let t = (((y as f32 + 0.5) - y_min) / y_span).clamp(0.0, 1.0);
                    let r = (tr + (br - tr) * t + 0.5).clamp(0.0, 255.0) as u32;
                    let g = (tg + (bg - tg) * t + 0.5).clamp(0.0, 255.0) as u32;
                    let b = (tb + (bb - tb) * t + 0.5).clamp(0.0, 255.0) as u32;
                    let col = (r << 16) | (g << 8) | b;
                    let mut ny2 = [0.0f32; 4];
                    for (i, &oy) in SUBPIXEL_Y.iter().enumerate() {
                        let ny = (y as f32 + oy - lcy) * inv_ry;
                        ny2[i] = ny * ny;
                    }
                    for x in x_start..x_end {
                        let nx = (f32x4::splat(x as f32) + SUBPIXEL_OFFSETS - lcx_v) * inv_rx;
                        let nx2 = nx * nx;
                        let mut hits = 0u32;
                        for &ny2_s in &ny2 {
                            let mask = (nx2 + f32x4::splat(ny2_s)).simd_le(one);
                            hits += mask.to_bitmask().count_ones();
                        }
                        if hits > 0 {
                            canvas.blend_pixel(x, y, col, hits as f32 * INV_SAMPLES);
                        }
                    }
                }
            }
        };

        // 1. Left & right 3-layer concentric rounded caps
        paint_cap(self, 3.0, true, left_rows);
        paint_cap(self, (w - 3.0).max(3.0), false, right_rows);

        // 2. Straight middle bar (x = 3 .. w - 3)
        let mid_start = 3u32.min(self.width);
        let mid_end = self.width.saturating_sub(3).max(mid_start);
        for y in 0..self.height.min(6) {
            let rc = right_rows[y as usize];
            let lc = left_rows[y as usize];
            for x in mid_start..mid_end {
                let col = if (x as f32) < fill_split { lc } else { rc };
                self.blend_pixel(x, y, col, 1.0);
            }
        }
    }

    /// Convert to a GPUI `RenderImage` (BGRA byte order expected by `gpui-renku`)
    /// using `u8x16` SIMD `simd_swizzle!` (4 pixels / 16 bytes per vector op).
    pub fn into_render_image(self) -> Arc<RenderImage> {
        let bgra = rgba_to_bgra_bytes(&self.pixels);
        let img = RgbaImage::from_raw(self.width, self.height, bgra)
            .expect("AaCanvas dimensions always match pixel buffer");
        Arc::new(RenderImage::new(smallvec![Frame::new(img)]))
    }
}

/// Converts packed RGBA pixels to BGRA bytes 4 pixels (16 bytes) at a time
/// using safe portable `u8x16` SIMD `simd_swizzle!`.
pub fn rgba_to_bgra_bytes(pixels: &[[u8; 4]]) -> Vec<u8> {
    let mut bgra = Vec::with_capacity(pixels.len().saturating_mul(4));
    let (chunks, rem) = pixels.as_chunks::<4>();
    for chunk in chunks {
        let flat = u8x16::from_array([
            chunk[0][0], chunk[0][1], chunk[0][2], chunk[0][3],
            chunk[1][0], chunk[1][1], chunk[1][2], chunk[1][3],
            chunk[2][0], chunk[2][1], chunk[2][2], chunk[2][3],
            chunk[3][0], chunk[3][1], chunk[3][2], chunk[3][3],
        ]);
        let swizzled = simd_swizzle!(
            flat,
            [2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15]
        );
        bgra.extend_from_slice(swizzled.as_array());
    }
    for &[r, g, b, a] in rem {
        bgra.extend_from_slice(&[b, g, r, a]);
    }
    bgra
}

/// Computes a collision-resistant 64-bit cache key for a tagged widget sprite
/// parameter tuple instead of ad-hoc XOR bit-packing.
pub fn aa_cache_key<T: Hash>(tag: u32, payload: &T) -> u64 {
    let mut hasher = DefaultHasher::new();
    tag.hash(&mut hasher);
    payload.hash(&mut hasher);
    hasher.finish()
}

/// Owned, bounded GPUI `Global` cache for antialiased widget sprites. Prefer
/// storing this as a GPUI `Global` (`cx.global_mut::<AaImageCache>()`) or on a
/// view rather than using process-global mutexes, and flush `take_evicted()`
/// through `window.drop_image(...)` to reclaim atlas tiles cleanly.
#[derive(Default)]
pub struct AaImageCache {
    entries: HashMap<u64, Arc<RenderImage>>,
    evicted: Vec<Arc<RenderImage>>,
}

impl gpui::Global for AaImageCache {}

impl AaImageCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get_or_build<F>(&mut self, key: u64, build: F) -> Arc<RenderImage>
    where
        F: FnOnce() -> AaCanvas,
    {
        if let Some(img) = self.entries.get(&key) {
            return img.clone();
        }
        let img = build().into_render_image();
        if self.entries.len() >= MAX_AA_CACHE_ENTRIES {
            self.evicted.extend(self.entries.drain().map(|(_, v)| v));
        }
        self.entries.insert(key, img.clone());
        img
    }

    pub fn take_evicted(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.evicted)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

const MAX_PENDING_EVICTED_AA_IMAGES: usize = MAX_AA_CACHE_ENTRIES * 2;

#[derive(Default)]
struct GlobalAaCache {
    entries: HashMap<u64, Arc<RenderImage>>,
    evicted: Vec<Arc<RenderImage>>,
}

fn aa_cache() -> &'static Mutex<GlobalAaCache> {
    static CACHE: OnceLock<Mutex<GlobalAaCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(GlobalAaCache::default()))
}

/// Drains sprites evicted from the global AA cache so windows can release their
/// GPU atlas tiles via `window.drop_image(...)` (`renku_kit::flush_evicted_kit_images`).
pub fn drain_evicted_aa_images() -> Vec<Arc<RenderImage>> {
    let mut guard = aa_cache().lock().unwrap_or_else(|e| e.into_inner());
    std::mem::take(&mut guard.evicted)
}

/// Bounded global cache for pure-Rust antialiased widget sprites keyed by
/// deterministic parameters. Builds sprites outside the mutex lock, recovers
/// cleanly if a previous builder panicked, and retains evicted handles until
/// drained by `drain_evicted_aa_images()` / `flush_evicted_kit_images()`.
pub fn cached_aa_image<F>(key: u64, build: F) -> Arc<RenderImage>
where
    F: FnOnce() -> AaCanvas,
{
    let cache = aa_cache();
    {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(img) = guard.entries.get(&key) {
            return img.clone();
        }
    }
    let img = build().into_render_image();
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if guard.entries.len() >= MAX_AA_CACHE_ENTRIES {
        let mut drained: Vec<Arc<RenderImage>> = guard.entries.drain().map(|(_, v)| v).collect();
        if guard.evicted.len().saturating_add(drained.len()) > MAX_PENDING_EVICTED_AA_IMAGES {
            guard.evicted.clear();
        }
        guard.evicted.append(&mut drained);
    }
    guard.entries.entry(key).or_insert_with(|| img.clone()).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aa_line_produces_smooth_intermediate_edge_coverage() {
        let mut canvas = AaCanvas::new(16, 16, 0xffffff, 255);
        canvas.stroke_line(2.0, 2.0, 14.0, 14.0, 2.2, 0x1b528c);

        // Center pixel on the diagonal must be fully covered (exact mark color)
        let center = canvas.pixel(8, 8);
        assert_eq!([center[0], center[1], center[2]], [0x1b, 0x52, 0x8c]);

        // Adjacent edge pixel must be smoothly antialiased (between mark and white)
        let edge = canvas.pixel(8, 6);
        assert!(edge[0] > 0x1b && edge[0] < 0xff, "expected AA edge, got {:?}", edge);
    }

    #[test]
    fn aa_circle_and_triangle_render_smooth_coverage() {
        let mut circle = AaCanvas::new(20, 20, 0xd8d8d8, 255);
        circle.fill_circle(10.0, 10.0, 7.5, 0xffffff);
        circle.stroke_circle_directional(10.0, 10.0, 7.5, 8.6, 0x828282, 0x8f8f8f);
        assert_eq!(circle.pixel(10, 10), [255, 255, 255, 255]);
        let rim = circle.pixel(10, 2);
        assert!(rim[0] < 255 && rim[0] > 0x60, "expected smooth rim, got {:?}", rim);

        let mut tri = AaCanvas::new(9, 5, 0x000000, 0);
        tri.fill_triangle((0.5, 0.5), (8.5, 0.5), (4.5, 4.5), 0x4d4d4d);
        assert!(tri.pixel(4, 2)[3] == 255);
        assert!(tri.pixel(2, 3)[3] < 255);
    }

    #[test]
    fn aa_canvas_handles_empty_stops_and_oob_pixel_without_panicking() {
        let mut canvas = AaCanvas::new(12, 12, 0xd8d8d8, 255);
        canvas.fill_circle_vertical_gradient(6.0, 6.0, 4.0, &[]);
        assert_eq!(canvas.pixel(999, 999), [0, 0, 0, 0]);
    }

    #[test]
    fn aa_canvas_bounds_zero_and_oversized_dimensions() {
        let tiny = AaCanvas::new(0, 0, 0x000000, 0);
        assert!(tiny.width >= 1 && tiny.height >= 1);
        let _img = tiny.into_render_image();

        let huge = AaCanvas::new(100_000, 100_000, 0x000000, 0);
        assert!(huge.width <= MAX_AA_CANVAS_DIM && huge.height <= MAX_AA_CANVAS_DIM);
    }

    #[test]
    fn cached_aa_image_enforces_entry_cap_and_distinct_keys() {
        assert_ne!(
            aa_cache_key(1, &(300u32, 0x112233u32)),
            aa_cache_key(1, &(300u32, 0x112234u32))
        );
        let _ = drain_evicted_aa_images();
        for i in 0..(MAX_AA_CACHE_ENTRIES + 32) {
            let k = aa_cache_key(0x5445_5354, &(i as u64));
            let _ = cached_aa_image(k, || AaCanvas::new(2, 2, 0xffffff, 255));
        }
        let len = aa_cache().lock().unwrap_or_else(|e| e.into_inner()).entries.len();
        assert!(
            len <= MAX_AA_CACHE_ENTRIES,
            "cache exceeded cap: {len} > {MAX_AA_CACHE_ENTRIES}"
        );
        let evicted = drain_evicted_aa_images();
        assert!(
            !evicted.is_empty(),
            "overflowing cached_aa_image must queue evicted handles for GPU atlas drop"
        );
        assert!(drain_evicted_aa_images().is_empty());

        // Owned AaImageCache also tracks evictions cleanly
        let mut owned = AaImageCache::new();
        assert!(owned.is_empty());
        for i in 0..(MAX_AA_CACHE_ENTRIES + 4) {
            let _ = owned.get_or_build(i as u64, || AaCanvas::new(2, 2, 0xffffff, 255));
        }
        assert!(owned.len() <= MAX_AA_CACHE_ENTRIES);
        assert_eq!(owned.take_evicted().len(), MAX_AA_CACHE_ENTRIES);
        assert!(owned.take_evicted().is_empty());
    }

    #[test]
    fn simd_rgba_to_bgra_matches_scalar_for_aligned_and_tail_lengths() {
        for count in [0usize, 1, 3, 4, 5, 7, 15, 16, 17, 63] {
            let pixels: Vec<[u8; 4]> = (0..count)
                .map(|i| {
                    [
                        (i * 3) as u8,
                        (i * 5 + 1) as u8,
                        (i * 7 + 2) as u8,
                        (255 - i) as u8,
                    ]
                })
                .collect();
            let simd_out = rgba_to_bgra_bytes(&pixels);
            let mut scalar_out = Vec::with_capacity(count * 4);
            for &[r, g, b, a] in &pixels {
                scalar_out.extend_from_slice(&[b, g, r, a]);
            }
            assert_eq!(simd_out, scalar_out, "mismatch for count={count}");
        }
    }

    #[test]
    fn slider_pill_bar_renders_rounded_caps_and_colored_fill_split() {
        let mut c = AaCanvas::new(40, 6, 0xd8d8d8, 255);
        let right = [0xc8c8c8, 0x5c5c5c, 0xb6b6b6, 0xc6c6c6, 0x6e6e6e, 0xe5e5e5];
        let left = [0xc8c8c8, 0x194b7f, 0x2c86e5, 0x45a0ff, 0x1e5a99, 0xe5e5e5];
        c.draw_slider_pill_bar(right, Some((left, 20.0)));

        // Left of split (x=10) uses left_rows; right of split (x=30) uses right_rows
        assert_eq!(c.pixel(10, 2), [0x2c, 0x86, 0xe5, 255]);
        assert_eq!(c.pixel(30, 2), [0xb6, 0xb6, 0xb6, 255]);
        // Extreme outer corner pixel (0,0) is outside the rounded pill ellipse
        assert_eq!(c.pixel(0, 0), [0xd8, 0xd8, 0xd8, 255]);
        assert_eq!(c.pixel(39, 5), [0xd8, 0xd8, 0xd8, 255]);
    }

    #[test]
    fn fill_circle_vertical_gradient_applies_stops_and_clips_outside_radius() {
        let mut c = AaCanvas::new(20, 20, 0x101010, 255);
        c.fill_circle_vertical_gradient(10.0, 10.0, 6.0, &[(0xff0000, 0.0), (0x0000ff, 255.0)]);
        // Top of circle interior is red-dominant, bottom is blue-dominant
        let top = c.pixel(10, 5);
        let bot = c.pixel(10, 14);
        assert!(top[0] > top[2], "expected red-dominant top, got {:?}", top);
        assert!(bot[2] > bot[0], "expected blue-dominant bottom, got {:?}", bot);
        // Corner well outside circle remains untouched background
        assert_eq!(c.pixel(0, 0), [0x10, 0x10, 0x10, 255]);
        // Non-positive radius is a safe no-op
        c.fill_circle(10.0, 10.0, -3.0, 0x00ff00);
        c.fill_circle_vertical_gradient(10.0, 10.0, 0.0, &[(0x00ff00, 0.0)]);
        assert_eq!(c.pixel(0, 0), [0x10, 0x10, 0x10, 255]);
    }

    #[test]
    fn stroke_circle_directional_gradients_from_tl_to_br_and_ignores_invalid_radii() {
        let mut c = AaCanvas::new(20, 20, 0xd8d8d8, 255);
        c.stroke_circle_directional(10.0, 10.0, 6.0, 8.0, 0x000000, 0xffffff);
        let tl = c.pixel(5, 5);
        let br = c.pixel(14, 14);
        assert!(tl[0] < br[0], "expected TL darker than BR: tl={:?} br={:?}", tl, br);
        // Invalid r_outer < r_inner is a no-op
        let before = c.pixel(10, 10);
        c.stroke_circle_directional(10.0, 10.0, 8.0, 4.0, 0xff0000, 0x00ff00);
        assert_eq!(c.pixel(10, 10), before);
    }

    #[test]
    fn fill_triangle_matches_cw_and_ccw_winding_and_handles_degenerate() {
        let mut cw = AaCanvas::new(12, 12, 0x000000, 0);
        cw.fill_triangle((1.0, 1.0), (11.0, 1.0), (6.0, 11.0), 0x336699);
        let mut ccw = AaCanvas::new(12, 12, 0x000000, 0);
        ccw.fill_triangle((1.0, 1.0), (6.0, 11.0), (11.0, 1.0), 0x336699);
        for y in 0..12 {
            for x in 0..12 {
                assert_eq!(cw.pixel(x, y), ccw.pixel(x, y), "winding diff at ({x},{y})");
            }
        }
        // Degenerate collinear triangle never panics
        let mut deg = AaCanvas::new(8, 8, 0x000000, 0);
        deg.fill_triangle((1.0, 1.0), (4.0, 4.0), (7.0, 7.0), 0xffffff);
    }

    #[test]
    fn stroke_line_handles_zero_length_dot_and_out_of_bounds_endpoints() {
        let mut c = AaCanvas::new(12, 12, 0xffffff, 255);
        c.stroke_line(6.0, 6.0, 6.0, 6.0, 3.0, 0x000000);
        assert_eq!(c.pixel(6, 6), [0, 0, 0, 255]);
        assert_eq!(c.pixel(0, 0), [255, 255, 255, 255]);

        // Clipped endpoints outside canvas never panic
        c.stroke_line(-20.0, -20.0, 40.0, 40.0, 2.0, 0xff0000);
        assert_eq!(c.pixel(0, 0)[0], 255);
    }

    #[test]
    fn aa_rasterizers_handle_negative_width_negative_r_inner_and_non_finite_inputs() {
        // Negative line width must be a no-op (not draw via (-w)^2 > 0)
        let mut line_c = AaCanvas::new(12, 12, 0xffffff, 255);
        line_c.stroke_line(2.0, 6.0, 10.0, 6.0, -1.5, 0x000000);
        assert_eq!(line_c.pixel(6, 6), [255, 255, 255, 255]);

        // Negative r_inner clamps to 0.0 (filled disc, not a hole from (-6)^2 = 36)
        let mut ring_c = AaCanvas::new(20, 20, 0xffffff, 255);
        ring_c.stroke_circle_directional(10.0, 10.0, -6.0, 8.0, 0x000000, 0x000000);
        assert_eq!(ring_c.pixel(10, 10), [0, 0, 0, 255]);

        // Non-finite coords/radii must be safe no-ops
        let mut nan_c = AaCanvas::new(12, 12, 0xd8d8d8, 255);
        nan_c.fill_circle(f32::NAN, 6.0, 4.0, 0x000000);
        nan_c.stroke_line(0.0, 0.0, f32::INFINITY, 6.0, 2.0, 0x000000);
        nan_c.fill_triangle((f32::NAN, 0.0), (5.0, 0.0), (2.0, 5.0), 0x000000);
        assert_eq!(nan_c.pixel(6, 6), [0xd8, 0xd8, 0xd8, 255]);
    }
}

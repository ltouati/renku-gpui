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
use std::sync::{Arc, Mutex, OnceLock};

const SS: usize = 4; // 4x4 = 16 subpixel samples per pixel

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
        let idx = (y * self.width + x) as usize;
        let dst = self.pixels[idx];
        if dst[3] == 0 {
            self.pixels[idx] = [
                sr as u8,
                sg as u8,
                sb as u8,
                (cov * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8,
            ];
        } else {
            let inv = 1.0 - cov;
            let r = (sr * cov + dst[0] as f32 * inv + 0.5).floor().clamp(0.0, 255.0) as u8;
            let g = (sg * cov + dst[1] as f32 * inv + 0.5).floor().clamp(0.0, 255.0) as u8;
            let b = (sb * cov + dst[2] as f32 * inv + 0.5).floor().clamp(0.0, 255.0) as u8;
            let a = (255.0 * cov + dst[3] as f32 * inv + 0.5)
                .floor()
                .clamp(0.0, 255.0) as u8;
            self.pixels[idx] = [r, g, b, a];
        }
    }

    /// Fill a circle with a vertical Haiku gradient (`Painter::_MakeGradient` rows)
    /// spanning `[grad_y0..=grad_y1]` using 4×4 supersampled circular coverage.
    pub fn fill_circle_vertical_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        stops: &[(u32, f32)],
    ) {
        let y0 = (cy - radius).floor().max(0.0) as usize;
        let y1 = (cy + radius).ceil().min(self.height as f32) as usize;
        let span = y1.saturating_sub(y0).max(1);
        let rows = haiku_vertical_gradient(stops, span);
        if rows.is_empty() {
            return;
        }
        let r2 = radius * radius;
        for y in 0..self.height {
            let row_idx = (y as usize).saturating_sub(y0).min(rows.len() - 1);
            let row_col = rows[row_idx];
            for x in 0..self.width {
                let mut hits = 0u32;
                for sy in 0..SS {
                    let py = y as f32 + (sy as f32 + 0.5) / SS as f32 - cy;
                    for sx in 0..SS {
                        let px = x as f32 + (sx as f32 + 0.5) / SS as f32 - cx;
                        if px * px + py * py <= r2 {
                            hits += 1;
                        }
                    }
                }
                if hits > 0 {
                    self.blend_pixel(x, y, row_col, hits as f32 / (SS * SS) as f32);
                }
            }
        }
    }

    /// Fill a solid antialiased circle using 4×4 supersampling.
    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: u32) {
        let r2 = radius * radius;
        for y in 0..self.height {
            for x in 0..self.width {
                let mut hits = 0u32;
                for sy in 0..SS {
                    let py = y as f32 + (sy as f32 + 0.5) / SS as f32 - cy;
                    for sx in 0..SS {
                        let px = x as f32 + (sx as f32 + 0.5) / SS as f32 - cx;
                        if px * px + py * py <= r2 {
                            hits += 1;
                        }
                    }
                }
                if hits > 0 {
                    self.blend_pixel(x, y, color, hits as f32 / (SS * SS) as f32);
                }
            }
        }
    }

    /// Stroke a directional 2-tone antialiased circular ring (`tl_color` along
    /// top-left normal, `br_color` along bottom-right normal) matching Haiku's
    /// `HaikuControlLook::DrawRadioButton`.
    pub fn stroke_circle_directional(
        &mut self,
        cx: f32,
        cy: f32,
        r_inner: f32,
        r_outer: f32,
        tl_color: u32,
        br_color: u32,
    ) {
        let r_in2 = r_inner * r_inner;
        let r_out2 = r_outer * r_outer;
        let tlr = ((tl_color >> 16) & 0xff) as f32;
        let tlg = ((tl_color >> 8) & 0xff) as f32;
        let tlb = (tl_color & 0xff) as f32;
        let brr = ((br_color >> 16) & 0xff) as f32;
        let brg = ((br_color >> 8) & 0xff) as f32;
        let brb = (br_color & 0xff) as f32;

        for y in 0..self.height {
            for x in 0..self.width {
                let mut hits = 0u32;
                let mut t_sum = 0.0f32;
                for sy in 0..SS {
                    let dy = y as f32 + (sy as f32 + 0.5) / SS as f32 - cy;
                    for sx in 0..SS {
                        let dx = x as f32 + (sx as f32 + 0.5) / SS as f32 - cx;
                        let d2 = dx * dx + dy * dy;
                        if d2 >= r_in2 && d2 <= r_out2 {
                            hits += 1;
                            // Project onto diagonal (-1,-1) -> (+1,+1)
                            let d = d2.sqrt().max(1e-4);
                            let diag = ((dx + dy) / (d * std::f32::consts::SQRT_2)) * 0.5 + 0.5;
                            t_sum += diag.clamp(0.0, 1.0);
                        }
                    }
                }
                if hits > 0 {
                    let t = t_sum / hits as f32;
                    let r = (tlr + (brr - tlr) * t + 0.5).floor().clamp(0.0, 255.0) as u32;
                    let g = (tlg + (brg - tlg) * t + 0.5).floor().clamp(0.0, 255.0) as u32;
                    let b = (tlb + (brb - tlb) * t + 0.5).floor().clamp(0.0, 255.0) as u32;
                    let col = (r << 16) | (g << 8) | b;
                    self.blend_pixel(x, y, col, hits as f32 / (SS * SS) as f32);
                }
            }
        }
    }

    /// Draw an antialiased line segment with rounded caps using 4×4 supersampling.
    pub fn stroke_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: u32) {
        let half = width * 0.5;
        let half2 = half * half;
        let vx = x1 - x0;
        let vy = y1 - y0;
        let len2 = (vx * vx + vy * vy).max(1e-6);

        for y in 0..self.height {
            for x in 0..self.width {
                let mut hits = 0u32;
                for sy in 0..SS {
                    let py = y as f32 + (sy as f32 + 0.5) / SS as f32;
                    for sx in 0..SS {
                        let px = x as f32 + (sx as f32 + 0.5) / SS as f32;
                        let t = (((px - x0) * vx + (py - y0) * vy) / len2).clamp(0.0, 1.0);
                        let dx = px - (x0 + t * vx);
                        let dy = py - (y0 + t * vy);
                        if dx * dx + dy * dy <= half2 {
                            hits += 1;
                        }
                    }
                }
                if hits > 0 {
                    self.blend_pixel(x, y, color, hits as f32 / (SS * SS) as f32);
                }
            }
        }
    }

    /// Fill an antialiased triangle using 4×4 supersampled edge functions.
    pub fn fill_triangle(&mut self, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), color: u32) {
        let edge = |a: (f32, f32), b: (f32, f32), p: (f32, f32)| -> f32 {
            (p.0 - a.0) * (b.1 - a.1) - (p.1 - a.1) * (b.0 - a.0)
        };
        let area = edge(p0, p1, p2);
        let sign = if area >= 0.0 { 1.0 } else { -1.0 };

        for y in 0..self.height {
            for x in 0..self.width {
                let mut hits = 0u32;
                for sy in 0..SS {
                    let py = y as f32 + (sy as f32 + 0.5) / SS as f32;
                    for sx in 0..SS {
                        let px = x as f32 + (sx as f32 + 0.5) / SS as f32;
                        let e0 = edge(p0, p1, (px, py)) * sign;
                        let e1 = edge(p1, p2, (px, py)) * sign;
                        let e2 = edge(p2, p0, (px, py)) * sign;
                        if e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0 {
                            hits += 1;
                        }
                    }
                }
                if hits > 0 {
                    self.blend_pixel(x, y, color, hits as f32 / (SS * SS) as f32);
                }
            }
        }
    }

    /// Render a 6px-tall horizontal Haiku `BSlider` bar matching
    /// `HaikuControlLook::DrawSliderBar` & `_DrawRoundBarCorner`:
    /// 3 concentric vertical-gradient ellipses at left (`x=0..5`) and right
    /// (`x=w-6..w-1`) caps (`edge` -> `frame` -> `fill`) joined by 6 straight
    /// horizontal rows in the middle (`x=3..w-4`).
    pub fn draw_slider_pill_bar(
        &mut self,
        right_rows: [u32; 6],
        left_fill: Option<([u32; 6], f32)>,
    ) {
        let w = self.width as f32;
        let fill_split = left_fill.map(|(_, sx)| sx).unwrap_or(0.0);
        let left_rows = left_fill.map(|(r, _)| r).unwrap_or(right_rows);

        // Helper: paint 3 concentric Haiku _DrawRoundBarCorner ellipses inside
        // a 6x6 corner rect (clipped to left half x < cx or right half x > cx).
        let paint_cap = |canvas: &mut Self, cx: f32, is_left: bool, rows: [u32; 6]| {
            let x_start = if is_left { 0u32 } else { (cx.floor() as u32).min(canvas.width) };
            let x_end = if is_left {
                (cx.ceil() as u32).min(canvas.width)
            } else {
                canvas.width
            };
            // Exact _DrawRoundBarCorner 3 concentric ellipses:
            // Layer 0 (edge):  (cx, 3.0), rx=3.0, ry=3.0, grad rows[0] -> rows[5]
            // Layer 1 (frame): left: (cx+0.5, 3.0) rx=2.5, ry=2.0; right: (cx-0.5, 3.0) rx=2.5, ry=2.0
            // Layer 2 (fill):  left: (cx+1.0, 3.0) rx=2.0, ry=1.0; right: (cx-1.0, 3.0) rx=2.0, ry=1.0
            let sign = if is_left { 1.0f32 } else { -1.0f32 };
            let layers = [
                (cx, 3.0f32, 3.0f32, 3.0f32, rows[0], rows[5]),
                (cx + 0.5 * sign, 3.0f32, 2.5f32, 2.0f32, rows[1], rows[4]),
                (cx + 1.0 * sign, 3.0f32, 2.0f32, 1.0f32, rows[2], rows[3]),
            ];
            for (lcx, lcy, rx, ry, top_c, bot_c) in layers {
                let tr = ((top_c >> 16) & 0xff) as f32;
                let tg = ((top_c >> 8) & 0xff) as f32;
                let tb = (top_c & 0xff) as f32;
                let br = ((bot_c >> 16) & 0xff) as f32;
                let bg = ((bot_c >> 8) & 0xff) as f32;
                let bb = (bot_c & 0xff) as f32;
                let y_min = lcy - ry;
                let y_span = (2.0 * ry).max(1e-4);
                for y in 0..canvas.height {
                    let t = (((y as f32 + 0.5) - y_min) / y_span).clamp(0.0, 1.0);
                    let r = (tr + (br - tr) * t + 0.5).floor().clamp(0.0, 255.0) as u32;
                    let g = (tg + (bg - tg) * t + 0.5).floor().clamp(0.0, 255.0) as u32;
                    let b = (tb + (bb - tb) * t + 0.5).floor().clamp(0.0, 255.0) as u32;
                    let col = (r << 16) | (g << 8) | b;
                    for x in x_start..x_end {
                        let mut hits = 0u32;
                        for sy in 0..SS {
                            let py = y as f32 + (sy as f32 + 0.5) / SS as f32;
                            let ny = (py - lcy) / ry;
                            for sx in 0..SS {
                                let px = x as f32 + (sx as f32 + 0.5) / SS as f32;
                                let nx = (px - lcx) / rx;
                                if nx * nx + ny * ny <= 1.0 {
                                    hits += 1;
                                }
                            }
                        }
                        if hits > 0 {
                            canvas.blend_pixel(x, y, col, hits as f32 / (SS * SS) as f32);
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

    /// Convert to a GPUI `RenderImage` (BGRA byte order expected by `gpui-renku`).
    pub fn into_render_image(self) -> Arc<RenderImage> {
        let byte_len = (self.width as usize)
            .saturating_mul(self.height as usize)
            .saturating_mul(4);
        let mut bgra = Vec::with_capacity(byte_len);
        for [r, g, b, a] in self.pixels {
            bgra.push(b);
            bgra.push(g);
            bgra.push(r);
            bgra.push(a);
        }
        let img = RgbaImage::from_raw(self.width, self.height, bgra)
            .expect("AaCanvas dimensions always match pixel buffer");
        Arc::new(RenderImage::new(smallvec![Frame::new(img)]))
    }
}

/// Computes a collision-resistant 64-bit cache key for a tagged widget sprite
/// parameter tuple instead of ad-hoc XOR bit-packing.
pub fn aa_cache_key<T: Hash>(tag: u32, payload: &T) -> u64 {
    let mut hasher = DefaultHasher::new();
    tag.hash(&mut hasher);
    payload.hash(&mut hasher);
    hasher.finish()
}

fn aa_cache() -> &'static Mutex<HashMap<u64, Arc<RenderImage>>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, Arc<RenderImage>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Bounded global cache for pure-Rust antialiased widget sprites keyed by
/// deterministic parameters. Builds sprites outside the mutex lock and recovers
/// cleanly if a previous builder panicked.
pub fn cached_aa_image<F>(key: u64, build: F) -> Arc<RenderImage>
where
    F: FnOnce() -> AaCanvas,
{
    let cache = aa_cache();
    {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(img) = guard.get(&key) {
            return img.clone();
        }
    }
    let img = build().into_render_image();
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() >= MAX_AA_CACHE_ENTRIES {
        guard.clear();
    }
    guard.entry(key).or_insert_with(|| img.clone()).clone()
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
        for i in 0..(MAX_AA_CACHE_ENTRIES + 32) {
            let k = aa_cache_key(0x5445_5354, &(i as u64));
            let _ = cached_aa_image(k, || AaCanvas::new(2, 2, 0xffffff, 255));
        }
        let len = aa_cache().lock().unwrap_or_else(|e| e.into_inner()).len();
        assert!(
            len <= MAX_AA_CACHE_ENTRIES,
            "cache exceeded cap: {len} > {MAX_AA_CACHE_ENTRIES}"
        );
    }
}

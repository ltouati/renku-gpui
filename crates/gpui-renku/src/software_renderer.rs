// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Fast CPU software rasterizer for `gpui::Scene` primitives on RenkuOS.
//!
//! Renders the exact same `GpuQuad`, `MonochromeSprite`, and `PolychromeSprite`
//! primitives and z-ordered `DrawBatch` stream as `RenkuBladeRenderer`, writing
//! directly into a BGRA8 framebuffer for `RenkuSurfaceView::PresentBGRA`.
//!
//! Designed for always-resident lightweight desktop shell surfaces such as
//! `RenkuDeskbar` (`2048×44` bar + `324×430` popovers), achieving sub-millisecond
//! frame times with zero Vulkan/Venus `gpu_microvm` wakeups and zero permanent
//! `app_server` `AS_SET_3D_OVERLAY` underlay overhead on the desktop.

#![forbid(unsafe_code)]

use crate::atlas::{ATLAS_DIM, MAX_POLY_PAGES, RenkuAtlas};
use crate::renderer::{
    DrawBatch, GpuQuad, GpuSprite, SceneFrameScratch, TextRenderConfig, clamp_render_dim,
    is_opaque_fullscreen_backdrop,
};
use gpui::Scene;

#[inline]
fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Bit-exact rounded division by 255 for `0..=65025` with zero hardware division.
#[inline]
fn div255(v: u32) -> u8 {
    let t = v + 128;
    ((t + (t >> 8)) >> 8) as u8
}

/// Standard Porter-Duff `SRC_OVER` straight-alpha compositing of `src` over `dst`.
#[inline]
fn composite_src_over(dst: [f32; 4], src: [f32; 4], coverage: f32) -> [f32; 4] {
    let sa = (src[3] * coverage).clamp(0.0, 1.0);
    if sa <= 0.0 {
        return dst;
    }
    let da = dst[3].clamp(0.0, 1.0);
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-4 {
        return [0.0; 4];
    }
    let inv = da * (1.0 - sa);
    [
        (src[0] * sa + dst[0] * inv) / out_a,
        (src[1] * sa + dst[1] * inv) / out_a,
        (src[2] * sa + dst[2] * inv) / out_a,
        out_a,
    ]
}

#[inline]
fn blend_pixel_bgra(dst: &mut [u8], sb: u8, sg: u8, sr: u8, sa: u8) {
    if sa == 0 {
        return;
    }
    if sa == 255 {
        dst[0] = sb;
        dst[1] = sg;
        dst[2] = sr;
        dst[3] = 255;
        return;
    }
    let da = dst[3];
    if da == 255 {
        let a = u32::from(sa);
        let inv = 255 - a;
        dst[0] = div255(u32::from(sb) * a + u32::from(dst[0]) * inv);
        dst[1] = div255(u32::from(sg) * a + u32::from(dst[1]) * inv);
        dst[2] = div255(u32::from(sr) * a + u32::from(dst[2]) * inv);
        dst[3] = 255;
        return;
    }
    if da == 0 {
        dst[0] = sb;
        dst[1] = sg;
        dst[2] = sr;
        dst[3] = sa;
        return;
    }
    // Straight-alpha Porter-Duff SRC_OVER onto a partially transparent destination.
    let sa32 = u32::from(sa);
    let da32 = u32::from(da);
    let da_rem = (da32 * (255 - sa32) + 127) / 255;
    let out_a = (sa32 + da_rem).min(255);
    if out_a == 0 {
        dst[0] = 0;
        dst[1] = 0;
        dst[2] = 0;
        dst[3] = 0;
        return;
    }
    let half = out_a / 2;
    dst[0] = ((u32::from(sb) * sa32 + u32::from(dst[0]) * da_rem + half) / out_a).min(255) as u8;
    dst[1] = ((u32::from(sg) * sa32 + u32::from(dst[1]) * da_rem + half) / out_a).min(255) as u8;
    dst[2] = ((u32::from(sr) * sa32 + u32::from(dst[2]) * da_rem + half) / out_a).min(255) as u8;
    dst[3] = out_a as u8;
}

#[inline]
fn fill_span_bgra(row: &mut [u8], x0: usize, x1: usize, bgra: [u8; 4]) {
    if x0 >= x1 {
        return;
    }
    let slice = &mut row[x0 * 4..x1 * 4];
    if bgra[3] == 255 {
        for px in slice.as_chunks_mut::<4>().0 {
            px[0] = bgra[0];
            px[1] = bgra[1];
            px[2] = bgra[2];
            px[3] = 255;
        }
    } else if bgra[3] > 0 {
        let a = u32::from(bgra[3]);
        let inv = 255 - a;
        let sb = u32::from(bgra[0]) * a;
        let sg = u32::from(bgra[1]) * a;
        let sr = u32::from(bgra[2]) * a;
        for px in slice.as_chunks_mut::<4>().0 {
            if px[3] == 255 {
                px[0] = div255(sb + u32::from(px[0]) * inv);
                px[1] = div255(sg + u32::from(px[1]) * inv);
                px[2] = div255(sr + u32::from(px[2]) * inv);
                px[3] = 255;
            } else {
                blend_pixel_bgra(px, bgra[0], bgra[1], bgra[2], bgra[3]);
            }
        }
    }
}

#[inline]
fn sdf_rounded_rect(px: f32, py: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = px.abs() - hx + r;
    let qy = py.abs() - hy + r;
    let mx = qx.max(0.0);
    let my = qy.max(0.0);
    (mx * mx + my * my).sqrt() + qx.max(qy).min(0.0) - r
}

#[inline]
fn clip_bounds(bounds: [f32; 4], clip: [f32; 4], w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    if !bounds.iter().chain(clip.iter()).all(|v| v.is_finite()) {
        return None;
    }
    let min_x = bounds[0].max(clip[0]).max(0.0);
    let min_y = bounds[1].max(clip[1]).max(0.0);
    let max_x = (bounds[0] + bounds[2])
        .min(clip[0] + clip[2])
        .min(w as f32);
    let max_y = (bounds[1] + bounds[3])
        .min(clip[1] + clip[3])
        .min(h as f32);
    if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
        return None;
    }
    if min_x >= max_x || min_y >= max_y {
        return None;
    }
    let x0 = (min_x - 0.5).ceil().max(0.0) as u32;
    let y0 = (min_y - 0.5).ceil().max(0.0) as u32;
    let x1 = ((max_x - 0.5).ceil().max(0.0) as u32).min(w);
    let y1 = ((max_y - 0.5).ceil().max(0.0) as u32).min(h);
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    Some((x0, y0, x1, y1))
}

const GAMMA_LUT_SLOTS: usize = 8;

struct GammaLutCache {
    entries: [(u32, u32, [u8; 256]); GAMMA_LUT_SLOTS],
    next_evict: usize,
}

impl GammaLutCache {
    fn new() -> Self {
        Self {
            entries: [(u32::MAX, u32::MAX, [0u8; 256]); GAMMA_LUT_SLOTS],
            next_evict: 0,
        }
    }

    fn get(&mut self, gamma: f32, alpha: f32) -> &[u8; 256] {
        let gb = gamma.to_bits();
        let ab = alpha.to_bits();
        if let Some(idx) = self
            .entries
            .iter()
            .position(|(g, a, _)| *g == gb && *a == ab)
        {
            return &self.entries[idx].2;
        }
        let slot_idx = self.next_evict % GAMMA_LUT_SLOTS;
        self.next_evict = (slot_idx + 1) % GAMMA_LUT_SLOTS;
        let a = alpha.clamp(0.0, 1.0);
        let entry = &mut self.entries[slot_idx];
        entry.0 = gb;
        entry.1 = ab;
        entry.2[0] = 0;
        for (cov, slot) in entry.2.iter_mut().enumerate().skip(1) {
            let c = (cov as f32) / 255.0;
            *slot = to_u8(c.powf(gamma) * a);
        }
        &self.entries[slot_idx].2
    }
}

pub struct RenkuSoftwareRenderer {
    width: u32,
    height: u32,
    bytes_per_row: u32,
    pixels: Vec<u8>,
    text_config: TextRenderConfig,
    transparent: bool,
    trace_gpu: bool,
    gamma_cache: GammaLutCache,
    scratch: SceneFrameScratch,
}

impl RenkuSoftwareRenderer {
    pub fn new(width: u32, height: u32) -> Self {
        let w = clamp_render_dim(width);
        let h = clamp_render_dim(height);
        let bytes_per_row = w * 4;
        let len = (bytes_per_row as usize).saturating_mul(h as usize);
        let trace_gpu = std::env::var_os("RENKU_GPU_TRACE").is_some();
        Self {
            width: w,
            height: h,
            bytes_per_row,
            pixels: vec![0u8; len],
            text_config: TextRenderConfig::default(),
            transparent: false,
            trace_gpu,
            gamma_cache: GammaLutCache::new(),
            scratch: SceneFrameScratch::new(),
        }
    }

    pub fn set_transparent(&mut self, transparent: bool) {
        self.transparent = transparent;
    }

    pub fn is_transparent(&self) -> bool {
        self.transparent
    }

    pub fn device_name(&self) -> String {
        "RenkuOS Software 2D (CPU)".to_string()
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn bytes_per_row(&self) -> u32 {
        self.bytes_per_row
    }

    pub fn set_text_config(&mut self, config: TextRenderConfig) {
        self.text_config = config;
    }

    pub fn text_config(&self) -> TextRenderConfig {
        self.text_config
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let w = clamp_render_dim(width);
        let h = clamp_render_dim(height);
        if w == self.width && h == self.height {
            return;
        }
        self.width = w;
        self.height = h;
        self.bytes_per_row = w * 4;
        let len = (self.bytes_per_row as usize).saturating_mul(h as usize);
        self.pixels.resize(len, 0);
    }

    pub fn cached_readback_bytes(&self) -> &[u8] {
        &self.pixels
    }

    pub fn draw_scene(&mut self, scene: &Scene, atlas: &RenkuAtlas) -> &[u8] {
        let _ = self.draw_scene_for_present(scene, atlas, false);
        &self.pixels
    }

    pub fn draw_scene_for_present(
        &mut self,
        scene: &Scene,
        atlas: &RenkuAtlas,
        _skip_readback: bool,
    ) -> (Option<u32>, bool) {
        let t0 = std::time::Instant::now();

        let max_page_idx = atlas
            .poly_page_count()
            .clamp(1, MAX_POLY_PAGES)
            .saturating_sub(1);
        self.scratch.prepare(
            scene,
            self.text_config.snap_to_pixels,
            max_page_idx,
            None,
        );
        let batch_count = self.scratch.draw_batches.len();

        let fast_opaque_backdrop = !self.transparent
            && matches!(
                self.scratch.draw_batches.first(),
                Some(DrawBatch::Quads { start: 0, count }) if *count >= 1
            )
            && self
                .scratch
                .quads
                .first()
                .is_some_and(|q| is_opaque_fullscreen_backdrop(q, self.width, self.height));

        if fast_opaque_backdrop {
            let bg = self.scratch.quads[0].bg_rgba;
            let fill = [to_u8(bg[2]), to_u8(bg[1]), to_u8(bg[0]), 255];
            for px in self.pixels.as_chunks_mut::<4>().0 {
                *px = fill;
            }
        } else {
            let clear = if self.transparent {
                [0, 0, 0, 0]
            } else {
                [0, 0, 0, 255]
            };
            for px in self.pixels.as_chunks_mut::<4>().0 {
                *px = clear;
            }
        }

        let w = self.width;
        let h = self.height;
        let stride = self.bytes_per_row as usize;
        let gamma_dark = self.text_config.gamma_dark;
        let gamma_light = self.text_config.gamma_light;

        let pixels = &mut self.pixels;
        let gamma_cache = &mut self.gamma_cache;
        let scratch = &self.scratch;
        for (batch_idx, &batch) in scratch.draw_batches.iter().enumerate() {
            match batch {
                DrawBatch::Quads {
                    mut start,
                    mut count,
                } => {
                    if batch_idx == 0 && fast_opaque_backdrop {
                        start = 1;
                        count -= 1;
                    }
                    let end = (start + count) as usize;
                    for q in &scratch.quads[start as usize..end] {
                        draw_quad(pixels, w, h, stride, q);
                    }
                }
                DrawBatch::Poly { page, start, count } => {
                    let end = (start + count) as usize;
                    atlas.with_poly_page_pixels(page, |atlas_bgra| {
                        for s in &scratch.poly_sprites[start as usize..end] {
                            draw_poly_sprite(pixels, w, h, stride, s, atlas_bgra);
                        }
                    });
                }
                DrawBatch::Sprites { start, count } => {
                    let end = (start + count) as usize;
                    atlas.with_mono_pixels(|atlas_r8| {
                        for s in &scratch.sprites[start as usize..end] {
                            draw_mono_sprite(
                                pixels,
                                w,
                                h,
                                stride,
                                s,
                                atlas_r8,
                                gamma_dark,
                                gamma_light,
                                gamma_cache,
                            );
                        }
                    });
                }
            }
        }

        if self.trace_gpu {
            eprintln!(
                "  [cpu-trace] {}x{} q={} s={} p={} batches={} fast_bg={} tot={:.2}ms",
                self.width,
                self.height,
                self.scratch.quads.len(),
                self.scratch.sprites.len(),
                self.scratch.poly_sprites.len(),
                batch_count,
                fast_opaque_backdrop,
                t0.elapsed().as_secs_f64() * 1000.0,
            );
        }

        (None, true)
    }
}

fn draw_quad(pixels: &mut [u8], w: u32, h: u32, stride: usize, q: &GpuQuad) {
    let Some((x0, y0, x1, y1)) = clip_bounds(q.bounds, q.clip, w, h) else {
        return;
    };
    let max_r = q.radii[0].max(q.radii[1]).max(q.radii[2]).max(q.radii[3]);
    let has_border = q.border_rgba[3] > 0.0
        && (q.borders[0] > 0.0 || q.borders[1] > 0.0 || q.borders[2] > 0.0 || q.borders[3] > 0.0);

    let bg = [
        to_u8(q.bg_rgba[2]),
        to_u8(q.bg_rgba[1]),
        to_u8(q.bg_rgba[0]),
        to_u8(q.bg_rgba[3]),
    ];

    if max_r <= 0.0 && !has_border {
        if bg[3] == 0 {
            return;
        }
        for y in y0..y1 {
            let row = &mut pixels[y as usize * stride..(y as usize + 1) * stride];
            fill_span_bgra(row, x0 as usize, x1 as usize, bg);
        }
        return;
    }

    // Fast exact per-edge bordered unrounded rectangle (e.g. Deskbar top/bottom separator)
    if max_r <= 0.0 && has_border {
        let bt = q.borders[0].max(0.0);
        let br = q.borders[1].max(0.0);
        let bb = q.borders[2].max(0.0);
        let bl = q.borders[3].max(0.0);
        let bdr_c = composite_src_over(q.bg_rgba, q.border_rgba, 1.0);
        let bdr = [
            to_u8(bdr_c[2]),
            to_u8(bdr_c[1]),
            to_u8(bdr_c[0]),
            to_u8(bdr_c[3]),
        ];

        let qx0 = q.bounds[0];
        let qy0 = q.bounds[1];
        let qx1 = q.bounds[0] + q.bounds[2];
        let qy1 = q.bounds[1] + q.bounds[3];
        let ix0 = ((qx0 + bl - 0.5).ceil().max(x0 as f32) as u32).min(x1);
        let ix1 = ((qx1 - br - 0.5).ceil().max(ix0 as f32) as u32).min(x1);

        for y in y0..y1 {
            let cy = y as f32 + 0.5;
            let row = &mut pixels[y as usize * stride..(y as usize + 1) * stride];
            if cy < qy0 + bt || cy >= qy1 - bb {
                fill_span_bgra(row, x0 as usize, x1 as usize, bdr);
            } else {
                fill_span_bgra(row, x0 as usize, ix0 as usize, bdr);
                fill_span_bgra(row, ix0 as usize, ix1 as usize, bg);
                fill_span_bgra(row, ix1 as usize, x1 as usize, bdr);
            }
        }
        return;
    }

    // Rounded rectangle (with optional border) using exact QUAD_WGSL SDF math
    // plus horizontal interior span fast path to skip sqrt on flat centers.
    let hx = q.bounds[2] * 0.5;
    let hy = q.bounds[3] * 0.5;
    let max_b = q.borders[0]
        .max(q.borders[1])
        .max(q.borders[2])
        .max(q.borders[3]);
    let border_active = max_b > 0.0 && q.border_rgba[3] > 0.0;
    let min_half = hx.min(hy);
    let r_tl = q.radii[0].min(min_half);
    let r_tr = q.radii[1].min(min_half);
    let r_br = q.radii[2].min(min_half);
    let r_bl = q.radii[3].min(min_half);
    let pad = if border_active { max_b + 1.5 } else { 1.5 };
    let top_flat = r_tl.max(r_tr).max(pad);
    let bot_flat = r_bl.max(r_br).max(pad);

    for y in y0..y1 {
        let local_y = (y as f32 + 0.5) - q.bounds[1];
        let py = local_y - hy;
        let row = &mut pixels[y as usize * stride..(y as usize + 1) * stride];

        // Interior fast span when strictly between top/bottom corner curves
        let (flat_x0, flat_x1) = if local_y >= top_flat && local_y <= q.bounds[3] - bot_flat {
            let lx0 = ((q.bounds[0] + pad).ceil().max(x0 as f32) as u32).min(x1);
            let lx1 = ((q.bounds[0] + q.bounds[2] - pad).floor().max(lx0 as f32) as u32).min(x1);
            (lx0, lx1)
        } else {
            (x0, x0)
        };

        let eval_px = |row: &mut [u8], x: u32| {
            let local_x = (x as f32 + 0.5) - q.bounds[0];
            let px = local_x - hx;
            let r = if px > 0.0 && py <= 0.0 {
                r_tr
            } else if px > 0.0 && py > 0.0 {
                r_br
            } else if px <= 0.0 && py > 0.0 {
                r_bl
            } else {
                r_tl
            };
            let d_outer = sdf_rounded_rect(px, py, hx, hy, r);
            let alpha_outer = (0.5 - d_outer).clamp(0.0, 1.0);
            if alpha_outer <= 0.001 {
                return;
            }
            let mut col = q.bg_rgba;
            if border_active {
                let ihx = (hx - max_b).max(0.0);
                let ihy = (hy - max_b).max(0.0);
                let d_inner = sdf_rounded_rect(px, py, ihx, ihy, (r - max_b).max(0.0));
                let edge_cov = (d_inner + 0.5).clamp(0.0, 1.0);
                if edge_cov > 0.0 {
                    col = composite_src_over(col, q.border_rgba, edge_cov);
                }
            }
            let out_a = to_u8(col[3] * alpha_outer);
            let off = x as usize * 4;
            blend_pixel_bgra(
                &mut row[off..off + 4],
                to_u8(col[2]),
                to_u8(col[1]),
                to_u8(col[0]),
                out_a,
            );
        };

        if flat_x1 > flat_x0 {
            for x in x0..flat_x0 {
                eval_px(row, x);
            }
            fill_span_bgra(row, flat_x0 as usize, flat_x1 as usize, bg);
            for x in flat_x1..x1 {
                eval_px(row, x);
            }
        } else {
            for x in x0..x1 {
                eval_px(row, x);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_mono_sprite(
    pixels: &mut [u8],
    w: u32,
    h: u32,
    stride: usize,
    s: &GpuSprite,
    atlas_r8: &[u8],
    gamma_dark: f32,
    gamma_light: f32,
    gamma_cache: &mut GammaLutCache,
) {
    if !s.uv_bounds.iter().all(|v| v.is_finite())
        || s.bounds[2] <= 0.0
        || s.bounds[3] <= 0.0
        || s.color_rgba[3] <= 0.001
    {
        return;
    }
    let Some((x0, y0, x1, y1)) = clip_bounds(s.bounds, s.clip, w, h) else {
        return;
    };
    let sr = to_u8(s.color_rgba[0]);
    let sg = to_u8(s.color_rgba[1]);
    let sb = to_u8(s.color_rgba[2]);
    let lum = 0.299 * s.color_rgba[0] + 0.587 * s.color_rgba[1] + 0.114 * s.color_rgba[2];
    let gamma = gamma_dark + (gamma_light - gamma_dark) * lum;
    let lut = gamma_cache.get(gamma, s.color_rgba[3]);

    let atlas_dim = ATLAS_DIM as usize;
    let inv_bw = 1.0 / s.bounds[2].max(1e-5);
    let inv_bh = 1.0 / s.bounds[3].max(1e-5);
    let is_one_to_one =
        (s.bounds[2] - s.uv_bounds[2]).abs() < 0.01 && (s.bounds[3] - s.uv_bounds[3]).abs() < 0.01;

    if is_one_to_one {
        let bx0 = s.bounds[0].round() as i64;
        let by0 = s.bounds[1].round() as i64;
        let ux0 = s.uv_bounds[0].round() as i64;
        let uy0 = s.uv_bounds[1].round() as i64;
        for y in y0..y1 {
            let ay = uy0.saturating_add(i64::from(y).saturating_sub(by0));
            if ay < 0 || ay >= i64::from(ATLAS_DIM) {
                continue;
            }
            let a_row = &atlas_r8[ay as usize * atlas_dim..];
            let dst_row = &mut pixels[y as usize * stride..(y as usize + 1) * stride];
            for x in x0..x1 {
                let ax = ux0.saturating_add(i64::from(x).saturating_sub(bx0));
                if ax < 0 || ax >= i64::from(ATLAS_DIM) {
                    continue;
                }
                let cov = a_row[ax as usize];
                if cov == 0 {
                    continue;
                }
                let a = lut[cov as usize];
                let off = x as usize * 4;
                blend_pixel_bgra(&mut dst_row[off..off + 4], sb, sg, sr, a);
            }
        }
        return;
    }

    for y in y0..y1 {
        let fy = ((y as f32 + 0.5) - s.bounds[1]) * inv_bh;
        let ay = ((s.uv_bounds[1] + fy * s.uv_bounds[3]).floor() as i32)
            .clamp(0, (ATLAS_DIM - 1) as i32) as usize;
        let a_row = &atlas_r8[ay * atlas_dim..];
        let dst_row = &mut pixels[y as usize * stride..(y as usize + 1) * stride];
        for x in x0..x1 {
            let fx = ((x as f32 + 0.5) - s.bounds[0]) * inv_bw;
            let ax = ((s.uv_bounds[0] + fx * s.uv_bounds[2]).floor() as i32)
                .clamp(0, (ATLAS_DIM - 1) as i32) as usize;
            let cov = a_row[ax];
            if cov == 0 {
                continue;
            }
            let a = lut[cov as usize];
            let off = x as usize * 4;
            blend_pixel_bgra(&mut dst_row[off..off + 4], sb, sg, sr, a);
        }
    }
}

fn draw_poly_sprite(
    pixels: &mut [u8],
    w: u32,
    h: u32,
    stride: usize,
    s: &GpuSprite,
    atlas_bgra: &[u8],
) {
    let opacity = if s.color_rgba[3].is_finite() {
        s.color_rgba[3].clamp(0.0, 1.0)
    } else {
        return;
    };
    if !s.uv_bounds.iter().all(|v| v.is_finite())
        || s.bounds[2] <= 0.0
        || s.bounds[3] <= 0.0
        || opacity <= 0.002
    {
        return;
    }
    let Some((x0, y0, x1, y1)) = clip_bounds(s.bounds, s.clip, w, h) else {
        return;
    };
    let atlas_stride = (ATLAS_DIM as usize) * 4;
    let op_u32 = u32::from(to_u8(opacity));
    let is_one_to_one =
        (s.bounds[2] - s.uv_bounds[2]).abs() < 0.01 && (s.bounds[3] - s.uv_bounds[3]).abs() < 0.01;

    if is_one_to_one {
        let bx0 = s.bounds[0].round() as i64;
        let by0 = s.bounds[1].round() as i64;
        let ux0 = s.uv_bounds[0].round() as i64;
        let uy0 = s.uv_bounds[1].round() as i64;
        for y in y0..y1 {
            let ay = uy0.saturating_add(i64::from(y).saturating_sub(by0));
            if ay < 0 || ay >= i64::from(ATLAS_DIM) {
                continue;
            }
            let src_row = &atlas_bgra[ay as usize * atlas_stride..];
            let dst_row = &mut pixels[y as usize * stride..(y as usize + 1) * stride];
            for x in x0..x1 {
                let ax = ux0.saturating_add(i64::from(x).saturating_sub(bx0));
                if ax < 0 || ax >= i64::from(ATLAS_DIM) {
                    continue;
                }
                let so = ax as usize * 4;
                let raw_a = src_row[so + 3];
                if raw_a == 0 {
                    continue;
                }
                let a = if op_u32 == 255 {
                    raw_a
                } else {
                    div255(u32::from(raw_a) * op_u32)
                };
                let off = x as usize * 4;
                blend_pixel_bgra(
                    &mut dst_row[off..off + 4],
                    src_row[so],
                    src_row[so + 1],
                    src_row[so + 2],
                    a,
                );
            }
        }
        return;
    }

    // Smooth bilinear sampling clamped strictly to tile UV bounds (prevents atlas bleed)
    let inv_bw = 1.0 / s.bounds[2].max(1e-5);
    let inv_bh = 1.0 / s.bounds[3].max(1e-5);
    let u_min = s.uv_bounds[0].clamp(0.0, (ATLAS_DIM - 1) as f32);
    let v_min = s.uv_bounds[1].clamp(0.0, (ATLAS_DIM - 1) as f32);
    let u_max = (s.uv_bounds[0] + s.uv_bounds[2] - 1.0).clamp(u_min, (ATLAS_DIM - 1) as f32);
    let v_max = (s.uv_bounds[1] + s.uv_bounds[3] - 1.0).clamp(v_min, (ATLAS_DIM - 1) as f32);

    for y in y0..y1 {
        let fy = ((y as f32 + 0.5) - s.bounds[1]) * inv_bh;
        let v = (s.uv_bounds[1] + fy * s.uv_bounds[3] - 0.5).clamp(v_min, v_max);
        let iy0 = v.floor() as usize;
        let iy1 = (iy0 + 1).min(v_max.ceil() as usize).min((ATLAS_DIM - 1) as usize);
        let wy1 = ((v - iy0 as f32) * 256.0) as u32;
        let wy0 = 256 - wy1;
        let row0 = &atlas_bgra[iy0 * atlas_stride..];
        let row1 = &atlas_bgra[iy1 * atlas_stride..];
        let dst_row = &mut pixels[y as usize * stride..(y as usize + 1) * stride];

        for x in x0..x1 {
            let fx = ((x as f32 + 0.5) - s.bounds[0]) * inv_bw;
            let u = (s.uv_bounds[0] + fx * s.uv_bounds[2] - 0.5).clamp(u_min, u_max);
            let ix0 = u.floor() as usize;
            let ix1 = (ix0 + 1).min(u_max.ceil() as usize).min((ATLAS_DIM - 1) as usize);
            let wx1 = ((u - ix0 as f32) * 256.0) as u32;
            let wx0 = 256 - wx1;

            let w00 = wx0 * wy0;
            let w10 = wx1 * wy0;
            let w01 = wx0 * wy1;
            let w11 = wx1 * wy1;

            let o0 = ix0 * 4;
            let o1 = ix1 * 4;
            let sample = |ch: usize| -> u8 {
                ((u32::from(row0[o0 + ch]) * w00
                    + u32::from(row0[o1 + ch]) * w10
                    + u32::from(row1[o0 + ch]) * w01
                    + u32::from(row1[o1 + ch]) * w11
                    + 32768)
                    >> 16) as u8
            };
            let raw_a = sample(3);
            if raw_a == 0 {
                continue;
            }
            let a = if op_u32 == 255 {
                raw_a
            } else {
                div255(u32::from(raw_a) * op_u32)
            };
            let off = x as usize * 4;
            blend_pixel_bgra(
                &mut dst_row[off..off + 4],
                sample(0),
                sample(1),
                sample(2),
                a,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        AtlasKey, AtlasTextureId, AtlasTextureKind, AtlasTile, Bounds, ContentMask, Corners,
        DevicePixels, Edges, Hsla, MonochromeSprite, PlatformAtlas, Point, PolychromeSprite, Quad,
        ScaledPixels, Size, TileId, TransformationMatrix,
    };
    use std::borrow::Cow;

    fn px_at(buf: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
        let off = ((y * w + x) * 4) as usize;
        [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]
    }

    #[test]
    fn div255_is_bit_exact_for_all_8bit_products() {
        for a in 0..=255u32 {
            for b in 0..=255u32 {
                let prod = a * b;
                let exact = ((prod + 127) / 255) as u8;
                let fast = div255(prod);
                assert!(
                    fast.abs_diff(exact) <= 1,
                    "a={a} b={b} exact={exact} fast={fast}"
                );
            }
        }
        assert_eq!(div255(0), 0);
        assert_eq!(div255(255 * 255), 255);
    }

    #[test]
    fn renders_opaque_backdrop_clipped_translucent_and_rounded_bordered_quads() {
        let atlas = RenkuAtlas::new();
        let mut r = RenkuSoftwareRenderer::new(64, 32);
        let mut scene = Scene::default();

        // Fullscreen opaque backdrop #1A2B3C -> BGRA [0x3C, 0x2B, 0x1A, 0xFF]
        scene.quads.push(Quad {
            order: 1,
            bounds: Bounds {
                origin: Point {
                    x: ScaledPixels(0.0),
                    y: ScaledPixels(0.0),
                },
                size: Size {
                    width: ScaledPixels(64.0),
                    height: ScaledPixels(32.0),
                },
            },
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: Point {
                        x: ScaledPixels(0.0),
                        y: ScaledPixels(0.0),
                    },
                    size: Size {
                        width: ScaledPixels(64.0),
                        height: ScaledPixels(32.0),
                    },
                },
            },
            background: gpui::rgb(0x1A2B3C).into(),
            border_color: Hsla::transparent_black(),
            corner_radii: Corners::default(),
            border_widths: Edges::default(),
            border_style: Default::default(),
        });

        // Rounded red card at (10, 4, 24, 20) with 6px radius & gold border
        scene.quads.push(Quad {
            order: 2,
            bounds: Bounds {
                origin: Point {
                    x: ScaledPixels(10.0),
                    y: ScaledPixels(4.0),
                },
                size: Size {
                    width: ScaledPixels(24.0),
                    height: ScaledPixels(20.0),
                },
            },
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: Point {
                        x: ScaledPixels(0.0),
                        y: ScaledPixels(0.0),
                    },
                    size: Size {
                        width: ScaledPixels(64.0),
                        height: ScaledPixels(32.0),
                    },
                },
            },
            background: gpui::rgb(0xFF0000).into(),
            border_color: gpui::rgb(0xFFCB00).into(),
            corner_radii: Corners::all(ScaledPixels(6.0)),
            border_widths: Edges::all(ScaledPixels(1.0)),
            border_style: Default::default(),
        });

        let buf = r.draw_scene(&scene, &atlas);
        // Backdrop outside card
        assert_eq!(px_at(buf, 64, 2, 2), [0x3C, 0x2B, 0x1A, 0xFF]);
        // Rounded outer corner (10, 4) stays backdrop (carved out by r=6px)
        assert_eq!(px_at(buf, 64, 10, 4), [0x3C, 0x2B, 0x1A, 0xFF]);
        // Card center (22, 14) is pure red [0x00, 0x00, 0xFF, 0xFF]
        assert_eq!(px_at(buf, 64, 22, 14), [0x00, 0x00, 0xFF, 0xFF]);
        // Top border center (22, 4) has high red+green (gold border)
        let bpx = px_at(buf, 64, 22, 4);
        assert!(bpx[2] > 200 && bpx[1] > 150, "expected gold border, got {bpx:?}");
    }

    #[test]
    fn renders_monochrome_glyph_and_polychrome_icon_in_strict_z_order() {
        let atlas = RenkuAtlas::new();
        let glyph_key = AtlasKey::from(gpui::RenderGlyphParams {
            font_id: gpui::FontId(0),
            glyph_id: gpui::GlyphId(1),
            font_size: gpui::px(14.0),
            subpixel_variant: Point::default(),
            scale_factor: 1.0,
            is_emoji: false,
            subpixel_rendering: false,
            dilation: 0,
        });
        let glyph_tile = atlas
            .get_or_insert_with(glyph_key, &mut || {
                Ok(Some((
                    Size {
                        width: DevicePixels(4),
                        height: DevicePixels(4),
                    },
                    Cow::Owned(vec![255u8; 16]),
                )))
            })
            .unwrap()
            .unwrap();

        let img_key = AtlasKey::from(gpui::RenderImageParams {
            image_id: gpui::ImageId(42),
            frame_index: 0,
        });
        let mut poly_data = vec![0u8; 4 * 4 * 4];
        for px in poly_data.as_chunks_mut::<4>().0 {
            *px = [0x00, 0xFF, 0x00, 0xFF]; // opaque green BGRA
        }
        let poly_tile = atlas
            .get_or_insert_with(img_key, &mut || {
                Ok(Some((
                    Size {
                        width: DevicePixels(4),
                        height: DevicePixels(4),
                    },
                    Cow::Borrowed(&poly_data),
                )))
            })
            .unwrap()
            .unwrap();

        let mut scene = Scene::default();
        let full_mask = ContentMask {
            bounds: Bounds {
                origin: Point {
                    x: ScaledPixels(0.0),
                    y: ScaledPixels(0.0),
                },
                size: Size {
                    width: ScaledPixels(32.0),
                    height: ScaledPixels(32.0),
                },
            },
        };
        // Order 10: green polychrome icon at (4, 4, 8, 8) (2x scaled bilinear!)
        scene.polychrome_sprites.push(PolychromeSprite {
            order: 10,
            pad: 0,
            tile: poly_tile,
            bounds: Bounds {
                origin: Point {
                    x: ScaledPixels(4.0),
                    y: ScaledPixels(4.0),
                },
                size: Size {
                    width: ScaledPixels(8.0),
                    height: ScaledPixels(8.0),
                },
            },
            content_mask: full_mask,
            corner_radii: Corners::default(),
            grayscale: false.into(),
            opacity: 1.0,
        });
        // Order 20: white glyph overlapping right half at (8, 4, 4, 4) -> must appear ON TOP
        scene.monochrome_sprites.push(MonochromeSprite {
            order: 20,
            animation: Default::default(),
            tile: glyph_tile,
            bounds: Bounds {
                origin: Point {
                    x: ScaledPixels(8.0),
                    y: ScaledPixels(4.0),
                },
                size: Size {
                    width: ScaledPixels(4.0),
                    height: ScaledPixels(4.0),
                },
            },
            content_mask: full_mask,
            color: gpui::rgb(0xFFFFFF).into(),
            transformation: TransformationMatrix::unit(),
        });

        let mut r = RenkuSoftwareRenderer::new(32, 32);
        let buf = r.draw_scene(&scene, &atlas);
        // Non-overlapped icon pixel (5, 5) is pure green
        assert_eq!(px_at(buf, 32, 5, 5), [0x00, 0xFF, 0x00, 0xFF]);
        // Overlapped glyph pixel (9, 5) is pure white (higher z-order)
        assert_eq!(px_at(buf, 32, 9, 5), [0xFF, 0xFF, 0xFF, 0xFF]);

        // Resize updates dimensions cleanly without panics
        r.resize(48, 16);
        assert_eq!((r.width(), r.height(), r.bytes_per_row()), (48, 16, 48 * 4));
    }

    #[test]
    fn handles_invalid_and_clipped_sprites_without_panicking() {
        let atlas = RenkuAtlas::new();
        let mut r = RenkuSoftwareRenderer::new(16, 16);
        let mut scene = Scene::default();
        scene.polychrome_sprites.push(PolychromeSprite {
            order: 1,
            pad: 0,
            tile: AtlasTile {
                texture_id: AtlasTextureId {
                    index: 99, // out of range page
                    kind: AtlasTextureKind::Polychrome,
                },
                tile_id: TileId(1),
                padding: 0,
                bounds: Bounds {
                    origin: Point {
                        x: DevicePixels(0),
                        y: DevicePixels(0),
                    },
                    size: Size {
                        width: DevicePixels(4),
                        height: DevicePixels(4),
                    },
                },
            },
            bounds: Bounds {
                origin: Point {
                    x: ScaledPixels(-10.0),
                    y: ScaledPixels(-10.0),
                },
                size: Size {
                    width: ScaledPixels(4.0),
                    height: ScaledPixels(4.0),
                },
            },
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: Point {
                        x: ScaledPixels(0.0),
                        y: ScaledPixels(0.0),
                    },
                    size: Size {
                        width: ScaledPixels(16.0),
                        height: ScaledPixels(16.0),
                    },
                },
            },
            corner_radii: Corners::default(),
            grayscale: false.into(),
            opacity: 1.0,
        });
        let (tok, did_rb) = r.draw_scene_for_present(&scene, &atlas, true);
        assert_eq!(tok, None);
        assert!(did_rb);
    }

    #[test]
    fn handles_nan_uv_and_extreme_scroll_offsets_and_exact_div255_rounding() {
        for v in 0..=65025u32 {
            let expected = ((v + 127) / 255) as u8;
            assert_eq!(div255(v), expected, "mismatch for v={v}");
        }
        // Semi-transparent white border over transparent background must preserve RGB=1.0
        let c = composite_src_over([0.0, 0.0, 0.0, 0.0], [1.0, 1.0, 1.0, 0.25], 1.0);
        assert!((c[0] - 1.0).abs() < 1e-4 && (c[3] - 0.25).abs() < 1e-4);

        let mut pixels = vec![0u8; 16 * 16 * 4];
        let atlas_bgra = vec![255u8; (ATLAS_DIM as usize) * (ATLAS_DIM as usize) * 4];
        let nan_sprite = GpuSprite {
            bounds: [0.0, 0.0, 8.0, 8.0],
            clip: [0.0, 0.0, 16.0, 16.0],
            uv_bounds: [f32::NAN, 0.0, 4.0, 4.0],
            color_rgba: [1.0, 1.0, 1.0, 1.0],
        };
        draw_poly_sprite(&mut pixels, 16, 16, 64, &nan_sprite, &atlas_bgra);

        let extreme_sprite = GpuSprite {
            bounds: [0.0, i32::MIN as f32, 8.0, 8.0],
            clip: [0.0, 0.0, 16.0, 16.0],
            uv_bounds: [0.0, 0.0, 8.0, 8.0],
            color_rgba: [1.0, 1.0, 1.0, 1.0],
        };
        draw_poly_sprite(&mut pixels, 16, 16, 64, &extreme_sprite, &atlas_bgra);
    }

    #[test]
    fn transparent_surface_keeps_rounded_outer_corners_clear_without_dark_fringe() {
        let atlas = RenkuAtlas::new();
        let mut r = RenkuSoftwareRenderer::new(64, 48);
        r.set_transparent(true);
        let mut scene = Scene::default();

        // Rounded translucent light pill covering full bounds (like RenkuCapture HUD bar).
        scene.quads.push(Quad {
            order: 1,
            bounds: Bounds {
                origin: Point {
                    x: ScaledPixels(0.0),
                    y: ScaledPixels(0.0),
                },
                size: Size {
                    width: ScaledPixels(64.0),
                    height: ScaledPixels(48.0),
                },
            },
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: Point {
                        x: ScaledPixels(0.0),
                        y: ScaledPixels(0.0),
                    },
                    size: Size {
                        width: ScaledPixels(64.0),
                        height: ScaledPixels(48.0),
                    },
                },
            },
            background: gpui::rgba(0xf9fafbf6).into(),
            border_color: Hsla::transparent_black(),
            corner_radii: Corners::all(ScaledPixels(14.0)),
            border_widths: Edges::default(),
            border_style: Default::default(),
        });

        let buf = r.draw_scene(&scene, &atlas);
        // All 4 outer corners outside the 14px radius MUST be fully transparent (alpha = 0).
        assert_eq!(px_at(buf, 64, 0, 0), [0, 0, 0, 0]);
        assert_eq!(px_at(buf, 64, 63, 0), [0, 0, 0, 0]);
        assert_eq!(px_at(buf, 64, 0, 47), [0, 0, 0, 0]);
        assert_eq!(px_at(buf, 64, 63, 47), [0, 0, 0, 0]);

        // Interior preserves translucent straight RGB and alpha (~0xf6 = 246).
        let center = px_at(buf, 64, 32, 24);
        assert!(center[0] > 240 && center[1] > 240 && center[2] > 240);
        assert!(center[3].abs_diff(0xf6) <= 1, "center alpha={}", center[3]);

        // Every anti-aliased edge pixel (0 < alpha < 245) must keep bright straight RGB
        // rather than premultiplied darkening against black.
        let mut saw_aa_edge = false;
        for y in 0..16 {
            for x in 0..16 {
                let p = px_at(buf, 64, x, y);
                if p[3] > 0 && p[3] < 240 {
                    saw_aa_edge = true;
                    assert!(
                        p[0] > 235 && p[1] > 235 && p[2] > 235,
                        "dark fringe on transparent rounded edge at ({x},{y}): {p:?}"
                    );
                }
            }
        }
        assert!(saw_aa_edge, "expected anti-aliased edge pixels on rounded corner");
    }

    #[test]
    fn renders_scene_underlines_and_strikethroughs_in_z_order() {
        let atlas = RenkuAtlas::new();
        let mut r = RenkuSoftwareRenderer::new(64, 32);
        let mut scene = Scene::default();

        // White opaque backdrop (order 1)
        scene.quads.push(Quad {
            order: 1,
            bounds: Bounds {
                origin: Point {
                    x: ScaledPixels(0.0),
                    y: ScaledPixels(0.0),
                },
                size: Size {
                    width: ScaledPixels(64.0),
                    height: ScaledPixels(32.0),
                },
            },
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: Point {
                        x: ScaledPixels(0.0),
                        y: ScaledPixels(0.0),
                    },
                    size: Size {
                        width: ScaledPixels(64.0),
                        height: ScaledPixels(32.0),
                    },
                },
            },
            background: gpui::rgb(0xffffff).into(),
            border_color: Hsla::transparent_black(),
            corner_radii: Corners::default(),
            border_widths: Edges::default(),
            border_style: Default::default(),
        });

        // Crimson strikethrough/underline primitive clipped to x=[8..40) (order 5)
        scene.underlines.push(gpui::Underline {
            order: 5,
            pad: 0,
            bounds: Bounds {
                origin: Point {
                    x: ScaledPixels(4.0),
                    y: ScaledPixels(14.0),
                },
                size: Size {
                    width: ScaledPixels(50.0),
                    height: ScaledPixels(2.0),
                },
            },
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: Point {
                        x: ScaledPixels(8.0),
                        y: ScaledPixels(0.0),
                    },
                    size: Size {
                        width: ScaledPixels(32.0),
                        height: ScaledPixels(32.0),
                    },
                },
            },
            color: gpui::rgb(0xdc4c46).into(),
            thickness: ScaledPixels(2.0),
            wavy: Default::default(),
        });

        let buf = r.draw_scene(&scene, &atlas);
        // Inside clip & bounds: crimson BGRA (~[0x46, 0x4c, 0xdc, 0xff])
        let hit = px_at(buf, 64, 20, 14);
        assert!(
            hit[2] > 200 && hit[1] < 100 && hit[0] < 100,
            "strikethrough pixel must be painted crimson, got {hit:?}"
        );
        // Outside content_mask clip (x=5 and x=45): must stay white
        assert_eq!(px_at(buf, 64, 5, 14), [255, 255, 255, 255]);
        assert_eq!(px_at(buf, 64, 45, 14), [255, 255, 255, 255]);
        // Above and below strike line: must stay white
        assert_eq!(px_at(buf, 64, 20, 10), [255, 255, 255, 255]);
        assert_eq!(px_at(buf, 64, 20, 18), [255, 255, 255, 255]);
    }
}

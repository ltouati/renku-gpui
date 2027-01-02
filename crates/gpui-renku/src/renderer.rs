// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Blade (Vulkan) GPU renderer for `gpui::Scene` primitives on RenkuOS.
//! Renders GPUI `Quad`s (rounded corners, solid fills, borders, clipping)
//! and `MonochromeSprite`s (antialiased text glyphs from `RenkuAtlas`)
//! directly on the GPU via Reverse Venus or Lavapipe.

use crate::atlas::{ATLAS_DIM, DirtyRect, MAX_POLY_PAGES, RenkuAtlas};
use blade_graphics as gpu;
use bytemuck::{Pod, Zeroable};
use gpui::{MonochromeSprite, PolychromeSprite, Quad, Rgba, Scene};
use std::simd::{StdFloat, prelude::*};
use std::sync::Arc;

pub(crate) const MAX_QUADS: usize = 2048;
pub(crate) const MAX_SPRITES: usize = 4096;
pub(crate) const MAX_POLY_SPRITES: usize = 512;

const POLYCHROME_WGSL: &str = r#"
struct Viewport {
    size: vec2<f32>,
    atlas_size: vec2<f32>,
    gamma_dark: f32,
    gamma_light: f32,
    _pad: vec2<f32>,
}

struct GpuSprite {
    bounds: vec4<f32>,
    clip: vec4<f32>,
    uv_bounds: vec4<f32>,
    color_rgba: vec4<f32>,
}

var<uniform> viewport: Viewport;
var<storage, read> sprites: array<GpuSprite>;
var atlas_tex: texture_2d<f32>;
var atlas_samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) alpha: f32,
}

@vertex
fn vs_main(
    @builtin(vertex_index) vi: u32,
    @builtin(instance_index) ii: u32,
) -> VsOut {
    let s = sprites[ii];
    let min_p = max(s.bounds.xy, s.clip.xy);
    let max_p = min(s.bounds.xy + s.bounds.zw, s.clip.xy + s.clip.zw);
    var out: VsOut;
    if (min_p.x >= max_p.x || min_p.y >= max_p.y) {
        out.pos = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        out.uv = vec2<f32>(0.0, 0.0);
        out.alpha = 0.0;
        return out;
    }

    var corner = vec2<f32>(0.0, 0.0);
    switch vi {
        case 0u: { corner = vec2<f32>(0.0, 0.0); }
        case 1u: { corner = vec2<f32>(1.0, 0.0); }
        case 2u: { corner = vec2<f32>(0.0, 1.0); }
        case 3u: { corner = vec2<f32>(1.0, 0.0); }
        case 4u: { corner = vec2<f32>(1.0, 1.0); }
        default: { corner = vec2<f32>(0.0, 1.0); }
    }

    let px = mix(min_p, max_p, corner);
    let frac = (px - s.bounds.xy) / max(s.bounds.zw, vec2<f32>(1e-5, 1e-5));
    let ndc = vec2<f32>(
        (px.x / viewport.size.x) * 2.0 - 1.0,
        1.0 - (px.y / viewport.size.y) * 2.0,
    );
    let uv = (s.uv_bounds.xy + frac * s.uv_bounds.zw) / viewport.atlas_size;

    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = uv;
    out.alpha = s.color_rgba.a;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let sample = textureSample(atlas_tex, atlas_samp, in.uv);
    let alpha = sample.a * in.alpha;
    if (alpha <= 0.002) {
        discard;
    }
    return vec4<f32>(sample.rgb, alpha);
}
"#;

const QUAD_WGSL: &str = r#"
struct Viewport {
    size: vec2<f32>,
    atlas_size: vec2<f32>,
    gamma_dark: f32,
    gamma_light: f32,
    _pad: vec2<f32>,
}

struct GpuQuad {
    bounds: vec4<f32>,      // x, y, w, h
    clip: vec4<f32>,        // x, y, w, h
    bg_rgba: vec4<f32>,     // r, g, b, a
    border_rgba: vec4<f32>, // r, g, b, a
    radii: vec4<f32>,       // tl, tr, br, bl
    borders: vec4<f32>,     // top, right, bottom, left
}

var<uniform> viewport: Viewport;
var<storage, read> quads: array<GpuQuad>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) local_px: vec2<f32>,
    @location(1) @interpolate(flat) bg_rgba: vec4<f32>,
    @location(2) @interpolate(flat) instance_id: u32,
    @location(3) @interpolate(flat) flags: u32,
}

@vertex
fn vs_main(
    @builtin(vertex_index) vi: u32,
    @builtin(instance_index) ii: u32,
) -> VsOut {
    let q = quads[ii];
    let min_p = max(q.bounds.xy, q.clip.xy);
    let max_p = min(q.bounds.xy + q.bounds.zw, q.clip.xy + q.clip.zw);
    var out: VsOut;
    if (min_p.x >= max_p.x || min_p.y >= max_p.y) {
        out.pos = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        out.local_px = vec2<f32>(0.0, 0.0);
        out.bg_rgba = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        out.instance_id = ii;
        out.flags = 0u;
        return out;
    }

    var corner = vec2<f32>(0.0, 0.0);
    switch vi {
        case 0u: { corner = vec2<f32>(0.0, 0.0); }
        case 1u: { corner = vec2<f32>(1.0, 0.0); }
        case 2u: { corner = vec2<f32>(0.0, 1.0); }
        case 3u: { corner = vec2<f32>(1.0, 0.0); }
        case 4u: { corner = vec2<f32>(1.0, 1.0); }
        default: { corner = vec2<f32>(0.0, 1.0); }
    }

    let px = mix(min_p, max_p, corner);
    let ndc = vec2<f32>(
        (px.x / viewport.size.x) * 2.0 - 1.0,
        1.0 - (px.y / viewport.size.y) * 2.0,
    );
    let max_r = max(max(q.radii.x, q.radii.y), max(q.radii.z, q.radii.w));
    let max_b = max(max(q.borders.x, q.borders.y), max(q.borders.z, q.borders.w));
    let has_sdf = (max_r > 0.0) || (max_b > 0.0 && q.border_rgba.a > 0.0);

    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.local_px = px - q.bounds.xy;
    out.bg_rgba = q.bg_rgba;
    out.instance_id = ii;
    out.flags = select(0u, 1u, has_sdf);
    return out;
}

fn sdf_rounded_rect(p: vec2<f32>, half_size: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half_size + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    if (in.flags == 0u) {
        return in.bg_rgba;
    }

    let q = quads[in.instance_id];
    let half_size = q.bounds.zw * 0.5;
    let p = in.local_px - half_size;

    var r = q.radii.x;
    if (p.x > 0.0 && p.y <= 0.0) { r = q.radii.y; }
    else if (p.x > 0.0 && p.y > 0.0) { r = q.radii.z; }
    else if (p.x <= 0.0 && p.y > 0.0) { r = q.radii.w; }
    r = min(r, min(half_size.x, half_size.y));

    let d_outer = sdf_rounded_rect(p, half_size, r);
    let alpha_outer = clamp(0.5 - d_outer, 0.0, 1.0);
    if (alpha_outer <= 0.001) {
        discard;
    }

    var color = in.bg_rgba;

    let max_b = max(max(q.borders.x, q.borders.y), max(q.borders.z, q.borders.w));
    if (max_b > 0.0 && q.border_rgba.a > 0.0) {
        let inner_half = max(half_size - vec2<f32>(max_b, max_b), vec2<f32>(0.0, 0.0));
        let d_inner = sdf_rounded_rect(p, inner_half, max(r - max_b, 0.0));
        let edge_cov = clamp(d_inner + 0.5, 0.0, 1.0);
        if (edge_cov > 0.0) {
            // Porter-Duff SRC_OVER of border over background (straight alpha).
            let src_a = q.border_rgba.a * edge_cov;
            let dst_a = color.a;
            let out_a = src_a + dst_a * (1.0 - src_a);
            if (out_a > 0.0001) {
                let rgb_num = q.border_rgba.rgb * src_a + color.rgb * (dst_a * (1.0 - src_a));
                color = vec4<f32>(rgb_num / out_a, out_a);
            } else {
                color = vec4<f32>(0.0, 0.0, 0.0, 0.0);
            }
        }
    }

    return vec4<f32>(color.rgb, color.a * alpha_outer);
}
"#;

const SPRITE_WGSL: &str = r#"
struct Viewport {
    size: vec2<f32>,
    atlas_size: vec2<f32>,
    gamma_dark: f32,
    gamma_light: f32,
    _pad: vec2<f32>,
}

struct GpuSprite {
    bounds: vec4<f32>,    // x, y, w, h in screen px
    clip: vec4<f32>,      // x, y, w, h in screen px
    uv_bounds: vec4<f32>, // x, y, w, h in atlas px
    color_rgba: vec4<f32>,
}

var<uniform> viewport: Viewport;
var<storage, read> sprites: array<GpuSprite>;
var atlas_tex: texture_2d<f32>;
var atlas_samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) color_rgba: vec4<f32>,
    @location(2) @interpolate(flat) gamma: f32,
}

@vertex
fn vs_main(
    @builtin(vertex_index) vi: u32,
    @builtin(instance_index) ii: u32,
) -> VsOut {
    let s = sprites[ii];
    let min_p = max(s.bounds.xy, s.clip.xy);
    let max_p = min(s.bounds.xy + s.bounds.zw, s.clip.xy + s.clip.zw);
    var out: VsOut;
    if (min_p.x >= max_p.x || min_p.y >= max_p.y) {
        out.pos = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        out.uv = vec2<f32>(0.0, 0.0);
        out.color_rgba = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        out.gamma = 1.0;
        return out;
    }

    var corner = vec2<f32>(0.0, 0.0);
    switch vi {
        case 0u: { corner = vec2<f32>(0.0, 0.0); }
        case 1u: { corner = vec2<f32>(1.0, 0.0); }
        case 2u: { corner = vec2<f32>(0.0, 1.0); }
        case 3u: { corner = vec2<f32>(1.0, 0.0); }
        case 4u: { corner = vec2<f32>(1.0, 1.0); }
        default: { corner = vec2<f32>(0.0, 1.0); }
    }

    let px = mix(min_p, max_p, corner);
    let frac = (px - s.bounds.xy) / max(s.bounds.zw, vec2<f32>(1e-5, 1e-5));
    let ndc = vec2<f32>(
        (px.x / viewport.size.x) * 2.0 - 1.0,
        1.0 - (px.y / viewport.size.y) * 2.0,
    );
    let uv = (s.uv_bounds.xy + frac * s.uv_bounds.zw) / viewport.atlas_size;
    // Perceptual stem darkening: slightly strengthen dark-on-light glyphs
    // and keep light-on-dark glyphs clean without bloating.
    let lum = dot(s.color_rgba.rgb, vec3<f32>(0.299, 0.587, 0.114));
    let gamma = mix(viewport.gamma_dark, viewport.gamma_light, lum);

    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = uv;
    out.color_rgba = s.color_rgba;
    out.gamma = gamma;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let cov = textureSample(atlas_tex, atlas_samp, in.uv).r;
    if (cov <= 0.001) {
        discard;
    }
    let alpha = pow(cov, in.gamma);
    return vec4<f32>(in.color_rgba.rgb, in.color_rgba.a * alpha);
}
"#;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextRenderConfig {
    /// Gamma exponent applied to dark-on-light glyph coverage (lower = crisper/heavier strokes).
    pub gamma_dark: f32,
    /// Gamma exponent applied to light-on-dark glyph coverage.
    pub gamma_light: f32,
    /// Snap glyph origins to integer physical pixels.
    pub snap_to_pixels: bool,
}

impl Default for TextRenderConfig {
    fn default() -> Self {
        Self {
            gamma_dark: 0.78,
            gamma_light: 1.05,
            snap_to_pixels: true,
        }
    }
}

impl TextRenderConfig {
    /// Maps Haiku/RenkuOS Appearance -> Antialiasing settings (`subpixel_antialiasing`,
    /// `hinting_mode`, and `average_weight` 0..=255) to GPU/software glyph rendering
    /// parameters.
    pub fn from_antialiasing(
        subpixel_antialiasing: bool,
        hinting_mode: renku_window::HintingMode,
        average_weight: u8,
    ) -> Self {
        let snap_to_pixels = hinting_mode != renku_window::HintingMode::Off;
        if !subpixel_antialiasing {
            // Grayscale antialiasing ignores average_weight (slider disabled in Appearance).
            return Self {
                gamma_dark: 0.86,
                gamma_light: 1.00,
                snap_to_pixels,
            };
        }
        // LCD subpixel mode: average_weight 0 (sharpest stems) .. 255 (softest filter).
        // At Haiku's default average_weight = 120, gamma_dark ≈ 0.77, gamma_light ≈ 1.04.
        let t = (average_weight as f32) / 255.0;
        let gamma_dark = 0.66 + 0.24 * t;
        let gamma_light = 0.96 + 0.16 * t;
        Self {
            gamma_dark,
            gamma_light,
            snap_to_pixels,
        }
    }

    /// Queries the active RenkuOS system antialiasing preferences via `renku_window`,
    /// falling back to `Self::default()` on non-Haiku hosts.
    pub fn from_system() -> Self {
        if let Some(raw) = renku_window::query_system_theme() {
            Self::from_antialiasing(
                raw.subpixel_antialiasing != 0,
                renku_window::HintingMode::from_raw(raw.hinting_mode),
                raw.average_weight.min(255) as u8,
            )
        } else {
            Self::default()
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Viewport {
    size: [f32; 2],
    atlas_size: [f32; 2],
    gamma_dark: f32,
    gamma_light: f32,
    _pad: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct GpuQuad {
    pub(crate) bounds: [f32; 4],
    pub(crate) clip: [f32; 4],
    pub(crate) bg_rgba: [f32; 4],
    pub(crate) border_rgba: [f32; 4],
    pub(crate) radii: [f32; 4],
    pub(crate) borders: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct GpuSprite {
    pub(crate) bounds: [f32; 4],
    pub(crate) clip: [f32; 4],
    pub(crate) uv_bounds: [f32; 4],
    pub(crate) color_rgba: [f32; 4],
}

const _: () = {
    assert!(std::mem::size_of::<Viewport>() == 32);
    assert!(std::mem::align_of::<Viewport>() == 4);
    assert!(std::mem::offset_of!(Viewport, atlas_size) == 8);
    assert!(std::mem::offset_of!(Viewport, gamma_dark) == 16);
    assert!(std::mem::offset_of!(Viewport, gamma_light) == 20);
    assert!(std::mem::size_of::<GpuQuad>() == 96);
    assert!(std::mem::align_of::<GpuQuad>() == 4);
    assert!(std::mem::offset_of!(GpuQuad, bg_rgba) == 32);
    assert!(std::mem::offset_of!(GpuQuad, borders) == 80);
    assert!(std::mem::size_of::<GpuSprite>() == 64);
    assert!(std::mem::align_of::<GpuSprite>() == 4);
    assert!(std::mem::offset_of!(GpuSprite, uv_bounds) == 32);
    assert!(std::mem::offset_of!(GpuSprite, color_rgba) == 48);
};

struct QuadShaderData {
    viewport: Viewport,
    quads: gpu::BufferPiece,
}

impl gpu::ShaderData for QuadShaderData {
    fn layout() -> gpu::ShaderDataLayout {
        gpu::ShaderDataLayout {
            bindings: vec![
                (
                    "viewport",
                    gpu::ShaderBinding::Plain {
                        size: std::mem::size_of::<Viewport>() as u32,
                    },
                ),
                ("quads", gpu::ShaderBinding::Buffer),
            ],
        }
    }

    fn fill(&self, mut context: gpu::PipelineContext) {
        use gpu::ShaderBindable as _;
        self.viewport.bind_to(&mut context, 0);
        self.quads.bind_to(&mut context, 1);
    }
}

struct SpriteShaderData {
    viewport: Viewport,
    sprites: gpu::BufferPiece,
    atlas_tex: gpu::TextureView,
    atlas_samp: gpu::Sampler,
}

impl gpu::ShaderData for SpriteShaderData {
    fn layout() -> gpu::ShaderDataLayout {
        gpu::ShaderDataLayout {
            bindings: vec![
                (
                    "viewport",
                    gpu::ShaderBinding::Plain {
                        size: std::mem::size_of::<Viewport>() as u32,
                    },
                ),
                ("sprites", gpu::ShaderBinding::Buffer),
                ("atlas_tex", gpu::ShaderBinding::Texture),
                ("atlas_samp", gpu::ShaderBinding::Sampler),
            ],
        }
    }

    fn fill(&self, mut context: gpu::PipelineContext) {
        use gpu::ShaderBindable as _;
        self.viewport.bind_to(&mut context, 0);
        self.sprites.bind_to(&mut context, 1);
        self.atlas_tex.bind_to(&mut context, 2);
        self.atlas_samp.bind_to(&mut context, 3);
    }
}

const MAX_RENDER_DIM: u32 = 8192;
/// DRM fourcc `'AR24'` (`DRM_FORMAT_ARGB8888`) matching `TextureFormat::Bgra8Unorm`
/// on little-endian x86_64 for `venus_guestd` Mode-B direct `CmdCopyBufferToImage`.
#[cfg(not(target_os = "windows"))]
const DRM_FORMAT_ARGB8888: u32 = 0x3432_5241;

struct ScanoutSlot {
    buffer: gpu::Buffer,
    token: u32,
}

/// Safe `serde::Serializer` extracting `gpui::Background`'s `pub(crate) solid`
/// color without `unsafe` pointer casting or layout assumptions across `gpui`
/// versions. `gpui::Hsla` serializes via `Rgba::serialize` as `"#rrggbbaa"`.
mod solid_bg_extract {
    use gpui::Rgba;
    use serde::ser::{self, Serialize, SerializeStruct};
    use std::fmt;

    #[derive(Debug)]
    struct ExtractErr;

    impl fmt::Display for ExtractErr {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("background extract error")
        }
    }

    impl std::error::Error for ExtractErr {}
    impl ser::Error for ExtractErr {
        fn custom<T: fmt::Display>(_msg: T) -> Self {
            Self
        }
    }

    fn parse_hex_rgba(s: &str) -> Option<[f32; 4]> {
        let hex = s.strip_prefix('#')?;
        if hex.len() != 8 {
            return None;
        }
        let val = u32::from_str_radix(hex, 16).ok()?;
        let rgba: Rgba = gpui::rgba(val);
        Some([rgba.r, rgba.g, rgba.b, rgba.a])
    }

    struct RgbaStrSink<'a>(&'a mut [f32; 4]);

    impl ser::Serializer for RgbaStrSink<'_> {
        type Ok = ();
        type Error = ExtractErr;
        type SerializeSeq = ser::Impossible<(), ExtractErr>;
        type SerializeTuple = ser::Impossible<(), ExtractErr>;
        type SerializeTupleStruct = ser::Impossible<(), ExtractErr>;
        type SerializeTupleVariant = ser::Impossible<(), ExtractErr>;
        type SerializeMap = ser::Impossible<(), ExtractErr>;
        type SerializeStruct = ser::Impossible<(), ExtractErr>;
        type SerializeStructVariant = ser::Impossible<(), ExtractErr>;

        fn serialize_str(self, v: &str) -> Result<(), ExtractErr> {
            if let Some(rgba) = parse_hex_rgba(v) {
                *self.0 = rgba;
            }
            Ok(())
        }

        fn serialize_bool(self, _: bool) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_i8(self, _: i8) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_i16(self, _: i16) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_i32(self, _: i32) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_i64(self, _: i64) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_u8(self, _: u8) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_u16(self, _: u16) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_u32(self, _: u32) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_u64(self, _: u64) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_f32(self, _: f32) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_f64(self, _: f64) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_char(self, _: char) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_bytes(self, _: &[u8]) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_none(self) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_some<T: ?Sized + Serialize>(self, _: &T) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_unit(self) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_unit_struct(self, _: &'static str) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_unit_variant(self, _: &'static str, _: u32, _: &'static str) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_newtype_struct<T: ?Sized + Serialize>(self, _: &'static str, _: &T) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_newtype_variant<T: ?Sized + Serialize>(self, _: &'static str, _: u32, _: &'static str, _: &T) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, ExtractErr> { Err(ExtractErr) }
        fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, ExtractErr> { Err(ExtractErr) }
        fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Self::SerializeTupleStruct, ExtractErr> { Err(ExtractErr) }
        fn serialize_tuple_variant(self, _: &'static str, _: u32, _: &'static str, _: usize) -> Result<Self::SerializeTupleVariant, ExtractErr> { Err(ExtractErr) }
        fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, ExtractErr> { Err(ExtractErr) }
        fn serialize_struct(self, _: &'static str, _: usize) -> Result<Self::SerializeStruct, ExtractErr> { Err(ExtractErr) }
        fn serialize_struct_variant(self, _: &'static str, _: u32, _: &'static str, _: usize) -> Result<Self::SerializeStructVariant, ExtractErr> { Err(ExtractErr) }
    }

    struct BgSink<'a>(&'a mut [f32; 4]);

    impl SerializeStruct for BgSink<'_> {
        type Ok = ();
        type Error = ExtractErr;

        fn serialize_field<T: ?Sized + Serialize>(
            &mut self,
            key: &'static str,
            value: &T,
        ) -> Result<(), ExtractErr> {
            if key == "solid" {
                value.serialize(RgbaStrSink(self.0))?;
            }
            Ok(())
        }

        fn end(self) -> Result<(), ExtractErr> {
            Ok(())
        }
    }

    impl<'a> ser::Serializer for BgSink<'a> {
        type Ok = ();
        type Error = ExtractErr;
        type SerializeSeq = ser::Impossible<(), ExtractErr>;
        type SerializeTuple = ser::Impossible<(), ExtractErr>;
        type SerializeTupleStruct = ser::Impossible<(), ExtractErr>;
        type SerializeTupleVariant = ser::Impossible<(), ExtractErr>;
        type SerializeMap = ser::Impossible<(), ExtractErr>;
        type SerializeStruct = BgSink<'a>;
        type SerializeStructVariant = ser::Impossible<(), ExtractErr>;

        fn serialize_struct(
            self,
            _name: &'static str,
            _len: usize,
        ) -> Result<Self::SerializeStruct, ExtractErr> {
            Ok(self)
        }

        fn serialize_bool(self, _: bool) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_i8(self, _: i8) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_i16(self, _: i16) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_i32(self, _: i32) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_i64(self, _: i64) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_u8(self, _: u8) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_u16(self, _: u16) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_u32(self, _: u32) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_u64(self, _: u64) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_f32(self, _: f32) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_f64(self, _: f64) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_char(self, _: char) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_str(self, _: &str) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_bytes(self, _: &[u8]) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_none(self) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_some<T: ?Sized + Serialize>(self, _: &T) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_unit(self) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_unit_struct(self, _: &'static str) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_unit_variant(self, _: &'static str, _: u32, _: &'static str) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_newtype_struct<T: ?Sized + Serialize>(self, _: &'static str, _: &T) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_newtype_variant<T: ?Sized + Serialize>(self, _: &'static str, _: u32, _: &'static str, _: &T) -> Result<(), ExtractErr> { Ok(()) }
        fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, ExtractErr> { Err(ExtractErr) }
        fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, ExtractErr> { Err(ExtractErr) }
        fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Self::SerializeTupleStruct, ExtractErr> { Err(ExtractErr) }
        fn serialize_tuple_variant(self, _: &'static str, _: u32, _: &'static str, _: usize) -> Result<Self::SerializeTupleVariant, ExtractErr> { Err(ExtractErr) }
        fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, ExtractErr> { Err(ExtractErr) }
        fn serialize_struct_variant(self, _: &'static str, _: u32, _: &'static str, _: usize) -> Result<Self::SerializeStructVariant, ExtractErr> { Err(ExtractErr) }
    }

    pub fn extract_rgba(bg: &gpui::Background) -> [f32; 4] {
        let mut out = [0.0f32; 4];
        let _ = bg.serialize(BgSink(&mut out));
        out
    }
}

#[derive(Clone, Copy)]
struct SharedGpuBuffer {
    raw: gpu::Buffer,
    capacity: usize,
}

impl SharedGpuBuffer {
    fn create(context: &gpu::Context, name: &str, capacity: usize) -> Self {
        let raw = context.create_buffer(gpu::BufferDesc {
            name,
            size: capacity as u64,
            memory: gpu::Memory::Shared,
        });
        Self { raw, capacity }
    }

    fn at(&self, offset: u64) -> gpu::BufferPiece {
        self.raw.at(offset)
    }

    fn destroy(self, context: &gpu::Context) {
        context.destroy_buffer(self.raw);
    }
}

/// Pure readback-safety check guarding against DMA data-race UB when a GPU
/// submission timed out (`has_inflight_sync`) or the device is lost.
#[inline]
pub(crate) fn can_readback_safely(
    device_lost: bool,
    has_inflight_sync: bool,
    len: usize,
    ptr_is_null: bool,
) -> bool {
    !device_lost && !has_inflight_sync && len > 0 && !ptr_is_null
}

/// Reusable per-frame primitive extraction scratch buffers and a small solid
/// background color cache shared between `RenkuBladeRenderer` and
/// `RenkuSoftwareRenderer` (eliminates 10 `Vec` allocations and redundant
/// `Background::serialize` formatting per frame).
pub(crate) struct SceneFrameScratch {
    order_and_quad: Vec<(u32, GpuQuad)>,
    quad_orders: Vec<u32>,
    pub(crate) quads: Vec<GpuQuad>,
    order_and_sprite: Vec<(u32, GpuSprite)>,
    sprite_orders: Vec<u32>,
    pub(crate) sprites: Vec<GpuSprite>,
    order_and_poly: Vec<(u32, usize, GpuSprite)>,
    poly_orders: Vec<(u32, usize)>,
    pub(crate) poly_sprites: Vec<GpuSprite>,
    pub(crate) draw_batches: Vec<DrawBatch>,
    bg_cache: Vec<(gpui::Background, [f32; 4])>,
    bg_cache_cursor: usize,
}

const BG_COLOR_CACHE_CAP: usize = 256;

impl Default for SceneFrameScratch {
    fn default() -> Self {
        Self::new()
    }
}

impl SceneFrameScratch {
    pub(crate) fn new() -> Self {
        Self {
            order_and_quad: Vec::new(),
            quad_orders: Vec::new(),
            quads: Vec::new(),
            order_and_sprite: Vec::new(),
            sprite_orders: Vec::new(),
            sprites: Vec::new(),
            order_and_poly: Vec::new(),
            poly_orders: Vec::new(),
            poly_sprites: Vec::new(),
            draw_batches: Vec::new(),
            bg_cache: Vec::with_capacity(BG_COLOR_CACHE_CAP),
            bg_cache_cursor: 0,
        }
    }

    #[inline]
    fn extract_cached_bg(&mut self, bg: &gpui::Background) -> [f32; 4] {
        for &(ref cached_bg, rgba) in &self.bg_cache {
            if cached_bg == bg {
                return rgba;
            }
        }
        let rgba = solid_bg_extract::extract_rgba(bg);
        if self.bg_cache.len() < BG_COLOR_CACHE_CAP {
            self.bg_cache.push((*bg, rgba));
        } else {
            self.bg_cache[self.bg_cache_cursor] = (*bg, rgba);
            self.bg_cache_cursor = (self.bg_cache_cursor + 1) % BG_COLOR_CACHE_CAP;
        }
        rgba
    }

    /// Populates sorted primitive buffers and z-ordered `draw_batches` in place.
    /// `limits` is `Some((max_quads, max_sprites, max_poly))` for fixed-buffer
    /// GPU renderers or `None` for the unbounded CPU software renderer.
    /// Returns `true` if any primitive stream was truncated by `limits`.
    pub(crate) fn prepare(
        &mut self,
        scene: &Scene,
        snap_to_pixels: bool,
        max_page_idx: usize,
        limits: Option<(usize, usize, usize)>,
    ) -> bool {
        let (q_lim, s_lim, p_lim) = limits.unwrap_or((usize::MAX, usize::MAX, usize::MAX));
        let total_quads = scene.quads.len().saturating_add(scene.underlines.len());
        let truncated = total_quads > q_lim
            || scene.monochrome_sprites.len() > s_lim
            || scene.polychrome_sprites.len() > p_lim;

        self.order_and_quad.clear();
        for q in scene.quads.iter().take(q_lim) {
            let bg_rgba = self.extract_cached_bg(&q.background);
            self.order_and_quad
                .push((q.order, quad_to_gpu_with_bg(q, bg_rgba)));
        }
        let underline_rem = q_lim.saturating_sub(self.order_and_quad.len());
        for u in scene.underlines.iter().take(underline_rem) {
            self.order_and_quad.push((u.order, underline_to_gpu(u)));
        }
        self.order_and_quad.sort_by_key(|(order, _)| *order);
        self.quad_orders.clear();
        self.quads.clear();
        for &(o, q) in &self.order_and_quad {
            self.quad_orders.push(o);
            self.quads.push(q);
        }

        self.order_and_sprite.clear();
        self.order_and_sprite.extend(
            scene
                .monochrome_sprites
                .iter()
                .take(s_lim)
                .map(|s| (s.order, sprite_to_gpu(s, snap_to_pixels))),
        );
        self.order_and_sprite.sort_by_key(|(order, _)| *order);
        self.sprite_orders.clear();
        self.sprites.clear();
        for &(o, s) in &self.order_and_sprite {
            self.sprite_orders.push(o);
            self.sprites.push(s);
        }

        self.order_and_poly.clear();
        self.order_and_poly.extend(
            scene
                .polychrome_sprites
                .iter()
                .take(p_lim)
                .map(|s| {
                    let page = (s.tile.texture_id.index as usize).min(max_page_idx);
                    (s.order, page, poly_sprite_to_gpu(s))
                }),
        );
        self.order_and_poly.sort_by_key(|(order, _, _)| *order);
        self.poly_orders.clear();
        self.poly_sprites.clear();
        for &(o, page, s) in &self.order_and_poly {
            self.poly_orders.push((o, page));
            self.poly_sprites.push(s);
        }

        build_draw_batches_into(
            &self.quad_orders,
            &self.poly_orders,
            &self.sprite_orders,
            &mut self.draw_batches,
        );
        truncated
    }
}

fn extract_solid_rgba(quad: &Quad) -> [f32; 4] {
    solid_bg_extract::extract_rgba(&quad.background)
}

#[inline]
fn sp_f32(v: gpui::ScaledPixels) -> f32 {
    v.0
}

pub(crate) fn clamp_render_dim(dim: u32) -> u32 {
    dim.clamp(1, MAX_RENDER_DIM)
}

struct AtlasSubrectUpload {
    rect: DirtyRect,
    bytes_per_row: u32,
}

/// Packs only the `rect` pixel sub-rectangle from a full `ATLAS_DIM × ATLAS_DIM`
/// CPU atlas into `dst` with 16-byte-aligned row pitch, returning the packed
/// `bytes_per_row` for `vkCmdCopyBufferToImage`. Zero heap allocations.
fn pack_atlas_subrect_into(
    src_atlas: &[u8],
    bpp: u32,
    rect: DirtyRect,
    dst: &mut [u8],
) -> Option<u32> {
    if bpp == 0
        || rect.width == 0
        || rect.height == 0
        || rect.x.checked_add(rect.width)? > ATLAS_DIM
        || rect.y.checked_add(rect.height)? > ATLAS_DIM
    {
        return None;
    }
    let atlas_stride = (ATLAS_DIM as usize).checked_mul(bpp as usize)?;
    let full_bytes = atlas_stride.checked_mul(ATLAS_DIM as usize)?;
    if src_atlas.len() < full_bytes {
        return None;
    }
    let row_bytes_u32 = rect.width.checked_mul(bpp)?;
    let dst_pitch_u32 = align_up(row_bytes_u32, 16);
    let dst_pitch = dst_pitch_u32 as usize;
    let total_dst = dst_pitch.checked_mul(rect.height as usize)?;
    if dst.len() < total_dst {
        return None;
    }

    if rect.x == 0 && rect.width == ATLAS_DIM && dst_pitch == atlas_stride {
        let start = (rect.y as usize) * atlas_stride;
        dst[..total_dst].copy_from_slice(&src_atlas[start..start + total_dst]);
    } else {
        let row_bytes = row_bytes_u32 as usize;
        let x_off = (rect.x as usize) * (bpp as usize);
        for row in 0..rect.height as usize {
            let src_start = ((rect.y as usize) + row) * atlas_stride + x_off;
            let dst_start = row * dst_pitch;
            dst[dst_start..dst_start + row_bytes]
                .copy_from_slice(&src_atlas[src_start..src_start + row_bytes]);
        }
    }
    Some(dst_pitch_u32)
}

fn stage_atlas_subrect(
    context: &gpu::Context,
    buf: &SharedGpuBuffer,
    src_atlas: &[u8],
    bpp: u32,
    rect: DirtyRect,
) -> Option<AtlasSubrectUpload> {
    let dst_ptr = buf.raw.data();
    if dst_ptr.is_null() || buf.capacity == 0 {
        return None;
    }
    // SAFETY: `buf.raw` is a live `Memory::Shared` staging buffer of
    // `buf.capacity` bytes exclusively owned by `RenkuBladeRenderer` while no
    // GPU transfer is in flight (`ensure_gpu_idle` succeeded).
    let dst = unsafe { std::slice::from_raw_parts_mut(dst_ptr, buf.capacity) };
    let bytes_per_row = pack_atlas_subrect_into(src_atlas, bpp, rect, dst)?;
    context.sync_buffer(buf.raw);
    Some(AtlasSubrectUpload {
        rect,
        bytes_per_row,
    })
}

/// Bounds-checked write into a Blade `Memory::Shared` GPU buffer.
fn write_shared_buffer(context: &gpu::Context, buf: &SharedGpuBuffer, src: &[u8]) {
    let len = src.len().min(buf.capacity);
    if len == 0 {
        return;
    }
    let dst = buf.raw.data();
    if dst.is_null() {
        return;
    }
    // SAFETY: `buf.raw` was allocated with `Memory::Shared` of `buf.capacity`
    // bytes, `dst` is non-null, `len <= src.len()` and `len <= buf.capacity`,
    // and `src` is a separate CPU slice that cannot overlap mapped GPU memory.
    unsafe {
        std::ptr::copy_nonoverlapping(src.as_ptr(), dst, len);
    }
    context.sync_buffer(buf.raw);
}

#[inline]
fn quad_to_gpu_with_bg(quad: &Quad, bg_rgba: [f32; 4]) -> GpuQuad {
    let border_rgba: Rgba = quad.border_color.into();
    GpuQuad {
        bounds: [
            sp_f32(quad.bounds.origin.x),
            sp_f32(quad.bounds.origin.y),
            sp_f32(quad.bounds.size.width),
            sp_f32(quad.bounds.size.height),
        ],
        clip: [
            sp_f32(quad.content_mask.bounds.origin.x),
            sp_f32(quad.content_mask.bounds.origin.y),
            sp_f32(quad.content_mask.bounds.size.width),
            sp_f32(quad.content_mask.bounds.size.height),
        ],
        bg_rgba,
        border_rgba: [border_rgba.r, border_rgba.g, border_rgba.b, border_rgba.a],
        radii: [
            sp_f32(quad.corner_radii.top_left),
            sp_f32(quad.corner_radii.top_right),
            sp_f32(quad.corner_radii.bottom_right),
            sp_f32(quad.corner_radii.bottom_left),
        ],
        borders: [
            sp_f32(quad.border_widths.top),
            sp_f32(quad.border_widths.right),
            sp_f32(quad.border_widths.bottom),
            sp_f32(quad.border_widths.left),
        ],
    }
}

pub fn quad_to_gpu(quad: &Quad) -> GpuQuad {
    quad_to_gpu_with_bg(quad, extract_solid_rgba(quad))
}

#[inline]
pub fn underline_to_gpu(underline: &gpui::Underline) -> GpuQuad {
    let rgba: Rgba = underline.color.into();
    let h = sp_f32(underline.thickness).max(1.0);
    let y = sp_f32(underline.bounds.origin.y)
        + ((sp_f32(underline.bounds.size.height) - h).max(0.0) * 0.5);
    GpuQuad {
        bounds: [
            sp_f32(underline.bounds.origin.x),
            y,
            sp_f32(underline.bounds.size.width),
            h,
        ],
        clip: [
            sp_f32(underline.content_mask.bounds.origin.x),
            sp_f32(underline.content_mask.bounds.origin.y),
            sp_f32(underline.content_mask.bounds.size.width),
            sp_f32(underline.content_mask.bounds.size.height),
        ],
        bg_rgba: [rgba.r, rgba.g, rgba.b, rgba.a],
        border_rgba: [0.0; 4],
        radii: [0.0; 4],
        borders: [0.0; 4],
    }
}

pub fn sprite_to_gpu(sprite: &MonochromeSprite, snap_to_pixels: bool) -> GpuSprite {
    let rgba: Rgba = sprite.color.into();
    let raw_bounds = f32x4::from_array([
        sp_f32(sprite.bounds.origin.x),
        sp_f32(sprite.bounds.origin.y),
        sp_f32(sprite.bounds.size.width),
        sp_f32(sprite.bounds.size.height),
    ]);
    let bounds = if snap_to_pixels {
        raw_bounds.round().to_array()
    } else {
        raw_bounds.to_array()
    };
    GpuSprite {
        bounds,
        clip: [
            sp_f32(sprite.content_mask.bounds.origin.x),
            sp_f32(sprite.content_mask.bounds.origin.y),
            sp_f32(sprite.content_mask.bounds.size.width),
            sp_f32(sprite.content_mask.bounds.size.height),
        ],
        uv_bounds: [
            sprite.tile.bounds.origin.x.0 as f32,
            sprite.tile.bounds.origin.y.0 as f32,
            sprite.tile.bounds.size.width.0 as f32,
            sprite.tile.bounds.size.height.0 as f32,
        ],
        color_rgba: [rgba.r, rgba.g, rgba.b, rgba.a],
    }
}

pub fn poly_sprite_to_gpu(sprite: &PolychromeSprite) -> GpuSprite {
    let bounds = f32x4::from_array([
        sp_f32(sprite.bounds.origin.x),
        sp_f32(sprite.bounds.origin.y),
        sp_f32(sprite.bounds.size.width),
        sp_f32(sprite.bounds.size.height),
    ])
    .round()
    .to_array();
    GpuSprite {
        bounds,
        clip: [
            sp_f32(sprite.content_mask.bounds.origin.x),
            sp_f32(sprite.content_mask.bounds.origin.y),
            sp_f32(sprite.content_mask.bounds.size.width),
            sp_f32(sprite.content_mask.bounds.size.height),
        ],
        uv_bounds: [
            sprite.tile.bounds.origin.x.0 as f32,
            sprite.tile.bounds.origin.y.0 as f32,
            sprite.tile.bounds.size.width.0 as f32,
            sprite.tile.bounds.size.height.0 as f32,
        ],
        color_rgba: [1.0, 1.0, 1.0, sprite.opacity],
    }
}

fn align_up(v: u32, align: u32) -> u32 {
    if align <= 1 || !align.is_power_of_two() {
        return v;
    }
    match v.checked_add(align - 1) {
        Some(sum) => sum & !(align - 1),
        None => !(align - 1),
    }
}

/// Defers destruction of previously-presented scanout buffers across window
/// resizes so `app_server` / KMS can finish scanning out the old underlay
/// atomically while the new size renders, preventing both flicker and UAF.
struct ScanoutRetirementQueue<T> {
    delay_frames: u64,
    present_seq: u64,
    pending: Vec<(u64, T)>,
}

impl<T> ScanoutRetirementQueue<T> {
    fn new(delay_frames: u64) -> Self {
        Self {
            delay_frames: delay_frames.max(1),
            present_seq: 0,
            pending: Vec::new(),
        }
    }

    /// Returns `Some(item)` immediately when `was_presented == false` (safe to
    /// destroy right away); otherwise holds `item` until `delay_frames` later.
    fn retire(&mut self, item: T, was_presented: bool) -> Option<T> {
        if !was_presented {
            return Some(item);
        }
        let retire_at = self.present_seq.saturating_add(self.delay_frames);
        self.pending.push((retire_at, item));
        None
    }

    /// Advances the presentation counter and returns every retired item whose
    /// scanout lifetime has elapsed.
    fn on_presented(&mut self) -> Vec<T> {
        self.present_seq = self.present_seq.saturating_add(1);
        let mut ready = Vec::new();
        let mut i = 0;
        while i < self.pending.len() {
            if self.pending[i].0 <= self.present_seq {
                ready.push(self.pending.remove(i).1);
            } else {
                i += 1;
            }
        }
        ready
    }

    fn drain_all(&mut self) -> Vec<T> {
        self.pending.drain(..).map(|(_, item)| item).collect()
    }

    #[cfg(test)]
    fn pending_len(&self) -> usize {
        self.pending.len()
    }
}

struct PolyAtlasGpuPage {
    staging: SharedGpuBuffer,
    texture: gpu::Texture,
    view: gpu::TextureView,
    initialized: bool,
}

pub struct RenkuBladeRenderer {
    context: Arc<gpu::Context>,
    quad_pipeline: gpu::RenderPipeline,
    quad_opaque_pipeline: gpu::RenderPipeline,
    sprite_pipeline: gpu::RenderPipeline,
    poly_pipeline: gpu::RenderPipeline,
    encoder: gpu::CommandEncoder,
    quad_buffer: SharedGpuBuffer,
    sprite_buffer: SharedGpuBuffer,
    poly_buffer: SharedGpuBuffer,
    atlas_staging: SharedGpuBuffer,
    atlas_texture: gpu::Texture,
    atlas_view: gpu::TextureView,
    atlas_sampler: gpu::Sampler,
    poly_pages: Vec<PolyAtlasGpuPage>,
    poly_sampler: gpu::Sampler,
    atlas_initialized: bool,
    target_initialized: bool,
    target: gpu::Texture,
    target_view: gpu::TextureView,
    readback: SharedGpuBuffer,
    straight_readback: Vec<u8>,
    transparent: bool,
    scanout_slots: Option<[ScanoutSlot; 2]>,
    scanout_slot_idx: usize,
    scanout_slots_presented: bool,
    retired_scanout_slots: ScanoutRetirementQueue<[ScanoutSlot; 2]>,
    disable_overlay: bool,
    trace_gpu: bool,
    width: u32,
    height: u32,
    bytes_per_row: u32,
    text_config: TextRenderConfig,
    /// Tracks an in-flight GPU submission if `wait_for` timed out so we never
    /// overwrite or destroy live GPU buffers/textures concurrently with the GPU.
    last_sync_point: Option<gpu::SyncPoint>,
    device_lost: bool,
    scratch: SceneFrameScratch,
    logged_truncation: bool,
}

/// Converts premultiplied BGRA8 pixels (produced by `BlendState::ALPHA_BLENDING`
/// over a `TransparentBlack` render target) into straight-alpha BGRA8 for
/// RenkuOS `app_server`'s `Compositor::_BlendPixels` (`B_TRANSPARENT_WINDOW`).
pub(crate) fn unpremultiply_bgra(src: &[u8], dst: &mut Vec<u8>) {
    dst.resize(src.len(), 0);
    for (s, d) in src
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = s[3];
        if a == 0 {
            *d = [0, 0, 0, 0];
        } else if a == 255 {
            *d = *s;
        } else {
            let a32 = u32::from(a);
            let half = a32 / 2;
            d[0] = ((u32::from(s[0]) * 255 + half) / a32).min(255) as u8;
            d[1] = ((u32::from(s[1]) * 255 + half) / a32).min(255) as u8;
            d[2] = ((u32::from(s[2]) * 255 + half) / a32).min(255) as u8;
            d[3] = a;
        }
    }
}

/// Returns `true` when `quad` is an opaque, borderless, unrounded rectangle
/// whose bounds and clip fully cover `[0..width, 0..height]`, allowing the
/// render pass to skip `InitOp::Clear` and draw it without alpha blending.
pub(crate) fn is_opaque_fullscreen_backdrop(quad: &GpuQuad, width: u32, height: u32) -> bool {
    if quad.bg_rgba[3] < 0.999 {
        return false;
    }
    if quad.radii.iter().any(|&r| r > 0.0) {
        return false;
    }
    if quad.border_rgba[3] > 0.0 && quad.borders.iter().any(|&b| b > 0.0) {
        return false;
    }
    let w = width as f32;
    let h = height as f32;
    let covers = |rect: [f32; 4]| {
        rect[0] <= 0.0 && rect[1] <= 0.0 && rect[0] + rect[2] >= w && rect[1] + rect[3] >= h
    };
    covers(quad.bounds) && covers(quad.clip)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DrawBatch {
    Quads { start: u32, count: u32 },
    Poly { page: usize, start: u32, count: u32 },
    Sprites { start: u32, count: u32 },
}

/// 3-way merge of sorted primitive orders into contiguous z-ordered draw batches
/// so modals (`BAlert`) and popups (`BPopUpMenu`) properly occlude underlying text,
/// splitting polychrome batches cleanly whenever the atlas texture page changes.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn build_draw_batches(
    quad_orders: &[u32],
    poly_orders: &[(u32, usize)],
    sprite_orders: &[u32],
) -> Vec<DrawBatch> {
    let mut batches = Vec::new();
    build_draw_batches_into(quad_orders, poly_orders, sprite_orders, &mut batches);
    batches
}

pub(crate) fn build_draw_batches_into(
    quad_orders: &[u32],
    poly_orders: &[(u32, usize)],
    sprite_orders: &[u32],
    batches: &mut Vec<DrawBatch>,
) {
    batches.clear();
    let (mut qi, mut pi, mut si) = (0usize, 0usize, 0usize);
    while qi < quad_orders.len() || pi < poly_orders.len() || si < sprite_orders.len() {
        let qo = quad_orders.get(qi).copied().unwrap_or(u32::MAX);
        let po = poly_orders.get(pi).map(|(o, _)| *o).unwrap_or(u32::MAX);
        let so = sprite_orders.get(si).copied().unwrap_or(u32::MAX);
        if qo <= po && qo <= so {
            let start = qi as u32;
            let limit = po.min(so);
            while qi < quad_orders.len() && quad_orders[qi] <= limit {
                qi += 1;
            }
            batches.push(DrawBatch::Quads {
                start,
                count: qi as u32 - start,
            });
        } else if po <= so {
            let start = pi as u32;
            let page = poly_orders[pi].1;
            while pi < poly_orders.len()
                && poly_orders[pi].0 < qo
                && poly_orders[pi].0 <= so
                && poly_orders[pi].1 == page
            {
                pi += 1;
            }
            batches.push(DrawBatch::Poly {
                page,
                start,
                count: pi as u32 - start,
            });
        } else {
            let start = si as u32;
            let limit = qo.min(po);
            while si < sprite_orders.len() && sprite_orders[si] < limit {
                si += 1;
            }
            if si == start as usize {
                si += 1;
            }
            batches.push(DrawBatch::Sprites {
                start,
                count: si as u32 - start,
            });
        }
    }
}

impl RenkuBladeRenderer {
    pub fn init_shared_context() -> Result<Arc<gpu::Context>, String> {
        // SAFETY: `gpu::Context::init` dynamically probes the platform Vulkan
        // loader with `presentation: false` (no external window handles passed).
        let context = unsafe {
            gpu::Context::init(gpu::ContextDesc {
                presentation: false,
                validation: false,
                timing: false,
                capture: false,
                overlay: false,
                device_id: 0,
            })
        }
        .map_err(|e| format!("blade Context::init failed: {e:?}"))?;
        Ok(Arc::new(context))
    }

    pub fn shared_context(&self) -> Arc<gpu::Context> {
        self.context.clone()
    }

    pub fn new(width: u32, height: u32) -> Result<Self, String> {
        let context = Self::init_shared_context()?;
        Self::new_with_context(context, width, height)
    }

    pub fn new_with_context(
        context: Arc<gpu::Context>,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {

        let quad_shader = context.create_shader(gpu::ShaderDesc { source: QUAD_WGSL });
        let quad_layout = <QuadShaderData as gpu::ShaderData>::layout();
        let quad_pipeline = context.create_render_pipeline(gpu::RenderPipelineDesc {
            name: "gpui-renku-quads",
            data_layouts: &[&quad_layout],
            vertex: quad_shader.at("vs_main"),
            vertex_fetches: &[],
            primitive: gpu::PrimitiveState {
                topology: gpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            fragment: Some(quad_shader.at("fs_main")),
            color_targets: &[gpu::ColorTargetState {
                format: gpu::TextureFormat::Bgra8Unorm,
                blend: Some(gpu::BlendState::ALPHA_BLENDING),
                write_mask: gpu::ColorWrites::ALL,
            }],
            multisample_state: gpu::MultisampleState::default(),
        });

        let quad_opaque_pipeline = context.create_render_pipeline(gpu::RenderPipelineDesc {
            name: "gpui-renku-quads-opaque",
            data_layouts: &[&quad_layout],
            vertex: quad_shader.at("vs_main"),
            vertex_fetches: &[],
            primitive: gpu::PrimitiveState {
                topology: gpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            fragment: Some(quad_shader.at("fs_main")),
            color_targets: &[gpu::ColorTargetState {
                format: gpu::TextureFormat::Bgra8Unorm,
                blend: None,
                write_mask: gpu::ColorWrites::ALL,
            }],
            multisample_state: gpu::MultisampleState::default(),
        });

        let sprite_shader = context.create_shader(gpu::ShaderDesc {
            source: SPRITE_WGSL,
        });
        let sprite_layout = <SpriteShaderData as gpu::ShaderData>::layout();
        let sprite_pipeline = context.create_render_pipeline(gpu::RenderPipelineDesc {
            name: "gpui-renku-sprites",
            data_layouts: &[&sprite_layout],
            vertex: sprite_shader.at("vs_main"),
            vertex_fetches: &[],
            primitive: gpu::PrimitiveState {
                topology: gpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            fragment: Some(sprite_shader.at("fs_main")),
            color_targets: &[gpu::ColorTargetState {
                format: gpu::TextureFormat::Bgra8Unorm,
                blend: Some(gpu::BlendState::ALPHA_BLENDING),
                write_mask: gpu::ColorWrites::ALL,
            }],
            multisample_state: gpu::MultisampleState::default(),
        });

        let poly_shader = context.create_shader(gpu::ShaderDesc {
            source: POLYCHROME_WGSL,
        });
        let poly_pipeline = context.create_render_pipeline(gpu::RenderPipelineDesc {
            name: "gpui-renku-polychrome",
            data_layouts: &[&sprite_layout],
            vertex: poly_shader.at("vs_main"),
            vertex_fetches: &[],
            primitive: gpu::PrimitiveState {
                topology: gpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            fragment: Some(poly_shader.at("fs_main")),
            color_targets: &[gpu::ColorTargetState {
                format: gpu::TextureFormat::Bgra8Unorm,
                blend: Some(gpu::BlendState::ALPHA_BLENDING),
                write_mask: gpu::ColorWrites::ALL,
            }],
            multisample_state: gpu::MultisampleState::default(),
        });

        let encoder = context.create_command_encoder(gpu::CommandEncoderDesc {
            name: "gpui-renku-encoder",
            buffer_count: 1,
        });

        let quad_buffer = SharedGpuBuffer::create(
            &context,
            "gpui-renku-quads-buf",
            MAX_QUADS * std::mem::size_of::<GpuQuad>(),
        );

        let sprite_buffer = SharedGpuBuffer::create(
            &context,
            "gpui-renku-sprites-buf",
            MAX_SPRITES * std::mem::size_of::<GpuSprite>(),
        );

        let poly_buffer = SharedGpuBuffer::create(
            &context,
            "gpui-renku-poly-buf",
            MAX_POLY_SPRITES * std::mem::size_of::<GpuSprite>(),
        );

        let atlas_staging = SharedGpuBuffer::create(
            &context,
            "gpui-renku-atlas-staging",
            (ATLAS_DIM as usize) * (ATLAS_DIM as usize),
        );

        let atlas_texture = context.create_texture(gpu::TextureDesc {
            name: "gpui-renku-atlas-tex",
            format: gpu::TextureFormat::R8Unorm,
            size: gpu::Extent {
                width: ATLAS_DIM,
                height: ATLAS_DIM,
                depth: 1,
            },
            array_layer_count: 1,
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            usage: gpu::TextureUsage::RESOURCE | gpu::TextureUsage::COPY,
            external: None,
        });

        let atlas_view = context.create_texture_view(
            atlas_texture,
            gpu::TextureViewDesc {
                name: "gpui-renku-atlas-view",
                format: gpu::TextureFormat::R8Unorm,
                dimension: gpu::ViewDimension::D2,
                subresources: &gpu::TextureSubresources::default(),
            },
        );

        let atlas_sampler = context.create_sampler(gpu::SamplerDesc {
            name: "gpui-renku-atlas-samp",
            mag_filter: gpu::FilterMode::Nearest,
            min_filter: gpu::FilterMode::Nearest,
            ..Default::default()
        });

        let poly_pages = vec![Self::create_poly_page(&context)];

        let poly_sampler = context.create_sampler(gpu::SamplerDesc {
            name: "gpui-renku-poly-samp",
            mag_filter: gpu::FilterMode::Linear,
            min_filter: gpu::FilterMode::Linear,
            ..Default::default()
        });

        let w = clamp_render_dim(width);
        let h = clamp_render_dim(height);
        let disable_overlay = std::env::var("RENKU_DISABLE_3D_OVERLAY")
            .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let trace_gpu = std::env::var_os("RENKU_GPU_TRACE").is_some();
        let (target, target_view, readback, bytes_per_row, scanout_slots) =
            Self::alloc_targets(&context, w, h, disable_overlay);

        Ok(Self {
            context,
            quad_pipeline,
            quad_opaque_pipeline,
            sprite_pipeline,
            poly_pipeline,
            encoder,
            quad_buffer,
            sprite_buffer,
            poly_buffer,
            atlas_staging,
            atlas_texture,
            atlas_view,
            atlas_sampler,
            poly_pages,
            poly_sampler,
            atlas_initialized: false,
            target_initialized: false,
            target,
            target_view,
            readback,
            straight_readback: Vec::new(),
            transparent: false,
            scanout_slots,
            scanout_slot_idx: 0,
            scanout_slots_presented: false,
            retired_scanout_slots: ScanoutRetirementQueue::new(2),
            disable_overlay,
            trace_gpu,
            width: w,
            height: h,
            bytes_per_row,
            text_config: TextRenderConfig::default(),
            last_sync_point: None,
            device_lost: false,
            scratch: SceneFrameScratch::new(),
            logged_truncation: false,
        })
    }

    fn ensure_gpu_idle(&mut self, timeout_ms: u32) -> bool {
        if self.device_lost {
            return false;
        }
        if let Some(sp) = self.last_sync_point.take() {
            if self.context.wait_for(&sp, timeout_ms) {
                return true;
            }
            self.last_sync_point = Some(sp);
            self.device_lost = true;
            return false;
        }
        true
    }

    fn create_poly_page(context: &gpu::Context) -> PolyAtlasGpuPage {
        let staging = SharedGpuBuffer::create(
            context,
            "gpui-renku-poly-staging",
            (ATLAS_DIM as usize) * (ATLAS_DIM as usize) * 4,
        );
        let texture = context.create_texture(gpu::TextureDesc {
            name: "gpui-renku-poly-tex",
            format: gpu::TextureFormat::Bgra8Unorm,
            size: gpu::Extent {
                width: ATLAS_DIM,
                height: ATLAS_DIM,
                depth: 1,
            },
            array_layer_count: 1,
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            usage: gpu::TextureUsage::RESOURCE | gpu::TextureUsage::COPY,
            external: None,
        });
        let view = context.create_texture_view(
            texture,
            gpu::TextureViewDesc {
                name: "gpui-renku-poly-view",
                format: gpu::TextureFormat::Bgra8Unorm,
                dimension: gpu::ViewDimension::D2,
                subresources: &gpu::TextureSubresources::default(),
            },
        );
        PolyAtlasGpuPage {
            staging,
            texture,
            view,
            initialized: false,
        }
    }

    pub fn set_text_config(&mut self, config: TextRenderConfig) {
        self.text_config = config;
    }

    pub fn text_config(&self) -> TextRenderConfig {
        self.text_config
    }

    pub fn device_name(&self) -> String {
        let info = self.context.device_information();
        format!("{} ({})", info.device_name, info.driver_name)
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

    fn alloc_scanout_slots(
        context: &gpu::Context,
        width: u32,
        height: u32,
        bytes_per_row: u32,
        disable_overlay: bool,
    ) -> Option<[ScanoutSlot; 2]> {
        #[cfg(not(target_os = "windows"))]
        {
            if disable_overlay || !context.supports_renku_scanout_export() {
                return None;
            }
            let (b0, t0) = context.create_renku_scanout_buffer(
                "gpui-renku-scanout-0",
                width,
                height,
                bytes_per_row,
                DRM_FORMAT_ARGB8888,
            )?;
            let Some((b1, t1)) = context.create_renku_scanout_buffer(
                "gpui-renku-scanout-1",
                width,
                height,
                bytes_per_row,
                DRM_FORMAT_ARGB8888,
            ) else {
                context.destroy_buffer(b0);
                return None;
            };
            Some([
                ScanoutSlot {
                    buffer: b0,
                    token: t0,
                },
                ScanoutSlot {
                    buffer: b1,
                    token: t1,
                },
            ])
        }
        #[cfg(target_os = "windows")]
        {
            let _ = (context, width, height, bytes_per_row, disable_overlay);
            None
        }
    }

    fn alloc_targets(
        context: &gpu::Context,
        width: u32,
        height: u32,
        disable_overlay: bool,
    ) -> (
        gpu::Texture,
        gpu::TextureView,
        SharedGpuBuffer,
        u32,
        Option<[ScanoutSlot; 2]>,
    ) {
        let bytes_per_row = align_up(width * 4, 256);
        let readback_capacity = (bytes_per_row as usize).saturating_mul(height as usize);
        let target = context.create_texture(gpu::TextureDesc {
            name: "gpui-renku-target",
            format: gpu::TextureFormat::Bgra8Unorm,
            size: gpu::Extent {
                width,
                height,
                depth: 1,
            },
            array_layer_count: 1,
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            usage: gpu::TextureUsage::TARGET | gpu::TextureUsage::COPY,
            external: None,
        });
        let target_view = context.create_texture_view(
            target,
            gpu::TextureViewDesc {
                name: "gpui-renku-target-view",
                format: gpu::TextureFormat::Bgra8Unorm,
                dimension: gpu::ViewDimension::D2,
                subresources: &gpu::TextureSubresources::default(),
            },
        );
        let readback = SharedGpuBuffer::create(context, "gpui-renku-readback", readback_capacity);
        let scanout_slots =
            Self::alloc_scanout_slots(context, width, height, bytes_per_row, disable_overlay);
        (
            target,
            target_view,
            readback,
            bytes_per_row,
            scanout_slots,
        )
    }

    fn destroy_slot_pair(&self, [s0, s1]: [ScanoutSlot; 2]) {
        self.context.destroy_buffer(s0.buffer);
        self.context.destroy_buffer(s1.buffer);
    }

    fn destroy_scanout_slots(&mut self) {
        if let Some(pair) = self.scanout_slots.take() {
            self.destroy_slot_pair(pair);
        }
        for pair in self.retired_scanout_slots.drain_all() {
            self.destroy_slot_pair(pair);
        }
        self.scanout_slot_idx = 0;
        self.scanout_slots_presented = false;
    }

    /// Reclaims any retired scanout buffers from previous window sizes once
    /// `app_server` / KMS has moved on to the newer underlay token.
    pub fn mark_scanout_presented(&mut self) {
        for pair in self.retired_scanout_slots.on_presented() {
            self.destroy_slot_pair(pair);
        }
    }

    pub fn set_transparent(&mut self, transparent: bool) {
        self.transparent = transparent;
        if !transparent {
            self.straight_readback.clear();
        }
    }

    pub fn is_transparent(&self) -> bool {
        self.transparent
    }

    /// Returns the scanout token of the next ping-pong VRAM slot, if zero-copy
    /// `AS_SET_3D_OVERLAY` export is active on this device.
    pub fn next_scanout_token(&self) -> Option<u32> {
        if self.transparent {
            return None;
        }
        self.scanout_slots
            .as_ref()
            .map(|slots| slots[self.scanout_slot_idx % 2].token)
    }

    /// Lifetime-bound read from `self.readback` (cannot outlive `&self` or survive `resize()`).
    /// Returns `&[]` whenever the device is lost or an in-flight GPU transfer
    /// has not completed, preventing DMA data-race UB.
    fn readback_bytes(&self, len: usize) -> &[u8] {
        let n = len.min(self.readback.capacity);
        let ptr = self.readback.raw.data();
        if !can_readback_safely(
            self.device_lost,
            self.last_sync_point.is_some(),
            n,
            ptr.is_null(),
        ) {
            return &[];
        }
        // SAFETY: `can_readback_safely` verified `!self.device_lost`,
        // `self.last_sync_point.is_none()` (no GPU DMA transfer is in flight),
        // `ptr` is non-null, and `n <= self.readback.capacity`; tying the
        // lifetime to `&self` prevents `resize()` or `Drop` while borrowed.
        unsafe { std::slice::from_raw_parts(ptr, n) }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let w = clamp_render_dim(width);
        let h = clamp_render_dim(height);
        if w == self.width && h == self.height {
            return;
        }
        if !self.ensure_gpu_idle(5000) {
            return;
        }
        if let Some(old_slots) = self.scanout_slots.take()
            && let Some(immediate) = self
                .retired_scanout_slots
                .retire(old_slots, self.scanout_slots_presented)
        {
            self.destroy_slot_pair(immediate);
        }
        self.context.destroy_texture_view(self.target_view);
        self.context.destroy_texture(self.target);
        self.readback.destroy(&self.context);
        let (target, target_view, readback, bytes_per_row, scanout_slots) =
            Self::alloc_targets(&self.context, w, h, self.disable_overlay);
        self.target = target;
        self.target_view = target_view;
        self.target_initialized = false;
        self.readback = readback;
        self.scanout_slots = scanout_slots;
        self.scanout_slot_idx = 0;
        self.scanout_slots_presented = false;
        self.width = w;
        self.height = h;
        self.bytes_per_row = bytes_per_row;
    }

    pub fn draw_scene(&mut self, scene: &Scene, atlas: &RenkuAtlas) -> &[u8] {
        let _ = self.draw_scene_for_present(scene, atlas, false);
        self.cached_readback_bytes()
    }

    /// Returns the CPU readback buffer populated by the most recent frame with
    /// `did_readback == true` (or by [`Self::readback_target`]).
    pub fn cached_readback_bytes(&self) -> &[u8] {
        if self.transparent && !self.straight_readback.is_empty() {
            return &self.straight_readback;
        }
        let total = (self.bytes_per_row as usize).saturating_mul(self.height as usize);
        self.readback_bytes(total)
    }

    fn refresh_straight_readback(&mut self) {
        if !self.transparent {
            return;
        }
        let total = (self.bytes_per_row as usize).saturating_mul(self.height as usize);
        let n = total.min(self.readback.capacity);
        let ptr = self.readback.raw.data();
        if self.device_lost || self.last_sync_point.is_some() || ptr.is_null() || n == 0 {
            self.straight_readback.clear();
            return;
        }
        // SAFETY: GPU idle (`last_sync_point.is_none()`), `ptr` is a valid shared
        // staging allocation of at least `n` bytes, and `straight_readback` is disjoint.
        let src = unsafe { std::slice::from_raw_parts(ptr as *const u8, n) };
        unpremultiply_bgra(src, &mut self.straight_readback);
    }

    /// Performs an on-demand GPU->CPU readback of the already-rendered `self.target`
    /// (used only on rare transition frames where an active underlay is declined,
    /// e.g. dragging a window partially off-screen).
    pub fn readback_target(&mut self) -> &[u8] {
        if !self.ensure_gpu_idle(5000) {
            return self.cached_readback_bytes();
        }
        self.encoder.start();
        {
            let mut transfer = self.encoder.transfer("gpui-renku-ondemand-readback");
            transfer.copy_texture_to_buffer(
                gpu::TexturePiece {
                    texture: self.target,
                    mip_level: 0,
                    array_layer: 0,
                    origin: [0, 0, 0],
                },
                gpu::BufferPiece {
                    buffer: self.readback.raw,
                    offset: 0,
                },
                self.bytes_per_row,
                gpu::Extent {
                    width: self.width,
                    height: self.height,
                    depth: 1,
                },
            );
        }
        let sp = self.context.submit(&mut self.encoder);
        if !self.context.wait_for(&sp, 5000) {
            eprintln!("  [gpui-renku] error: Blade on-demand readback timed out; keeping sync point");
            self.last_sync_point = Some(sp);
        } else {
            self.refresh_straight_readback();
        }
        self.cached_readback_bytes()
    }

    /// Renders `scene` on the GPU and copies into the next ping-pong VRAM DMA-BUF
    /// scanout slot (when available). Skips the GPU->CPU readback copy entirely
    /// when `skip_readback` is `true` and a scanout slot is active.
    ///
    /// Returns `(scanout_token, did_readback)`.
    pub fn draw_scene_for_present(
        &mut self,
        scene: &Scene,
        atlas: &RenkuAtlas,
        skip_readback: bool,
    ) -> (Option<u32>, bool) {
        if !self.ensure_gpu_idle(5000) {
            return (None, false);
        }
        let t_enc0 = std::time::Instant::now();
        let needed_poly_pages = atlas.poly_page_count().clamp(1, MAX_POLY_PAGES);
        while self.poly_pages.len() < needed_poly_pages {
            self.poly_pages.push(Self::create_poly_page(&self.context));
        }

        let max_page_idx = self.poly_pages.len().saturating_sub(1);
        let truncated = self.scratch.prepare(
            scene,
            self.text_config.snap_to_pixels,
            max_page_idx,
            Some((MAX_QUADS, MAX_SPRITES, MAX_POLY_SPRITES)),
        );
        if truncated && !self.logged_truncation {
            self.logged_truncation = true;
            eprintln!(
                "  [gpui-renku] warning: scene primitive count exceeded GPU buffer caps \
                 (quads={}/{MAX_QUADS}, sprites={}/{MAX_SPRITES}, poly={}/{MAX_POLY_SPRITES})",
                scene.quads.len(),
                scene.monochrome_sprites.len(),
                scene.polychrome_sprites.len(),
            );
        }

        if !self.scratch.quads.is_empty() {
            let bytes = bytemuck::cast_slice(&self.scratch.quads);
            write_shared_buffer(&self.context, &self.quad_buffer, bytes);
        }
        if !self.scratch.sprites.is_empty() {
            let bytes = bytemuck::cast_slice(&self.scratch.sprites);
            write_shared_buffer(&self.context, &self.sprite_buffer, bytes);
        }
        if !self.scratch.poly_sprites.is_empty() {
            let bytes = bytemuck::cast_slice(&self.scratch.poly_sprites);
            write_shared_buffer(&self.context, &self.poly_buffer, bytes);
        }

        let mut upload_atlas: Option<AtlasSubrectUpload> = None;
        atlas.upload_dirty_region_checked(|rect, pixels| {
            upload_atlas = stage_atlas_subrect(&self.context, &self.atlas_staging, pixels, 1, rect);
            upload_atlas.is_some()
        });

        let mut poly_uploads: Vec<(usize, AtlasSubrectUpload)> = Vec::new();
        atlas.upload_polychrome_dirty_regions_checked(|page_idx, rect, pixels| {
            if page_idx >= MAX_POLY_PAGES {
                return false;
            }
            while self.poly_pages.len() <= page_idx {
                self.poly_pages.push(Self::create_poly_page(&self.context));
            }
            if let Some(gpu_page) = self.poly_pages.get(page_idx)
                && let Some(up) =
                    stage_atlas_subrect(&self.context, &gpu_page.staging, pixels, 4, rect)
            {
                poly_uploads.push((page_idx, up));
                true
            } else {
                false
            }
        });

        self.encoder.start();
        if !self.target_initialized {
            self.encoder.init_texture(self.target);
            self.target_initialized = true;
        }
        if !self.atlas_initialized {
            self.encoder.init_texture(self.atlas_texture);
            self.atlas_initialized = true;
        }
        for gpu_page in &mut self.poly_pages {
            if !gpu_page.initialized {
                self.encoder.init_texture(gpu_page.texture);
                gpu_page.initialized = true;
            }
        }
        if let Some(up) = upload_atlas {
            let mut transfer = self.encoder.transfer("gpui-atlas-upload");
            transfer.copy_buffer_to_texture(
                self.atlas_staging.at(0),
                up.bytes_per_row,
                gpu::TexturePiece {
                    texture: self.atlas_texture,
                    mip_level: 0,
                    array_layer: 0,
                    origin: [up.rect.x, up.rect.y, 0],
                },
                gpu::Extent {
                    width: up.rect.width,
                    height: up.rect.height,
                    depth: 1,
                },
            );
        }
        for (page_idx, up) in poly_uploads {
            let gpu_page = &self.poly_pages[page_idx];
            let mut transfer = self.encoder.transfer("gpui-poly-upload");
            transfer.copy_buffer_to_texture(
                gpu_page.staging.at(0),
                up.bytes_per_row,
                gpu::TexturePiece {
                    texture: gpu_page.texture,
                    mip_level: 0,
                    array_layer: 0,
                    origin: [up.rect.x, up.rect.y, 0],
                },
                gpu::Extent {
                    width: up.rect.width,
                    height: up.rect.height,
                    depth: 1,
                },
            );
        }

        let vp = Viewport {
            size: [self.width as f32, self.height as f32],
            atlas_size: [ATLAS_DIM as f32, ATLAS_DIM as f32],
            gamma_dark: self.text_config.gamma_dark,
            gamma_light: self.text_config.gamma_light,
            _pad: [0.0, 0.0],
        };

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

        {
            let mut pass = self.encoder.render(
                "gpui-renku-pass",
                gpu::RenderTargetSet {
                    colors: &[gpu::RenderTarget {
                        view: self.target_view,
                        init_op: if fast_opaque_backdrop {
                            gpu::InitOp::DontCare
                        } else if self.transparent {
                            gpu::InitOp::Clear(gpu::TextureColor::TransparentBlack)
                        } else {
                            gpu::InitOp::Clear(gpu::TextureColor::OpaqueBlack)
                        },
                        finish_op: gpu::FinishOp::Store,
                    }],
                    depth_stencil: None,
                },
            );
            for (batch_idx, &batch) in self.scratch.draw_batches.iter().enumerate() {
                match batch {
                    DrawBatch::Quads { mut start, mut count } => {
                        if batch_idx == 0 && fast_opaque_backdrop {
                            let mut rc = pass.with(&self.quad_opaque_pipeline);
                            rc.bind(
                                0,
                                &QuadShaderData {
                                    viewport: vp,
                                    quads: self.quad_buffer.at(0),
                                },
                            );
                            rc.draw(0, 6, 0, 1);
                            start = 1;
                            count -= 1;
                            if count == 0 {
                                continue;
                            }
                        }
                        let mut rc = pass.with(&self.quad_pipeline);
                        rc.bind(
                            0,
                            &QuadShaderData {
                                viewport: vp,
                                quads: self.quad_buffer.at(0),
                            },
                        );
                        rc.draw(0, 6, start, count);
                    }
                    DrawBatch::Poly { page, start, count } => {
                        let poly_view = self.poly_pages[page].view;
                        let mut rc = pass.with(&self.poly_pipeline);
                        rc.bind(
                            0,
                            &SpriteShaderData {
                                viewport: vp,
                                sprites: self.poly_buffer.at(0),
                                atlas_tex: poly_view,
                                atlas_samp: self.poly_sampler,
                            },
                        );
                        rc.draw(0, 6, start, count);
                    }
                    DrawBatch::Sprites { start, count } => {
                        let mut rc = pass.with(&self.sprite_pipeline);
                        rc.bind(
                            0,
                            &SpriteShaderData {
                                viewport: vp,
                                sprites: self.sprite_buffer.at(0),
                                atlas_tex: self.atlas_view,
                                atlas_samp: self.atlas_sampler,
                            },
                        );
                        rc.draw(0, 6, start, count);
                    }
                }
            }
        }
        let exported_scanout = if !self.transparent
            && let Some(slots) = self.scanout_slots.as_ref()
        {
            let idx = self.scanout_slot_idx % 2;
            self.scanout_slot_idx ^= 1;
            let slot = &slots[idx];
            let mut transfer = self.encoder.transfer("gpui-renku-scanout-copy");
            transfer.copy_texture_to_buffer(
                gpu::TexturePiece {
                    texture: self.target,
                    mip_level: 0,
                    array_layer: 0,
                    origin: [0, 0, 0],
                },
                gpu::BufferPiece {
                    buffer: slot.buffer,
                    offset: 0,
                },
                self.bytes_per_row,
                gpu::Extent {
                    width: self.width,
                    height: self.height,
                    depth: 1,
                },
            );
            self.scanout_slots_presented = true;
            Some(slot.token)
        } else {
            None
        };

        let do_readback = !skip_readback || exported_scanout.is_none();
        if do_readback {
            let mut transfer = self.encoder.transfer("gpui-renku-readback");
            transfer.copy_texture_to_buffer(
                gpu::TexturePiece {
                    texture: self.target,
                    mip_level: 0,
                    array_layer: 0,
                    origin: [0, 0, 0],
                },
                gpu::BufferPiece {
                    buffer: self.readback.raw,
                    offset: 0,
                },
                self.bytes_per_row,
                gpu::Extent {
                    width: self.width,
                    height: self.height,
                    depth: 1,
                },
            );
        }
        let t_sub0 = std::time::Instant::now();
        let sp = self.context.submit(&mut self.encoder);
        let t_wait0 = std::time::Instant::now();
        let mut ok = self.context.wait_for(&sp, 5000);
        if !ok {
            eprintln!("  [gpui-renku] warning: Blade frame wait exceeded 5s; waiting 5s more...");
            ok = self.context.wait_for(&sp, 5000);
        }
        let t_done = std::time::Instant::now();
        if !ok {
            eprintln!("  [gpui-renku] error: Blade frame wait timed out after 10s; deferring GPU reuse");
            self.last_sync_point = Some(sp);
            return (None, false);
        }
        if do_readback {
            self.refresh_straight_readback();
        }
        if self.trace_gpu {
            eprintln!(
                "  [gpu-trace] {}x{} q={} s={} p={} batches={} fast_bg={} skip_rb={} did_rb={} enc={:.1}ms sub={:.1}ms wait={:.1}ms tot={:.1}ms",
                self.width,
                self.height,
                self.scratch.quads.len(),
                self.scratch.sprites.len(),
                self.scratch.poly_sprites.len(),
                batch_count,
                fast_opaque_backdrop,
                skip_readback,
                do_readback,
                (t_sub0 - t_enc0).as_secs_f64() * 1000.0,
                (t_wait0 - t_sub0).as_secs_f64() * 1000.0,
                (t_done - t_wait0).as_secs_f64() * 1000.0,
                (t_done - t_enc0).as_secs_f64() * 1000.0,
            );
        }

        (exported_scanout, do_readback)
    }
}

/// Strategy wrapper allowing `RenkuWindow` to render via either GPU
/// (`RenkuBladeRenderer`) or zero-GPU CPU (`RenkuSoftwareRenderer`).
pub enum WindowRenderer {
    Blade(Box<RenkuBladeRenderer>),
    Software(Box<crate::software_renderer::RenkuSoftwareRenderer>),
}

impl WindowRenderer {
    pub fn shared_context(&self) -> Option<Arc<gpu::Context>> {
        match self {
            Self::Blade(r) => Some(r.shared_context()),
            Self::Software(_) => None,
        }
    }

    pub fn device_name(&self) -> String {
        match self {
            Self::Blade(r) => r.device_name(),
            Self::Software(r) => r.device_name(),
        }
    }

    pub fn width(&self) -> u32 {
        match self {
            Self::Blade(r) => r.width(),
            Self::Software(r) => r.width(),
        }
    }

    pub fn height(&self) -> u32 {
        match self {
            Self::Blade(r) => r.height(),
            Self::Software(r) => r.height(),
        }
    }

    pub fn bytes_per_row(&self) -> u32 {
        match self {
            Self::Blade(r) => r.bytes_per_row(),
            Self::Software(r) => r.bytes_per_row(),
        }
    }

    pub fn set_text_config(&mut self, config: TextRenderConfig) {
        match self {
            Self::Blade(r) => r.set_text_config(config),
            Self::Software(r) => r.set_text_config(config),
        }
    }

    pub fn set_transparent(&mut self, transparent: bool) {
        match self {
            Self::Blade(r) => r.set_transparent(transparent),
            Self::Software(r) => r.set_transparent(transparent),
        }
    }

    pub fn is_transparent(&self) -> bool {
        match self {
            Self::Blade(r) => r.is_transparent(),
            Self::Software(r) => r.is_transparent(),
        }
    }

    pub fn text_config(&self) -> TextRenderConfig {
        match self {
            Self::Blade(r) => r.text_config(),
            Self::Software(r) => r.text_config(),
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        match self {
            Self::Blade(r) => r.resize(width, height),
            Self::Software(r) => r.resize(width, height),
        }
    }

    pub fn next_scanout_token(&self) -> Option<u32> {
        match self {
            Self::Blade(r) => r.next_scanout_token(),
            Self::Software(_) => None,
        }
    }

    pub fn mark_scanout_presented(&mut self) {
        if let Self::Blade(r) = self {
            r.mark_scanout_presented();
        }
    }

    pub fn draw_scene(&mut self, scene: &Scene, atlas: &RenkuAtlas) -> &[u8] {
        match self {
            Self::Blade(r) => r.draw_scene(scene, atlas),
            Self::Software(r) => r.draw_scene(scene, atlas),
        }
    }

    pub fn draw_scene_for_present(
        &mut self,
        scene: &Scene,
        atlas: &RenkuAtlas,
        skip_readback: bool,
    ) -> (Option<u32>, bool) {
        match self {
            Self::Blade(r) => r.draw_scene_for_present(scene, atlas, skip_readback),
            Self::Software(r) => r.draw_scene_for_present(scene, atlas, skip_readback),
        }
    }

    pub fn cached_readback_bytes(&self) -> &[u8] {
        match self {
            Self::Blade(r) => r.cached_readback_bytes(),
            Self::Software(r) => r.cached_readback_bytes(),
        }
    }

    pub fn readback_target(&mut self) -> &[u8] {
        match self {
            Self::Blade(r) => r.readback_target(),
            Self::Software(r) => r.cached_readback_bytes(),
        }
    }
}

impl Drop for RenkuBladeRenderer {
    fn drop(&mut self) {
        if let Some(sp) = self.last_sync_point.take()
            && !self.context.wait_for(&sp, 5000)
        {
            // GPU submission is still live; skip destroying in-flight Vulkan
            // child resources and keep `self.context` alive so `Context::drop`
            // does not hang in `vkQueueWaitIdle` or call `vkDestroyDevice` over
            // leaked child objects (process exit reclaims cleanly).
            eprintln!("  [gpui-renku] error: GPU still busy on Drop; skipping resource destroy to avoid UAF");
            std::mem::forget(Arc::clone(&self.context));
            return;
        }
        self.destroy_scanout_slots();
        self.context.destroy_texture_view(self.target_view);
        self.context.destroy_texture(self.target);
        self.readback.destroy(&self.context);
        self.context.destroy_sampler(self.poly_sampler);
        for page in self.poly_pages.drain(..) {
            self.context.destroy_texture_view(page.view);
            self.context.destroy_texture(page.texture);
            page.staging.destroy(&self.context);
        }
        self.poly_buffer.destroy(&self.context);
        self.context.destroy_sampler(self.atlas_sampler);
        self.context.destroy_texture_view(self.atlas_view);
        self.context.destroy_texture(self.atlas_texture);
        self.atlas_staging.destroy(&self.context);
        self.sprite_buffer.destroy(&self.context);
        self.quad_buffer.destroy(&self.context);
        self.context.destroy_command_encoder(&mut self.encoder);
        self.context.destroy_render_pipeline(&mut self.poly_pipeline);
        self.context.destroy_render_pipeline(&mut self.sprite_pipeline);
        self.context.destroy_render_pipeline(&mut self.quad_opaque_pipeline);
        self.context.destroy_render_pipeline(&mut self.quad_pipeline);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draw_batches_preserve_z_order_across_quads_and_sprites() {
        // Underlying button quad (10), button text (20), modal quad (100), modal icon (105), modal text (110)
        let batches = build_draw_batches(&[10, 100], &[(105, 0)], &[20, 110]);
        assert_eq!(
            batches,
            vec![
                DrawBatch::Quads { start: 0, count: 1 },
                DrawBatch::Sprites { start: 0, count: 1 },
                DrawBatch::Quads { start: 1, count: 1 },
                DrawBatch::Poly {
                    page: 0,
                    start: 0,
                    count: 1,
                },
                DrawBatch::Sprites { start: 1, count: 1 },
            ]
        );
    }
    use gpui::{
        AtlasTextureId, AtlasTextureKind, AtlasTile, Bounds, ContentMask, DevicePixels, Hsla,
        Point, ScaledPixels, Size, TileId, TransformationMatrix,
    };

    #[test]
    fn sprite_to_gpu_snaps_fractional_glyph_bounds_to_integers() {
        let sp = ScaledPixels;
        let sprite = MonochromeSprite {
            order: 1,
            animation: Default::default(),
            tile: AtlasTile {
                texture_id: AtlasTextureId {
                    index: 0,
                    kind: AtlasTextureKind::Monochrome,
                },
                tile_id: TileId(1),
                padding: 0,
                bounds: Bounds {
                    origin: Point {
                        x: DevicePixels(4),
                        y: DevicePixels(8),
                    },
                    size: Size {
                        width: DevicePixels(10),
                        height: DevicePixels(14),
                    },
                },
            },
            bounds: Bounds {
                origin: Point {
                    x: sp(12.4),
                    y: sp(20.6),
                },
                size: Size {
                    width: sp(10.2),
                    height: sp(13.8),
                },
            },
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: Point {
                        x: sp(0.0),
                        y: sp(0.0),
                    },
                    size: Size {
                        width: sp(640.0),
                        height: sp(400.0),
                    },
                },
            },
            color: Hsla::black(),
            transformation: TransformationMatrix::unit(),
        };
        let gpu_snapped = sprite_to_gpu(&sprite, true);
        assert_eq!(gpu_snapped.bounds, [12.0, 21.0, 10.0, 14.0]);
        let gpu_unsnapped = sprite_to_gpu(&sprite, false);
        assert_eq!(gpu_unsnapped.bounds, [12.4, 20.6, 10.2, 13.8]);
    }

    #[test]
    fn render_dimensions_clamp_safely_within_gpu_limits() {
        assert_eq!(clamp_render_dim(0), 1);
        assert_eq!(clamp_render_dim(720), 720);
        assert_eq!(clamp_render_dim(u32::MAX), MAX_RENDER_DIM);
        assert_eq!(align_up(clamp_render_dim(u32::MAX) * 4, 256), MAX_RENDER_DIM * 4);
    }

    #[test]
    fn safe_background_extractor_matches_exact_rgba_without_unsafe() {
        let bg: gpui::Background = gpui::rgba(0x33669880).into();
        let got = solid_bg_extract::extract_rgba(&bg);
        let expected: Rgba = gpui::rgba(0x33669880);
        assert!((got[0] - expected.r).abs() < 1e-3);
        assert!((got[1] - expected.g).abs() < 1e-3);
        assert!((got[2] - expected.b).abs() < 1e-3);
        assert!((got[3] - expected.a).abs() < 1e-3);
    }

    #[test]
    fn build_draw_batches_handles_empty_coalescing_and_single_streams() {
        assert!(build_draw_batches(&[], &[], &[]).is_empty());
        assert_eq!(
            build_draw_batches(&[1, 2, 3], &[], &[]),
            vec![DrawBatch::Quads { start: 0, count: 3 }]
        );
        assert_eq!(
            build_draw_batches(&[], &[(4, 0), (5, 0)], &[]),
            vec![DrawBatch::Poly {
                page: 0,
                start: 0,
                count: 2,
            }]
        );
        assert_eq!(
            build_draw_batches(&[], &[], &[7, 8, 9]),
            vec![DrawBatch::Sprites { start: 0, count: 3 }]
        );
        // Tie orders: quads <= poly <= sprites deterministic merge
        assert_eq!(
            build_draw_batches(&[5, 5], &[(5, 0)], &[5]),
            vec![
                DrawBatch::Quads { start: 0, count: 2 },
                DrawBatch::Poly {
                    page: 0,
                    start: 0,
                    count: 1,
                },
                DrawBatch::Sprites { start: 0, count: 1 },
            ]
        );
    }

    #[test]
    fn poly_sprite_to_gpu_rounds_bounds_and_preserves_opacity() {
        let sprite = PolychromeSprite {
            order: 3,
            pad: 0,
            tile: AtlasTile {
                texture_id: AtlasTextureId {
                    index: 1,
                    kind: AtlasTextureKind::Polychrome,
                },
                tile_id: TileId(7),
                padding: 0,
                bounds: Bounds {
                    origin: Point {
                        x: DevicePixels(10),
                        y: DevicePixels(20),
                    },
                    size: Size {
                        width: DevicePixels(16),
                        height: DevicePixels(16),
                    },
                },
            },
            bounds: Bounds {
                origin: Point {
                    x: ScaledPixels(5.4),
                    y: ScaledPixels(8.6),
                },
                size: Size {
                    width: ScaledPixels(16.2),
                    height: ScaledPixels(15.8),
                },
            },
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: Point {
                        x: ScaledPixels(0.0),
                        y: ScaledPixels(0.0),
                    },
                    size: Size {
                        width: ScaledPixels(100.0),
                        height: ScaledPixels(100.0),
                    },
                },
            },
            corner_radii: Default::default(),
            grayscale: false.into(),
            opacity: 0.75,
        };
        let gpu = poly_sprite_to_gpu(&sprite);
        assert_eq!(gpu.bounds, [5.0, 9.0, 16.0, 16.0]);
        assert_eq!(gpu.uv_bounds, [10.0, 20.0, 16.0, 16.0]);
        assert_eq!(gpu.color_rgba, [1.0, 1.0, 1.0, 0.75]);
    }

    #[test]
    fn pack_atlas_subrect_packs_only_dirty_rows_with_aligned_pitch() {
        let bpp = 4u32;
        let mut full = vec![0u8; (ATLAS_DIM * ATLAS_DIM * bpp) as usize];
        // Write a 3x2 distinctive sub-rect at (5, 7)
        let rect = crate::atlas::DirtyRect {
            x: 5,
            y: 7,
            width: 3,
            height: 2,
        };
        for row in 0..rect.height {
            for col in 0..rect.width {
                let off = (((rect.y + row) * ATLAS_DIM + (rect.x + col)) * bpp) as usize;
                full[off] = (row as u8) * 10 + (col as u8) + 1;
                full[off + 1] = 0xAA;
                full[off + 2] = 0xBB;
                full[off + 3] = 0xFF;
            }
        }
        let mut dst = vec![0u8; 256];
        let pitch = pack_atlas_subrect_into(&full, bpp, rect, &mut dst)
            .expect("sub-rect packing must succeed");
        // 3 * 4 = 12 bytes -> 16-byte aligned pitch
        assert_eq!(pitch, 16);
        assert_eq!(&dst[0..4], &[1, 0xAA, 0xBB, 0xFF]);
        assert_eq!(&dst[4..8], &[2, 0xAA, 0xBB, 0xFF]);
        assert_eq!(&dst[8..12], &[3, 0xAA, 0xBB, 0xFF]);
        assert_eq!(&dst[16..20], &[11, 0xAA, 0xBB, 0xFF]);
        assert_eq!(&dst[24..28], &[13, 0xAA, 0xBB, 0xFF]);

        // Monochrome R8 (bpp = 1) full-width band fast path + edge-case rejections
        let mut mono = vec![0u8; (ATLAS_DIM * ATLAS_DIM) as usize];
        let band = crate::atlas::DirtyRect {
            x: 0,
            y: 10,
            width: ATLAS_DIM,
            height: 2,
        };
        mono[(10 * ATLAS_DIM + 42) as usize] = 0x77;
        mono[(11 * ATLAS_DIM + 2047) as usize] = 0x99;
        let mut mono_dst = vec![0u8; (ATLAS_DIM * 2) as usize];
        let mono_pitch =
            pack_atlas_subrect_into(&mono, 1, band, &mut mono_dst).expect("band pack succeeds");
        assert_eq!(mono_pitch, ATLAS_DIM);
        assert_eq!(mono_dst[42], 0x77);
        assert_eq!(mono_dst[(ATLAS_DIM + 2047) as usize], 0x99);

        // Reject out-of-bounds, zero-width, and undersized destination cleanly
        assert_eq!(
            pack_atlas_subrect_into(
                &mono,
                1,
                crate::atlas::DirtyRect {
                    x: ATLAS_DIM - 4,
                    y: 0,
                    width: 8,
                    height: 1,
                },
                &mut mono_dst,
            ),
            None
        );
        assert_eq!(
            pack_atlas_subrect_into(
                &mono,
                1,
                crate::atlas::DirtyRect {
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 4,
                },
                &mut mono_dst,
            ),
            None
        );
        let mut tiny_dst = vec![0u8; 8];
        assert_eq!(pack_atlas_subrect_into(&full, 4, rect, &mut tiny_dst), None);
    }

    #[test]
    fn scanout_retirement_queue_defers_presented_slots_for_two_frames() {
        let mut q: ScanoutRetirementQueue<u32> = ScanoutRetirementQueue::new(2);
        // Unpresented slot is returned immediately for immediate destruction
        assert_eq!(q.retire(10, false), Some(10));
        assert_eq!(q.pending_len(), 0);

        // Presented slot is held alive across 2 subsequent presents so KMS/VSync
        // finishes scanning it out before Vulkan frees the buffer.
        assert_eq!(q.retire(20, true), None);
        assert_eq!(q.pending_len(), 1);
        assert!(q.on_presented().is_empty()); // present_seq = 1
        assert_eq!(q.pending_len(), 1);
        assert_eq!(q.on_presented(), vec![20]); // present_seq = 2 -> reclaimed!
        assert_eq!(q.pending_len(), 0);

        // Multiple staggered resizes reclaim in FIFO order and drain_all frees everything
        assert_eq!(q.retire(30, true), None);
        assert!(q.on_presented().is_empty()); // seq = 3
        assert_eq!(q.retire(40, true), None);
        assert_eq!(q.on_presented(), vec![30]); // seq = 4 -> 30 reclaimed, 40 still alive
        assert_eq!(q.pending_len(), 1);
        assert_eq!(q.drain_all(), vec![40]);
        assert_eq!(q.pending_len(), 0);
    }

    #[test]
    fn draw_batches_split_polychrome_sprites_by_atlas_page_in_z_order() {
        let batches = build_draw_batches(&[10], &[(20, 0), (25, 0), (30, 1), (35, 0)], &[40]);
        assert_eq!(
            batches,
            vec![
                DrawBatch::Quads { start: 0, count: 1 },
                DrawBatch::Poly {
                    page: 0,
                    start: 0,
                    count: 2,
                },
                DrawBatch::Poly {
                    page: 1,
                    start: 2,
                    count: 1,
                },
                DrawBatch::Poly {
                    page: 0,
                    start: 3,
                    count: 1,
                },
                DrawBatch::Sprites { start: 0, count: 1 },
            ]
        );
    }

    #[test]
    fn poly_batch_does_not_swallow_higher_order_poly_before_same_order_quads() {
        // Reproduces full-screen wallpaper (poly order 1) under a panel/badge
        // quad (order 2) that contains a foreground icon (poly order 2).
        // Poly at order 2 must draw AFTER quads at order 2, not be merged into
        // the order-1 wallpaper poly batch.
        let batches = build_draw_batches(&[1, 2, 2], &[(1, 0), (2, 0), (2, 0)], &[2]);
        assert_eq!(
            batches,
            vec![
                DrawBatch::Quads { start: 0, count: 1 },
                DrawBatch::Poly {
                    page: 0,
                    start: 0,
                    count: 1,
                },
                DrawBatch::Quads { start: 1, count: 2 },
                DrawBatch::Poly {
                    page: 0,
                    start: 1,
                    count: 2,
                },
                DrawBatch::Sprites { start: 0, count: 1 },
            ]
        );
    }

    #[test]
    fn opaque_fullscreen_backdrop_detection_matches_only_full_viewport_opaque_plain_quads() {
        let full = GpuQuad {
            bounds: [0.0, 0.0, 2048.0, 1280.0],
            clip: [0.0, 0.0, 2048.0, 1280.0],
            bg_rgba: [0.2, 0.4, 0.6, 1.0],
            border_rgba: [0.0, 0.0, 0.0, 0.0],
            radii: [0.0; 4],
            borders: [0.0; 4],
        };
        assert!(is_opaque_fullscreen_backdrop(&full, 2048, 1280));

        // Translucent backdrop cannot skip clear/blending
        let mut semi = full;
        semi.bg_rgba[3] = 0.85;
        assert!(!is_opaque_fullscreen_backdrop(&semi, 2048, 1280));

        // Rounded corners need alpha-blended SDF edges
        let mut rounded = full;
        rounded.radii = [8.0, 8.0, 8.0, 8.0];
        assert!(!is_opaque_fullscreen_backdrop(&rounded, 2048, 1280));

        // Visible border needs SDF border blend; invisible border (alpha == 0) is fine
        let mut bordered = full;
        bordered.borders = [1.0; 4];
        bordered.border_rgba = [1.0, 1.0, 1.0, 1.0];
        assert!(!is_opaque_fullscreen_backdrop(&bordered, 2048, 1280));
        bordered.border_rgba[3] = 0.0;
        assert!(is_opaque_fullscreen_backdrop(&bordered, 2048, 1280));

        // Smaller bounds or smaller clip cannot skip clear
        let mut partial = full;
        partial.bounds[2] = 2047.0;
        assert!(!is_opaque_fullscreen_backdrop(&partial, 2048, 1280));

        let mut clipped = full;
        clipped.clip = [10.0, 0.0, 2038.0, 1280.0];
        assert!(!is_opaque_fullscreen_backdrop(&clipped, 2048, 1280));
    }

    #[test]
    fn readback_guard_rejects_inflight_sync_device_lost_zero_len_and_null_ptr() {
        assert!(can_readback_safely(false, false, 16, false));
        assert!(!can_readback_safely(true, false, 16, false));
        assert!(!can_readback_safely(false, true, 16, false));
        assert!(!can_readback_safely(false, false, 0, false));
        assert!(!can_readback_safely(false, false, 16, true));
    }

    #[test]
    fn scene_frame_scratch_reuses_buffers_caches_backgrounds_and_reports_truncation() {
        let mut scratch = SceneFrameScratch::new();
        let mut scene = Scene::default();
        for i in 0..3u32 {
            scene.quads.push(Quad {
                order: 10 - i,
                bounds: Bounds {
                    origin: Point {
                        x: ScaledPixels(0.0),
                        y: ScaledPixels(0.0),
                    },
                    size: Size {
                        width: ScaledPixels(10.0),
                        height: ScaledPixels(10.0),
                    },
                },
                content_mask: ContentMask {
                    bounds: Bounds {
                        origin: Point {
                            x: ScaledPixels(0.0),
                            y: ScaledPixels(0.0),
                        },
                        size: Size {
                            width: ScaledPixels(100.0),
                            height: ScaledPixels(100.0),
                        },
                    },
                },
                background: gpui::rgba(0x336698ff).into(),
                border_color: Hsla::transparent_black(),
                corner_radii: Default::default(),
                border_widths: Default::default(),
                border_style: Default::default(),
            });
        }
        assert!(scratch.prepare(&scene, true, 0, Some((2, 10, 10))));
        assert_eq!(scratch.quads.len(), 2);
        assert_eq!(scratch.bg_cache.len(), 1);
        assert!(!scratch.prepare(&scene, true, 0, None));
        assert_eq!(scratch.quads.len(), 3);
        assert_eq!(scratch.bg_cache.len(), 1);
    }

    #[test]
    fn unpremultiply_bgra_recovers_straight_alpha_and_preserves_extremes() {
        let premul = [
            0u8, 0, 0, 0,         // transparent -> [0, 0, 0, 0]
            10, 20, 30, 0,        // garbage RGB with alpha=0 -> [0, 0, 0, 0]
            40, 80, 120, 255,     // opaque -> unchanged
            128, 128, 128, 128,   // 50% premul white -> straight white [255, 255, 255, 128]
            64, 32, 0, 128,       // 50% premul (B=128, G=64, R=0) -> [128, 64, 0, 128]
            200, 100, 50, 100,    // out-of-range premul clamps cleanly to 255
        ];
        let mut out = Vec::new();
        unpremultiply_bgra(&premul, &mut out);
        assert_eq!(&out[0..4], &[0, 0, 0, 0]);
        assert_eq!(&out[4..8], &[0, 0, 0, 0]);
        assert_eq!(&out[8..12], &[40, 80, 120, 255]);
        assert_eq!(&out[12..16], &[255, 255, 255, 128]);
        assert!((out[16] as i16 - 128).abs() <= 1);
        assert!((out[17] as i16 - 64).abs() <= 1);
        assert_eq!(out[18], 0);
        assert_eq!(out[19], 128);
        assert_eq!(out[20], 255);
        assert_eq!(out[21], 255);
        assert_eq!(out[23], 100);
    }

    #[test]
    fn text_render_config_maps_antialiasing_hinting_and_filter_weight() {
        let off = TextRenderConfig::from_antialiasing(true, renku_window::HintingMode::Off, 120);
        assert!(!off.snap_to_pixels);

        let on = TextRenderConfig::from_antialiasing(true, renku_window::HintingMode::On, 120);
        assert!(on.snap_to_pixels);

        let mono = TextRenderConfig::from_antialiasing(
            false,
            renku_window::HintingMode::MonospacedOnly,
            255,
        );
        assert!(mono.snap_to_pixels);

        // Grayscale ignores average_weight (matches disabled Appearance slider)
        let gray0 = TextRenderConfig::from_antialiasing(false, renku_window::HintingMode::On, 0);
        let gray255 =
            TextRenderConfig::from_antialiasing(false, renku_window::HintingMode::On, 255);
        assert_eq!(gray0, gray255);

        // LCD subpixel monotonically softens gamma from weight 0 -> 255
        let sub0 = TextRenderConfig::from_antialiasing(true, renku_window::HintingMode::On, 0);
        let sub255 = TextRenderConfig::from_antialiasing(true, renku_window::HintingMode::On, 255);
        assert!(sub0.gamma_dark < on.gamma_dark && on.gamma_dark < sub255.gamma_dark);
        assert!(sub0.gamma_light < on.gamma_light && on.gamma_light < sub255.gamma_light);
    }
}

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Pure-Rust `PlatformTextSystem` for RenkuOS using `fontdue`.
//! Discovers RenkuOS system fonts in `/boot/system/data/fonts/ttfonts/`
//! (`NotoSans-Regular.ttf`, `NotoSans-Bold.ttf`, etc.) and rasterizes crisp
//! antialiased monochrome glyphs into `RenkuAtlas` for Blade GPU rendering.

use anyhow::{Result, anyhow};
use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, FontWeight, GlyphId, LineLayout,
    Pixels, PlatformTextSystem, Point, RenderGlyphParams, ShapedGlyph, ShapedGlyphs, ShapedRun,
    Size, TextRenderingMode, px,
};
use parking_lot::RwLock;
use std::borrow::Cow;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Maximum font file size read from disk (32 MiB) to prevent OOM DoS from
/// corrupted or attacker-planted files in user font directories.
const MAX_FONT_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// Upper bound on rasterized glyph pixel size (prevents OOM from NaN/Infinity/huge sizes).
const MAX_GLYPH_PX_SIZE: f32 = 512.0;

#[inline]
fn sanitize_px_size(font_size: Pixels, scale_factor: f32) -> f32 {
    let f = f32::from(font_size);
    let s = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let prod = f * s;
    if prod.is_finite() {
        prod.clamp(1.0, MAX_GLYPH_PX_SIZE)
    } else {
        12.0
    }
}

fn read_bounded_font_file(path: &Path) -> Option<Vec<u8>> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = opts.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_FONT_FILE_BYTES {
        return None;
    }
    let mut buf = Vec::with_capacity(meta.len().min(MAX_FONT_FILE_BYTES) as usize);
    file.take(MAX_FONT_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if (buf.len() as u64) > MAX_FONT_FILE_BYTES {
        return None;
    }
    Some(buf)
}

fn user_font_dir() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        let p = Path::new(&home);
        if p.is_absolute()
            && !home.contains('\0')
            && !p
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return p.join("config/non-packaged/data/fonts");
        }
    }
    PathBuf::from("/boot/home/config/non-packaged/data/fonts")
}

/// Live RenkuOS Appearance -> Antialiasing configuration applied during glyph
/// layout (hinting) and rasterization (LCD subpixel edge-filter weight).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AntialiasingConfig {
    pub subpixel_antialiasing: bool,
    pub hinting_mode: renku_window::HintingMode,
    pub average_weight: u8,
    pub subpixel_ordering_regular: bool,
}

impl Default for AntialiasingConfig {
    fn default() -> Self {
        Self {
            subpixel_antialiasing: true,
            hinting_mode: renku_window::HintingMode::On,
            average_weight: 120,
            subpixel_ordering_regular: true,
        }
    }
}

impl AntialiasingConfig {
    pub fn from_system() -> Self {
        if let Some(raw) = renku_window::query_system_theme() {
            Self {
                subpixel_antialiasing: raw.subpixel_antialiasing != 0,
                hinting_mode: renku_window::HintingMode::from_raw(raw.hinting_mode),
                average_weight: raw.average_weight.min(255) as u8,
                subpixel_ordering_regular: raw.subpixel_ordering_regular != 0,
            }
        } else {
            Self::default()
        }
    }
}

struct LoadedFont {
    family: String,
    bold: bool,
    is_monospaced: bool,
    is_custom: bool,
    font: fontdue::Font,
}

pub struct RenkuTextSystem {
    fonts: RwLock<Vec<LoadedFont>>,
    aa: RwLock<AntialiasingConfig>,
    system_font_prefs: RwLock<[Option<(String, String)>; 4]>,
}

fn family_is_monospaced(family: &str) -> bool {
    let low = family.to_ascii_lowercase();
    low.contains("mono")
        || low.contains("courier")
        || low.contains("console")
        || low.contains("fixed")
        || low.contains("code")
}

/// Applies Haiku's horizontal 3-tap FIR low-pass filter controlled by
/// `average_weight` (`0..=255`) in LCD subpixel mode to smooth horizontal
/// glyph stem edges without blurring vertical metrics.
pub(crate) fn apply_subpixel_average_filter(
    bitmap: &mut [u8],
    width: usize,
    height: usize,
    average_weight: u8,
) {
    if average_weight == 0 || width < 3 || height == 0 || bitmap.len() < width * height {
        return;
    }
    // Side tap weight reaches 0.25 at average_weight = 255 (classic [0.25, 0.5, 0.25] FIR).
    let side = (average_weight as f32 / 255.0) * 0.25;
    let center = 1.0 - 2.0 * side;
    let mut row_tmp = vec![0u8; width];
    for y in 0..height {
        let row_off = y * width;
        let row = &bitmap[row_off..row_off + width];
        row_tmp[0] = ((row[0] as f32) * (center + side) + (row[1] as f32) * side + 0.5)
            .clamp(0.0, 255.0) as u8;
        for x in 1..width - 1 {
            let v = (row[x - 1] as f32) * side
                + (row[x] as f32) * center
                + (row[x + 1] as f32) * side;
            row_tmp[x] = (v + 0.5).clamp(0.0, 255.0) as u8;
        }
        row_tmp[width - 1] =
            ((row[width - 2] as f32) * side + (row[width - 1] as f32) * (center + side) + 0.5)
                .clamp(0.0, 255.0) as u8;
        bitmap[row_off..row_off + width].copy_from_slice(&row_tmp);
    }
}

fn font_stem_matches_family(stem: &str, family: &str) -> bool {
    let fam_norm: String = family
        .chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let base = stem.split(['-', '_']).next().unwrap_or(stem);
    let base_norm: String = base
        .chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    !fam_norm.is_empty() && base_norm == fam_norm
}

impl Default for RenkuTextSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl RenkuTextSystem {
    fn query_all_system_font_prefs() -> [Option<(String, String)>; 4] {
        [
            renku_window::query_system_font(renku_window::SystemFontKind::Plain),
            renku_window::query_system_font(renku_window::SystemFontKind::Bold),
            renku_window::query_system_font(renku_window::SystemFontKind::Fixed),
            renku_window::query_system_font(renku_window::SystemFontKind::Menu),
        ]
    }

    fn load_system_fonts(prefs: &[Option<(String, String)>; 4]) -> Vec<LoadedFont> {
        let mut loaded = Vec::new();
        let font_dirs = [
            user_font_dir(),
            PathBuf::from("/boot/system/data/fonts/ttfonts"),
            PathBuf::from("/boot/system/data/fonts/otfonts"),
        ];

        let mut try_load_match =
            |target: &Option<(String, String)>, is_bold: bool, force_mono: bool| {
                let Some((fam, sty)) = target else {
                    return;
                };
                if loaded
                    .iter()
                    .any(|f: &LoadedFont| f.family.eq_ignore_ascii_case(fam) && f.bold == is_bold)
                {
                    return;
                }
                let sty_lower = sty.to_ascii_lowercase();
                let want_regular = !is_bold
                    && (sty_lower.contains("regular")
                        || sty_lower.contains("book")
                        || sty_lower.contains("roman")
                        || sty_lower.is_empty());

                for dir in &font_dirs {
                    let Ok(entries) = std::fs::read_dir(dir) else {
                        continue;
                    };
                    for entry in entries.flatten() {
                        let path = entry.path();
                        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                            continue;
                        };
                        if !ext.eq_ignore_ascii_case("ttf") && !ext.eq_ignore_ascii_case("otf") {
                            continue;
                        }
                        let stem = path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or_default();
                        if !font_stem_matches_family(stem, fam) {
                            continue;
                        }
                        let stem_low = stem.to_ascii_lowercase();
                        let is_italic =
                            stem_low.contains("italic") || stem_low.contains("oblique");
                        if is_italic && !sty_lower.contains("italic") {
                            continue;
                        }
                        let file_is_bold =
                            stem_low.contains("bold") && !stem_low.contains("semibold");
                        let matches_style = if is_bold {
                            file_is_bold
                        } else if want_regular {
                            stem_low.contains("regular")
                                || stem_low.contains("book")
                                || (!stem_low.contains("bold")
                                    && !stem_low.contains("light")
                                    && !stem_low.contains("thin")
                                    && !stem_low.contains("medium")
                                    && !stem_low.contains("condensed"))
                        } else {
                            stem_low.contains(&sty_lower)
                        };
                        if !matches_style {
                            continue;
                        }
                        if let Some(bytes) = read_bounded_font_file(&path)
                            && let Ok(font) =
                                fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())
                        {
                            loaded.push(LoadedFont {
                                family: fam.clone(),
                                bold: is_bold,
                                is_monospaced: force_mono || family_is_monospaced(fam),
                                is_custom: false,
                                font,
                            });
                            return;
                        }
                    }
                }
            };

        try_load_match(&prefs[0], false, false);
        try_load_match(&prefs[1], true, false);
        try_load_match(&prefs[2], false, true);
        try_load_match(&prefs[3], false, false);

        // 2. Standard RenkuOS / Haiku & Linux host fallbacks
        let candidates: &[(&str, &str, bool, bool)] = &[
            (
                "/boot/system/data/fonts/ttfonts/NotoSans-Regular.ttf",
                "Noto Sans",
                false,
                false,
            ),
            (
                "/boot/system/data/fonts/ttfonts/NotoSans-Bold.ttf",
                "Noto Sans",
                true,
                false,
            ),
            (
                "/boot/system/data/fonts/ttfonts/NotoSans-SemiBold.ttf",
                "Noto Sans",
                true,
                false,
            ),
            (
                "/boot/system/data/fonts/ttfonts/NotoSansMono-Regular.ttf",
                "Noto Sans Mono",
                false,
                true,
            ),
            // Linux host fallbacks for TDD unit tests
            (
                "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
                "Noto Sans",
                false,
                false,
            ),
            (
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "Noto Sans",
                false,
                false,
            ),
            (
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                "Noto Sans",
                true,
                false,
            ),
            (
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                "Noto Sans Mono",
                false,
                true,
            ),
            (
                "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                "Noto Sans",
                false,
                false,
            ),
        ];

        for &(path, family, bold, is_monospaced) in candidates {
            if loaded
                .iter()
                .any(|f| f.family.eq_ignore_ascii_case(family) && f.bold == bold)
            {
                continue;
            }
            if let Some(bytes) = read_bounded_font_file(Path::new(path))
                && let Ok(font) = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())
            {
                loaded.push(LoadedFont {
                    family: family.to_string(),
                    bold,
                    is_monospaced,
                    is_custom: false,
                    font,
                });
            }
        }
        loaded
    }

    pub fn new() -> Self {
        let prefs = Self::query_all_system_font_prefs();
        let loaded = Self::load_system_fonts(&prefs);
        Self {
            fonts: RwLock::new(loaded),
            aa: RwLock::new(AntialiasingConfig::from_system()),
            system_font_prefs: RwLock::new(prefs),
        }
    }

    /// Returns the active antialiasing & hinting configuration.
    pub fn antialiasing(&self) -> AntialiasingConfig {
        *self.aa.read()
    }

    /// Updates the antialiasing & hinting configuration; returns `true` if it changed.
    pub fn set_antialiasing(&self, config: AntialiasingConfig) -> bool {
        let mut guard = self.aa.write();
        if *guard == config {
            return false;
        }
        *guard = config;
        true
    }

    /// Re-queries live system fonts (`be_plain_font`, `be_bold_font`, `be_fixed_font`,
    /// `menu_info`) and Appearance antialiasing preferences. Returns `true` if either
    /// system fonts or antialiasing configuration changed (caller should invalidate
    /// cached glyph atlas tiles).
    pub fn reload_system_preferences(&self) -> bool {
        let mut changed = self.set_antialiasing(AntialiasingConfig::from_system());
        let next_prefs = Self::query_all_system_font_prefs();
        let fonts_changed = {
            let mut prefs_guard = self.system_font_prefs.write();
            if *prefs_guard != next_prefs {
                *prefs_guard = next_prefs.clone();
                true
            } else {
                false
            }
        };
        if fonts_changed {
            let mut fresh = Self::load_system_fonts(&next_prefs);
            let mut guard = self.fonts.write();
            let custom: Vec<LoadedFont> = guard.drain(..).filter(|f| f.is_custom).collect();
            fresh.extend(custom);
            *guard = fresh;
            changed = true;
        }
        changed
    }

    fn resolve_font_index(fonts: &[LoadedFont], font_id: FontId) -> usize {
        if fonts.is_empty() {
            0
        } else {
            font_id.0.min(fonts.len() - 1)
        }
    }
}

impl PlatformTextSystem for RenkuTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        let mut guard = self.fonts.write();
        for data in fonts {
            let font = fontdue::Font::from_bytes(data.as_ref(), fontdue::FontSettings::default())
                .map_err(|e| anyhow!("failed to parse font: {e}"))?;
            let family = font
                .name()
                .map(|s| s.to_string())
                .unwrap_or_else(|| "Custom".to_string());
            let low = family.to_ascii_lowercase();
            let bold = low.contains("bold") || low.contains("heavy") || low.contains("black");
            let is_monospaced = family_is_monospaced(&family);
            guard.push(LoadedFont {
                family,
                bold,
                is_monospaced,
                is_custom: true,
                font,
            });
        }
        Ok(())
    }

    fn all_font_names(&self) -> Vec<String> {
        let guard = self.fonts.read();
        let mut names: Vec<String> = guard.iter().map(|f| f.family.clone()).collect();
        names.sort();
        names.dedup();
        names
    }

    fn font_id(&self, descriptor: &Font) -> Result<FontId> {
        let guard = self.fonts.read();
        if guard.is_empty() {
            return Err(anyhow!("no system fonts loaded"));
        }
        let want_bold = descriptor.weight >= FontWeight::SEMIBOLD;

        // Exact family + weight match (case-insensitive, zero heap allocation).
        if let Some(idx) = guard
            .iter()
            .position(|f| f.family.eq_ignore_ascii_case(&descriptor.family) && f.bold == want_bold)
        {
            return Ok(FontId(idx));
        }
        // Weight match on default font
        if let Some(idx) = guard.iter().position(|f| f.bold == want_bold) {
            return Ok(FontId(idx));
        }
        Ok(FontId(0))
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        let guard = self.fonts.read();
        let idx = font_id.0.min(guard.len().saturating_sub(1));
        if let Some(loaded) = guard.get(idx) {
            let units = loaded.font.units_per_em();
            let lm = loaded.font.horizontal_line_metrics(units);
            let (ascent, descent, line_gap) = match lm {
                Some(m) => (m.ascent, m.descent, m.line_gap),
                None => (units * 0.8, -units * 0.2, 0.0),
            };
            return FontMetrics {
                units_per_em: units as u32,
                ascent,
                descent,
                line_gap,
                underline_position: -units * 0.1,
                underline_thickness: units * 0.06,
                cap_height: ascent * 0.75,
                x_height: ascent * 0.55,
                bounding_box: Bounds {
                    origin: Point { x: 0.0, y: descent },
                    size: Size {
                        width: units,
                        height: ascent - descent,
                    },
                },
            };
        }
        FontMetrics {
            units_per_em: 1000,
            ascent: 800.0,
            descent: -200.0,
            line_gap: 0.0,
            underline_position: -100.0,
            underline_thickness: 60.0,
            cap_height: 700.0,
            x_height: 500.0,
            bounding_box: Bounds::default(),
        }
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        let glyph_idx =
            u16::try_from(glyph_id.0).map_err(|_| anyhow!("glyph_id exceeds u16 range"))?;
        let guard = self.fonts.read();
        let loaded = guard
            .get(Self::resolve_font_index(&guard, font_id))
            .ok_or_else(|| anyhow!("invalid font_id"))?;
        let units = loaded.font.units_per_em();
        let m = loaded.font.metrics_indexed(glyph_idx, units);
        Ok(Bounds {
            origin: Point {
                x: m.xmin as f32,
                y: m.ymin as f32,
            },
            size: Size {
                width: m.width as f32,
                height: m.height as f32,
            },
        })
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        let glyph_idx =
            u16::try_from(glyph_id.0).map_err(|_| anyhow!("glyph_id exceeds u16 range"))?;
        let guard = self.fonts.read();
        let loaded = guard
            .get(Self::resolve_font_index(&guard, font_id))
            .ok_or_else(|| anyhow!("invalid font_id"))?;
        let units = loaded.font.units_per_em();
        let m = loaded.font.metrics_indexed(glyph_idx, units);
        Ok(Size {
            width: m.advance_width,
            height: 0.0,
        })
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        let guard = self.fonts.read();
        let loaded = guard.get(Self::resolve_font_index(&guard, font_id))?;
        let idx = loaded.font.lookup_glyph_index(ch);
        if idx == 0 && ch != '\0' {
            None
        } else {
            Some(GlyphId(idx as u32))
        }
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        let glyph_idx =
            u16::try_from(params.glyph_id.0).map_err(|_| anyhow!("glyph_id exceeds u16 range"))?;
        let guard = self.fonts.read();
        let loaded = guard
            .get(Self::resolve_font_index(&guard, params.font_id))
            .ok_or_else(|| anyhow!("invalid font_id"))?;
        let px_size = sanitize_px_size(params.font_size, params.scale_factor);
        let m = loaded.font.metrics_indexed(glyph_idx, px_size);
        Ok(Bounds {
            origin: Point {
                x: DevicePixels(m.xmin),
                // GPUI expects origin.y relative to baseline (top-down negative above baseline)
                y: DevicePixels(-(m.ymin + m.height as i32)),
            },
            size: Size {
                width: DevicePixels(m.width as i32),
                height: DevicePixels(m.height as i32),
            },
        })
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        _raster_bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        let glyph_idx =
            u16::try_from(params.glyph_id.0).map_err(|_| anyhow!("glyph_id exceeds u16 range"))?;
        let guard = self.fonts.read();
        let loaded = guard
            .get(Self::resolve_font_index(&guard, params.font_id))
            .ok_or_else(|| anyhow!("invalid font_id"))?;
        let px_size = sanitize_px_size(params.font_size, params.scale_factor);
        let (metrics, mut bitmap) = loaded.font.rasterize_indexed(glyph_idx, px_size);
        let aa = *self.aa.read();
        if aa.subpixel_antialiasing && aa.average_weight > 0 {
            apply_subpixel_average_filter(
                &mut bitmap,
                metrics.width,
                metrics.height,
                aa.average_weight,
            );
        }
        Ok((
            Size {
                width: DevicePixels(metrics.width as i32),
                height: DevicePixels(metrics.height as i32),
            },
            bitmap,
        ))
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let guard = self.fonts.read();
        let hinting = self.aa.read().hinting_mode;
        let size_f = sanitize_px_size(font_size, 1.0);
        let mut shaped_runs = Vec::with_capacity(runs.len());
        let mut x = 0.0f32;
        let mut max_ascent = size_f * 0.8;
        let mut min_descent = -size_f * 0.2;
        let mut offset = 0usize;

        for run in runs {
            let start = text.floor_char_boundary(offset.min(text.len()));
            let raw_end = offset.saturating_add(run.len).min(text.len());
            let end = text.floor_char_boundary(raw_end).max(start);
            let slice = &text[start..end];
            let font_idx = run.font_id.0.min(guard.len().saturating_sub(1));
            let mut glyphs = Vec::new();

            if let Some(loaded) = guard.get(font_idx) {
                let snap_advance = match hinting {
                    renku_window::HintingMode::Off => false,
                    renku_window::HintingMode::On => true,
                    renku_window::HintingMode::MonospacedOnly => loaded.is_monospaced,
                };
                if let Some(lm) = loaded.font.horizontal_line_metrics(size_f) {
                    max_ascent = max_ascent.max(lm.ascent);
                    min_descent = min_descent.min(lm.descent);
                }
                let mut prev_char: Option<char> = None;
                for (rel_idx, ch) in slice.char_indices() {
                    if let Some(prev) = prev_char
                        && let Some(kern) = loaded.font.horizontal_kern(prev, ch, size_f)
                    {
                        x += if snap_advance { kern.round() } else { kern };
                    }
                    let gid = loaded.font.lookup_glyph_index(ch);
                    let m = loaded.font.metrics_indexed(gid, size_f);
                    let pos_x = if snap_advance { x.round() } else { x };
                    glyphs.push(ShapedGlyph {
                        id: GlyphId(gid as u32),
                        position: Point {
                            x: px(pos_x),
                            y: px(0.0),
                        },
                        index: start + rel_idx,
                        is_emoji: false,
                    });
                    x += if snap_advance {
                        m.advance_width.round()
                    } else {
                        m.advance_width
                    };
                    prev_char = Some(ch);
                }
            }

            shaped_runs.push(ShapedRun {
                font_id: run.font_id,
                glyphs: ShapedGlyphs::from_vec(glyphs),
            });
            offset = end;
        }

        LineLayout {
            font_size,
            width: px(x),
            ascent: px(max_ascent),
            // GPUI computes `padding_top = (line_height - ascent - descent) / 2.0`
            // and expects `descent` to be a positive distance below the baseline.
            descent: px((-min_descent).max(0.0)),
            runs: shaped_runs,
            len: text.len(),
        }
    }

    fn recommended_rendering_mode(
        &self,
        _font_id: FontId,
        _font_size: Pixels,
    ) -> TextRenderingMode {
        TextRenderingMode::Grayscale
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Point, px};

    #[test]
    fn font_stem_matcher_rejects_script_variants() {
        assert!(font_stem_matches_family("NotoSans-Regular", "Noto Sans"));
        assert!(font_stem_matches_family("NotoSans-Bold", "Noto Sans"));
        assert!(font_stem_matches_family(
            "NotoSansMono-Regular",
            "Noto Sans Mono"
        ));
        assert!(!font_stem_matches_family(
            "NotoSansArabic-Regular",
            "Noto Sans"
        ));
        assert!(!font_stem_matches_family(
            "NotoSansDisplay-Regular",
            "Noto Sans"
        ));
    }

    #[test]
    fn loads_system_font_and_shapes_line_with_advances() {
        let ts = RenkuTextSystem::new();
        let fid = ts.font_id(&gpui::font("Noto Sans")).unwrap();
        let layout = ts.layout_line(
            "RenkuOS",
            px(16.0),
            &[FontRun {
                len: "RenkuOS".len(),
                font_id: fid,
            }],
        );
        assert!(layout.width > px(30.0), "expected positive line width");
        assert!(layout.ascent > px(8.0), "expected positive ascent");
        assert!(
            layout.descent > px(0.0),
            "GPUI LineLayout.descent must be positive (got {:?})",
            layout.descent
        );
        assert_eq!(layout.runs.len(), 1);
        assert_eq!(layout.runs[0].glyphs.len(), 7);
    }

    #[test]
    fn rasterizes_non_empty_antialiased_glyph_bitmap() {
        let ts = RenkuTextSystem::new();
        let fid = ts.font_id(&gpui::font("Noto Sans")).unwrap();
        let gid = ts.glyph_for_char(fid, 'R').expect("missing glyph 'R'");
        let params = RenderGlyphParams {
            font_id: fid,
            glyph_id: gid,
            font_size: px(16.0),
            subpixel_variant: Point::default(),
            scale_factor: 1.0,
            is_emoji: false,
            subpixel_rendering: false,
            dilation: 0,
        };
        let bounds = ts.glyph_raster_bounds(&params).unwrap();
        assert!(bounds.size.width.0 > 0 && bounds.size.height.0 > 0);
        let (size, bytes) = ts.rasterize_glyph(&params, bounds).unwrap();
        assert_eq!(bytes.len(), (size.width.0 * size.height.0) as usize);
        assert!(bytes.iter().any(|&b| b > 128), "expected inked pixels for 'R'");
    }

    #[test]
    fn layout_line_handles_non_char_boundary_run_without_panicking() {
        let ts = RenkuTextSystem::new();
        let fid = ts.font_id(&gpui::font("Noto Sans")).unwrap();
        let text = "éa"; // 'é' is 2 bytes, so len=1 lands mid-codepoint
        let layout = ts.layout_line(
            text,
            px(16.0),
            &[
                FontRun { len: 1, font_id: fid },
                FontRun { len: 2, font_id: fid },
            ],
        );
        assert_eq!(layout.len, text.len());
    }

    #[test]
    fn text_system_metrics_advances_font_names_and_empty_line_layout() {
        let ts = RenkuTextSystem::default();
        let names = ts.all_font_names();
        assert!(!names.is_empty());
        // all_font_names must be sorted and deduplicated
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(names, sorted);

        let fid = ts.font_id(&gpui::font("Noto Sans")).unwrap();
        let metrics = ts.font_metrics(fid);
        assert!(metrics.units_per_em > 0);
        assert!(metrics.ascent > 0.0);

        let gid = ts.glyph_for_char(fid, 'A').expect("missing 'A'");
        let bounds = ts.typographic_bounds(fid, gid).unwrap();
        let adv = ts.advance(fid, gid).unwrap();
        assert!(bounds.size.width > 0.0 && bounds.size.height > 0.0);
        assert!(adv.width > 0.0);
        assert_eq!(ts.recommended_rendering_mode(fid, px(12.0)), TextRenderingMode::Grayscale);

        // Empty string layout produces zero width and empty run
        let empty = ts.layout_line("", px(12.0), &[FontRun { len: 0, font_id: fid }]);
        assert_eq!(empty.width, px(0.0));
        assert_eq!(empty.runs.len(), 1);
        assert!(empty.runs[0].glyphs.is_empty());
    }

    #[test]
    fn sanitize_px_size_clamps_non_finite_and_oversized_values_and_rejects_huge_glyph_id() {
        assert_eq!(sanitize_px_size(px(f32::NAN), 1.0), 12.0);
        assert_eq!(sanitize_px_size(px(f32::INFINITY), 1.0), 12.0);
        assert_eq!(sanitize_px_size(px(10_000.0), 4.0), MAX_GLYPH_PX_SIZE);
        assert_eq!(sanitize_px_size(px(-5.0), 1.0), 1.0);

        let ts = RenkuTextSystem::new();
        let fid = ts.font_id(&gpui::font("Noto Sans")).unwrap();
        assert!(ts.typographic_bounds(fid, GlyphId(u32::MAX)).is_err());
        assert!(ts.advance(fid, GlyphId(100_000)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn read_bounded_font_file_rejects_symlinks_and_directories() {
        let dir = std::env::temp_dir().join(format!(
            "renku_font_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join("real.ttf");
        std::fs::write(&real, b"hello").unwrap();
        let link = dir.join("link.ttf");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        assert_eq!(read_bounded_font_file(&real), Some(b"hello".to_vec()));
        assert_eq!(read_bounded_font_file(&link), None);
        assert_eq!(read_bounded_font_file(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hinting_modes_and_subpixel_filter_modify_layout_and_rasterization() {
        let ts = RenkuTextSystem::new();
        let fid = ts.font_id(&gpui::font("Noto Sans")).unwrap();

        // Hinting On snaps every glyph position to integer pixels
        ts.set_antialiasing(AntialiasingConfig {
            subpixel_antialiasing: true,
            hinting_mode: renku_window::HintingMode::On,
            average_weight: 0,
            subpixel_ordering_regular: true,
        });
        let hinted = ts.layout_line(
            "AVATAR Wa",
            px(13.0),
            &[FontRun {
                len: "AVATAR Wa".len(),
                font_id: fid,
            }],
        );
        for g in &hinted.runs[0].glyphs {
            let x = f32::from(g.position.x);
            assert!(
                (x - x.round()).abs() < 1e-4,
                "HintingMode::On must snap glyph x to integers, got {x}"
            );
        }

        // Hinting Off allows fractional glyph positions
        ts.set_antialiasing(AntialiasingConfig {
            subpixel_antialiasing: false,
            hinting_mode: renku_window::HintingMode::Off,
            average_weight: 0,
            subpixel_ordering_regular: true,
        });
        let unhinted = ts.layout_line(
            "AVATAR Wa",
            px(13.0),
            &[FontRun {
                len: "AVATAR Wa".len(),
                font_id: fid,
            }],
        );
        assert!(unhinted.width > px(30.0));

        // Subpixel 3-tap average filter smooths sharp edges proportionally to average_weight
        let mut sharp = vec![0, 0, 255, 0, 0];
        apply_subpixel_average_filter(&mut sharp, 5, 1, 0);
        assert_eq!(sharp, vec![0, 0, 255, 0, 0]);

        let mut filtered = vec![0, 0, 255, 0, 0];
        apply_subpixel_average_filter(&mut filtered, 5, 1, 255);
        assert!(filtered[1] > 50 && filtered[3] > 50);
        assert!(filtered[2] < 200 && filtered[2] > 100);

        // Flat constant row stays identical under filtering
        let mut flat = vec![128; 12];
        apply_subpixel_average_filter(&mut flat, 6, 2, 200);
        assert!(flat.iter().all(|&b| b == 128));
    }
}

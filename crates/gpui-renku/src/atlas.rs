// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use anyhow::{Result, anyhow};
use gpui::{
    AtlasKey, AtlasTextureId, AtlasTextureKind, AtlasTile, Bounds, DevicePixels, PlatformAtlas,
    Point, Size, TileId,
};
use parking_lot::Mutex;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub const ATLAS_DIM: u32 = 2048;
/// Maximum lazily-allocated `2048×2048` polychrome atlas pages (64 MiB hard cap).
pub const MAX_POLY_PAGES: usize = 4;
const TILE_PAD: u32 = 1;

/// Axis-aligned dirty pixel sub-rectangle inside a `2048×2048` atlas texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirtyRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl DirtyRect {
    pub const fn full() -> Self {
        Self {
            x: 0,
            y: 0,
            width: ATLAS_DIM,
            height: ATLAS_DIM,
        }
    }

    pub fn clamped(x: u32, y: u32, width: u32, height: u32) -> Option<Self> {
        if x >= ATLAS_DIM || y >= ATLAS_DIM || width == 0 || height == 0 {
            return None;
        }
        let w = width.min(ATLAS_DIM - x);
        let h = height.min(ATLAS_DIM - y);
        Some(Self {
            x,
            y,
            width: w,
            height: h,
        })
    }

    pub fn union(self, other: Self) -> Self {
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = self
            .x
            .saturating_add(self.width)
            .max(other.x.saturating_add(other.width))
            .min(ATLAS_DIM);
        let y1 = self
            .y
            .saturating_add(self.height)
            .max(other.y.saturating_add(other.height))
            .min(ATLAS_DIM);
        Self {
            x: x0,
            y: y0,
            width: x1.saturating_sub(x0),
            height: y1.saturating_sub(y0),
        }
    }
}

struct AtlasStorage {
    tiles: HashMap<AtlasKey, AtlasTile>,
    free_rects: Vec<(u32, u32, u32, u32)>,
    pixels: Vec<u8>,
    bpp: u32,
    cursor_x: u32,
    cursor_y: u32,
    shelf_h: u32,
    dirty_rect: Option<DirtyRect>,
}

impl AtlasStorage {
    fn new(bpp: u32) -> Self {
        Self {
            tiles: HashMap::new(),
            free_rects: Vec::new(),
            pixels: vec![0u8; (ATLAS_DIM * ATLAS_DIM * bpp) as usize],
            bpp,
            cursor_x: TILE_PAD,
            cursor_y: TILE_PAD,
            shelf_h: 0,
            dirty_rect: None,
        }
    }

    fn mark_dirty(&mut self, rect: DirtyRect) {
        self.dirty_rect = Some(match self.dirty_rect {
            Some(existing) => existing.union(rect),
            None => rect,
        });
    }

    fn reclaim_tail(&mut self) {
        let max_live_y = self
            .tiles
            .values()
            .map(|t| {
                let y = t.bounds.origin.y.0.max(0) as u32;
                let h = t.bounds.size.height.0.max(0) as u32;
                y + h + TILE_PAD
            })
            .max()
            .unwrap_or(TILE_PAD);

        if max_live_y <= self.cursor_y {
            self.cursor_y = max_live_y;
            self.cursor_x = TILE_PAD;
            self.shelf_h = 0;
            self.free_rects.retain(|&(_, ry, _, rh)| ry + rh <= max_live_y);
        } else if self.tiles.is_empty() {
            self.cursor_x = TILE_PAD;
            self.cursor_y = TILE_PAD;
            self.shelf_h = 0;
            self.free_rects.clear();
        }
    }

    fn record_freed(&mut self, tile: AtlasTile) {
        let x = tile.bounds.origin.x.0.max(0) as u32;
        let y = tile.bounds.origin.y.0.max(0) as u32;
        let w = tile.bounds.size.width.0.max(0) as u32;
        let h = tile.bounds.size.height.0.max(0) as u32;
        if w > 0 && h > 0 {
            self.free_rects.push((x, y, w, h));
        }
    }

    fn allocate(&mut self, w: u32, h: u32) -> Result<(u32, u32)> {
        if w == 0 || h == 0 {
            return Ok((0, 0));
        }
        // Best-fit reuse of previously freed rectangles before advancing shelf.
        let mut best_idx: Option<usize> = None;
        let mut best_area = u64::MAX;
        for (i, &(_, _, rw, rh)) in self.free_rects.iter().enumerate() {
            if rw >= w && rh >= h {
                let area = u64::from(rw) * u64::from(rh);
                if area < best_area {
                    best_area = area;
                    best_idx = Some(i);
                }
            }
        }
        if let Some(idx) = best_idx {
            let (rx, ry, rw, rh) = self.free_rects.swap_remove(idx);
            if self.free_rects.len() < 512 {
                if rw > w + TILE_PAD + 32 {
                    self.free_rects
                        .push((rx + w + TILE_PAD, ry, rw - w - TILE_PAD, h));
                }
                if rh > h + TILE_PAD + 32 {
                    self.free_rects
                        .push((rx, ry + h + TILE_PAD, rw, rh - h - TILE_PAD));
                }
            }
            return Ok((rx, ry));
        }

        let max_tile = ATLAS_DIM.saturating_sub(2 * TILE_PAD);
        if w > max_tile || h > max_tile {
            return Err(anyhow!("RenkuAtlas tile ({w}x{h}) exceeds ATLAS_DIM"));
        }

        if self.cursor_x + w + TILE_PAD > ATLAS_DIM {
            self.cursor_x = TILE_PAD;
            self.cursor_y += self.shelf_h + TILE_PAD;
            self.shelf_h = 0;
        }
        if self.cursor_x + w + TILE_PAD > ATLAS_DIM || self.cursor_y + h + TILE_PAD > ATLAS_DIM {
            return Err(anyhow!("RenkuAtlas texture full"));
        }
        let pos = (self.cursor_x, self.cursor_y);
        self.cursor_x += w + TILE_PAD;
        self.shelf_h = self.shelf_h.max(h);
        Ok(pos)
    }

    fn blit(&mut self, x: u32, y: u32, w: u32, h: u32, src: &[u8]) {
        if w == 0 || h == 0 || x >= ATLAS_DIM || y >= ATLAS_DIM {
            return;
        }
        let bpp = self.bpp as usize;
        let row_bytes = (w as usize) * bpp;
        let atlas_stride = (ATLAS_DIM as usize) * bpp;
        let gx0 = x.saturating_sub(TILE_PAD);
        let gy0 = y.saturating_sub(TILE_PAD);
        let gx1 = x.saturating_add(w).saturating_add(TILE_PAD).min(ATLAS_DIM);
        let gy1 = y.saturating_add(h).saturating_add(TILE_PAD).min(ATLAS_DIM);
        let gutter_row_len = ((gx1 - gx0) as usize) * bpp;

        // Clear 1px top padding gutter so reused reclaimed shelves never bleed under Linear filtering.
        if y > gy0 {
            let top_off = (gy0 as usize) * atlas_stride + (gx0 as usize) * bpp;
            if top_off + gutter_row_len <= self.pixels.len() {
                self.pixels[top_off..top_off + gutter_row_len].fill(0);
            }
        }

        let pad_left = x > gx0;
        let max_row_bytes = (ATLAS_DIM.saturating_sub(x) as usize) * bpp;
        let clamped_row_bytes = row_bytes.min(max_row_bytes);
        let pad_right = x.saturating_add(w) < ATLAS_DIM;
        for row in 0..h {
            let row_y = y + row;
            if row_y >= ATLAS_DIM {
                break;
            }
            let dst_off = (row_y as usize) * atlas_stride + (x as usize) * bpp;
            if pad_left {
                let left_off = dst_off - bpp;
                self.pixels[left_off..left_off + bpp].fill(0);
            }
            let src_off = (row as usize) * row_bytes;
            let len = clamped_row_bytes.min(src.len().saturating_sub(src_off));
            if len > 0 && dst_off + len <= self.pixels.len() {
                self.pixels[dst_off..dst_off + len].copy_from_slice(&src[src_off..src_off + len]);
            }
            // Zero-fill any uncopied tail bytes so reused slots never leak stale pixels.
            if len < clamped_row_bytes && dst_off + clamped_row_bytes <= self.pixels.len() {
                self.pixels[dst_off + len..dst_off + clamped_row_bytes].fill(0);
            }
            if pad_right {
                let pad_off = dst_off + clamped_row_bytes;
                if pad_off + bpp <= self.pixels.len() {
                    self.pixels[pad_off..pad_off + bpp].fill(0);
                }
            }
        }

        // Clear 1px bottom padding gutter (including corners).
        if y + h < ATLAS_DIM {
            let bot_off = ((y + h) as usize) * atlas_stride + (gx0 as usize) * bpp;
            if gutter_row_len > 0 && bot_off + gutter_row_len <= self.pixels.len() {
                self.pixels[bot_off..bot_off + gutter_row_len].fill(0);
            }
        }

        if let Some(rect) = DirtyRect::clamped(gx0, gy0, gx1 - gx0, gy1 - gy0) {
            self.mark_dirty(rect);
        }
    }
}

pub struct RenkuAtlas {
    mono: Mutex<AtlasStorage>,
    poly: Mutex<Vec<AtlasStorage>>,
    next_id: AtomicU32,
    glyphs_invalidated: AtomicBool,
}

impl Default for RenkuAtlas {
    fn default() -> Self {
        Self::new()
    }
}

impl RenkuAtlas {
    pub fn new() -> Self {
        Self {
            mono: Mutex::new(AtlasStorage::new(1)),
            poly: Mutex::new(vec![AtlasStorage::new(4)]),
            next_id: AtomicU32::new(1),
            glyphs_invalidated: AtomicBool::new(false),
        }
    }

    /// Number of currently allocated polychrome atlas pages (`1..=MAX_POLY_PAGES`).
    pub fn poly_page_count(&self) -> usize {
        self.poly.lock().len()
    }

    /// Evicts all cached monochrome glyph tiles and flags `glyphs_invalidated`
    /// so the next frame re-rasterizes glyphs after a live font or antialiasing change.
    pub fn clear_glyphs(&self) {
        self.remove_where(&mut |k| matches!(k, AtlasKey::Glyph(_)));
    }

    /// If the monochrome glyph atlas was modified, invokes `upload` with the
    /// tight dirty sub-rect and backing `ATLAS_DIM × ATLAS_DIM` R8 buffer,
    /// clearing dirtiness only when `upload` returns `true`.
    pub fn upload_dirty_region_checked<F: FnOnce(DirtyRect, &[u8]) -> bool>(&self, upload: F) {
        let mut st = self.mono.lock();
        if let Some(rect) = st.dirty_rect
            && upload(rect, &st.pixels)
        {
            st.dirty_rect = None;
        }
    }

    /// If the monochrome glyph atlas was modified, invokes `upload` with the
    /// tight dirty sub-rect and backing `ATLAS_DIM × ATLAS_DIM` R8 buffer.
    pub fn upload_dirty_region<F: FnOnce(DirtyRect, &[u8])>(&self, upload: F) {
        self.upload_dirty_region_checked(|rect, pixels| {
            upload(rect, pixels);
            true
        });
    }

    /// Invokes `upload(page_idx, dirty_rect, pixels)` for each polychrome atlas
    /// page that has pending pixel updates, preserving dirtiness if the upload
    /// callback returns `false`.
    pub fn upload_polychrome_dirty_regions_checked<F: FnMut(usize, DirtyRect, &[u8]) -> bool>(
        &self,
        mut upload: F,
    ) {
        let mut pages = self.poly.lock();
        for (idx, st) in pages.iter_mut().enumerate() {
            if let Some(rect) = st.dirty_rect
                && upload(idx, rect, &st.pixels)
            {
                st.dirty_rect = None;
            }
        }
    }

    /// Invokes `upload(page_idx, dirty_rect, pixels)` for each polychrome atlas
    /// page that has pending pixel updates.
    pub fn upload_polychrome_dirty_regions<F: FnMut(usize, DirtyRect, &[u8])>(
        &self,
        mut upload: F,
    ) {
        self.upload_polychrome_dirty_regions_checked(|idx, rect, pixels| {
            upload(idx, rect, pixels);
            true
        });
    }

    /// If polychrome atlas page 0 was modified, invokes `upload` with the
    /// tight dirty sub-rect and backing `ATLAS_DIM × ATLAS_DIM × 4` BGRA buffer.
    pub fn upload_polychrome_dirty_region<F: FnOnce(DirtyRect, &[u8])>(&self, upload: F) {
        let mut pages = self.poly.lock();
        if let Some(st) = pages.first_mut()
            && let Some(rect) = st.dirty_rect
        {
            upload(rect, &st.pixels);
            st.dirty_rect = None;
        }
    }

    /// If the monochrome glyph atlas was modified, invokes `upload` with `ATLAS_DIM × ATLAS_DIM` R8 bytes.
    pub fn upload_if_dirty<F: FnOnce(&[u8])>(&self, upload: F) {
        self.upload_dirty_region(|_, pixels| upload(pixels));
    }

    /// If polychrome atlas page 0 was modified, invokes `upload` with `ATLAS_DIM × ATLAS_DIM × 4` BGRA bytes.
    pub fn upload_polychrome_if_dirty<F: FnOnce(&[u8])>(&self, upload: F) {
        self.upload_polychrome_dirty_region(|_, pixels| upload(pixels));
    }

    /// Borrows the CPU monochrome R8 glyph atlas (`ATLAS_DIM × ATLAS_DIM`) directly
    /// without staging copies (used by `RenkuSoftwareRenderer`).
    pub fn with_mono_pixels<R>(&self, f: impl FnOnce(&[u8]) -> R) -> R {
        let st = self.mono.lock();
        f(&st.pixels)
    }

    /// Borrows a CPU polychrome BGRA8 atlas page directly without staging copies.
    pub fn with_poly_page_pixels<R>(&self, page: usize, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        let pages = self.poly.lock();
        pages.get(page).map(|st| f(&st.pixels))
    }
}

impl PlatformAtlas for RenkuAtlas {
    fn get_or_insert_with<'a>(
        &self,
        key: AtlasKey,
        build: &mut dyn FnMut() -> Result<Option<(Size<DevicePixels>, Cow<'a, [u8]>)>>,
    ) -> Result<Option<AtlasTile>> {
        let kind = key.texture_kind();
        if kind == AtlasTextureKind::Monochrome {
            {
                let st = self.mono.lock();
                if let Some(tile) = st.tiles.get(&key) {
                    return Ok(Some(*tile));
                }
            }
            // Invoke `build()` outside the atlas mutex to avoid re-entrancy deadlocks.
            let Some((size, bytes)) = build()? else {
                return Ok(None);
            };
            let mut st = self.mono.lock();
            if let Some(tile) = st.tiles.get(&key) {
                return Ok(Some(*tile));
            }
            let w = size.width.0.max(0) as u32;
            let h = size.height.0.max(0) as u32;
            let (x, y) = st.allocate(w, h)?;
            if w > 0 && h > 0 {
                st.blit(x, y, w, h, bytes.as_ref());
            }
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            let sanitized_size = Size {
                width: DevicePixels(w as i32),
                height: DevicePixels(h as i32),
            };
            let tile = AtlasTile {
                texture_id: AtlasTextureId { index: 0, kind },
                tile_id: TileId(id),
                padding: 0,
                bounds: Bounds {
                    origin: Point {
                        x: DevicePixels(x as i32),
                        y: DevicePixels(y as i32),
                    },
                    size: sanitized_size,
                },
            };
            st.tiles.insert(key, tile);
            return Ok(Some(tile));
        }

        {
            let pages = self.poly.lock();
            for st in pages.iter() {
                if let Some(tile) = st.tiles.get(&key) {
                    return Ok(Some(*tile));
                }
            }
        }
        let Some((size, bytes)) = build()? else {
            return Ok(None);
        };
        let mut pages = self.poly.lock();
        for st in pages.iter() {
            if let Some(tile) = st.tiles.get(&key) {
                return Ok(Some(*tile));
            }
        }
        let w = size.width.0.max(0) as u32;
        let h = size.height.0.max(0) as u32;
        if w > ATLAS_DIM.saturating_sub(2 * TILE_PAD)
            || h > ATLAS_DIM.saturating_sub(2 * TILE_PAD)
        {
            return Err(anyhow!("RenkuAtlas polychrome tile exceeds ATLAS_DIM"));
        }

        let mut placement: Option<(usize, u32, u32)> = None;
        for (idx, st) in pages.iter_mut().enumerate() {
            if let Ok((x, y)) = st.allocate(w, h) {
                placement = Some((idx, x, y));
                break;
            }
        }
        if placement.is_none() && pages.len() < MAX_POLY_PAGES {
            let new_idx = pages.len();
            let mut new_page = AtlasStorage::new(4);
            let (x, y) = new_page.allocate(w, h)?;
            pages.push(new_page);
            placement = Some((new_idx, x, y));
        }
        let Some((page_idx, x, y)) = placement else {
            return Err(anyhow!("RenkuAtlas texture full"));
        };
        let st = &mut pages[page_idx];
        if w > 0 && h > 0 {
            st.blit(x, y, w, h, bytes.as_ref());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let sanitized_size = Size {
            width: DevicePixels(w as i32),
            height: DevicePixels(h as i32),
        };
        let tile = AtlasTile {
            texture_id: AtlasTextureId {
                index: page_idx as u32,
                kind,
            },
            tile_id: TileId(id),
            padding: 0,
            bounds: Bounds {
                origin: Point {
                    x: DevicePixels(x as i32),
                    y: DevicePixels(y as i32),
                },
                size: sanitized_size,
            },
        };
        st.tiles.insert(key, tile);
        Ok(Some(tile))
    }

    fn remove(&self, key: &AtlasKey) {
        let removed_mono = {
            let mut st = self.mono.lock();
            if let Some(tile) = st.tiles.remove(key) {
                st.record_freed(tile);
                st.reclaim_tail();
                true
            } else {
                false
            }
        };
        let removed_poly = {
            let mut pages = self.poly.lock();
            let mut removed = false;
            for st in pages.iter_mut() {
                if let Some(tile) = st.tiles.remove(key) {
                    st.record_freed(tile);
                    st.reclaim_tail();
                    removed = true;
                    break;
                }
            }
            removed
        };
        if removed_mono || removed_poly {
            self.glyphs_invalidated.store(true, Ordering::Release);
        }
    }

    fn remove_where(&self, predicate: &mut dyn FnMut(&AtlasKey) -> bool) {
        // Snapshot keys under locks, evaluate user `predicate` outside all atlas
        // mutexes (eliminating re-entrancy / lock-inversion deadlocks), then
        // remove matched entries under lock.
        let mono_keys: Vec<AtlasKey> = self.mono.lock().tiles.keys().cloned().collect();
        let mono_drop: Vec<AtlasKey> = mono_keys.into_iter().filter(|k| predicate(k)).collect();

        let poly_keys: Vec<AtlasKey> = {
            let pages = self.poly.lock();
            pages
                .iter()
                .flat_map(|st| st.tiles.keys().cloned())
                .collect()
        };
        let poly_drop: Vec<AtlasKey> = poly_keys.into_iter().filter(|k| predicate(k)).collect();

        let mut changed = false;
        if !mono_drop.is_empty() {
            let mut st = self.mono.lock();
            for key in &mono_drop {
                if let Some(tile) = st.tiles.remove(key) {
                    st.record_freed(tile);
                    changed = true;
                }
            }
            if changed {
                st.reclaim_tail();
            }
        }
        if !poly_drop.is_empty() {
            let mut pages = self.poly.lock();
            for st in pages.iter_mut() {
                let mut page_changed = false;
                for key in &poly_drop {
                    if let Some(tile) = st.tiles.remove(key) {
                        st.record_freed(tile);
                        page_changed = true;
                        changed = true;
                    }
                }
                if page_changed {
                    st.reclaim_tail();
                }
            }
        }
        if changed {
            self.glyphs_invalidated.store(true, Ordering::Release);
        }
    }

    fn texture_bytes(&self, texture_id: AtlasTextureId) -> usize {
        let bpp = if texture_id.kind == AtlasTextureKind::Monochrome { 1 } else { 4 };
        (ATLAS_DIM * ATLAS_DIM * bpp) as usize
    }

    fn take_glyphs_invalidated(&self) -> bool {
        self.glyphs_invalidated.swap(false, Ordering::AcqRel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{FontId, GlyphId, RenderGlyphParams, px};

    #[test]
    fn shelf_packer_places_tiles_without_overlap() {
        let atlas = RenkuAtlas::new();
        let make_key = |g: u32| {
            AtlasKey::Glyph(RenderGlyphParams {
                font_id: FontId(0),
                glyph_id: GlyphId(g),
                font_size: px(16.0),
                subpixel_variant: Point::default(),
                scale_factor: 1.0,
                is_emoji: false,
                subpixel_rendering: false,
                dilation: 0,
            })
        };
        let t1 = atlas
            .get_or_insert_with(make_key(1), &mut || {
                Ok(Some((
                    Size {
                        width: DevicePixels(10),
                        height: DevicePixels(12),
                    },
                    Cow::Owned(vec![255u8; 120]),
                )))
            })
            .unwrap()
            .unwrap();
        let t2 = atlas
            .get_or_insert_with(make_key(2), &mut || {
                Ok(Some((
                    Size {
                        width: DevicePixels(8),
                        height: DevicePixels(12),
                    },
                    Cow::Owned(vec![200u8; 96]),
                )))
            })
            .unwrap()
            .unwrap();
        assert_ne!(
            t1.bounds.origin, t2.bounds.origin,
            "two distinct glyphs must not overlap at origin"
        );
    }

    #[test]
    fn atlas_caches_tiles_and_tracks_dirty_uploads_and_invalidation() {
        let atlas = RenkuAtlas::default();
        let key = AtlasKey::Glyph(RenderGlyphParams {
            font_id: FontId(0),
            glyph_id: GlyphId(42),
            font_size: px(14.0),
            subpixel_variant: Point::default(),
            scale_factor: 1.0,
            is_emoji: false,
            subpixel_rendering: false,
            dilation: 0,
        });

        let mut build_calls = 0usize;
        let first = atlas
            .get_or_insert_with(key.clone(), &mut || {
                build_calls += 1;
                Ok(Some((
                    Size {
                        width: DevicePixels(6),
                        height: DevicePixels(8),
                    },
                    Cow::Owned(vec![0xaa; 48]),
                )))
            })
            .unwrap()
            .unwrap();
        let second = atlas
            .get_or_insert_with(key.clone(), &mut || {
                build_calls += 1;
                Ok(None)
            })
            .unwrap()
            .unwrap();
        assert_eq!(build_calls, 1, "second lookup must hit cache");
        assert_eq!(first.tile_id, second.tile_id);

        // Dirty upload fires once and resets dirty flag
        let mut uploads = 0usize;
        atlas.upload_if_dirty(|buf| {
            uploads += 1;
            assert_eq!(buf.len(), (ATLAS_DIM * ATLAS_DIM) as usize);
        });
        atlas.upload_if_dirty(|_| uploads += 1);
        assert_eq!(uploads, 1);

        // Polychrome texture reports 4 BPP and uploads only after a tile is inserted
        let poly_id = AtlasTextureId {
            index: 1,
            kind: AtlasTextureKind::Polychrome,
        };
        assert_eq!(
            atlas.texture_bytes(poly_id),
            (ATLAS_DIM * ATLAS_DIM * 4) as usize
        );
        let mut poly_uploads = 0usize;
        atlas.upload_polychrome_if_dirty(|_| poly_uploads += 1);
        assert_eq!(
            poly_uploads, 0,
            "fresh polychrome atlas must not upload 16 MiB before any image is inserted"
        );
        let poly_key = AtlasKey::Image(gpui::RenderImageParams {
            image_id: gpui::ImageId(7),
            frame_index: 0,
        });
        let _ = atlas
            .get_or_insert_with(poly_key, &mut || {
                Ok(Some((
                    Size {
                        width: DevicePixels(16),
                        height: DevicePixels(16),
                    },
                    Cow::Owned(vec![0xff; 16 * 16 * 4]),
                )))
            })
            .unwrap()
            .unwrap();
        let mut dirty_rect_seen = None;
        atlas.upload_polychrome_dirty_region(|rect, buf| {
            poly_uploads += 1;
            dirty_rect_seen = Some(rect);
            assert_eq!(buf.len(), (ATLAS_DIM * ATLAS_DIM * 4) as usize);
        });
        atlas.upload_polychrome_if_dirty(|_| poly_uploads += 1);
        assert_eq!(poly_uploads, 1);
        let r = dirty_rect_seen.expect("expected tight dirty sub-rect");
        assert!(
            r.width <= 20 && r.height <= 20,
            "Frame-1 upload must cover only the inserted tile+gutter, not 2048x2048: {r:?}"
        );

        // Removal sets glyphs_invalidated once
        assert!(!atlas.take_glyphs_invalidated());
        atlas.remove(&key);
        assert!(atlas.take_glyphs_invalidated());
        assert!(!atlas.take_glyphs_invalidated());
    }

    #[test]
    fn shelf_packer_wraps_rows_and_errors_when_atlas_is_full() {
        let atlas = RenkuAtlas::new();
        let make_key = |g: u32| {
            AtlasKey::Glyph(RenderGlyphParams {
                font_id: FontId(0),
                glyph_id: GlyphId(g),
                font_size: px(16.0),
                subpixel_variant: Point::default(),
                scale_factor: 1.0,
                is_emoji: false,
                subpixel_rendering: false,
                dilation: 0,
            })
        };
        let tile_w = (ATLAS_DIM / 2 + 100) as i32;
        let tile_h = (ATLAS_DIM / 2 - 20) as i32;
        let tile_bytes = (tile_w as usize) * (tile_h as usize);
        // Two tiles wider than half ATLAS_DIM force a shelf wrap to a second row
        let t1 = atlas
            .get_or_insert_with(make_key(10), &mut || {
                Ok(Some((
                    Size {
                        width: DevicePixels(tile_w),
                        height: DevicePixels(tile_h),
                    },
                    Cow::Owned(vec![1u8; tile_bytes]),
                )))
            })
            .unwrap()
            .unwrap();
        let t2 = atlas
            .get_or_insert_with(make_key(11), &mut || {
                Ok(Some((
                    Size {
                        width: DevicePixels(tile_w),
                        height: DevicePixels(tile_h),
                    },
                    Cow::Owned(vec![1u8; tile_bytes]),
                )))
            })
            .unwrap()
            .unwrap();
        assert!(t2.bounds.origin.y.0 > t1.bounds.origin.y.0);

        // Third tall tile exceeds ATLAS_DIM height -> clean error
        let overflow = atlas.get_or_insert_with(make_key(12), &mut || {
            Ok(Some((
                Size {
                    width: DevicePixels(tile_w),
                    height: DevicePixels(tile_h),
                },
                Cow::Owned(vec![1u8; tile_bytes]),
            )))
        });
        assert!(overflow.is_err());

        // remove_where clears matching tiles
        atlas.remove_where(&mut |k| matches!(k, AtlasKey::Glyph(_)));
        assert!(atlas.take_glyphs_invalidated());
    }

    #[test]
    fn reuses_freed_polychrome_space_for_1024px_image_sequence() {
        let atlas = RenkuAtlas::new();
        // Keep a persistent 24x24 toolbar icon live at the top of the polychrome atlas.
        let icon_key = AtlasKey::Image(gpui::RenderImageParams {
            image_id: gpui::ImageId(1),
            frame_index: 0,
        });
        atlas
            .get_or_insert_with(icon_key.clone(), &mut || {
                Ok(Some((
                    Size {
                        width: DevicePixels(24),
                        height: DevicePixels(24),
                    },
                    Cow::Owned(vec![0xffu8; 24 * 24 * 4]),
                )))
            })
            .expect("toolbar icon must fit");

        // Step through 10 consecutive 1024x872 preview images, dropping each before inserting next.
        let mut prev_key: Option<AtlasKey> = None;
        for idx in 0..10usize {
            if let Some(old) = prev_key.take() {
                atlas.remove(&old);
            }
            let key = AtlasKey::Image(gpui::RenderImageParams {
                image_id: gpui::ImageId(100 + idx),
                frame_index: 0,
            });
            let tile = atlas
                .get_or_insert_with(key.clone(), &mut || {
                    Ok(Some((
                        Size {
                            width: DevicePixels(1024),
                            height: DevicePixels(872),
                        },
                        Cow::Owned(vec![0x7fu8; 1024 * 872 * 4]),
                    )))
                })
                .expect("1024x872 image must fit after dropping previous preview")
                .expect("tile must be returned");
            assert_eq!(tile.bounds.size.width.0, 1024);
            assert_eq!(tile.bounds.size.height.0, 872);
            prev_key = Some(key);
        }

        // Toolbar icon stayed live and untouched at its original coordinates.
        let icon_still_live = atlas
            .get_or_insert_with(icon_key, &mut || panic!("live icon must remain cached"))
            .unwrap()
            .unwrap();
        assert_eq!(icon_still_live.bounds.size.width.0, 24);
    }

    #[test]
    fn dirty_subrect_tracks_exact_modified_region_and_resets_after_upload() {
        let atlas = RenkuAtlas::new();

        // Fresh empty atlas performs zero uploads (avoids uploading 20 MiB of zeros on Frame 1;
        // blit() explicitly clears 1px padding gutters around every inserted tile).
        let mut init_rect = None;
        atlas.upload_polychrome_dirty_region(|rect, _pixels| {
            init_rect = Some(rect);
        });
        assert_eq!(init_rect, None);

        // Insert a single 24x24 icon -> dirty sub-rect must be tiny (not full 2048x2048!)
        let icon_key = AtlasKey::Image(gpui::RenderImageParams {
            image_id: gpui::ImageId(7),
            frame_index: 0,
        });
        let tile = atlas
            .get_or_insert_with(icon_key, &mut || {
                Ok(Some((
                    Size {
                        width: DevicePixels(24),
                        height: DevicePixels(24),
                    },
                    Cow::Owned(vec![0xab; 24 * 24 * 4]),
                )))
            })
            .unwrap()
            .unwrap();
        let tx = tile.bounds.origin.x.0 as u32;
        let ty = tile.bounds.origin.y.0 as u32;

        let mut icon_rect = None;
        atlas.upload_polychrome_dirty_region(|rect, _pixels| {
            icon_rect = Some(rect);
        });
        let icon_rect = icon_rect.expect("dirty sub-rect must be reported");
        assert_eq!(icon_rect.x, tx.saturating_sub(1));
        assert_eq!(icon_rect.y, ty.saturating_sub(1));
        assert!(icon_rect.width >= 24 && icon_rect.width <= 26);
        assert!(icon_rect.height >= 24 && icon_rect.height <= 26);

        // Clean atlas after upload performs zero uploads
        let mut clean_calls = 0usize;
        atlas.upload_polychrome_dirty_region(|_, _| clean_calls += 1);
        assert_eq!(clean_calls, 0);

        // Fresh monochrome atlas starts clean until glyphs are rasterized
        let mut mono_init = None;
        atlas.upload_dirty_region(|r, _| mono_init = Some(r));
        assert_eq!(mono_init, None);

        let make_glyph = |g: u32| {
            AtlasKey::Glyph(RenderGlyphParams {
                font_id: FontId(0),
                glyph_id: GlyphId(g),
                font_size: px(14.0),
                subpixel_variant: Point::default(),
                scale_factor: 1.0,
                is_emoji: false,
                subpixel_rendering: false,
                dilation: 0,
            })
        };
        let g1 = atlas
            .get_or_insert_with(make_glyph(1), &mut || {
                Ok(Some((
                    Size {
                        width: DevicePixels(8),
                        height: DevicePixels(12),
                    },
                    Cow::Owned(vec![0xff; 96]),
                )))
            })
            .unwrap()
            .unwrap();
        let g2 = atlas
            .get_or_insert_with(make_glyph(2), &mut || {
                Ok(Some((
                    Size {
                        width: DevicePixels(10),
                        height: DevicePixels(14),
                    },
                    Cow::Owned(vec![0xee; 140]),
                )))
            })
            .unwrap()
            .unwrap();

        let mut glyph_rect = None;
        atlas.upload_dirty_region(|r, _| glyph_rect = Some(r));
        let glyph_rect = glyph_rect.expect("coalesced glyph dirty rect");
        assert_eq!(
            glyph_rect.x,
            (g1.bounds.origin.x.0 as u32).saturating_sub(1)
        );
        assert_eq!(
            glyph_rect.y,
            (g1.bounds.origin.y.0 as u32).saturating_sub(1)
        );
        let expected_right = (g2.bounds.origin.x.0 as u32) + 10;
        assert!(glyph_rect.x + glyph_rect.width >= expected_right);
        assert!(glyph_rect.width < 64 && glyph_rect.height < 32);

        // Clean again after upload
        let mut again = 0usize;
        atlas.upload_dirty_region(|_, _| again += 1);
        assert_eq!(again, 0);
    }

    #[test]
    fn reused_reclaimed_tile_clears_all_four_padding_gutters() {
        let atlas = RenkuAtlas::new();
        atlas.upload_polychrome_dirty_region(|_, _| {});

        // Fill a large 128x128 non-zero tile, then remove it so shelf space is reclaimed.
        let big = AtlasKey::Image(gpui::RenderImageParams {
            image_id: gpui::ImageId(100),
            frame_index: 0,
        });
        atlas
            .get_or_insert_with(big.clone(), &mut || {
                Ok(Some((
                    Size {
                        width: DevicePixels(128),
                        height: DevicePixels(128),
                    },
                    Cow::Owned(vec![0xff; 128 * 128 * 4]),
                )))
            })
            .unwrap();
        atlas.remove(&big);
        atlas.upload_polychrome_dirty_region(|_, _| {});

        // Place a small 20x20 tile, then a wider 60x20 tile on the next shelf (row 22).
        // Row 21 at x=22..60 still held 0xff from `big` before 4-sided gutter clearing!
        let small = AtlasKey::Image(gpui::RenderImageParams {
            image_id: gpui::ImageId(101),
            frame_index: 0,
        });
        let wide_below = AtlasKey::Image(gpui::RenderImageParams {
            image_id: gpui::ImageId(102),
            frame_index: 0,
        });
        atlas
            .get_or_insert_with(small, &mut || {
                Ok(Some((
                    Size {
                        width: DevicePixels(20),
                        height: DevicePixels(20),
                    },
                    Cow::Owned(vec![0x11; 20 * 20 * 4]),
                )))
            })
            .unwrap();
        // Force wrap to next shelf by inserting a tile too wide to fit next to `small`?
        // Easier: place a 2020px-wide tile or fill next shelf; here 2026px doesn't fit next to 20px.
        let tile = atlas
            .get_or_insert_with(wide_below, &mut || {
                Ok(Some((
                    Size {
                        width: DevicePixels(2030),
                        height: DevicePixels(20),
                    },
                    Cow::Owned(vec![0x22; 2030 * 20 * 4]),
                )))
            })
            .unwrap()
            .unwrap();
        let tx = tile.bounds.origin.x.0 as u32;
        let ty = tile.bounds.origin.y.0 as u32;
        assert!(ty >= 22);

        let mut verified = false;
        atlas.upload_polychrome_dirty_region(|rect, pixels| {
            // Dirty rect must include top gutter row (ty - 1) and bottom gutter row (ty + 20)
            assert!(rect.y < ty);
            assert!(rect.y + rect.height >= ty + 21);
            let stride = (ATLAS_DIM * 4) as usize;
            // Sample top gutter at x = 50 (previously 0xff from `big`!)
            let top_gutter_off = ((ty - 1) as usize) * stride + 50 * 4;
            assert_eq!(&pixels[top_gutter_off..top_gutter_off + 4], &[0, 0, 0, 0]);
            // Sample bottom gutter at x = 50
            let bot_gutter_off = ((ty + 20) as usize) * stride + 50 * 4;
            assert_eq!(&pixels[bot_gutter_off..bot_gutter_off + 4], &[0, 0, 0, 0]);
            // Sample left gutter at (tx - 1, ty)
            let left_gutter_off = (ty as usize) * stride + ((tx - 1) as usize) * 4;
            assert_eq!(&pixels[left_gutter_off..left_gutter_off + 4], &[0, 0, 0, 0]);
            verified = true;
        });
        assert!(verified);

        // Overflow safety on DirtyRect::union with extreme coordinates
        let u = DirtyRect {
            x: u32::MAX,
            y: u32::MAX,
            width: 100,
            height: 100,
        }
        .union(DirtyRect {
            x: 10,
            y: 20,
            width: 30,
            height: 40,
        });
        assert_eq!(u.x, 10);
        assert_eq!(u.y, 20);
        assert_eq!(u.x + u.width, ATLAS_DIM);
        assert_eq!(u.y + u.height, ATLAS_DIM);
    }

    #[test]
    fn polychrome_atlas_spills_large_pdf_pages_across_multiple_pages_without_failing() {
        let atlas = RenkuAtlas::new();
        // Clear initial full dirty flag on page 0
        atlas.upload_polychrome_dirty_regions(|_, _, _| {});

        let pdf_key = |id: usize| {
            AtlasKey::Image(gpui::RenderImageParams {
                image_id: gpui::ImageId(id),
                frame_index: 0,
            })
        };
        let page_bytes = vec![0xdd; 1081 * 1400 * 4];
        let page_size = Size {
            width: DevicePixels(1081),
            height: DevicePixels(1400),
        };

        let t1 = atlas
            .get_or_insert_with(pdf_key(1), &mut || {
                Ok(Some((page_size, Cow::Borrowed(&page_bytes))))
            })
            .expect("page 1 must fit in polychrome atlas page 0")
            .unwrap();
        let t2 = atlas
            .get_or_insert_with(pdf_key(2), &mut || {
                Ok(Some((page_size, Cow::Borrowed(&page_bytes))))
            })
            .expect("page 2 must spill cleanly onto polychrome atlas page 1 during transition")
            .unwrap();

        assert_ne!(t1.texture_id.index, t2.texture_id.index);
        assert_eq!(atlas.poly_page_count(), 2);

        let mut dirty_pages = Vec::new();
        atlas.upload_polychrome_dirty_regions(|page_idx, rect, _| {
            dirty_pages.push((page_idx, rect));
        });
        assert_eq!(dirty_pages.len(), 2);

        // Lookup hits cache on page 1 without allocating page 2
        let t2_cached = atlas
            .get_or_insert_with(pdf_key(2), &mut || Ok(None))
            .unwrap()
            .unwrap();
        assert_eq!(t2_cached.texture_id, t2.texture_id);
        assert_eq!(atlas.poly_page_count(), 2);

        // Removing page 1 frees page 0 so page 3 reuses page 0 without growing beyond 2 pages
        atlas.remove(&pdf_key(1));
        let t3 = atlas
            .get_or_insert_with(pdf_key(3), &mut || {
                Ok(Some((page_size, Cow::Borrowed(&page_bytes))))
            })
            .expect("page 3 must reuse freed page 0")
            .unwrap();
        assert_eq!(t3.texture_id.index, t1.texture_id.index);
        assert_eq!(atlas.poly_page_count(), 2);
    }

    #[test]
    fn monochrome_atlas_rejects_oversized_tiles_instead_of_smashing_scanlines() {
        let atlas = RenkuAtlas::new();
        let key = AtlasKey::Glyph(gpui::RenderGlyphParams {
            font_id: gpui::FontId(0),
            glyph_id: gpui::GlyphId(1),
            font_size: gpui::px(2000.0),
            subpixel_variant: gpui::Point::default(),
            scale_factor: 1.0,
            is_emoji: false,
            subpixel_rendering: false,
            dilation: 0,
        });
        let oversized = Size {
            width: DevicePixels(ATLAS_DIM as i32),
            height: DevicePixels(8),
        };
        let bytes = vec![0xFFu8; (ATLAS_DIM as usize) * 8];
        let res = atlas.get_or_insert_with(key, &mut || {
            Ok(Some((oversized, Cow::Borrowed(&bytes))))
        });
        assert!(res.is_err());
    }
}

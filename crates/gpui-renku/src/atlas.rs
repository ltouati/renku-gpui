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
const TILE_PAD: u32 = 1;

struct AtlasStorage {
    tiles: HashMap<AtlasKey, AtlasTile>,
    free_rects: Vec<(u32, u32, u32, u32)>,
    pixels: Vec<u8>,
    bpp: u32,
    cursor_x: u32,
    cursor_y: u32,
    shelf_h: u32,
    dirty: bool,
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
            dirty: true,
        }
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
            if rw > w + TILE_PAD + 32 {
                self.free_rects
                    .push((rx + w + TILE_PAD, ry, rw - w - TILE_PAD, rh));
            }
            return Ok((rx, ry));
        }

        if self.cursor_x + w + TILE_PAD > ATLAS_DIM {
            self.cursor_x = TILE_PAD;
            self.cursor_y += self.shelf_h + TILE_PAD;
            self.shelf_h = 0;
        }
        if self.cursor_y + h + TILE_PAD > ATLAS_DIM {
            return Err(anyhow!("RenkuAtlas texture full"));
        }
        let pos = (self.cursor_x, self.cursor_y);
        self.cursor_x += w + TILE_PAD;
        self.shelf_h = self.shelf_h.max(h);
        Ok(pos)
    }

    fn blit(&mut self, x: u32, y: u32, w: u32, h: u32, src: &[u8]) {
        let row_bytes = (w * self.bpp) as usize;
        let atlas_stride = (ATLAS_DIM * self.bpp) as usize;
        for row in 0..h {
            let dst_off = ((y + row) as usize) * atlas_stride + (x * self.bpp) as usize;
            let src_off = (row as usize) * row_bytes;
            let len = row_bytes.min(src.len().saturating_sub(src_off));
            if len > 0 && dst_off + len <= self.pixels.len() {
                self.pixels[dst_off..dst_off + len].copy_from_slice(&src[src_off..src_off + len]);
            }
        }
        self.dirty = true;
    }
}

pub struct RenkuAtlas {
    mono: Mutex<AtlasStorage>,
    poly: Mutex<AtlasStorage>,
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
            poly: Mutex::new(AtlasStorage::new(4)),
            next_id: AtomicU32::new(1),
            glyphs_invalidated: AtomicBool::new(false),
        }
    }

    /// If the monochrome glyph atlas was modified, invokes `upload` with `ATLAS_DIM × ATLAS_DIM` R8 bytes.
    pub fn upload_if_dirty<F: FnOnce(&[u8])>(&self, upload: F) {
        let mut st = self.mono.lock();
        if st.dirty {
            upload(&st.pixels);
            st.dirty = false;
        }
    }

    /// If the polychrome icon/image atlas was modified, invokes `upload` with `ATLAS_DIM × ATLAS_DIM × 4` BGRA bytes.
    pub fn upload_polychrome_if_dirty<F: FnOnce(&[u8])>(&self, upload: F) {
        let mut st = self.poly.lock();
        if st.dirty {
            upload(&st.pixels);
            st.dirty = false;
        }
    }
}

impl PlatformAtlas for RenkuAtlas {
    fn get_or_insert_with<'a>(
        &self,
        key: AtlasKey,
        build: &mut dyn FnMut() -> Result<Option<(Size<DevicePixels>, Cow<'a, [u8]>)>>,
    ) -> Result<Option<AtlasTile>> {
        let kind = key.texture_kind();
        let storage_lock = match kind {
            AtlasTextureKind::Monochrome => &self.mono,
            AtlasTextureKind::Polychrome | AtlasTextureKind::Subpixel => &self.poly,
        };
        let mut st = storage_lock.lock();
        if let Some(tile) = st.tiles.get(&key) {
            return Ok(Some(*tile));
        }
        let Some((size, bytes)) = build()? else {
            return Ok(None);
        };
        let w = size.width.0.max(0) as u32;
        let h = size.height.0.max(0) as u32;
        let (x, y) = st.allocate(w, h)?;
        if w > 0 && h > 0 {
            st.blit(x, y, w, h, bytes.as_ref());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let tile = AtlasTile {
            texture_id: AtlasTextureId {
                index: if kind == AtlasTextureKind::Monochrome { 0 } else { 1 },
                kind,
            },
            tile_id: TileId(id),
            padding: 0,
            bounds: Bounds {
                origin: Point {
                    x: DevicePixels(x as i32),
                    y: DevicePixels(y as i32),
                },
                size,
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
            let mut st = self.poly.lock();
            if let Some(tile) = st.tiles.remove(key) {
                st.record_freed(tile);
                st.reclaim_tail();
                true
            } else {
                false
            }
        };
        if removed_mono || removed_poly {
            self.glyphs_invalidated.store(true, Ordering::Release);
        }
    }

    fn remove_where(&self, predicate: &mut dyn FnMut(&AtlasKey) -> bool) {
        let mut changed = false;
        for lock in [&self.mono, &self.poly] {
            let mut st = lock.lock();
            let mut freed = Vec::new();
            st.tiles.retain(|k, tile| {
                if predicate(k) {
                    freed.push(*tile);
                    false
                } else {
                    true
                }
            });
            if !freed.is_empty() {
                changed = true;
                for tile in freed {
                    st.record_freed(tile);
                }
                st.reclaim_tail();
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

        // Polychrome texture reports 4 BPP and uploads independently
        let poly_id = AtlasTextureId {
            index: 1,
            kind: AtlasTextureKind::Polychrome,
        };
        assert_eq!(
            atlas.texture_bytes(poly_id),
            (ATLAS_DIM * ATLAS_DIM * 4) as usize
        );
        let mut poly_uploads = 0usize;
        atlas.upload_polychrome_if_dirty(|buf| {
            poly_uploads += 1;
            assert_eq!(buf.len(), (ATLAS_DIM * ATLAS_DIM * 4) as usize);
        });
        atlas.upload_polychrome_if_dirty(|_| poly_uploads += 1);
        assert_eq!(poly_uploads, 1);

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
}

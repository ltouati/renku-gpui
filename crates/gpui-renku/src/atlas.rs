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

pub const ATLAS_DIM: u32 = 1024;
const TILE_PAD: u32 = 1;

struct AtlasStorage {
    tiles: HashMap<AtlasKey, AtlasTile>,
    pixels: Vec<u8>, // ATLAS_DIM * ATLAS_DIM R8Unorm monochrome coverage
    cursor_x: u32,
    cursor_y: u32,
    shelf_h: u32,
    dirty: bool,
}

impl AtlasStorage {
    fn new() -> Self {
        Self {
            tiles: HashMap::new(),
            pixels: vec![0u8; (ATLAS_DIM * ATLAS_DIM) as usize],
            cursor_x: TILE_PAD,
            cursor_y: TILE_PAD,
            shelf_h: 0,
            dirty: true,
        }
    }

    fn allocate(&mut self, w: u32, h: u32) -> Result<(u32, u32)> {
        if w == 0 || h == 0 {
            return Ok((0, 0));
        }
        if self.cursor_x + w + TILE_PAD > ATLAS_DIM {
            self.cursor_x = TILE_PAD;
            self.cursor_y += self.shelf_h + TILE_PAD;
            self.shelf_h = 0;
        }
        if self.cursor_y + h + TILE_PAD > ATLAS_DIM {
            return Err(anyhow!("RenkuAtlas monochrome texture full"));
        }
        let pos = (self.cursor_x, self.cursor_y);
        self.cursor_x += w + TILE_PAD;
        self.shelf_h = self.shelf_h.max(h);
        Ok(pos)
    }

    fn blit_r8(&mut self, x: u32, y: u32, w: u32, h: u32, src: &[u8]) {
        for row in 0..h {
            let dst_off = ((y + row) * ATLAS_DIM + x) as usize;
            let src_off = (row * w) as usize;
            let len = (w as usize).min(src.len().saturating_sub(src_off));
            if len > 0 && dst_off + len <= self.pixels.len() {
                self.pixels[dst_off..dst_off + len].copy_from_slice(&src[src_off..src_off + len]);
            }
        }
        self.dirty = true;
    }
}

pub struct RenkuAtlas {
    storage: Mutex<AtlasStorage>,
    next_id: AtomicU32,
    glyphs_invalidated: AtomicBool,
}

impl RenkuAtlas {
    pub fn new() -> Self {
        Self {
            storage: Mutex::new(AtlasStorage::new()),
            next_id: AtomicU32::new(1),
            glyphs_invalidated: AtomicBool::new(false),
        }
    }

    /// If the atlas has been modified since the last GPU upload, invokes `upload`
    /// with the full `ATLAS_DIM × ATLAS_DIM` `R8Unorm` pixel buffer and clears dirty.
    pub fn upload_if_dirty<F: FnOnce(&[u8])>(&self, upload: F) {
        let mut st = self.storage.lock();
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
        let mut st = self.storage.lock();
        if let Some(tile) = st.tiles.get(&key) {
            return Ok(Some(tile.clone()));
        }
        let Some((size, bytes)) = build()? else {
            return Ok(None);
        };
        let w = size.width.0.max(0) as u32;
        let h = size.height.0.max(0) as u32;
        let (x, y) = st.allocate(w, h)?;
        if w > 0 && h > 0 {
            st.blit_r8(x, y, w, h, bytes.as_ref());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let tile = AtlasTile {
            texture_id: AtlasTextureId {
                index: 0,
                kind: AtlasTextureKind::Monochrome,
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
        st.tiles.insert(key, tile.clone());
        Ok(Some(tile))
    }

    fn remove(&self, key: &AtlasKey) {
        if self.storage.lock().tiles.remove(key).is_some() {
            self.glyphs_invalidated.store(true, Ordering::Release);
        }
    }

    fn remove_where(&self, predicate: &mut dyn FnMut(&AtlasKey) -> bool) {
        let mut st = self.storage.lock();
        let before = st.tiles.len();
        st.tiles.retain(|k, _| !predicate(k));
        if st.tiles.len() != before {
            self.glyphs_invalidated.store(true, Ordering::Release);
        }
    }

    fn texture_bytes(&self, _texture_id: AtlasTextureId) -> usize {
        (ATLAS_DIM * ATLAS_DIM) as usize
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
}

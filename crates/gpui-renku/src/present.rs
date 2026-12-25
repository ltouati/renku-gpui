// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Zero-copy presentation controller for `gpui-renku`.
//!
//! Coordinates RenkuOS `AS_SET_3D_OVERLAY` hardware underlays (zero CPU pixel
//! copies) with automatic fallback to direct-pointer `BBitmap` presentation
//! when hardware underlays are unavailable or declined by `app_server`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentPath {
    /// Hardware underlay active via `AS_SET_3D_OVERLAY` — zero CPU copies.
    ZeroCopyUnderlay { scanout_token: u32 },
    /// Direct pointer copy from GPU `Memory::Shared` / BAR2 SHM into `BBitmap`
    /// without intermediate `Vec<u8>` allocations.
    DirectBitmapFallback,
}

pub trait UnderlaySink {
    /// Registers or clears (`scanout_token == 0`) a hardware 3D underlay with
    /// `app_server`. Returns `Ok(true)` if the hardware underlay is active.
    fn set_underlay(
        &mut self,
        scanout_token: u32,
        width: u32,
        height: u32,
    ) -> Result<bool, String>;

    /// Fallback 2D presentation directly from a GPU-mapped BGRA slice.
    fn present_bgra(
        &mut self,
        pixels: &[u8],
        width: u32,
        height: u32,
        row_stride_bytes: u32,
    ) -> Result<(), String>;
}

pub struct PresentController {
    active_token: Option<u32>,
    active_size: (u32, u32),
}

impl Default for PresentController {
    fn default() -> Self {
        Self::new()
    }
}

impl PresentController {
    pub fn new() -> Self {
        Self {
            active_token: None,
            active_size: (0, 0),
        }
    }

    pub fn active_path(&self) -> PresentPath {
        match self.active_token {
            Some(token) => PresentPath::ZeroCopyUnderlay {
                scanout_token: token,
            },
            None => PresentPath::DirectBitmapFallback,
        }
    }

    pub fn present_frame<S: UnderlaySink>(
        &mut self,
        sink: &mut S,
        scanout_token: Option<u32>,
        fallback_pixels: &[u8],
        width: u32,
        height: u32,
        row_stride_bytes: u32,
    ) -> Result<PresentPath, String> {
        if let Some(token) = scanout_token.filter(|&t| t != 0) {
            if self.active_token == Some(token) && self.active_size == (width, height) {
                return Ok(PresentPath::ZeroCopyUnderlay {
                    scanout_token: token,
                });
            }
            if sink.set_underlay(token, width, height)? {
                self.active_token = Some(token);
                self.active_size = (width, height);
                return Ok(PresentPath::ZeroCopyUnderlay {
                    scanout_token: token,
                });
            }
            self.active_token = None;
            self.active_size = (0, 0);
        } else if self.active_token.is_some() {
            let _ = sink.set_underlay(0, 0, 0);
            self.active_token = None;
            self.active_size = (0, 0);
        }

        sink.present_bgra(fallback_pixels, width, height, row_stride_bytes)?;
        Ok(PresentPath::DirectBitmapFallback)
    }

    pub fn clear_underlay<S: UnderlaySink>(&mut self, sink: &mut S) {
        if self.active_token.take().is_some() {
            self.active_size = (0, 0);
            let _ = sink.set_underlay(0, 0, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockSink {
        underlay_supported: bool,
        underlay_calls: Vec<(u32, u32, u32)>,
        bitmap_calls: usize,
    }

    impl MockSink {
        fn new(underlay_supported: bool) -> Self {
            Self {
                underlay_supported,
                underlay_calls: Vec::new(),
                bitmap_calls: 0,
            }
        }
    }

    impl UnderlaySink for MockSink {
        fn set_underlay(
            &mut self,
            scanout_token: u32,
            width: u32,
            height: u32,
        ) -> Result<bool, String> {
            self.underlay_calls.push((scanout_token, width, height));
            Ok(scanout_token != 0 && self.underlay_supported)
        }

        fn present_bgra(
            &mut self,
            _pixels: &[u8],
            _width: u32,
            _height: u32,
            _row_stride_bytes: u32,
        ) -> Result<(), String> {
            self.bitmap_calls += 1;
            Ok(())
        }
    }

    #[test]
    fn uses_zero_copy_underlay_without_bitmap_copy_when_supported() {
        let mut ctrl = PresentController::new();
        let mut sink = MockSink::new(true);
        let dummy = [0u8; 64];

        let path = ctrl
            .present_frame(&mut sink, Some(42), &dummy, 4, 4, 16)
            .unwrap();
        assert_eq!(path, PresentPath::ZeroCopyUnderlay { scanout_token: 42 });
        assert_eq!(sink.bitmap_calls, 0);
        assert_eq!(sink.underlay_calls, vec![(42, 4, 4)]);

        // Second frame with same token & size avoids redundant app_server IPC
        let path2 = ctrl
            .present_frame(&mut sink, Some(42), &dummy, 4, 4, 16)
            .unwrap();
        assert_eq!(path2, PresentPath::ZeroCopyUnderlay { scanout_token: 42 });
        assert_eq!(sink.bitmap_calls, 0);
        assert_eq!(sink.underlay_calls.len(), 1);
    }

    #[test]
    fn falls_back_to_direct_bitmap_when_underlay_declined_or_absent() {
        let mut ctrl = PresentController::new();
        let mut sink = MockSink::new(false);
        let dummy = [0u8; 64];

        let path = ctrl
            .present_frame(&mut sink, Some(99), &dummy, 4, 4, 16)
            .unwrap();
        assert_eq!(path, PresentPath::DirectBitmapFallback);
        assert_eq!(sink.bitmap_calls, 1);
        assert_eq!(ctrl.active_path(), PresentPath::DirectBitmapFallback);
    }

    #[test]
    fn re_registers_underlay_on_resize_and_clears_on_teardown() {
        let mut ctrl = PresentController::new();
        let mut sink = MockSink::new(true);
        let dummy = [0u8; 64];

        ctrl.present_frame(&mut sink, Some(7), &dummy, 640, 400, 2560)
            .unwrap();
        ctrl.present_frame(&mut sink, Some(7), &dummy, 800, 600, 3328)
            .unwrap();
        assert_eq!(sink.underlay_calls, vec![(7, 640, 400), (7, 800, 600)]);

        ctrl.clear_underlay(&mut sink);
        assert_eq!(
            sink.underlay_calls,
            vec![(7, 640, 400), (7, 800, 600), (0, 0, 0)]
        );
        assert_eq!(ctrl.active_path(), PresentPath::DirectBitmapFallback);
    }

    #[test]
    fn zero_or_none_token_clears_active_underlay_and_falls_back_to_bitmap() {
        let mut ctrl = PresentController::default();
        assert_eq!(ctrl.active_path(), PresentPath::DirectBitmapFallback);

        let mut sink = MockSink::new(true);
        let dummy = [0u8; 64];
        ctrl.present_frame(&mut sink, Some(11), &dummy, 4, 4, 16)
            .unwrap();
        assert_eq!(
            ctrl.active_path(),
            PresentPath::ZeroCopyUnderlay { scanout_token: 11 }
        );

        // Passing Some(0) clears active underlay and falls back to bitmap
        let p = ctrl
            .present_frame(&mut sink, Some(0), &dummy, 4, 4, 16)
            .unwrap();
        assert_eq!(p, PresentPath::DirectBitmapFallback);
        assert_eq!(sink.underlay_calls.last(), Some(&(0, 0, 0)));
        assert_eq!(sink.bitmap_calls, 1);

        // Clearing an already-cleared controller is a no-op
        let calls_before = sink.underlay_calls.len();
        ctrl.clear_underlay(&mut sink);
        assert_eq!(sink.underlay_calls.len(), calls_before);
    }

    #[test]
    fn propagates_underlay_and_bitmap_sink_errors() {
        struct FailingSink {
            fail_underlay: bool,
        }
        impl UnderlaySink for FailingSink {
            fn set_underlay(&mut self, _: u32, _: u32, _: u32) -> Result<bool, String> {
                if self.fail_underlay {
                    Err("underlay ipc failed".into())
                } else {
                    Ok(false)
                }
            }
            fn present_bgra(&mut self, _: &[u8], _: u32, _: u32, _: u32) -> Result<(), String> {
                Err("bitmap write failed".into())
            }
        }

        let mut ctrl = PresentController::new();
        let dummy = [0u8; 16];
        let mut s1 = FailingSink { fail_underlay: true };
        assert!(ctrl.present_frame(&mut s1, Some(5), &dummy, 2, 2, 8).is_err());

        let mut s2 = FailingSink { fail_underlay: false };
        assert!(ctrl.present_frame(&mut s2, Some(5), &dummy, 2, 2, 8).is_err());
    }
}

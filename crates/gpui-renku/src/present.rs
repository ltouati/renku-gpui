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

    /// Reveals a previously hidden native window (after an underlay scanout
    /// token has been pre-armed) so `app_server` promotes the 3D underlay
    /// directly without a 2D `BBitmap` fallback copy.
    fn reveal_window(&mut self) {}
}

/// Number of idle ticks after an unpromoted frame during which we probe
/// `app_server` for asynchronous 3D underlay promotion without re-rendering.
const ASYNC_PROMOTION_PROBES: u8 = 4;

pub struct PresentController {
    active_token: Option<u32>,
    underlay_promoted: bool,
    ever_promoted_underlay: bool,
    promotion_probes_remaining: u8,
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
            underlay_promoted: false,
            ever_promoted_underlay: false,
            promotion_probes_remaining: 0,
        }
    }

    /// Returns `true` when an active scanout token is awaiting async promotion
    /// by `app_server` (e.g. immediately after Frame 1 on a static window).
    pub fn needs_promotion_probe(&self) -> bool {
        !self.underlay_promoted
            && self.active_token.is_some()
            && self.promotion_probes_remaining > 0
    }

    /// Re-arms the short async promotion probe budget (used when a window
    /// crosses back onto the screen after an off-screen demotion).
    pub fn arm_promotion_probe(&mut self) {
        if self.active_token.is_some() {
            self.promotion_probes_remaining = ASYNC_PROMOTION_PROBES;
        }
    }

    pub fn is_underlay_active(&self) -> bool {
        self.underlay_promoted && self.active_token.is_some()
    }

    pub fn active_path(&self) -> PresentPath {
        match (self.underlay_promoted, self.active_token) {
            (true, Some(token)) => PresentPath::ZeroCopyUnderlay {
                scanout_token: token,
            },
            _ => PresentPath::DirectBitmapFallback,
        }
    }

    /// Returns `true` when the previous frame confirmed hardware underlay
    /// promotion and a non-zero scanout token is ready, allowing the GPU
    /// renderer to skip its CPU readback copy (including across resizes;
    /// `present_frame_lazy` still falls back to on-demand readback if the
    /// compositor ever declines promotion).
    pub fn should_skip_readback(
        &self,
        scanout_token: Option<u32>,
        width: u32,
        height: u32,
    ) -> bool {
        self.should_skip_readback_for_reveal(scanout_token, width, height, false)
    }

    /// Like `should_skip_readback`, also skipping CPU readback when re-revealing
    /// a hidden window that already proved 3D underlay support on this display.
    pub fn should_skip_readback_for_reveal(
        &self,
        scanout_token: Option<u32>,
        _width: u32,
        _height: u32,
        pending_reveal: bool,
    ) -> bool {
        (self.underlay_promoted || (pending_reveal && self.ever_promoted_underlay))
            && scanout_token.is_some_and(|t| t != 0)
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
        self.present_frame_lazy(
            sink,
            scanout_token,
            width,
            height,
            row_stride_bytes,
            || fallback_pixels,
        )
    }

    /// Presents a rendered frame via `AS_SET_3D_OVERLAY` when a non-zero
    /// `scanout_token` is supplied, invoking `fallback_pixels` lazily ONLY when
    /// the compositor has not yet promoted (or has temporarily declined) the
    /// hardware underlay.
    ///
    /// Always pokes `sink.set_underlay()` for every newly rendered frame so
    /// `app_server`'s `SyncOverlaysOnly()` fast path wakes the display
    /// accelerant on ping-pong swaps and idle frames without redrawing 2D pixels.
    pub fn present_frame_lazy<'a, S, F>(
        &mut self,
        sink: &mut S,
        scanout_token: Option<u32>,
        width: u32,
        height: u32,
        row_stride_bytes: u32,
        fallback_pixels: F,
    ) -> Result<PresentPath, String>
    where
        S: UnderlaySink,
        F: FnOnce() -> &'a [u8],
    {
        self.present_frame_for_reveal_lazy(
            sink,
            scanout_token,
            width,
            height,
            row_stride_bytes,
            false,
            fallback_pixels,
        )
        .map(|(path, _)| path)
    }

    /// Presents a frame, using zero-readback direct 3D re-reveal when
    /// `pending_reveal` is true on a window that has already promoted
    /// `AS_SET_3D_OVERLAY` on this display.
    ///
    /// Returns `(path, revealed_during_present)`.
    #[allow(clippy::too_many_arguments)]
    pub fn present_frame_for_reveal_lazy<'a, S, F>(
        &mut self,
        sink: &mut S,
        scanout_token: Option<u32>,
        width: u32,
        height: u32,
        row_stride_bytes: u32,
        pending_reveal: bool,
        fallback_pixels: F,
    ) -> Result<(PresentPath, bool), String>
    where
        S: UnderlaySink,
        F: FnOnce() -> &'a [u8],
    {
        if let Some(token) = scanout_token.filter(|&t| t != 0) {
            let mut promoted = sink.set_underlay(token, width, height)?;
            let mut revealed = false;
            if !promoted && pending_reveal && self.ever_promoted_underlay {
                // Token is now pre-armed in app_server while hidden; reveal the
                // window so Compositor promotes the 3D underlay directly with
                // zero CPU readback or fallback BBitmap copy.
                sink.reveal_window();
                revealed = true;
                promoted = sink.set_underlay(token, width, height)?;
            }
            self.active_token = Some(token);
            self.underlay_promoted = promoted;
            if promoted {
                self.ever_promoted_underlay = true;
                self.promotion_probes_remaining = 0;
                return Ok((
                    PresentPath::ZeroCopyUnderlay {
                        scanout_token: token,
                    },
                    revealed,
                ));
            }
            self.promotion_probes_remaining = ASYNC_PROMOTION_PROBES;
            let pixels = fallback_pixels();
            sink.present_bgra(pixels, width, height, row_stride_bytes)?;
            return Ok((PresentPath::DirectBitmapFallback, revealed));
        }

        if self.active_token.is_some() {
            let _ = sink.set_underlay(0, 0, 0);
            self.active_token = None;
            self.underlay_promoted = false;
            self.promotion_probes_remaining = 0;
        }

        let pixels = fallback_pixels();
        sink.present_bgra(pixels, width, height, row_stride_bytes)?;
        Ok((PresentPath::DirectBitmapFallback, false))
    }

    /// Re-queries `app_server` underlay promotion for the already-rendered
    /// `active_token` without running GPUI layout or GPU shaders.
    ///
    /// - If `app_server` promotes the existing scanout token, transitions
    ///   silently to `ZeroCopyUnderlay` with zero CPU pixel copies.
    /// - If `app_server` just demoted a previously promoted underlay (e.g. the
    ///   user dragged an idle window partially off-screen), invokes
    ///   `fallback_pixels` ONCE to populate the 2D `WindowBuffer` cleanly.
    pub fn reconcile_underlay_lazy<'a, S, F>(
        &mut self,
        sink: &mut S,
        width: u32,
        height: u32,
        row_stride_bytes: u32,
        fallback_pixels: F,
    ) -> Result<Option<PresentPath>, String>
    where
        S: UnderlaySink,
        F: FnOnce() -> &'a [u8],
    {
        let Some(token) = self.active_token.filter(|&t| t != 0) else {
            self.promotion_probes_remaining = 0;
            return Ok(None);
        };
        self.promotion_probes_remaining = self.promotion_probes_remaining.saturating_sub(1);
        let was_promoted = self.underlay_promoted;
        let promoted = sink.set_underlay(token, width, height)?;
        self.underlay_promoted = promoted;
        if promoted {
            self.ever_promoted_underlay = true;
            self.promotion_probes_remaining = 0;
            return Ok(Some(PresentPath::ZeroCopyUnderlay {
                scanout_token: token,
            }));
        }
        if was_promoted {
            let pixels = fallback_pixels();
            sink.present_bgra(pixels, width, height, row_stride_bytes)?;
        }
        Ok(Some(PresentPath::DirectBitmapFallback))
    }

    pub fn clear_underlay<S: UnderlaySink>(&mut self, sink: &mut S) {
        self.underlay_promoted = false;
        self.promotion_probes_remaining = 0;
        if self.active_token.take().is_some() {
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

        // Second frame pokes app_server SyncOverlaysOnly() with zero bitmap copies
        let path2 = ctrl
            .present_frame(&mut sink, Some(42), &dummy, 4, 4, 16)
            .unwrap();
        assert_eq!(path2, PresentPath::ZeroCopyUnderlay { scanout_token: 42 });
        assert_eq!(sink.bitmap_calls, 0);
        assert_eq!(sink.underlay_calls.len(), 2);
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

        assert!(ctrl.is_underlay_active());
        ctrl.clear_underlay(&mut sink);
        assert!(!ctrl.is_underlay_active());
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

    #[test]
    fn promotes_asynchronously_pokes_every_frame_and_skips_readback_when_active() {
        struct AsyncPromoSink {
            promote_after: usize,
            underlay_calls: Vec<(u32, u32, u32)>,
            bitmap_calls: usize,
            force_decline: bool,
        }
        impl UnderlaySink for AsyncPromoSink {
            fn set_underlay(
                &mut self,
                scanout_token: u32,
                width: u32,
                height: u32,
            ) -> Result<bool, String> {
                self.underlay_calls.push((scanout_token, width, height));
                if scanout_token == 0 || self.force_decline {
                    return Ok(false);
                }
                Ok(self.underlay_calls.len() >= self.promote_after)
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

        let mut ctrl = PresentController::new();
        let mut sink = AsyncPromoSink {
            promote_after: 2,
            underlay_calls: Vec::new(),
            bitmap_calls: 0,
            force_decline: false,
        };
        let dummy = [0u8; 64];
        let mut readback_calls = 0usize;

        // Frame 1: not yet promoted -> readback & bitmap fallback, token kept registered
        assert!(!ctrl.should_skip_readback(Some(101), 4, 4));
        let p1 = ctrl
            .present_frame_lazy(&mut sink, Some(101), 4, 4, 16, || {
                readback_calls += 1;
                &dummy
            })
            .unwrap();
        assert_eq!(p1, PresentPath::DirectBitmapFallback);
        assert_eq!(readback_calls, 1);
        assert_eq!(sink.bitmap_calls, 1);
        assert!(!ctrl.should_skip_readback(Some(102), 4, 4));

        // Frame 2 (ping-pong token 102): Compositor has now promoted -> ZeroCopyUnderlay!
        let p2 = ctrl
            .present_frame_lazy(&mut sink, Some(102), 4, 4, 16, || {
                readback_calls += 1;
                &dummy
            })
            .unwrap();
        assert_eq!(p2, PresentPath::ZeroCopyUnderlay { scanout_token: 102 });
        assert_eq!(readback_calls, 1);
        assert_eq!(sink.bitmap_calls, 1);

        // Frame 3 (ping-pong back to 101): skip readback is TRUE, still pokes set_underlay!
        assert!(ctrl.should_skip_readback(Some(101), 4, 4));
        let p3 = ctrl
            .present_frame_lazy(&mut sink, Some(101), 4, 4, 16, || {
                readback_calls += 1;
                &dummy
            })
            .unwrap();
        assert_eq!(p3, PresentPath::ZeroCopyUnderlay { scanout_token: 101 });
        assert_eq!(readback_calls, 1);
        assert_eq!(sink.bitmap_calls, 1);
        assert_eq!(sink.underlay_calls.len(), 3);

        // Frame 4: same token 101 still pokes set_underlay (zero-wake SyncOverlaysOnly poke)
        let p4 = ctrl
            .present_frame_lazy(&mut sink, Some(101), 4, 4, 16, || {
                readback_calls += 1;
                &dummy
            })
            .unwrap();
        assert_eq!(p4, PresentPath::ZeroCopyUnderlay { scanout_token: 101 });
        assert_eq!(sink.underlay_calls.len(), 4);
        assert_eq!(readback_calls, 1);

        // Frame 5: window dragged off-screen -> compositor declines underlay -> on-demand readback!
        sink.force_decline = true;
        let p5 = ctrl
            .present_frame_lazy(&mut sink, Some(102), 4, 4, 16, || {
                readback_calls += 1;
                &dummy
            })
            .unwrap();
        assert_eq!(p5, PresentPath::DirectBitmapFallback);
        assert_eq!(readback_calls, 2);
        assert_eq!(sink.bitmap_calls, 2);
        assert!(!ctrl.should_skip_readback(Some(101), 4, 4));

        // Frame 6: dragged back on-screen -> seamlessly resumes zero-copy!
        sink.force_decline = false;
        let p6 = ctrl
            .present_frame_lazy(&mut sink, Some(101), 4, 4, 16, || {
                readback_calls += 1;
                &dummy
            })
            .unwrap();
        assert_eq!(p6, PresentPath::ZeroCopyUnderlay { scanout_token: 101 });
        assert_eq!(readback_calls, 2);
        assert!(ctrl.should_skip_readback(Some(102), 4, 4));

        // Resize while promoted keeps zero-copy readback skipped (lazy fallback
        // still handles any unexpected promotion decline inside present_frame_lazy).
        assert!(ctrl.should_skip_readback(Some(201), 8, 8));
        assert!(!ctrl.should_skip_readback(Some(0), 8, 8));
        assert!(!ctrl.should_skip_readback(None, 8, 8));
    }

    #[test]
    fn reconcile_underlay_promotes_without_redraw_and_reads_back_once_on_demotion() {
        struct BoundarySink {
            promote_after: usize,
            underlay_calls: Vec<(u32, u32, u32)>,
            bitmap_calls: usize,
            force_decline: bool,
        }
        impl UnderlaySink for BoundarySink {
            fn set_underlay(
                &mut self,
                scanout_token: u32,
                width: u32,
                height: u32,
            ) -> Result<bool, String> {
                self.underlay_calls.push((scanout_token, width, height));
                if scanout_token == 0 || self.force_decline {
                    return Ok(false);
                }
                Ok(self.underlay_calls.len() >= self.promote_after)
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

        let mut ctrl = PresentController::new();
        let mut sink = BoundarySink {
            promote_after: 2,
            underlay_calls: Vec::new(),
            bitmap_calls: 0,
            force_decline: false,
        };
        let dummy = [0u8; 64];
        let mut readback_calls = 0usize;

        // Frame 1: async promotion pending -> fallback bitmap presented, probe armed
        let p1 = ctrl
            .present_frame_lazy(&mut sink, Some(77), 4, 4, 16, || {
                readback_calls += 1;
                &dummy
            })
            .unwrap();
        assert_eq!(p1, PresentPath::DirectBitmapFallback);
        assert!(ctrl.needs_promotion_probe());
        assert_eq!(readback_calls, 1);

        // Idle probe (zero GPU redraw): app_server promotes token 77 -> zero-copy active!
        let p2 = ctrl
            .reconcile_underlay_lazy(&mut sink, 4, 4, 16, || {
                readback_calls += 1;
                &dummy
            })
            .unwrap();
        assert_eq!(p2, Some(PresentPath::ZeroCopyUnderlay { scanout_token: 77 }));
        assert!(!ctrl.needs_promotion_probe());
        assert_eq!(readback_calls, 1);
        assert_eq!(sink.bitmap_calls, 1);

        // Window dragged partially off-screen while idle -> single on-demand readback populates fallback
        sink.force_decline = true;
        let p3 = ctrl
            .reconcile_underlay_lazy(&mut sink, 4, 4, 16, || {
                readback_calls += 1;
                &dummy
            })
            .unwrap();
        assert_eq!(p3, Some(PresentPath::DirectBitmapFallback));
        assert_eq!(readback_calls, 2);
        assert_eq!(sink.bitmap_calls, 2);

        // Window dragged back fully on-screen -> re-promotes token 77 with zero readbacks
        sink.force_decline = false;
        let p4 = ctrl
            .reconcile_underlay_lazy(&mut sink, 4, 4, 16, || {
                readback_calls += 1;
                &dummy
            })
            .unwrap();
        assert_eq!(p4, Some(PresentPath::ZeroCopyUnderlay { scanout_token: 77 }));
        assert_eq!(readback_calls, 2);
        assert_eq!(sink.bitmap_calls, 2);
    }

    #[test]
    fn direct_3d_rereveal_skips_readback_and_bitmap_fallback_after_hide() {
        struct RevealAwareSink {
            visible: bool,
            underlay_supported: bool,
            reveal_calls: usize,
            bitmap_calls: usize,
            armed_token: u32,
        }

        impl UnderlaySink for RevealAwareSink {
            fn set_underlay(
                &mut self,
                scanout_token: u32,
                _width: u32,
                _height: u32,
            ) -> Result<bool, String> {
                self.armed_token = scanout_token;
                Ok(scanout_token != 0 && self.visible && self.underlay_supported)
            }

            fn present_bgra(
                &mut self,
                _pixels: &[u8],
                _width: u32,
                _height: u32,
                _row_stride_bytes: u32,
            ) -> Result<(), String> {
                self.bitmap_calls += 1;
                self.visible = true;
                Ok(())
            }

            fn reveal_window(&mut self) {
                self.reveal_calls += 1;
                self.visible = true;
            }
        }

        let mut ctrl = PresentController::new();
        let mut sink = RevealAwareSink {
            visible: false,
            underlay_supported: true,
            reveal_calls: 0,
            bitmap_calls: 0,
            armed_token: 0,
        };
        let dummy = [0u8; 64];
        let mut readback_calls = 0usize;

        // First-ever reveal (unknown if display supports 3D underlay): must NOT skip readback
        assert!(!ctrl.should_skip_readback_for_reveal(Some(11), 4, 4, true));
        let (p1, rev1) = ctrl
            .present_frame_for_reveal_lazy(&mut sink, Some(11), 4, 4, 16, true, || {
                readback_calls += 1;
                &dummy
            })
            .unwrap();
        assert_eq!(p1, PresentPath::DirectBitmapFallback);
        assert!(!rev1);
        assert_eq!(readback_calls, 1);
        assert_eq!(sink.bitmap_calls, 1);

        // Reconcile promotes underlay -> ever_promoted_underlay = true
        let p2 = ctrl
            .reconcile_underlay_lazy(&mut sink, 4, 4, 16, || {
                readback_calls += 1;
                &dummy
            })
            .unwrap();
        assert_eq!(p2, Some(PresentPath::ZeroCopyUnderlay { scanout_token: 11 }));

        // Resident hide clears underlay and hides native window
        sink.visible = false;
        ctrl.clear_underlay(&mut sink);
        assert!(!ctrl.is_underlay_active());

        // Resident re-reveal skips GPU->CPU readback AND promotes 3D underlay directly!
        assert!(ctrl.should_skip_readback_for_reveal(Some(22), 4, 4, true));
        let (p3, rev3) = ctrl
            .present_frame_for_reveal_lazy(&mut sink, Some(22), 4, 4, 16, true, || {
                readback_calls += 1;
                &dummy
            })
            .unwrap();
        assert_eq!(p3, PresentPath::ZeroCopyUnderlay { scanout_token: 22 });
        assert!(rev3);
        assert_eq!(sink.reveal_calls, 1);
        assert_eq!(readback_calls, 1, "must NOT invoke CPU readback on direct 3D re-reveal");
        assert_eq!(sink.bitmap_calls, 1, "must NOT blit 2D fallback bitmap on direct 3D re-reveal");

        // Defensive fallback: if display lost underlay support while hidden, falls back cleanly
        sink.visible = false;
        sink.underlay_supported = false;
        ctrl.clear_underlay(&mut sink);
        let (p4, rev4) = ctrl
            .present_frame_for_reveal_lazy(&mut sink, Some(33), 4, 4, 16, true, || {
                readback_calls += 1;
                &dummy
            })
            .unwrap();
        assert_eq!(p4, PresentPath::DirectBitmapFallback);
        assert!(rev4);
        assert_eq!(readback_calls, 2);
        assert_eq!(sink.bitmap_calls, 2);
    }
}

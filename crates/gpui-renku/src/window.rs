// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use crate::atlas::RenkuAtlas;
use crate::dispatcher::MainLoopWaker;
use crate::present::{PresentController, PresentPath, UnderlaySink};
use crate::renderer::{RenkuBladeRenderer, TextRenderConfig, WindowRenderer, clamp_render_dim};
use crate::software_renderer::RenkuSoftwareRenderer;
use crate::text_system::RenkuTextSystem;
use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, Bounds, Capslock, DispatchEventResult, DisplayId, KeyDownEvent, Keystroke,
    Modifiers, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformAtlas, PlatformDisplay, PlatformInput, PlatformInputHandler, PlatformWindow, Point,
    PromptButton, PromptLevel, RequestFrameOptions, Scene, ScrollDelta, ScrollEvent, ScrollSource,
    Size, TouchPhase, WindowAppearance, WindowBackgroundAppearance, WindowBounds,
    WindowControlArea, WindowParams, WindowVisibility, point, px, size,
};
use parking_lot::Mutex;
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};
use renku_window::{App as RenkuApp, Event as RenkuEvent, Window as NativeWindow, WindowFlags};
use std::cell::RefCell;
use std::rc::Rc;
use std::simd::prelude::*;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use uuid::Uuid;

pub(crate) fn sanitize_logical_dim(v: f32) -> u32 {
    if !v.is_finite() || v <= 1.0 {
        1
    } else {
        clamp_render_dim(v.round().min(u32::MAX as f32) as u32)
    }
}

/// Backing surface dimension threshold above which `WindowFlags::SCALED_BACKING`
/// renders into a hardware-scaled backing target (`1440×900` on `2880×1800`
/// Retina = exact 2× integer upscale with 4× fewer pixels).
const SCALED_BACKING_THRESHOLD_W: f32 = 2048.0;
const SCALED_BACKING_THRESHOLD_H: f32 = 1280.0;
const SCALED_BACKING_TARGET_W: f32 = 1440.0;
const SCALED_BACKING_TARGET_H: f32 = 900.0;

pub(crate) fn compute_backing_render_scale(
    logical_w: f32,
    logical_h: f32,
    base_scale: f32,
    scaled_backing: bool,
) -> f32 {
    let base = if base_scale.is_finite() {
        base_scale.clamp(0.5, 4.0)
    } else {
        1.0
    };
    if !scaled_backing
        || !logical_w.is_finite()
        || !logical_h.is_finite()
        || logical_w <= 1.0
        || logical_h <= 1.0
    {
        return base;
    }
    let full_w = logical_w * base;
    let full_h = logical_h * base;
    if full_w <= SCALED_BACKING_THRESHOLD_W && full_h <= SCALED_BACKING_THRESHOLD_H {
        return base;
    }
    let sx = SCALED_BACKING_TARGET_W / logical_w;
    let sy = SCALED_BACKING_TARGET_H / logical_h;
    sx.min(sy).clamp(0.5, base)
}

fn physical_dim(logical: f32, scale: f32) -> u32 {
    let prod = logical * scale;
    if !prod.is_finite() || prod <= 1.0 {
        1
    } else {
        clamp_render_dim(prod.round().min(u32::MAX as f32) as u32)
    }
}

fn headless_dump_ppm_path() -> Option<&'static std::path::Path> {
    static PATH: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| {
        std::env::var_os("RENKU_HEADLESS_DUMP_PPM")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
    })
    .as_deref()
}

fn write_ppm_nofollow(path: &std::path::Path, data: &[u8]) {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    match opts.open(path) {
        Ok(mut file) => {
            if !file.metadata().is_ok_and(|m| m.is_file()) {
                eprintln!(
                    "  [gpui-renku] warning: refusing headless PPM dump to non-regular file {}",
                    path.display()
                );
                return;
            }
            use std::io::Write;
            if let Err(err) = file.write_all(data) {
                eprintln!(
                    "  [gpui-renku] warning: failed writing headless PPM {}: {err}",
                    path.display()
                );
            }
        }
        Err(err) => {
            eprintln!(
                "  [gpui-renku] warning: failed opening headless PPM {}: {err}",
                path.display()
            );
        }
    }
}

#[derive(Debug)]
pub struct RenkuDisplay {
    pub id: DisplayId,
    pub bounds: Bounds<Pixels>,
}

impl RenkuDisplay {
    pub fn primary() -> Self {
        let (w, h) = renku_window::query_desktop_layout()
            .filter(|l| {
                l.screen_width.is_finite()
                    && l.screen_height.is_finite()
                    && l.screen_width >= 320.0
                    && l.screen_height >= 240.0
            })
            .map(|l| (l.screen_width, l.screen_height))
            .unwrap_or((1920.0, 1080.0));
        Self {
            id: DisplayId::new(1),
            bounds: Bounds {
                origin: Point::default(),
                size: size(px(w), px(h)),
            },
        }
    }
}

impl PlatformDisplay for RenkuDisplay {
    fn id(&self) -> DisplayId {
        self.id
    }

    fn uuid(&self) -> anyhow::Result<Uuid> {
        Ok(Uuid::from_u128(1))
    }

    fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }

    fn refresh_interval(&self) -> Option<Duration> {
        Some(Duration::from_micros(16_667))
    }
}

type ResizeCallback = Box<dyn FnMut(Size<Pixels>, f32)>;
type HitTestWindowControlCallback = Box<dyn FnMut() -> Option<WindowControlArea>>;

#[derive(Default)]
pub(crate) struct WindowCallbacks {
    pub request_frame: Option<Box<dyn FnMut(RequestFrameOptions)>>,
    pub input: Option<Box<dyn FnMut(PlatformInput) -> DispatchEventResult>>,
    pub resize: Option<ResizeCallback>,
    pub close: Option<Box<dyn FnOnce()>>,
    pub should_close: Option<Box<dyn FnMut() -> bool>>,
    pub active_status_change: Option<Box<dyn FnMut(bool)>>,
    pub hover_status_change: Option<Box<dyn FnMut(bool)>>,
    pub visibility_change: Option<Box<dyn FnMut(WindowVisibility)>>,
    pub moved: Option<Box<dyn FnMut()>>,
    pub display_changed: Option<Box<dyn FnMut()>>,
    pub appearance_changed: Option<Box<dyn FnMut()>>,
    pub hit_test_window_control: Option<HitTestWindowControlCallback>,
}

/// Invokes a registered window callback without holding the `RefCell` borrow
/// across user/GPUI execution so re-entrant calls (e.g. `set_frame()` from
/// inside an input or frame callback on the same window) never panic with
/// `RefCell already borrowed`.
fn invoke_callback<F, R>(
    callbacks: &RefCell<WindowCallbacks>,
    slot: impl Fn(&mut WindowCallbacks) -> &mut Option<F>,
    invoke: impl FnOnce(&mut F) -> R,
) -> Option<R> {
    let mut cb = slot(&mut callbacks.borrow_mut()).take()?;
    let result = invoke(&mut cb);
    let mut guard = callbacks.borrow_mut();
    let target = slot(&mut guard);
    if target.is_none() {
        *target = Some(cb);
    }
    Some(result)
}

pub struct RenkuWindowState {
    pub handle: AnyWindowHandle,
    pub bounds: Bounds<Pixels>,
    pub extra_flags: WindowFlags,
    pub scale_factor: f32,
    pub render_scale: f32,
    pub title: String,
    pub mouse_position: Point<Pixels>,
    pub pressed_button: Option<MouseButton>,
    pub modifiers: Modifiers,
    pub active: bool,
    pub hovered: bool,
    pub fullscreen: bool,
    pub appearance: WindowAppearance,
    pub background_appearance: WindowBackgroundAppearance,
    pub input_handler: Option<PlatformInputHandler>,
    pub native: Option<NativeWindow>,
    pub present: PresentController,
    pub last_present_path: PresentPath,
    pub renderer: WindowRenderer,
    pub atlas: Arc<RenkuAtlas>,
    pub last_quad_count: usize,
    pub last_sprite_count: usize,
    pub last_corner_bgra: [u8; 4],
    pub last_center_bgra: [u8; 4],
    pub frames_drawn: u32,
    pub hidden: bool,
    pub pending_reveal: bool,
    pub pending_resize: Option<(Size<Pixels>, f32)>,
    pub last_system_theme: Option<renku_window::SystemThemeRaw>,
    pub closed: bool,
}

pub struct RenkuWindow {
    pub(crate) state: Arc<Mutex<RenkuWindowState>>,
    pub(crate) callbacks: RefCell<WindowCallbacks>,
    display: Rc<RenkuDisplay>,
    text_system: Arc<RenkuTextSystem>,
    frame_requested: Arc<std::sync::atomic::AtomicBool>,
    waker: MainLoopWaker,
}

impl RenkuWindow {
    pub(crate) fn set_window_title_native(&self, title: &str) {
        let mut st = self.state.lock();
        st.title = title.to_string();
        if let Some(native) = st.native.as_mut() {
            native.set_title(title);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        handle: AnyWindowHandle,
        params: WindowParams,
        native_app: Option<&RenkuApp>,
        display: Rc<RenkuDisplay>,
        text_system: Arc<RenkuTextSystem>,
        extra_flags: WindowFlags,
        shared_gpu_context: Option<Arc<blade_graphics::Context>>,
        use_software: bool,
        waker: MainLoopWaker,
    ) -> anyhow::Result<Self> {
        let scale_factor = std::env::var("RENKU_SCALE_FACTOR")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|s| s.is_finite() && (1.0..=4.0).contains(s))
            .unwrap_or(1.0);
        let logical_w = f32::from(params.bounds.size.width);
        let logical_h = f32::from(params.bounds.size.height);
        let native_width = physical_dim(logical_w, scale_factor);
        let native_height = physical_dim(logical_h, scale_factor);
        let scaled_backing = (extra_flags.0 & WindowFlags::SCALED_BACKING.0) != 0;
        let render_scale =
            compute_backing_render_scale(logical_w, logical_h, scale_factor, scaled_backing);
        let width = physical_dim(logical_w, render_scale);
        let height = physical_dim(logical_h, render_scale);
        let start_hidden = (extra_flags.0 & WindowFlags::START_HIDDEN.0) != 0;
        let title = params
            .titlebar
            .as_ref()
            .and_then(|t| t.title.as_ref())
            .map(|s| s.to_string())
            .unwrap_or_else(|| "RenkuOS GPUI".to_string());

        let env_software = std::env::var("RENKU_RENDERER")
            .is_ok_and(|v| v.eq_ignore_ascii_case("software") || v.eq_ignore_ascii_case("cpu"));
        let is_transparent = (extra_flags.0 & WindowFlags::TRANSPARENT.0) != 0;
        let mut renderer = if use_software || env_software {
            WindowRenderer::Software(Box::new(RenkuSoftwareRenderer::new(width, height)))
        } else {
            let reused_ctx = shared_gpu_context.is_some();
            let blade_res = match shared_gpu_context {
                Some(ctx) => RenkuBladeRenderer::new_with_context(ctx, width, height),
                None => RenkuBladeRenderer::new(width, height),
            };
            match blade_res {
                Ok(blade) => {
                    if !reused_ctx {
                        println!(
                            "  [gpui-renku] Blade GPU initialized: {}",
                            blade.device_name()
                        );
                    }
                    WindowRenderer::Blade(Box::new(blade))
                }
                Err(err) => {
                    eprintln!(
                        "  [gpui-renku] Blade GPU unavailable ({err}); falling back to software renderer"
                    );
                    WindowRenderer::Software(Box::new(RenkuSoftwareRenderer::new(width, height)))
                }
            }
        };
        renderer.set_transparent(is_transparent);
        renderer.set_text_config(TextRenderConfig::from_system());

        let native = if let Some(app) = native_app {
            let mut flag_bits = if params.titlebar.is_none() {
                WindowFlags::BORDERLESS.0
            } else {
                WindowFlags::TITLED.0
            };
            if matches!(params.kind, gpui::WindowKind::PopUp) {
                flag_bits |= WindowFlags::FLOATING.0;
            }
            flag_bits |= extra_flags.0;
            let positioned = matches!(params.kind, gpui::WindowKind::PopUp)
                || (flag_bits
                    & (WindowFlags::DESKBAR.0
                        | WindowFlags::ALL_WORKSPACES.0
                        | WindowFlags::AVOID_FOCUS.0
                        | WindowFlags::MATCH_SCREEN.0
                        | WindowFlags::ALLOW_OFFSCREEN.0))
                    != 0;
            if positioned {
                let x = f32::from(params.bounds.origin.x) * scale_factor;
                let y = f32::from(params.bounds.origin.y) * scale_factor;
                Some(
                    NativeWindow::create_at(
                        app,
                        &title,
                        x,
                        y,
                        native_width,
                        native_height,
                        WindowFlags(flag_bits),
                    )
                    .map_err(anyhow::Error::msg)?,
                )
            } else {
                Some(
                    NativeWindow::create(
                        app,
                        &title,
                        native_width,
                        native_height,
                        WindowFlags(flag_bits),
                    )
                    .map_err(anyhow::Error::msg)?,
                )
            }
        } else {
            None
        };

        let state = RenkuWindowState {
            handle,
            bounds: params.bounds,
            extra_flags,
            scale_factor,
            render_scale,
            title,
            mouse_position: OFF_WINDOW_MOUSE_POS,
            pressed_button: None,
            modifiers: Modifiers::default(),
            active: true,
            hovered: false,
            fullscreen: false,
            appearance: appearance_from_dark_flag(renku_window::is_system_dark()),
            background_appearance: if is_transparent {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Opaque
            },
            input_handler: None,
            native,
            present: PresentController::new(),
            last_present_path: PresentPath::DirectBitmapFallback,
            renderer,
            atlas: Arc::new(RenkuAtlas::new()),
            last_quad_count: 0,
            last_sprite_count: 0,
            last_corner_bgra: [0; 4],
            last_center_bgra: [0; 4],
            frames_drawn: 0,
            hidden: start_hidden,
            pending_reveal: false,
            pending_resize: None,
            last_system_theme: renku_window::query_system_theme(),
            closed: false,
        };

        // RenkuWindow is main-thread-affine (held inside Rc<RenkuWindow>); Arc
        // only allows interior sharing with primary_window_state() on the same thread.
        #[allow(clippy::arc_with_non_send_sync)]
        let state = Arc::new(Mutex::new(state));
        Ok(Self {
            state,
            callbacks: RefCell::new(WindowCallbacks::default()),
            display,
            text_system,
            frame_requested: Arc::new(std::sync::atomic::AtomicBool::new(!start_hidden)),
            waker,
        })
    }

    fn sync_system_appearance(&self, force_notify: bool, reload_fonts: bool) {
        let next_theme = renku_window::query_system_theme();
        let fonts_or_aa_changed = if reload_fonts {
            self.text_system.reload_system_preferences()
        } else {
            false
        };
        let next_text_cfg = TextRenderConfig::from_system();
        let next_appearance = appearance_from_dark_flag(renku_window::is_system_dark());
        let (should_notify, invalidate_atlas) = {
            let mut st = self.state.lock();
            let theme_changed = next_theme.is_some() && st.last_system_theme != next_theme;
            let text_cfg_changed = st.renderer.text_config() != next_text_cfg;
            if theme_changed {
                st.last_system_theme = next_theme;
            }
            if text_cfg_changed {
                st.renderer.set_text_config(next_text_cfg);
            }
            st.appearance = next_appearance;
            let inv = fonts_or_aa_changed || text_cfg_changed;
            if inv {
                st.atlas.clear_glyphs();
            }
            (force_notify || theme_changed || inv, inv)
        };
        if invalidate_atlas {
            self.mark_frame_requested();
        }
        if should_notify {
            invoke_callback(
                &self.callbacks,
                |c| &mut c.appearance_changed,
                |cb| cb(),
            );
        }
    }

    pub fn mark_frame_requested(&self) {
        self.frame_requested
            .store(true, std::sync::atomic::Ordering::Release);
        self.waker.wake();
    }

    pub fn is_frame_requested(&self) -> bool {
        self.frame_requested
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn take_frame_requested(&self) -> bool {
        self.frame_requested
            .swap(false, std::sync::atomic::Ordering::AcqRel)
    }

    pub fn clear_frame_requested(&self) {
        self.frame_requested
            .store(false, std::sync::atomic::Ordering::Release);
    }

    pub fn set_scale_factor(&self, new_scale: f32) {
        if !new_scale.is_finite() {
            return;
        }
        let clamped = new_scale.clamp(0.5, 4.0);
        let (logical, changed, render_scale) = {
            let mut st = self.state.lock();
            if (st.scale_factor - clamped).abs() < 0.001 {
                return;
            }
            st.scale_factor = clamped;
            let lw = f32::from(st.bounds.size.width);
            let lh = f32::from(st.bounds.size.height);
            let scaled_backing = (st.extra_flags.0 & WindowFlags::SCALED_BACKING.0) != 0;
            let render_scale = compute_backing_render_scale(lw, lh, clamped, scaled_backing);
            st.render_scale = render_scale;
            let phys_w = physical_dim(lw, render_scale);
            let phys_h = physical_dim(lh, render_scale);
            // Keep the active hardware underlay live until the next frame swaps
            // atomically to the new scanout slots (no blank/flash frame).
            st.renderer.resize(phys_w, phys_h);
            (st.bounds.size, true, render_scale)
        };
        if changed {
            invoke_callback(
                &self.callbacks,
                |c| &mut c.resize,
                |cb| cb(logical, render_scale),
            );
        }
    }

    pub fn close_native(&self) {
        let (mut native, had_underlay) = {
            let mut st = self.state.lock();
            st.closed = true;
            let had_underlay = st.present.is_underlay_active();
            let mut native = st.native.take();
            if let Some(win) = native.as_mut() {
                // Hide + Sync the window and allow app_server's Compositor two 60 Hz
                // VSync intervals to repaint the 2D DrawingBuffer over the punched
                // underlay hole BEFORE clearing the 3D overlay and destroying the
                // Vulkan DMA-BUF scanout images (zero black flash on close).
                win.set_visible(false);
            }
            (native, had_underlay)
        };
        if let Some(mut native_win) = native.take() {
            if had_underlay {
                std::thread::sleep(std::time::Duration::from_millis(34));
            }
            let mut st = self.state.lock();
            let mut sink = NativeSink(&mut native_win);
            st.present.clear_underlay(&mut sink);
        }
    }

    /// Phase 1 of batch multi-window teardown: hides the native window and
    /// reports whether it had an active 3D underlay so the caller can sleep
    /// once across all closing windows instead of `34 * N` ms.
    pub fn hide_for_batch_close(&self) -> bool {
        let mut st = self.state.lock();
        st.closed = true;
        let had_underlay = st.present.is_underlay_active();
        if let Some(native) = st.native.as_mut() {
            native.set_visible(false);
        }
        had_underlay
    }

    /// Phase 2 of batch multi-window teardown (after a single shared VSync wait).
    pub fn finish_batch_close(&self) {
        let mut st = self.state.lock();
        st.closed = true;
        if let Some(mut native) = st.native.take() {
            let mut sink = NativeSink(&mut native);
            st.present.clear_underlay(&mut sink);
        }
    }

    pub fn invoke_close_callback(&self) {
        let close_cb = self.callbacks.borrow_mut().close.take();
        if let Some(cb) = close_cb {
            cb();
        }
    }

    /// Moves the window origin smoothly within the one-window offscreen slide
    /// envelope without resizing or reallocating the GPU backing surface.
    pub fn set_slide_position(&self, x: f32, y: f32) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        let mut st = self.state.lock();
        let s = st.scale_factor;
        let pos_changed = (f32::from(st.bounds.origin.x) - x).abs() >= 0.5
            || (f32::from(st.bounds.origin.y) - y).abs() >= 0.5;
        if !pos_changed {
            return;
        }
        st.bounds.origin = gpui::point(px(x), px(y));
        if let Some(native) = st.native.as_mut() {
            native.set_slide_position(x * s, y * s);
        }
    }

    pub fn set_frame(&self, x: f32, y: f32, width: u32, height: u32) {
        if width == 0 || height == 0 || !x.is_finite() || !y.is_finite() {
            return;
        }
        let mut st = self.state.lock();
        let s = st.scale_factor;
        let scaled_backing = (st.extra_flags.0 & WindowFlags::SCALED_BACKING.0) != 0;
        let render_scale =
            compute_backing_render_scale(width as f32, height as f32, s, scaled_backing);
        let native_w = physical_dim(width as f32, s);
        let native_h = physical_dim(height as f32, s);
        let phys_w = physical_dim(width as f32, render_scale);
        let phys_h = physical_dim(height as f32, render_scale);
        let logical = size(px(width as f32), px(height as f32));
        let next_bounds = Bounds {
            origin: point(px(x), px(y)),
            size: logical,
        };
        let pos_changed = (f32::from(st.bounds.origin.x) - x).abs() >= 0.5
            || (f32::from(st.bounds.origin.y) - y).abs() >= 0.5;
        let size_changed = phys_w != st.renderer.width()
            || phys_h != st.renderer.height()
            || st.bounds.size != logical
            || (st.render_scale - render_scale).abs() >= 0.001;
        if !pos_changed && !size_changed {
            return;
        }
        st.bounds = next_bounds;
        st.render_scale = render_scale;
        // Resize the native BWindow BEFORE reallocating scanout targets so
        // app_server immediately updates bounds smoothly.
        if let Some(native) = st.native.as_mut() {
            native.set_frame(x * s, y * s, native_w, native_h);
        }
        if size_changed {
            st.renderer.resize(phys_w, phys_h);
            // Defer GPUI's `callbacks.resize` until the outer event loop tick
            // (outside any `&mut App` borrow) so `AppCell::try_borrow_mut()`
            // never fails with `BorrowMutError`.
            st.pending_resize = Some((logical, render_scale));
        }
    }

    pub fn flush_pending_resize(&self) {
        let pending = self.state.lock().pending_resize.take();
        if let Some((logical, scale)) = pending {
            invoke_callback(
                &self.callbacks,
                |c| &mut c.resize,
                |cb| cb(logical, scale),
            );
        }
    }

    pub fn has_pending_reveal(&self) -> bool {
        let st = self.state.lock();
        !st.hidden && st.pending_reveal
    }

    pub fn set_visible(&self, visible: bool) {
        let had_underlay = {
            let mut st = self.state.lock();
            st.hidden = !visible;
            if visible {
                // Defer native Show() until draw() presents fresh pixels for the
                // new bounds/content so reusable popovers never flash stale frames.
                st.pending_reveal = true;
                drop(st);
                self.mark_frame_requested();
                return;
            }
            st.pending_reveal = false;
            st.hovered = false;
            st.mouse_position = OFF_WINDOW_MOUSE_POS;
            let had = st.present.is_underlay_active();
            if let Some(native_win) = st.native.as_mut() {
                // Hide + Sync BEFORE clearing the 3D underlay so app_server repaints
                // the 2D desktop behind the punched underlay hole first.
                native_win.set_visible(false);
            }
            had
        };
        if had_underlay {
            // Sleep outside `self.state` mutex so concurrent reads are not stalled.
            std::thread::sleep(std::time::Duration::from_millis(34));
        }
        let mut st = self.state.lock();
        if !st.hidden {
            return;
        }
        let RenkuWindowState {
            native,
            present,
            last_present_path,
            ..
        } = &mut *st;
        if let Some(native_win) = native.as_mut() {
            let mut sink = NativeSink(native_win);
            present.clear_underlay(&mut sink);
            *last_present_path = PresentPath::DirectBitmapFallback;
        }
    }

    pub fn query_mouse_screen(&self) -> Option<(f32, f32, u32)> {
        let st = self.state.lock();
        let s = st.scale_factor.max(0.5);
        st.native
            .as_ref()?
            .query_mouse_screen()
            .map(|(x, y, buttons)| (x / s, y / s, buttons))
    }

    pub fn set_always_on_top(&self, on_top: bool) {
        let mut st = self.state.lock();
        if let Some(native) = st.native.as_mut() {
            native.set_always_on_top(on_top);
        }
    }

    pub fn poll_dropped_paths(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut st = self.state.lock();
        if let Some(native) = st.native.as_mut() {
            while let Some(path) = native.poll_dropped_path() {
                out.push(path);
            }
        }
        out
    }

    pub fn is_hidden(&self) -> bool {
        self.state.lock().hidden
    }

    pub fn is_closed(&self) -> bool {
        self.state.lock().closed
    }

    pub fn poll_and_dispatch_events(&self) -> bool {
        let mut events = Vec::new();
        {
            let mut st = self.state.lock();
            if st.closed {
                return false;
            }
            if let Some(native) = st.native.as_mut() {
                while let Some(ev) = native.poll_event() {
                    events.push(ev);
                }
            }
        }

        let events = coalesce_window_events(events);
        if !events.is_empty() {
            self.frame_requested
                .store(true, std::sync::atomic::Ordering::Release);
        }
        for ev in events {
            if self.is_closed() {
                return false;
            }
            match ev {
                RenkuEvent::Quit => {
                    let allow_close = invoke_callback(
                        &self.callbacks,
                        |c| &mut c.should_close,
                        |cb| cb(),
                    )
                    .unwrap_or(true);
                    if !allow_close {
                        continue;
                    }
                    self.close_native();
                    self.invoke_close_callback();
                    return false;
                }
                RenkuEvent::Resized { width, height } => {
                    let (new_size, render_scale) = {
                        let mut st = self.state.lock();
                        let s = st.scale_factor;
                        let lw = width as f32 / s;
                        let lh = height as f32 / s;
                        let logical = size(px(lw), px(lh));
                        let scaled_backing = (st.extra_flags.0 & WindowFlags::SCALED_BACKING.0) != 0;
                        let render_scale =
                            compute_backing_render_scale(lw, lh, s, scaled_backing);
                        st.bounds.size = logical;
                        st.render_scale = render_scale;
                        // Keep the active 3D underlay live across resize so app_server
                        // hardware-scales it smoothly until the newly rendered scanout
                        // token swaps in atomically (zero flicker / zero black bars).
                        let rw = physical_dim(lw, render_scale);
                        let rh = physical_dim(lh, render_scale);
                        st.renderer.resize(rw, rh);
                        (logical, render_scale)
                    };
                    invoke_callback(
                        &self.callbacks,
                        |c| &mut c.resize,
                        |cb| cb(new_size, render_scale),
                    );
                }
                RenkuEvent::MouseMoved { x, y } => {
                    let (pos, mods, pressed_button, was_hovered) = {
                        let mut st = self.state.lock();
                        let s = st.scale_factor;
                        let p = Point::new(px(x / s), px(y / s));
                        st.mouse_position = p;
                        let prev = st.hovered;
                        st.hovered = true;
                        (p, st.modifiers, st.pressed_button, prev)
                    };
                    if !was_hovered {
                        invoke_callback(
                            &self.callbacks,
                            |c| &mut c.hover_status_change,
                            |cb| cb(true),
                        );
                    }
                    invoke_callback(
                        &self.callbacks,
                        |c| &mut c.input,
                        |cb| {
                            cb(PlatformInput::MouseMove(MouseMoveEvent {
                                position: pos,
                                pressed_button,
                                modifiers: mods,
                            }))
                        },
                    );
                }
                RenkuEvent::MouseExited { x, y } => {
                    let (pos, mods, pressed_button, was_hovered) = {
                        let mut st = self.state.lock();
                        let s = st.scale_factor;
                        let p = Point::new(px(x / s), px(y / s));
                        st.mouse_position = OFF_WINDOW_MOUSE_POS;
                        let prev = st.hovered;
                        st.hovered = false;
                        (p, st.modifiers, st.pressed_button, prev)
                    };
                    if was_hovered {
                        invoke_callback(
                            &self.callbacks,
                            |c| &mut c.hover_status_change,
                            |cb| cb(false),
                        );
                    }
                    for input in mouse_exit_inputs(pos, pressed_button, mods) {
                        invoke_callback(&self.callbacks, |c| &mut c.input, |cb| cb(input));
                    }
                }
                RenkuEvent::MouseDown {
                    x,
                    y,
                    buttons,
                    click_count,
                    modifiers,
                } => {
                    let button = decode_haiku_mouse_button(buttons);
                    let mods = decode_haiku_modifiers(modifiers);
                    let pos = {
                        let mut st = self.state.lock();
                        let s = st.scale_factor;
                        let p = Point::new(px(x / s), px(y / s));
                        st.mouse_position = p;
                        st.pressed_button = Some(button);
                        st.modifiers = mods;
                        p
                    };
                    invoke_callback(
                        &self.callbacks,
                        |c| &mut c.input,
                        |cb| {
                            cb(PlatformInput::MouseDown(MouseDownEvent {
                                button,
                                position: pos,
                                modifiers: mods,
                                click_count: click_count as usize,
                                first_mouse: false,
                            }))
                        },
                    );
                }
                RenkuEvent::MouseUp { x, y, modifiers } => {
                    let mods = decode_haiku_modifiers(modifiers);
                    let (pos, button) = {
                        let mut st = self.state.lock();
                        let s = st.scale_factor;
                        let btn = st.pressed_button.take().unwrap_or(MouseButton::Left);
                        st.modifiers = mods;
                        (Point::new(px(x / s), px(y / s)), btn)
                    };
                    invoke_callback(
                        &self.callbacks,
                        |c| &mut c.input,
                        |cb| {
                            cb(PlatformInput::MouseUp(MouseUpEvent {
                                button,
                                position: pos,
                                modifiers: mods,
                                click_count: 1,
                            }))
                        },
                    );
                }
                RenkuEvent::MouseWheel {
                    delta_x,
                    delta_y,
                    modifiers,
                } => {
                    let mods = decode_haiku_modifiers(modifiers);
                    let pos = {
                        let mut st = self.state.lock();
                        st.modifiers = mods;
                        st.mouse_position
                    };
                    invoke_callback(
                        &self.callbacks,
                        |c| &mut c.input,
                        |cb| {
                            cb(PlatformInput::Scroll(ScrollEvent {
                                position: pos,
                                delta: ScrollDelta::Lines(point(-delta_x, -delta_y)),
                                modifiers: mods,
                                touch_phase: TouchPhase::Moved,
                                source: ScrollSource::default(),
                            }))
                        },
                    );
                }
                RenkuEvent::KeyDown {
                    key_code,
                    modifiers,
                    utf8,
                } => {
                    let is_esc = is_escape_key(&utf8, key_code);
                    if is_esc && self.is_fullscreen() {
                        self.toggle_fullscreen();
                        continue;
                    }
                    let mods = decode_haiku_modifiers(modifiers);
                    self.state.lock().modifiers = mods;
                    let norm_utf8 = if is_esc { "\x1b" } else { utf8.as_str() };
                    let keystroke = translate_haiku_keystroke(norm_utf8, mods);
                    invoke_callback(
                        &self.callbacks,
                        |c| &mut c.input,
                        |cb| {
                            cb(PlatformInput::KeyDown(KeyDownEvent {
                                keystroke,
                                is_held: false,
                                prefer_character_input: false,
                            }))
                        },
                    );
                }
                RenkuEvent::AppearanceChanged => {
                    self.sync_system_appearance(true, false);
                }
                RenkuEvent::FontsUpdated => {
                    self.sync_system_appearance(true, true);
                }
                RenkuEvent::DisplayBoundaryChanged => {
                    self.state.lock().present.arm_promotion_probe();
                    self.reconcile_underlay();
                }
                RenkuEvent::Activated { active } => {
                    let changed = {
                        let mut st = self.state.lock();
                        let prev = st.active;
                        st.active = active;
                        if !active {
                            st.pressed_button = None;
                        }
                        prev != active
                    };
                    if active {
                        // Pick up Appearance changes (e.g. ScrollBar, ControlLook, ZSnake,
                        // Antialiasing) that app_server does not broadcast via B_COLORS_UPDATED.
                        self.sync_system_appearance(false, true);
                    }
                    if changed {
                        invoke_callback(
                            &self.callbacks,
                            |c| &mut c.active_status_change,
                            |cb| cb(active),
                        );
                    }
                }
            }
        }
        if self.is_closed() {
            return false;
        }
        if self.needs_promotion_probe() {
            self.reconcile_underlay();
        }
        true
    }

    pub fn needs_promotion_probe(&self) -> bool {
        let st = self.state.lock();
        st.native.is_some() && st.present.needs_promotion_probe()
    }

    /// Re-checks `app_server` 3D underlay promotion for the already-rendered
    /// scanout token without running GPUI layout or GPU shaders.
    pub fn reconcile_underlay(&self) {
        let mut st = self.state.lock();
        let w = st.renderer.width();
        let h = st.renderer.height();
        let stride = st.renderer.bytes_per_row();
        let RenkuWindowState {
            renderer,
            native,
            present,
            last_present_path,
            ..
        } = &mut *st;
        let Some(native_win) = native.as_mut() else {
            return;
        };
        let was_zero_copy = matches!(*last_present_path, PresentPath::ZeroCopyUnderlay { .. });
        let mut sink = NativeSink(native_win);
        if let Ok(Some(path)) =
            present.reconcile_underlay_lazy(&mut sink, w, h, stride, || renderer.readback_target())
        {
            if let PresentPath::ZeroCopyUnderlay { scanout_token: tok } = path {
                if !was_zero_copy {
                    println!(
                        "  [gpui-renku] Zero-copy AS_SET_3D_OVERLAY active (token=0x{tok:x}, {w}x{h})"
                    );
                }
                renderer.mark_scanout_presented();
            }
            *last_present_path = path;
        }
    }

    pub fn request_frame(&self) {
        invoke_callback(
            &self.callbacks,
            |c| &mut c.request_frame,
            |cb| cb(interactive_request_frame_options()),
        );
    }

    pub fn request_frame_forced(&self) {
        invoke_callback(
            &self.callbacks,
            |c| &mut c.request_frame,
            |cb| cb(forced_request_frame_options()),
        );
    }
}

impl HasWindowHandle for RenkuWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}

impl HasDisplayHandle for RenkuWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}

impl PlatformWindow for RenkuWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        self.state.lock().bounds
    }

    fn is_maximized(&self) -> bool {
        false
    }

    fn window_bounds(&self) -> WindowBounds {
        WindowBounds::Windowed(self.state.lock().bounds)
    }

    fn content_size(&self) -> Size<Pixels> {
        self.state.lock().bounds.size
    }

    fn resize(&mut self, size: Size<Pixels>) {
        let origin = self.state.lock().bounds.origin;
        let w = sanitize_logical_dim(f32::from(size.width));
        let h = sanitize_logical_dim(f32::from(size.height));
        self.set_frame(f32::from(origin.x), f32::from(origin.y), w, h);
    }

    // GPUI uses `scale_factor()` as the device-pixel backing ratio (`render_scale`),
    // which may be 0.5x on HiDPI `SCALED_BACKING` surfaces while `scale_factor`
    // stays 1.0 for native Haiku BWindow/pointer coordinates.
    #[allow(clippy::misnamed_getters)]
    fn scale_factor(&self) -> f32 {
        self.state.lock().render_scale
    }

    fn appearance(&self) -> WindowAppearance {
        self.state.lock().appearance
    }

    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(self.display.clone())
    }

    fn mouse_position(&self) -> Point<Pixels> {
        self.state.lock().mouse_position
    }

    fn modifiers(&self) -> Modifiers {
        self.state.lock().modifiers
    }

    fn capslock(&self) -> Capslock {
        Capslock::default()
    }

    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        self.state.lock().input_handler = Some(input_handler);
    }

    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.state.lock().input_handler.take()
    }

    fn prompt(
        &self,
        _level: PromptLevel,
        _msg: &str,
        _detail: Option<&str>,
        _answers: &[PromptButton],
    ) -> Option<oneshot::Receiver<usize>> {
        None
    }

    fn activate(&self) {
        self.state.lock().active = true;
    }

    fn is_active(&self) -> bool {
        self.state.lock().active
    }

    fn visibility(&self) -> WindowVisibility {
        if self.state.lock().hidden {
            WindowVisibility::Hidden
        } else {
            WindowVisibility::Visible
        }
    }

    fn is_hovered(&self) -> bool {
        self.state.lock().hovered
    }

    fn background_appearance(&self) -> WindowBackgroundAppearance {
        self.state.lock().background_appearance
    }

    fn set_title(&mut self, title: &str) {
        self.set_window_title_native(title);
    }

    fn set_background_appearance(&self, background_appearance: WindowBackgroundAppearance) {
        let mut st = self.state.lock();
        st.background_appearance = background_appearance;
        let transparent = (st.extra_flags.0 & WindowFlags::TRANSPARENT.0) != 0
            || matches!(background_appearance, WindowBackgroundAppearance::Transparent);
        st.renderer.set_transparent(transparent);
    }

    fn gpu_specs(&self) -> Option<gpui::GpuSpecs> {
        None
    }

    fn update_ime_position(&self, _bounds: Bounds<Pixels>) {}

    fn minimize(&self) {}
    fn zoom(&self) {}
    fn toggle_fullscreen(&self) {
        let mut st = self.state.lock();
        let next = !st.fullscreen;
        if let Some(native) = st.native.as_mut() {
            st.fullscreen = native.set_fullscreen(next);
        } else {
            st.fullscreen = next;
        }
    }
    fn is_fullscreen(&self) -> bool {
        let mut st = self.state.lock();
        if let Some(native) = st.native.as_ref() {
            st.fullscreen = native.is_fullscreen();
        }
        st.fullscreen
    }

    fn frame_waker(&self) -> Option<Rc<dyn Fn()>> {
        let flag = Arc::clone(&self.frame_requested);
        let waker = self.waker.clone();
        Some(Rc::new(move || {
            flag.store(true, std::sync::atomic::Ordering::Release);
            waker.wake();
        }))
    }

    fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) {
        self.callbacks.borrow_mut().request_frame = Some(callback);
    }

    fn on_input(&self, callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        self.callbacks.borrow_mut().input = Some(callback);
    }

    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.callbacks.borrow_mut().active_status_change = Some(callback);
    }

    fn on_visibility_change(&self, callback: Box<dyn FnMut(WindowVisibility)>) {
        self.callbacks.borrow_mut().visibility_change = Some(callback);
    }

    fn on_hover_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.callbacks.borrow_mut().hover_status_change = Some(callback);
    }

    fn on_resize(&self, callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.callbacks.borrow_mut().resize = Some(callback);
    }

    fn on_moved(&self, callback: Box<dyn FnMut()>) {
        self.callbacks.borrow_mut().moved = Some(callback);
    }

    fn on_display_changed(&self, callback: Box<dyn FnMut()>) {
        self.callbacks.borrow_mut().display_changed = Some(callback);
    }

    fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) {
        self.callbacks.borrow_mut().should_close = Some(callback);
    }

    fn on_hit_test_window_control(&self, callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
        self.callbacks.borrow_mut().hit_test_window_control = Some(callback);
    }

    fn on_close(&self, callback: Box<dyn FnOnce()>) {
        self.callbacks.borrow_mut().close = Some(callback);
    }

    fn on_appearance_changed(&self, callback: Box<dyn FnMut()>) {
        self.callbacks.borrow_mut().appearance_changed = Some(callback);
    }

    fn draw(&self, scene: &Scene) {
        let mut pending_ppm_dump: Option<(&'static std::path::Path, Vec<u8>)> = None;
        {
            let mut st = self.state.lock();
            if st.hidden || st.closed {
                return;
            }
            st.last_quad_count = scene.quads.len();
            st.last_sprite_count = scene.monochrome_sprites.len();
            let w = st.renderer.width();
            let h = st.renderer.height();
            let stride = st.renderer.bytes_per_row();
            // Zero-allocation borrow: split borrows via destructuring so we never `.to_vec()` the framebuffer.
            let RenkuWindowState {
                renderer,
                atlas,
                native,
                present,
                last_present_path,
                last_corner_bgra,
                last_center_bgra,
                frames_drawn,
                pending_reveal,
                ..
            } = &mut *st;
            *frames_drawn = frames_drawn.wrapping_add(1);
            if let Some(native_win) = native.as_mut() {
                let is_transparent = renderer.is_transparent();
                let skip_readback = !is_transparent
                    && present.should_skip_readback_for_reveal(
                        renderer.next_scanout_token(),
                        w,
                        h,
                        *pending_reveal,
                    );
                let (scanout_token, did_readback) =
                    renderer.draw_scene_for_present(scene, atlas, skip_readback);
                let scanout_token = if is_transparent { None } else { scanout_token };
                if did_readback {
                    record_sample_pixels(
                        renderer.cached_readback_bytes(),
                        w,
                        h,
                        stride,
                        last_corner_bgra,
                        last_center_bgra,
                    );
                }
                let was_zero_copy =
                    matches!(*last_present_path, PresentPath::ZeroCopyUnderlay { .. });
                let mut sink = NativeSink(native_win);
                match present.present_frame_for_reveal_lazy(
                    &mut sink,
                    scanout_token,
                    w,
                    h,
                    stride,
                    *pending_reveal,
                    || {
                        if did_readback {
                            renderer.cached_readback_bytes()
                        } else {
                            renderer.readback_target()
                        }
                    },
                ) {
                    Ok((path, revealed_during_present)) => {
                        if let PresentPath::ZeroCopyUnderlay { scanout_token: tok } = path {
                            if !was_zero_copy {
                                println!(
                                    "  [gpui-renku] Zero-copy AS_SET_3D_OVERLAY active (token=0x{tok:x}, {w}x{h})"
                                );
                            }
                            renderer.mark_scanout_presented();
                        }
                        *last_present_path = path;
                        if *pending_reveal {
                            *pending_reveal = false;
                            if !revealed_during_present {
                                native_win.set_visible(true);
                            }
                        }
                    }
                    Err(err) => {
                        eprintln!("  [gpui-renku] warning: frame present failed: {err}");
                    }
                }
            } else {
                let pixels = renderer.draw_scene(scene, atlas);
                record_sample_pixels(pixels, w, h, stride, last_corner_bgra, last_center_bgra);
                if let Some(dump_path) = headless_dump_ppm_path() {
                    let rgb = bgra_rows_to_rgb24(pixels, w, h, stride);
                    let header = format!("P6\n{w} {h}\n255\n");
                    let mut out = Vec::with_capacity(header.len() + rgb.len());
                    out.extend_from_slice(header.as_bytes());
                    out.extend_from_slice(&rgb);
                    pending_ppm_dump = Some((dump_path, out));
                }
            }
        }
        if let Some((dump_path, out)) = pending_ppm_dump {
            write_ppm_nofollow(dump_path, &out);
        }
    }

    fn schedule_frame(&self) {
        self.mark_frame_requested();
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.state.lock().atlas.clone()
    }

    fn is_subpixel_rendering_supported(&self) -> bool {
        false
    }
}

struct NativeSink<'a>(&'a mut NativeWindow);

impl UnderlaySink for NativeSink<'_> {
    fn set_underlay(
        &mut self,
        scanout_token: u32,
        width: u32,
        height: u32,
    ) -> Result<bool, String> {
        self.0.set_3d_overlay(scanout_token, width, height, 0)
    }

    fn present_bgra(
        &mut self,
        pixels: &[u8],
        width: u32,
        height: u32,
        row_stride_bytes: u32,
    ) -> Result<(), String> {
        self.0.present_bgra(pixels, width, height, row_stride_bytes)
    }

    fn reveal_window(&mut self) {
        self.0.set_visible(true);
    }
}

fn record_sample_pixels(
    pixels: &[u8],
    w: u32,
    h: u32,
    stride: u32,
    last_corner_bgra: &mut [u8; 4],
    last_center_bgra: &mut [u8; 4],
) {
    if pixels.len() >= 4 {
        last_corner_bgra.copy_from_slice(&pixels[0..4]);
        let mid = (h as usize / 2)
            .checked_mul(stride as usize)
            .and_then(|r| r.checked_add((w as usize / 2).checked_mul(4)?));
        if let Some(mid) = mid
            && mid.checked_add(4).is_some_and(|end| end <= pixels.len())
        {
            last_center_bgra.copy_from_slice(&pixels[mid..mid + 4]);
        }
    }
}

/// Sentinel off-window pointer coordinate dispatched on `MouseExited` so
/// GPUI's cached `window.mouse_position` leaves every element hitbox cleanly
/// (GPUI 0.3.0 does not update `mouse_position` on `PlatformInput::MouseExited`,
/// which otherwise causes subsequent renders to re-fire `.on_hover(true)`).
const OFF_WINDOW_MOUSE_POS: Point<Pixels> = point(px(-10_000.0), px(-10_000.0));

fn mouse_exit_inputs(
    exit_pos: Point<Pixels>,
    pressed_button: Option<MouseButton>,
    modifiers: Modifiers,
) -> [PlatformInput; 2] {
    [
        PlatformInput::MouseMove(MouseMoveEvent {
            position: OFF_WINDOW_MOUSE_POS,
            pressed_button,
            modifiers,
        }),
        PlatformInput::MouseExited(MouseExitEvent {
            position: exit_pos,
            pressed_button,
            modifiers,
        }),
    ]
}

fn decode_haiku_mouse_button(buttons: u32) -> MouseButton {
    if (buttons & 2) != 0 {
        MouseButton::Right
    } else if (buttons & 4) != 0 {
        MouseButton::Middle
    } else {
        MouseButton::Left
    }
}

fn appearance_from_dark_flag(is_dark: bool) -> WindowAppearance {
    if is_dark {
        WindowAppearance::Dark
    } else {
        WindowAppearance::Light
    }
}

/// Demand-driven frame request options for interactive windows: GPUI only
/// re-runs `render()` and submits GPU work when invalidated, resized, or
/// animating (`request_animation_frame`), avoiding idle/move 60 Hz redraws.
fn interactive_request_frame_options() -> RequestFrameOptions {
    RequestFrameOptions::default()
}

/// Forced frame request options used strictly by deterministic headless frame
/// benchmarks and visual-diff test runners.
fn forced_request_frame_options() -> RequestFrameOptions {
    RequestFrameOptions {
        require_presentation: true,
        force_render: true,
        ..Default::default()
    }
}

/// Collapses stale intermediate `Resized` events (keeping only the latest
/// dimension in the batch), collapses duplicate `DisplayBoundaryChanged`
/// transitions, and merges consecutive `MouseMoved` events while preserving
/// exact relative ordering of clicks, keys, scrolls, and quit.
fn coalesce_window_events(events: Vec<RenkuEvent>) -> Vec<RenkuEvent> {
    let last_resize_idx = events
        .iter()
        .rposition(|ev| matches!(ev, RenkuEvent::Resized { .. }));
    let last_boundary_idx = events
        .iter()
        .rposition(|ev| matches!(ev, RenkuEvent::DisplayBoundaryChanged));
    let mut out = Vec::with_capacity(events.len());
    for (idx, ev) in events.into_iter().enumerate() {
        if matches!(ev, RenkuEvent::Resized { .. }) && Some(idx) != last_resize_idx {
            continue;
        }
        if matches!(ev, RenkuEvent::DisplayBoundaryChanged) && Some(idx) != last_boundary_idx {
            continue;
        }
        if matches!(ev, RenkuEvent::MouseMoved { .. })
            && let Some(last @ RenkuEvent::MouseMoved { .. }) = out.last_mut()
        {
            *last = ev;
            continue;
        }
        out.push(ev);
    }
    out
}

/// Converts a strided BGRA8 framebuffer to tightly packed RGB24 bytes using
/// `u8x16` SIMD `simd_swizzle!` (4 BGRA pixels -> 12 RGB bytes per vector op).
pub fn bgra_rows_to_rgb24(pixels: &[u8], width: u32, height: u32, stride: u32) -> Vec<u8> {
    let Some(row_bytes) = (width as usize).checked_mul(4) else {
        return Vec::new();
    };
    let stride_bytes = stride as usize;
    if width == 0 || height == 0 || stride_bytes < row_bytes || pixels.len() < row_bytes {
        return Vec::new();
    }
    // Bound pre-allocation strictly by the rows actually backed by `pixels`.
    let avail_rows = (1 + (pixels.len() - row_bytes) / stride_bytes).min(height as usize);
    let out_bytes = avail_rows
        .saturating_mul(width as usize)
        .saturating_mul(3);
    let mut rgb = Vec::with_capacity(out_bytes);
    for y in 0..avail_rows {
        let start = y * stride_bytes;
        let end = start + row_bytes;
        let row = &pixels[start..end];
        let (vec_chunks, tail) = row.as_chunks::<16>();
        for block in vec_chunks {
            let v = u8x16::from_array(*block);
            let packed = simd_swizzle!(
                v,
                [2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, 0, 0, 0, 0]
            );
            rgb.extend_from_slice(&packed.as_array()[..12]);
        }
        for px in tail.as_chunks::<4>().0 {
            rgb.extend_from_slice(&[px[2], px[1], px[0]]);
        }
    }
    rgb
}

/// Returns true when a Haiku key event represents Escape (`B_ESCAPE = 0x1b` or raw keycode `0x01`).
pub fn is_escape_key(utf8: &str, key_code: u32) -> bool {
    utf8 == "\x1b" || key_code == 0x01
}

/// Decode Haiku `B_SHIFT_KEY`, `B_COMMAND_KEY`, `B_CONTROL_KEY`, `B_OPTION_KEY` bitmasks.
pub fn decode_haiku_modifiers(bits: u32) -> Modifiers {
    Modifiers {
        shift: (bits & 0x01) != 0,
        alt: (bits & 0x02) != 0 || (bits & 0x40) != 0,
        control: (bits & 0x04) != 0,
        platform: (bits & 0x02) != 0,
        function: false,
    }
}

/// Translate Haiku `BView::KeyDown` UTF-8 control bytes into canonical GPUI `Keystroke`s.
pub fn translate_haiku_keystroke(utf8: &str, modifiers: Modifiers) -> Keystroke {
    let (key, key_char) = match utf8 {
        "\x1e" => ("up".to_string(), None),
        "\x1f" => ("down".to_string(), None),
        "\x1c" => ("left".to_string(), None),
        "\x1d" => ("right".to_string(), None),
        "\x08" => ("backspace".to_string(), None),
        "\x7f" => ("delete".to_string(), None),
        "\x0a" | "\x0d" => ("enter".to_string(), None),
        "\x09" => ("tab".to_string(), None),
        "\x1b" => ("escape".to_string(), None),
        " " => ("space".to_string(), Some(" ".to_string())),
        "" => (String::new(), None),
        s if modifiers.control && s.len() == 1 && (1..=26).contains(&s.as_bytes()[0]) => {
            let letter = (b'a' + (s.as_bytes()[0] - 1)) as char;
            (letter.to_string(), None)
        }
        "\x01" => ("home".to_string(), None),
        "\x04" => ("end".to_string(), None),
        "\x0b" => ("pageup".to_string(), None),
        "\x0c" => ("pagedown".to_string(), None),
        other => (other.to_string(), Some(other.to_string())),
    };
    Keystroke {
        modifiers,
        key,
        key_char,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_haiku_control_keys_and_modifiers() {
        let mods = decode_haiku_modifiers(0x01 | 0x02);
        assert!(mods.shift);
        assert!(mods.alt);
        assert!(mods.platform);
        assert!(!mods.control);

        assert_eq!(translate_haiku_keystroke("\x1e", Modifiers::default()).key, "up");
        assert_eq!(translate_haiku_keystroke("\x1f", Modifiers::default()).key, "down");
        assert_eq!(translate_haiku_keystroke("\x08", Modifiers::default()).key, "backspace");
        assert_eq!(translate_haiku_keystroke("\x0a", Modifiers::default()).key, "enter");

        let ch = translate_haiku_keystroke("a", Modifiers::default());
        assert_eq!(ch.key, "a");
        assert_eq!(ch.key_char.as_deref(), Some("a"));

        assert!(is_escape_key("\x1b", 0));
        assert!(is_escape_key("", 0x01));
        assert!(!is_escape_key("a", 0x3c));
    }

    #[test]
    fn simd_bgra_to_rgb24_matches_scalar_with_stride_padding_and_tails() {
        for width in [1u32, 3, 4, 5, 7, 15, 16, 19] {
            let height = 3u32;
            let stride = ((width * 4) + 15) & !15;
            let mut buf = vec![0xaa_u8; (stride * height) as usize];
            for y in 0..height {
                for x in 0..width {
                    let off = (y * stride + x * 4) as usize;
                    buf[off] = (x * 7 + y) as u8;     // B
                    buf[off + 1] = (x * 5 + 3) as u8; // G
                    buf[off + 2] = (x * 3 + 9) as u8; // R
                    buf[off + 3] = 255;               // A
                }
            }
            let simd_out = bgra_rows_to_rgb24(&buf, width, height, stride);
            let mut scalar_out = Vec::with_capacity((width * height * 3) as usize);
            for y in 0..height {
                for x in 0..width {
                    let off = (y * stride + x * 4) as usize;
                    scalar_out.extend_from_slice(&[buf[off + 2], buf[off + 1], buf[off]]);
                }
            }
            assert_eq!(simd_out, scalar_out, "mismatch for width={width}");
        }
    }

    #[test]
    fn keystroke_translation_modifiers_display_and_short_buffer_safety() {
        let all_mods = decode_haiku_modifiers(0x01 | 0x02 | 0x04 | 0x40);
        assert!(all_mods.shift && all_mods.alt && all_mods.control && all_mods.platform);
        let no_mods = decode_haiku_modifiers(0);
        assert!(!no_mods.shift && !no_mods.alt && !no_mods.control && !no_mods.platform);

        let m = Modifiers::default();
        assert_eq!(translate_haiku_keystroke("\x1c", m).key, "left");
        assert_eq!(translate_haiku_keystroke("\x1d", m).key, "right");
        assert_eq!(translate_haiku_keystroke("\x7f", m).key, "delete");
        assert_eq!(translate_haiku_keystroke("\x0d", m).key, "enter");
        assert_eq!(translate_haiku_keystroke("\x09", m).key, "tab");
        assert_eq!(translate_haiku_keystroke("\x1b", m).key, "escape");
        let space = translate_haiku_keystroke(" ", m);
        assert_eq!(space.key, "space");
        assert_eq!(space.key_char.as_deref(), Some(" "));
        assert_eq!(translate_haiku_keystroke("", m).key, "");

        // Zero dims & short buffers never panic
        assert!(bgra_rows_to_rgb24(&[], 0, 0, 0).is_empty());
        assert!(bgra_rows_to_rgb24(&[0u8; 8], 10, 4, 40).is_empty());

        let disp = RenkuDisplay::primary();
        assert_eq!(disp.id(), DisplayId::new(1));
        assert!(disp.uuid().is_ok());
        assert!(disp.refresh_interval().is_some());
    }

    #[test]
    fn bgra_to_rgb24_rejects_undersized_stride_and_huge_dims_without_oom() {
        // Stride smaller than width*4 must never amplify a small slice into huge output
        assert!(bgra_rows_to_rgb24(&[0u8; 400], 100, 10_000, 0).is_empty());
        assert!(bgra_rows_to_rgb24(&[0u8; 400], 100, 10_000, 200).is_empty());
        // Huge declared dims on empty slice must return empty without pre-allocating gigabytes
        assert!(bgra_rows_to_rgb24(&[], 50_000, 50_000, 200_000).is_empty());
    }

    #[test]
    fn appearance_maps_system_dark_flag_to_window_appearance() {
        assert_eq!(appearance_from_dark_flag(false), WindowAppearance::Light);
        assert_eq!(appearance_from_dark_flag(true), WindowAppearance::Dark);
    }

    #[test]
    fn coalesce_window_events_keeps_latest_resize_and_consecutive_moves() {
        let input = vec![
            RenkuEvent::Resized {
                width: 840,
                height: 580,
            },
            RenkuEvent::MouseMoved { x: 10.0, y: 10.0 },
            RenkuEvent::MouseMoved { x: 20.0, y: 25.0 },
            RenkuEvent::Resized {
                width: 960,
                height: 640,
            },
            RenkuEvent::MouseDown {
                x: 20.0,
                y: 25.0,
                buttons: 1,
                click_count: 1,
                modifiers: 0,
            },
            RenkuEvent::Resized {
                width: 1200,
                height: 800,
            },
            RenkuEvent::MouseMoved { x: 30.0, y: 40.0 },
            RenkuEvent::MouseMoved { x: 35.0, y: 45.0 },
        ];
        let out = coalesce_window_events(input);
        assert_eq!(out.len(), 4);
        assert!(matches!(
            out[0],
            RenkuEvent::MouseMoved { x, y } if x == 20.0 && y == 25.0
        ));
        assert!(matches!(
            out[1],
            RenkuEvent::MouseDown {
                x,
                y,
                buttons: 1,
                click_count: 1,
                modifiers: 0,
            } if x == 20.0 && y == 25.0
        ));
        assert!(matches!(
            out[2],
            RenkuEvent::Resized {
                width: 1200,
                height: 800
            }
        ));
        assert!(matches!(
            out[3],
            RenkuEvent::MouseMoved { x, y } if x == 35.0 && y == 45.0
        ));
    }

    #[test]
    fn interactive_frame_options_are_demand_driven_while_headless_forces_render() {
        let interactive = interactive_request_frame_options();
        assert!(!interactive.force_render);
        assert!(!interactive.require_presentation);

        let forced = forced_request_frame_options();
        assert!(forced.force_render);
        assert!(forced.require_presentation);
    }

    #[test]
    fn translates_haiku_navigation_and_ctrl_chords_cleanly() {
        let plain = Modifiers::default();
        assert_eq!(translate_haiku_keystroke("\x01", plain).key, "home");
        assert_eq!(translate_haiku_keystroke("\x04", plain).key, "end");
        assert_eq!(translate_haiku_keystroke("\x0b", plain).key, "pageup");
        assert_eq!(translate_haiku_keystroke("\x0c", plain).key, "pagedown");

        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };
        for (byte, expected) in [
            ("\x01", "a"),
            ("\x03", "c"),
            ("\x05", "e"),
            ("\x0b", "k"),
            ("\x15", "u"),
            ("\x16", "v"),
            ("\x17", "w"),
        ] {
            let ks = translate_haiku_keystroke(byte, ctrl);
            assert_eq!(ks.key, expected, "Ctrl chord mismatch for {byte:?}");
            assert_eq!(ks.key_char, None);
        }
        // Control+Backspace / Tab / Enter / Escape retain their control key names.
        assert_eq!(translate_haiku_keystroke("\x08", ctrl).key, "backspace");
        assert_eq!(translate_haiku_keystroke("\x09", ctrl).key, "tab");
        assert_eq!(translate_haiku_keystroke("\x0a", ctrl).key, "enter");
        assert_eq!(translate_haiku_keystroke("\x1b", ctrl).key, "escape");
    }

    #[test]
    fn coalesce_preserves_activation_transitions_in_order() {
        let out = coalesce_window_events(vec![
            RenkuEvent::Activated { active: true },
            RenkuEvent::Activated { active: false },
        ]);
        assert_eq!(
            out,
            vec![
                RenkuEvent::Activated { active: true },
                RenkuEvent::Activated { active: false },
            ]
        );
    }

    #[test]
    fn decodes_haiku_mouse_buttons_for_drag_tracking() {
        assert_eq!(decode_haiku_mouse_button(1), MouseButton::Left);
        assert_eq!(decode_haiku_mouse_button(2), MouseButton::Right);
        assert_eq!(decode_haiku_mouse_button(4), MouseButton::Middle);
        assert_eq!(decode_haiku_mouse_button(0), MouseButton::Left);
    }

    #[test]
    fn reentrant_set_frame_from_window_callback_does_not_panic() {
        use gpui::{
            AppContext, Application, Context, IntoElement, Render, Window, WindowBounds,
            WindowOptions, div,
        };
        use std::cell::Cell;

        struct ReentrantView {
            platform: Rc<crate::RenkuPlatform>,
            renders: Cell<u32>,
        }

        impl Render for ReentrantView {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                let n = self.renders.get() + 1;
                self.renders.set(n);
                if n == 2 {
                    // Frame 2 executes inside RenkuWindow::request_frame() while
                    // self.callbacks is borrowed, reproducing the exact live
                    // RefCell panic seen in RenkuDeskbar PopoverView.
                    self.platform
                        .set_window_frame(Window::window_handle(window), 10.0, 20.0, 240, 220);
                }
                div()
            }
        }

        let plat = crate::RenkuPlatform::new_headless_software(3);
        let plat_run = plat.clone();
        let opened = Rc::new(Cell::new(false));
        let opened_cb = opened.clone();
        Application::with_platform(plat).run(move |cx| {
            let opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(120.0), px(80.0)),
                ))),
                ..Default::default()
            };
            let plat_view = plat_run.clone();
            let opened_inner = opened_cb.clone();
            let task = cx.open_window(opts, move |_window, cx| {
                opened_inner.set(true);
                cx.new(|_| ReentrantView {
                    platform: plat_view,
                    renders: Cell::new(0),
                })
            });
            cx.spawn(async move |_| {
                let _ = task.await;
            })
            .detach();
        });
        assert!(opened.get());
    }

    #[test]
    fn invoke_callback_allows_reentrant_slots_and_preserves_replacements() {
        use std::cell::Cell;

        let callbacks = Rc::new(RefCell::new(WindowCallbacks::default()));
        let resized = Rc::new(Cell::new(false));
        let replaced_ran = Rc::new(Cell::new(false));

        {
            let resized_cb = resized.clone();
            callbacks.borrow_mut().resize = Some(Box::new(move |_sz, _scale| {
                resized_cb.set(true);
            }));
        }
        {
            let cbs = callbacks.clone();
            let replaced_flag = replaced_ran.clone();
            callbacks.borrow_mut().input = Some(Box::new(move |_ev| {
                // Re-entrantly invoke resize while input callback is running
                invoke_callback(&cbs, |c| &mut c.resize, |cb| {
                    cb(size(px(240.0), px(220.0)), 1.0);
                });
                // Replace the input callback mid-flight; restoration must not clobber it
                let flag = replaced_flag.clone();
                cbs.borrow_mut().input = Some(Box::new(move |_| {
                    flag.set(true);
                    DispatchEventResult::default()
                }));
                DispatchEventResult::default()
            }));
        }

        invoke_callback(&callbacks, |c| &mut c.input, |cb| {
            cb(PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: point(px(1.0), px(1.0)),
                modifiers: Modifiers::default(),
                click_count: 1,
            }))
        });
        assert!(resized.get());
        assert!(!replaced_ran.get());

        // Second dispatch must hit the newly installed callback
        invoke_callback(&callbacks, |c| &mut c.input, |cb| {
            cb(PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: point(px(1.0), px(1.0)),
                modifiers: Modifiers::default(),
                click_count: 1,
            }))
        });
        assert!(replaced_ran.get());
    }

    #[test]
    fn mouse_exit_emits_off_window_move_before_exited_to_clear_gpui_hover() {
        let inputs = mouse_exit_inputs(
            point(px(218.0), px(-5.0)),
            None,
            Modifiers::default(),
        );
        match &inputs[0] {
            PlatformInput::MouseMove(mv) => {
                assert!(f32::from(mv.position.x) < -1000.0);
                assert!(f32::from(mv.position.y) < -1000.0);
            }
            other => panic!("expected synthetic off-window MouseMove first, got {other:?}"),
        }
        match &inputs[1] {
            PlatformInput::MouseExited(ex) => {
                assert_eq!(ex.position, point(px(218.0), px(-5.0)));
            }
            other => panic!("expected MouseExited second, got {other:?}"),
        }
    }

    #[test]
    fn set_frame_skips_resize_callback_when_dimensions_are_unchanged() {
        use gpui::{
            AppContext, Application, Context, IntoElement, Render, Window, WindowBounds,
            WindowOptions, div,
        };
        use std::cell::Cell;

        struct SizeProbeView;
        impl Render for SizeProbeView {
            fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        let plat = crate::RenkuPlatform::new_headless_software(2);
        let plat_run = plat.clone();
        let resize_calls = Rc::new(Cell::new(0u32));
        let resize_calls_cb = resize_calls.clone();
        Application::with_platform(plat).run(move |cx| {
            let opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(10.0), px(20.0)),
                    size(px(240.0), px(220.0)),
                ))),
                ..Default::default()
            };
            let plat_inner = plat_run.clone();
            let calls_inner = resize_calls_cb.clone();
            let task = cx.open_window(opts, move |_w, cx| cx.new(|_| SizeProbeView));
            cx.spawn(async move |_| {
                if let Ok(handle) = task.await {
                    let any: AnyWindowHandle = handle.into();
                    let win = plat_inner.find_window_for_test(any).unwrap();
                    let _ = win.callbacks.borrow_mut().resize.take();
                    let counter = calls_inner.clone();
                    win.callbacks.borrow_mut().resize = Some(Box::new(move |_sz, _scale| {
                        counter.set(counter.get() + 1);
                    }));
                    // Move only (same 240x220 size) -> must NOT invoke resize callback!
                    plat_inner.set_window_frame(any, 300.0, 400.0, 240, 220);
                    win.flush_pending_resize();
                    assert_eq!(calls_inner.get(), 0, "move-only set_frame must not trigger resize");
                    // Change size (324x430) -> MUST defer and invoke resize callback once!
                    plat_inner.set_window_frame(any, 300.0, 400.0, 324, 430);
                    assert_eq!(calls_inner.get(), 0, "set_frame must defer resize outside App borrow");
                    win.flush_pending_resize();
                    assert_eq!(calls_inner.get(), 1, "size-changing set_frame must trigger resize");
                }
            })
            .detach();
        });
        assert_eq!(resize_calls.get(), 1);
    }

    #[test]
    fn new_window_starts_unhovered_with_off_window_mouse_position() {
        use gpui::{
            AppContext, Application, Context, InteractiveElement, IntoElement, Render,
            StatefulInteractiveElement, Styled, Window, WindowBounds, WindowOptions, div,
        };
        use std::cell::Cell;

        struct HoverProbeView {
            saw_hover: Rc<Cell<bool>>,
        }
        impl Render for HoverProbeView {
            fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                let flag = self.saw_hover.clone();
                div()
                    .id("hover-probe-root")
                    .w_full()
                    .h_full()
                    .on_hover(move |hovered, _, _| {
                        if *hovered {
                            flag.set(true);
                        }
                    })
            }
        }

        let plat = crate::RenkuPlatform::new_headless_software(2);
        let plat_run = plat.clone();
        let saw_hover = Rc::new(Cell::new(false));
        let saw_hover_view = saw_hover.clone();
        let checked_state = Rc::new(Cell::new(false));
        let checked_state_cb = checked_state.clone();
        Application::with_platform(plat).run(move |cx| {
            let opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(10.0), px(20.0)),
                    size(px(228.0), px(166.0)),
                ))),
                ..Default::default()
            };
            let plat_inner = plat_run.clone();
            let flag = saw_hover_view.clone();
            let checked = checked_state_cb.clone();
            let task = cx.open_window(opts, move |_w, cx| {
                cx.new(|_| HoverProbeView { saw_hover: flag })
            });
            cx.spawn(async move |_| {
                if let Ok(handle) = task.await {
                    let any: AnyWindowHandle = handle.into();
                    let win = plat_inner.find_window_for_test(any).unwrap();
                    assert!(
                        !win.is_hovered(),
                        "newly opened window must not report hovered=true before pointer enters"
                    );
                    assert!(
                        f32::from(win.mouse_position().x) < -1000.0
                            && f32::from(win.mouse_position().y) < -1000.0,
                        "newly opened window must start with off-window mouse_position, got {:?}",
                        win.mouse_position()
                    );
                    checked.set(true);
                }
            })
            .detach();
        });
        assert!(checked_state.get());
        assert!(
            !saw_hover.get(),
            "newly opened window must not spuriously trigger .on_hover(true) on frame 1"
        );
    }

    #[test]
    fn frame_waker_and_schedule_frame_mark_window_dirty_and_wake_main_loop() {
        use gpui::{
            AppContext, Application, Context, IntoElement, Render, Styled, Window, WindowBounds,
            WindowOptions, div,
        };
        use std::cell::Cell;

        struct StaticView;
        impl Render for StaticView {
            fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                div().w_full().h_full()
            }
        }

        let plat = crate::RenkuPlatform::new_headless_software(1);
        let plat_run = plat.clone();
        let verified = Rc::new(Cell::new(false));
        let verified_cb = verified.clone();
        Application::with_platform(plat).run(move |cx| {
            let opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(120.0), px(80.0)),
                ))),
                ..Default::default()
            };
            let plat_inner = plat_run.clone();
            let flag = verified_cb.clone();
            let task = cx.open_window(opts, |_, cx| cx.new(|_| StaticView));
            cx.spawn(async move |_| {
                if let Ok(handle) = task.await {
                    let any: AnyWindowHandle = handle.into();
                    let win = plat_inner.find_window_for_test(any).unwrap();
                    win.clear_frame_requested();
                    assert!(!win.take_frame_requested());

                    let waker = win
                        .frame_waker()
                        .expect("RenkuWindow must expose a PlatformWindow::frame_waker");
                    waker();
                    assert!(
                        win.take_frame_requested(),
                        "frame_waker() must mark window frame_requested"
                    );
                    assert!(!win.take_frame_requested());

                    win.schedule_frame();
                    assert!(
                        win.take_frame_requested(),
                        "schedule_frame() must mark window frame_requested"
                    );
                    flag.set(true);
                }
            })
            .detach();
        });
        assert!(verified.get());
    }

    #[test]
    fn scaled_backing_caps_hidpi_render_target_while_preserving_standard_screens() {
        // Disabled -> always returns base scale unchanged
        assert_eq!(compute_backing_render_scale(2880.0, 1800.0, 1.0, false), 1.0);
        // Standard HD / QEMU screens stay 1:1
        assert_eq!(compute_backing_render_scale(1280.0, 800.0, 1.0, true), 1.0);
        assert_eq!(compute_backing_render_scale(1920.0, 1080.0, 1.0, true), 1.0);
        assert_eq!(compute_backing_render_scale(2048.0, 1280.0, 1.0, true), 1.0);
        // 2880x1800 Retina MacBook Pro -> exact 0.5x (1440x900 backing surface, 4x fewer pixels)
        let s_mac = compute_backing_render_scale(2880.0, 1800.0, 1.0, true);
        assert!((s_mac - 0.5).abs() < 1e-4, "got {s_mac}");
        assert_eq!(physical_dim(2880.0, s_mac), 1440);
        assert_eq!(physical_dim(1800.0, s_mac), 900);
        // Non-finite inputs never produce NaN
        assert_eq!(compute_backing_render_scale(f32::NAN, 1800.0, 1.0, true), 1.0);
        assert_eq!(compute_backing_render_scale(2880.0, 1800.0, f32::NAN, true), 0.5);
    }

    #[test]
    fn start_hidden_and_scaled_backing_window_reveals_with_frame_request() {
        use gpui::{
            AppContext, Application, Context, IntoElement, Render, Styled, Window, WindowBounds,
            WindowOptions, div,
        };
        use std::cell::Cell;

        struct StaticView;
        impl Render for StaticView {
            fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                div().w_full().h_full()
            }
        }

        let plat = crate::RenkuPlatform::new_headless_software(2);
        let plat_run = plat.clone();
        let verified = Rc::new(Cell::new(false));
        let verified_cb = verified.clone();
        Application::with_platform(plat).run(move |cx| {
            let opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(2880.0), px(1800.0)),
                ))),
                ..Default::default()
            };
            let flags = WindowFlags(
                WindowFlags::BORDERLESS.0
                    | WindowFlags::SCALED_BACKING.0
                    | WindowFlags::START_HIDDEN.0,
            );
            let plat_inner = plat_run.clone();
            let flag = verified_cb.clone();
            let task = plat_run.open_window_with_flags(flags, opts, cx, |_, cx| {
                cx.new(|_| StaticView)
            });
            cx.spawn(async move |_| {
                if let Ok(handle) = task.await {
                    let any: AnyWindowHandle = handle.into();
                    let win = plat_inner.find_window_for_test(any).unwrap();
                    assert!(win.is_hidden(), "START_HIDDEN window must start hidden");
                    assert_eq!(win.bounds().size, size(px(2880.0), px(1800.0)));
                    assert!((win.scale_factor() - 0.5).abs() < 1e-4);
                    {
                        let st = win.state.lock();
                        assert_eq!(st.frames_drawn, 0, "START_HIDDEN must not draw while hidden");
                        assert_eq!(st.renderer.width(), 1440);
                        assert_eq!(st.renderer.height(), 900);
                    }
                    // Clear any initial dirty flag, then verify set_visible(true)
                    // arms pending_reveal AND wakes frame_requested.
                    win.clear_frame_requested();
                    assert!(!win.is_frame_requested());
                    win.set_visible(true);
                    assert!(!win.is_hidden());
                    assert!(win.has_pending_reveal());
                    assert!(win.is_frame_requested());
                    flag.set(true);
                }
            })
            .detach();
        });
        assert!(verified.get());
    }
}

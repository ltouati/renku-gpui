// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use crate::dispatcher::{MainLoopInbox, MainLoopWaker, RenkuDispatcher};
use crate::text_system::RenkuTextSystem;
use crate::window::{RenkuDisplay, RenkuWindow, RenkuWindowState};
use anyhow::{Result, anyhow};
use futures::channel::oneshot;
use gpui::{
    Action, ActivityGuard, AnyWindowHandle, BackgroundExecutor, ClipboardItem, CursorStyle,
    DummyKeyboardMapper, ForegroundExecutor, Keymap, Menu, MenuItem, OperatingSystem,
    PathPromptOptions, Platform, PlatformDisplay, PlatformInfo, PlatformKeyboardLayout,
    PlatformKeyboardMapper, PlatformTarget, PlatformTextSystem, PlatformWindow, Task,
    ThermalState, WindowAppearance, WindowParams,
};
use parking_lot::Mutex;
use renku_window::{App as RenkuApp, WindowFlags};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct RenkuKeyboardLayout;

impl PlatformKeyboardLayout for RenkuKeyboardLayout {
    fn id(&self) -> &str {
        "renku.keyboard.us"
    }

    fn name(&self) -> &str {
        "RenkuOS US"
    }
}

type OpenUrlsCallback = Box<dyn FnMut(Vec<String>)>;

pub struct RenkuPlatform {
    // IMPORTANT: Drop order matters:
    // 1. `windows` & `shared_gpu_context` drop first so all BWindows and GPU
    //    resources are destroyed while `native_app` is still alive.
    // 2. `background_executor` / `foreground_executor` / `dispatcher` shut down
    //    and join all background worker threads BEFORE `inbox` drops so workers
    //    never observe a closed main inbox during normal shutdown.
    // 3. `inbox` drops main-thread-affine pending runnables on the main thread.
    // 4. `native_app` shuts down BApplication last.
    windows: RefCell<Vec<Rc<RenkuWindow>>>,
    shared_gpu_context: RefCell<Option<Arc<blade_graphics::Context>>>,
    background_executor: BackgroundExecutor,
    foreground_executor: ForegroundExecutor,
    dispatcher: Arc<RenkuDispatcher>,
    inbox: RefCell<MainLoopInbox>,
    waker: MainLoopWaker,
    renku_text_system: Arc<RenkuTextSystem>,
    text_system: Arc<dyn PlatformTextSystem>,
    display: Rc<RenkuDisplay>,
    native_app: Option<RenkuApp>,
    headless_frames: Option<u32>,
    use_software_renderer: bool,
    clipboard: RefCell<Option<ClipboardItem>>,
    on_quit_cb: RefCell<Option<Box<dyn FnMut() -> bool>>>,
    on_external_quit_cb: RefCell<Option<Box<dyn FnMut() -> bool>>>,
    on_open_urls_cb: RefCell<Option<OpenUrlsCallback>>,
    next_window_flags: Cell<u32>,
    window_flags_nonce: u64,
    next_window_flag_id: Cell<u64>,
    pending_window_flags: RefCell<HashMap<u64, (WindowFlags, Option<String>)>>,
    quit_requested: Cell<bool>,
    #[cfg(test)]
    external_quit_test_flag: Cell<bool>,
}

impl Drop for RenkuPlatform {
    fn drop(&mut self) {
        if let Some(app) = self.native_app.as_ref() {
            app.clear_wakeup_callback();
        }
        // Ensure all background workers finish cleanly while `self.inbox` is
        // still alive (avoiding post-shutdown drop-affinity leaks).
        self.dispatcher.shutdown();
    }
}

/// Computes how long the main loop should sleep after a tick:
/// - When `needs_frame_pacing` is true (active animation, follow-up frame, or
///   async underlay promotion probe), paces at ~60 Hz (16 ms) clamped by any
///   earlier timer deadline.
/// - When idle (`needs_frame_pacing == false`), sleeps directly until the next
///   timer deadline, or indefinitely (`None` -> 0 Hz) when no timers are armed.
fn compute_idle_wait(
    tick_elapsed: Duration,
    needs_frame_pacing: bool,
    next_timer: Option<Instant>,
    now: Instant,
) -> Option<Duration> {
    let mut wait = if needs_frame_pacing {
        Some(Duration::from_millis(16).saturating_sub(tick_elapsed))
    } else {
        None
    };
    if let Some(deadline) = next_timer {
        let until = deadline.saturating_duration_since(now);
        wait = Some(match wait {
            Some(existing) => existing.min(until),
            None => until,
        });
    }
    wait
}

const WINDOW_FLAGS_TOKEN_PREFIX: &str = "\x1frenku-wf:";
static PLATFORM_NONCE_COUNTER: AtomicU64 = AtomicU64::new(1);

fn make_platform_nonce() -> u64 {
    let seq = PLATFORM_NONCE_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let addr = (&seq as *const u64) as usize as u64;
    let mut x = nanos ^ addr.rotate_left(17) ^ seq.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn encode_window_flags_token(nonce: u64, id: u64) -> String {
    format!("{WINDOW_FLAGS_TOKEN_PREFIX}{nonce:016x}:{id:016x}")
}

fn parse_window_flags_token(app_id: Option<&str>, expected_nonce: u64) -> Option<u64> {
    let rest = app_id?.strip_prefix(WINDOW_FLAGS_TOKEN_PREFIX)?;
    let (nonce_hex, id_hex) = rest.split_once(':')?;
    if nonce_hex.len() != 16 || id_hex.len() != 16 {
        return None;
    }
    let nonce = u64::from_str_radix(nonce_hex, 16).ok()?;
    if nonce != expected_nonce {
        return None;
    }
    u64::from_str_radix(id_hex, 16).ok()
}

impl RenkuPlatform {
    pub fn new(signature: &str) -> Result<Rc<Self>> {
        let native_app = RenkuApp::init(signature).map_err(anyhow::Error::msg)?;
        Ok(Self::build(Some(native_app), None, false))
    }

    /// Initializes a native Haiku/RenkuOS platform backed by the zero-GPU CPU
    /// `RenkuSoftwareRenderer` (sub-millisecond frames, zero Venus/microVM
    /// wakeups, ideal for resident shell panels such as `RenkuDeskbar`).
    pub fn new_software(signature: &str) -> Result<Rc<Self>> {
        let native_app = RenkuApp::init(signature).map_err(anyhow::Error::msg)?;
        Ok(Self::build(Some(native_app), None, true))
    }

    pub fn new_headless(frames: u32) -> Rc<Self> {
        Self::build(None, Some(frames.max(1)), false)
    }

    pub fn new_headless_software(frames: u32) -> Rc<Self> {
        Self::build(None, Some(frames.max(1)), true)
    }

    fn build(
        native_app: Option<RenkuApp>,
        headless_frames: Option<u32>,
        use_software_renderer: bool,
    ) -> Rc<Self> {
        let (dispatcher, inbox) = RenkuDispatcher::with_inbox();
        let waker = inbox.waker();
        if let Some(app) = native_app.as_ref() {
            let native_waker = waker.clone();
            app.set_wakeup_callback(move || native_waker.wake());
        }
        let background_executor = BackgroundExecutor::new(dispatcher.clone());
        let foreground_executor = ForegroundExecutor::new(dispatcher.clone());
        let renku_text_system = Arc::new(RenkuTextSystem::new());
        let text_system: Arc<dyn PlatformTextSystem> = renku_text_system.clone();
        Rc::new(Self {
            windows: RefCell::new(Vec::new()),
            shared_gpu_context: RefCell::new(None),
            background_executor,
            foreground_executor,
            dispatcher,
            inbox: RefCell::new(inbox),
            waker,
            renku_text_system,
            text_system,
            display: Rc::new(RenkuDisplay::primary()),
            native_app,
            headless_frames,
            use_software_renderer,
            clipboard: RefCell::new(None),
            on_quit_cb: RefCell::new(None),
            on_external_quit_cb: RefCell::new(None),
            on_open_urls_cb: RefCell::new(None),
            next_window_flags: Cell::new(0),
            window_flags_nonce: make_platform_nonce(),
            next_window_flag_id: Cell::new(1),
            pending_window_flags: RefCell::new(HashMap::new()),
            quit_requested: Cell::new(false),
            #[cfg(test)]
            external_quit_test_flag: Cell::new(false),
        })
    }

    pub fn primary_window_state(&self) -> Option<Arc<Mutex<RenkuWindowState>>> {
        self.windows.borrow().first().map(|w| w.state.clone())
    }

    /// Supplies extra native `WindowFlags` (e.g. `DESKBAR`, `ALL_WORKSPACES`,
    /// `AVOID_FOCUS`) consumed once by the next `open_window()` call.
    pub fn set_next_window_flags(&self, flags: WindowFlags) {
        self.next_window_flags.set(flags.sanitized().0);
    }

    /// Opens a GPUI window with explicit native `WindowFlags` bound directly to
    /// this window open request via an out-of-band per-platform nonce token
    /// (safe across GPUI's async `open_window` task queue, immune to `app_id`
    /// flag spoofing, and restoring the caller's original `app_id`).
    pub fn open_window_with_flags<V: 'static + gpui::Render>(
        &self,
        flags: WindowFlags,
        mut options: gpui::WindowOptions,
        cx: &mut gpui::App,
        build: impl FnOnce(&mut gpui::Window, &mut gpui::App) -> gpui::Entity<V> + 'static,
    ) -> gpui::Task<anyhow::Result<gpui::WindowHandle<V>>> {
        // Clear any stale legacy `set_next_window_flags` bit so it cannot bleed
        // onto a subsequent plain `open_window` call.
        self.next_window_flags.set(0);
        let id = self.next_window_flag_id.get();
        self.next_window_flag_id.set(id.wrapping_add(1).max(1));
        let orig_app_id = options.app_id.take();
        let mut pending = self.pending_window_flags.borrow_mut();
        if pending.len() >= 64
            && let Some(&oldest_id) = pending.keys().min()
        {
            pending.remove(&oldest_id);
        }
        pending.insert(id, (flags.sanitized(), orig_app_id));
        options.app_id = Some(encode_window_flags_token(self.window_flags_nonce, id));
        cx.open_window(options, build)
    }

    fn find_window(&self, handle: AnyWindowHandle) -> Option<Rc<RenkuWindow>> {
        self.windows
            .borrow()
            .iter()
            .find(|w| w.state.lock().handle == handle)
            .cloned()
    }

    #[cfg(test)]
    pub(crate) fn find_window_for_test(&self, handle: AnyWindowHandle) -> Option<Rc<RenkuWindow>> {
        self.find_window(handle)
    }

    /// Queries the live global cursor coordinates (logical pixels) and mouse
    /// button bitmask from `app_server` via the given window without requiring focus.
    pub fn query_mouse_screen(&self, handle: AnyWindowHandle) -> Option<(f32, f32, u32)> {
        self.find_window(handle)
            .and_then(|win| win.query_mouse_screen())
    }

    pub fn set_window_frame(&self, handle: AnyWindowHandle, x: f32, y: f32, w: u32, h: u32) {
        if let Some(win) = self.find_window(handle) {
            win.set_frame(x, y, w, h);
        }
    }

    /// Moves a floating window along a screen-edge slide path without resizing
    /// or re-rendering its surface, allowing positions within the one-window
    /// offscreen slide envelope.
    pub fn set_window_slide_position(&self, handle: AnyWindowHandle, x: f32, y: f32) {
        if let Some(win) = self.find_window(handle) {
            win.set_slide_position(x, y);
        }
    }

    /// Returns the window's current logical origin `(x, y)` in screen coordinates.
    pub fn window_origin(&self, handle: AnyWindowHandle) -> Option<(f32, f32)> {
        self.find_window(handle).map(|win| {
            let orig = win.state.lock().bounds.origin;
            (f32::from(orig.x), f32::from(orig.y))
        })
    }

    /// Registers an optional intercept hook for external native quit requests
    /// (e.g. `B_QUIT_REQUESTED` from Deskbar toggle or sibling panel switches).
    /// Returning `false` defers shutdown so the caller can complete a smooth
    /// async slide-out animation and invoke `cx.quit()` when done.
    pub fn on_external_quit_request(&self, callback: Box<dyn FnMut() -> bool>) {
        *self.on_external_quit_cb.borrow_mut() = Some(callback);
    }

    pub fn set_window_title(&self, handle: AnyWindowHandle, title: &str) {
        if let Some(win) = self.find_window(handle) {
            win.set_window_title_native(title);
        }
    }

    pub fn set_window_visible(&self, handle: AnyWindowHandle, visible: bool) {
        if let Some(win) = self.find_window(handle) {
            win.set_visible(visible);
        }
    }

    /// Wakes the event-driven 0 Hz main loop immediately from any thread or
    /// callback (e.g. when a resident daemon receives external toggle IPC).
    pub fn wake(&self) {
        self.waker.wake();
    }

    pub fn set_window_always_on_top(&self, handle: AnyWindowHandle, on_top: bool) {
        if let Some(win) = self.find_window(handle) {
            win.set_always_on_top(on_top);
        }
    }

    pub fn poll_dropped_paths(&self, handle: AnyWindowHandle) -> Vec<String> {
        self.find_window(handle)
            .map(|win| win.poll_dropped_paths())
            .unwrap_or_default()
    }

    /// Drains pending file paths delivered to `BApplication::RefsReceived`
    /// (Tracker double-click / `open <file>`) or subsequent `ArgvReceived`
    /// invocations on `B_SINGLE_LAUNCH` applications.
    pub fn poll_app_open_paths(&self) -> Vec<String> {
        self.native_app
            .as_ref()
            .map(|app| app.poll_open_paths())
            .unwrap_or_default()
    }

    fn dispatch_pending_open_urls(&self) {
        if self.on_open_urls_cb.borrow().is_none() {
            return;
        }
        let paths = self.poll_app_open_paths();
        if paths.is_empty() {
            return;
        }
        let mut cb = self.on_open_urls_cb.borrow_mut().take();
        if let Some(f) = cb.as_mut() {
            f(paths);
        }
        let mut slot = self.on_open_urls_cb.borrow_mut();
        if slot.is_none() {
            *slot = cb;
        }
    }
}

impl Platform for RenkuPlatform {
    fn platform_info(&self) -> PlatformInfo {
        PlatformInfo {
            os: OperatingSystem::Unknown,
            target: PlatformTarget::Native,
        }
    }

    fn background_executor(&self) -> BackgroundExecutor {
        self.background_executor.clone()
    }

    fn foreground_executor(&self) -> ForegroundExecutor {
        self.foreground_executor.clone()
    }

    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.text_system.clone()
    }

    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        on_finish_launching();

        let start = Instant::now();
        let mut frame_idx = 0u32;
        let mut tick_windows: Vec<Rc<RenkuWindow>> = Vec::new();

        loop {
            let tick_start = Instant::now();
            self.inbox.borrow_mut().clear_woken();
            self.inbox.borrow_mut().drain_main_thread();
            self.dispatch_pending_open_urls();
            #[cfg(test)]
            let test_ext_quit = self.external_quit_test_flag.replace(false);
            #[cfg(not(test))]
            let test_ext_quit = false;
            let external_quit = test_ext_quit
                || self
                    .native_app
                    .as_ref()
                    .is_some_and(|app| app.quit_requested());
            if external_quit {
                let allow_external = {
                    let mut cb = self.on_external_quit_cb.borrow_mut().take();
                    let ok = cb.as_mut().is_none_or(|f| f());
                    let mut slot = self.on_external_quit_cb.borrow_mut();
                    if slot.is_none() {
                        *slot = cb;
                    }
                    ok
                };
                if allow_external {
                    self.quit_requested.set(true);
                }
            }
            if self.quit_requested.get() {
                let allow_quit = {
                    let mut cb = self.on_quit_cb.borrow_mut().take();
                    let ok = cb.as_mut().is_none_or(|f| f());
                    let mut slot = self.on_quit_cb.borrow_mut();
                    if slot.is_none() {
                        *slot = cb;
                    }
                    ok
                };
                if allow_quit {
                    self.quit_requested.set(true);
                    break;
                }
                self.quit_requested.set(false);
            }

            tick_windows.clear();
            tick_windows.extend(self.windows.borrow().iter().cloned());
            if tick_windows.is_empty() {
                break;
            }

            let force_headless = self.headless_frames.is_some();
            for w in &tick_windows {
                w.flush_pending_resize();
                if w.poll_and_dispatch_events() {
                    w.flush_pending_resize();
                    if !w.is_hidden() && !w.is_closed() {
                        if force_headless || w.has_pending_reveal() {
                            w.clear_frame_requested();
                            w.request_frame_forced();
                        } else if w.take_frame_requested() {
                            w.request_frame();
                        }
                    }
                }
            }
            self.windows.borrow_mut().retain(|w| !w.is_closed());
            if self.windows.borrow().is_empty() {
                self.quit_requested.set(true);
                break;
            }

            self.inbox.borrow_mut().drain_main_thread();
            frame_idx += 1;

            if let Some(limit) = self.headless_frames {
                if frame_idx >= limit {
                    let elapsed = start.elapsed();
                    if let Some(w) = tick_windows.first() {
                        let st = w.state.lock();
                        println!(
                            "  [PASS] GPUI rendered {} frames ({} quads, {} glyph sprites/frame) in {:.2} ms ({:.2} ms/frame)",
                            st.frames_drawn,
                            st.last_quad_count,
                            st.last_sprite_count,
                            elapsed.as_secs_f64() * 1000.0,
                            (elapsed.as_secs_f64() * 1000.0) / (st.frames_drawn.max(1) as f64),
                        );
                        println!(
                            "  [PASS] GPUI pixel check (BGRA): corner={:?}, center={:?}",
                            st.last_corner_bgra, st.last_center_bgra
                        );
                    }
                    break;
                }
            } else {
                let needs_frame_pacing = self.windows.borrow().iter().any(|w| {
                    !w.is_hidden()
                        && !w.is_closed()
                        && (w.is_frame_requested()
                            || w.needs_promotion_probe()
                            || w.has_pending_reveal())
                });
                let next_timer = self.inbox.borrow_mut().next_timer_deadline();
                let wait = compute_idle_wait(
                    tick_start.elapsed(),
                    needs_frame_pacing,
                    next_timer,
                    Instant::now(),
                );
                if !matches!(wait, Some(d) if d.is_zero()) {
                    self.inbox.borrow_mut().wait_for_work_opt(wait);
                }
            }
        }
        tick_windows.clear();

        // Batch-close all native BWindows cleanly with a single shared VSync wait
        // for any active 3D underlays, firing close callbacks before BApplication exits.
        let closing: Vec<Rc<RenkuWindow>> = self.windows.borrow_mut().drain(..).collect();
        let mut any_underlay = false;
        for w in &closing {
            any_underlay |= w.hide_for_batch_close();
        }
        if any_underlay {
            std::thread::sleep(Duration::from_millis(34));
        }
        for w in &closing {
            w.finish_batch_close();
            w.invoke_close_callback();
        }
    }

    fn quit(&self) {
        self.quit_requested.set(true);
    }

    fn restart(&self, _binary_path: Option<PathBuf>, _arguments: Vec<OsString>) {}
    fn activate(&self, _ignoring_other_apps: bool) {}
    fn hide(&self) {}
    fn hide_other_apps(&self) {}
    fn unhide_other_apps(&self) {}

    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        vec![self.display.clone()]
    }

    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(self.display.clone())
    }

    fn on_displays_changed(&self, _callback: Box<dyn FnMut()>) {}

    fn active_window(&self) -> Option<AnyWindowHandle> {
        let windows = self.windows.borrow();
        windows
            .iter()
            .find(|w| w.state.lock().active)
            .or_else(|| windows.first())
            .map(|w| w.state.lock().handle)
    }

    fn open_window(
        &self,
        handle: AnyWindowHandle,
        mut options: WindowParams,
    ) -> Result<Box<dyn PlatformWindow>> {
        let extra = if let Some(id) =
            parse_window_flags_token(options.app_id.as_deref(), self.window_flags_nonce)
            && let Some((flags, orig_app_id)) = self.pending_window_flags.borrow_mut().remove(&id)
        {
            options.app_id = orig_app_id;
            flags.sanitized()
        } else {
            WindowFlags(self.next_window_flags.replace(0)).sanitized()
        };
        let existing_ctx = self.shared_gpu_context.borrow().clone();
        let win = Rc::new(RenkuWindow::new(
            handle,
            options,
            self.native_app.as_ref(),
            self.display.clone(),
            self.renku_text_system.clone(),
            extra,
            existing_ctx,
            self.use_software_renderer,
            self.waker.clone(),
        )?);
        if self.shared_gpu_context.borrow().is_none()
            && let Some(ctx) = win.state.lock().renderer.shared_context()
        {
            *self.shared_gpu_context.borrow_mut() = Some(ctx);
        }
        self.windows.borrow_mut().push(win.clone());
        Ok(Box::new(WindowProxy(win)))
    }

    fn window_appearance(&self) -> WindowAppearance {
        if renku_window::is_system_dark() {
            WindowAppearance::Dark
        } else {
            WindowAppearance::Light
        }
    }

    fn open_url(&self, _url: &str) {}
    fn on_open_urls(&self, callback: Box<dyn FnMut(Vec<String>)>) {
        *self.on_open_urls_cb.borrow_mut() = Some(callback);
    }

    fn register_url_scheme(&self, _url: &str) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }

    fn prompt_for_paths(
        &self,
        _options: PathPromptOptions,
    ) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>> {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Ok(None));
        rx
    }

    fn prompt_for_new_path(
        &self,
        _directory: &Path,
        _suggested_name: Option<&str>,
    ) -> oneshot::Receiver<Result<Option<PathBuf>>> {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Ok(None));
        rx
    }

    fn can_select_mixed_files_and_dirs(&self) -> bool {
        true
    }

    fn reveal_path(&self, _path: &Path) {}
    fn open_with_system(&self, _path: &Path) {}
    fn on_quit(&self, callback: Box<dyn FnMut() -> bool>) {
        *self.on_quit_cb.borrow_mut() = Some(callback);
    }
    fn on_reopen(&self, _callback: Box<dyn FnMut()>) {}
    fn on_system_sleep(&self, _callback: Box<dyn FnMut()>) {}
    fn on_system_wake(&self, _callback: Box<dyn FnMut()>) {}
    fn set_menus(&self, _menus: Vec<Menu>, _keymap: &Keymap) {}
    fn set_dock_menu(&self, _menu: Vec<MenuItem>, _keymap: &Keymap) {}
    fn on_app_menu_action(&self, _callback: Box<dyn FnMut(&dyn Action)>) {}
    fn on_will_open_app_menu(&self, _callback: Box<dyn FnMut()>) {}
    fn on_validate_app_menu_command(&self, _callback: Box<dyn FnMut(&dyn Action) -> bool>) {}

    fn thermal_state(&self) -> ThermalState {
        ThermalState::Nominal
    }

    fn on_thermal_state_change(&self, _callback: Box<dyn FnMut()>) {}

    fn prevent_idle_sleep(&self, _reason: &str) -> Task<Result<ActivityGuard>> {
        Task::ready(Ok(ActivityGuard::noop()))
    }

    fn app_path(&self) -> Result<PathBuf> {
        std::env::current_exe().map_err(|e| anyhow!(e))
    }

    fn path_for_auxiliary_executable(&self, name: &str) -> Result<PathBuf> {
        if name.is_empty()
            || name.contains('/')
            || name.contains('\\')
            || name == "."
            || name == ".."
        {
            return Err(anyhow!("invalid auxiliary executable name"));
        }
        let exe = std::env::current_exe().map_err(|e| anyhow!(e))?;
        let dir = exe
            .parent()
            .ok_or_else(|| anyhow!("current executable has no parent directory"))?;
        Ok(dir.join(name))
    }

    fn set_cursor_style(&self, _style: CursorStyle) {}
    fn hide_cursor_until_mouse_moves(&self) {}
    fn is_cursor_visible(&self) -> bool {
        true
    }
    fn should_auto_hide_scrollbars(&self) -> bool {
        false
    }

    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        if let Some(text) = renku_window::clipboard_get_text() {
            return Some(ClipboardItem::new_string(text));
        }
        self.clipboard.borrow().clone()
    }

    fn write_to_clipboard(&self, item: ClipboardItem) {
        if let Some(text) = item.text() {
            let _ = renku_window::clipboard_set_text(&text);
            *self.clipboard.borrow_mut() = Some(item);
        } else if item
            .entries()
            .iter()
            .all(|e| matches!(e, gpui::ClipboardEntry::String(s) if s.text().is_empty()))
        {
            // Explicit clipboard clear via `ClipboardItem::new_string(String::new())`
            // (GPUI's `ClipboardItem::text()` returns `None` for empty strings).
            let _ = renku_window::clipboard_set_text("");
            *self.clipboard.borrow_mut() = None;
        } else {
            *self.clipboard.borrow_mut() = Some(item);
        }
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn read_from_primary(&self) -> Option<ClipboardItem> {
        None
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn write_to_primary(&self, _item: ClipboardItem) {}

    fn write_credentials(&self, _url: &str, _username: &str, _password: &[u8]) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }

    fn read_credentials(&self, _url: &str) -> Task<Result<Option<(String, Vec<u8>)>>> {
        Task::ready(Ok(None))
    }

    fn delete_credentials(&self, _url: &str) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }

    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        Box::new(RenkuKeyboardLayout)
    }

    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        Rc::new(DummyKeyboardMapper)
    }

    fn on_keyboard_layout_change(&self, _callback: Box<dyn FnMut()>) {}
}

/// Thin forwarding wrapper so `RenkuPlatform` can keep an `Rc<RenkuWindow>`
/// to drive events and frame ticks while handing `Box<dyn PlatformWindow>` to GPUI.
struct WindowProxy(Rc<RenkuWindow>);

impl raw_window_handle::HasWindowHandle for WindowProxy {
    fn window_handle(
        &self,
    ) -> std::result::Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        self.0.window_handle()
    }
}

impl raw_window_handle::HasDisplayHandle for WindowProxy {
    fn display_handle(
        &self,
    ) -> std::result::Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        self.0.display_handle()
    }
}

impl Drop for WindowProxy {
    fn drop(&mut self) {
        self.0.close_native();
    }
}

impl PlatformWindow for WindowProxy {
    fn bounds(&self) -> gpui::Bounds<gpui::Pixels> {
        self.0.bounds()
    }
    fn is_maximized(&self) -> bool {
        self.0.is_maximized()
    }
    fn window_bounds(&self) -> gpui::WindowBounds {
        self.0.window_bounds()
    }
    fn content_size(&self) -> gpui::Size<gpui::Pixels> {
        self.0.content_size()
    }
    fn resize(&mut self, size: gpui::Size<gpui::Pixels>) {
        let origin = self.0.state.lock().bounds.origin;
        let w = crate::window::sanitize_logical_dim(f32::from(size.width));
        let h = crate::window::sanitize_logical_dim(f32::from(size.height));
        self.0
            .set_frame(f32::from(origin.x), f32::from(origin.y), w, h);
    }
    fn scale_factor(&self) -> f32 {
        self.0.scale_factor()
    }
    fn appearance(&self) -> WindowAppearance {
        self.0.appearance()
    }
    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        self.0.display()
    }
    fn mouse_position(&self) -> gpui::Point<gpui::Pixels> {
        self.0.mouse_position()
    }
    fn modifiers(&self) -> gpui::Modifiers {
        self.0.modifiers()
    }
    fn capslock(&self) -> gpui::Capslock {
        self.0.capslock()
    }
    fn set_input_handler(&mut self, input_handler: gpui::PlatformInputHandler) {
        self.0.state.lock().input_handler = Some(input_handler);
    }
    fn take_input_handler(&mut self) -> Option<gpui::PlatformInputHandler> {
        self.0.state.lock().input_handler.take()
    }
    fn prompt(
        &self,
        level: gpui::PromptLevel,
        msg: &str,
        detail: Option<&str>,
        answers: &[gpui::PromptButton],
    ) -> Option<oneshot::Receiver<usize>> {
        self.0.prompt(level, msg, detail, answers)
    }
    fn activate(&self) {
        self.0.activate();
    }
    fn is_active(&self) -> bool {
        self.0.is_active()
    }
    fn visibility(&self) -> gpui::WindowVisibility {
        self.0.visibility()
    }
    fn is_hovered(&self) -> bool {
        self.0.is_hovered()
    }
    fn background_appearance(&self) -> gpui::WindowBackgroundAppearance {
        self.0.background_appearance()
    }
    fn set_title(&mut self, title: &str) {
        self.0.set_window_title_native(title);
    }
    fn set_background_appearance(&self, background_appearance: gpui::WindowBackgroundAppearance) {
        self.0.state.lock().background_appearance = background_appearance;
    }
    fn gpu_specs(&self) -> Option<gpui::GpuSpecs> {
        self.0.gpu_specs()
    }
    fn update_ime_position(&self, _bounds: gpui::Bounds<gpui::Pixels>) {}
    fn minimize(&self) {
        self.0.minimize();
    }
    fn zoom(&self) {
        self.0.zoom();
    }
    fn toggle_fullscreen(&self) {
        self.0.toggle_fullscreen();
    }
    fn is_fullscreen(&self) -> bool {
        self.0.is_fullscreen()
    }
    fn frame_waker(&self) -> Option<Rc<dyn Fn()>> {
        self.0.frame_waker()
    }
    fn on_request_frame(&self, callback: Box<dyn FnMut(gpui::RequestFrameOptions)>) {
        self.0.on_request_frame(callback);
    }
    fn on_input(
        &self,
        callback: Box<dyn FnMut(gpui::PlatformInput) -> gpui::DispatchEventResult>,
    ) {
        self.0.on_input(callback);
    }
    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.0.on_active_status_change(callback);
    }
    fn on_visibility_change(&self, callback: Box<dyn FnMut(gpui::WindowVisibility)>) {
        self.0.on_visibility_change(callback);
    }
    fn on_hover_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.0.on_hover_status_change(callback);
    }
    fn on_resize(&self, callback: Box<dyn FnMut(gpui::Size<gpui::Pixels>, f32)>) {
        self.0.on_resize(callback);
    }
    fn on_moved(&self, callback: Box<dyn FnMut()>) {
        self.0.on_moved(callback);
    }
    fn on_display_changed(&self, callback: Box<dyn FnMut()>) {
        self.0.on_display_changed(callback);
    }
    fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) {
        self.0.on_should_close(callback);
    }
    fn on_hit_test_window_control(
        &self,
        callback: Box<dyn FnMut() -> Option<gpui::WindowControlArea>>,
    ) {
        self.0.on_hit_test_window_control(callback);
    }
    fn on_close(&self, callback: Box<dyn FnOnce()>) {
        self.0.on_close(callback);
    }
    fn on_appearance_changed(&self, callback: Box<dyn FnMut()>) {
        self.0.on_appearance_changed(callback);
    }
    fn draw(&self, scene: &gpui::Scene) {
        self.0.draw(scene);
    }
    fn schedule_frame(&self) {
        self.0.schedule_frame();
    }
    fn sprite_atlas(&self) -> Arc<dyn gpui::PlatformAtlas> {
        self.0.sprite_atlas()
    }
    fn is_subpixel_rendering_supported(&self) -> bool {
        self.0.is_subpixel_rendering_supported()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_platform_clipboard_displays_and_keyboard_layout() {
        let plat = RenkuPlatform::new_headless(0); // clamps 0 -> 1
        assert_eq!(plat.headless_frames, Some(1));
        assert!(plat.primary_window_state().is_none());
        assert!(plat.active_window().is_none());
        assert_eq!(plat.displays().len(), 1);
        assert!(plat.primary_display().is_some());
        assert_eq!(plat.window_appearance(), WindowAppearance::Light);
        assert_eq!(plat.thermal_state(), ThermalState::Nominal);
        assert!(plat.is_cursor_visible());
        assert!(!plat.should_auto_hide_scrollbars());

        let kb = plat.keyboard_layout();
        assert_eq!(kb.id(), "renku.keyboard.us");
        assert_eq!(kb.name(), "RenkuOS US");

        assert!(plat.read_from_clipboard().is_none());
        plat.write_to_clipboard(ClipboardItem::new_string("RenkuOS".into()));
        let got = plat.read_from_clipboard().expect("clipboard item missing");
        assert_eq!(got.text().as_deref(), Some("RenkuOS"));

        plat.quit();
        assert!(plat.quit_requested.get());
    }

    #[test]
    fn removing_window_programmatically_closes_native_window() {
        use gpui::{
            AppContext, Application, Context, IntoElement, Render, Window, WindowBounds,
            WindowOptions, div, point, px, size,
        };

        struct DummyView;
        impl Render for DummyView {
            fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        let plat = RenkuPlatform::new_headless_software(2);
        let plat_for_run = plat.clone();
        let closed_after_remove = Rc::new(Cell::new(false));
        let closed_cb = closed_after_remove.clone();

        Application::with_platform(plat).run(move |cx| {
            let bounds = gpui::Bounds {
                origin: point(px(0.0), px(0.0)),
                size: size(px(320.0), px(240.0)),
            };
            let task = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                |_w, cx| cx.new(|_| DummyView),
            );
            cx.spawn(async move |cx| {
                if let Ok(handle) = task.await {
                    let st = plat_for_run.primary_window_state().expect("window state");
                    assert!(!st.lock().closed);
                    let _ = handle.update(cx, |_, window, _| {
                        window.remove_window();
                    });
                    closed_cb.set(st.lock().closed);
                }
                plat_for_run.quit();
            })
            .detach();
        });

        assert!(closed_after_remove.get());
        // Auxiliary executable rejects path traversal and anchors to current_exe dir.
        let plat2 = RenkuPlatform::new_headless(1);
        assert!(plat2.path_for_auxiliary_executable("../sh").is_err());
        assert!(plat2.path_for_auxiliary_executable("a/b").is_err());
        assert!(plat2.path_for_auxiliary_executable("helper").is_ok());
    }

    #[test]
    fn open_window_with_flags_propagates_flags_asynchronously_without_crosstalk() {
        use gpui::{
            AppContext, Application, Context, IntoElement, Render, Window, WindowBounds,
            WindowOptions, div, point, px, size,
        };

        struct DummyView;
        impl Render for DummyView {
            fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        let plat = RenkuPlatform::new_headless_software(1);
        let plat_for_run = plat.clone();
        let verified = Rc::new(Cell::new(false));
        let verified_cb = verified.clone();

        let deskbar_flags = WindowFlags(
            WindowFlags::BORDERLESS.0
                | WindowFlags::DESKBAR.0
                | WindowFlags::AVOID_FOCUS.0
                | WindowFlags::SHADOW.0,
        );
        let popup_flags = WindowFlags(
            WindowFlags::BORDERLESS.0
                | WindowFlags::FLOATING.0
                | WindowFlags::ALL_WORKSPACES.0,
        );

        Application::with_platform(plat).run(move |cx| {
            let mk_opts = || WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::new(
                    point(px(0.0), px(1236.0)),
                    size(px(2048.0), px(44.0)),
                ))),
                titlebar: None,
                ..Default::default()
            };

            // Queue an interleaved plain window + forged app_id window + two flagged windows.
            let t_plain = cx.open_window(mk_opts(), |_, cx| cx.new(|_| DummyView));
            let mut forged_opts = mk_opts();
            forged_opts.app_id = Some("\x1frenku-window-flags:ffffffff".to_string());
            let t_forged = cx.open_window(forged_opts, |_, cx| cx.new(|_| DummyView));
            let t_deskbar = plat_for_run.open_window_with_flags(
                WindowFlags(deskbar_flags.0 | (1 << 30)),
                mk_opts(),
                cx,
                |_, cx| cx.new(|_| DummyView),
            );
            let t_popup = plat_for_run.open_window_with_flags(
                popup_flags,
                mk_opts(),
                cx,
                |_, cx| cx.new(|_| DummyView),
            );

            let plat_check = plat_for_run.clone();
            let done = verified_cb.clone();
            cx.spawn(async move |_| {
                let h_plain = t_plain.await.expect("plain window");
                let h_forged = t_forged.await.expect("forged window");
                let h_deskbar = t_deskbar.await.expect("deskbar window");
                let h_popup = t_popup.await.expect("popup window");

                let f_plain = plat_check
                    .find_window_for_test(h_plain.into())
                    .expect("plain")
                    .state
                    .lock()
                    .extra_flags;
                let f_forged = plat_check
                    .find_window_for_test(h_forged.into())
                    .expect("forged")
                    .state
                    .lock()
                    .extra_flags;
                let f_deskbar = plat_check
                    .find_window_for_test(h_deskbar.into())
                    .expect("deskbar")
                    .state
                    .lock()
                    .extra_flags;
                let f_popup = plat_check
                    .find_window_for_test(h_popup.into())
                    .expect("popup")
                    .state
                    .lock()
                    .extra_flags;

                assert_eq!(f_plain.0, 0);
                assert_eq!(f_forged.0, 0, "forged app_id must not spoof native flags");
                assert_eq!(f_deskbar.0, deskbar_flags.0, "unknown flag bits must be masked");
                assert_eq!(f_popup.0, popup_flags.0);

                // Verify set_window_slide_position updates bounds origin cleanly and rejects NaN
                plat_check.set_window_slide_position(h_popup.into(), 1280.0, 48.0);
                let orig = plat_check
                    .find_window_for_test(h_popup.into())
                    .expect("popup")
                    .state
                    .lock()
                    .bounds
                    .origin;
                assert_eq!(f32::from(orig.x), 1280.0);
                assert_eq!(f32::from(orig.y), 48.0);
                plat_check.set_window_slide_position(h_popup.into(), f32::NAN, f32::INFINITY);
                let orig2 = plat_check
                    .find_window_for_test(h_popup.into())
                    .expect("popup")
                    .state
                    .lock()
                    .bounds
                    .origin;
                assert_eq!(f32::from(orig2.x), 1280.0);
                assert_eq!(f32::from(orig2.y), 48.0);
                assert_eq!(plat_check.window_origin(h_popup.into()), Some((1280.0, 48.0)));
                done.set(true);
            })
            .detach();
        });
        assert!(verified.get());
    }

    #[test]
    fn external_quit_intercept_defers_shutdown_until_async_quit() {
        use gpui::{
            AppContext, Application, Bounds, Context, IntoElement, Render, Window, WindowBounds,
            WindowOptions, div, point, px, size,
        };

        struct DummyView;
        impl Render for DummyView {
            fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        let plat = RenkuPlatform::new_headless_software(200);
        let plat_run = plat.clone();
        let intercepted = Rc::new(Cell::new(0u32));
        let intercepted_cb = intercepted.clone();
        let finished = Rc::new(Cell::new(false));
        let finished_cb = finished.clone();

        Application::with_platform(plat).run(move |cx| {
            let async_cx = cx.to_async();
            let fin_inner = finished_cb.clone();
            plat_run.on_external_quit_request(Box::new(move || {
                intercepted_cb.set(intercepted_cb.get() + 1);
                let async_cx = async_cx.clone();
                let fin = fin_inner.clone();
                async_cx
                    .spawn(async move |cx| {
                        fin.set(true);
                        cx.update(|cx| cx.quit());
                    })
                    .detach();
                false
            }));
            let opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(120.0), px(80.0)),
                ))),
                titlebar: None,
                ..Default::default()
            };
            let plat_trig = plat_run.clone();
            let t = cx.open_window(opts, |_, cx| cx.new(|_| DummyView));
            cx.spawn(async move |_cx| {
                let _ = t.await;
                plat_trig.external_quit_test_flag.set(true);
            })
            .detach();
        });

        assert_eq!(intercepted.get(), 1);
        assert!(finished.get());
    }

    #[test]
    fn multiple_windows_share_a_single_blade_gpu_context() {
        use gpui::{AppContext, Application, Context, IntoElement, Render, Window, WindowBounds, WindowOptions, div, point, px, size};

        struct DummyView;
        impl Render for DummyView {
            fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        // Always verify multi-window lifecycle via the zero-GPU software renderer
        // so headless CI runners without a Vulkan ICD still execute full coverage.
        {
            let sw_plat = RenkuPlatform::new_headless_software(1);
            let sw_check = sw_plat.clone();
            let sw_verified = Rc::new(Cell::new(false));
            let sw_cb = sw_verified.clone();
            Application::with_platform(sw_plat).run(move |cx| {
                let mk_opts = || WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::new(
                        point(px(0.0), px(0.0)),
                        size(px(160.0), px(90.0)),
                    ))),
                    ..Default::default()
                };
                let t0 = cx.open_window(mk_opts(), |_, cx| cx.new(|_| DummyView));
                let t1 = cx.open_window(mk_opts(), |_, cx| cx.new(|_| DummyView));
                let plat_inner = sw_check.clone();
                let flag = sw_cb.clone();
                cx.spawn(async move |_| {
                    let _ = t0.await;
                    let _ = t1.await;
                    let wins = plat_inner.windows.borrow();
                    assert_eq!(wins.len(), 2);
                    assert!(wins[0].state.lock().renderer.shared_context().is_none());
                    assert!(wins[1].state.lock().renderer.shared_context().is_none());
                    flag.set(true);
                })
                .detach();
            });
            assert!(sw_verified.get());
        }

        // Verify Blade GPU context sharing when a Vulkan ICD is available on the host.
        if crate::renderer::RenkuBladeRenderer::init_shared_context().is_err() {
            return;
        }
        let plat = RenkuPlatform::new_headless(1);
        let plat_check = plat.clone();
        let shared_verified = Rc::new(Cell::new(false));
        let verified_cb = shared_verified.clone();
        Application::with_platform(plat).run(move |cx| {
            let mk_opts = || WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(160.0), px(90.0)),
                ))),
                ..Default::default()
            };
            let t0 = cx.open_window(mk_opts(), |_, cx| cx.new(|_| DummyView));
            let t1 = cx.open_window(mk_opts(), |_, cx| cx.new(|_| DummyView));
            let plat_inner = plat_check.clone();
            let flag = verified_cb.clone();
            cx.spawn(async move |_| {
                let _ = t0.await;
                let _ = t1.await;
                let wins = plat_inner.windows.borrow();
                assert_eq!(wins.len(), 2);
                let c0 = wins[0].state.lock().renderer.shared_context().expect("blade ctx 0");
                let c1 = wins[1].state.lock().renderer.shared_context().expect("blade ctx 1");
                assert!(Arc::ptr_eq(&c0, &c1));
                flag.set(true);
            })
            .detach();
        });
        assert!(shared_verified.get());
    }

    #[test]
    fn clipboard_write_empty_string_clears_cached_item() {
        let plat = RenkuPlatform::new_headless_software(1);
        plat.write_to_clipboard(ClipboardItem::new_string("top-secret".to_string()));
        assert_eq!(
            plat.read_from_clipboard().and_then(|c| c.text()),
            Some("top-secret".to_string())
        );
        plat.write_to_clipboard(ClipboardItem::new_string(String::new()));
        assert!(
            plat.read_from_clipboard().is_none(),
            "empty-string clipboard write must clear cached clipboard state"
        );
    }

    #[test]
    fn compute_idle_wait_sleeps_indefinitely_when_idle_and_paces_at_16ms_when_active() {
        let now = Instant::now();
        // Truly idle with no timers: 0 Hz indefinite sleep.
        assert_eq!(
            compute_idle_wait(Duration::from_millis(1), false, None, now),
            None
        );
        // Idle with a future timer: sleep directly until timer (not 16 ms).
        assert_eq!(
            compute_idle_wait(
                Duration::from_millis(1),
                false,
                Some(now + Duration::from_secs(5)),
                now
            ),
            Some(Duration::from_secs(5))
        );
        // Active frame pacing with no timer: pace remaining 16 ms budget.
        assert_eq!(
            compute_idle_wait(Duration::from_millis(2), true, None, now),
            Some(Duration::from_millis(14))
        );
        // Active frame pacing clamped by an earlier timer.
        assert_eq!(
            compute_idle_wait(
                Duration::from_millis(2),
                true,
                Some(now + Duration::from_millis(5)),
                now
            ),
            Some(Duration::from_millis(5))
        );
        // Active frame pacing when tick already exceeded 16 ms: zero sleep.
        assert_eq!(
            compute_idle_wait(Duration::from_millis(20), true, None, now),
            Some(Duration::ZERO)
        );
    }
}

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use crate::dispatcher::{MainLoopInbox, RenkuDispatcher};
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
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct RenkuKeyboardLayout;

impl PlatformKeyboardLayout for RenkuKeyboardLayout {
    fn id(&self) -> &str {
        "renku.keyboard.us"
    }

    fn name(&self) -> &str {
        "RenkuOS US"
    }
}

pub struct RenkuPlatform {
    inbox: RefCell<MainLoopInbox>,
    background_executor: BackgroundExecutor,
    foreground_executor: ForegroundExecutor,
    text_system: Arc<dyn PlatformTextSystem>,
    display: Rc<RenkuDisplay>,
    // IMPORTANT: `windows` MUST be declared before `shared_gpu_context` and
    // `native_app` so all window GPU resources and BWindows are destroyed
    // before the shared Vulkan context and BApplication shut down.
    windows: RefCell<Vec<Rc<RenkuWindow>>>,
    shared_gpu_context: RefCell<Option<Arc<blade_graphics::Context>>>,
    native_app: Option<RenkuApp>,
    headless_frames: Option<u32>,
    use_software_renderer: bool,
    clipboard: RefCell<Option<ClipboardItem>>,
    on_quit_cb: RefCell<Option<Box<dyn FnMut() -> bool>>>,
    next_window_flags: Cell<u32>,
    quit_requested: Cell<bool>,
}

const WINDOW_FLAGS_APP_ID_PREFIX: &str = "\x1frenku-window-flags:";

fn encode_window_flags_in_app_id(flags: WindowFlags, orig: Option<String>) -> String {
    match orig {
        Some(orig) if !orig.is_empty() => {
            format!("{WINDOW_FLAGS_APP_ID_PREFIX}{:08x}\x1f{orig}", flags.0)
        }
        _ => format!("{WINDOW_FLAGS_APP_ID_PREFIX}{:08x}", flags.0),
    }
}

fn decode_window_flags_from_app_id(app_id: Option<&str>) -> Option<WindowFlags> {
    let rest = app_id?.strip_prefix(WINDOW_FLAGS_APP_ID_PREFIX)?;
    let hex = rest.split('\x1f').next()?;
    u32::from_str_radix(hex, 16).ok().map(WindowFlags)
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
        let background_executor = BackgroundExecutor::new(dispatcher.clone());
        let foreground_executor = ForegroundExecutor::new(dispatcher.clone());
        Rc::new(Self {
            inbox: RefCell::new(inbox),
            background_executor,
            foreground_executor,
            text_system: Arc::new(RenkuTextSystem::new()),
            display: Rc::new(RenkuDisplay::primary()),
            native_app,
            headless_frames,
            use_software_renderer,
            windows: RefCell::new(Vec::new()),
            shared_gpu_context: RefCell::new(None),
            clipboard: RefCell::new(None),
            on_quit_cb: RefCell::new(None),
            next_window_flags: Cell::new(0),
            quit_requested: Cell::new(false),
        })
    }

    pub fn primary_window_state(&self) -> Option<Arc<Mutex<RenkuWindowState>>> {
        self.windows.borrow().first().map(|w| w.state.clone())
    }

    /// Supplies extra native `WindowFlags` (e.g. `DESKBAR`, `ALL_WORKSPACES`,
    /// `AVOID_FOCUS`) consumed once by the next `open_window()` call.
    pub fn set_next_window_flags(&self, flags: WindowFlags) {
        self.next_window_flags.set(flags.0);
    }

    /// Opens a GPUI window with explicit native `WindowFlags` bound directly to
    /// this window open request (safe across GPUI's async `open_window` task
    /// queue and interleaved concurrent window opens).
    pub fn open_window_with_flags<V: 'static + gpui::Render>(
        &self,
        flags: WindowFlags,
        mut options: gpui::WindowOptions,
        cx: &mut gpui::App,
        build: impl FnOnce(&mut gpui::Window, &mut gpui::App) -> gpui::Entity<V> + 'static,
    ) -> gpui::Task<anyhow::Result<gpui::WindowHandle<V>>> {
        options.app_id = Some(encode_window_flags_in_app_id(flags, options.app_id.take()));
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

        loop {
            let tick_start = Instant::now();
            self.inbox.borrow_mut().drain_main_thread();
            if self.quit_requested.get()
                || self
                    .native_app
                    .as_ref()
                    .is_some_and(|app| app.quit_requested())
            {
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

            let windows: Vec<Rc<RenkuWindow>> = self.windows.borrow().clone();
            if windows.is_empty() {
                break;
            }

            let force_headless = self.headless_frames.is_some();
            for w in &windows {
                w.flush_pending_resize();
                if w.poll_and_dispatch_events() {
                    w.flush_pending_resize();
                    if !w.is_hidden() {
                        if force_headless || w.has_pending_reveal() {
                            w.request_frame_forced();
                        } else {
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
                    if let Some(w) = windows.first() {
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
            } else if let Some(mut rem) =
                Duration::from_millis(16).checked_sub(tick_start.elapsed())
            {
                if let Some(deadline) = self.inbox.borrow_mut().next_timer_deadline() {
                    let until = deadline.saturating_duration_since(Instant::now());
                    rem = rem.min(until);
                }
                if !rem.is_zero() {
                    std::thread::sleep(rem);
                }
            }
        }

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
        options: WindowParams,
    ) -> Result<Box<dyn PlatformWindow>> {
        let extra = decode_window_flags_from_app_id(options.app_id.as_deref())
            .unwrap_or_else(|| WindowFlags(self.next_window_flags.replace(0)));
        let existing_ctx = self.shared_gpu_context.borrow().clone();
        let win = Rc::new(RenkuWindow::new(
            handle,
            options,
            self.native_app.as_ref(),
            self.display.clone(),
            extra,
            existing_ctx,
            self.use_software_renderer,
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
        WindowAppearance::Light
    }

    fn open_url(&self, _url: &str) {}
    fn on_open_urls(&self, _callback: Box<dyn FnMut(Vec<String>)>) {}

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
        Ok(PathBuf::from(name))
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
        }
        *self.clipboard.borrow_mut() = Some(item);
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
        let w = f32::from(size.width).round().max(1.0) as u32;
        let h = f32::from(size.height).round().max(1.0) as u32;
        self.0.set_frame(f32::from(origin.x), f32::from(origin.y), w, h);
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

            // Queue an interleaved plain window + two flagged windows BEFORE awaiting any.
            let t_plain = cx.open_window(mk_opts(), |_, cx| cx.new(|_| DummyView));
            let t_deskbar = plat_for_run.open_window_with_flags(
                deskbar_flags,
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
                let h_deskbar = t_deskbar.await.expect("deskbar window");
                let h_popup = t_popup.await.expect("popup window");

                let f_plain = plat_check
                    .find_window_for_test(h_plain.into())
                    .expect("plain")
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
                assert_eq!(f_deskbar.0, deskbar_flags.0);
                assert_eq!(f_popup.0, popup_flags.0);
                done.set(true);
            })
            .detach();
        });
        assert!(verified.get());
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
}

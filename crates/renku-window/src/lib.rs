// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Safe Rust wrapper around the RenkuOS `BApplication`/`BWindow`/`BBitmap`
//! C-ABI shim. Used as the windowing substrate for `gpui_renku`.

#[cfg(target_os = "haiku")]
use std::ffi::CString;
#[cfg(target_os = "haiku")]
use std::os::raw::c_char;
use std::path::Path;

pub mod print;
pub use print::{
    compute_print_target_px, print_page_setup, PrintJob, PrintPageInfo, MAX_PRINT_JOB_NAME_CHARS,
    MAX_PRINT_PAGE_DIM, MAX_PRINT_SETTINGS_BYTES,
};

/// Maximum supported native HVIF icon rasterization size (`512×512` = 1 MiB BGRA).
pub const MAX_ICON_SIZE: u32 = 512;

/// Maximum UTF-8 byte length accepted for native `be_clipboard` text reads/writes (4 MiB).
pub const MAX_CLIPBOARD_BYTES: usize = 4 * 1024 * 1024;

/// Validates `size` against `1..=MAX_ICON_SIZE` and computes the required BGRA
/// byte buffer length without integer overflow.
pub fn validated_icon_buf_len(size: u32) -> Option<usize> {
    if size == 0 || size > MAX_ICON_SIZE {
        return None;
    }
    (size as usize)
        .checked_mul(size as usize)?
        .checked_mul(4)
}

/// Live main screen dimensions and Deskbar location/frame queried via
/// `BScreen(B_MAIN_SCREEN_ID)` and `BDeskbar`.
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct DesktopLayoutRaw {
    pub screen_width: f32,
    pub screen_height: f32,
    pub deskbar_location: i32,
    pub deskbar_left: f32,
    pub deskbar_top: f32,
    pub deskbar_right: f32,
    pub deskbar_bottom: f32,
    pub deskbar_expanded: u32,
}

const _: () = {
    assert!(std::mem::size_of::<DesktopLayoutRaw>() == 32);
    assert!(std::mem::align_of::<DesktopLayoutRaw>() == 4);
    assert!(std::mem::offset_of!(DesktopLayoutRaw, deskbar_location) == 8);
    assert!(std::mem::offset_of!(DesktopLayoutRaw, deskbar_expanded) == 28);
};

/// Raw system theme palette, font metrics, Look & Feel, and Antialiasing
/// preferences queried from live Haiku/RenkuOS `ui_color()`, system fonts,
/// `get_scroll_bar_info()`, `get_menu_info()`, `get_control_look()`, and
/// `app_server` antialiasing/hinting settings.
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct SystemThemeRaw {
    pub panel_bg: u32,
    pub panel_text: u32,
    pub doc_bg: u32,
    pub doc_text: u32,
    pub control_bg: u32,
    pub control_text: u32,
    pub control_border: u32,
    pub control_highlight: u32,
    pub control_mark: u32,
    pub navigation_base: u32,
    pub navigation_pulse: u32,
    pub shine: u32,
    pub shadow: u32,
    pub link_text: u32,
    pub link_hover: u32,
    pub link_visited: u32,
    pub link_active: u32,
    pub menu_bg: u32,
    pub menu_selected_bg: u32,
    pub menu_item_text: u32,
    pub menu_selected_item_text: u32,
    pub menu_selected_border: u32,
    pub list_bg: u32,
    pub list_selected_bg: u32,
    pub list_text: u32,
    pub list_selected_text: u32,
    pub scrollbar_thumb: u32,
    pub tooltip_bg: u32,
    pub tooltip_text: u32,
    pub status_bar: u32,
    pub success: u32,
    pub failure: u32,
    pub window_tab: u32,
    pub window_text: u32,
    pub window_inactive_tab: u32,
    pub window_inactive_text: u32,
    pub window_border: u32,
    pub window_inactive_border: u32,
    pub plain_font_size: f32,
    pub bold_font_size: f32,
    pub fixed_font_size: f32,
    pub menu_font_size: f32,
    pub double_arrows: u32,
    pub proportional: u32,
    pub knob_style: u32,
    pub min_knob_size: u32,
    pub zsnake: u32,
    pub control_look: u32,
    pub subpixel_antialiasing: u32,
    pub hinting_mode: u32,
    pub average_weight: u32,
    pub subpixel_ordering_regular: u32,
}

const _: () = {
    assert!(std::mem::size_of::<SystemThemeRaw>() == 208);
    assert!(std::mem::align_of::<SystemThemeRaw>() == 4);
    assert!(std::mem::offset_of!(SystemThemeRaw, plain_font_size) == 152);
    assert!(std::mem::offset_of!(SystemThemeRaw, double_arrows) == 168);
    assert!(std::mem::offset_of!(SystemThemeRaw, subpixel_antialiasing) == 192);
    assert!(std::mem::offset_of!(SystemThemeRaw, subpixel_ordering_regular) == 204);
};

/// Active Haiku/RenkuOS ControlLook style from Appearance -> Look and feel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u32)]
pub enum ControlLookStyle {
    /// Default Haiku glossy bevel ControlLook.
    #[default]
    Haiku = 0,
    /// FlatControlLook (flat surfaces, crisp 1px borders, 3px radius).
    Flat = 1,
    /// BeControlLook (classic BeOS R5 square corners & 3D double bevels).
    Be = 2,
}

impl ControlLookStyle {
    pub const fn from_raw(raw: u32) -> Self {
        match raw {
            1 => Self::Flat,
            2 => Self::Be,
            _ => Self::Haiku,
        }
    }
}

/// Active glyph hinting mode from Appearance -> Antialiasing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u32)]
pub enum HintingMode {
    /// No glyph hinting / fractional subpixel advances.
    Off = 0,
    /// Full glyph hinting / integer pixel grid snapping (Haiku default).
    #[default]
    On = 1,
    /// Hint/snap monospaced fonts only.
    MonospacedOnly = 2,
}

impl HintingMode {
    pub const fn from_raw(raw: u32) -> Self {
        match raw {
            0 => Self::Off,
            2 => Self::MonospacedOnly,
            _ => Self::On,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowFlags(pub u32);

impl WindowFlags {
    pub const TITLED: Self = Self(0);
    pub const BORDERLESS: Self = Self(1 << 0);
    pub const FLOATING: Self = Self(1 << 1);
    pub const DESKBAR: Self = Self(1 << 2);
    pub const ALL_WORKSPACES: Self = Self(1 << 3);
    pub const AVOID_FOCUS: Self = Self(1 << 4);
    pub const MATCH_SCREEN: Self = Self(1 << 5);
    /// Requests a native `app_server` compositor drop shadow for borderless
    /// surfaces (maps `BORDERLESS | SHADOW` to `B_BORDERED_WINDOW_LOOK`, matching
    /// Haiku's native Deskbar and floating popups).
    pub const SHADOW: Self = Self(1 << 6);
    /// Requests per-pixel alpha transparency (`B_TRANSPARENT_WINDOW` with
    /// `B_NO_BORDER_WINDOW_LOOK` and `B_RGBA32` presentation) so rounded or
    /// non-rectangular floating surfaces composite cleanly over the desktop
    /// without black corner triangles or square decorator borders.
    pub const TRANSPARENT: Self = Self(1 << 7);
    /// Allows `gpui-renku` to render HiDPI full-screen overlays (e.g. `2880×1800`)
    /// into a hardware-scaled backing target (`1440×900`) while keeping the
    /// native `BWindow` frame and pointer coordinates 1:1 on screen.
    pub const SCALED_BACKING: Self = Self(1 << 8);
    /// Creates the GPUI window in the hidden state (0 Hz idle, no initial
    /// reveal) so resident daemons can warm up Vulkan/shaders in the background
    /// and reveal instantaneously on the first trigger.
    pub const START_HIDDEN: Self = Self(1 << 9);
    /// Allows `create_at` to position the window just outside a screen boundary
    /// (within one window width/height of the screen rect) so drawers and
    /// popovers can slide in smoothly from the nearest screen edge.
    pub const ALLOW_OFFSCREEN: Self = Self(1 << 10);

    /// Bitmask of all defined native `RenkuWindowFlags` bits.
    pub const ALL_KNOWN_BITS: u32 = Self::BORDERLESS.0
        | Self::FLOATING.0
        | Self::DESKBAR.0
        | Self::ALL_WORKSPACES.0
        | Self::AVOID_FOCUS.0
        | Self::MATCH_SCREEN.0
        | Self::SHADOW.0
        | Self::TRANSPARENT.0
        | Self::SCALED_BACKING.0
        | Self::START_HIDDEN.0
        | Self::ALLOW_OFFSCREEN.0;

    /// Masks off any unrecognized high flag bits before crossing the C-ABI boundary.
    pub const fn sanitized(self) -> Self {
        Self(self.0 & Self::ALL_KNOWN_BITS)
    }

    /// Returns `true` when the native window should use `B_BORDERED_WINDOW_LOOK`
    /// so `app_server`'s compositor casts a soft drop shadow around a borderless
    /// panel or popup without adding a title tab.
    pub const fn uses_bordered_shadow_look(self) -> bool {
        (self.0 & Self::BORDERLESS.0) != 0
            && (self.0 & Self::SHADOW.0) != 0
            && (self.0 & Self::TRANSPARENT.0) == 0
    }
}

/// Typed semantic RenkuOS appearance mode matching `appearance_mode` (`InterfaceDefs.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum SystemAppearanceMode {
    Light = 0,
    Dark = 1,
    Auto = 2,
}

impl TryFrom<i32> for SystemAppearanceMode {
    type Error = ();

    fn try_from(value: i32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Light),
            1 => Ok(Self::Dark),
            2 => Ok(Self::Auto),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Quit,
    Resized { width: u32, height: u32 },
    MouseMoved { x: f32, y: f32 },
    MouseDown { x: f32, y: f32, buttons: u32, click_count: u32, modifiers: u32 },
    MouseUp { x: f32, y: f32, modifiers: u32 },
    MouseWheel { delta_x: f32, delta_y: f32, modifiers: u32 },
    KeyDown { key_code: u32, modifiers: u32, utf8: String },
    AppearanceChanged,
    FontsUpdated,
    DisplayBoundaryChanged,
    Activated { active: bool },
    MouseExited { x: f32, y: f32 },
}

#[cfg_attr(not(target_os = "haiku"), allow(dead_code))]
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct RawEvent {
    kind: u32,
    x: f32,
    y: f32,
    width: u32,
    height: u32,
    buttons: u32,
    modifiers: u32,
    key_code: u32,
    utf8: [u8; 8],
}

const _: () = {
    assert!(std::mem::size_of::<RawEvent>() == 40);
    assert!(std::mem::align_of::<RawEvent>() == 4);
    assert!(std::mem::offset_of!(RawEvent, utf8) == 32);
};

#[cfg_attr(not(target_os = "haiku"), allow(dead_code))]
fn decode_raw_event(raw: &RawEvent) -> Option<Event> {
    match raw.kind {
        1 => Some(Event::Quit),
        2 => Some(Event::Resized {
            width: raw.width,
            height: raw.height,
        }),
        3 => Some(Event::MouseMoved { x: raw.x, y: raw.y }),
        4 => Some(Event::MouseDown {
            x: raw.x,
            y: raw.y,
            buttons: raw.buttons,
            click_count: raw.key_code.max(1),
            modifiers: raw.modifiers,
        }),
        5 => Some(Event::MouseUp {
            x: raw.x,
            y: raw.y,
            modifiers: raw.modifiers,
        }),
        6 => Some(Event::MouseWheel {
            delta_x: raw.x,
            delta_y: raw.y,
            modifiers: raw.modifiers,
        }),
        7 => {
            let end = raw.utf8.iter().position(|&b| b == 0).unwrap_or(raw.utf8.len());
            let utf8 = String::from_utf8_lossy(&raw.utf8[..end]).into_owned();
            Some(Event::KeyDown {
                key_code: raw.key_code,
                modifiers: raw.modifiers,
                utf8,
            })
        }
        9 => Some(Event::AppearanceChanged),
        10 => Some(Event::DisplayBoundaryChanged),
        11 => Some(Event::Activated {
            active: raw.buttons != 0,
        }),
        12 => Some(Event::MouseExited { x: raw.x, y: raw.y }),
        13 => Some(Event::FontsUpdated),
        _ => None,
    }
}

#[cfg(target_os = "haiku")]
mod sys {
    use super::*;

    #[repr(C)]
    pub struct RenkuWindowHandle {
        _private: [u8; 0],
    }

    unsafe extern "C" {
        pub fn renku_app_init(signature: *const c_char) -> i32;
        pub fn renku_app_quit_requested() -> i32;
        pub fn renku_app_poll_open_path(out_path: *mut c_char, out_cap: u32) -> i32;
        pub fn renku_app_set_wakeup_callback(
            callback: Option<unsafe extern "C" fn(*mut std::ffi::c_void)>,
            user_data: *mut std::ffi::c_void,
        );
        pub fn renku_app_shutdown();
        pub fn renku_window_create(
            title: *const c_char,
            width: u32,
            height: u32,
            flags: u32,
        ) -> *mut RenkuWindowHandle;
        pub fn renku_window_create_at(
            title: *const c_char,
            x: f32,
            y: f32,
            width: u32,
            height: u32,
            flags: u32,
        ) -> *mut RenkuWindowHandle;
        pub fn renku_window_destroy(handle: *mut RenkuWindowHandle);
        pub fn renku_window_set_title(handle: *mut RenkuWindowHandle, title: *const c_char);
        pub fn renku_window_set_position(handle: *mut RenkuWindowHandle, x: f32, y: f32);
        pub fn renku_window_set_slide_position(handle: *mut RenkuWindowHandle, x: f32, y: f32);
        pub fn renku_window_set_frame(
            handle: *mut RenkuWindowHandle,
            x: f32,
            y: f32,
            width: u32,
            height: u32,
        );
        pub fn renku_window_set_visible(handle: *mut RenkuWindowHandle, visible: i32);
        pub fn renku_window_set_always_on_top(handle: *mut RenkuWindowHandle, on_top: i32);
        pub fn renku_window_poll_dropped_path(
            handle: *mut RenkuWindowHandle,
            out_path: *mut c_char,
            out_cap: u32,
        ) -> i32;
        pub fn renku_window_set_fullscreen(
            handle: *mut RenkuWindowHandle,
            fullscreen: i32,
        ) -> i32;
        pub fn renku_window_is_fullscreen(handle: *mut RenkuWindowHandle) -> i32;
        pub fn renku_window_present_bgra(
            handle: *mut RenkuWindowHandle,
            pixels: *const u8,
            width: u32,
            height: u32,
            row_stride_bytes: u32,
        ) -> i32;
        pub fn renku_window_set_3d_overlay(
            handle: *mut RenkuWindowHandle,
            scanout_token: u32,
            src_width: u32,
            src_height: u32,
            flags: u32,
            out_active: *mut i32,
        ) -> i32;
        pub fn renku_window_poll_event(
            handle: *mut RenkuWindowHandle,
            out_event: *mut RawEvent,
        ) -> i32;
        pub fn renku_window_query_mouse_screen(
            handle: *mut RenkuWindowHandle,
            out_x: *mut f32,
            out_y: *mut f32,
            out_buttons: *mut u32,
        ) -> i32;
        pub fn renku_window_query_system_font(
            kind: i32,
            out_family: *mut c_char,
            family_cap: u32,
            out_style: *mut c_char,
            style_cap: u32,
        ) -> i32;
        pub fn renku_kit_query_theme(out: *mut SystemThemeRaw) -> i32;
        pub fn renku_kit_query_desktop_layout(out: *mut DesktopLayoutRaw) -> i32;
        pub fn renku_kit_is_dark() -> i32;
        pub fn renku_kit_get_appearance_mode() -> i32;
        pub fn renku_kit_set_appearance_mode(mode: i32) -> i32;
        pub fn renku_kit_get_accent_color(out_rgb: *mut u32) -> i32;
        pub fn renku_kit_set_accent_color(rgb: u32) -> i32;
        pub fn renku_kit_apply_theme(theme: *const SystemThemeRaw, is_dark: i32) -> i32;
        pub fn renku_kit_load_icon_bgra(
            path: *const c_char,
            size: u32,
            out_bgra: *mut u8,
            out_len: u32,
        ) -> i32;
        pub fn renku_kit_load_system_icon_bgra(
            icon_name: *const c_char,
            size: u32,
            out_bgra: *mut u8,
            out_len: u32,
        ) -> i32;
        pub fn renku_clipboard_set_text(text: *const c_char, len: u32) -> i32;
        pub fn renku_clipboard_get_text(
            out_buf: *mut c_char,
            out_cap: u32,
            out_len: *mut u32,
        ) -> i32;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemFontKind {
    Plain = 0,
    Bold = 1,
    Fixed = 2,
    Menu = 3,
}

/// Query the live configured Haiku/RenkuOS system font (`be_plain_font`,
/// `be_bold_font`, `be_fixed_font`, or `menu_info` font) family and style names.
pub fn query_system_font(kind: SystemFontKind) -> Option<(String, String)> {
    #[cfg(target_os = "haiku")]
    {
        let mut fam = [0u8; 128];
        let mut sty = [0u8; 128];
        // SAFETY: `fam` and `sty` are valid writable buffers of 128 bytes each;
        // the C shim NUL-terminates within the provided capacities.
        let rc = unsafe {
            sys::renku_window_query_system_font(
                kind as i32,
                fam.as_mut_ptr() as *mut c_char,
                fam.len() as u32,
                sty.as_mut_ptr() as *mut c_char,
                sty.len() as u32,
            )
        };
        if rc == 0 {
            let fam_end = fam.iter().position(|&b| b == 0).unwrap_or(fam.len());
            let sty_end = sty.iter().position(|&b| b == 0).unwrap_or(sty.len());
            let fam_s = String::from_utf8_lossy(&fam[..fam_end]).into_owned();
            let sty_s = String::from_utf8_lossy(&sty[..sty_end]).into_owned();
            if !fam_s.is_empty() {
                return Some((fam_s, sty_s));
            }
        }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = kind;
    }
    None
}

/// Query live configured Haiku/RenkuOS `ui_color` palette, font sizes, and
/// `scroll_bar_info`. Returns `None` on non-Haiku hosts or if the query fails.
pub fn query_system_theme() -> Option<SystemThemeRaw> {
    #[cfg(target_os = "haiku")]
    {
        let mut raw = SystemThemeRaw::default();
        // SAFETY: `&mut raw` is a valid, aligned pointer to `SystemThemeRaw`
        // whose layout is compile-time verified against `RenkuKitThemeRaw`.
        let rc = unsafe { sys::renku_kit_query_theme(&mut raw) };
        if rc == 0 {
            return Some(raw);
        }
    }
    None
}

/// Queries the live main screen dimensions and Deskbar location/frame.
pub fn query_desktop_layout() -> Option<DesktopLayoutRaw> {
    #[cfg(target_os = "haiku")]
    {
        let mut raw = DesktopLayoutRaw::default();
        // SAFETY: `&mut raw` is a valid, aligned pointer to `DesktopLayoutRaw`
        // whose layout is compile-time verified against `RenkuDesktopLayoutRaw`.
        let rc = unsafe { sys::renku_kit_query_desktop_layout(&mut raw) };
        if rc == 0 {
            return Some(raw);
        }
    }
    None
}

/// Returns `true` when the live RenkuOS system panel uses a dark theme (`ui_is_dark()`).
pub fn is_system_dark() -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: `renku_kit_is_dark` has no pointer preconditions and guards `be_app == nullptr`.
        unsafe { sys::renku_kit_is_dark() != 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        false
    }
}

/// Queries the semantic RenkuOS appearance mode (`0 = Light`, `1 = Dark`, `2 = Auto`).
/// Falls back to `is_system_dark()` on older Haiku builds without `ui_appearance_mode()`.
pub fn query_system_appearance_mode() -> i32 {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: `renku_kit_get_appearance_mode` takes no pointers and checks `be_app`.
        unsafe { sys::renku_kit_get_appearance_mode() }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        0
    }
}

/// Typed wrapper over [`query_system_appearance_mode`].
pub fn system_appearance_mode() -> SystemAppearanceMode {
    SystemAppearanceMode::try_from(query_system_appearance_mode())
        .unwrap_or(SystemAppearanceMode::Light)
}

/// Sets the semantic RenkuOS appearance mode (`0 = Light`, `1 = Dark`, `2 = Auto`)
/// via `set_ui_appearance_mode()`. Returns `false` if unavailable on older builds
/// (callers should fall back to `apply_system_theme()`).
pub fn set_system_appearance_mode(mode: i32) -> bool {
    if !(0..=2).contains(&mode) {
        return false;
    }
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: `mode` is validated within `0..=2`; the shim checks `be_app` and symbol lookup.
        unsafe { sys::renku_kit_set_appearance_mode(mode) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = mode;
        false
    }
}

/// Typed wrapper over [`set_system_appearance_mode`].
pub fn set_system_appearance(mode: SystemAppearanceMode) -> bool {
    set_system_appearance_mode(mode as i32)
}

/// Queries the active RenkuOS accent color (`0xRRGGBB`), falling back to
/// `B_CONTROL_HIGHLIGHT_COLOR` on older builds.
pub fn query_system_accent_color() -> Option<u32> {
    #[cfg(target_os = "haiku")]
    {
        let mut rgb = 0u32;
        // SAFETY: `&mut rgb` is a valid aligned out-pointer for a single `uint32_t`.
        if unsafe { sys::renku_kit_get_accent_color(&mut rgb) == 0 } {
            return Some(rgb & 0x00ff_ffff);
        }
    }
    None
}

/// Sets the semantic RenkuOS accent color (`0xRRGGBB`) via `set_ui_accent_color()`.
/// Returns `false` if unavailable on older builds.
pub fn set_system_accent_color(rgb: u32) -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: `renku_kit_set_accent_color` takes a masked 24-bit RGB integer and checks `be_app`.
        unsafe { sys::renku_kit_set_accent_color(rgb & 0x00ff_ffff) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = rgb;
        false
    }
}

/// Applies `theme` system-wide via Haiku `set_ui_colors()`, persisting in
/// `DesktopSettings` and broadcasting `B_COLORS_UPDATED` to all running apps.
pub fn apply_system_theme(theme: &SystemThemeRaw, is_dark: bool) -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: `theme` is a valid shared reference to `SystemThemeRaw`, ABI-checked
        // against `RenkuKitThemeRaw`, and only read synchronously during the call.
        unsafe { sys::renku_kit_apply_theme(theme, i32::from(is_dark)) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (theme, is_dark);
        false
    }
}

/// Rasterize a native Haiku file/app HVIF icon via `BNodeInfo::GetTrackerIcon`
/// into a `size × size × 4` BGRA byte vector.
pub fn load_icon_bgra(path: &Path, size: u32) -> Option<Vec<u8>> {
    let byte_len = validated_icon_buf_len(size)?;
    #[cfg(target_os = "haiku")]
    {
        use std::os::unix::ffi::OsStrExt;
        let out_len = u32::try_from(byte_len).ok()?;
        let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut bgra = vec![0u8; byte_len];
        // SAFETY: `c_path` is a NUL-terminated path string and `bgra` has
        // `out_len == size * size * 4` writable bytes.
        let rc = unsafe {
            sys::renku_kit_load_icon_bgra(c_path.as_ptr(), size, bgra.as_mut_ptr(), out_len)
        };
        if rc == 0 {
            return Some(bgra);
        }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (path, byte_len);
    }
    None
}

/// Rasterize a native Haiku system HVIF icon by name via `BIconUtils::GetSystemIcon`
/// into a `size × size × 4` BGRA byte vector.
pub fn load_system_icon_bgra(icon_name: &str, size: u32) -> Option<Vec<u8>> {
    let byte_len = validated_icon_buf_len(size)?;
    #[cfg(target_os = "haiku")]
    {
        let out_len = u32::try_from(byte_len).ok()?;
        let c_name = CString::new(icon_name.as_bytes()).ok()?;
        let mut bgra = vec![0u8; byte_len];
        // SAFETY: `c_name` is a NUL-terminated ASCII/UTF-8 name and `bgra` has
        // `out_len == size * size * 4` writable bytes.
        let rc = unsafe {
            sys::renku_kit_load_system_icon_bgra(c_name.as_ptr(), size, bgra.as_mut_ptr(), out_len)
        };
        if rc == 0 {
            return Some(bgra);
        }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (icon_name, byte_len);
    }
    None
}

/// Writes UTF-8 plain text into Haiku/RenkuOS's system `be_clipboard`.
/// Returns `false` if the payload exceeds `MAX_CLIPBOARD_BYTES` or on non-Haiku hosts.
pub fn clipboard_set_text(text: &str) -> bool {
    if text.len() > MAX_CLIPBOARD_BYTES {
        return false;
    }
    #[cfg(target_os = "haiku")]
    {
        let Ok(len) = u32::try_from(text.len()) else {
            return false;
        };
        // SAFETY: `text.as_ptr()` is valid for reading `len` bytes synchronously
        // during `renku_clipboard_set_text` (pointer does not need NUL when length-bounded).
        unsafe { sys::renku_clipboard_set_text(text.as_ptr().cast::<c_char>(), len) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = text;
        false
    }
}

/// Single-pass UTF-8 prefix decoder: drops an incomplete trailing multi-byte
/// sequence cleanly when a clipboard buffer truncates mid-codepoint.
#[cfg_attr(not(target_os = "haiku"), allow(dead_code))]
fn truncate_utf8_prefix(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(valid) => valid.to_owned(),
        Err(err) => {
            if err.error_len().is_none() {
                // Incomplete trailing UTF-8 sequence at buffer cap: drop trailing partial bytes.
                std::str::from_utf8(&bytes[..err.valid_up_to()])
                    .unwrap_or("")
                    .to_owned()
            } else {
                String::from_utf8_lossy(bytes).into_owned()
            }
        }
    }
}

pub fn clipboard_get_text() -> Option<String> {
    #[cfg(target_os = "haiku")]
    {
        let mut buf = vec![0u8; 64 * 1024];
        let mut out_len: u32 = 0;
        // SAFETY: `buf` is writable for `buf.len()` bytes and `&mut out_len` is valid.
        let rc = unsafe {
            sys::renku_clipboard_get_text(
                buf.as_mut_ptr().cast::<c_char>(),
                buf.len() as u32,
                &mut out_len,
            )
        };
        if rc == 1 && out_len as usize > buf.len() {
            let capped = (out_len as usize).min(MAX_CLIPBOARD_BYTES);
            buf.resize(capped, 0);
            let mut retry_len: u32 = 0;
            // SAFETY: `buf` was resized to `capped <= MAX_CLIPBOARD_BYTES` writable bytes.
            let rc2 = unsafe {
                sys::renku_clipboard_get_text(
                    buf.as_mut_ptr().cast::<c_char>(),
                    buf.len() as u32,
                    &mut retry_len,
                )
            };
            if rc2 == 0 || rc2 == 1 {
                let n = (retry_len as usize).min(buf.len());
                return Some(truncate_utf8_prefix(&buf[..n]));
            }
        } else if rc == 0 {
            let n = (out_len as usize).min(buf.len());
            return Some(truncate_utf8_prefix(&buf[..n]));
        }
    }
    None
}

struct AppLifetime {
    _private: (),
}

static WAKEUP_CALLBACK: std::sync::Mutex<Option<std::sync::Arc<dyn Fn() + Send + Sync>>> =
    std::sync::Mutex::new(None);

#[cfg(target_os = "haiku")]
unsafe extern "C" fn wakeup_trampoline(_user_data: *mut std::ffi::c_void) {
    let cb = WAKEUP_CALLBACK.lock().ok().and_then(|g| g.clone());
    if let Some(f) = cb {
        f();
    }
}

impl Drop for AppLifetime {
    fn drop(&mut self) {
        #[cfg(target_os = "haiku")]
        // SAFETY: `renku_app_set_wakeup_callback(None, null)` synchronizes on
        // `sWakeupLock` so no in-flight trampoline call can observe cleared state.
        unsafe {
            sys::renku_app_set_wakeup_callback(None, std::ptr::null_mut());
        }
        if let Ok(mut g) = WAKEUP_CALLBACK.lock() {
            *g = None;
        }
        #[cfg(target_os = "haiku")]
        // SAFETY: `AppLifetime` is dropped only after every `Window` holding
        // `Arc<AppLifetime>` has already destroyed its native `BWindow`.
        unsafe {
            sys::renku_app_shutdown();
        }
    }
}

pub struct App {
    lifetime: std::sync::Arc<AppLifetime>,
}

impl App {
    pub fn init(signature: &str) -> Result<Self, String> {
        #[cfg(target_os = "haiku")]
        {
            let csig = CString::new(signature).map_err(|e| e.to_string())?;
            // SAFETY: `csig` is a NUL-terminated MIME signature read synchronously by `renku_app_init`.
            let rc = unsafe { sys::renku_app_init(csig.as_ptr()) };
            if rc != 0 {
                return Err(format!("renku_app_init failed with {rc}"));
            }
            Ok(Self {
                lifetime: std::sync::Arc::new(AppLifetime { _private: () }),
            })
        }
        #[cfg(not(target_os = "haiku"))]
        {
            let _ = signature;
            Ok(Self {
                lifetime: std::sync::Arc::new(AppLifetime { _private: () }),
            })
        }
    }

    pub fn quit_requested(&self) -> bool {
        #[cfg(target_os = "haiku")]
        {
            // SAFETY: `self` keeps `AppLifetime` alive; `renku_app_quit_requested` reads an atomic flag.
            unsafe { sys::renku_app_quit_requested() != 0 }
        }
        #[cfg(not(target_os = "haiku"))]
        {
            false
        }
    }

    /// Drains pending file paths delivered to `BApplication::RefsReceived` (e.g.
    /// double-clicking a document in Haiku Tracker or `open <file>`) and
    /// subsequent `BApplication::ArgvReceived` launches.
    pub fn poll_open_paths(&self) -> Vec<String> {
        poll_app_open_paths()
    }

    /// Registers a wakeup callback invoked from native `BWindow`/`BApplication`
    /// looper threads whenever a native event, dropped path, open-file ref, or
    /// quit request is enqueued so the Rust event loop can sleep at 0 Hz when idle.
    pub fn set_wakeup_callback<F: Fn() + Send + Sync + 'static>(&self, callback: F) {
        if let Ok(mut g) = WAKEUP_CALLBACK.lock() {
            *g = Some(std::sync::Arc::new(callback));
        }
        #[cfg(target_os = "haiku")]
        // SAFETY: `wakeup_trampoline` is a valid C-ABI function pointer that reads
        // the synchronized `WAKEUP_CALLBACK` slot; cleared before `AppLifetime` drops.
        unsafe {
            sys::renku_app_set_wakeup_callback(Some(wakeup_trampoline), std::ptr::null_mut());
        }
    }

    /// Unregisters any active native wakeup callback.
    pub fn clear_wakeup_callback(&self) {
        #[cfg(target_os = "haiku")]
        // SAFETY: Synchronizes on `sWakeupLock` so any in-flight trampoline returns first.
        unsafe {
            sys::renku_app_set_wakeup_callback(None, std::ptr::null_mut());
        }
        if let Ok(mut g) = WAKEUP_CALLBACK.lock() {
            *g = None;
        }
    }
}

/// Drains pending file paths delivered to `BApplication::RefsReceived` or
/// subsequent `BApplication::ArgvReceived` launches (bounded to 64 paths per
/// call, never truncating paths longer than 4095 bytes).
pub fn poll_app_open_paths() -> Vec<String> {
    #[cfg(target_os = "haiku")]
    {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        for _ in 0..64 {
            // SAFETY: `buf` provides 4096 writable bytes and `renku_app_poll_open_path`
            // is synchronized by `sOpenPathsLock` and always NUL-terminates on `1`.
            let got = unsafe {
                sys::renku_app_poll_open_path(
                    buf.as_mut_ptr().cast::<c_char>(),
                    buf.len() as u32,
                )
            };
            if got == 0 {
                break;
            }
            let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            let path = String::from_utf8_lossy(&buf[..end]).into_owned();
            if !path.is_empty() {
                out.push(path);
            }
        }
        out
    }
    #[cfg(not(target_os = "haiku"))]
    {
        Vec::new()
    }
}

pub struct Window {
    // Declared BEFORE `_app` so the native BWindow is always destroyed before
    // `AppLifetime` drops and shuts down BApplication.
    #[cfg(target_os = "haiku")]
    raw: *mut sys::RenkuWindowHandle,
    #[cfg(not(target_os = "haiku"))]
    _stub: (),
    _app: std::sync::Arc<AppLifetime>,
}

impl Window {
    pub fn create(
        app: &App,
        title: &str,
        width: u32,
        height: u32,
        flags: WindowFlags,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("window dimensions must be non-zero".to_string());
        }
        let clean_flags = flags.sanitized();
        #[cfg(target_os = "haiku")]
        {
            let ctitle = CString::new(title).map_err(|e| e.to_string())?;
            // SAFETY: `app` guarantees `BApplication` is initialized, `ctitle` is NUL-terminated,
            // and the returned pointer is checked for null before wrapping in `Window`.
            let raw = unsafe {
                sys::renku_window_create(ctitle.as_ptr(), width, height, clean_flags.0)
            };
            if raw.is_null() {
                return Err("renku_window_create returned null".to_string());
            }
            Ok(Self {
                raw,
                _app: std::sync::Arc::clone(&app.lifetime),
            })
        }
        #[cfg(not(target_os = "haiku"))]
        {
            let _ = (title, clean_flags);
            Ok(Self {
                _stub: (),
                _app: std::sync::Arc::clone(&app.lifetime),
            })
        }
    }

    pub fn create_at(
        app: &App,
        title: &str,
        x: f32,
        y: f32,
        width: u32,
        height: u32,
        flags: WindowFlags,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("window dimensions must be non-zero".to_string());
        }
        if !x.is_finite() || !y.is_finite() {
            return Err("window origin coordinates must be finite".to_string());
        }
        let clean_flags = flags.sanitized();
        #[cfg(target_os = "haiku")]
        {
            let ctitle = CString::new(title).map_err(|e| e.to_string())?;
            // SAFETY: `app` guarantees `BApplication` is initialized, `ctitle` is NUL-terminated,
            // and `x`/`y` are finite; returned pointer is null-checked.
            let raw = unsafe {
                sys::renku_window_create_at(ctitle.as_ptr(), x, y, width, height, clean_flags.0)
            };
            if raw.is_null() {
                return Err("renku_window_create_at returned null".to_string());
            }
            Ok(Self {
                raw,
                _app: std::sync::Arc::clone(&app.lifetime),
            })
        }
        #[cfg(not(target_os = "haiku"))]
        {
            let _ = (title, x, y, clean_flags);
            Ok(Self {
                _stub: (),
                _app: std::sync::Arc::clone(&app.lifetime),
            })
        }
    }

    pub fn set_position(&mut self, x: f32, y: f32) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        #[cfg(target_os = "haiku")]
        // SAFETY: `self.raw` is a live `RenkuWindowHandle` exclusively owned by `&mut self`.
        unsafe {
            sys::renku_window_set_position(self.raw, x, y);
        }
        #[cfg(not(target_os = "haiku"))]
        {
            let _ = (x, y);
        }
    }

    /// Moves the native window to `(x, y)` within the one-window offscreen
    /// slide envelope (`[-w, screen_w]` × `[-h, screen_h]`) for smooth
    /// screen-edge drawer/popover slide animations.
    pub fn set_slide_position(&mut self, x: f32, y: f32) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        #[cfg(target_os = "haiku")]
        // SAFETY: `self.raw` is a live `RenkuWindowHandle` exclusively owned by `&mut self`.
        unsafe {
            sys::renku_window_set_slide_position(self.raw, x, y);
        }
        #[cfg(not(target_os = "haiku"))]
        {
            let _ = (x, y);
        }
    }

    pub fn set_frame(&mut self, x: f32, y: f32, width: u32, height: u32) {
        if width == 0 || height == 0 || !x.is_finite() || !y.is_finite() {
            return;
        }
        #[cfg(target_os = "haiku")]
        // SAFETY: `self.raw` is a live `RenkuWindowHandle` exclusively owned by `&mut self`.
        unsafe {
            sys::renku_window_set_frame(self.raw, x, y, width, height);
        }
        #[cfg(not(target_os = "haiku"))]
        {
            let _ = (x, y, width, height);
        }
    }

    pub fn set_visible(&mut self, visible: bool) {
        #[cfg(target_os = "haiku")]
        // SAFETY: `self.raw` is a live `RenkuWindowHandle` exclusively owned by `&mut self`.
        unsafe {
            sys::renku_window_set_visible(self.raw, i32::from(visible));
        }
        #[cfg(not(target_os = "haiku"))]
        {
            let _ = visible;
        }
    }

    pub fn set_always_on_top(&mut self, on_top: bool) {
        #[cfg(target_os = "haiku")]
        // SAFETY: `self.raw` is a live `RenkuWindowHandle` exclusively owned by `&mut self`.
        unsafe {
            sys::renku_window_set_always_on_top(self.raw, i32::from(on_top));
        }
        #[cfg(not(target_os = "haiku"))]
        {
            let _ = on_top;
        }
    }

    pub fn poll_dropped_path(&mut self) -> Option<String> {
        #[cfg(target_os = "haiku")]
        {
            let mut buf = [0u8; 1024];
            // SAFETY: `self.raw` is live and `buf` provides 1024 writable bytes.
            let got = unsafe {
                sys::renku_window_poll_dropped_path(
                    self.raw,
                    buf.as_mut_ptr().cast::<c_char>(),
                    buf.len() as u32,
                )
            };
            if got != 0 {
                let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                let path = String::from_utf8_lossy(&buf[..end]).into_owned();
                if !path.is_empty() {
                    return Some(path);
                }
            }
        }
        None
    }

    pub fn present_bgra(
        &mut self,
        pixels: &[u8],
        width: u32,
        height: u32,
        row_stride_bytes: u32,
    ) -> Result<(), String> {
        if width == 0 || height == 0 {
            return Err("frame dimensions must be non-zero".to_string());
        }
        let min_row_bytes = (width as usize)
            .checked_mul(4)
            .ok_or_else(|| "frame width overflows byte stride".to_string())?;
        let min_bytes = (row_stride_bytes as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| "frame buffer size overflow".to_string())?;
        if (row_stride_bytes as usize) < min_row_bytes || pixels.len() < min_bytes {
            return Err("pixel buffer too small for dimensions/stride".to_string());
        }
        #[cfg(target_os = "haiku")]
        {
            // SAFETY: `self.raw` is live, and `pixels` was bounds-checked to hold
            // at least `row_stride_bytes * height` readable bytes with `row_stride_bytes >= width * 4`.
            let rc = unsafe {
                sys::renku_window_present_bgra(
                    self.raw,
                    pixels.as_ptr(),
                    width,
                    height,
                    row_stride_bytes,
                )
            };
            if rc != 0 {
                return Err(format!("renku_window_present_bgra failed with {rc}"));
            }
        }
        Ok(())
    }

    pub fn set_3d_overlay(
        &mut self,
        scanout_token: u32,
        src_width: u32,
        src_height: u32,
        flags: u32,
    ) -> Result<bool, String> {
        #[cfg(target_os = "haiku")]
        {
            let mut active: i32 = 0;
            // SAFETY: `self.raw` is live and `&mut active` is a valid aligned `int32_t*`.
            let rc = unsafe {
                sys::renku_window_set_3d_overlay(
                    self.raw,
                    scanout_token,
                    src_width,
                    src_height,
                    flags,
                    &mut active,
                )
            };
            if rc != 0 {
                return Err(format!("renku_window_set_3d_overlay failed with {rc}"));
            }
            Ok(active != 0)
        }
        #[cfg(not(target_os = "haiku"))]
        {
            let _ = (scanout_token, src_width, src_height, flags);
            Ok(false)
        }
    }

    pub fn set_title(&mut self, title: &str) {
        let sanitized = title.split('\0').next().unwrap_or("");
        #[cfg(target_os = "haiku")]
        {
            if let Ok(ctitle) = CString::new(sanitized) {
                // SAFETY: `self.raw` is live and `ctitle` is NUL-terminated.
                unsafe { sys::renku_window_set_title(self.raw, ctitle.as_ptr()) };
            }
        }
        #[cfg(not(target_os = "haiku"))]
        {
            let _ = sanitized;
        }
    }

    pub fn set_fullscreen(&mut self, fullscreen: bool) -> bool {
        #[cfg(target_os = "haiku")]
        {
            // SAFETY: `self.raw` is a live `RenkuWindowHandle` owned by `&mut self`.
            unsafe { sys::renku_window_set_fullscreen(self.raw, i32::from(fullscreen)) > 0 }
        }
        #[cfg(not(target_os = "haiku"))]
        {
            fullscreen
        }
    }

    pub fn is_fullscreen(&self) -> bool {
        #[cfg(target_os = "haiku")]
        {
            // SAFETY: `self.raw` is a live `RenkuWindowHandle`; shim locks the BWindow safely.
            unsafe { sys::renku_window_is_fullscreen(self.raw) != 0 }
        }
        #[cfg(not(target_os = "haiku"))]
        {
            false
        }
    }

    pub fn poll_event(&mut self) -> Option<Event> {
        #[cfg(target_os = "haiku")]
        {
            let mut raw = RawEvent::default();
            // SAFETY: `self.raw` is live and `&mut raw` is aligned and ABI-checked against `RenkuEvent`.
            let got = unsafe { sys::renku_window_poll_event(self.raw, &mut raw) };
            if got != 0 {
                return decode_raw_event(&raw);
            }
        }
        None
    }

    /// Queries the live global cursor position (physical screen pixels) and
    /// mouse button bitmask directly from `app_server` without requiring focus.
    pub fn query_mouse_screen(&self) -> Option<(f32, f32, u32)> {
        #[cfg(target_os = "haiku")]
        {
            let (mut x, mut y, mut buttons) = (0.0f32, 0.0f32, 0u32);
            // SAFETY: `self.raw` is live and out-pointers `x`, `y`, `buttons` are valid stack slots.
            let rc = unsafe {
                sys::renku_window_query_mouse_screen(self.raw, &mut x, &mut y, &mut buttons)
            };
            if rc == 0 {
                return Some((x, y, buttons));
            }
        }
        None
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        #[cfg(target_os = "haiku")]
        // SAFETY: `self.raw` was allocated by `renku_window_create*`, has not yet
        // been destroyed, and `_app` keeps `BApplication` alive until after `drop` returns.
        unsafe {
            sys::renku_window_destroy(self.raw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_key_down_utf8_and_resize_events() {
        let mut raw = RawEvent {
            kind: 7,
            key_code: 42,
            modifiers: 1,
            ..Default::default()
        };
        raw.utf8[0] = b'a';
        assert_eq!(
            decode_raw_event(&raw),
            Some(Event::KeyDown {
                key_code: 42,
                modifiers: 1,
                utf8: "a".to_string(),
            })
        );

        let resize = RawEvent {
            kind: 2,
            width: 780,
            height: 480,
            ..Default::default()
        };
        assert_eq!(
            decode_raw_event(&resize),
            Some(Event::Resized {
                width: 780,
                height: 480
            })
        );
    }

    #[test]
    fn rejects_undersized_pixel_buffer() {
        let app = App::init("application/x-vnd.RenkuOS-Test").unwrap();
        let mut win = Window::create(&app, "test", 64, 64, WindowFlags::TITLED).unwrap();
        assert!(win.present_bgra(&[0u8; 16], 64, 64, 256).is_err());
    }

    #[test]
    fn rejects_zero_dimensions_and_overflowing_stride() {
        let app = App::init("application/x-vnd.RenkuOS-Test").unwrap();
        let mut win = Window::create(&app, "test", 64, 64, WindowFlags::TITLED).unwrap();
        assert!(win.present_bgra(&[0u8; 64], 0, 10, 4).is_err());
        assert!(win.present_bgra(&[0u8; 64], 10, 0, 40).is_err());
        assert!(win.present_bgra(&[0u8; 64], u32::MAX / 2, 1, u32::MAX).is_err());
    }

    #[test]
    fn decodes_all_event_kinds_unknown_kind_and_full_utf8_buffer() {
        assert_eq!(decode_raw_event(&RawEvent { kind: 0, ..Default::default() }), None);
        assert_eq!(decode_raw_event(&RawEvent { kind: 1, ..Default::default() }), Some(Event::Quit));
        assert_eq!(
            decode_raw_event(&RawEvent { kind: 3, x: 12.5, y: 34.5, ..Default::default() }),
            Some(Event::MouseMoved { x: 12.5, y: 34.5 })
        );
        // Zero click count clamps to 1
        assert_eq!(
            decode_raw_event(&RawEvent { kind: 4, x: 1.0, y: 2.0, buttons: 1, key_code: 0, ..Default::default() }),
            Some(Event::MouseDown { x: 1.0, y: 2.0, buttons: 1, click_count: 1, modifiers: 0 })
        );
        assert_eq!(
            decode_raw_event(&RawEvent { kind: 5, x: 3.0, y: 4.0, ..Default::default() }),
            Some(Event::MouseUp { x: 3.0, y: 4.0, modifiers: 0 })
        );
        assert_eq!(
            decode_raw_event(&RawEvent {
                kind: 6,
                x: -1.0,
                y: 2.0,
                modifiers: 0x04,
                ..Default::default()
            }),
            Some(Event::MouseWheel {
                delta_x: -1.0,
                delta_y: 2.0,
                modifiers: 0x04
            })
        );
        // Full 8-byte UTF-8 array with no NUL terminator decodes cleanly
        let full_utf8 = RawEvent {
            kind: 7,
            utf8: *b"12345678",
            ..Default::default()
        };
        assert_eq!(
            decode_raw_event(&full_utf8),
            Some(Event::KeyDown { key_code: 0, modifiers: 0, utf8: "12345678".into() })
        );
        assert_eq!(
            decode_raw_event(&RawEvent { kind: 9, ..Default::default() }),
            Some(Event::AppearanceChanged)
        );
        assert_eq!(
            decode_raw_event(&RawEvent { kind: 10, ..Default::default() }),
            Some(Event::DisplayBoundaryChanged)
        );
        assert_eq!(
            decode_raw_event(&RawEvent {
                kind: 11,
                buttons: 1,
                ..Default::default()
            }),
            Some(Event::Activated { active: true })
        );
        assert_eq!(
            decode_raw_event(&RawEvent {
                kind: 11,
                buttons: 0,
                ..Default::default()
            }),
            Some(Event::Activated { active: false })
        );
        assert_eq!(
            decode_raw_event(&RawEvent {
                kind: 12,
                x: 40.0,
                y: 8.0,
                ..Default::default()
            }),
            Some(Event::MouseExited { x: 40.0, y: 8.0 })
        );
        assert_eq!(decode_raw_event(&RawEvent { kind: 99, ..Default::default() }), None);
    }

    #[test]
    fn window_title_and_system_theme_apis_work_safely() {
        let app = App::init("application/x-vnd.RenkuOS-Test").unwrap();
        let mut win = Window::create(&app, "Initial", 32, 32, WindowFlags::TITLED).unwrap();
        win.set_title("Updated");
        assert!(!is_system_dark());
        assert!(!apply_system_theme(&SystemThemeRaw::default(), true));
        const { assert!(MAX_CLIPBOARD_BYTES >= 1024 * 1024) };
        assert!(!clipboard_set_text("hello"));
        assert_eq!(clipboard_get_text(), None);
        // Oversized payload rejected before FFI
        let huge = "x".repeat(MAX_CLIPBOARD_BYTES + 1);
        assert!(!clipboard_set_text(&huge));
    }

    #[test]
    fn window_create_validates_dims_and_icon_size_bounds() {
        let app = App::init("application/x-vnd.RenkuOS-Test").unwrap();
        assert!(Window::create(&app, "bad", 0, 64, WindowFlags::TITLED).is_err());
        assert!(Window::create(&app, "bad", 64, 0, WindowFlags::BORDERLESS).is_err());

        let mut win = Window::create(&app, "ok", 4, 4, WindowFlags::FLOATING).unwrap();
        assert!(win.present_bgra(&[0u8; 64], 4, 4, 16).is_ok());
        assert_eq!(win.set_3d_overlay(0, 4, 4, 0), Ok(false));
        assert_eq!(win.poll_event(), None);

        assert_eq!(validated_icon_buf_len(0), None);
        assert_eq!(validated_icon_buf_len(16), Some(1024));
        assert_eq!(validated_icon_buf_len(MAX_ICON_SIZE), Some(512 * 512 * 4));
        assert_eq!(validated_icon_buf_len(MAX_ICON_SIZE + 1), None);
        assert_eq!(validated_icon_buf_len(32_768), None);

        // Verify MATCH_SCREEN and SHADOW have distinct flag bits from all other flags.
        let others = WindowFlags::BORDERLESS.0
            | WindowFlags::FLOATING.0
            | WindowFlags::DESKBAR.0
            | WindowFlags::ALL_WORKSPACES.0
            | WindowFlags::AVOID_FOCUS.0;
        assert_eq!(WindowFlags::MATCH_SCREEN.0 & others, 0);
        assert_eq!(WindowFlags::MATCH_SCREEN.0, 1 << 5);
        assert_eq!(WindowFlags::SHADOW.0 & (others | WindowFlags::MATCH_SCREEN.0), 0);
        assert_eq!(WindowFlags::SHADOW.0, 1 << 6);
        assert_eq!(
            WindowFlags::TRANSPARENT.0 & (others | WindowFlags::MATCH_SCREEN.0 | WindowFlags::SHADOW.0),
            0
        );
        assert_eq!(WindowFlags::TRANSPARENT.0, 1 << 7);
        assert_eq!(WindowFlags::ALLOW_OFFSCREEN.0, 1 << 10);
        assert_eq!(
            WindowFlags::ALLOW_OFFSCREEN.0
                & (others
                    | WindowFlags::MATCH_SCREEN.0
                    | WindowFlags::SHADOW.0
                    | WindowFlags::TRANSPARENT.0
                    | WindowFlags::SCALED_BACKING.0
                    | WindowFlags::START_HIDDEN.0),
            0
        );
        assert_eq!(
            WindowFlags::ALLOW_OFFSCREEN.sanitized(),
            WindowFlags::ALLOW_OFFSCREEN
        );
        win.set_slide_position(-360.0, 8.0);
        win.set_slide_position(f32::NAN, f32::INFINITY);

        assert!(!WindowFlags::TITLED.uses_bordered_shadow_look());
        assert!(!WindowFlags::BORDERLESS.uses_bordered_shadow_look());
        assert!(!WindowFlags::SHADOW.uses_bordered_shadow_look());
        assert!(
            !WindowFlags(
                WindowFlags::BORDERLESS.0 | WindowFlags::SHADOW.0 | WindowFlags::TRANSPARENT.0
            )
            .uses_bordered_shadow_look()
        );
        assert!(WindowFlags(WindowFlags::BORDERLESS.0 | WindowFlags::SHADOW.0)
            .uses_bordered_shadow_look());
        assert!(
            WindowFlags(WindowFlags::BORDERLESS.0 | WindowFlags::DESKBAR.0 | WindowFlags::SHADOW.0)
                .uses_bordered_shadow_look()
        );

        // Verify MouseDown/MouseUp carry modifiers and UTF-8 boundary truncation is valid.
        let md = RawEvent {
            kind: 4,
            x: 10.0,
            y: 20.0,
            buttons: 1,
            modifiers: 0x05,
            key_code: 2,
            ..Default::default()
        };
        assert_eq!(
            decode_raw_event(&md),
            Some(Event::MouseDown {
                x: 10.0,
                y: 20.0,
                buttons: 1,
                click_count: 2,
                modifiers: 0x05,
            })
        );
        // Dropping App before Window must be sound in safe Rust (Window holds Arc<AppLifetime>).
        drop(app);
        assert_eq!(win.poll_event(), None);
        // Truncated 4-byte emoji tail drops partial trailing bytes cleanly.
        let emoji = "hi😀".as_bytes();
        assert_eq!(truncate_utf8_prefix(&emoji[..emoji.len() - 1]), "hi");

        // WindowFlags::sanitized masks out unknown high bits; create_at rejects non-finite coords.
        let app2 = App::init("application/x-vnd.RenkuOS-Test2").unwrap();
        assert_eq!(
            WindowFlags(WindowFlags::DESKBAR.0 | !WindowFlags::ALL_KNOWN_BITS).sanitized(),
            WindowFlags::DESKBAR
        );
        assert!(Window::create_at(&app2, "nan", f32::NAN, 0.0, 100, 100, WindowFlags::TITLED).is_err());
        assert!(
            Window::create_at(&app2, "inf", 0.0, f32::INFINITY, 100, 100, WindowFlags::TITLED)
                .is_err()
        );
        assert_eq!(SystemAppearanceMode::try_from(0), Ok(SystemAppearanceMode::Light));
        assert_eq!(SystemAppearanceMode::try_from(1), Ok(SystemAppearanceMode::Dark));
        assert_eq!(SystemAppearanceMode::try_from(2), Ok(SystemAppearanceMode::Auto));
        assert!(SystemAppearanceMode::try_from(9).is_err());

        assert_eq!(ControlLookStyle::from_raw(0), ControlLookStyle::Haiku);
        assert_eq!(ControlLookStyle::from_raw(1), ControlLookStyle::Flat);
        assert_eq!(ControlLookStyle::from_raw(2), ControlLookStyle::Be);
        assert_eq!(ControlLookStyle::from_raw(99), ControlLookStyle::Haiku);

        assert_eq!(HintingMode::from_raw(0), HintingMode::Off);
        assert_eq!(HintingMode::from_raw(1), HintingMode::On);
        assert_eq!(HintingMode::from_raw(2), HintingMode::MonospacedOnly);
        assert_eq!(HintingMode::from_raw(99), HintingMode::On);

        assert_eq!(SystemFontKind::Menu as i32, 3);
        let fonts_ev = RawEvent {
            kind: 13,
            ..Default::default()
        };
        assert_eq!(decode_raw_event(&fonts_ev), Some(Event::FontsUpdated));
    }
}

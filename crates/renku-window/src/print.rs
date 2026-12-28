// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Safe Rust wrapper around Haiku's native `BPrintJob` API.
//!
//! Provides Page Setup (`ConfigPage`) and multi-page raster printing
//! (`ConfigJob` -> `BeginJob` -> `DrawView`/`SpoolPage` -> `CommitJob`) with
//! automatic `print_server` activation, flattened `BMessage` settings persistence,
//! strict bounds validation, and RAII cancellation on drop.

#[cfg(target_os = "haiku")]
use std::ffi::CString;
#[cfg(target_os = "haiku")]
use std::os::raw::c_char;

/// Maximum flattened `BMessage` print settings size accepted across FFI (64 KiB).
pub const MAX_PRINT_SETTINGS_BYTES: usize = 64 * 1024;

/// Maximum raster width/height per spooled page (8192x8192 = 256 MiB RGBA).
pub const MAX_PRINT_PAGE_DIM: u32 = 8192;

/// Maximum UTF-8 byte length preserved for a `BPrintJob` name (fits safely inside
/// Haiku's 256-byte `BPrintJob::fSpoolFileName` along with printer path + `@timestamp`).
pub const MAX_PRINT_JOB_NAME_BYTES: usize = 64;

/// Deprecated alias retained for compatibility; equal to [`MAX_PRINT_JOB_NAME_BYTES`].
pub const MAX_PRINT_JOB_NAME_CHARS: usize = MAX_PRINT_JOB_NAME_BYTES;

/// Resolved print page range, printable bounds (in 72-DPI points), and printer DPI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrintPageInfo {
    pub first_page: usize,
    pub last_page: usize,
    pub printable_width_pt: f32,
    pub printable_height_pt: f32,
    pub x_dpi: u32,
    pub y_dpi: u32,
}

#[cfg_attr(not(target_os = "haiku"), allow(dead_code))]
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
struct RawPrintConfigOut {
    first_page: i32,
    last_page: i32,
    printable_width_pt: f32,
    printable_height_pt: f32,
    x_dpi: u32,
    y_dpi: u32,
}

const _: () = {
    assert!(std::mem::size_of::<RawPrintConfigOut>() == 24);
    assert!(std::mem::align_of::<RawPrintConfigOut>() == 4);
    assert!(std::mem::offset_of!(RawPrintConfigOut, printable_width_pt) == 8);
    assert!(std::mem::offset_of!(RawPrintConfigOut, x_dpi) == 16);
};

#[cfg(target_os = "haiku")]
#[repr(C)]
struct RenkuPrintJobHandle {
    _private: [u8; 0],
}

#[cfg(target_os = "haiku")]
unsafe extern "C" {
    fn renku_print_config_page(
        job_name: *const c_char,
        settings_in: *const u8,
        settings_in_len: u32,
        settings_out: *mut u8,
        settings_out_cap: u32,
        settings_out_len: *mut u32,
    ) -> i32;

    fn renku_print_job_configure(
        job_name: *const c_char,
        settings_in: *const u8,
        settings_in_len: u32,
        settings_out: *mut u8,
        settings_out_cap: u32,
        settings_out_len: *mut u32,
        out_config: *mut RawPrintConfigOut,
        out_handle: *mut *mut RenkuPrintJobHandle,
    ) -> i32;

    fn renku_print_job_begin(handle: *mut RenkuPrintJobHandle) -> i32;

    fn renku_print_job_spool_rgba(
        handle: *mut RenkuPrintJobHandle,
        rgba: *const u8,
        rgba_len: u32,
        width: u32,
        height: u32,
        dest_left: f32,
        dest_top: f32,
        dest_right: f32,
        dest_bottom: f32,
    ) -> i32;

    fn renku_print_job_commit(handle: *mut RenkuPrintJobHandle) -> i32;

    fn renku_print_job_destroy(handle: *mut RenkuPrintJobHandle);
}

/// Sanitizes a document title for `BPrintJob` spool filenames: strips leading
/// whitespace/dots, replaces path separators (`/`, `\`, `:`), strips control
/// characters, caps to `MAX_PRINT_JOB_NAME_BYTES` UTF-8 bytes on a char boundary,
/// and falls back to `"Document"`.
pub fn sanitize_print_job_name(name: &str) -> String {
    let stripped = name
        .trim()
        .trim_start_matches(|c: char| c.is_whitespace() || c == '.');
    let mut out = String::with_capacity(stripped.len().min(MAX_PRINT_JOB_NAME_BYTES));
    for ch in stripped.chars() {
        if ch.is_control() {
            continue;
        }
        let mapped = match ch {
            '/' | '\\' | ':' => '_',
            other => other,
        };
        if out.len() + mapped.len_utf8() > MAX_PRINT_JOB_NAME_BYTES {
            break;
        }
        out.push(mapped);
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "Document".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Clamps Haiku's 1-based `FirstPage()`..=`LastPage()` range to `1..=total_pages`.
/// Returns `None` when `total_pages == 0`, `first > total_pages`, or `last < first`.
pub fn clamp_print_page_range(
    first_raw: i32,
    last_raw: i32,
    total_pages: usize,
) -> Option<(usize, usize)> {
    if total_pages == 0 {
        return None;
    }
    let first = if first_raw <= 1 {
        1usize
    } else {
        first_raw as usize
    };
    if first > total_pages || last_raw < 1 {
        return None;
    }
    let last = (last_raw as usize).min(total_pages);
    if last < first {
        return None;
    }
    Some((first, last))
}

/// Computes the target maximum pixel dimension for rendering a page at printer DPI,
/// clamped to `[600, max_dim]`.
pub fn compute_print_target_px(
    printable_w_pt: f32,
    printable_h_pt: f32,
    x_dpi: u32,
    y_dpi: u32,
    max_dim: u32,
) -> u32 {
    let hi = max_dim.max(600);
    if !printable_w_pt.is_finite()
        || !printable_h_pt.is_finite()
        || printable_w_pt <= 0.0
        || printable_h_pt <= 0.0
    {
        return 600;
    }
    let dpi = x_dpi.max(y_dpi);
    if dpi == 0 {
        return 600;
    }
    let max_in = printable_w_pt.max(printable_h_pt) / 72.0;
    let target = (max_in * dpi as f32).round();
    if !target.is_finite() || target <= 0.0 {
        return 600;
    }
    (target as u32).clamp(600, hi)
}

/// Computes aspect-ratio-preserving centered destination bounds `(left, top, right, bottom)`
/// in printable points inside `(0..page_w_pt, 0..page_h_pt)`.
pub fn compute_print_fit_rect(
    src_w: u32,
    src_h: u32,
    page_w_pt: f32,
    page_h_pt: f32,
) -> Option<(f32, f32, f32, f32)> {
    if src_w == 0
        || src_h == 0
        || !page_w_pt.is_finite()
        || !page_h_pt.is_finite()
        || page_w_pt <= 0.0
        || page_h_pt <= 0.0
    {
        return None;
    }
    let sw = src_w as f32;
    let sh = src_h as f32;
    let scale = (page_w_pt / sw).min(page_h_pt / sh);
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let draw_w = sw * scale;
    let draw_h = sh * scale;
    let left = ((page_w_pt - draw_w) * 0.5).max(0.0);
    let top = ((page_h_pt - draw_h) * 0.5).max(0.0);
    Some((left, top, left + draw_w, top + draw_h))
}

/// Validates an RGBA8888 page buffer before crossing FFI.
pub fn validate_print_rgba(rgba_len: usize, width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 || width > MAX_PRINT_PAGE_DIM || height > MAX_PRINT_PAGE_DIM {
        return Err(format!(
            "Invalid print page dimensions {width}x{height} (max {MAX_PRINT_PAGE_DIM})"
        ));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Print page pixel buffer size overflow".to_string())?;
    if rgba_len != expected {
        return Err(format!(
            "Print page RGBA byte length mismatch: got {rgba_len}, expected {expected}"
        ));
    }
    Ok(())
}

/// Opens Haiku's native Page Setup dialog (`BPrintJob::ConfigPage()`).
///
/// Returns `Ok(Some(bytes))` when accepted, `Ok(None)` when cancelled by the user,
/// or `Err(message)` when `print_server` is unavailable or settings are invalid.
/// Run this on a background thread so the UI remains responsive.
pub fn print_page_setup(
    job_name: &str,
    current_settings: Option<&[u8]>,
) -> Result<Option<Vec<u8>>, String> {
    if let Some(s) = current_settings
        && s.len() > MAX_PRINT_SETTINGS_BYTES
    {
        return Err("Stored print settings exceed maximum size".into());
    }
    let sanitized = sanitize_print_job_name(job_name);

    #[cfg(target_os = "haiku")]
    {
        let c_name = CString::new(sanitized).map_err(|_| "Invalid print job name".to_string())?;
        let (in_ptr, in_len) = match current_settings {
            Some(s) if !s.is_empty() => (s.as_ptr(), s.len() as u32),
            _ => (std::ptr::null(), 0u32),
        };
        let mut out_buf = vec![0u8; MAX_PRINT_SETTINGS_BYTES];
        let mut out_len = 0u32;
        let rc = unsafe {
            renku_print_config_page(
                c_name.as_ptr(),
                in_ptr,
                in_len,
                out_buf.as_mut_ptr(),
                out_buf.len() as u32,
                &mut out_len,
            )
        };
        match rc {
            0 => {
                let len = (out_len as usize).min(out_buf.len());
                out_buf.truncate(len);
                Ok(Some(out_buf))
            }
            1 => Ok(None),
            -2 => Err("Print Server is unavailable".into()),
            code => Err(format!("Page Setup failed (code {code})")),
        }
    }

    #[cfg(not(target_os = "haiku"))]
    {
        let _ = sanitized;
        Err("Native printing is only supported on RenkuOS / Haiku".into())
    }
}

/// Safe RAII wrapper around an active Haiku `BPrintJob`.
///
/// Automatically cancels and destroys the underlying `BPrintJob` if dropped before
/// [`PrintJob::commit`]. Owned exclusively by one worker thread at a time (`Send`, `!Sync`).
pub struct PrintJob {
    #[cfg(target_os = "haiku")]
    raw: *mut RenkuPrintJobHandle,
    info: PrintPageInfo,
}

// SAFETY: `PrintJob` has exclusive ownership of its `RenkuPrintJobHandle` and is
// never aliased across threads (`!Sync`); Haiku `BPrintJob` methods are invoked
// sequentially from whichever worker thread owns the handle.
#[cfg(target_os = "haiku")]
unsafe impl Send for PrintJob {}

impl PrintJob {
    /// Opens Haiku's native Print dialog (`BPrintJob::ConfigJob()`).
    ///
    /// Returns `Ok(None)` if the user cancelled the dialog. Otherwise returns the
    /// configured [`PrintJob`], clamped [`PrintPageInfo`], and updated settings bytes.
    pub fn configure(
        job_name: &str,
        current_settings: Option<&[u8]>,
        total_pages: usize,
    ) -> Result<Option<(Self, PrintPageInfo, Vec<u8>)>, String> {
        if total_pages == 0 {
            return Err("Document has no pages to print".into());
        }
        if let Some(s) = current_settings
            && s.len() > MAX_PRINT_SETTINGS_BYTES
        {
            return Err("Stored print settings exceed maximum size".into());
        }
        let sanitized = sanitize_print_job_name(job_name);

        #[cfg(target_os = "haiku")]
        {
            let c_name =
                CString::new(sanitized).map_err(|_| "Invalid print job name".to_string())?;
            let (in_ptr, in_len) = match current_settings {
                Some(s) if !s.is_empty() => (s.as_ptr(), s.len() as u32),
                _ => (std::ptr::null(), 0u32),
            };
            let mut out_buf = vec![0u8; MAX_PRINT_SETTINGS_BYTES];
            let mut out_len = 0u32;
            let mut cfg = RawPrintConfigOut::default();
            let mut handle: *mut RenkuPrintJobHandle = std::ptr::null_mut();

            let rc = unsafe {
                renku_print_job_configure(
                    c_name.as_ptr(),
                    in_ptr,
                    in_len,
                    out_buf.as_mut_ptr(),
                    out_buf.len() as u32,
                    &mut out_len,
                    &mut cfg,
                    &mut handle,
                )
            };
            match rc {
                0 => {
                    if handle.is_null() {
                        return Err("Print job initialization returned null handle".into());
                    }
                    let Some((first_page, last_page)) =
                        clamp_print_page_range(cfg.first_page, cfg.last_page, total_pages)
                    else {
                        unsafe { renku_print_job_destroy(handle) };
                        return Err(format!(
                            "Selected page range ({}..={}) is outside document pages (1..={total_pages})",
                            cfg.first_page, cfg.last_page
                        ));
                    };
                    let len = (out_len as usize).min(out_buf.len());
                    out_buf.truncate(len);
                    let info = PrintPageInfo {
                        first_page,
                        last_page,
                        printable_width_pt: cfg.printable_width_pt,
                        printable_height_pt: cfg.printable_height_pt,
                        x_dpi: cfg.x_dpi,
                        y_dpi: cfg.y_dpi,
                    };
                    Ok(Some((Self { raw: handle, info }, info, out_buf)))
                }
                1 => Ok(None),
                -2 => Err("Print Server is unavailable".into()),
                code => Err(format!("Print setup failed (code {code})")),
            }
        }

        #[cfg(not(target_os = "haiku"))]
        {
            let _ = sanitized;
            Err("Native printing is only supported on RenkuOS / Haiku".into())
        }
    }

    /// Returns the resolved page range, printable bounds, and DPI.
    pub fn info(&self) -> PrintPageInfo {
        self.info
    }

    /// Starts spooling the job (`BPrintJob::BeginJob()`).
    pub fn begin(&mut self) -> Result<(), String> {
        #[cfg(target_os = "haiku")]
        {
            let rc = unsafe { renku_print_job_begin(self.raw) };
            if rc != 0 {
                return Err(format!(
                    "Could not start print job — check your active printer in Printers preferences (code {rc})"
                ));
            }
            Ok(())
        }
        #[cfg(not(target_os = "haiku"))]
        {
            Err("Native printing is only supported on RenkuOS / Haiku".into())
        }
    }

    /// Draws one RGBA8888 page aspect-fitted and centered into the printable rect
    /// and spools it to the print job.
    pub fn spool_rgba_page(&mut self, rgba: &[u8], width: u32, height: u32) -> Result<(), String> {
        validate_print_rgba(rgba.len(), width, height)?;
        let (left, top, right, bottom) = compute_print_fit_rect(
            width,
            height,
            self.info.printable_width_pt,
            self.info.printable_height_pt,
        )
        .ok_or_else(|| "Invalid printable page geometry".to_string())?;

        #[cfg(target_os = "haiku")]
        {
            let rc = unsafe {
                renku_print_job_spool_rgba(
                    self.raw,
                    rgba.as_ptr(),
                    rgba.len() as u32,
                    width,
                    height,
                    left,
                    top,
                    right,
                    bottom,
                )
            };
            if rc != 0 {
                return Err(format!("Failed to spool page to printer (code {rc})"));
            }
            Ok(())
        }
        #[cfg(not(target_os = "haiku"))]
        {
            let _ = (left, top, right, bottom);
            Err("Native printing is only supported on RenkuOS / Haiku".into())
        }
    }

    /// Commits all spooled pages to `print_server` (`BPrintJob::CommitJob()`).
    pub fn commit(self) -> Result<(), String> {
        #[cfg(target_os = "haiku")]
        {
            let rc = unsafe { renku_print_job_commit(self.raw) };
            if rc != 0 {
                return Err(format!("Failed to submit print job (code {rc})"));
            }
            Ok(())
        }
        #[cfg(not(target_os = "haiku"))]
        {
            Err("Native printing is only supported on RenkuOS / Haiku".into())
        }
    }
}

impl Drop for PrintJob {
    fn drop(&mut self) {
        #[cfg(target_os = "haiku")]
        if !self.raw.is_null() {
            unsafe { renku_print_job_destroy(self.raw) };
            self.raw = std::ptr::null_mut();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_print_job_names_against_path_traversal_and_control_chars() {
        assert_eq!(sanitize_print_job_name("report.pdf"), "report.pdf");
        assert_eq!(
            sanitize_print_job_name("../../etc/passwd\0\n"),
            "_.._etc_passwd"
        );
        assert_eq!(sanitize_print_job_name("...hidden"), "hidden");
        assert_eq!(sanitize_print_job_name("   \t\r\n  "), "Document");
        assert_eq!(sanitize_print_job_name(""), "Document");
        let long = "a".repeat(120);
        assert_eq!(sanitize_print_job_name(&long).len(), MAX_PRINT_JOB_NAME_BYTES);
        // 4-byte emoji UTF-8 byte cap must never split a code point or exceed 64 bytes
        let emoji = "😀".repeat(30);
        let safe_emoji = sanitize_print_job_name(&emoji);
        assert!(safe_emoji.len() <= MAX_PRINT_JOB_NAME_BYTES);
        assert_eq!(safe_emoji.chars().count(), 16);
    }

    #[test]
    fn clamps_haiku_print_page_ranges_cleanly() {
        // Standard "All pages" from Haiku print_server (1..=i32::MAX)
        assert_eq!(clamp_print_page_range(1, i32::MAX, 14), Some((1, 14)));
        // Sub-range
        assert_eq!(clamp_print_page_range(3, 7, 14), Some((3, 7)));
        // Non-positive first page clamps to 1
        assert_eq!(clamp_print_page_range(0, 5, 14), Some((1, 5)));
        // First page beyond document length or inverted range -> None
        assert_eq!(clamp_print_page_range(15, 20, 14), None);
        assert_eq!(clamp_print_page_range(6, 3, 14), None);
        assert_eq!(clamp_print_page_range(1, 1, 0), None);
    }

    #[test]
    fn computes_bounded_print_target_pixels_from_dpi() {
        // US Letter 8x10.5 in printable at 300 DPI = 3150px, capped to 2400px
        assert_eq!(compute_print_target_px(576.0, 756.0, 300, 300, 2400), 2400);
        // 150 DPI US Letter = 1575px
        assert_eq!(compute_print_target_px(576.0, 756.0, 150, 150, 2400), 1575);
        // Low/invalid DPI floors cleanly to 600px
        assert_eq!(compute_print_target_px(576.0, 756.0, 0, 0, 2400), 600);
        assert_eq!(
            compute_print_target_px(f32::NAN, 756.0, 300, 300, 2400),
            600
        );
    }

    #[test]
    fn computes_centered_aspect_preserving_fit_rect() {
        // Portrait 100x200 into 200x200 page -> height fills 200, width is 100 centered at x=50..150
        let (l, t, r, b) = compute_print_fit_rect(100, 200, 200.0, 200.0).unwrap();
        assert!((l - 50.0).abs() < 0.01);
        assert!(t.abs() < 0.01);
        assert!((r - 150.0).abs() < 0.01);
        assert!((b - 200.0).abs() < 0.01);

        // Landscape 400x200 into 200x200 page -> width fills 200, height is 100 centered at y=50..150
        let (l, t, r, b) = compute_print_fit_rect(400, 200, 200.0, 200.0).unwrap();
        assert!(l.abs() < 0.01);
        assert!((t - 50.0).abs() < 0.01);
        assert!((r - 200.0).abs() < 0.01);
        assert!((b - 150.0).abs() < 0.01);

        // Invalid dimensions rejected
        assert!(compute_print_fit_rect(0, 100, 200.0, 200.0).is_none());
        assert!(compute_print_fit_rect(100, 100, -10.0, 200.0).is_none());
        assert!(compute_print_fit_rect(100, 100, f32::NAN, 200.0).is_none());
    }

    #[test]
    fn validates_rgba_page_dimensions_and_byte_length() {
        assert!(validate_print_rgba(4 * 10 * 20, 10, 20).is_ok());
        assert!(validate_print_rgba(0, 0, 20).is_err());
        assert!(validate_print_rgba(4 * 10 * 20 - 1, 10, 20).is_err());
        assert!(validate_print_rgba(
            4 * (MAX_PRINT_PAGE_DIM as usize + 1),
            MAX_PRINT_PAGE_DIM + 1,
            1
        )
        .is_err());
    }

    #[test]
    fn rejects_invalid_settings_and_empty_page_count_before_ffi() {
        let oversized = vec![0u8; MAX_PRINT_SETTINGS_BYTES + 1];
        assert!(print_page_setup("doc", Some(&oversized)).is_err());
        assert!(PrintJob::configure("doc", None, 0).is_err());
        assert!(PrintJob::configure("doc", Some(&oversized), 1).is_err());
    }
}

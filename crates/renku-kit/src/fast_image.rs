// Copyright 2027, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Fast pure-Rust JPEG DCT-scaled + parallel `DRI`/`RST` decoding and
//! SIMD/parallel BGRA/RGBA resizing.
//!
//! Eliminates the primary cold image decode bottleneck across RenkuOS GPUI
//! apps (`RenkuLockScreen`, `RenkuQuickLook`, `RenkuPreview`):
//!
//! 1. Decodes JPEGs directly via `zune-jpeg`'s reduced-IDCT (`1/8`..`3/8`)
//!    and full AVX2 pipelines into native `BGRA` or `RGBA` in one pass,
//!    with zero-copy multi-core `DRI`/`RST` band splitting when restart
//!    markers are present, while preserving exact `(orig_width, orig_height)`
//!    and enforcing strict memory/scan/dimension limits.
//! 2. Downscales 4-channel buffers using a 2x box-halving anti-aliasing
//!    pre-pass (for >2x downscales), a precomputed bilinear LUT, fixed-point
//!    SIMD (`u32x4`) opaque blending, premultiplied alpha-weighted
//!    interpolation for transparent images (zero dark fringe halos), and
//!    non-panicking `std::thread::Builder::spawn_scoped` row-band parallelism.

use std::simd::{prelude::*, simd_swizzle};
use zune_core::bytestream::{ZByteIoError, ZByteReaderTrait, ZCursor, ZSeekFrom};
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::errors::DecodeErrors;
use zune_jpeg::{JpegDecoder, JpegScale};

/// Minimum output height and pixel count to fan out resize rows across worker
/// threads.
const MT_MIN_ROWS: u32 = 256;
const MT_MIN_PIXELS: usize = 262_144;
const MT_MAX_THREADS: usize = 8;

/// Maximum header prefix scanned for parallel `DRI`/`RST` band decoding.
const MAX_PARALLEL_HEADER_BYTES: usize = 512 * 1024;

/// Maximum stripped per-worker JPEG header size (`SOI+DQT+DHT+DRI+SOF+APP0/14+SOS`).
const MAX_STRIPPED_HEADER_BYTES: usize = 64 * 1024;

/// Maximum restart intervals eligible for parallel band splitting.
const MAX_PARALLEL_RESTART_INTERVALS: usize = 65_536;

/// Minimum decoded pixel count before fanning out JPEG `DRI`/`RST` bands
/// across worker threads.
const MIN_PARALLEL_JPEG_PIXELS: u64 = 512 * 512;

/// Maximum progressive JPEG scans allowed (defense-in-depth against scan DoS).
const MAX_JPEG_SCANS: usize = 64;

/// Maximum embedded JPEG metadata segment bytes (4 MiB).
const MAX_JPEG_METADATA_BYTES: usize = 4 * 1024 * 1024;

/// Pixel channel order for 4-byte-per-pixel buffers (`[B, G, R, A]` vs `[R, G, B, A]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelOrder {
    Bgra,
    Rgba,
}

/// Hard safety caps enforced before allocating decode buffers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastDecodeLimits {
    pub max_width: u32,
    pub max_height: u32,
    pub max_pixels: u64,
    pub max_alloc_bytes: u64,
}

impl Default for FastDecodeLimits {
    fn default() -> Self {
        Self {
            max_width: 8192,
            max_height: 8192,
            max_pixels: 33_554_432,
            max_alloc_bytes: 128 * 1024 * 1024,
        }
    }
}

/// Result of fast JPEG decoding, preserving original pre-DCT-scale dimensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastDecodedImage {
    pub width: u32,
    pub height: u32,
    pub orig_width: u32,
    pub orig_height: u32,
    pub pixels: Vec<u8>,
    pub order: PixelOrder,
}

/// Typed outcome of fast JPEG decoding so callers distinguish non-JPEG inputs
/// and unsupported valid variants from hard security-limit rejections and
/// corrupt bitstreams (preventing limit-bypass fallbacks).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FastJpegOutcome {
    /// Successfully decoded directly into the requested pixel order.
    Decoded(FastDecodedImage),
    /// Input does not begin with a JPEG SOI marker (`0xFF 0xD8`).
    NotJpeg,
    /// Valid JPEG using a variant outside the fast path (e.g., RGB/MultiBand
    /// colorspace or lossless coding) eligible for a strictly bounded fallback.
    UnsupportedVariant,
    /// Input violated a configured dimension, pixel, scan, metadata, or memory
    /// limit. Callers MUST reject the image and MUST NOT fall back to less-
    /// restricted decoders.
    RejectedLimit,
    /// Input began with JPEG magic bytes (`0xFF 0xD8`) but failed decoding due
    /// to malformed/corrupt data or allocation failure.
    DecodeError,
}

impl FastJpegOutcome {
    pub fn into_decoded(self) -> Option<FastDecodedImage> {
        match self {
            Self::Decoded(img) => Some(img),
            _ => None,
        }
    }
}

/// Computes aspect-preserving `(dst_w, dst_h)` that fits within `(max_w, max_h)`
/// without upscaling smaller images.
pub fn fit_within_bounds(orig_w: u32, orig_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if orig_w == 0 || orig_h == 0 || max_w == 0 || max_h == 0 {
        return (0, 0);
    }
    if orig_w <= max_w && orig_h <= max_h {
        return (orig_w, orig_h);
    }
    let scale = (f64::from(max_w) / f64::from(orig_w)).min(f64::from(max_h) / f64::from(orig_h));
    let dst_w = (f64::from(orig_w) * scale)
        .round()
        .clamp(1.0, f64::from(max_w)) as u32;
    let dst_h = (f64::from(orig_h) * scale)
        .round()
        .clamp(1.0, f64::from(max_h)) as u32;
    (dst_w, dst_h)
}

/// Selects the fastest `zune_jpeg::JpegScale` (`1/8`, `2/8`, `3/8`) whose
/// reduced dimensions cover `(target_w, target_h)`, or `None` for full 1:1.
///
/// Benchmarked on x86_64 AVX2: `Eighth`, `Quarter`, and `ThreeEighths` reduce
/// both decode latency and output RAM (7x-64x), whereas `Half`..`SevenEighths`
/// use scalar IDCT paths in `zune-jpeg` that are slower than full AVX2 8x8
/// IDCT, so larger targets decode at full 1:1 AVX2 and downscale via our
/// SIMD/parallel `resize_4ch_bilinear`.
pub fn select_jpeg_scale(
    orig_w: u32,
    orig_h: u32,
    target_w: u32,
    target_h: u32,
) -> Option<JpegScale> {
    if orig_w == 0 || orig_h == 0 || target_w == 0 || target_h == 0 {
        return None;
    }
    if orig_w <= target_w && orig_h <= target_h {
        return None;
    }
    const CANDIDATES: [JpegScale; 3] = [
        JpegScale::Eighth,
        JpegScale::Quarter,
        JpegScale::ThreeEighths,
    ];
    let ow = u64::from(orig_w);
    let oh = u64::from(orig_h);
    let tw = u64::from(target_w);
    let th = u64::from(target_h);
    for scale in CANDIDATES {
        let num = scale.numerator() as u64;
        let den = scale.denominator() as u64;
        let sw = ow.checked_mul(num)?.div_ceil(den);
        let sh = oh.checked_mul(num)?.div_ceil(den);
        if sw >= tw && sh >= th {
            return Some(scale);
        }
    }
    None
}

/// Swaps red and blue channels in-place on tightly packed 4-byte pixels
/// (`RGBA <-> BGRA`) using `std::simd::u8x16`.
pub fn swap_rb_4ch_in_place(buf: &mut [u8]) {
    let (chunks, tail) = buf.as_chunks_mut::<16>();
    for chunk in chunks {
        let v = u8x16::from_array(*chunk);
        let swapped = simd_swizzle!(v, [2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15]);
        *chunk = swapped.to_array();
    }
    for px in tail.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
}

/// Zero-copy chained reader over `(header, scan, [0xFF, 0xD9])` so parallel
/// `DRI`/`RST` workers never clone the compressed JPEG bitstream.
struct ChainedJpegSlice<'a> {
    header: &'a [u8],
    scan: &'a [u8],
    pos: usize,
}

impl<'a> ChainedJpegSlice<'a> {
    const EOI: [u8; 2] = [0xFF, 0xD9];

    #[inline]
    fn new(header: &'a [u8], scan: &'a [u8]) -> Self {
        Self {
            header,
            scan,
            pos: 0,
        }
    }

    #[inline]
    fn total_len(&self) -> usize {
        self.header
            .len()
            .saturating_add(self.scan.len())
            .saturating_add(Self::EOI.len())
    }

    #[inline]
    fn byte_at(&self, idx: usize) -> Option<u8> {
        let h_len = self.header.len();
        if idx < h_len {
            return Some(self.header[idx]);
        }
        let s_idx = idx - h_len;
        if s_idx < self.scan.len() {
            return Some(self.scan[s_idx]);
        }
        let e_idx = s_idx - self.scan.len();
        Self::EOI.get(e_idx).copied()
    }

    fn copy_at(&self, start: usize, dst: &mut [u8]) -> usize {
        let total = self.total_len();
        if start >= total || dst.is_empty() {
            return 0;
        }
        let mut cursor = start;
        let mut written = 0usize;
        let h_len = self.header.len();
        let s_end = h_len + self.scan.len();

        if cursor < h_len && written < dst.len() {
            let n = (h_len - cursor).min(dst.len() - written);
            dst[written..written + n].copy_from_slice(&self.header[cursor..cursor + n]);
            cursor += n;
            written += n;
        }
        if cursor >= h_len && cursor < s_end && written < dst.len() {
            let s_off = cursor - h_len;
            let n = (self.scan.len() - s_off).min(dst.len() - written);
            dst[written..written + n].copy_from_slice(&self.scan[s_off..s_off + n]);
            cursor += n;
            written += n;
        }
        if cursor >= s_end && written < dst.len() {
            let e_off = cursor - s_end;
            let n = (Self::EOI.len().saturating_sub(e_off)).min(dst.len() - written);
            dst[written..written + n].copy_from_slice(&Self::EOI[e_off..e_off + n]);
            written += n;
        }
        written
    }
}

impl ZByteReaderTrait for ChainedJpegSlice<'_> {
    #[inline]
    fn read_byte_no_error(&mut self) -> u8 {
        match self.byte_at(self.pos) {
            Some(b) => {
                self.pos += 1;
                b
            }
            None => 0,
        }
    }

    #[inline]
    fn read_exact_bytes(&mut self, buf: &mut [u8]) -> Result<(), ZByteIoError> {
        let avail = self.total_len().saturating_sub(self.pos);
        if avail < buf.len() {
            return Err(ZByteIoError::NotEnoughBytes(avail, buf.len()));
        }
        let n = self.copy_at(self.pos, buf);
        self.pos += n;
        Ok(())
    }

    #[inline]
    fn read_bytes(&mut self, buf: &mut [u8]) -> Result<usize, ZByteIoError> {
        let n = self.copy_at(self.pos, buf);
        self.pos += n;
        Ok(n)
    }

    #[inline]
    fn peek_bytes(&mut self, buf: &mut [u8]) -> Result<usize, ZByteIoError> {
        Ok(self.copy_at(self.pos, buf))
    }

    #[inline]
    fn peek_exact_bytes(&mut self, buf: &mut [u8]) -> Result<(), ZByteIoError> {
        let avail = self.total_len().saturating_sub(self.pos);
        if avail < buf.len() {
            return Err(ZByteIoError::NotEnoughBytes(avail, buf.len()));
        }
        let _ = self.copy_at(self.pos, buf);
        Ok(())
    }

    fn z_seek(&mut self, from: ZSeekFrom) -> Result<u64, ZByteIoError> {
        let total = self.total_len() as i128;
        let next = match from {
            ZSeekFrom::Start(off) => i128::from(off),
            ZSeekFrom::End(off) => total + i128::from(off),
            ZSeekFrom::Current(off) => (self.pos as i128) + i128::from(off),
        };
        if next < 0 {
            return Err(ZByteIoError::Generic("seek before start"));
        }
        let next_usize =
            usize::try_from(next).map_err(|_| ZByteIoError::Generic("seek overflow"))?;
        self.pos = next_usize;
        Ok(next as u64)
    }

    #[inline]
    fn is_eof(&mut self) -> Result<bool, ZByteIoError> {
        Ok(self.pos >= self.total_len())
    }

    #[inline]
    fn z_position(&mut self) -> Result<u64, ZByteIoError> {
        Ok(self.pos as u64)
    }

    fn read_remaining(&mut self, sink: &mut Vec<u8>) -> Result<usize, ZByteIoError> {
        let avail = self.total_len().saturating_sub(self.pos);
        if avail == 0 {
            return Ok(0);
        }
        let start_len = sink.len();
        sink.try_reserve_exact(avail)
            .map_err(|_| ZByteIoError::Generic("oom"))?;
        sink.resize(start_len + avail, 0);
        let n = self.copy_at(self.pos, &mut sink[start_len..]);
        self.pos += n;
        Ok(n)
    }
}

struct DriScanLayout {
    sos_data_start: usize,
    stripped_header: Vec<u8>,
    sof_height_offset: usize,
    orig_w: u32,
    orig_h: u32,
    h_max: u32,
    v_max: u32,
    dri: u32,
}

fn gcd_usize(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn lcm_usize(a: usize, b: usize) -> Option<usize> {
    if a == 0 || b == 0 {
        return None;
    }
    (a / gcd_usize(a, b)).checked_mul(b)
}

/// Inspects the first `SOS` header to determine how many components (`Ns`) are
/// carried in the first scan. Used to detect multi-scan non-interleaved
/// sequential JPEGs (where `zune-jpeg` allocates full-size `i32` coefficient
/// buffers even for `SOF0`/`SOF1`).
fn parse_first_sos_components(raw: &[u8]) -> Option<u8> {
    if raw.len() < 4 || raw[0] != 0xFF || raw[1] != 0xD8 {
        return None;
    }
    let limit = raw.len().min(MAX_JPEG_METADATA_BYTES + 65_536);
    let mut pos = 2usize;
    while pos < limit {
        if raw[pos] != 0xFF {
            return None;
        }
        while pos < limit && raw[pos] == 0xFF {
            pos += 1;
        }
        if pos >= limit {
            return None;
        }
        let marker = raw[pos];
        pos += 1;
        if marker == 0x01 {
            continue;
        }
        if marker == 0x00 || (0xD0..=0xD9).contains(&marker) {
            return None;
        }
        if pos + 2 > limit {
            return None;
        }
        let seg_len = usize::from(u16::from_be_bytes([raw[pos], raw[pos + 1]]));
        if seg_len < 2 || pos + seg_len > limit {
            return None;
        }
        if marker == 0xDA {
            let body = &raw[pos + 2..pos + seg_len];
            return body.first().copied();
        }
        pos += seg_len;
    }
    None
}

/// Parses baseline/extended-sequential JPEG headers up to the first `SOS` and
/// constructs a minimal stripped header (`SOI+DQT+DHT+DRI+SOF+APP0/14+SOS`)
/// for zero-copy parallel `DRI`/`RST` band decoding.
fn parse_dri_scan_layout(raw: &[u8]) -> Option<DriScanLayout> {
    if raw.len() < 4 || raw[0] != 0xFF || raw[1] != 0xD8 {
        return None;
    }
    let header_limit = raw.len().min(MAX_PARALLEL_HEADER_BYTES);
    let mut pos = 2usize;
    let mut dri: Option<u32> = None;
    let mut sof_info: Option<(usize, u32, u32, u8, u32, u32)> = None;

    let mut stripped = Vec::new();
    stripped.try_reserve(1024).ok()?;
    stripped.extend_from_slice(&[0xFF, 0xD8]);

    while pos < header_limit {
        if raw[pos] != 0xFF {
            return None;
        }
        while pos < header_limit && raw[pos] == 0xFF {
            pos += 1;
        }
        if pos >= header_limit {
            return None;
        }
        let marker = raw[pos];
        pos += 1;
        if marker == 0x01 {
            continue;
        }
        if marker == 0x00 || (0xD0..=0xD9).contains(&marker) {
            return None;
        }
        if pos + 2 > header_limit {
            return None;
        }
        let seg_len = usize::from(u16::from_be_bytes([raw[pos], raw[pos + 1]]));
        if seg_len < 2 || pos + seg_len > header_limit {
            return None;
        }
        let seg_bytes = &raw[pos..pos + seg_len];
        let body = &seg_bytes[2..];

        // Keep only decode-essential segments in the stripped per-worker header
        // (dropping large EXIF/XMP/ICC APP1..APP13 and COM segments).
        let keep_segment = matches!(
            marker,
            0xC0 | 0xC1 | 0xC4 | 0xDB | 0xDD | 0xE0 | 0xEE | 0xDA
        );
        let stripped_seg_start = stripped.len();
        if keep_segment {
            let needed = stripped
                .len()
                .checked_add(2)?
                .checked_add(seg_bytes.len())?;
            if needed > MAX_STRIPPED_HEADER_BYTES {
                return None;
            }
            stripped.try_reserve(2 + seg_bytes.len()).ok()?;
            stripped.push(0xFF);
            stripped.push(marker);
            stripped.extend_from_slice(seg_bytes);
        }

        match marker {
            // Baseline (SOF0) or extended sequential (SOF1) only.
            0xC0 | 0xC1 => {
                if sof_info.is_some() || body.len() < 6 {
                    return None;
                }
                let h = u32::from(u16::from_be_bytes([body[1], body[2]]));
                let w = u32::from(u16::from_be_bytes([body[3], body[4]]));
                let nf = body[5];
                if w == 0 || h == 0 || nf == 0 || body.len() != 6 + usize::from(nf) * 3 {
                    return None;
                }
                let mut h_max = 0u32;
                let mut v_max = 0u32;
                for c in 0..usize::from(nf) {
                    let hv = body[6 + c * 3 + 1];
                    let hc = u32::from(hv >> 4);
                    let vc = u32::from(hv & 0x0F);
                    if hc == 0 || vc == 0 || hc > 4 || vc > 4 {
                        return None;
                    }
                    h_max = h_max.max(hc);
                    v_max = v_max.max(vc);
                }
                // ITU T.81 §A.2.2: single-component non-interleaved scans
                // always use 1x1 (8x8) MCUs regardless of SOF H1/V1 factors.
                if nf == 1 {
                    h_max = 1;
                    v_max = 1;
                }
                // Offset of the 2-byte big-endian height field in `stripped`:
                // [0xFF, marker, len_hi, len_lo, precision, height_hi, height_lo].
                let sof_height_offset = stripped_seg_start + 5;
                sof_info = Some((sof_height_offset, w, h, nf, h_max, v_max));
            }
            // Reject progressive, lossless, arithmetic, hierarchical SOFs.
            0xC2 | 0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return None,
            // Define Restart Interval (DRI).
            0xDD => {
                if body.len() != 2 {
                    return None;
                }
                dri = Some(u32::from(u16::from_be_bytes([body[0], body[1]])));
            }
            // Start of Scan (SOS).
            0xDA => {
                let (sof_height_offset, orig_w, orig_h, nf, h_max, v_max) = sof_info?;
                let dri_val = dri.filter(|&v| v > 0)?;
                if body.len() != 1 + usize::from(nf) * 2 + 3 {
                    return None;
                }
                let ns = body[0];
                if ns != nf {
                    return None;
                }
                let tail = &body[body.len() - 3..];
                // Standard baseline full-spectrum scan: Ss=0, Se=63, Ah/Al=0.
                if tail != [0, 63, 0] {
                    return None;
                }
                let sos_data_start = pos + seg_len;
                return Some(DriScanLayout {
                    sos_data_start,
                    stripped_header: stripped,
                    sof_height_offset,
                    orig_w,
                    orig_h,
                    h_max,
                    v_max,
                    dri: dri_val,
                });
            }
            _ => {}
        }
        pos += seg_len;
    }
    None
}

/// Scans `scan` using `u8x16` SIMD for `0xFF` bytes, validates strict
/// `RST0..RST7` order and `EOI` (`0xFF 0xD9`), and extracts ONLY the O(1)
/// `(scan_start, scan_end)` byte ranges for `band_iv_bounds` (each entry is
/// `(iv_start, iv_end_exclusive)` covering `0..expected_intervals` contiguously).
fn find_band_scan_ranges_simd(
    scan: &[u8],
    expected_intervals: usize,
    band_iv_bounds: &[(usize, usize)],
) -> Option<Vec<(usize, usize)>> {
    if !(2..=MAX_PARALLEL_RESTART_INTERVALS).contains(&expected_intervals)
        || band_iv_bounds.is_empty()
        || scan.len() < expected_intervals.saturating_mul(2)
    {
        return None;
    }
    let mut ranges = Vec::new();
    ranges.try_reserve_exact(band_iv_bounds.len()).ok()?;

    let ff_splat = u8x16::splat(0xFF);
    let len = scan.len();
    let mut pos = 0usize;
    let mut rst_seen = 0usize;
    let mut band_idx = 0usize;
    let mut cur_band_start = 0usize;

    while pos < len {
        // Jump directly to next 0xFF byte 16 bytes at a time via SIMD bitmask.
        while pos + 16 <= len {
            let chunk = u8x16::from_slice(&scan[pos..pos + 16]);
            let mask = chunk.simd_eq(ff_splat).to_bitmask();
            if mask != 0 {
                pos += mask.trailing_zeros() as usize;
                break;
            }
            pos += 16;
        }
        if pos + 16 > len {
            while pos < len && scan[pos] != 0xFF {
                pos += 1;
            }
        }
        if pos >= len {
            return None;
        }

        let marker_start = pos;
        while pos < len && scan[pos] == 0xFF {
            pos += 1;
        }
        if pos >= len {
            return None;
        }
        let code = scan[pos];
        pos += 1;

        match code {
            // Byte-stuffed 0xFF inside entropy data.
            0x00 => continue,
            // Restart marker RST0..RST7 closes interval `rst_seen` and begins `rst_seen + 1`.
            0xD0..=0xD7 => {
                let expected_code = 0xD0 + (rst_seen % 8) as u8;
                if code != expected_code || rst_seen + 1 >= expected_intervals {
                    return None;
                }
                let next_iv = rst_seen + 1;
                if band_idx < band_iv_bounds.len() && next_iv == band_iv_bounds[band_idx].1 {
                    ranges.push((cur_band_start, marker_start));
                    cur_band_start = pos;
                    band_idx += 1;
                }
                rst_seen = next_iv;
            }
            // End of Image (EOI) closes the final interval `expected_intervals - 1`.
            0xD9 => {
                if rst_seen + 1 != expected_intervals || band_idx + 1 != band_iv_bounds.len() {
                    return None;
                }
                if band_iv_bounds[band_idx].1 != expected_intervals {
                    return None;
                }
                ranges.push((cur_band_start, marker_start));
                return Some(ranges);
            }
            // Unexpected marker (e.g., extra SOS/DNL/corrupt stream) -> fallback.
            _ => return None,
        }
    }
    None
}

fn decode_band_slice(
    stripped_header: &[u8],
    sof_h_off: usize,
    band_src_h: u32,
    scan_slice: &[u8],
    scale: Option<JpegScale>,
    band_opts: DecoderOptions,
    band_out: &mut [u8],
) -> bool {
    let mut header = Vec::new();
    if header.try_reserve_exact(stripped_header.len()).is_err() {
        return false;
    }
    header.extend_from_slice(stripped_header);
    let h_bytes = (band_src_h as u16).to_be_bytes();
    header[sof_h_off] = h_bytes[0];
    header[sof_h_off + 1] = h_bytes[1];

    let reader = ChainedJpegSlice::new(&header, scan_slice);
    let mut dec = JpegDecoder::new_with_options(reader, band_opts);
    if dec.decode_headers().is_err() {
        return false;
    }
    if let Some(s) = scale {
        dec.decode_scaled_into(s, band_out).is_ok()
    } else {
        dec.decode_into(band_out).is_ok()
    }
}

/// Attempts multi-core zero-copy parallel `DRI`/`RST` band decoding using
/// `zune-jpeg` across disjoint output row bands. Returns `None` on any
/// non-standard stream, tight budget, or band error so the caller falls back
/// cleanly to single-threaded decode.
#[allow(clippy::too_many_arguments)]
fn try_decode_jpeg_parallel_dri(
    raw: &[u8],
    orig_w: u32,
    orig_h: u32,
    scale: Option<JpegScale>,
    base_opts: DecoderOptions,
    out_cs: ColorSpace,
    out_w: u32,
    out_h: u32,
    out_bytes: usize,
    remaining_budget: u64,
) -> Option<Vec<u8>> {
    if u64::from(orig_w).saturating_mul(u64::from(orig_h)) < MIN_PARALLEL_JPEG_PIXELS {
        return None;
    }
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, MT_MAX_THREADS);
    if workers < 2 {
        return None;
    }

    let layout = parse_dri_scan_layout(raw)?;
    if layout.orig_w != orig_w || layout.orig_h != orig_h {
        return None;
    }
    // Keep parallel path bit-exact on vertical chroma boundaries (no cross-band
    // vertical fancy-upsampling seam). 4:4:4, 4:2:2, and grayscale have v_max==1.
    if layout.v_max != 1 {
        return None;
    }

    let mcu_w = layout.h_max.checked_mul(8)? as usize;
    let mcu_h = layout.v_max.checked_mul(8)? as usize;
    let mcus_per_row = (orig_w as usize).div_ceil(mcu_w);
    let mcu_rows = (orig_h as usize).div_ceil(mcu_h);
    let total_mcus = mcus_per_row.checked_mul(mcu_rows)?;
    let dri = layout.dri as usize;
    if dri == 0 || mcus_per_row == 0 || mcu_rows < 16 {
        return None;
    }

    // Require every band boundary to land on both x == 0 (exact MCU row) and
    // interval_idx % 8 == 0 (so internal markers start at RST0 with zero
    // bitstream rewriting).
    let (intervals_per_unit, rows_per_unit) = if dri.is_multiple_of(mcus_per_row) {
        (8usize, 8usize.checked_mul(dri / mcus_per_row)?)
    } else if mcus_per_row.is_multiple_of(dri) {
        let iv_per_row = mcus_per_row / dri;
        let step_iv = lcm_usize(8, iv_per_row)?;
        (step_iv, step_iv / iv_per_row)
    } else {
        return None;
    };

    let expected_intervals = total_mcus.div_ceil(dri);
    if expected_intervals > MAX_PARALLEL_RESTART_INTERVALS {
        return None;
    }
    let total_units = expected_intervals / intervals_per_unit;
    if total_units < 2 {
        return None;
    }

    let active_workers = workers.min(total_units);
    // Ensure per-worker stripped header copies fit within the remaining budget.
    let parallel_overhead =
        (layout.stripped_header.len() as u64).checked_mul(active_workers as u64)?;
    if parallel_overhead > remaining_budget {
        return None;
    }

    let units_per_band = total_units / active_workers;
    let extra_units = total_units % active_workers;

    struct BandPlan {
        iv_start: usize,
        iv_end: usize,
        band_src_h: u32,
        band_out_bytes: usize,
    }

    let row_bytes = (out_w as usize).checked_mul(4)?;
    let (scale_num, scale_den) = match scale {
        Some(s) => (s.numerator(), s.denominator()),
        None => (1usize, 1usize),
    };

    let mut plans = Vec::with_capacity(active_workers);
    let mut iv_bounds = Vec::with_capacity(active_workers);
    let mut y_src = 0usize;
    let mut total_out_h = 0usize;
    let mut total_out_bytes = 0usize;
    let mut iv_start = 0usize;

    // Distribute all `total_units` cleanly across exactly `active_workers`
    // bands, folding any final partial-unit intervals into the last band so
    // `plans.len() == active_workers <= MT_MAX_THREADS`.
    for band_idx in 0..active_workers {
        let is_last = band_idx + 1 == active_workers;
        let band_units = units_per_band + usize::from(band_idx < extra_units);
        let next_iv = if is_last {
            expected_intervals
        } else {
            let delta = band_units.checked_mul(intervals_per_unit)?;
            iv_start.checked_add(delta)?.min(expected_intervals)
        };
        if next_iv <= iv_start {
            return None;
        }
        let band_src_h = if is_last {
            (orig_h as usize).checked_sub(y_src)?
        } else {
            band_units.checked_mul(rows_per_unit)?.checked_mul(mcu_h)?
        };
        if band_src_h == 0 || band_src_h > usize::from(u16::MAX) {
            return None;
        }
        let band_out_h = band_src_h.checked_mul(scale_num)?.div_ceil(scale_den);
        let band_out_bytes = band_out_h.checked_mul(row_bytes)?;
        iv_bounds.push((iv_start, next_iv));
        plans.push(BandPlan {
            iv_start,
            iv_end: next_iv,
            band_src_h: band_src_h as u32,
            band_out_bytes,
        });
        y_src = y_src.checked_add(band_src_h)?;
        total_out_h = total_out_h.checked_add(band_out_h)?;
        total_out_bytes = total_out_bytes.checked_add(band_out_bytes)?;
        iv_start = next_iv;
    }

    if y_src != orig_h as usize
        || total_out_h != out_h as usize
        || total_out_bytes != out_bytes
        || plans.last().is_none_or(|p| p.iv_end != expected_intervals)
        || plans.first().is_none_or(|p| p.iv_start != 0)
    {
        return None;
    }

    let scan = &raw[layout.sos_data_start..];
    let scan_ranges = find_band_scan_ranges_simd(scan, expected_intervals, &iv_bounds)?;
    if scan_ranges.len() != plans.len() {
        return None;
    }

    let mut out = Vec::new();
    out.try_reserve_exact(out_bytes).ok()?;
    out.resize(out_bytes, 0);

    let band_opts = base_opts.jpeg_set_out_colorspace(out_cs);
    let stripped_header = layout.stripped_header.as_slice();
    let sof_h_off = layout.sof_height_offset;

    let all_ok = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(plans.len().saturating_sub(1));
        let mut remaining: &mut [u8] = &mut out;
        let mut first_task: Option<(u32, &[u8], &mut [u8])> = None;
        let mut inline_ok = true;

        for (idx, (plan, &(s_start, s_end))) in plans.iter().zip(scan_ranges.iter()).enumerate() {
            let (band_out, rest) = remaining.split_at_mut(plan.band_out_bytes);
            remaining = rest;
            let scan_slice = &scan[s_start..s_end];
            let band_src_h = plan.band_src_h;
            if idx == 0 {
                first_task = Some((band_src_h, scan_slice, band_out));
                continue;
            }
            match std::thread::Builder::new().spawn_scoped(scope, move || {
                decode_band_slice(
                    stripped_header,
                    sof_h_off,
                    band_src_h,
                    scan_slice,
                    scale,
                    band_opts,
                    band_out,
                )
            }) {
                Ok(handle) => handles.push(handle),
                Err(_) => {
                    // OS thread creation failed (EAGAIN/ENOMEM): abort parallel
                    // decode cleanly without panicking so the caller falls back
                    // to single-threaded zune-jpeg.
                    inline_ok = false;
                    break;
                }
            }
        }

        if let Some((band_src_h, scan_slice, band_out)) = first_task
            && !decode_band_slice(
                stripped_header,
                sof_h_off,
                band_src_h,
                scan_slice,
                scale,
                band_opts,
                band_out,
            )
        {
            inline_ok = false;
        }

        let mut ok = inline_ok && remaining.is_empty();
        for h in handles {
            match h.join() {
                Ok(true) => {}
                _ => ok = false,
            }
        }
        ok
    });

    if all_ok { Some(out) } else { None }
}

fn classify_zune_error(err: &DecodeErrors) -> FastJpegOutcome {
    match err {
        DecodeErrors::LargeDimensions(_) => FastJpegOutcome::RejectedLimit,
        DecodeErrors::Unsupported(_) => FastJpegOutcome::UnsupportedVariant,
        DecodeErrors::Format(msg) => {
            let lower = msg.to_ascii_lowercase();
            if lower.contains("limit")
                || lower.contains("max")
                || lower.contains("scan")
                || lower.contains("metadata")
                || lower.contains("too large")
                || lower.contains("exceed")
            {
                FastJpegOutcome::RejectedLimit
            } else {
                FastJpegOutcome::DecodeError
            }
        }
        DecodeErrors::FormatStatic(msg) => {
            let lower = msg.to_ascii_lowercase();
            if lower.contains("limit")
                || lower.contains("max")
                || lower.contains("scan")
                || lower.contains("metadata")
                || lower.contains("too large")
                || lower.contains("exceed")
            {
                FastJpegOutcome::RejectedLimit
            } else if lower.contains("lossless") {
                FastJpegOutcome::UnsupportedVariant
            } else {
                FastJpegOutcome::DecodeError
            }
        }
        _ => FastJpegOutcome::DecodeError,
    }
}

/// Attempts a fast pure-Rust DCT-scaled (and zero-copy parallel `DRI`/`RST`
/// when available) JPEG decode directly into `order`, computing the desired
/// minimum `(target_w, target_h)` from header dimensions `(orig_w, orig_h)` in
/// a single header-parse pass.
pub fn try_decode_jpeg_with_target<F>(
    raw: &[u8],
    order: PixelOrder,
    limits: FastDecodeLimits,
    choose_target: F,
) -> FastJpegOutcome
where
    F: FnOnce(u32, u32) -> (u32, u32),
{
    // Fast SOI magic check (0xFF 0xD8).
    if raw.len() < 2 || raw[0] != 0xFF || raw[1] != 0xD8 {
        return FastJpegOutcome::NotJpeg;
    }
    if limits.max_width == 0 || limits.max_height == 0 || limits.max_alloc_bytes < 4 {
        return FastJpegOutcome::RejectedLimit;
    }

    let base_opts = DecoderOptions::new_fast()
        .set_max_width(limits.max_width as usize)
        .set_max_height(limits.max_height as usize)
        .jpeg_set_max_scans(MAX_JPEG_SCANS)
        .jpeg_set_max_metadata_size(MAX_JPEG_METADATA_BYTES);

    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(raw), base_opts);
    if let Err(err) = decoder.decode_headers() {
        return classify_zune_error(&err);
    }

    let Some((ow_usize, oh_usize)) = decoder.dimensions() else {
        return FastJpegOutcome::DecodeError;
    };
    let (Ok(orig_w), Ok(orig_h)) = (u32::try_from(ow_usize), u32::try_from(oh_usize)) else {
        return FastJpegOutcome::RejectedLimit;
    };
    let Some(orig_pixels) = u64::from(orig_w).checked_mul(u64::from(orig_h)) else {
        return FastJpegOutcome::RejectedLimit;
    };
    if orig_w == 0 || orig_h == 0 {
        return FastJpegOutcome::DecodeError;
    }
    if orig_w > limits.max_width || orig_h > limits.max_height || orig_pixels > limits.max_pixels {
        return FastJpegOutcome::RejectedLimit;
    }

    let Some(info) = decoder.info() else {
        return FastJpegOutcome::DecodeError;
    };
    if info.sof.is_lossless() {
        return FastJpegOutcome::UnsupportedVariant;
    }
    let components = u64::from(info.components.max(1));

    // Choose the fastest zero-swizzle colorspace supported by zune-jpeg's
    // color_convert table (YCbCr->BGRA/RGBA uses AVX2 directly; Luma->RGBA
    // writes R=G=B=Y, A=255 which is identical in BGRA and RGBA).
    let Some(input_cs) = decoder.input_colorspace() else {
        return FastJpegOutcome::DecodeError;
    };
    let (out_cs, needs_rb_swap) = match input_cs {
        ColorSpace::YCbCr => (
            match order {
                PixelOrder::Bgra => ColorSpace::BGRA,
                PixelOrder::Rgba => ColorSpace::RGBA,
            },
            false,
        ),
        ColorSpace::Luma => (ColorSpace::RGBA, false),
        ColorSpace::CMYK | ColorSpace::YCCK => (ColorSpace::RGBA, order == PixelOrder::Bgra),
        _ => return FastJpegOutcome::UnsupportedVariant,
    };

    decoder.set_options(base_opts.jpeg_set_out_colorspace(out_cs));

    let (target_w, target_h) = choose_target(orig_w, orig_h);
    let scale = select_jpeg_scale(orig_w, orig_h, target_w, target_h);

    // Detect non-interleaved multi-scan sequential JPEGs (`Ns != Nf`), where
    // zune-jpeg allocates full MCU-rounded `i32` coefficient planes regardless
    // of scale.
    let first_sos_ns = parse_first_sos_components(raw);
    let is_multi_scan_sequential = info.sof.is_sequential_dct()
        && info.components > 1
        && first_sos_ns != Some(info.components);

    // Conservative MCU-rounded pixel count (max MCU dimension is 32x32).
    let Some(padded_orig_pixels) = u64::from(orig_w)
        .div_ceil(32)
        .checked_mul(32)
        .and_then(|pw| {
            u64::from(orig_h)
                .div_ceil(32)
                .checked_mul(32)
                .and_then(|ph| pw.checked_mul(ph))
        })
    else {
        return FastJpegOutcome::RejectedLimit;
    };

    let (out_w, out_h, buf_size, scaled_scratch) = if let Some(s) = scale {
        let (Some((sw_usize, sh_usize)), Some(sz)) = (
            decoder.scaled_dimensions(s),
            decoder.scaled_output_buffer_size(s),
        ) else {
            return FastJpegOutcome::DecodeError;
        };
        let (Ok(sw), Ok(sh)) = (u32::try_from(sw_usize), u32::try_from(sh_usize)) else {
            return FastJpegOutcome::RejectedLimit;
        };
        let Some(expected) = sw_usize
            .checked_mul(sh_usize)
            .and_then(|n| n.checked_mul(4))
        else {
            return FastJpegOutcome::RejectedLimit;
        };
        if sw == 0 || sh == 0 || sz != expected {
            return FastJpegOutcome::DecodeError;
        }
        let Some(scaled_planes) = u64::from(sw)
            .checked_mul(u64::from(sh))
            .and_then(|px| px.checked_mul(components))
            .and_then(|c| c.checked_mul(2))
        else {
            return FastJpegOutcome::RejectedLimit;
        };
        (sw, sh, sz, scaled_planes)
    } else {
        let Some(sz) = decoder.output_buffer_size() else {
            return FastJpegOutcome::DecodeError;
        };
        let Some(expected) = ow_usize
            .checked_mul(oh_usize)
            .and_then(|n| n.checked_mul(4))
        else {
            return FastJpegOutcome::RejectedLimit;
        };
        if sz != expected {
            return FastJpegOutcome::DecodeError;
        }
        (orig_w, orig_h, sz, 0u64)
    };

    let coeff_scratch = if !info.sof.is_sequential_dct() {
        // Progressive DCT allocates `i16` coefficients + `u64` nonzero bitmask
        // per 64-sample block across all components.
        let Some(i16_bytes) = padded_orig_pixels
            .checked_mul(components)
            .and_then(|c| c.checked_mul(2))
        else {
            return FastJpegOutcome::RejectedLimit;
        };
        let Some(nz_bytes) = (padded_orig_pixels / 64)
            .checked_mul(components)
            .and_then(|c| c.checked_mul(8))
        else {
            return FastJpegOutcome::RejectedLimit;
        };
        match i16_bytes.checked_add(nz_bytes) {
            Some(total) => total,
            None => return FastJpegOutcome::RejectedLimit,
        }
    } else if is_multi_scan_sequential {
        // Non-interleaved multi-scan baseline allocates `i32` coefficients.
        match padded_orig_pixels
            .checked_mul(components)
            .and_then(|c| c.checked_mul(4))
        {
            Some(total) => total,
            None => return FastJpegOutcome::RejectedLimit,
        }
    } else {
        0u64
    };

    let Some(total_budget) = (buf_size as u64)
        .checked_add(scaled_scratch)
        .and_then(|b| b.checked_add(coeff_scratch))
    else {
        return FastJpegOutcome::RejectedLimit;
    };
    if total_budget > limits.max_alloc_bytes {
        return FastJpegOutcome::RejectedLimit;
    }

    let remaining_budget = limits.max_alloc_bytes.saturating_sub(total_budget);
    let mut pixels = if let Some(parallel_buf) = try_decode_jpeg_parallel_dri(
        raw,
        orig_w,
        orig_h,
        scale,
        base_opts,
        out_cs,
        out_w,
        out_h,
        buf_size,
        remaining_budget,
    ) {
        parallel_buf
    } else {
        let mut buf = Vec::new();
        if buf.try_reserve_exact(buf_size).is_err() {
            return FastJpegOutcome::DecodeError;
        }
        buf.resize(buf_size, 0);
        let res = if let Some(s) = scale {
            decoder.decode_scaled_into(s, &mut buf)
        } else {
            decoder.decode_into(&mut buf)
        };
        if let Err(err) = res {
            return classify_zune_error(&err);
        }
        buf
    };

    if needs_rb_swap {
        swap_rb_4ch_in_place(&mut pixels);
    }

    FastJpegOutcome::Decoded(FastDecodedImage {
        width: out_w,
        height: out_h,
        orig_width: orig_w,
        orig_height: orig_h,
        pixels,
        order,
    })
}

/// Attempts a fast pure-Rust DCT-scaled JPEG decode directly into `order`
/// (`BGRA` or `RGBA`) targeting at least `(target_w, target_h)`.
pub fn try_decode_jpeg(
    raw: &[u8],
    target_w: u32,
    target_h: u32,
    order: PixelOrder,
    limits: FastDecodeLimits,
) -> FastJpegOutcome {
    try_decode_jpeg_with_target(raw, order, limits, |_, _| (target_w, target_h))
}

/// Fast-decodes a JPEG and resizes it cleanly to fit within `(max_w, max_h)`
/// (preserving aspect ratio and original dimensions without upscaling).
pub fn try_decode_jpeg_fit(
    raw: &[u8],
    max_w: u32,
    max_h: u32,
    order: PixelOrder,
    limits: FastDecodeLimits,
) -> FastJpegOutcome {
    if max_w == 0 || max_h == 0 {
        return FastJpegOutcome::RejectedLimit;
    }
    let mut target_dims = (0u32, 0u32);
    let decoded = match try_decode_jpeg_with_target(raw, order, limits, |orig_w, orig_h| {
        target_dims = fit_within_bounds(orig_w, orig_h, max_w, max_h);
        target_dims
    }) {
        FastJpegOutcome::Decoded(img) => img,
        other => return other,
    };
    let (dst_w, dst_h) = target_dims;
    if dst_w == 0 || dst_h == 0 {
        return FastJpegOutcome::DecodeError;
    }
    if decoded.width == dst_w && decoded.height == dst_h {
        return FastJpegOutcome::Decoded(decoded);
    }
    // JPEG output is always fully opaque (alpha = 255).
    let Some(resized) = resize_4ch_bilinear(
        &decoded.pixels,
        decoded.width,
        decoded.height,
        dst_w,
        dst_h,
        true,
    ) else {
        return FastJpegOutcome::DecodeError;
    };
    FastJpegOutcome::Decoded(FastDecodedImage {
        width: dst_w,
        height: dst_h,
        orig_width: decoded.orig_width,
        orig_height: decoded.orig_height,
        pixels: resized,
        order,
    })
}

#[derive(Clone, Copy)]
struct BilinearTap {
    off0: usize,
    off1: usize,
    /// Fixed-point weight in `0..=256`.
    w1: u32,
}

fn build_axis_lut(src_len: u32, dst_len: u32, stride: usize) -> Option<Vec<BilinearTap>> {
    let mut lut = Vec::new();
    lut.try_reserve_exact(dst_len as usize).ok()?;
    let max_idx = (src_len - 1) as usize;
    let max_f = max_idx as f64;
    let ratio = f64::from(src_len) / f64::from(dst_len);
    for i in 0..dst_len {
        let coord = ((f64::from(i) + 0.5) * ratio - 0.5).clamp(0.0, max_f);
        let i0 = (coord.floor() as usize).min(max_idx);
        let i1 = (i0 + 1).min(max_idx);
        let frac = ((coord - i0 as f64) * 256.0 + 0.5).clamp(0.0, 256.0) as u32;
        lut.push(BilinearTap {
            off0: i0 * stride,
            off1: i1 * stride,
            w1: frac,
        });
    }
    Some(lut)
}

/// Blends four 4-channel pixels (`BGRA` or `RGBA`) with fixed-point weights
/// summing to `65536` (`wx * wy` where `wx, wy in 0..=256`), using `u32x4`
/// SIMD for opaque pixels and premultiplied alpha-weighted averaging for
/// translucent pixels (preventing dark fringe halos).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn blend_4ch_fixed(
    c00: [u8; 4],
    c10: [u8; 4],
    c01: [u8; 4],
    c11: [u8; 4],
    w00: u32,
    w10: u32,
    w01: u32,
    w11: u32,
    opaque: bool,
) -> [u8; 4] {
    if opaque || (c00[3] & c10[3] & c01[3] & c11[3]) == 255 {
        let v00 = u32x4::from_array([u32::from(c00[0]), u32::from(c00[1]), u32::from(c00[2]), 255]);
        let v10 = u32x4::from_array([u32::from(c10[0]), u32::from(c10[1]), u32::from(c10[2]), 255]);
        let v01 = u32x4::from_array([u32::from(c01[0]), u32::from(c01[1]), u32::from(c01[2]), 255]);
        let v11 = u32x4::from_array([u32::from(c11[0]), u32::from(c11[1]), u32::from(c11[2]), 255]);
        let sum = v00 * u32x4::splat(w00)
            + v10 * u32x4::splat(w10)
            + v01 * u32x4::splat(w01)
            + v11 * u32x4::splat(w11)
            + u32x4::splat(32_768);
        let shifted = sum >> u32x4::splat(16);
        let arr = shifted.to_array();
        return [arr[0] as u8, arr[1] as u8, arr[2] as u8, 255];
    }
    let wa00 = u64::from(w00) * u64::from(c00[3]);
    let wa10 = u64::from(w10) * u64::from(c10[3]);
    let wa01 = u64::from(w01) * u64::from(c01[3]);
    let wa11 = u64::from(w11) * u64::from(c11[3]);
    let a_sum = wa00 + wa10 + wa01 + wa11;
    if a_sum == 0 {
        return [0, 0, 0, 0];
    }
    let half = a_sum / 2;
    let ch0 = ((u64::from(c00[0]) * wa00
        + u64::from(c10[0]) * wa10
        + u64::from(c01[0]) * wa01
        + u64::from(c11[0]) * wa11
        + half)
        / a_sum) as u8;
    let ch1 = ((u64::from(c00[1]) * wa00
        + u64::from(c10[1]) * wa10
        + u64::from(c01[1]) * wa01
        + u64::from(c11[1]) * wa11
        + half)
        / a_sum) as u8;
    let ch2 = ((u64::from(c00[2]) * wa00
        + u64::from(c10[2]) * wa10
        + u64::from(c01[2]) * wa01
        + u64::from(c11[2]) * wa11
        + half)
        / a_sum) as u8;
    let a = ((a_sum + 32_768) >> 16).min(255) as u8;
    [ch0, ch1, ch2, a]
}

fn render_resize_band(
    src: &[u8],
    x_lut: &[BilinearTap],
    y_lut: &[BilinearTap],
    dst_band: &mut [u8],
    dst_row_bytes: usize,
    opaque: bool,
) {
    for (yt, dst_row) in y_lut.iter().zip(dst_band.chunks_exact_mut(dst_row_bytes)) {
        let wy1 = yt.w1;
        let wy0 = 256 - wy1;
        let row0 = &src[yt.off0..];
        let row1 = &src[yt.off1..];
        for (xt, out_px) in x_lut.iter().zip(dst_row.as_chunks_mut::<4>().0) {
            let wx1 = xt.w1;
            let wx0 = 256 - wx1;
            let o0 = xt.off0;
            let o1 = xt.off1;
            let c00 = [row0[o0], row0[o0 + 1], row0[o0 + 2], row0[o0 + 3]];
            let c10 = [row0[o1], row0[o1 + 1], row0[o1 + 2], row0[o1 + 3]];
            let c01 = [row1[o0], row1[o0 + 1], row1[o0 + 2], row1[o0 + 3]];
            let c11 = [row1[o1], row1[o1 + 1], row1[o1 + 2], row1[o1 + 3]];
            *out_px = blend_4ch_fixed(
                c00,
                c10,
                c01,
                c11,
                wx0 * wy0,
                wx1 * wy0,
                wx0 * wy1,
                wx1 * wy1,
                opaque,
            );
        }
    }
}

/// Fast 2x box-halving pass along any axis exceeding 2x the target size,
/// preventing aliasing / dropped 1px strokes when downscaling >2x.
fn box_halve_4ch(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    halve_x: bool,
    halve_y: bool,
    opaque: bool,
) -> Option<(Vec<u8>, u32, u32)> {
    let dst_w = if halve_x { (src_w / 2).max(1) } else { src_w };
    let dst_h = if halve_y { (src_h / 2).max(1) } else { src_h };
    let src_row_bytes = (src_w as usize).checked_mul(4)?;
    let dst_row_bytes = (dst_w as usize).checked_mul(4)?;
    let dst_len = dst_row_bytes.checked_mul(dst_h as usize)?;

    let mut out = Vec::new();
    out.try_reserve_exact(dst_len).ok()?;
    out.resize(dst_len, 0);

    let max_x = (src_w - 1) as usize;
    let max_y = (src_h - 1) as usize;

    let render_band = |y_start: usize, band_out: &mut [u8]| {
        for (dy, dst_row) in band_out.chunks_exact_mut(dst_row_bytes).enumerate() {
            let y = y_start + dy;
            let sy0 = if halve_y { y * 2 } else { y };
            let sy1 = if halve_y { (sy0 + 1).min(max_y) } else { sy0 };
            let row0 = &src[sy0 * src_row_bytes..];
            let row1 = &src[sy1 * src_row_bytes..];
            for (x, out_px) in dst_row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let sx0 = if halve_x { x * 2 } else { x };
                let sx1 = if halve_x { (sx0 + 1).min(max_x) } else { sx0 };
                let o0 = sx0 * 4;
                let o1 = sx1 * 4;
                let c00 = [row0[o0], row0[o0 + 1], row0[o0 + 2], row0[o0 + 3]];
                let c10 = [row0[o1], row0[o1 + 1], row0[o1 + 2], row0[o1 + 3]];
                let c01 = [row1[o0], row1[o0 + 1], row1[o0 + 2], row1[o0 + 3]];
                let c11 = [row1[o1], row1[o1 + 1], row1[o1 + 2], row1[o1 + 3]];
                *out_px =
                    blend_4ch_fixed(c00, c10, c01, c11, 16_384, 16_384, 16_384, 16_384, opaque);
            }
        }
    };

    let dst_pixels = (dst_w as usize).checked_mul(dst_h as usize)?;
    let workers = if dst_h >= MT_MIN_ROWS && dst_pixels >= MT_MIN_PIXELS {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .clamp(1, MT_MAX_THREADS)
    } else {
        1
    };

    if workers <= 1 {
        render_band(0, &mut out);
    } else {
        let rows_per_band = (dst_h as usize).div_ceil(workers);
        let bytes_per_band = rows_per_band.checked_mul(dst_row_bytes)?;
        let mut fallback_band: Option<usize> = None;
        std::thread::scope(|scope| {
            let mut first: Option<(usize, &mut [u8])> = None;
            for (band_idx, band_out) in out.chunks_mut(bytes_per_band).enumerate() {
                let y_start = band_idx * rows_per_band;
                if band_idx == 0 {
                    first = Some((y_start, band_out));
                    continue;
                }
                if std::thread::Builder::new()
                    .spawn_scoped(scope, move || render_band(y_start, band_out))
                    .is_err()
                {
                    fallback_band = Some(band_idx);
                    break;
                }
            }
            if let Some((y_start, band_out)) = first {
                render_band(y_start, band_out);
            }
        });
        if let Some(start_band) = fallback_band {
            let byte_off = start_band * bytes_per_band;
            render_band(start_band * rows_per_band, &mut out[byte_off..]);
        }
    }

    Some((out, dst_w, dst_h))
}

/// Resizes a tightly packed 4-channel image (`BGRA` or `RGBA`) using a 2x
/// box-halving anti-aliasing pre-pass (when downscaling >2x), precomputed
/// horizontal/vertical LUTs, `u32x4` SIMD blending, premultiplied
/// alpha-weighted interpolation (when `opaque == false`), and non-panicking
/// `Builder::spawn_scoped` multi-threading for large canvases.
pub fn resize_4ch_bilinear(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    opaque: bool,
) -> Option<Vec<u8>> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return None;
    }
    let src_row_bytes = (src_w as usize).checked_mul(4)?;
    let src_expected = src_row_bytes.checked_mul(src_h as usize)?;
    if src.len() != src_expected {
        return None;
    }
    let dst_row_bytes = (dst_w as usize).checked_mul(4)?;
    let dst_len = dst_row_bytes.checked_mul(dst_h as usize)?;

    if src_w == dst_w && src_h == dst_h {
        let mut out = Vec::new();
        out.try_reserve_exact(dst_len).ok()?;
        out.extend_from_slice(src);
        return Some(out);
    }

    // Repeated 2x box-halving pre-pass whenever any axis exceeds 2x target
    // keeps >2x downscales anti-aliased (preserves 1px strokes and avoids moire).
    let mut owned_cur: Option<Vec<u8>> = None;
    let mut cur_w = src_w;
    let mut cur_h = src_h;
    while cur_w >= dst_w.saturating_mul(2) || cur_h >= dst_h.saturating_mul(2) {
        let halve_x = cur_w >= dst_w.saturating_mul(2);
        let halve_y = cur_h >= dst_h.saturating_mul(2);
        let cur_slice = owned_cur.as_deref().unwrap_or(src);
        let (next_buf, next_w, next_h) =
            box_halve_4ch(cur_slice, cur_w, cur_h, halve_x, halve_y, opaque)?;
        owned_cur = Some(next_buf);
        cur_w = next_w;
        cur_h = next_h;
    }

    if cur_w == dst_w
        && cur_h == dst_h
        && let Some(exact) = owned_cur
    {
        return Some(exact);
    }

    let cur_slice = owned_cur.as_deref().unwrap_or(src);
    let cur_row_bytes = (cur_w as usize).checked_mul(4)?;
    let x_lut = build_axis_lut(cur_w, dst_w, 4)?;
    let y_lut = build_axis_lut(cur_h, dst_h, cur_row_bytes)?;

    let mut out = Vec::new();
    out.try_reserve_exact(dst_len).ok()?;
    out.resize(dst_len, 0);

    let dst_pixels = (dst_w as usize).checked_mul(dst_h as usize)?;
    let workers = if dst_h >= MT_MIN_ROWS && dst_pixels >= MT_MIN_PIXELS {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .clamp(1, MT_MAX_THREADS)
    } else {
        1
    };

    if workers <= 1 {
        render_resize_band(cur_slice, &x_lut, &y_lut, &mut out, dst_row_bytes, opaque);
    } else {
        let rows_per_band = (dst_h as usize).div_ceil(workers);
        let bytes_per_band = rows_per_band.checked_mul(dst_row_bytes)?;
        let x_lut_ref = &x_lut;
        let mut fallback_band: Option<usize> = None;
        std::thread::scope(|scope| {
            let mut first: Option<(&[BilinearTap], &mut [u8])> = None;
            for (band_idx, band_out) in out.chunks_mut(bytes_per_band).enumerate() {
                let y_start = band_idx * rows_per_band;
                let band_rows = band_out.len() / dst_row_bytes;
                let y_slice = &y_lut[y_start..y_start + band_rows];
                if band_idx == 0 {
                    first = Some((y_slice, band_out));
                    continue;
                }
                if std::thread::Builder::new()
                    .spawn_scoped(scope, move || {
                        render_resize_band(
                            cur_slice,
                            x_lut_ref,
                            y_slice,
                            band_out,
                            dst_row_bytes,
                            opaque,
                        );
                    })
                    .is_err()
                {
                    fallback_band = Some(band_idx);
                    break;
                }
            }
            if let Some((y_slice, band_out)) = first {
                render_resize_band(
                    cur_slice,
                    x_lut_ref,
                    y_slice,
                    band_out,
                    dst_row_bytes,
                    opaque,
                );
            }
        });
        if let Some(start_band) = fallback_band {
            let y_start = start_band * rows_per_band;
            let byte_off = start_band * bytes_per_band;
            render_resize_band(
                cur_slice,
                &x_lut,
                &y_lut[y_start..],
                &mut out[byte_off..],
                dst_row_bytes,
                opaque,
            );
        }
    }

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn encode_rgb_jpeg(w: u32, h: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
        let mut img = image::RgbImage::new(w, h);
        for px in img.pixels_mut() {
            *px = image::Rgb([r, g, b]);
        }
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Jpeg)
            .expect("encode rgb jpeg");
        out
    }

    fn encode_luma_jpeg(w: u32, h: u32, y: u8) -> Vec<u8> {
        let mut img = image::GrayImage::new(w, h);
        for px in img.pixels_mut() {
            *px = image::Luma([y]);
        }
        let mut out = Vec::new();
        image::DynamicImage::ImageLuma8(img)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Jpeg)
            .expect("encode luma jpeg");
        out
    }

    fn extract_luma_jpeg_parts(raw: &[u8]) -> (Vec<u8>, usize, usize, Vec<u8>) {
        let mut pos = 2usize;
        let mut sof_h_off = None;
        let mut sos_start = None;
        let mut sos_data_start = None;
        while pos + 4 <= raw.len() {
            assert_eq!(raw[pos], 0xFF);
            let m = raw[pos + 1];
            let seg_len = usize::from(u16::from_be_bytes([raw[pos + 2], raw[pos + 3]]));
            if m == 0xC0 || m == 0xC1 {
                sof_h_off = Some(pos + 5);
            } else if m == 0xDA {
                sos_start = Some(pos);
                sos_data_start = Some(pos + 2 + seg_len);
                break;
            }
            pos += 2 + seg_len;
        }
        let sof_h_off = sof_h_off.expect("SOF0");
        let sos_start = sos_start.expect("SOS");
        let sos_data_start = sos_data_start.expect("SOS data");
        assert!(raw.ends_with(&[0xFF, 0xD9]));
        let scan = raw[sos_data_start..raw.len() - 2].to_vec();
        (raw[..sos_data_start].to_vec(), sof_h_off, sos_start, scan)
    }

    /// Builds a valid multi-row grayscale JPEG with `DRI` where each MCU row
    /// has a distinct luma value (`row_luma(row_idx)`), catching band swaps,
    /// row shifts, partial final MCU rows (`total_height`), and custom `dri`.
    fn build_non_uniform_dri_luma_jpeg(
        width: u32,
        total_height: u32,
        rows_per_interval: u32,
    ) -> Vec<u8> {
        let mcu_rows = total_height.div_ceil(8);
        assert!(mcu_rows.is_multiple_of(rows_per_interval));
        let intervals = mcu_rows / rows_per_interval;

        // Encode 1st block to grab shared DQT/DHT/SOF/SOS headers.
        let template_h = rows_per_interval * 8;
        let first = encode_luma_jpeg(width, template_h, 24);
        let (header_all, sof_h_off, sos_start, _) = extract_luma_jpeg_parts(&first);

        let mcus_per_row = width.div_ceil(8);
        let dri = (mcus_per_row * rows_per_interval) as u16;
        let full_h = total_height as u16;

        let mut out = Vec::new();
        out.extend_from_slice(&header_all[..sos_start]);
        out[sof_h_off..sof_h_off + 2].copy_from_slice(&full_h.to_be_bytes());
        out.extend_from_slice(&[0xFF, 0xDD, 0x00, 0x04]);
        out.extend_from_slice(&dri.to_be_bytes());
        out.extend_from_slice(&header_all[sos_start..]);

        for iv in 0..intervals {
            if iv > 0 {
                let rst = 0xD0 + ((iv - 1) % 8) as u8;
                out.extend_from_slice(&[0xFF, rst]);
            }
            let luma = (24 + (iv * 7) % 200) as u8;
            let chunk_jpg = encode_luma_jpeg(width, template_h, luma);
            let (_, _, _, chunk_scan) = extract_luma_jpeg_parts(&chunk_jpg);
            out.extend_from_slice(&chunk_scan);
        }
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    }

    #[test]
    fn fit_within_bounds_preserves_aspect_without_upscaling() {
        assert_eq!(fit_within_bounds(5568, 3712, 1600, 1600), (1600, 1067));
        assert_eq!(fit_within_bounds(3712, 5568, 1600, 1600), (1067, 1600));
        assert_eq!(fit_within_bounds(800, 600, 1600, 1600), (800, 600));
        assert_eq!(fit_within_bounds(4000, 2000, 1600, 1000), (1600, 800));
    }

    #[test]
    fn select_jpeg_scale_picks_smallest_covering_ratio() {
        assert_eq!(
            select_jpeg_scale(5568, 3712, 1600, 1067),
            Some(JpegScale::ThreeEighths)
        );
        assert_eq!(
            select_jpeg_scale(5568, 3712, 600, 400),
            Some(JpegScale::Eighth)
        );
        assert_eq!(
            select_jpeg_scale(5568, 3712, 1300, 900),
            Some(JpegScale::Quarter)
        );
        assert_eq!(select_jpeg_scale(1600, 1000, 1600, 1000), None);
        assert_eq!(select_jpeg_scale(1600, 1000, 0, 1000), None);
    }

    #[test]
    fn swap_rb_4ch_in_place_handles_simd_and_tail_lengths() {
        for pixels in [0usize, 1, 3, 4, 5, 15, 16, 17, 64] {
            let mut buf = Vec::with_capacity(pixels * 4);
            let mut expected = Vec::with_capacity(pixels * 4);
            for i in 0..pixels {
                let r = (i * 7 % 256) as u8;
                let g = (i * 13 % 256) as u8;
                let b = (i * 29 % 256) as u8;
                let a = (200 + i % 56) as u8;
                buf.extend_from_slice(&[r, g, b, a]);
                expected.extend_from_slice(&[b, g, r, a]);
            }
            swap_rb_4ch_in_place(&mut buf);
            assert_eq!(buf, expected, "mismatch at pixels={pixels}");
        }
    }

    #[test]
    fn try_decode_jpeg_scales_down_and_preserves_orig_dims_and_channel_order() {
        let raw = encode_rgb_jpeg(640, 480, 220, 110, 40);
        let decoded_bgra = try_decode_jpeg(
            &raw,
            160,
            120,
            PixelOrder::Bgra,
            FastDecodeLimits::default(),
        )
        .into_decoded()
        .expect("scaled bgra jpeg decode");
        assert_eq!(decoded_bgra.orig_width, 640);
        assert_eq!(decoded_bgra.orig_height, 480);
        assert_eq!(decoded_bgra.width, 160);
        assert_eq!(decoded_bgra.height, 120);
        assert_eq!(decoded_bgra.pixels.len(), 160 * 120 * 4);
        let px = &decoded_bgra.pixels[0..4];
        assert!((px[0] as i16 - 40).abs() <= 6, "B channel wrong: {px:?}");
        assert!((px[1] as i16 - 110).abs() <= 6, "G channel wrong: {px:?}");
        assert!((px[2] as i16 - 220).abs() <= 6, "R channel wrong: {px:?}");
        assert_eq!(px[3], 255);

        let decoded_rgba = try_decode_jpeg(
            &raw,
            160,
            120,
            PixelOrder::Rgba,
            FastDecodeLimits::default(),
        )
        .into_decoded()
        .expect("scaled rgba jpeg decode");
        let rpx = &decoded_rgba.pixels[0..4];
        assert!((rpx[0] as i16 - 220).abs() <= 6, "R channel wrong: {rpx:?}");
        assert!((rpx[1] as i16 - 110).abs() <= 6, "G channel wrong: {rpx:?}");
        assert!((rpx[2] as i16 - 40).abs() <= 6, "B channel wrong: {rpx:?}");
        assert_eq!(rpx[3], 255);
    }

    #[test]
    fn try_decode_jpeg_classifies_not_jpeg_rejected_limit_and_corrupt_distinctly() {
        let luma = encode_luma_jpeg(320, 240, 180);
        let dec = try_decode_jpeg(
            &luma,
            120,
            90,
            PixelOrder::Bgra,
            FastDecodeLimits::default(),
        )
        .into_decoded()
        .expect("grayscale jpeg decode");
        assert_eq!((dec.width, dec.height), (120, 90));
        assert_eq!((dec.orig_width, dec.orig_height), (320, 240));
        let px = &dec.pixels[0..4];
        assert!((px[0] as i16 - 180).abs() <= 4);
        assert_eq!(px[0], px[1]);
        assert_eq!(px[1], px[2]);
        assert_eq!(px[3], 255);

        // Non-JPEG returns NotJpeg (eligible for PNG/WebP/etc. fallback).
        assert_eq!(
            try_decode_jpeg(
                b"\x89PNG\r\n\x1a\nnot a jpeg",
                100,
                100,
                PixelOrder::Bgra,
                FastDecodeLimits::default(),
            ),
            FastJpegOutcome::NotJpeg
        );

        // Oversized dimensions return RejectedLimit (must NOT fall back).
        let strict = FastDecodeLimits {
            max_width: 200,
            max_height: 200,
            max_pixels: 40_000,
            max_alloc_bytes: 160_000,
        };
        assert_eq!(
            try_decode_jpeg(&luma, 100, 100, PixelOrder::Bgra, strict),
            FastJpegOutcome::RejectedLimit
        );

        // Corrupt JPEG returns DecodeError (must NOT go to C++ translators).
        assert_eq!(
            try_decode_jpeg(
                &[0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x02],
                100,
                100,
                PixelOrder::Bgra,
                FastDecodeLimits::default(),
            ),
            FastJpegOutcome::DecodeError
        );
    }

    #[test]
    fn try_decode_jpeg_fit_produces_exact_fitted_dimensions() {
        let raw = encode_rgb_jpeg(640, 480, 50, 150, 230);
        let fitted = try_decode_jpeg_fit(
            &raw,
            200,
            200,
            PixelOrder::Bgra,
            FastDecodeLimits::default(),
        )
        .into_decoded()
        .expect("fit jpeg");
        assert_eq!((fitted.orig_width, fitted.orig_height), (640, 480));
        assert_eq!((fitted.width, fitted.height), (200, 150));
        assert_eq!(fitted.pixels.len(), 200 * 150 * 4);
        let px = &fitted.pixels[0..4];
        assert!((px[0] as i16 - 230).abs() <= 6);
        assert!((px[1] as i16 - 150).abs() <= 6);
        assert!((px[2] as i16 - 50).abs() <= 6);
        assert_eq!(px[3], 255);
    }

    #[test]
    fn find_band_scan_ranges_simd_handles_stuffing_fill_bytes_and_rejects_bad_order() {
        // 3 intervals split into 2 bands: [0..1), [1..3).
        let mut scan = vec![0x11; 20];
        scan.extend_from_slice(&[0xFF, 0x00, 0x22, 0xFF, 0xFF, 0xD0]); // stuffed + fill + RST0
        let iv1_start = scan.len();
        scan.extend_from_slice(&[0x33; 18]);
        let iv1_end = scan.len();
        scan.extend_from_slice(&[0xFF, 0xD1]); // RST1
        scan.extend_from_slice(&[0x44; 5]);
        let iv2_end = scan.len();
        scan.extend_from_slice(&[0xFF, 0xD9]); // EOI

        let ranges =
            find_band_scan_ranges_simd(&scan, 3, &[(0, 1), (1, 3)]).expect("valid 2 bands");
        assert_eq!(ranges, vec![(0, 23), (iv1_start, iv2_end)]);

        // Out-of-order RST (RST2 instead of RST1) must be rejected cleanly.
        let mut bad = scan.clone();
        bad[iv1_end + 1] = 0xD2;
        assert!(find_band_scan_ranges_simd(&bad, 3, &[(0, 1), (1, 3)]).is_none());

        // Truncated (no EOI) must be rejected cleanly.
        assert!(
            find_band_scan_ranges_simd(&scan[..scan.len() - 2], 3, &[(0, 1), (1, 3)]).is_none()
        );

        // Short scan cannot satisfy huge expected_intervals (zero-data bomb guard).
        assert!(
            find_band_scan_ranges_simd(&scan, 50_000, &[(0, 25_000), (25_000, 50_000)]).is_none()
        );
    }

    #[test]
    fn parallel_dri_decode_non_uniform_and_partial_final_row_matches_single_thread_bit_exact() {
        // Non-uniform rows (each row/interval has distinct luma) + partial final
        // MCU row (515 = 64*8 + 3) + multi-row DRI (2 rows/interval) tests.
        for &(w, h, rows_per_iv) in &[(512u32, 512u32, 1u32), (512, 515, 1), (512, 512, 2)] {
            let raw = build_non_uniform_dri_luma_jpeg(w, h, rows_per_iv);
            let layout = parse_dri_scan_layout(&raw).expect("parse DRI layout");
            assert_eq!((layout.orig_w, layout.orig_h), (w, h));

            for (target_w, target_h, expected_scale) in [
                (w, h, None),
                (192, 192, Some(JpegScale::ThreeEighths)),
                (128, 128, Some(JpegScale::Quarter)),
            ] {
                let opts = DecoderOptions::new_fast().jpeg_set_out_colorspace(ColorSpace::RGBA);
                let mut single = JpegDecoder::new_with_options(ZCursor::new(&raw), opts);
                single.decode_headers().unwrap();
                let (out_w, out_h, expected_px) = if let Some(s) = expected_scale {
                    let (sw, sh) = single.scaled_dimensions(s).unwrap();
                    let sz = single.scaled_output_buffer_size(s).unwrap();
                    let mut b = vec![0u8; sz];
                    single.decode_scaled_into(s, &mut b).unwrap();
                    (sw as u32, sh as u32, b)
                } else {
                    let sz = single.output_buffer_size().unwrap();
                    let mut b = vec![0u8; sz];
                    single.decode_into(&mut b).unwrap();
                    (w, h, b)
                };

                let fast = try_decode_jpeg(
                    &raw,
                    target_w,
                    target_h,
                    PixelOrder::Bgra,
                    FastDecodeLimits::default(),
                )
                .into_decoded()
                .expect("parallel DRI decode");
                assert_eq!((fast.width, fast.height), (out_w, out_h));
                assert_eq!(
                    fast.pixels, expected_px,
                    "bit-exact mismatch for {w}x{h} rows_per_iv={rows_per_iv} scale={expected_scale:?}"
                );
            }
        }
    }

    #[test]
    fn resize_4ch_bilinear_preserves_transparent_edges_1px_strokes_and_mt_stitching() {
        // 1. Transparent edge: no dark fringe halo.
        let mut src = Vec::with_capacity(4 * 2 * 4);
        for _y in 0..2 {
            src.extend_from_slice(&[255, 255, 255, 255]);
            src.extend_from_slice(&[255, 255, 255, 255]);
            src.extend_from_slice(&[0, 0, 0, 0]);
            src.extend_from_slice(&[0, 0, 0, 0]);
        }
        let out = resize_4ch_bilinear(&src, 4, 2, 3, 2, false).expect("resize transparent");
        let mid = &out[4..8];
        assert!(
            mid[0] >= 250 && mid[1] >= 250 && mid[2] >= 250,
            "dark halo: {mid:?}"
        );
        assert!(mid[3] > 60 && mid[3] < 200, "unexpected alpha: {mid:?}");

        // 2. >2x downscale (8x): a 1px white horizontal line on black canvas must
        // survive via the 2x box-halving anti-aliasing pre-pass (non-zero ink).
        let (lw, lh) = (64u32, 64u32);
        let mut line_img = vec![0u8; (lw * lh * 4) as usize];
        for px in line_img.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        let y_line = 27usize; // odd row that pure point/2x2 bilinear at 8x would skip!
        for x in 0..lw as usize {
            let i = (y_line * lw as usize + x) * 4;
            line_img[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
        let down8 = resize_4ch_bilinear(&line_img, lw, lh, 8, 8, true).expect("8x downscale");
        let max_luma = down8
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[0])
            .max()
            .unwrap_or(0);
        assert!(
            max_luma >= 20,
            "1px stroke vanished during 8x downscale: max_luma={max_luma}"
        );

        // 3. Multi-threaded path (>= 512x512): zero seam discontinuity across bands.
        let (sw, sh) = (640u32, 640u32);
        let mut grad = Vec::with_capacity((sw * sh * 4) as usize);
        for y in 0..sh {
            for x in 0..sw {
                grad.extend_from_slice(&[
                    ((x * 255) / (sw - 1)) as u8,
                    ((y * 255) / (sh - 1)) as u8,
                    128,
                    255,
                ]);
            }
        }
        let resized = resize_4ch_bilinear(&grad, sw, sh, 512, 512, true).expect("mt resize");
        assert_eq!(resized.len(), 512 * 512 * 4);
        for y in 1..512u32 {
            let prev_g = resized[((y - 1) * 512 * 4 + 1) as usize];
            let curr_g = resized[(y * 512 * 4 + 1) as usize];
            assert!(
                curr_g >= prev_g && curr_g.saturating_sub(prev_g) <= 2,
                "row seam at y={y}: prev={prev_g} curr={curr_g}"
            );
        }
    }

    #[test]
    #[ignore]
    fn bench_real_jpeg_scales() {
        let Ok(path) = std::env::var("BENCH_JPEG") else {
            return;
        };
        let raw = std::fs::read(&path).expect("read BENCH_JPEG");
        let iters = 5usize;

        // Verify bit-exact parity of zero-copy parallel DRI decode vs single-threaded zune-jpeg.
        {
            let opts = DecoderOptions::new_fast().jpeg_set_out_colorspace(ColorSpace::BGRA);
            let mut single = JpegDecoder::new_with_options(ZCursor::new(&raw), opts);
            single.decode_headers().unwrap();
            let sz = single
                .scaled_output_buffer_size(JpegScale::ThreeEighths)
                .unwrap();
            let mut ref_buf = vec![0u8; sz];
            single
                .decode_scaled_into(JpegScale::ThreeEighths, &mut ref_buf)
                .unwrap();

            let par = try_decode_jpeg(
                &raw,
                1600,
                1067,
                PixelOrder::Bgra,
                FastDecodeLimits::default(),
            )
            .into_decoded()
            .expect("parallel real jpeg");
            assert_eq!(
                par.pixels, ref_buf,
                "parallel DRI output diverged from single-threaded zune-jpeg!"
            );
            eprintln!(
                "Bit-exact parity verified on real {}x{} -> {}x{} JPEG!",
                par.orig_width, par.orig_height, par.width, par.height
            );
        }

        // Old image::ImageReader + DynamicImage::thumbnail + to_rgba8 + scalar swizzle
        let t0 = std::time::Instant::now();
        for _ in 0..iters {
            let reader = image::ImageReader::new(Cursor::new(&raw))
                .with_guessed_format()
                .unwrap();
            let img = reader.decode().unwrap();
            let thumb = img.thumbnail(1600, 1600);
            let mut bgra = thumb.to_rgba8().into_raw();
            for px in bgra.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            std::hint::black_box(&bgra);
        }
        let old_ms = t0.elapsed().as_secs_f64() * 1000.0 / iters as f64;

        // New try_decode_jpeg_fit (zero-copy parallel DRI + SIMD/MT resize)
        let t1 = std::time::Instant::now();
        for _ in 0..iters {
            let out = try_decode_jpeg_fit(
                &raw,
                1600,
                1600,
                PixelOrder::Bgra,
                FastDecodeLimits::default(),
            )
            .into_decoded()
            .unwrap();
            std::hint::black_box(&out.pixels);
        }
        let fit_ms = t1.elapsed().as_secs_f64() * 1000.0 / iters as f64;
        eprintln!(
            "OLD image::decode+thumbnail: {:.2}ms | NEW try_decode_jpeg_fit: {:.2}ms ({:.2}x faster)",
            old_ms,
            fit_ms,
            old_ms / fit_ms
        );
    }
}

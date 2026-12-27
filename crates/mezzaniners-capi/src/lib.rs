//! Quarantined C ABI layer for `mezzaniners` (target SONAME `libmezzanine.so.0`).
//!
//! All `unsafe` code is isolated here with `catch_unwind` and null-pointer guards.

use std::ffi::c_char;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::slice;

use mezzaniners_core::ffv1::{self, Ffv1Chroma, Ffv1Coder, Ffv1Config};
use mezzaniners_core::prores::{self, ProResConfig, ProResProfile};
use mezzaniners_core::utvideo::{self, UtVideoConfig, UtVideoFormat, UtVideoPrediction};

static VERSION_C: &[u8] = concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes();

/// Status codes returned by C ABI functions.
pub const MEZZ_OK: i32 = 0;
pub const MEZZ_ERR_NULL: i32 = -1;
pub const MEZZ_ERR_INVALID_ARG: i32 = -2;
pub const MEZZ_ERR_ENCODE: i32 = -3;
pub const MEZZ_ERR_PANIC: i32 = -99;

/// Owned heap buffer returned across the C ABI.
/// Callers must free it using `mezzaniners_free_buffer`.
#[repr(C)]
pub struct MezzBuffer {
    pub data: *mut u8,
    pub len: usize,
    pub cap: usize,
    pub crc32: u32,
    pub fourcc: [u8; 4],
}

impl Default for MezzBuffer {
    fn default() -> Self {
        Self {
            data: std::ptr::null_mut(),
            len: 0,
            cap: 0,
            crc32: 0,
            fourcc: [0; 4],
        }
    }
}

fn write_vec_to_out(mut v: Vec<u8>, crc32: u32, fourcc: [u8; 4], out: *mut MezzBuffer) -> i32 {
    let len = v.len();
    let cap = v.capacity();
    let ptr = v.as_mut_ptr();
    std::mem::forget(v);
    unsafe {
        *out = MezzBuffer {
            data: ptr,
            len,
            cap,
            crc32,
            fourcc,
        };
    }
    MEZZ_OK
}

/// Returns the crate version as a null-terminated C string.
#[no_mangle]
pub extern "C" fn mezzaniners_version() -> *const c_char {
    VERSION_C.as_ptr().cast()
}

/// Frees a buffer previously allocated by a `mezzaniners_encode_*` function.
/// Safe to call with null pointers or zero-length buffers.
///
/// # Safety
/// `buf` must either be null or point to a `MezzBuffer` populated by this library.
#[no_mangle]
pub unsafe extern "C" fn mezzaniners_free_buffer(buf: *mut MezzBuffer) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if buf.is_null() {
            return;
        }
        let b = &mut *buf;
        if !b.data.is_null() && b.cap > 0 {
            let _ = Vec::from_raw_parts(b.data, b.len, b.cap);
        }
        *b = MezzBuffer::default();
    }));
}

/// Encodes a packed RGB24 (`has_alpha == 0`) or RGBA32 (`has_alpha != 0`) frame as UtVideo (`ULRG`/`ULRA`).
///
/// # Safety
/// `rgb_ptr` must be valid for `rgb_len` bytes, and `out` must be a valid writable pointer.
#[no_mangle]
pub unsafe extern "C" fn mezzaniners_encode_utvideo_rgb(
    rgb_ptr: *const u8,
    rgb_len: usize,
    width: u32,
    height: u32,
    has_alpha: i32,
    prediction: u8,
    slices: u8,
    out: *mut MezzBuffer,
) -> i32 {
    if rgb_ptr.is_null() || out.is_null() {
        return MEZZ_ERR_NULL;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let pred = match prediction {
            0 => UtVideoPrediction::None,
            1 => UtVideoPrediction::Left,
            3 => UtVideoPrediction::Median,
            _ => return MEZZ_ERR_INVALID_ARG,
        };
        let input = slice::from_raw_parts(rgb_ptr, rgb_len);
        let cfg = UtVideoConfig {
            format: if has_alpha != 0 {
                UtVideoFormat::Ulra
            } else {
                UtVideoFormat::Ulrg
            },
            prediction: pred,
            slices: slices.max(1),
        };
        match utvideo::encode_rgb_frame(input, width, height, has_alpha != 0, &cfg) {
            Ok(pkt) => {
                let crc = mezzaniners_core::bitstream::crc32_ieee(&pkt.data);
                write_vec_to_out(pkt.data, crc, pkt.fourcc, out)
            }
            Err(_) => MEZZ_ERR_ENCODE,
        }
    }))
    .unwrap_or(MEZZ_ERR_PANIC)
}

/// Encodes a planar YUV420p (`chroma == 0`) or YUV422p (`chroma == 1`) frame as UtVideo (`ULY0`/`ULY2`).
///
/// # Safety
/// Plane pointers must be valid for their declared lengths, and `out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn mezzaniners_encode_utvideo_yuv(
    y_ptr: *const u8,
    y_len: usize,
    u_ptr: *const u8,
    u_len: usize,
    v_ptr: *const u8,
    v_len: usize,
    width: u32,
    height: u32,
    format: u8,
    prediction: u8,
    slices: u8,
    out: *mut MezzBuffer,
) -> i32 {
    if y_ptr.is_null() || u_ptr.is_null() || v_ptr.is_null() || out.is_null() {
        return MEZZ_ERR_NULL;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let fmt = match format {
            0 => UtVideoFormat::Uly0,
            1 => UtVideoFormat::Uly2,
            _ => return MEZZ_ERR_INVALID_ARG,
        };
        let pred = match prediction {
            0 => UtVideoPrediction::None,
            1 => UtVideoPrediction::Left,
            3 => UtVideoPrediction::Median,
            _ => return MEZZ_ERR_INVALID_ARG,
        };
        let y = slice::from_raw_parts(y_ptr, y_len);
        let u = slice::from_raw_parts(u_ptr, u_len);
        let v = slice::from_raw_parts(v_ptr, v_len);
        let cfg = UtVideoConfig {
            format: fmt,
            prediction: pred,
            slices: slices.max(1),
        };
        match utvideo::encode_yuv_frame(y, u, v, width, height, fmt, &cfg) {
            Ok(pkt) => {
                let crc = mezzaniners_core::bitstream::crc32_ieee(&pkt.data);
                write_vec_to_out(pkt.data, crc, pkt.fourcc, out)
            }
            Err(_) => MEZZ_ERR_ENCODE,
        }
    }))
    .unwrap_or(MEZZ_ERR_PANIC)
}

/// Encodes a planar 8-bit YUV frame using the FFV1 v3 core encoder.
///
/// `chroma`: 0 = YUV420p, 1 = YUV422p, 2 = YUV444p.
/// `coder`: 0 = Golomb-Rice, 1 = RangeCoder.
///
/// # Safety
/// Plane pointers must be valid for their declared lengths, and `out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn mezzaniners_encode_ffv1_yuv(
    y_ptr: *const u8,
    y_len: usize,
    u_ptr: *const u8,
    u_len: usize,
    v_ptr: *const u8,
    v_len: usize,
    width: u32,
    height: u32,
    chroma: u8,
    coder: u8,
    num_h_slices: u8,
    num_v_slices: u8,
    out: *mut MezzBuffer,
) -> i32 {
    if y_ptr.is_null() || u_ptr.is_null() || v_ptr.is_null() || out.is_null() {
        return MEZZ_ERR_NULL;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let ch = match chroma {
            0 => Ffv1Chroma::Yuv420p,
            1 => Ffv1Chroma::Yuv422p,
            2 => Ffv1Chroma::Yuv444p,
            _ => return MEZZ_ERR_INVALID_ARG,
        };
        let cd = match coder {
            0 => Ffv1Coder::GolombRice,
            1 => Ffv1Coder::RangeDefault,
            _ => return MEZZ_ERR_INVALID_ARG,
        };
        let y = slice::from_raw_parts(y_ptr, y_len);
        let u = slice::from_raw_parts(u_ptr, u_len);
        let v = slice::from_raw_parts(v_ptr, v_len);
        let cfg = Ffv1Config {
            coder: cd,
            chroma: ch,
            num_h_slices: num_h_slices.max(1),
            num_v_slices: num_v_slices.max(1),
            crc_enabled: true,
        };
        match ffv1::encode_yuv_frame(y, u, v, width, height, &cfg) {
            Ok(frame) => write_vec_to_out(frame.data, frame.crc32, *b"FFV1", out),
            Err(_) => MEZZ_ERR_ENCODE,
        }
    }))
    .unwrap_or(MEZZ_ERR_PANIC)
}

/// Encodes a planar 8-bit YUV 4:2:2 frame as an Apple ProRes 422 `icpf` frame packet.
///
/// `profile`: 0 = Proxy (`apco`), 1 = LT (`apcs`), 2 = Standard (`apcn`), 3 = HQ (`apch`).
///
/// # Safety
/// Plane pointers must be valid for their declared lengths, and `out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn mezzaniners_encode_prores_yuv422(
    y_ptr: *const u8,
    y_len: usize,
    u_ptr: *const u8,
    u_len: usize,
    v_ptr: *const u8,
    v_len: usize,
    width: u32,
    height: u32,
    profile: u8,
    qscale: u8,
    out: *mut MezzBuffer,
) -> i32 {
    if y_ptr.is_null() || u_ptr.is_null() || v_ptr.is_null() || out.is_null() {
        return MEZZ_ERR_NULL;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let prof = match profile {
            0 => ProResProfile::Proxy,
            1 => ProResProfile::Lt,
            2 => ProResProfile::Standard,
            3 => ProResProfile::Hq,
            _ => return MEZZ_ERR_INVALID_ARG,
        };
        let y = slice::from_raw_parts(y_ptr, y_len);
        let u = slice::from_raw_parts(u_ptr, u_len);
        let v = slice::from_raw_parts(v_ptr, v_len);
        let cfg = ProResConfig {
            profile: prof,
            qscale: if qscale == 0 { None } else { Some(qscale) },
        };
        match prores::encode_yuv422_frame(y, u, v, width, height, &cfg) {
            Ok(frame) => {
                let crc = mezzaniners_core::bitstream::crc32_ieee(&frame.data);
                write_vec_to_out(frame.data, crc, frame.fourcc, out)
            }
            Err(_) => MEZZ_ERR_ENCODE,
        }
    }))
    .unwrap_or(MEZZ_ERR_PANIC)
}

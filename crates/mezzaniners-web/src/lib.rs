//! Zero-dependency WASM bindings for `mezzaniners` (`wasm32-unknown-unknown`).
//!
//! Encodes RGBA/RGB canvas frames using UtVideo (`ULRG`/`ULY0`), FFV1 v3 core,
//! and ProRes 422 core, returning byte size, CRC-32, and a byte-level header preview.

#![allow(clippy::missing_safety_doc)]

use std::slice;

use mezzaniners_core::bitstream::crc32_ieee;
use mezzaniners_core::ffv1::{self, Ffv1Chroma, Ffv1Coder, Ffv1Config};
use mezzaniners_core::prores::{self, ProResConfig, ProResProfile};
use mezzaniners_core::utvideo::{self, UtVideoConfig, UtVideoFormat, UtVideoPrediction};
use mezzaniners_core::{rgb24_to_yuv420p, rgb24_to_yuv422p};

/// Last encoded packet buffer kept inside WASM linear memory for inspection.
static mut LAST_PACKET: Vec<u8> = Vec::new();
static mut LAST_CRC: u32 = 0;
static mut LAST_FOURCC: [u8; 4] = [0; 4];

#[no_mangle]
pub extern "C" fn wasm_alloc(len: usize) -> *mut u8 {
    if len == 0 {
        return std::ptr::null_mut();
    }
    let mut buf = vec![0u8; len].into_boxed_slice();
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

#[no_mangle]
pub unsafe extern "C" fn wasm_free(ptr: *mut u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    let slice_ptr = std::ptr::slice_from_raw_parts_mut(ptr, len);
    let _ = Box::from_raw(slice_ptr);
}

/// Encodes an RGB24 frame with the selected codec.
///
/// `codec`:
/// - 0 = UtVideo `ULRG` (Left predictor)
/// - 1 = UtVideo `ULRG` (Median predictor)
/// - 2 = UtVideo `ULY0` (YUV420p, Left predictor)
/// - 3 = FFV1 v3 core (RangeCoder, YUV420p)
/// - 4 = FFV1 v3 core (Golomb-Rice, YUV420p)
/// - 5 = ProRes 422 Proxy (`apco`)
/// - 6 = ProRes 422 LT (`apcs`)
/// - 7 = ProRes 422 Standard (`apcn`)
/// - 8 = ProRes 422 HQ (`apch`)
///
/// Returns encoded packet byte length, or 0 on error.
#[no_mangle]
pub unsafe extern "C" fn wasm_encode_rgb24(
    rgb_ptr: *const u8,
    width: u32,
    height: u32,
    codec: u32,
) -> usize {
    if rgb_ptr.is_null() || width == 0 || height == 0 {
        return 0;
    }
    let expected = (width as usize).saturating_mul(height as usize).saturating_mul(3);
    let rgb = slice::from_raw_parts(rgb_ptr, expected);

    let (bytes, crc, fourcc) = match codec {
        0 => {
            let cfg = UtVideoConfig {
                format: UtVideoFormat::Ulrg,
                prediction: UtVideoPrediction::Left,
                slices: 1,
            };
            match utvideo::encode_rgb_frame(rgb, width, height, false, &cfg) {
                Ok(p) => {
                    let c = crc32_ieee(&p.data);
                    (p.data, c, p.fourcc)
                }
                Err(_) => return 0,
            }
        }
        1 => {
            let cfg = UtVideoConfig {
                format: UtVideoFormat::Ulrg,
                prediction: UtVideoPrediction::Median,
                slices: 1,
            };
            match utvideo::encode_rgb_frame(rgb, width, height, false, &cfg) {
                Ok(p) => {
                    let c = crc32_ieee(&p.data);
                    (p.data, c, p.fourcc)
                }
                Err(_) => return 0,
            }
        }
        2 => {
            let (y, u, v) = rgb24_to_yuv420p(rgb, width as usize, height as usize);
            let cfg = UtVideoConfig {
                format: UtVideoFormat::Uly0,
                prediction: UtVideoPrediction::Left,
                slices: 1,
            };
            match utvideo::encode_yuv_frame(&y, &u, &v, width, height, UtVideoFormat::Uly0, &cfg) {
                Ok(p) => {
                    let c = crc32_ieee(&p.data);
                    (p.data, c, p.fourcc)
                }
                Err(_) => return 0,
            }
        }
        3 | 4 => {
            let (y, u, v) = rgb24_to_yuv420p(rgb, width as usize, height as usize);
            let cfg = Ffv1Config {
                coder: if codec == 3 {
                    Ffv1Coder::RangeDefault
                } else {
                    Ffv1Coder::GolombRice
                },
                chroma: Ffv1Chroma::Yuv420p,
                num_h_slices: 2,
                num_v_slices: 2,
                crc_enabled: true,
            };
            match ffv1::encode_yuv_frame(&y, &u, &v, width, height, &cfg) {
                Ok(f) => (f.data, f.crc32, *b"FFV1"),
                Err(_) => return 0,
            }
        }
        5..=8 => {
            let (y, u, v) = rgb24_to_yuv422p(rgb, width as usize, height as usize);
            let profile = match codec {
                5 => ProResProfile::Proxy,
                6 => ProResProfile::Lt,
                7 => ProResProfile::Standard,
                _ => ProResProfile::Hq,
            };
            let cfg = ProResConfig {
                profile,
                qscale: None,
            };
            match prores::encode_yuv422_frame(&y, &u, &v, width, height, &cfg) {
                Ok(f) => {
                    let c = crc32_ieee(&f.data);
                    (f.data, c, f.fourcc)
                }
                Err(_) => return 0,
            }
        }
        _ => return 0,
    };

    let len = bytes.len();
    LAST_PACKET = bytes;
    LAST_CRC = crc;
    LAST_FOURCC = fourcc;
    len
}

#[no_mangle]
pub unsafe extern "C" fn wasm_last_packet_ptr() -> *const u8 {
    let p = std::ptr::addr_of!(LAST_PACKET);
    (*p).as_ptr()
}

#[no_mangle]
pub unsafe extern "C" fn wasm_last_packet_len() -> usize {
    let p = std::ptr::addr_of!(LAST_PACKET);
    (*p).len()
}

#[no_mangle]
pub unsafe extern "C" fn wasm_last_crc32() -> u32 {
    LAST_CRC
}

#[no_mangle]
pub unsafe extern "C" fn wasm_last_fourcc_u32() -> u32 {
    u32::from_le_bytes(LAST_FOURCC)
}

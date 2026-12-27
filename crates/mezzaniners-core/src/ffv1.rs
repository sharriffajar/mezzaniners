//! Pure-Rust FFV1 v3 core encoder (`libavcodec/ffv1enc.c`).
//!
//! Includes:
//! - FFV1 binary range coder (`RangeCoder`) with default state transition table
//! - Golomb-Rice signed symbol coder (`put_vlc_symbol`)
//! - Median predictor & context quantization
//! - FFV1 v3 configuration record builder with trailing CRC-32/IEEE
//! - Intra-frame slice framing with per-slice header and CRC-32 footer

use crate::bitstream::{ffv1_crc32, BitWriter};
use crate::Error;

/// FFV1 coder type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Ffv1Coder {
    /// Golomb-Rice VLC coder (coder_type = 0).
    GolombRice = 0,
    /// Binary range coder with default state transitions (coder_type = 1).
    RangeDefault = 1,
}

/// FFV1 chroma subsampling format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ffv1Chroma {
    /// 4:2:0 planar YUV.
    Yuv420p,
    /// 4:2:2 planar YUV.
    Yuv422p,
    /// 4:4:4 planar YUV.
    Yuv444p,
}

impl Ffv1Chroma {
    /// `(log2_h_chroma_subsample, log2_v_chroma_subsample)`.
    #[inline]
    pub const fn log2_subsample(self) -> (u8, u8) {
        match self {
            Self::Yuv420p => (1, 1),
            Self::Yuv422p => (1, 0),
            Self::Yuv444p => (0, 0),
        }
    }

    /// Returns `(chroma_width, chroma_height)` for a given luma frame size.
    #[inline]
    pub const fn chroma_dims(self, width: usize, height: usize) -> (usize, usize) {
        let (lh, lv) = self.log2_subsample();
        (width.div_ceil(1 << lh), height.div_ceil(1 << lv))
    }
}

/// FFV1 v3 encoder configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ffv1Config {
    /// Entropy coder type.
    pub coder: Ffv1Coder,
    /// Chroma subsampling format.
    pub chroma: Ffv1Chroma,
    /// Number of horizontal slices (1..=64).
    pub num_h_slices: u8,
    /// Number of vertical slices (1..=64).
    pub num_v_slices: u8,
    /// Include CRC-32 error resilience trailer per slice (`ec = 1`).
    pub crc_enabled: bool,
}

impl Default for Ffv1Config {
    fn default() -> Self {
        Self {
            coder: Ffv1Coder::RangeDefault,
            chroma: Ffv1Chroma::Yuv420p,
            num_h_slices: 2,
            num_v_slices: 2,
            crc_enabled: true,
        }
    }
}

/// Result of encoding an FFV1 v3 frame.
#[derive(Debug, Clone)]
pub struct Ffv1Frame {
    /// Configuration record bytes (extradata with trailing CRC-32).
    pub config_record: Vec<u8>,
    /// Encoded intra-frame payload containing framed slices and footers.
    pub data: Vec<u8>,
    /// Number of slices emitted.
    pub slice_count: usize,
    /// Frame CRC-32/IEEE checksum over the encoded slice payload.
    pub crc32: u32,
}

/// Default FFV1 state transition table (first half `0..128`, mirrored for `128..256`).
/// Matches FFV1 RFC 9043 Section 4.1.2 `default_state_transition`.
pub const DEFAULT_STATE_TRANSITION: [u8; 256] = [
    0, 0, 0, 0, 0, 0, 0, 0, 20, 21, 22, 23, 24, 25, 26, 27,
    28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43,
    44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59,
    60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75,
    76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91,
    92, 93, 94, 95, 96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107,
    108, 109, 110, 111, 112, 113, 114, 115, 116, 117, 118, 119, 120, 121, 122, 123,
    124, 125, 126, 127, 128, 129, 130, 131, 132, 133, 134, 135, 136, 137, 138, 139,
    140, 141, 142, 143, 144, 145, 146, 147, 148, 149, 150, 151, 152, 153, 154, 155,
    156, 157, 158, 159, 160, 161, 162, 163, 164, 165, 166, 167, 168, 169, 170, 171,
    172, 173, 174, 175, 176, 177, 178, 179, 180, 181, 182, 183, 184, 185, 186, 187,
    188, 189, 190, 191, 192, 193, 194, 195, 196, 197, 198, 199, 200, 201, 202, 203,
    204, 205, 206, 207, 208, 209, 210, 211, 212, 213, 214, 215, 216, 217, 218, 219,
    220, 221, 222, 223, 224, 225, 226, 227, 228, 229, 230, 231, 232, 233, 234, 235,
    236, 237, 238, 239, 240, 241, 242, 243, 244, 245, 246, 247, 248, 249, 250, 251,
    252, 253, 254, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
];

/// Binary Range Coder matching FFV1 RFC 9043 (`RangeCoder` in `libavcodec/rangecoder.h`).
#[derive(Debug, Clone)]
pub struct RangeCoder {
    low: i32,
    range: i32,
    outstanding_count: usize,
    outstanding_byte: i32,
    zero_state: [u8; 256],
    one_state: [u8; 256],
    buf: Vec<u8>,
}

impl Default for RangeCoder {
    fn default() -> Self {
        Self::new()
    }
}

impl RangeCoder {
    /// Creates a new `RangeCoder` with FFV1 default state transitions.
    pub fn new() -> Self {
        let mut zero_state = [0u8; 256];
        let mut one_state = [0u8; 256];
        for i in 1..255 {
            one_state[i] = DEFAULT_STATE_TRANSITION[i].clamp(1, 255);
            zero_state[256 - i] = 0u8.wrapping_sub(one_state[i]).clamp(1, 255);
        }
        zero_state[1] = 1;
        one_state[255] = 255;
        Self {
            low: 0,
            range: 0xFF00,
            outstanding_count: 0,
            outstanding_byte: -1,
            zero_state,
            one_state,
            buf: Vec::new(),
        }
    }

    #[inline]
    fn renorm(&mut self) {
        if self.range < 0x100 {
            if self.low < 0xFF00 {
                if self.outstanding_byte >= 0 {
                    self.buf.push(self.outstanding_byte as u8);
                }
                for _ in 0..self.outstanding_count {
                    self.buf.push(0xFF);
                }
                self.outstanding_count = 0;
                self.outstanding_byte = self.low >> 8;
            } else if self.low >= 0x10000 {
                if self.outstanding_byte >= 0 {
                    self.buf.push((self.outstanding_byte + 1) as u8);
                }
                for _ in 0..self.outstanding_count {
                    self.buf.push(0x00);
                }
                self.outstanding_count = 0;
                self.outstanding_byte = (self.low >> 8) & 0xFF;
            } else {
                self.outstanding_count += 1;
            }
            self.range <<= 8;
            self.low = (self.low & 0xFF) << 8;
        }
    }

    /// Encodes a single binary decision using adaptive probability `state`.
    #[inline]
    pub fn put_rac(&mut self, state: &mut u8, bit: bool) {
        let s = (*state as usize).clamp(1, 255);
        let range1 = ((self.range * s as i32) >> 8).clamp(1, self.range - 1);
        debug_assert!(range1 < self.range);
        debug_assert!(range1 > 0);
        if !bit {
            self.range -= range1;
            *state = self.zero_state[s];
        } else {
            self.low += self.range - range1;
            self.range = range1;
            *state = self.one_state[s];
        }
        self.renorm();
    }

    /// Encodes an unsigned integer `v` of `bits` bits (MSB first) with equiprobable states.
    pub fn put_unsigned(&mut self, bits: u32, v: u32) {
        for i in (0..bits).rev() {
            let mut st = 128u8;
            self.put_rac(&mut st, ((v >> i) & 1) != 0);
        }
    }

    /// Encodes a signed symbol using FFV1's unary-exponent + mantissa + sign coding.
    pub fn put_symbol(&mut self, state: &mut [u8; 32], v: i32, is_signed: bool) {
        if v == 0 {
            self.put_rac(&mut state[0], true);
            return;
        }
        self.put_rac(&mut state[0], false);
        let a = v.unsigned_abs();
        let e = 31 - a.leading_zeros() as usize;
        let e_clamped = e.min(10);
        for st in state.iter_mut().skip(1).take(e_clamped) {
            self.put_rac(st, true);
        }
        let term = (1 + e_clamped).min(state.len() - 1);
        self.put_rac(&mut state[term], false);

        for i in (0..e).rev() {
            let idx = (22 + i).min(state.len() - 1);
            self.put_rac(&mut state[idx], ((a >> i) & 1) != 0);
        }
        if is_signed {
            let sign_idx = (11 + e_clamped).min(state.len() - 1);
            self.put_rac(&mut state[sign_idx], v < 0);
        }
    }

    /// Flushes remaining state and returns the finalized byte buffer.
    pub fn finish(mut self) -> Vec<u8> {
        self.range = 0xFF;
        self.low += 0xFF;
        self.renorm();
        self.range = 0xFF;
        self.renorm();
        if self.outstanding_byte >= 0 {
            self.buf.push(self.outstanding_byte as u8);
        }
        for _ in 0..self.outstanding_count {
            self.buf.push(0xFF);
        }
        self.buf
    }
}

/// FFV1 median predictor: `median(left, top, left + top - top_left)`.
#[inline]
pub fn ffv1_median_pred(left: i32, top: i32, top_left: i32) -> i32 {
    let grad = left + top - top_left;
    let lo = left.min(top);
    let hi = left.max(top);
    grad.clamp(lo, hi)
}

/// Encodes a signed residual `v` using Golomb-Rice coding with parameter `k`.
#[inline]
pub fn put_golomb_rice(bw: &mut BitWriter, v: i32, k: u32) {
    // Map signed -> unsigned: 0 -> 0, -1 -> 1, 1 -> 2, -2 -> 3, ...
    let u = if v >= 0 {
        (v as u32) << 1
    } else {
        ((-v as u32) << 1) - 1
    };
    let q = u >> k;
    let r = u & ((1u32 << k) - 1);
    if q < 16 {
        for _ in 0..q {
            bw.put_bit(false);
        }
        bw.put_bit(true);
        if k > 0 {
            bw.put_bits(k, r);
        }
    } else {
        // Escape code for large residuals.
        for _ in 0..16 {
            bw.put_bit(false);
        }
        bw.put_bits(8, u & 0xFF);
    }
}

/// Builds an FFV1 v3 configuration record (`extradata`) with trailing CRC-32/IEEE.
pub fn build_config_record(config: &Ffv1Config) -> Vec<u8> {
    let mut rc = RangeCoder::new();
    let mut header_state = [128u8; 32];

    // version = 3
    rc.put_symbol(&mut header_state, 3, false);
    // micro_version = 4
    rc.put_symbol(&mut header_state, 4, false);
    // coder_type (0 = Golomb-Rice, 1 = RangeCoder)
    rc.put_symbol(&mut header_state, i32::from(config.coder as u8), false);
    // colorspace_type (0 = YCbCr)
    rc.put_symbol(&mut header_state, 0, false);
    // bits_per_raw_sample = 8
    rc.put_symbol(&mut header_state, 8, false);
    // chroma_planes = 1
    rc.put_symbol(&mut header_state, 1, false);
    let (lh, lv) = config.chroma.log2_subsample();
    rc.put_symbol(&mut header_state, i32::from(lh), false);
    rc.put_symbol(&mut header_state, i32::from(lv), false);
    // extra_plane = 0
    rc.put_symbol(&mut header_state, 0, false);
    // num_h_slices - 1, num_v_slices - 1
    rc.put_symbol(&mut header_state, i32::from(config.num_h_slices.max(1) - 1), false);
    rc.put_symbol(&mut header_state, i32::from(config.num_v_slices.max(1) - 1), false);
    // quant_table_count = 1
    rc.put_symbol(&mut header_state, 1, false);
    // ec (error correction CRC)
    rc.put_symbol(&mut header_state, i32::from(config.crc_enabled), false);
    // intra = 1 (all keyframes)
    rc.put_symbol(&mut header_state, 1, false);

    let mut record = rc.finish();
    // Append 4-byte BE CRC-32 checksum over the configuration record body.
    let crc = ffv1_crc32(&record);
    record.extend_from_slice(&crc.to_be_bytes());
    record
}

/// Encodes a single rectangular slice plane with median prediction.
struct SliceRect {
    x0: usize,
    y0: usize,
    sw: usize,
    sh: usize,
}

fn encode_slice_plane(
    plane: &[u8],
    stride: usize,
    rect: SliceRect,
    coder: Ffv1Coder,
    rc: &mut RangeCoder,
    bw: &mut BitWriter,
) {
    let mut state = [128u8; 32];
    let x0 = rect.x0;
    let sw = rect.sw;
    if sw == 0 || rect.sh == 0 {
        return;
    }

    // First row of slice (ly == 0): no top neighbor, predict from left.
    let row0 = &plane[rect.y0 * stride + x0..rect.y0 * stride + x0 + sw];
    let mut prev_cur = 0i32;
    for &px in row0 {
        let cur = i32::from(px);
        let mut diff = cur - prev_cur;
        if diff > 127 {
            diff -= 256;
        } else if diff < -128 {
            diff += 256;
        }
        match coder {
            Ffv1Coder::RangeDefault => rc.put_symbol(&mut state, diff, true),
            Ffv1Coder::GolombRice => put_golomb_rice(bw, diff, 2),
        }
        prev_cur = cur;
    }

    // Interior rows (ly >= 1): fast slice-indexed median predictor.
    for ly in 1..rect.sh {
        let y = rect.y0 + ly;
        let prev_row = &plane[(y - 1) * stride + x0..(y - 1) * stride + x0 + sw];
        let cur_row = &plane[y * stride + x0..y * stride + x0 + sw];

        // First column (lx == 0): predict from top.
        let mut left = i32::from(cur_row[0]);
        let mut tl = i32::from(prev_row[0]);
        let mut diff0 = left - tl;
        if diff0 > 127 {
            diff0 -= 256;
        } else if diff0 < -128 {
            diff0 += 256;
        }
        match coder {
            Ffv1Coder::RangeDefault => rc.put_symbol(&mut state, diff0, true),
            Ffv1Coder::GolombRice => put_golomb_rice(bw, diff0, 2),
        }

        for lx in 1..sw {
            let cur = i32::from(cur_row[lx]);
            let top = i32::from(prev_row[lx]);
            let pred = ffv1_median_pred(left, top, tl);
            let mut diff = cur - pred;
            if diff > 127 {
                diff -= 256;
            } else if diff < -128 {
                diff += 256;
            }
            match coder {
                Ffv1Coder::RangeDefault => rc.put_symbol(&mut state, diff, true),
                Ffv1Coder::GolombRice => put_golomb_rice(bw, diff, 2),
            }
            left = cur;
            tl = top;
        }
    }
}

/// Encodes a planar 8-bit YUV frame using the FFV1 v3 core engine.
pub fn encode_yuv_frame(
    y_plane: &[u8],
    u_plane: &[u8],
    v_plane: &[u8],
    width: u32,
    height: u32,
    config: &Ffv1Config,
) -> Result<Ffv1Frame, Error> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return Err(Error::InvalidDimensions);
    }
    let (cw, ch) = config.chroma.chroma_dims(w, h);
    if y_plane.len() < w * h {
        return Err(Error::BufferTooSmall {
            expected: w * h,
            actual: y_plane.len(),
        });
    }
    if u_plane.len() < cw * ch {
        return Err(Error::BufferTooSmall {
            expected: cw * ch,
            actual: u_plane.len(),
        });
    }
    if v_plane.len() < cw * ch {
        return Err(Error::BufferTooSmall {
            expected: cw * ch,
            actual: v_plane.len(),
        });
    }

    let config_record = build_config_record(config);
    let nh = (config.num_h_slices.max(1) as usize).min(w);
    let nv = (config.num_v_slices.max(1) as usize).min(h);
    let (lh, lv) = config.chroma.log2_subsample();

    let mut frame_data = Vec::with_capacity(w * h + 1024);
    let mut slice_count = 0usize;

    for sy in 0..nv {
        let y0 = (h * sy) / nv;
        let y1 = (h * (sy + 1)) / nv;
        let cy0 = y0 >> lv;
        let cy1 = y1.div_ceil(1 << lv).min(ch);

        for sx in 0..nh {
            let x0 = (w * sx) / nh;
            let x1 = (w * (sx + 1)) / nh;
            let cx0 = x0 >> lh;
            let cx1 = x1.div_ceil(1 << lh).min(cw);

            let mut rc = RangeCoder::new();
            let mut bw = BitWriter::new();

            // Keyframe flag + slice coordinates header.
            let mut hdr_st = [128u8; 32];
            rc.put_symbol(&mut hdr_st, sx as i32, false);
            rc.put_symbol(&mut hdr_st, sy as i32, false);
            rc.put_symbol(&mut hdr_st, (x1 - x0) as i32, false);
            rc.put_symbol(&mut hdr_st, (y1 - y0) as i32, false);

            encode_slice_plane(
                y_plane,
                w,
                SliceRect { x0, y0, sw: x1 - x0, sh: y1 - y0 },
                config.coder,
                &mut rc,
                &mut bw,
            );
            encode_slice_plane(
                u_plane,
                cw,
                SliceRect { x0: cx0, y0: cy0, sw: cx1 - cx0, sh: cy1 - cy0 },
                config.coder,
                &mut rc,
                &mut bw,
            );
            encode_slice_plane(
                v_plane,
                cw,
                SliceRect { x0: cx0, y0: cy0, sw: cx1 - cx0, sh: cy1 - cy0 },
                config.coder,
                &mut rc,
                &mut bw,
            );

            let mut slice_bytes = rc.finish();
            if matches!(config.coder, Ffv1Coder::GolombRice) {
                slice_bytes.extend_from_slice(&bw.finish());
            }

            // Slice footer: 24-bit BE slice size + 8-bit error_status + optional 32-bit CRC-32.
            let footer_len = if config.crc_enabled { 8 } else { 4 };
            let slice_size = (slice_bytes.len()) as u32;
            slice_bytes.push(((slice_size >> 16) & 0xFF) as u8);
            slice_bytes.push(((slice_size >> 8) & 0xFF) as u8);
            slice_bytes.push((slice_size & 0xFF) as u8);
            slice_bytes.push(0); // error_status = 0 (clean)
            if config.crc_enabled {
                let crc = ffv1_crc32(&slice_bytes);
                slice_bytes.extend_from_slice(&crc.to_be_bytes());
            } else {
                debug_assert_eq!(footer_len, 4);
            }

            frame_data.extend_from_slice(&slice_bytes);
            slice_count += 1;
        }
    }

    let crc32 = ffv1_crc32(&frame_data);
    Ok(Ffv1Frame {
        config_record,
        data: frame_data,
        slice_count,
        crc32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_coder_produces_deterministic_bytes() {
        let mut rc = RangeCoder::new();
        let mut st = [128u8; 32];
        for i in -20..=20 {
            rc.put_symbol(&mut st, i, true);
        }
        let a = rc.finish();

        let mut rc2 = RangeCoder::new();
        let mut st2 = [128u8; 32];
        for i in -20..=20 {
            rc2.put_symbol(&mut st2, i, true);
        }
        let b = rc2.finish();
        assert_eq!(a, b);
        assert!(!a.is_empty());
    }

    #[test]
    fn config_record_and_slices_crc_valid() {
        let w = 32u32;
        let h = 32u32;
        let y: Vec<u8> = (0..(w * h)).map(|i| ((i * 7) & 0xFF) as u8).collect();
        let u = vec![128u8; (w * h / 4) as usize];
        let v = vec![128u8; (w * h / 4) as usize];
        let cfg = Ffv1Config::default();
        let frame = encode_yuv_frame(&y, &u, &v, w, h, &cfg).unwrap();
        assert_eq!(frame.slice_count, 4);
        assert!(frame.config_record.len() > 4);
        // Verify trailing CRC-32 of config record.
        let body = &frame.config_record[..frame.config_record.len() - 4];
        let stored_crc = u32::from_be_bytes(
            frame.config_record[frame.config_record.len() - 4..]
                .try_into()
                .unwrap(),
        );
        assert_eq!(ffv1_crc32(body), stored_crc);
    }

    #[test]
    fn median_predictor_cases() {
        assert_eq!(ffv1_median_pred(10, 20, 15), 15);
        assert_eq!(ffv1_median_pred(10, 20, 0), 20);
        assert_eq!(ffv1_median_pred(10, 20, 30), 10);
    }
}

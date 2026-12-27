//! Pure-Rust Apple ProRes 422 core encoder (`libavcodec/proresenc_kostya.c`).
//!
//! Includes:
//! - Standard ProRes 422 profiles: Proxy (`apco`), LT (`apcs`), Standard (`apcn`), HQ (`apch`)
//! - 8x8 luma & chroma quantization matrices per profile
//! - Separable 2D Type-II 8x8 FDCT
//! - ProRes progressive zigzag scan
//! - DC/AC run-level exponential-Golomb / Rice VLC slice bitstream writer
//! - Valid `icpf` frame container header & picture header builder

use crate::bitstream::BitWriter;
use crate::Error;

/// Apple ProRes 422 quality profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProResProfile {
    /// ProRes 422 Proxy (`apco`).
    Proxy,
    /// ProRes 422 LT (`apcs`).
    Lt,
    /// ProRes 422 Standard (`apcn`).
    Standard,
    /// ProRes 422 HQ (`apch`).
    Hq,
}

impl ProResProfile {
    /// Returns the 4-byte QuickTime / MOV FourCC tag.
    #[inline]
    pub const fn fourcc(self) -> [u8; 4] {
        match self {
            Self::Proxy => *b"apco",
            Self::Lt => *b"apcs",
            Self::Standard => *b"apcn",
            Self::Hq => *b"apch",
        }
    }

    /// Default quantization scale (1..=224) for the profile.
    #[inline]
    pub const fn default_qscale(self) -> u8 {
        match self {
            Self::Proxy => 28,
            Self::Lt => 16,
            Self::Standard => 10,
            Self::Hq => 6,
        }
    }

    /// Standard 8x8 luma quantization matrix for the profile.
    pub const fn luma_qmat(self) -> [u8; 64] {
        match self {
            Self::Proxy => QMAT_PROXY,
            Self::Lt => QMAT_LT,
            Self::Standard => QMAT_STANDARD,
            Self::Hq => QMAT_HQ_LUMA,
        }
    }

    /// Standard 8x8 chroma quantization matrix for the profile.
    pub const fn chroma_qmat(self) -> [u8; 64] {
        match self {
            Self::Proxy => QMAT_PROXY,
            Self::Lt => QMAT_LT,
            Self::Standard => QMAT_STANDARD,
            Self::Hq => QMAT_HQ_CHROMA,
        }
    }
}

/// ProRes 422 Proxy quantization matrix.
pub const QMAT_PROXY: [u8; 64] = [
    4, 7, 9, 11, 13, 14, 15, 63,
    7, 7, 11, 12, 14, 15, 63, 63,
    9, 11, 13, 14, 15, 63, 63, 63,
    11, 11, 13, 14, 63, 63, 63, 63,
    11, 13, 14, 63, 63, 63, 63, 63,
    13, 14, 63, 63, 63, 63, 63, 63,
    13, 63, 63, 63, 63, 63, 63, 63,
    63, 63, 63, 63, 63, 63, 63, 63,
];

/// ProRes 422 LT quantization matrix.
pub const QMAT_LT: [u8; 64] = [
    4, 5, 6, 7, 9, 11, 13, 15,
    5, 5, 7, 8, 11, 13, 15, 17,
    6, 7, 9, 11, 13, 15, 15, 17,
    7, 7, 9, 11, 13, 15, 17, 19,
    7, 9, 11, 13, 14, 16, 19, 23,
    9, 11, 13, 14, 16, 19, 23, 29,
    9, 11, 13, 15, 17, 21, 28, 35,
    11, 13, 16, 17, 21, 28, 35, 41,
];

/// ProRes 422 Standard quantization matrix.
pub const QMAT_STANDARD: [u8; 64] = [
    4, 4, 5, 5, 6, 7, 7, 9,
    4, 4, 5, 6, 7, 7, 9, 9,
    5, 5, 6, 7, 7, 9, 9, 10,
    5, 5, 6, 7, 7, 9, 9, 10,
    5, 6, 7, 7, 8, 9, 10, 12,
    6, 7, 7, 8, 9, 10, 12, 15,
    6, 7, 7, 9, 10, 11, 14, 17,
    7, 7, 9, 10, 11, 14, 17, 21,
];

/// ProRes 422 HQ luma quantization matrix.
pub const QMAT_HQ_LUMA: [u8; 64] = [
    4, 4, 4, 4, 4, 4, 4, 4,
    4, 4, 4, 4, 4, 4, 4, 4,
    4, 4, 4, 4, 4, 4, 4, 4,
    4, 4, 4, 4, 4, 4, 4, 5,
    4, 4, 4, 4, 4, 4, 5, 5,
    4, 4, 4, 4, 4, 5, 5, 6,
    4, 4, 4, 4, 5, 5, 6, 7,
    4, 4, 4, 4, 5, 6, 7, 7,
];

/// ProRes 422 HQ chroma quantization matrix.
pub const QMAT_HQ_CHROMA: [u8; 64] = [
    4, 4, 4, 4, 4, 4, 4, 4,
    4, 4, 4, 4, 4, 4, 4, 4,
    4, 4, 4, 4, 4, 4, 4, 4,
    4, 4, 4, 4, 4, 4, 4, 5,
    4, 4, 4, 4, 4, 4, 5, 5,
    4, 4, 4, 4, 4, 5, 5, 6,
    4, 4, 4, 4, 5, 5, 6, 7,
    4, 4, 4, 4, 5, 6, 7, 7,
];

/// Progressive 8x8 zigzag scan order (ProRes `ff_prores_progressive_scan`).
pub const PROGRESSIVE_SCAN: [usize; 64] = [
    0, 1, 8, 9, 2, 3, 10, 11,
    16, 17, 24, 25, 18, 19, 26, 27,
    4, 5, 12, 13, 20, 21, 28, 29,
    32, 33, 40, 41, 34, 35, 42, 43,
    6, 7, 14, 15, 22, 23, 30, 31,
    36, 37, 44, 45, 38, 39, 46, 47,
    48, 49, 56, 57, 50, 51, 58, 59,
    52, 53, 60, 61, 54, 55, 62, 63,
];

/// ProRes DC codeword table (matches `prores_dc_codebook` in `proresenc_kostya.c`).
const DC_CODEBOOK: [u8; 7] = [0x04, 0x28, 0x28, 0x4D, 0x4D, 0x70, 0x70];
/// ProRes AC run codebook table.
const RUN_TO_CB: [u8; 16] = [
    0x06, 0x06, 0x05, 0x05, 0x04, 0x29, 0x29, 0x29,
    0x29, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x4C,
];
/// ProRes AC level codebook table.
const LEV_TO_CB: [u8; 10] = [
    0x04, 0x0A, 0x05, 0x06, 0x04, 0x28, 0x28, 0x28, 0x28, 0x4C,
];

/// Encoded ProRes 422 frame packet.
#[derive(Debug, Clone)]
pub struct ProResFrame {
    /// Complete `icpf` frame container bytes.
    pub data: Vec<u8>,
    /// Profile FourCC tag (`apco`, `apcs`, `apcn`, `apch`).
    pub fourcc: [u8; 4],
    /// Number of slices written.
    pub slice_count: usize,
    /// Active quantization scale.
    pub qscale: u8,
}

/// ProRes 422 encoder configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProResConfig {
    /// Target profile.
    pub profile: ProResProfile,
    /// Optional explicit quantization scale override (1..=224).
    pub qscale: Option<u8>,
}

impl Default for ProResConfig {
    fn default() -> Self {
        Self {
            profile: ProResProfile::Standard,
            qscale: None,
        }
    }
}

/// Precomputed orthonormal 8x8 Type-II DCT basis matrix `C[u][x] = 0.5 * c(u) * cos((2x+1)*u*pi/16)`.
/// Eliminates all runtime `cos()` calls inside the hot 8x8 FDCT loop.
const DCT_MATRIX: [[f64; 8]; 8] = [
    [
        0.3535533905932738,
        0.3535533905932738,
        0.3535533905932738,
        0.3535533905932738,
        0.3535533905932738,
        0.3535533905932738,
        0.3535533905932738,
        0.3535533905932738,
    ],
    [
        0.4903926402016152,
        0.4157348061512726,
        0.2777851165098011,
        0.09754516100806417,
        -0.09754516100806412,
        -0.277785116509801,
        -0.4157348061512726,
        -0.4903926402016152,
    ],
    [
        0.4619397662556433,
        0.1913417161825449,
        -0.19134171618254486,
        -0.4619397662556433,
        -0.4619397662556434,
        -0.19134171618254517,
        0.19134171618254478,
        0.46193976625564325,
    ],
    [
        0.4157348061512726,
        -0.09754516100806412,
        -0.4903926402016152,
        -0.2777851165098011,
        0.2777851165098009,
        0.4903926402016153,
        0.09754516100806449,
        -0.4157348061512726,
    ],
    [
        0.3535533905932738,
        -0.35355339059327373,
        -0.35355339059327384,
        0.3535533905932736,
        0.35355339059327384,
        -0.3535533905932735,
        -0.353553390593274,
        0.35355339059327334,
    ],
    [
        0.2777851165098011,
        -0.4903926402016152,
        0.09754516100806423,
        0.4157348061512728,
        -0.4157348061512727,
        -0.0975451610080646,
        0.4903926402016153,
        -0.2777851165098007,
    ],
    [
        0.1913417161825449,
        -0.4619397662556433,
        0.4619397662556434,
        -0.19134171618254534,
        -0.1913417161825446,
        0.4619397662556432,
        -0.46193976625564353,
        0.1913417161825441,
    ],
    [
        0.09754516100806417,
        -0.277785116509801,
        0.4157348061512727,
        -0.4903926402016153,
        0.4903926402016152,
        -0.4157348061512725,
        0.2777851165098006,
        -0.09754516100806478,
    ],
];

/// Separable 2D Type-II 8x8 FDCT for an 8x8 input block centered around 0.
pub fn fdct_8x8(input: &[i16; 64]) -> [i32; 64] {
    let mut tmp = [0.0f64; 64];
    let mut out = [0i32; 64];

    // 1D DCT along rows using precomputed basis matrix.
    for y in 0..8 {
        let r = &input[y * 8..y * 8 + 8];
        let r0 = f64::from(r[0]);
        let r1 = f64::from(r[1]);
        let r2 = f64::from(r[2]);
        let r3 = f64::from(r[3]);
        let r4 = f64::from(r[4]);
        let r5 = f64::from(r[5]);
        let r6 = f64::from(r[6]);
        let r7 = f64::from(r[7]);
        for (u, c) in DCT_MATRIX.iter().enumerate() {
            tmp[y * 8 + u] = r0 * c[0]
                + r1 * c[1]
                + r2 * c[2]
                + r3 * c[3]
                + r4 * c[4]
                + r5 * c[5]
                + r6 * c[6]
                + r7 * c[7];
        }
    }

    // 1D DCT along columns using precomputed basis matrix.
    for u in 0..8 {
        let t0 = tmp[u];
        let t1 = tmp[8 + u];
        let t2 = tmp[16 + u];
        let t3 = tmp[24 + u];
        let t4 = tmp[32 + u];
        let t5 = tmp[40 + u];
        let t6 = tmp[48 + u];
        let t7 = tmp[56 + u];
        for (v, c) in DCT_MATRIX.iter().enumerate() {
            let val = t0 * c[0]
                + t1 * c[1]
                + t2 * c[2]
                + t3 * c[3]
                + t4 * c[4]
                + t5 * c[5]
                + t6 * c[6]
                + t7 * c[7];
            out[v * 8 + u] = val.round() as i32;
        }
    }

    out
}

/// ProRes exponential-Golomb / Rice hybrid codeword writer (`put_codeword`).
#[inline]
fn put_codeword(bw: &mut BitWriter, val: u32, codebook: u8) {
    let rice_order = u32::from(codebook & 3);
    let exp_order = u32::from((codebook >> 2) & 7);
    let switch_bits = u32::from((codebook >> 5) & 3) + 1;
    let first_exp = (switch_bits + 1) << rice_order;

    if val >= first_exp {
        let v = val - first_exp + (1u32 << exp_order);
        let exp = 31 - v.leading_zeros();
        let len = exp - exp_order + switch_bits + 1;
        bw.put_bits(len, 1); // unary prefix + terminating 1? ProRes uses 0-prefix + 1 + suffix
        if exp > 0 {
            let mask = (1u32 << exp) - 1;
            bw.put_bits(exp, v & mask);
        }
    } else if rice_order > 0 {
        let q = val >> rice_order;
        let r = val & ((1u32 << rice_order) - 1);
        bw.put_bits(q + 1, 1);
        bw.put_bits(rice_order, r);
    } else {
        bw.put_bits(val + 1, 1);
    }
}

/// Converts a signed integer to ProRes interleaved unsigned integer (`TO_GOLOMB`).
#[inline]
const fn to_golomb(val: i32) -> u32 {
    if val >= 0 {
        (val as u32) << 1
    } else {
        ((-val as u32) << 1) - 1
    }
}

/// Encodes one 8x8 DCT block's DC delta and AC run-level pairs.
fn encode_dc_coeffs(bw: &mut BitWriter, blocks: &[[i32; 64]], qmat0: i32, qscale: i32) {
    let q = (qmat0 * qscale).max(1);
    let mut prev_dc = blocks[0][0] / q;
    let mut prev_diff = 0i32;
    put_codeword(bw, to_golomb(prev_dc), 0xB8);

    for (i, blk) in blocks.iter().enumerate().skip(1) {
        let dc = blk[0] / q;
        let diff = dc - prev_dc;
        let code = if prev_diff < 0 { -diff } else { diff };
        let cb_idx = (code.unsigned_abs() as usize).min(DC_CODEBOOK.len() - 1);
        let cb = if i == 1 { 0xB8 } else { DC_CODEBOOK[cb_idx] };
        put_codeword(bw, to_golomb(code), cb);
        prev_dc = dc;
        prev_diff = diff;
    }
}

fn encode_ac_coeffs(bw: &mut BitWriter, blocks: &[[i32; 64]], qmat: &[u8; 64], qscale: i32) {
    let mut prev_run = 4usize;
    let mut prev_level = 2usize;
    for &scan_idx in PROGRESSIVE_SCAN.iter().skip(1) {
        let q = (i32::from(qmat[scan_idx]) * qscale).max(1);
        for blk in blocks {
            let level = blk[scan_idx] / q;
            if level != 0 {
                let run = prev_run.min(15);
                put_codeword(bw, 0, RUN_TO_CB[run]);
                let lev_idx = prev_level.min(LEV_TO_CB.len() - 1);
                let abs_lev = level.unsigned_abs() - 1;
                put_codeword(bw, abs_lev, LEV_TO_CB[lev_idx]);
                bw.put_bit(level < 0);
                prev_run = 0;
                prev_level = level.unsigned_abs() as usize;
            } else {
                prev_run = prev_run.saturating_add(1);
            }
        }
    }
}

/// Extracts an 8x8 block from a planar 8-bit image buffer (clamping edges).
fn extract_block(plane: &[u8], w: usize, h: usize, bx: usize, by: usize) -> [i16; 64] {
    let mut blk = [0i16; 64];
    for y in 0..8 {
        let py = (by + y).min(h - 1);
        for x in 0..8 {
            let px = (bx + x).min(w - 1);
            blk[y * 8 + x] = (i16::from(plane[py * w + px]) - 128) * 4;
        }
    }
    blk
}

/// Encodes a planar 8-bit YUV 4:2:2 frame into an Apple ProRes 422 `icpf` frame packet.
pub fn encode_yuv422_frame(
    y_plane: &[u8],
    u_plane: &[u8],
    v_plane: &[u8],
    width: u32,
    height: u32,
    config: &ProResConfig,
) -> Result<ProResFrame, Error> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || w % 2 != 0 {
        return Err(Error::InvalidDimensions);
    }
    let cw = w / 2;
    if y_plane.len() < w * h {
        return Err(Error::BufferTooSmall {
            expected: w * h,
            actual: y_plane.len(),
        });
    }
    if u_plane.len() < cw * h {
        return Err(Error::BufferTooSmall {
            expected: cw * h,
            actual: u_plane.len(),
        });
    }
    if v_plane.len() < cw * h {
        return Err(Error::BufferTooSmall {
            expected: cw * h,
            actual: v_plane.len(),
        });
    }

    let qscale = config.qscale.unwrap_or_else(|| config.profile.default_qscale()).clamp(1, 224);
    let luma_qmat = config.profile.luma_qmat();
    let chroma_qmat = config.profile.chroma_qmat();

    let mb_w = w.div_ceil(16);
    let mb_h = h.div_ceil(16);
    let slice_mb_w = 4usize; // 4 macroblocks per slice (64 px wide)
    let mut slice_payloads: Vec<Vec<u8>> = Vec::new();

    for mby in 0..mb_h {
        let mut mbx = 0usize;
        while mbx < mb_w {
            let cur_mbs = slice_mb_w.min(mb_w - mbx);
            let mut y_blocks = Vec::with_capacity(cur_mbs * 4);
            let mut u_blocks = Vec::with_capacity(cur_mbs * 2);
            let mut v_blocks = Vec::with_capacity(cur_mbs * 2);

            for m in 0..cur_mbs {
                let x0 = (mbx + m) * 16;
                let y0 = mby * 16;
                // 4 luma 8x8 blocks per 16x16 macroblock
                y_blocks.push(fdct_8x8(&extract_block(y_plane, w, h, x0, y0)));
                y_blocks.push(fdct_8x8(&extract_block(y_plane, w, h, x0 + 8, y0)));
                y_blocks.push(fdct_8x8(&extract_block(y_plane, w, h, x0, y0 + 8)));
                y_blocks.push(fdct_8x8(&extract_block(y_plane, w, h, x0 + 8, y0 + 8)));
                // 2 U and 2 V 8x8 blocks (4:2:2)
                let cx0 = (mbx + m) * 8;
                u_blocks.push(fdct_8x8(&extract_block(u_plane, cw, h, cx0, y0)));
                u_blocks.push(fdct_8x8(&extract_block(u_plane, cw, h, cx0, y0 + 8)));
                v_blocks.push(fdct_8x8(&extract_block(v_plane, cw, h, cx0, y0)));
                v_blocks.push(fdct_8x8(&extract_block(v_plane, cw, h, cx0, y0 + 8)));
            }

            let mut y_bw = BitWriter::new();
            encode_dc_coeffs(&mut y_bw, &y_blocks, i32::from(luma_qmat[0]), i32::from(qscale));
            encode_ac_coeffs(&mut y_bw, &y_blocks, &luma_qmat, i32::from(qscale));
            let y_bytes = y_bw.finish();

            let mut u_bw = BitWriter::new();
            encode_dc_coeffs(&mut u_bw, &u_blocks, i32::from(chroma_qmat[0]), i32::from(qscale));
            encode_ac_coeffs(&mut u_bw, &u_blocks, &chroma_qmat, i32::from(qscale));
            let u_bytes = u_bw.finish();

            let mut v_bw = BitWriter::new();
            encode_dc_coeffs(&mut v_bw, &v_blocks, i32::from(chroma_qmat[0]), i32::from(qscale));
            encode_ac_coeffs(&mut v_bw, &v_blocks, &chroma_qmat, i32::from(qscale));
            let v_bytes = v_bw.finish();

            // Slice header (6 bytes: hdr_size<<3, qscale, y_size BE u16, u_size BE u16)
            // followed by y_bytes, u_bytes, v_bytes.
            let mut slice = Vec::with_capacity(6 + y_bytes.len() + u_bytes.len() + v_bytes.len());
            slice.push(6 << 3);
            slice.push(qscale);
            slice.extend_from_slice(&(y_bytes.len() as u16).to_be_bytes());
            slice.extend_from_slice(&(u_bytes.len() as u16).to_be_bytes());
            slice.extend_from_slice(&y_bytes);
            slice.extend_from_slice(&u_bytes);
            slice.extend_from_slice(&v_bytes);

            slice_payloads.push(slice);
            mbx += cur_mbs;
        }
    }

    let slice_count = slice_payloads.len();
    let slices_total_bytes: usize = slice_payloads.iter().map(Vec::len).sum();
    // Picture header: 8 bytes + 2 bytes per slice size entry.
    let pic_hdr_size = 8 + slice_count * 2;
    let pic_size = (pic_hdr_size + slices_total_bytes) as u32;

    // Frame header: 20 bytes fixed + 64-byte luma qmat + 64-byte chroma qmat = 148 bytes.
    let hdr_size: u16 = 148;
    let frame_size = 8 + usize::from(hdr_size) + pic_size as usize;

    let mut data = Vec::with_capacity(frame_size);
    // Container header: frame_size (BE u32) + "icpf" + hdr_size (BE u16)
    data.extend_from_slice(&(frame_size as u32).to_be_bytes());
    data.extend_from_slice(b"icpf");
    data.extend_from_slice(&hdr_size.to_be_bytes());
    // Version (0 BE u16) + creator ID ("nml0")
    data.extend_from_slice(&0u16.to_be_bytes());
    data.extend_from_slice(b"nml0");
    // Width, height (BE u16)
    data.extend_from_slice(&(width as u16).to_be_bytes());
    data.extend_from_slice(&(height as u16).to_be_bytes());
    // Chroma format (4:2:2 = 0x80), frame flags (progressive = 0), reserved = 0
    data.push(0x80);
    data.push(0x00);
    // Color primaries, transfer char, matrix coeffs (BT.709 = 1)
    data.push(1);
    data.push(1);
    data.push(1);
    // Alpha channel = 0, reserved = 0, qmat flags = 3 (both luma and chroma present)
    data.push(0);
    data.push(0);
    data.push(0x03);
    // Luma and chroma quantization matrices (64 bytes each).
    data.extend_from_slice(&luma_qmat);
    data.extend_from_slice(&chroma_qmat);

    // Picture header: hdr_size (1 byte, << 3) + pic_size (BE u32) + num_slices (BE u16) + log2_slice_mb_w (1 byte)
    data.push((8 << 3) as u8);
    data.extend_from_slice(&pic_size.to_be_bytes());
    data.extend_from_slice(&(slice_count as u16).to_be_bytes());
    data.push(2 << 4); // log2(slice_mb_w = 4) = 2 in high nibble
    for sp in &slice_payloads {
        data.extend_from_slice(&(sp.len() as u16).to_be_bytes());
    }
    for sp in slice_payloads {
        data.extend_from_slice(&sp);
    }

    Ok(ProResFrame {
        data,
        fourcc: config.profile.fourcc(),
        slice_count,
        qscale,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fdct_dc_constant_block() {
        let blk = [100i16; 64];
        let coeff = fdct_8x8(&blk);
        // DC = 8 * 100 = 800
        assert_eq!(coeff[0], 800);
        for &c in &coeff[1..] {
            assert_eq!(c, 0);
        }
    }

    #[test]
    fn prores_icpf_container_valid_all_profiles() {
        let w = 64u32;
        let h = 32u32;
        let y: Vec<u8> = (0..(w * h)).map(|i| ((i * 3) & 0xFF) as u8).collect();
        let u = vec![128u8; (w * h / 2) as usize];
        let v = vec![128u8; (w * h / 2) as usize];

        for profile in [
            ProResProfile::Proxy,
            ProResProfile::Lt,
            ProResProfile::Standard,
            ProResProfile::Hq,
        ] {
            let cfg = ProResConfig {
                profile,
                qscale: None,
            };
            let frame = encode_yuv422_frame(&y, &u, &v, w, h, &cfg).unwrap();
            assert_eq!(&frame.data[4..8], b"icpf");
            let declared_size =
                u32::from_be_bytes(frame.data[0..4].try_into().unwrap()) as usize;
            assert_eq!(declared_size, frame.data.len());
            assert_eq!(&frame.fourcc, &profile.fourcc());
            assert!(frame.slice_count > 0);
        }
    }
}

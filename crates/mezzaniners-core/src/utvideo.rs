//! Pure-Rust UtVideo intra-frame lossless video encoder (`ULRG`, `ULRA`, `ULY0`, `ULY2`).
//!
//! Matches the UtVideo bitstream specification (`libavcodec/utvideoenc.c` / `utvideodec.c`):
//! - Color decorrelation for RGB/RGBA: `G`, `B - G + 0x80`, `R - G + 0x80`, `[A]`
//! - Prediction modes: `PREDICT_NONE` (0), `PREDICT_LEFT` (1), `PREDICT_MEDIAN` (3)
//! - Canonical Huffman coding per plane (256-byte code-length table + 32-bit LE packed words)
//! - Multi-slice framing with per-slice end offsets and trailing 4-byte frame flags

use crate::bitstream::LeWordBitWriter;
use crate::Error;

/// UtVideo pixel format / FourCC variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UtVideoFormat {
    /// Planar 8-bit RGB (`ULRG`).
    Ulrg,
    /// Planar 8-bit RGBA (`ULRA`).
    Ulra,
    /// Planar 8-bit YUV 4:2:0 (`ULY0`).
    Uly0,
    /// Planar 8-bit YUV 4:2:2 (`ULY2`).
    Uly2,
}

impl UtVideoFormat {
    /// Returns the 4-byte ASCII FourCC tag.
    #[inline]
    pub const fn fourcc(self) -> [u8; 4] {
        match self {
            Self::Ulrg => *b"ULRG",
            Self::Ulra => *b"ULRA",
            Self::Uly0 => *b"ULY0",
            Self::Uly2 => *b"ULY2",
        }
    }

    /// Returns the number of color planes.
    #[inline]
    pub const fn planes(self) -> usize {
        match self {
            Self::Ulra => 4,
            Self::Ulrg | Self::Uly0 | Self::Uly2 => 3,
        }
    }
}

/// UtVideo spatial prediction mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum UtVideoPrediction {
    /// No prediction (raw residual).
    None = 0,
    /// Left pixel predictor (with top-edge fallback).
    Left = 1,
    /// Gradient/median predictor (`left + top - top_left` clamped to `[min, max]`).
    Median = 3,
}

/// UtVideo encoder configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UtVideoConfig {
    /// Output FourCC format.
    pub format: UtVideoFormat,
    /// Prediction mode (Left or Median recommended).
    pub prediction: UtVideoPrediction,
    /// Number of horizontal slices (1..=256).
    pub slices: u8,
}

impl Default for UtVideoConfig {
    fn default() -> Self {
        Self {
            format: UtVideoFormat::Ulrg,
            prediction: UtVideoPrediction::Left,
            slices: 1,
        }
    }
}

/// Result of encoding a single UtVideo frame.
#[derive(Debug, Clone)]
pub struct UtVideoPacket {
    /// Encoded frame packet bytes (AVI / MKV compatible).
    pub data: Vec<u8>,
    /// Stream extradata (16 bytes for `ULRG`/`ULRA`/`ULY0`/`ULY2` AVI/MKV headers).
    pub extradata: [u8; 16],
    /// FourCC tag.
    pub fourcc: [u8; 4],
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
}

/// UtVideo encoder metadata version written into the 16-byte extradata header.
const UTVIDEO_EXTRADATA_VERSION: u32 = 0x0100_00F0;
/// Compression type: Huffman coding.
const COMP_HUFF: u32 = 1;

/// Builds the 16-byte UtVideo extradata header expected by FFmpeg's `utvideodec`.
pub fn build_extradata(format: UtVideoFormat, config: &UtVideoConfig) -> [u8; 16] {
    let mut ext = [0u8; 16];
    // [0..4]: encoder version (LE)
    ext[0..4].copy_from_slice(&UTVIDEO_EXTRADATA_VERSION.to_le_bytes());
    // [4..8]: original format FourCC
    let orig_fmt = match format {
        UtVideoFormat::Ulrg => *b"RGB ",
        UtVideoFormat::Ulra => *b"RGBA",
        UtVideoFormat::Uly0 => *b"YV12",
        UtVideoFormat::Uly2 => *b"YUY2",
    };
    ext[4..8].copy_from_slice(&orig_fmt);
    // [8..12]: frame_info_size = 4 (LE)
    ext[8..12].copy_from_slice(&4u32.to_le_bytes());
    // [12..16]: flags (LE): bits 0..8 = compression type (1 = Huffman),
    // bits 8..16 = (slices - 1) for header flags, bit 24 = interlace (0 = progressive).
    let flags = (COMP_HUFF) | (u32::from(config.slices.saturating_sub(1)) << 8);
    ext[12..16].copy_from_slice(&flags.to_le_bytes());
    ext
}

/// Median of three integers.
#[inline]
fn median3(a: i32, b: i32, c: i32) -> i32 {
    let lo = a.min(b);
    let hi = a.max(b);
    if c < lo {
        lo
    } else if c > hi {
        hi
    } else {
        c
    }
}

/// Encodes a single byte plane using UtVideo's spatial prediction directly into `out`,
/// updating `counts` in the same pass to avoid a second scan over residuals.
fn predict_plane_and_count(
    src: &[u8],
    width: usize,
    height: usize,
    prediction: UtVideoPrediction,
    out: &mut Vec<u8>,
    counts: &mut [u64; 256],
) {
    match prediction {
        UtVideoPrediction::None => {
            out.extend_from_slice(src);
            for &b in src {
                counts[b as usize] += 1;
            }
        }
        UtVideoPrediction::Left => {
            if let Some((&first, rest)) = src.split_first() {
                let r0 = first.wrapping_sub(0x80);
                out.push(r0);
                counts[r0 as usize] += 1;
                let mut prev = first;
                for &cur in rest {
                    let r = cur.wrapping_sub(prev);
                    out.push(r);
                    counts[r as usize] += 1;
                    prev = cur;
                }
            }
        }
        UtVideoPrediction::Median => {
            for y in 0..height {
                let row = &src[y * width..(y + 1) * width];
                if y == 0 {
                    let r0 = row[0].wrapping_sub(0x80);
                    out.push(r0);
                    counts[r0 as usize] += 1;
                    for x in 1..width {
                        let r = row[x].wrapping_sub(row[x - 1]);
                        out.push(r);
                        counts[r as usize] += 1;
                    }
                } else {
                    let prev_row = &src[(y - 1) * width..y * width];
                    let r0 = row[0].wrapping_sub(prev_row[0]);
                    out.push(r0);
                    counts[r0 as usize] += 1;
                    for x in 1..width {
                        let left = i32::from(row[x - 1]);
                        let top = i32::from(prev_row[x]);
                        let tl = i32::from(prev_row[x - 1]);
                        let pred = median3(left, top, left + top - tl) as u8;
                        let r = row[x].wrapping_sub(pred);
                        out.push(r);
                        counts[r as usize] += 1;
                    }
                }
            }
        }
    }
}

/// Decodes predicted residuals back into the original byte plane (used for lossless self-tests).
pub fn unpred_plane(
    residuals: &[u8],
    width: usize,
    height: usize,
    prediction: UtVideoPrediction,
    out: &mut Vec<u8>,
) {
    out.clear();
    out.resize(width * height, 0);
    match prediction {
        UtVideoPrediction::None => {
            out.copy_from_slice(residuals);
        }
        UtVideoPrediction::Left => {
            if !residuals.is_empty() {
                out[0] = residuals[0].wrapping_add(0x80);
                for i in 1..residuals.len() {
                    out[i] = residuals[i].wrapping_add(out[i - 1]);
                }
            }
        }
        UtVideoPrediction::Median => {
            for y in 0..height {
                let base = y * width;
                if y == 0 {
                    out[base] = residuals[base].wrapping_add(0x80);
                    for x in 1..width {
                        out[base + x] = residuals[base + x].wrapping_add(out[base + x - 1]);
                    }
                } else {
                    let prev = base - width;
                    out[base] = residuals[base].wrapping_add(out[prev]);
                    for x in 1..width {
                        let left = i32::from(out[base + x - 1]);
                        let top = i32::from(out[prev + x]);
                        let tl = i32::from(out[prev + x - 1]);
                        let pred = median3(left, top, left + top - tl) as u8;
                        out[base + x] = residuals[base + x].wrapping_add(pred);
                    }
                }
            }
        }
    }
}

/// Builds a canonical Huffman code-length table (max code length 24 bits) for 256 byte symbols.
/// Returns `(lengths, codes)` where `codes[sym]` is the MSB-aligned canonical code of `lengths[sym]` bits.
///
/// Unused symbols have `lengths[sym] == 0`.
/// If only a single symbol occurs, it receives length `0` (UtVideo special-case: 255 in table).
pub fn build_huffman_table(counts: &[u64; 256]) -> ([u8; 256], [u32; 256]) {
    let mut active: Vec<(u64, u16)> = Vec::with_capacity(256);
    for (sym, &c) in counts.iter().enumerate() {
        if c > 0 {
            active.push((c, sym as u16));
        }
    }

    let mut lengths = [0u8; 256];
    let mut codes = [0u32; 256];

    if active.is_empty() {
        return (lengths, codes);
    }

    if active.len() == 1 {
        // Single-symbol plane: represented with length 0 and zero bits emitted per sample.
        lengths[active[0].1 as usize] = 0;
        return (lengths, codes);
    }

    // Standard Huffman tree construction via simple sorted array merge.
    struct Node {
        weight: u64,
        left: i32,
        right: i32,
        sym: i32,
    }

    let mut nodes: Vec<Node> = Vec::with_capacity(active.len() * 2);
    let mut queue: Vec<(u64, usize)> = Vec::with_capacity(active.len());

    for &(w, s) in &active {
        let idx = nodes.len();
        nodes.push(Node {
            weight: w,
            left: -1,
            right: -1,
            sym: i32::from(s),
        });
        queue.push((w, idx));
    }

    while queue.len() > 1 {
        queue.sort_by_key(|&(w, idx)| (w, idx));
        let (w1, i1) = queue.remove(0);
        let (w2, i2) = queue.remove(0);
        let parent = nodes.len();
        nodes.push(Node {
            weight: w1.saturating_add(w2),
            left: i1 as i32,
            right: i2 as i32,
            sym: -1,
        });
        queue.push((nodes[parent].weight, parent));
    }

    // Traverse to compute initial code lengths.
    let root = queue[0].1;
    let mut stack: Vec<(usize, u8)> = vec![(root, 0)];
    let mut max_len = 0u8;
    while let Some((idx, depth)) = stack.pop() {
        let node = &nodes[idx];
        if node.sym >= 0 {
            let d = depth.max(1);
            lengths[node.sym as usize] = d;
            if d > max_len {
                max_len = d;
            }
        } else {
            if node.left >= 0 {
                stack.push((node.left as usize, depth + 1));
            }
            if node.right >= 0 {
                stack.push((node.right as usize, depth + 1));
            }
        }
    }

    // Clamp code lengths to <= 24 bits (UtVideo limit) using Kraft-sum redistribution.
    const MAX_LEN: u8 = 24;
    if max_len > MAX_LEN {
        let mut bl_count = [0i32; 65];
        for &l in &lengths {
            if l > 0 {
                bl_count[l as usize] += 1;
            }
        }
        for bits in (usize::from(MAX_LEN) + 1..=usize::from(max_len)).rev() {
            while bl_count[bits] > 0 {
                let mut j = bits - 2;
                while bl_count[j] == 0 {
                    j -= 1;
                }
                bl_count[bits] -= 2;
                bl_count[bits - 1] += 1;
                bl_count[j + 1] += 2;
                bl_count[j] -= 1;
            }
        }
        // Reassign lengths sorted by frequency (highest frequency -> shortest length).
        active.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut pos = 0usize;
        for (bits, &count) in bl_count.iter().enumerate().take(usize::from(MAX_LEN) + 1).skip(1) {
            for _ in 0..count {
                if pos < active.len() {
                    lengths[active[pos].1 as usize] = bits as u8;
                    pos += 1;
                }
            }
        }
    }

    // Assign canonical Huffman codes sorted by (length, symbol) matching UtVideo's
    // `utvideo_build_huff` ordering.
    let mut bl_count = [0u32; 25];
    for &l in &lengths {
        if l > 0 {
            bl_count[l as usize] += 1;
        }
    }
    let mut next_code = [0u32; 25];
    let mut code = 0u32;
    for bits in 1..=24 {
        code = (code + bl_count[bits - 1]) << 1;
        next_code[bits] = code;
    }
    // Assign UtVideo canonical Huffman codes sorted by (length ASC, symbol ASC)
    // using bitwise-complemented codewords (matching FFmpeg's `ff_utvideo_build_huff`).
    for (sym, &l) in lengths.iter().enumerate() {
        if l > 0 {
            let mask = (1u32 << l) - 1;
            codes[sym] = (!next_code[l as usize]) & mask;
            next_code[l as usize] += 1;
        }
    }

    (lengths, codes)
}

/// Encodes a single UtVideo plane (1 or more slices) and appends to `out`.
fn encode_plane(
    plane_data: &[u8],
    width: usize,
    height: usize,
    config: &UtVideoConfig,
    out: &mut Vec<u8>,
) {
    let slices = (config.slices.max(1) as usize).min(height.max(1));
    let mut residuals = Vec::with_capacity(width * height);
    let mut slice_ranges = Vec::with_capacity(slices);
    let mut counts = [0u64; 256];

    for s in 0..slices {
        let y0 = (height * s) / slices;
        let y1 = (height * (s + 1)) / slices;
        let slice_h = y1 - y0;
        let slice_src = &plane_data[y0 * width..y1 * width];
        let start = residuals.len();
        predict_plane_and_count(
            slice_src,
            width,
            slice_h,
            config.prediction,
            &mut residuals,
            &mut counts,
        );
        slice_ranges.push(start..residuals.len());
    }

    let (lengths, codes) = build_huffman_table(&counts);
    let distinct = counts.iter().filter(|&&c| c > 0).count();

    // Write 256-byte Huffman code-length table.
    // UtVideo encodes unused symbols as 0xFF (255), single-symbol active as 0.
    if distinct == 1 {
        let solo = counts.iter().position(|&c| c > 0).unwrap_or(0);
        for sym in 0..256 {
            out.push(if sym == solo { 0 } else { 0xFF });
        }
    } else {
        for &l in &lengths {
            out.push(if l == 0 { 0xFF } else { l });
        }
    }

    // Reserve space for slice end offsets (u32 LE per slice).
    let offsets_pos = out.len();
    out.resize(offsets_pos + slices * 4, 0);

    // Encode each slice into 32-bit LE packed words.
    let data_start = out.len();
    for (s, range) in slice_ranges.iter().enumerate() {
        if distinct > 1 {
            let mut bw = LeWordBitWriter::with_capacity(range.len());
            for &sym in &residuals[range.clone()] {
                let len = u32::from(lengths[sym as usize]);
                let code = codes[sym as usize];
                bw.put_bits_msb(len, code);
            }
            let packed = bw.finish();
            out.extend_from_slice(&packed);
        }
        let end_off = (out.len() - data_start) as u32;
        let off_idx = offsets_pos + s * 4;
        out[off_idx..off_idx + 4].copy_from_slice(&end_off.to_le_bytes());
    }
}

/// Encodes a packed RGB24 (`width * height * 3`) or RGBA32 (`width * height * 4`) frame
/// into a UtVideo `ULRG` or `ULRA` packet.
pub fn encode_rgb_frame(
    rgb: &[u8],
    width: u32,
    height: u32,
    has_alpha: bool,
    config: &UtVideoConfig,
) -> Result<UtVideoPacket, Error> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return Err(Error::InvalidDimensions);
    }
    let bpp = if has_alpha { 4 } else { 3 };
    let expected = w.checked_mul(h).and_then(|p| p.checked_mul(bpp)).ok_or(Error::InvalidDimensions)?;
    if rgb.len() < expected {
        return Err(Error::BufferTooSmall {
            expected,
            actual: rgb.len(),
        });
    }

    let format = if has_alpha {
        UtVideoFormat::Ulra
    } else {
        UtVideoFormat::Ulrg
    };

    let pixels = w * h;
    let mut g_plane = Vec::with_capacity(pixels);
    let mut b_plane = Vec::with_capacity(pixels);
    let mut r_plane = Vec::with_capacity(pixels);
    let mut a_plane = if has_alpha {
        Vec::with_capacity(pixels)
    } else {
        Vec::new()
    };

    // UtVideo RGB decorrelation: (G, B - G + 0x80, R - G + 0x80[, A])
    for px in rgb[..expected].chunks_exact(bpp) {
        let r = px[0];
        let g = px[1];
        let b = px[2];
        g_plane.push(g);
        b_plane.push(b.wrapping_sub(g).wrapping_add(0x80));
        r_plane.push(r.wrapping_sub(g).wrapping_add(0x80));
        if has_alpha {
            a_plane.push(px[3]);
        }
    }

    let mut data = Vec::with_capacity(expected / 2 + 1024);
    encode_plane(&g_plane, w, h, config, &mut data);
    encode_plane(&b_plane, w, h, config, &mut data);
    encode_plane(&r_plane, w, h, config, &mut data);
    if has_alpha {
        encode_plane(&a_plane, w, h, config, &mut data);
    }

    // Trailing 4-byte frame_info header: byte 1 = prediction mode, rest reserved.
    let frame_info = u32::from(config.prediction as u8) << 8;
    data.extend_from_slice(&frame_info.to_le_bytes());

    Ok(UtVideoPacket {
        data,
        extradata: build_extradata(format, config),
        fourcc: format.fourcc(),
        width,
        height,
    })
}

/// Encodes planar YUV 4:2:0 (`ULY0`) or YUV 4:2:2 (`ULY2`) frames.
pub fn encode_yuv_frame(
    y_plane: &[u8],
    u_plane: &[u8],
    v_plane: &[u8],
    width: u32,
    height: u32,
    format: UtVideoFormat,
    config: &UtVideoConfig,
) -> Result<UtVideoPacket, Error> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return Err(Error::InvalidDimensions);
    }
    let (cw, ch) = match format {
        UtVideoFormat::Uly0 => {
            if w % 2 != 0 || h % 2 != 0 {
                return Err(Error::InvalidDimensions);
            }
            (w / 2, h / 2)
        }
        UtVideoFormat::Uly2 => {
            if w % 2 != 0 {
                return Err(Error::InvalidDimensions);
            }
            (w / 2, h)
        }
        _ => return Err(Error::UnsupportedFormat),
    };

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

    let mut data = Vec::with_capacity(w * h + 1024);
    encode_plane(&y_plane[..w * h], w, h, config, &mut data);
    encode_plane(&u_plane[..cw * ch], cw, ch, config, &mut data);
    encode_plane(&v_plane[..cw * ch], cw, ch, config, &mut data);

    let frame_info = u32::from(config.prediction as u8) << 8;
    data.extend_from_slice(&frame_info.to_le_bytes());

    Ok(UtVideoPacket {
        data,
        extradata: build_extradata(format, config),
        fourcc: format.fourcc(),
        width,
        height,
    })
}

/// Decodes a single plane encoded by `encode_plane` back into raw bytes (for lossless verification).
pub fn decode_plane_for_test(
    encoded: &[u8],
    pos: &mut usize,
    width: usize,
    height: usize,
    slices: usize,
    prediction: UtVideoPrediction,
) -> Result<Vec<u8>, Error> {
    if *pos + 256 + slices * 4 > encoded.len() {
        return Err(Error::InvalidBitstream);
    }
    let len_table = &encoded[*pos..*pos + 256];
    *pos += 256;

    let mut offsets = Vec::with_capacity(slices);
    for _ in 0..slices {
        let off = u32::from_le_bytes([
            encoded[*pos],
            encoded[*pos + 1],
            encoded[*pos + 2],
            encoded[*pos + 3],
        ]) as usize;
        *pos += 4;
        offsets.push(off);
    }

    let data_start = *pos;
    let total_bytes = *offsets.last().unwrap_or(&0);
    if data_start + total_bytes > encoded.len() {
        return Err(Error::InvalidBitstream);
    }
    *pos += total_bytes;

    // Check single-symbol shortcut.
    let solo = len_table.iter().position(|&l| l == 0);
    if let Some(sym) = solo {
        let residuals = vec![sym as u8; width * height];
        let mut out = Vec::new();
        for s in 0..slices {
            let y0 = (height * s) / slices;
            let y1 = (height * (s + 1)) / slices;
            let mut slice_out = Vec::new();
            unpred_plane(&residuals[y0 * width..y1 * width], width, y1 - y0, prediction, &mut slice_out);
            out.extend_from_slice(&slice_out);
        }
        return Ok(out);
    }

    // Reconstruct canonical codes.
    let mut bl_count = [0u32; 25];
    let mut lengths = [0u8; 256];
    for (sym, &l) in len_table.iter().enumerate() {
        if l != 0xFF && l <= 24 {
            lengths[sym] = l;
            bl_count[l as usize] += 1;
        }
    }
    let mut next_code = [0u32; 25];
    let mut code = 0u32;
    for bits in 1..=24 {
        code = (code + bl_count[bits - 1]) << 1;
        next_code[bits] = code;
    }
    let mut decode_map = std::collections::HashMap::<(u8, u32), u8>::new();
    for (sym, &l) in lengths.iter().enumerate() {
        if l > 0 {
            let mask = (1u32 << l) - 1;
            let c = (!next_code[l as usize]) & mask;
            decode_map.insert((l, c), sym as u8);
            next_code[l as usize] += 1;
        }
    }

    let mut out = Vec::with_capacity(width * height);
    let mut prev_off = 0usize;
    for s in 0..slices {
        let y0 = (height * s) / slices;
        let y1 = (height * (s + 1)) / slices;
        let slice_pixels = width * (y1 - y0);
        let slice_bytes = &encoded[data_start + prev_off..data_start + offsets[s]];
        prev_off = offsets[s];

        let mut bit_buf = 0u64;
        let mut bits_left = 0u32;
        let mut word_pos = 0usize;
        let mut slice_res = Vec::with_capacity(slice_pixels);

        for _ in 0..slice_pixels {
            let mut cur_code = 0u32;
            let mut found = None;
            for len in 1..=24u8 {
                if bits_left == 0 {
                    if word_pos + 4 <= slice_bytes.len() {
                        let w = u32::from_le_bytes([
                            slice_bytes[word_pos],
                            slice_bytes[word_pos + 1],
                            slice_bytes[word_pos + 2],
                            slice_bytes[word_pos + 3],
                        ]);
                        bit_buf = (bit_buf << 32) | u64::from(w);
                        bits_left += 32;
                        word_pos += 4;
                    } else {
                        break;
                    }
                }
                bits_left -= 1;
                let bit = ((bit_buf >> bits_left) & 1) as u32;
                cur_code = (cur_code << 1) | bit;
                if let Some(&sym) = decode_map.get(&(len, cur_code)) {
                    found = Some(sym);
                    break;
                }
            }
            slice_res.push(found.ok_or(Error::InvalidBitstream)?);
        }

        let mut slice_out = Vec::new();
        unpred_plane(&slice_res, width, y1 - y0, prediction, &mut slice_out);
        out.extend_from_slice(&slice_out);
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ulrg_roundtrip_bit_exact() {
        let w = 32u32;
        let h = 24u32;
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                rgb.push(((x * 7 + y * 3) & 0xFF) as u8);
                rgb.push(((x * 5 + y * 11) & 0xFF) as u8);
                rgb.push(((x * 13 + y * 2) & 0xFF) as u8);
            }
        }
        let cfg = UtVideoConfig {
            format: UtVideoFormat::Ulrg,
            prediction: UtVideoPrediction::Left,
            slices: 2,
        };
        let pkt = encode_rgb_frame(&rgb, w, h, false, &cfg).expect("encode");
        assert_eq!(&pkt.fourcc, b"ULRG");
        assert_eq!(pkt.extradata.len(), 16);

        let mut pos = 0usize;
        let g = decode_plane_for_test(&pkt.data, &mut pos, w as usize, h as usize, 2, cfg.prediction).unwrap();
        let bg = decode_plane_for_test(&pkt.data, &mut pos, w as usize, h as usize, 2, cfg.prediction).unwrap();
        let rg = decode_plane_for_test(&pkt.data, &mut pos, w as usize, h as usize, 2, cfg.prediction).unwrap();
        assert_eq!(pos + 4, pkt.data.len());

        for i in 0..(w * h) as usize {
            let dec_g = g[i];
            let dec_b = bg[i].wrapping_sub(0x80).wrapping_add(dec_g);
            let dec_r = rg[i].wrapping_sub(0x80).wrapping_add(dec_g);
            assert_eq!(dec_r, rgb[i * 3]);
            assert_eq!(dec_g, rgb[i * 3 + 1]);
            assert_eq!(dec_b, rgb[i * 3 + 2]);
        }
    }

    #[test]
    fn uly0_median_roundtrip_solid_color() {
        let w = 16u32;
        let h = 16u32;
        let y = vec![128u8; (w * h) as usize];
        let u = vec![100u8; (w * h / 4) as usize];
        let v = vec![150u8; (w * h / 4) as usize];
        let cfg = UtVideoConfig {
            format: UtVideoFormat::Uly0,
            prediction: UtVideoPrediction::Median,
            slices: 1,
        };
        let pkt = encode_yuv_frame(&y, &u, &v, w, h, UtVideoFormat::Uly0, &cfg).unwrap();
        assert_eq!(&pkt.fourcc, b"ULY0");
        let mut pos = 0;
        let dy = decode_plane_for_test(&pkt.data, &mut pos, 16, 16, 1, cfg.prediction).unwrap();
        let du = decode_plane_for_test(&pkt.data, &mut pos, 8, 8, 1, cfg.prediction).unwrap();
        let dv = decode_plane_for_test(&pkt.data, &mut pos, 8, 8, 1, cfg.prediction).unwrap();
        assert_eq!(dy, y);
        assert_eq!(du, u);
        assert_eq!(dv, v);
    }
}

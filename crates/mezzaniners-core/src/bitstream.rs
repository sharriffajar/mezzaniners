//! Safe bitstream I/O and CRC-32/IEEE helpers for mezzanine codecs.

/// Standard IEEE 802.3 CRC-32 polynomial (reflected).
const CRC32_POLY: u32 = 0xEDB8_8320;

/// Precomputed CRC-32/IEEE lookup table (256 entries).
const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut j = 0;
        while j < 8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ CRC32_POLY;
            } else {
                crc >>= 1;
            }
            j += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

/// Computes CRC-32/IEEE checksum over `data`.
#[inline]
pub fn crc32_ieee(data: &[u8]) -> u32 {
    crc32_ieee_update(0, data)
}

/// Incrementally updates a CRC-32/IEEE checksum.
#[inline]
pub fn crc32_ieee_update(prev_crc: u32, data: &[u8]) -> u32 {
    let mut crc = !prev_crc;
    for &b in data {
        let idx = ((crc ^ u32::from(b)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC32_TABLE[idx];
    }
    !crc
}

/// Computes the FFV1 CRC-32 (standard MPEG-2 / big-endian bit order polynomial `0x04C1_1DB7`).
/// Note: FFV1 v3 specification uses the reflected IEEE CRC-32 on the slice payload
/// (with initial value `0`, matching `av_crc(av_crc_get_table(AV_CRC_32_IEEE), 0, buf, len)`).
#[inline]
pub fn ffv1_crc32(data: &[u8]) -> u32 {
    // FFmpeg's `av_crc(AV_CRC_32_IEEE, 0, ...)` uses the reflected polynomial 0xEDB88320
    // with init=0 and no final XOR (equivalent to !crc32_ieee_raw).
    let mut crc = 0u32;
    for &b in data {
        let idx = ((crc ^ u32::from(b)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC32_TABLE[idx];
    }
    crc
}

/// MSB-first bit writer backed by a `Vec<u8>`.
#[derive(Debug, Default, Clone)]
pub struct BitWriter {
    buf: Vec<u8>,
    bit_buf: u64,
    bits_in_buf: u32,
}

impl BitWriter {
    /// Creates a new empty `BitWriter`.
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a new `BitWriter` with pre-allocated byte capacity.
    #[inline]
    pub fn with_capacity(bytes: usize) -> Self {
        Self {
            buf: Vec::with_capacity(bytes),
            bit_buf: 0,
            bits_in_buf: 0,
        }
    }

    /// Writes `nbits` (1..=32) from the low bits of `value`, MSB first.
    #[inline]
    pub fn put_bits(&mut self, nbits: u32, value: u32) {
        debug_assert!(nbits <= 32);
        if nbits == 0 {
            return;
        }
        let mask = if nbits == 32 {
            u64::from(u32::MAX)
        } else {
            (1u64 << nbits) - 1
        };
        self.bit_buf = (self.bit_buf << nbits) | (u64::from(value) & mask);
        self.bits_in_buf += nbits;
        while self.bits_in_buf >= 8 {
            self.bits_in_buf -= 8;
            self.buf.push((self.bit_buf >> self.bits_in_buf) as u8);
        }
    }

    /// Writes a single bit (0 or 1).
    #[inline]
    pub fn put_bit(&mut self, bit: bool) {
        self.put_bits(1, u32::from(bit));
    }

    /// Flushes remaining partial byte with zero padding bits.
    #[inline]
    pub fn flush_zero(&mut self) {
        if self.bits_in_buf > 0 {
            let pad = 8 - self.bits_in_buf;
            self.buf.push((self.bit_buf << pad) as u8);
            self.bits_in_buf = 0;
            self.bit_buf = 0;
        }
    }

    /// Returns the number of complete bytes written so far (excluding pending bits).
    #[inline]
    pub fn byte_len(&self) -> usize {
        self.buf.len()
    }

    /// Returns the total number of bits written so far.
    #[inline]
    pub fn bit_len(&self) -> usize {
        self.buf.len() * 8 + self.bits_in_buf as usize
    }

    /// Flushes zero padding and returns the underlying byte vector.
    #[inline]
    pub fn finish(mut self) -> Vec<u8> {
        self.flush_zero();
        self.buf
    }

    /// Flushes zero padding and returns a slice of the written bytes.
    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf
    }
}

/// LSB-first bit writer (used by UtVideo Huffman coding, packed into 32-bit LE words).
///
/// UtVideo stores Huffman codewords MSB-first inside little-endian 32-bit words
/// (equivalent to reading bits from the MSB of each LE u32 in FFmpeg's `init_get_bits`
/// after `bswap32`, i.e., `GET_BITS_LE` in UtVideo).
#[derive(Debug, Default, Clone)]
pub struct LeWordBitWriter {
    buf: Vec<u8>,
    bit_buf: u64,
    bits_in_buf: u32,
}

impl LeWordBitWriter {
    /// Creates a new writer with pre-allocated byte capacity.
    #[inline]
    pub fn with_capacity(bytes: usize) -> Self {
        Self {
            buf: Vec::with_capacity(bytes),
            bit_buf: 0,
            bits_in_buf: 0,
        }
    }

    /// Writes `nbits` (0..=25) MSB-first into the 32-bit LE word stream.
    #[inline]
    pub fn put_bits_msb(&mut self, nbits: u32, value: u32) {
        debug_assert!(nbits <= 25);
        if nbits == 0 {
            return;
        }
        let mask = (1u64 << nbits) - 1;
        self.bit_buf = (self.bit_buf << nbits) | (u64::from(value) & mask);
        self.bits_in_buf += nbits;
        while self.bits_in_buf >= 32 {
            self.bits_in_buf -= 32;
            let word = (self.bit_buf >> self.bits_in_buf) as u32;
            self.buf.extend_from_slice(&word.to_le_bytes());
        }
    }

    /// Flushes any remaining bits in the final 32-bit LE word (zero-padded in LSBs).
    #[inline]
    pub fn finish(mut self) -> Vec<u8> {
        if self.bits_in_buf > 0 {
            let pad = 32 - self.bits_in_buf;
            let word = (self.bit_buf << pad) as u32;
            self.buf.extend_from_slice(&word.to_le_bytes());
            self.bits_in_buf = 0;
            self.bit_buf = 0;
        }
        self.buf
    }
}

/// MSB-first bit reader over a byte slice.
#[derive(Debug, Clone)]
pub struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit_buf: u64,
    bits_left: u32,
}

impl<'a> BitReader<'a> {
    /// Creates a new `BitReader` over `data`.
    #[inline]
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bit_buf: 0,
            bits_left: 0,
        }
    }

    #[inline]
    fn refill(&mut self) {
        while self.bits_left <= 56 && self.pos < self.data.len() {
            self.bit_buf = (self.bit_buf << 8) | u64::from(self.data[self.pos]);
            self.pos += 1;
            self.bits_left += 8;
        }
    }

    /// Reads `nbits` (1..=32) MSB first. Returns `None` if insufficient bits remain.
    #[inline]
    pub fn get_bits(&mut self, nbits: u32) -> Option<u32> {
        if nbits == 0 {
            return Some(0);
        }
        self.refill();
        if self.bits_left < nbits {
            return None;
        }
        self.bits_left -= nbits;
        let mask = if nbits == 32 {
            u64::from(u32::MAX)
        } else {
            (1u64 << nbits) - 1
        };
        Some(((self.bit_buf >> self.bits_left) & mask) as u32)
    }

    /// Reads a single bit. Returns `None` at EOF.
    #[inline]
    pub fn get_bit(&mut self) -> Option<bool> {
        self.get_bits(1).map(|b| b != 0)
    }

    /// Returns total bits remaining.
    #[inline]
    pub fn bits_remaining(&self) -> usize {
        self.bits_left as usize + (self.data.len() - self.pos) * 8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_ieee_known_vector() {
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32_ieee(b""), 0x0000_0000);
    }

    #[test]
    fn bit_writer_reader_roundtrip() {
        let mut bw = BitWriter::new();
        bw.put_bits(3, 0b101);
        bw.put_bits(5, 0b10011);
        bw.put_bits(12, 0xABC);
        bw.put_bit(true);
        bw.put_bits(16, 0x1234);
        let bytes = bw.finish();

        let mut br = BitReader::new(&bytes);
        assert_eq!(br.get_bits(3), Some(0b101));
        assert_eq!(br.get_bits(5), Some(0b10011));
        assert_eq!(br.get_bits(12), Some(0xABC));
        assert_eq!(br.get_bit(), Some(true));
        assert_eq!(br.get_bits(16), Some(0x1234));
    }

    #[test]
    fn le_word_bit_writer_layout() {
        let mut bw = LeWordBitWriter::with_capacity(8);
        bw.put_bits_msb(8, 0xAB);
        bw.put_bits_msb(8, 0xCD);
        let bytes = bw.finish();
        assert_eq!(bytes.len(), 4);
        assert_eq!(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]), 0xABCD_0000);
    }
}

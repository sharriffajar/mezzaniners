//! Core pure-Rust engine for `mezzaniners`.
//! Targets FFmpeg surface: `libavcodec/ffv1enc.c, proresenc_kostya.c, utvideoenc.c`.
//!
//! Zero unsafe code, zero external crate dependencies.

#![forbid(unsafe_code)]

pub mod bitstream;
pub mod ffv1;
pub mod prores;
pub mod utvideo;

/// Crate version string.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// FFmpeg rewrite map node ID.
pub const MAP_ID: &str = "venc-mezzanine";

/// Errors returned by mezzanine encoders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Width or height is zero, overflows, or violates chroma alignment.
    InvalidDimensions,
    /// Input pixel buffer is smaller than required for the declared format/dimensions.
    BufferTooSmall { expected: usize, actual: usize },
    /// Pixel format is not supported by the selected encoder entrypoint.
    UnsupportedFormat,
    /// Malformed or truncated bitstream encountered during decoding.
    InvalidBitstream,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidDimensions => write!(f, "invalid frame dimensions"),
            Self::BufferTooSmall { expected, actual } => {
                write!(f, "buffer too small: expected {expected} bytes, got {actual}")
            }
            Self::UnsupportedFormat => write!(f, "unsupported pixel format"),
            Self::InvalidBitstream => write!(f, "invalid or truncated bitstream"),
        }
    }
}

impl std::error::Error for Error {}

/// Converts packed RGB24 into planar YUV 4:2:2 (BT.601 limited range).
pub fn rgb24_to_yuv422p(rgb: &[u8], width: usize, height: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let cw = width / 2;
    let mut y_plane = Vec::with_capacity(width * height);
    let mut u_plane = Vec::with_capacity(cw * height);
    let mut v_plane = Vec::with_capacity(cw * height);

    for row in 0..height {
        for col in 0..width {
            let idx = (row * width + col) * 3;
            let r = f32::from(rgb[idx]);
            let g = f32::from(rgb[idx + 1]);
            let b = f32::from(rgb[idx + 2]);
            let y = (16.0 + 0.257 * r + 0.504 * g + 0.098 * b).clamp(0.0, 255.0) as u8;
            y_plane.push(y);
            if col % 2 == 0 {
                let u = (128.0 - 0.148 * r - 0.291 * g + 0.439 * b).clamp(0.0, 255.0) as u8;
                let v = (128.0 + 0.439 * r - 0.368 * g - 0.071 * b).clamp(0.0, 255.0) as u8;
                u_plane.push(u);
                v_plane.push(v);
            }
        }
    }

    (y_plane, u_plane, v_plane)
}

/// Converts packed RGB24 into planar YUV 4:2:0 (BT.601 limited range).
pub fn rgb24_to_yuv420p(rgb: &[u8], width: usize, height: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let cw = width / 2;
    let ch = height / 2;
    let mut y_plane = Vec::with_capacity(width * height);
    let mut u_plane = Vec::with_capacity(cw * ch);
    let mut v_plane = Vec::with_capacity(cw * ch);

    for row in 0..height {
        for col in 0..width {
            let idx = (row * width + col) * 3;
            let r = f32::from(rgb[idx]);
            let g = f32::from(rgb[idx + 1]);
            let b = f32::from(rgb[idx + 2]);
            let y = (16.0 + 0.257 * r + 0.504 * g + 0.098 * b).clamp(0.0, 255.0) as u8;
            y_plane.push(y);
            if row % 2 == 0 && col % 2 == 0 {
                let u = (128.0 - 0.148 * r - 0.291 * g + 0.439 * b).clamp(0.0, 255.0) as u8;
                let v = (128.0 + 0.439 * r - 0.368 * g - 0.071 * b).clamp(0.0, 255.0) as u8;
                u_plane.push(u);
                v_plane.push(v);
            }
        }
    }

    (y_plane, u_plane, v_plane)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_present() {
        assert!(!VERSION.is_empty());
        assert_eq!(MAP_ID, "venc-mezzanine");
    }
}

//! Core pure-Rust engine for `mezzaniners`.
//! Targets FFmpeg surface: `libavcodec/ffv1enc.c, proresenc_kostya.c, utvideoenc.c`.

#![forbid(unsafe_code)]

/// Crate version string.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// FFmpeg rewrite map node ID.
pub const MAP_ID: &str = "venc-mezzanine";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_present() {
        assert!(!VERSION.is_empty());
        assert_eq!(MAP_ID, "venc-mezzanine");
    }
}

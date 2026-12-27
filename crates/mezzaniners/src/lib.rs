//! Public safe Rust facade for `mezzaniners`.
//!
//! Pure-Rust lossless and mezzanine video encoders:
//! - UtVideo (`ULRG`, `ULRA`, `ULY0`, `ULY2`)
//! - FFV1 v3 core (range coder, Golomb-Rice, CRC-32/IEEE, slices)
//! - ProRes 422 core (Proxy, LT, Standard, HQ)

#![forbid(unsafe_code)]

pub use mezzaniners_core::{
    bitstream, ffv1, prores, rgb24_to_yuv420p, rgb24_to_yuv422p, utvideo, Error, MAP_ID, VERSION,
};

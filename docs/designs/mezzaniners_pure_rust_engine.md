# Design: mezzaniners

## 1. Objective

Pure-Rust lossless and mezzanine video encoders targeting FFV1 v3, Apple ProRes 422/4444, and UtVideo parity with bit-exact CRC and intra-frame determinism.

Target surface: `libavcodec/ffv1enc.c, proresenc_kostya.c, utvideoenc.c` (FFmpeg map node `venc-mezzanine`).

## 2. What It Eliminates

C codec boilerplate and unsafe slice/bitstream indexing inside libavcodec mezzanine paths.

## 3. Architecture

4-crate workspace matching NVM Lab drop-in conventions:

1. `mezzaniners-core`: pure-Rust engine with `#![forbid(unsafe_code)]`.
2. `mezzaniners`: idiomatic safe Rust facade crate.
3. `mezzaniners-capi`: quarantined C ABI layer exporting locked `libmezzanine.so.0` symbols with `catch_unwind`.
4. `mezzaniners-diff-test`: differential parity & throughput benchmark runner against system reference binaries/libraries.

## 4. Verification Criteria

- Unit tests green across all crates.
- Zero `unsafe` outside `mezzaniners-capi`.
- Differential parity verified against system FFmpeg / C library.
- Clean `DT_NEEDED` without unnecessary C++ or OpenMP runtime libraries.

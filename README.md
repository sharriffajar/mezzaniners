# mezzaniners

**Pure-Rust Mezzanine Video Encoders (FFV1 / ProRes / UtVideo)**

Pure-Rust lossless and mezzanine video encoders targeting FFV1 v3, Apple ProRes 422, and UtVideo parity with bit-exact CRC and intra-frame determinism.

- **FFmpeg Map Target:** `venc-mezzanine` (`libavcodec/ffv1enc.c, proresenc_kostya.c, utvideoenc.c`)
- **Target SONAME:** `libmezzanine.so.0`
- **Design Doc:** [docs/designs/mezzaniners_pure_rust_engine.md](docs/designs/mezzaniners_pure_rust_engine.md)
- **Roadmap:** [docs/ROADMAP.md](docs/ROADMAP.md)
- **Locked ABI Symbols:** [docs/abi_symbols_lock.txt](docs/abi_symbols_lock.txt)
- **License:** Dual-licensed under MIT or Apache-2.0.

## Workspace Structure

- **`crates/mezzaniners`**: Public safe Rust facade crate (`#![forbid(unsafe_code)]`).
- **`crates/mezzaniners-core`**: Pure-Rust core engine (`#![forbid(unsafe_code)]`, zero external crates).
  - UtVideo (`ULRG`, `ULRA`, `ULY0`, `ULY2`): RGB/RGBA decorrelation, Left/Median predictors, canonical Huffman table coding, fused predict+histogram pass, AVI/MKV extradata. **Verified lossless round-trip in FFmpeg 6.1.1 (`max_err = 0`, `PSNR = inf`) across all 4 FourCCs and 7 corpus frames up to 1080p.**
  - FFV1 v3 core: binary range coder, Golomb-Rice coder, slice-indexed median predictor, slicing-by-8 CRC-32/IEEE, configuration record builder, and intra-frame slice framing.
  - ProRes 422 core: Proxy (`apco`), LT (`apcs`), Standard (`apcn`), and HQ (`apch`) quantization matrices, precomputed basis-matrix 8x8 FDCT (zero runtime trig), progressive scan, DC/AC VLC slice writer, and `icpf` frame container header.
- **`crates/mezzaniners-capi`**: Quarantined C ABI layer (`cdylib` + `rlib`, `SONAME libmezzanine.so.0`) with `catch_unwind` and null-pointer guards.
- **`crates/mezzaniners-diff-test`**: Multi-resolution corpus differential verification and throughput benchmark harness against system FFmpeg.
- **`crates/mezzaniners-web`**: Zero-dependency `wasm32-unknown-unknown` comparator module (`web/mezzaniners_web.wasm`, 100 KB) serving [web/index.html](web/index.html).

## Verification

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p mezzaniners-capi
cargo run --release -p mezzaniners-diff-test
cargo build --release --target wasm32-unknown-unknown -p mezzaniners-web
```

## Optimization Pass: Before vs After (`bars_grad_320x240`, identical size & ratio)

| Encoder | Before FPS | After FPS | Delta | Size | Ratio | Verification |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| UtVideo `ULRG` (Left) | 398.9 | 459.2 | +15.1% | 31,636 B | 7.28x | FFmpeg `max_err=0, PSNR=inf` |
| UtVideo `ULY0` (Left) | 802.1 | 1,331.9 | +66.1% | 17,016 B | 6.77x | FFmpeg `max_err=0, PSNR=inf` |
| FFV1 v3 RangeCoder (core) | 583.2 | 744.0 | +27.6% | 1,428 B | 80.67x | 4 slices, `cfg_crc_ok=true` |
| ProRes 422 Standard (core) | 17.6 | 295.5 | 16.8x | 3,032 B | 50.66x | `icpf_ok=true` |

Key pure-Rust optimizations:
- Slicing-by-8 CRC-32/IEEE lookup table in `bitstream.rs`
- Precomputed orthonormal 8x8 Type-II DCT basis matrix in `prores.rs` (removes 1,024 `cos()` calls per block)
- Fused single-pass prediction + histogram counting and tight `LeWordBitWriter` flush in `utvideo.rs`
- Row-sliced interior median predictor in `ffv1.rs`

## Real Corpus Matrix (FFmpeg 6.1.1 round-trip verified)

All 28 UtVideo checks (`ULRG`, `ULRA`, `ULY0`, `ULY2` x 7 frames) decoded with `max_err=0, PSNR=inf`.

| Frame | Resolution | ULRG | ULY0 | FFV1rc (core) | ProRes Std (core) |
| --- | --- | --- | --- | --- | --- |
| `bars_grad_320x240` | 320x240 | 7.28x / 459.2 FPS | 6.77x / 1331.9 FPS | 80.67x / 744.0 FPS | 50.66x / 295.5 FPS |
| `testsrc2_640x360` | 640x360 | 6.08x / 158.0 FPS | 5.63x / 319.5 FPS | 6.97x / 166.0 FPS | 28.14x / 95.8 FPS |
| `rgbtestsrc_640x480` | 640x480 | 6.51x / 125.7 FPS | 6.60x / 378.1 FPS | 208.88x / 157.7 FPS | 96.09x / 83.5 FPS |
| `mandelbrot_720p` | 1280x720 | 3.54x / 41.7 FPS | 3.79x / 77.6 FPS | 1.63x / 26.0 FPS | 26.72x / 23.1 FPS |
| `noise_640x480` | 640x480 | 1.00x / 141.2 FPS | 1.01x / 220.7 FPS | 0.30x / 14.1 FPS | 1.88x / 31.0 FPS |
| `showreel_real_720p` | 1280x720 | 5.58x / 40.4 FPS | 5.41x / 101.5 FPS | 5.11x / 41.6 FPS | 67.31x / 25.8 FPS |
| `testsrc2_1080p` | 1920x1080 | 6.54x / 17.3 FPS | 6.26x / 44.5 FPS | 7.14x / 18.4 FPS | 51.08x / 9.7 FPS |

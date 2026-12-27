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
  - UtVideo (`ULRG`, `ULRA`, `ULY0`, `ULY2`): RGB/RGBA decorrelation, Left/Median predictors, canonical Huffman table coding, AVI/MKV extradata. **Verified lossless round-trip in FFmpeg 6.1.1 (`max_err = 0`, `PSNR = inf`) for both `ULRG` and `ULY0`.**
  - FFV1 v3 core: binary range coder, Golomb-Rice coder, median predictor, CRC-32/IEEE, configuration record builder, and intra-frame slice framing.
  - ProRes 422 core: Proxy (`apco`), LT (`apcs`), Standard (`apcn`), and HQ (`apch`) quantization matrices, 8x8 FDCT, progressive scan, DC/AC VLC slice writer, and `icpf` frame container header.
- **`crates/mezzaniners-capi`**: Quarantined C ABI layer (`cdylib` + `rlib`, `SONAME libmezzanine.so.0`) with `catch_unwind` and null-pointer guards.
- **`crates/mezzaniners-diff-test`**: Differential round-trip verification and throughput benchmark harness against system FFmpeg.
- **`crates/mezzaniners-web`**: Zero-dependency `wasm32-unknown-unknown` comparator module serving [web/index.html](web/index.html).

## Verification

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p mezzaniners-capi
cargo run --release -p mezzaniners-diff-test
cargo build --release --target wasm32-unknown-unknown -p mezzaniners-web
```

## Differential Benchmark Summary (320x240 synthetic color bars + gradient)

| Encoder | Size | Ratio | Throughput | Verification |
| --- | ---: | ---: | ---: | --- |
| UtVideo `ULRG` (Left) | 31,636 B | 7.28x | 353.3 FPS | FFmpeg decode `max_err = 0`, `PSNR = inf` |
| UtVideo `ULY0` (Left) | 17,016 B | 6.77x | 1,065.1 FPS | FFmpeg decode `max_err = 0`, `PSNR = inf` |
| FFV1 v3 RangeCoder (core) | 1,428 B | 80.67x | 473.7 FPS | 4 slices, config CRC-32 verified |
| FFV1 v3 Golomb-Rice (core) | 43,357 B | 2.66x | 383.3 FPS | 4 slices, config CRC-32 verified |
| ProRes 422 Proxy (core) | 2,207 B | 69.60x | 16.3 FPS | valid `icpf` container |
| ProRes 422 LT (core) | 2,605 B | 58.96x | 15.2 FPS | valid `icpf` container |
| ProRes 422 Standard (core) | 3,032 B | 50.66x | 17.7 FPS | valid `icpf` container |
| ProRes 422 HQ (core) | 3,698 B | 41.54x | 18.4 FPS | valid `icpf` container |
| FFmpeg `utvideo` (`ULRG` ref) | 37,382 B | 6.16x | 8.2 FPS (CLI) | system reference |
| FFmpeg `ffv1` v3 (ref) | 5,091 B | 22.63x | 7.7 FPS (CLI) | system reference |
| FFmpeg `prores_ks` Std (ref) | 15,967 B | 9.62x | 7.6 FPS (CLI) | system reference |

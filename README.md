# mezzaniners

**Pure-Rust Mezzanine Video Encoders (FFV1 / ProRes / UtVideo)**

Pure-Rust lossless and mezzanine video encoders targeting FFV1 v3, Apple ProRes 422/4444, and UtVideo parity with bit-exact CRC and intra-frame determinism.

- **FFmpeg Map Target:** `venc-mezzanine` (`libavcodec/ffv1enc.c, proresenc_kostya.c, utvideoenc.c`)
- **Target SONAME:** `libmezzanine.so.0`
- **Design Doc:** [docs/designs/mezzaniners_pure_rust_engine.md](docs/designs/mezzaniners_pure_rust_engine.md)
- **Roadmap:** [docs/ROADMAP.md](docs/ROADMAP.md)
- **Locked ABI Symbols:** [docs/abi_symbols_lock.txt](docs/abi_symbols_lock.txt)
- **License:** Dual-licensed under MIT or Apache-2.0.

## Workspace Structure

- **`crates/mezzaniners`**: Public facade crate (`#![forbid(unsafe_code)]`).
- **`crates/mezzaniners-core`**: Pure-Rust core engine (`#![forbid(unsafe_code)]`).
- **`crates/mezzaniners-capi`**: C ABI layer (`cdylib` + `rlib`, target SONAME `libmezzanine.so.0`). All `unsafe` code is isolated here with `catch_unwind` and null-pointer guards.
- **`crates/mezzaniners-diff-test`**: Dev-only differential parity and benchmark harness.

## Quick Check

```bash
cargo test --workspace
```

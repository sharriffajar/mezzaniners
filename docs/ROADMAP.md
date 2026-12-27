# mezzaniners Roadmap

Target FFmpeg node: `venc-mezzanine` (`libavcodec/ffv1enc.c, proresenc_kostya.c, utvideoenc.c`).
Goal: Eliminate C codec boilerplate and unsafe slice/bitstream indexing inside libavcodec mezzanine paths.

## Phases

- [x] **Phase 0:** Range coder, Golomb-Rice coder, slicing-by-8 CRC-32/IEEE, median predictor, and FFV1 v3 slice framing + configuration record builder
- [x] **Phase 1:** ProRes 422 precomputed-basis FDCT, quantization matrices (Proxy/LT/Standard/HQ), DC/AC VLC slice writer, and `icpf` frame container header
- [x] **Phase 2:** UtVideo planar YUV/RGB Huffman predictor encoder (`ULRG`, `ULRA`, `ULY0`, `ULY2`) verified lossless in FFmpeg (`max_err = 0`, `PSNR = inf`) across 7-frame real corpus up to 1080p
- [x] **Phase 3:** Multi-resolution corpus harness & safe pure-Rust optimization pass (`ULY0` +66.1%, `FFV1rc` +27.6%, `ULRG` +15.1%, `ProRes 422` 16.8x FPS)
- [x] **Release v0.1.0:** Workspace tests & clippy green, `libmezzanine.so.0` C ABI hardened, WASM comparator demo rebuilt in `web/` (100 KB)

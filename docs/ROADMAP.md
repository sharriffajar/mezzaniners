# mezzaniners Roadmap

Target FFmpeg node: `venc-mezzanine` (`libavcodec/ffv1enc.c, proresenc_kostya.c, utvideoenc.c`).
Goal: Eliminate C codec boilerplate and unsafe slice/bitstream indexing inside libavcodec mezzanine paths.

## Phases

- [x] **Phase 0:** Range coder, Golomb-Rice coder, CRC-32/IEEE, median predictor, and FFV1 v3 slice framing + configuration record builder
- [x] **Phase 1:** ProRes 422 FDCT, quantization matrices (Proxy/LT/Standard/HQ), DC/AC VLC slice writer, and `icpf` frame container header
- [x] **Phase 2:** UtVideo planar YUV/RGB Huffman predictor encoder (`ULRG`, `ULRA`, `ULY0`, `ULY2`) verified lossless in FFmpeg (`max_err = 0`, `PSNR = inf`)
- [x] **Phase 3:** Differential parity harness vs system FFmpeg `utvideo` / `ffv1` / `prores_ks`
- [x] **Release v0.1.0:** Workspace tests & clippy green, `libmezzanine.so.0` C ABI hardened, WASM comparator demo built in `web/`

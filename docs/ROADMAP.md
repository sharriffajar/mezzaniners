# mezzaniners Roadmap

Target FFmpeg node: `venc-mezzanine` (`libavcodec/ffv1enc.c, proresenc_kostya.c, utvideoenc.c`).
Goal: C codec boilerplate and unsafe slice/bitstream indexing inside libavcodec mezzanine paths.

## Phases

- [ ] **Phase 0:** Range coder & Golomb-Rice bitstream writer (FFV1 v3 slices + CRC32)
- [ ] **Phase 1:** ProRes 422 / 4444 FDCT, quantization matrices, and VLC slice encoder
- [ ] **Phase 2:** UtVideo planar YUV/RGB Huffman predictor encoder
- [ ] **Phase 3:** Differential parity harness vs FFmpeg ffv1/prores_ks/utvideo
- [ ] **Release v0.1.0:** Differential parity green, WASM studio demo built, showcase page published on `nvm.web.id/mezzaniners/`.

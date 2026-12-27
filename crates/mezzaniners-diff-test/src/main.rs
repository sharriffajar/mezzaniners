//! Differential round-trip verification & benchmark harness for `mezzaniners`.
//!
//! Encodes synthetic test frames with:
//! - `mezzaniners-core` UtVideo (`ULRG`, `ULRA`, `ULY0`, `ULY2`)
//! - `mezzaniners-core` FFV1 v3 core (RangeCoder & Golomb-Rice)
//! - `mezzaniners-core` ProRes 422 core (Proxy, LT, Standard, HQ)
//!
//! Wraps UtVideo packets in minimal AVI and invokes system `ffmpeg` to decode back,
//! verifying lossless round-trip (`max_err = 0`, `PSNR = inf`) and comparing compression
//! ratio & encode FPS against FFmpeg built-in encoders.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use mezzaniners_core::bitstream::ffv1_crc32;
use mezzaniners_core::ffv1::{self, Ffv1Chroma, Ffv1Coder, Ffv1Config};
use mezzaniners_core::prores::{self, ProResConfig, ProResProfile};
use mezzaniners_core::utvideo::{self, UtVideoConfig, UtVideoFormat, UtVideoPrediction};
use mezzaniners_core::{rgb24_to_yuv420p, rgb24_to_yuv422p};

fn generate_test_rgb24(width: usize, height: usize) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        for x in 0..width {
            // Smooth gradient + SMPTE-like vertical bars for realistic mezzanine entropy
            let bar = (x * 8) / width;
            let (br, bg, bb) = match bar {
                0 => (235, 235, 235),
                1 => (235, 235, 16),
                2 => (16, 235, 235),
                3 => (16, 235, 16),
                4 => (235, 16, 235),
                5 => (235, 16, 16),
                6 => (16, 16, 235),
                _ => (16, 16, 16),
            };
            let grad = ((y * 255) / height.max(1)) as i32 - 128;
            let r = (br + grad / 3).clamp(0, 255) as u8;
            let g = (bg + grad / 4).clamp(0, 255) as u8;
            let b = (bb - grad / 3).clamp(0, 255) as u8;
            rgb.push(r);
            rgb.push(g);
            rgb.push(b);
        }
    }
    rgb
}

fn push_chunk(dst: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    dst.extend_from_slice(tag);
    dst.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    dst.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        dst.push(0);
    }
}

fn push_list(dst: &mut Vec<u8>, list_type: &[u8; 4], body: &[u8]) {
    let mut payload = Vec::with_capacity(4 + body.len());
    payload.extend_from_slice(list_type);
    payload.extend_from_slice(body);
    push_chunk(dst, b"LIST", &payload);
}

/// Wraps a single UtVideo packet into a minimal valid RIFF AVI file.
fn write_single_frame_avi(
    path: &Path,
    fourcc: [u8; 4],
    width: u32,
    height: u32,
    bit_count: u16,
    extradata: &[u8],
    frame_data: &[u8],
) -> std::io::Result<()> {
    // avih (56 bytes)
    let mut avih = vec![0u8; 56];
    avih[0..4].copy_from_slice(&33333u32.to_le_bytes()); // ~30 fps
    avih[12..16].copy_from_slice(&0x10u32.to_le_bytes()); // AVIF_HASINDEX
    avih[16..20].copy_from_slice(&1u32.to_le_bytes()); // total frames
    avih[24..28].copy_from_slice(&1u32.to_le_bytes()); // streams
    avih[28..32].copy_from_slice(&(frame_data.len() as u32).to_le_bytes());
    avih[32..36].copy_from_slice(&width.to_le_bytes());
    avih[36..40].copy_from_slice(&height.to_le_bytes());

    // strh (56 bytes)
    let mut strh = vec![0u8; 56];
    strh[0..4].copy_from_slice(b"vids");
    strh[4..8].copy_from_slice(&fourcc);
    strh[20..24].copy_from_slice(&1u32.to_le_bytes()); // scale
    strh[24..28].copy_from_slice(&30u32.to_le_bytes()); // rate
    strh[32..36].copy_from_slice(&1u32.to_le_bytes()); // length
    strh[36..40].copy_from_slice(&(frame_data.len() as u32).to_le_bytes());

    // strf (BITMAPINFOHEADER 40 bytes + extradata)
    let mut strf = vec![0u8; 40 + extradata.len()];
    let strf_len = strf.len() as u32;
    strf[0..4].copy_from_slice(&strf_len.to_le_bytes());
    strf[4..8].copy_from_slice(&(width as i32).to_le_bytes());
    strf[8..12].copy_from_slice(&(height as i32).to_le_bytes());
    strf[12..14].copy_from_slice(&1u16.to_le_bytes()); // planes
    strf[14..16].copy_from_slice(&bit_count.to_le_bytes());
    strf[16..20].copy_from_slice(&fourcc);
    strf[20..24].copy_from_slice(&(width * height * u32::from(bit_count / 8)).to_le_bytes());
    strf[40..].copy_from_slice(extradata);

    let mut strl_body = Vec::new();
    push_chunk(&mut strl_body, b"strh", &strh);
    push_chunk(&mut strl_body, b"strf", &strf);

    let mut hdrl_body = Vec::new();
    push_chunk(&mut hdrl_body, b"avih", &avih);
    push_list(&mut hdrl_body, b"strl", &strl_body);

    let mut movi_body = Vec::new();
    push_chunk(&mut movi_body, b"00dc", frame_data);

    let mut idx1 = Vec::with_capacity(16);
    idx1.extend_from_slice(b"00dc");
    idx1.extend_from_slice(&0x10u32.to_le_bytes()); // AVIIF_KEYFRAME
    idx1.extend_from_slice(&4u32.to_le_bytes()); // offset from movi list type
    idx1.extend_from_slice(&(frame_data.len() as u32).to_le_bytes());

    let mut avi_body = Vec::new();
    avi_body.extend_from_slice(b"AVI ");
    push_list(&mut avi_body, b"hdrl", &hdrl_body);
    push_list(&mut avi_body, b"movi", &movi_body);
    push_chunk(&mut avi_body, b"idx1", &idx1);

    let mut riff = Vec::with_capacity(8 + avi_body.len());
    riff.extend_from_slice(b"RIFF");
    riff.extend_from_slice(&(avi_body.len() as u32).to_le_bytes());
    riff.extend_from_slice(&avi_body);
    fs::write(path, riff)
}

fn error_metrics(reference: &[u8], decoded: &[u8]) -> (u8, f64) {
    let n = reference.len().min(decoded.len());
    let mut max_err = 0u8;
    let mut mse = 0.0f64;
    for i in 0..n {
        let diff = reference[i].abs_diff(decoded[i]);
        if diff > max_err {
            max_err = diff;
        }
        let d = f64::from(diff);
        mse += d * d;
    }
    if n == 0 || mse == 0.0 {
        return (max_err, f64::INFINITY);
    }
    mse /= n as f64;
    let psnr = 10.0 * ((255.0 * 255.0) / mse).log10();
    (max_err, psnr)
}

fn run_ffmpeg_decode_avi(avi_path: &Path, pix_fmt: &str) -> Result<Vec<u8>, String> {
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(avi_path)
        .args(["-f", "rawvideo", "-pix_fmt", pix_fmt, "-"])
        .output()
        .map_err(|e| format!("failed to spawn ffmpeg: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(output.stdout)
}

fn bench_ffmpeg_encode(
    raw_path: &Path,
    width: usize,
    height: usize,
    in_pix_fmt: &str,
    codec: &str,
    extra_args: &[&str],
    out_ext: &str,
) -> Option<(usize, f64)> {
    let out_path = format!("/tmp/mezz_ff_bench_{codec}.{out_ext}");
    let size_arg = format!("{width}x{height}");
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-y",
        "-v",
        "error",
        "-f",
        "rawvideo",
        "-pix_fmt",
        in_pix_fmt,
        "-s",
        &size_arg,
        "-r",
        "30",
        "-i",
    ])
    .arg(raw_path)
    .args(["-frames:v", "1", "-c:v", codec])
    .args(extra_args)
    .arg(&out_path);
    let t0 = Instant::now();
    let status = cmd.status().ok()?;
    let elapsed = t0.elapsed().as_secs_f64();
    if !status.success() {
        return None;
    }
    let size = fs::metadata(&out_path).ok()?.len() as usize;
    let _ = fs::remove_file(&out_path);
    Some((size, if elapsed > 0.0 { 1.0 / elapsed } else { 0.0 }))
}

fn main() {
    let width = 320usize;
    let height = 240usize;
    let rgb = generate_test_rgb24(width, height);
    let (y420, u420, v420) = rgb24_to_yuv420p(&rgb, width, height);
    let (y422, u422, v422) = rgb24_to_yuv422p(&rgb, width, height);

    let raw_rgb_len = rgb.len();
    let raw_y420_len = y420.len() + u420.len() + v420.len();
    let raw_y422_len = y422.len() + u422.len() + v422.len();

    println!(
        "mezzaniners differential harness (map node: {})",
        mezzaniners_core::MAP_ID
    );
    println!("Test frame: {width}x{height} synthetic gradient + color bars");
    println!();

    // 1. UtVideo ULRG (RGB24) encode benchmark + self-decode + FFmpeg decode probe
    let iters = 20usize;
    let ut_cfg_left = UtVideoConfig {
        format: UtVideoFormat::Ulrg,
        prediction: UtVideoPrediction::Left,
        slices: 1,
    };
    let t0 = Instant::now();
    let mut pkt_ulrg = None;
    for _ in 0..iters {
        pkt_ulrg = Some(
            utvideo::encode_rgb_frame(&rgb, width as u32, height as u32, false, &ut_cfg_left)
                .unwrap(),
        );
    }
    let ulrg_fps = iters as f64 / t0.elapsed().as_secs_f64();
    let pkt_ulrg = pkt_ulrg.unwrap();
    let ratio_ulrg = raw_rgb_len as f64 / pkt_ulrg.data.len() as f64;

    // Self-decode verification for ULRG
    let mut pos = 0usize;
    let dg = utvideo::decode_plane_for_test(&pkt_ulrg.data, &mut pos, width, height, 1, UtVideoPrediction::Left).unwrap();
    let dbg = utvideo::decode_plane_for_test(&pkt_ulrg.data, &mut pos, width, height, 1, UtVideoPrediction::Left).unwrap();
    let drg = utvideo::decode_plane_for_test(&pkt_ulrg.data, &mut pos, width, height, 1, UtVideoPrediction::Left).unwrap();
    let mut dec_rgb = Vec::with_capacity(raw_rgb_len);
    for i in 0..(width * height) {
        let g = dg[i];
        let b = dbg[i].wrapping_sub(0x80).wrapping_add(g);
        let r = drg[i].wrapping_sub(0x80).wrapping_add(g);
        dec_rgb.push(r);
        dec_rgb.push(g);
        dec_rgb.push(b);
    }
    let (self_max_err, self_psnr) = error_metrics(&rgb, &dec_rgb);
    println!(
        "[UtVideo ULRG]  size={:6} B  ratio={ratio_ulrg:.2}x  fps={ulrg_fps:6.1}  self_max_err={self_max_err}  self_psnr={self_psnr:.2}",
        pkt_ulrg.data.len()
    );

    // FFmpeg AVI decode check for ULRG
    let avi_ulrg_path = Path::new("/tmp/mezz_test_ulrg.avi");
    write_single_frame_avi(
        avi_ulrg_path,
        pkt_ulrg.fourcc,
        width as u32,
        height as u32,
        24,
        &pkt_ulrg.extradata,
        &pkt_ulrg.data,
    )
    .unwrap();
    match run_ffmpeg_decode_avi(avi_ulrg_path, "rgb24") {
        Ok(ff_rgb) => {
            let (err, psnr) = error_metrics(&rgb, &ff_rgb);
            println!(
                "  -> FFmpeg decode ULRG: {} bytes (expected {raw_rgb_len}), max_err={err}, PSNR={psnr}",
                ff_rgb.len()
            );
        }
        Err(e) => println!("  -> FFmpeg decode ULRG error: {e}"),
    }
    let _ = fs::remove_file(avi_ulrg_path);

    // 2. UtVideo ULY0 (YUV420p) encode benchmark + FFmpeg AVI decode probe
    let ut_cfg_uly0 = UtVideoConfig {
        format: UtVideoFormat::Uly0,
        prediction: UtVideoPrediction::Left,
        slices: 1,
    };
    let t0 = Instant::now();
    let mut pkt_uly0 = None;
    for _ in 0..iters {
        pkt_uly0 = Some(
            utvideo::encode_yuv_frame(
                &y420,
                &u420,
                &v420,
                width as u32,
                height as u32,
                UtVideoFormat::Uly0,
                &ut_cfg_uly0,
            )
            .unwrap(),
        );
    }
    let uly0_fps = iters as f64 / t0.elapsed().as_secs_f64();
    let pkt_uly0 = pkt_uly0.unwrap();
    let ratio_uly0 = raw_y420_len as f64 / pkt_uly0.data.len() as f64;
    println!(
        "[UtVideo ULY0]  size={:6} B  ratio={ratio_uly0:.2}x  fps={uly0_fps:6.1}",
        pkt_uly0.data.len()
    );

    let avi_uly0_path = Path::new("/tmp/mezz_test_uly0.avi");
    write_single_frame_avi(
        avi_uly0_path,
        pkt_uly0.fourcc,
        width as u32,
        height as u32,
        12,
        &pkt_uly0.extradata,
        &pkt_uly0.data,
    )
    .unwrap();
    match run_ffmpeg_decode_avi(avi_uly0_path, "yuv420p") {
        Ok(ff_yuv) => {
            let mut ref_yuv = Vec::with_capacity(raw_y420_len);
            ref_yuv.extend_from_slice(&y420);
            ref_yuv.extend_from_slice(&u420);
            ref_yuv.extend_from_slice(&v420);
            let (err, psnr) = error_metrics(&ref_yuv, &ff_yuv);
            println!(
                "  -> FFmpeg decode ULY0: {} bytes (expected {raw_y420_len}), max_err={err}, PSNR={psnr}",
                ff_yuv.len()
            );
        }
        Err(e) => println!("  -> FFmpeg decode ULY0 error: {e}"),
    }
    let _ = fs::remove_file(avi_uly0_path);

    // 3. FFV1 v3 core (RangeCoder & Golomb-Rice)
    for (label, coder) in [
        ("RangeCoder", Ffv1Coder::RangeDefault),
        ("GolombRice", Ffv1Coder::GolombRice),
    ] {
        let cfg = Ffv1Config {
            coder,
            chroma: Ffv1Chroma::Yuv420p,
            num_h_slices: 2,
            num_v_slices: 2,
            crc_enabled: true,
        };
        let t0 = Instant::now();
        let mut frame = None;
        for _ in 0..iters {
            frame = Some(
                ffv1::encode_yuv_frame(&y420, &u420, &v420, width as u32, height as u32, &cfg)
                    .unwrap(),
            );
        }
        let fps = iters as f64 / t0.elapsed().as_secs_f64();
        let frame = frame.unwrap();
        let ratio = raw_y420_len as f64 / frame.data.len() as f64;
        let rec_body = &frame.config_record[..frame.config_record.len() - 4];
        let rec_crc = u32::from_be_bytes(
            frame.config_record[frame.config_record.len() - 4..]
                .try_into()
                .unwrap(),
        );
        let crc_ok = ffv1_crc32(rec_body) == rec_crc;
        println!(
            "[FFV1 v3 {label:<10}] size={:6} B  ratio={ratio:.2}x  fps={fps:6.1}  slices={}  cfg_crc_ok={crc_ok}",
            frame.data.len(),
            frame.slice_count
        );
    }

    // 4. ProRes 422 core (Proxy / LT / Standard / HQ)
    for (label, profile) in [
        ("Proxy", ProResProfile::Proxy),
        ("LT", ProResProfile::Lt),
        ("Std", ProResProfile::Standard),
        ("HQ", ProResProfile::Hq),
    ] {
        let cfg = ProResConfig {
            profile,
            qscale: None,
        };
        let t0 = Instant::now();
        let mut frame = None;
        for _ in 0..iters {
            frame = Some(
                prores::encode_yuv422_frame(&y422, &u422, &v422, width as u32, height as u32, &cfg)
                    .unwrap(),
            );
        }
        let fps = iters as f64 / t0.elapsed().as_secs_f64();
        let frame = frame.unwrap();
        let ratio = raw_y422_len as f64 / frame.data.len() as f64;
        let icpf_ok = &frame.data[4..8] == b"icpf";
        println!(
            "[ProRes 422 {label:<5}] size={:6} B  ratio={ratio:.2}x  fps={fps:6.1}  icpf_ok={icpf_ok}",
            frame.data.len()
        );
    }

    // 5. Reference comparison against system FFmpeg built-in encoders
    println!();
    println!("Reference system FFmpeg built-in encoders (single frame incl. CLI overhead):");
    let raw_rgb_path = Path::new("/tmp/mezz_ref_rgb.raw");
    let raw_y420_path = Path::new("/tmp/mezz_ref_y420.raw");
    let raw_y422_path = Path::new("/tmp/mezz_ref_y422.raw");
    let _ = fs::write(raw_rgb_path, &rgb);
    let mut y420_all = Vec::with_capacity(raw_y420_len);
    y420_all.extend_from_slice(&y420);
    y420_all.extend_from_slice(&u420);
    y420_all.extend_from_slice(&v420);
    let _ = fs::write(raw_y420_path, &y420_all);
    let mut y422_all = Vec::with_capacity(raw_y422_len);
    y422_all.extend_from_slice(&y422);
    y422_all.extend_from_slice(&u422);
    y422_all.extend_from_slice(&v422);
    let _ = fs::write(raw_y422_path, &y422_all);

    if let Some((sz, fps)) = bench_ffmpeg_encode(raw_rgb_path, width, height, "rgb24", "utvideo", &["-pred", "left"], "avi") {
        println!(
            "  ffmpeg utvideo (ULRG): size={sz:6} B  ratio={:.2}x  cli_fps={fps:5.1}",
            raw_rgb_len as f64 / sz as f64
        );
    }
    if let Some((sz, fps)) = bench_ffmpeg_encode(raw_y420_path, width, height, "yuv420p", "ffv1", &["-level", "3"], "mkv") {
        println!(
            "  ffmpeg ffv1 v3 (420p): size={sz:6} B  ratio={:.2}x  cli_fps={fps:5.1}",
            raw_y420_len as f64 / sz as f64
        );
    }
    if let Some((sz, fps)) = bench_ffmpeg_encode(raw_y422_path, width, height, "yuv422p", "prores_ks", &["-profile:v", "2"], "mov") {
        println!(
            "  ffmpeg prores_ks Std:  size={sz:6} B  ratio={:.2}x  cli_fps={fps:5.1}",
            raw_y422_len as f64 / sz as f64
        );
    }

    let _ = fs::remove_file(raw_rgb_path);
    let _ = fs::remove_file(raw_y420_path);
    let _ = fs::remove_file(raw_y422_path);
}

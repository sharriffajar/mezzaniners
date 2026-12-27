//! Differential round-trip verification & corpus benchmark harness for `mezzaniners`.
//!
//! Tests UtVideo (`ULRG`, `ULRA`, `ULY0`, `ULY2`), FFV1 v3 core, and ProRes 422 core across:
//! - Synthetic color bars + gradient (`320x240`, baseline comparison)
//! - FFmpeg `testsrc2` (`640x360` and `1920x1080`)
//! - FFmpeg `rgbtestsrc` (`640x480`)
//! - FFmpeg `mandelbrot` (`1280x720`)
//! - High-entropy PRNG noise (`640x480`)
//! - Real video clip frame if present on disk (`/root/video/rustren-showreel.mp4` or `/root/subass-rs/fixtures/sample.mp4`)

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use mezzaniners_core::bitstream::ffv1_crc32;
use mezzaniners_core::ffv1::{self, Ffv1Chroma, Ffv1Coder, Ffv1Config};
use mezzaniners_core::prores::{self, ProResConfig, ProResProfile};
use mezzaniners_core::utvideo::{self, UtVideoConfig, UtVideoFormat, UtVideoPrediction};
use mezzaniners_core::{rgb24_to_yuv420p, rgb24_to_yuv422p};

fn generate_bars_rgb24(width: usize, height: usize) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        for x in 0..width {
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
            rgb.push((br + grad / 3).clamp(0, 255) as u8);
            rgb.push((bg + grad / 4).clamp(0, 255) as u8);
            rgb.push((bb - grad / 3).clamp(0, 255) as u8);
        }
    }
    rgb
}

fn generate_noise_rgb24(width: usize, height: usize) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(width * height * 3);
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    for _ in 0..(width * height * 3) {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        rgb.push((state & 0xFF) as u8);
    }
    rgb
}

fn extract_ffmpeg_lavfi_rgb24(source: &str, width: usize, height: usize) -> Option<Vec<u8>> {
    let out = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            source,
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.len() != width * height * 3 {
        return None;
    }
    Some(out.stdout)
}

fn extract_real_video_frame(path: &str, width: usize, height: usize) -> Option<Vec<u8>> {
    if !Path::new(path).exists() {
        return None;
    }
    let scale = format!("scale={width}:{height}");
    let out = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-i",
            path,
            "-frames:v",
            "1",
            "-vf",
            &scale,
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.len() != width * height * 3 {
        return None;
    }
    Some(out.stdout)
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

fn write_single_frame_avi(
    path: &Path,
    fourcc: [u8; 4],
    width: u32,
    height: u32,
    bit_count: u16,
    extradata: &[u8],
    frame_data: &[u8],
) -> std::io::Result<()> {
    let mut avih = vec![0u8; 56];
    avih[0..4].copy_from_slice(&33333u32.to_le_bytes());
    avih[12..16].copy_from_slice(&0x10u32.to_le_bytes());
    avih[16..20].copy_from_slice(&1u32.to_le_bytes());
    avih[24..28].copy_from_slice(&1u32.to_le_bytes());
    avih[28..32].copy_from_slice(&(frame_data.len() as u32).to_le_bytes());
    avih[32..36].copy_from_slice(&width.to_le_bytes());
    avih[36..40].copy_from_slice(&height.to_le_bytes());

    let mut strh = vec![0u8; 56];
    strh[0..4].copy_from_slice(b"vids");
    strh[4..8].copy_from_slice(&fourcc);
    strh[20..24].copy_from_slice(&1u32.to_le_bytes());
    strh[24..28].copy_from_slice(&30u32.to_le_bytes());
    strh[32..36].copy_from_slice(&1u32.to_le_bytes());
    strh[36..40].copy_from_slice(&(frame_data.len() as u32).to_le_bytes());

    let mut strf = vec![0u8; 40 + extradata.len()];
    let strf_len = strf.len() as u32;
    strf[0..4].copy_from_slice(&strf_len.to_le_bytes());
    strf[4..8].copy_from_slice(&(width as i32).to_le_bytes());
    strf[8..12].copy_from_slice(&(height as i32).to_le_bytes());
    strf[12..14].copy_from_slice(&1u16.to_le_bytes());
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
    idx1.extend_from_slice(&0x10u32.to_le_bytes());
    idx1.extend_from_slice(&4u32.to_le_bytes());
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
    if reference.len() != decoded.len() {
        return (255, 0.0);
    }
    let mut max_err = 0u8;
    let mut mse = 0.0f64;
    for (&a, &b) in reference.iter().zip(decoded.iter()) {
        let diff = a.abs_diff(b);
        if diff > max_err {
            max_err = diff;
        }
        let d = f64::from(diff);
        mse += d * d;
    }
    if reference.is_empty() || mse == 0.0 {
        return (max_err, f64::INFINITY);
    }
    mse /= reference.len() as f64;
    (max_err, 10.0 * ((255.0 * 255.0) / mse).log10())
}

fn verify_ffmpeg_utvideo(
    tag: &str,
    pkt: &utvideo::UtVideoPacket,
    bit_count: u16,
    pix_fmt: &str,
    reference: &[u8],
) -> (u8, f64) {
    let avi_path = format!("/tmp/mezz_verify_{tag}_{}x{}.avi", pkt.width, pkt.height);
    let path = Path::new(&avi_path);
    write_single_frame_avi(
        path,
        pkt.fourcc,
        pkt.width,
        pkt.height,
        bit_count,
        &pkt.extradata,
        &pkt.data,
    )
    .unwrap();
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "rawvideo", "-pix_fmt", pix_fmt, "-"])
        .output()
        .expect("ffmpeg spawn");
    let _ = fs::remove_file(path);
    if !out.status.success() {
        eprintln!(
            "  FFmpeg error for {tag}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        return (255, 0.0);
    }
    error_metrics(reference, &out.stdout)
}

struct CorpusFrame {
    name: &'static str,
    width: usize,
    height: usize,
    rgb: Vec<u8>,
}

fn main() {
    println!(
        "mezzaniners differential & corpus harness (map node: {})",
        mezzaniners_core::MAP_ID
    );
    println!();

    let mut corpus = vec![CorpusFrame {
        name: "bars_grad_320x240",
        width: 320,
        height: 240,
        rgb: generate_bars_rgb24(320, 240),
    }];
    if let Some(rgb) = extract_ffmpeg_lavfi_rgb24("testsrc2=size=640x360:rate=1", 640, 360) {
        corpus.push(CorpusFrame {
            name: "testsrc2_640x360",
            width: 640,
            height: 360,
            rgb,
        });
    }
    if let Some(rgb) = extract_ffmpeg_lavfi_rgb24("rgbtestsrc=size=640x480:rate=1", 640, 480) {
        corpus.push(CorpusFrame {
            name: "rgbtestsrc_640x480",
            width: 640,
            height: 480,
            rgb,
        });
    }
    if let Some(rgb) = extract_ffmpeg_lavfi_rgb24("mandelbrot=size=1280x720:rate=1", 1280, 720) {
        corpus.push(CorpusFrame {
            name: "mandelbrot_720p",
            width: 1280,
            height: 720,
            rgb,
        });
    }
    corpus.push(CorpusFrame {
        name: "noise_640x480",
        width: 640,
        height: 480,
        rgb: generate_noise_rgb24(640, 480),
    });
    if let Some(rgb) = extract_real_video_frame("/root/video/rustren-showreel.mp4", 1280, 720) {
        corpus.push(CorpusFrame {
            name: "showreel_real_720p",
            width: 1280,
            height: 720,
            rgb,
        });
    } else if let Some(rgb) = extract_real_video_frame("/root/subass-rs/fixtures/sample.mp4", 640, 360) {
        corpus.push(CorpusFrame {
            name: "sample_real_360p",
            width: 640,
            height: 360,
            rgb,
        });
    }
    if let Some(rgb) = extract_ffmpeg_lavfi_rgb24("testsrc2=size=1920x1080:rate=1", 1920, 1080) {
        corpus.push(CorpusFrame {
            name: "testsrc2_1080p",
            width: 1920,
            height: 1080,
            rgb,
        });
    }

    let mut all_ok = true;

    for frame in &corpus {
        let w = frame.width;
        let h = frame.height;
        let iters = if w * h >= 1280 * 720 { 5 } else { 15 };
        let (y420, u420, v420) = rgb24_to_yuv420p(&frame.rgb, w, h);
        let (y422, u422, v422) = rgb24_to_yuv422p(&frame.rgb, w, h);

        let mut rgba = Vec::with_capacity(w * h * 4);
        for (i, px) in frame.rgb.chunks_exact(3).enumerate() {
            rgba.push(px[0]);
            rgba.push(px[1]);
            rgba.push(px[2]);
            rgba.push(((i * 17) & 0xFF) as u8);
        }

        let mut ref_y420 = Vec::with_capacity(y420.len() + u420.len() + v420.len());
        ref_y420.extend_from_slice(&y420);
        ref_y420.extend_from_slice(&u420);
        ref_y420.extend_from_slice(&v420);

        let mut ref_y422 = Vec::with_capacity(y422.len() + u422.len() + v422.len());
        ref_y422.extend_from_slice(&y422);
        ref_y422.extend_from_slice(&u422);
        ref_y422.extend_from_slice(&v422);

        println!("=== {} ({}x{}, iters={iters}) ===", frame.name, w, h);

        // UtVideo ULRG
        let cfg_ulrg = UtVideoConfig {
            format: UtVideoFormat::Ulrg,
            prediction: UtVideoPrediction::Left,
            slices: 1,
        };
        let t0 = Instant::now();
        let mut pkt_ulrg = None;
        for _ in 0..iters {
            pkt_ulrg = Some(utvideo::encode_rgb_frame(&frame.rgb, w as u32, h as u32, false, &cfg_ulrg).unwrap());
        }
        let fps = iters as f64 / t0.elapsed().as_secs_f64();
        let pkt_ulrg = pkt_ulrg.unwrap();
        let (err, psnr) = verify_ffmpeg_utvideo("ulrg", &pkt_ulrg, 24, "rgb24", &frame.rgb);
        all_ok &= err == 0 && psnr.is_infinite();
        println!(
            "  ULRG   {:8} B  {:5.2}x  {:7.1} FPS  ffmpeg_err={err} psnr={psnr}",
            pkt_ulrg.data.len(),
            frame.rgb.len() as f64 / pkt_ulrg.data.len() as f64,
            fps
        );

        // UtVideo ULRA
        let cfg_ulra = UtVideoConfig {
            format: UtVideoFormat::Ulra,
            prediction: UtVideoPrediction::Left,
            slices: 1,
        };
        let pkt_ulra = utvideo::encode_rgb_frame(&rgba, w as u32, h as u32, true, &cfg_ulra).unwrap();
        let (err, psnr) = verify_ffmpeg_utvideo("ulra", &pkt_ulra, 32, "rgba", &rgba);
        all_ok &= err == 0 && psnr.is_infinite();
        println!(
            "  ULRA   {:8} B  {:5.2}x  (rgba)       ffmpeg_err={err} psnr={psnr}",
            pkt_ulra.data.len(),
            rgba.len() as f64 / pkt_ulra.data.len() as f64,
        );

        // UtVideo ULY0
        let cfg_uly0 = UtVideoConfig {
            format: UtVideoFormat::Uly0,
            prediction: UtVideoPrediction::Left,
            slices: 1,
        };
        let t0 = Instant::now();
        let mut pkt_uly0 = None;
        for _ in 0..iters {
            pkt_uly0 = Some(utvideo::encode_yuv_frame(&y420, &u420, &v420, w as u32, h as u32, UtVideoFormat::Uly0, &cfg_uly0).unwrap());
        }
        let fps = iters as f64 / t0.elapsed().as_secs_f64();
        let pkt_uly0 = pkt_uly0.unwrap();
        let (err, psnr) = verify_ffmpeg_utvideo("uly0", &pkt_uly0, 12, "yuv420p", &ref_y420);
        all_ok &= err == 0 && psnr.is_infinite();
        println!(
            "  ULY0   {:8} B  {:5.2}x  {:7.1} FPS  ffmpeg_err={err} psnr={psnr}",
            pkt_uly0.data.len(),
            ref_y420.len() as f64 / pkt_uly0.data.len() as f64,
            fps
        );

        // UtVideo ULY2
        let cfg_uly2 = UtVideoConfig {
            format: UtVideoFormat::Uly2,
            prediction: UtVideoPrediction::Left,
            slices: 1,
        };
        let pkt_uly2 = utvideo::encode_yuv_frame(&y422, &u422, &v422, w as u32, h as u32, UtVideoFormat::Uly2, &cfg_uly2).unwrap();
        let (err, psnr) = verify_ffmpeg_utvideo("uly2", &pkt_uly2, 16, "yuv422p", &ref_y422);
        all_ok &= err == 0 && psnr.is_infinite();
        println!(
            "  ULY2   {:8} B  {:5.2}x  (422p)       ffmpeg_err={err} psnr={psnr}",
            pkt_uly2.data.len(),
            ref_y422.len() as f64 / pkt_uly2.data.len() as f64,
        );

        // FFV1 v3 RangeCoder
        let ffv1_cfg = Ffv1Config {
            coder: Ffv1Coder::RangeDefault,
            chroma: Ffv1Chroma::Yuv420p,
            num_h_slices: 2,
            num_v_slices: 2,
            crc_enabled: true,
        };
        let t0 = Instant::now();
        let mut ffv1_frame = None;
        for _ in 0..iters {
            ffv1_frame = Some(ffv1::encode_yuv_frame(&y420, &u420, &v420, w as u32, h as u32, &ffv1_cfg).unwrap());
        }
        let fps = iters as f64 / t0.elapsed().as_secs_f64();
        let ffv1_frame = ffv1_frame.unwrap();
        let rec_body = &ffv1_frame.config_record[..ffv1_frame.config_record.len() - 4];
        let rec_crc = u32::from_be_bytes(ffv1_frame.config_record[ffv1_frame.config_record.len() - 4..].try_into().unwrap());
        let crc_ok = ffv1_crc32(rec_body) == rec_crc;
        all_ok &= crc_ok;
        println!(
            "  FFV1rc {:8} B  {:5.2}x  {:7.1} FPS  slices={} cfg_crc_ok={crc_ok}",
            ffv1_frame.data.len(),
            ref_y420.len() as f64 / ffv1_frame.data.len() as f64,
            fps,
            ffv1_frame.slice_count
        );

        // ProRes 422 Standard
        let pr_cfg = ProResConfig {
            profile: ProResProfile::Standard,
            qscale: None,
        };
        let t0 = Instant::now();
        let mut pr_frame = None;
        for _ in 0..iters {
            pr_frame = Some(prores::encode_yuv422_frame(&y422, &u422, &v422, w as u32, h as u32, &pr_cfg).unwrap());
        }
        let fps = iters as f64 / t0.elapsed().as_secs_f64();
        let pr_frame = pr_frame.unwrap();
        let icpf_ok = &pr_frame.data[4..8] == b"icpf";
        all_ok &= icpf_ok;
        println!(
            "  ProRes {:8} B  {:5.2}x  {:7.1} FPS  icpf_ok={icpf_ok}",
            pr_frame.data.len(),
            ref_y422.len() as f64 / pr_frame.data.len() as f64,
            fps
        );
    }

    println!();
    if all_ok {
        println!("CORPUS_VERIFICATION_OK: all UtVideo codecs bit-exact in FFmpeg, all FFV1 CRCs & ProRes headers valid.");
    } else {
        eprintln!("CORPUS_VERIFICATION_FAILED");
        std::process::exit(1);
    }
}

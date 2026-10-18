//! Colour accuracy check: render a frame through our GPU pipeline and compare it
//! pixel-by-pixel against an FFmpeg/zimg reference conversion of the same frame.

use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;
use void_core::Time;
use void_media::{HwAccel, VideoDecoder, VideoFrame};
use void_core::{ChromaLocation, ColorMatrix, ColorSpace};
use void_render::{VideoRenderer, YuvImage};

/// Reference RGB24 for frame `n` from FFmpeg's software scaler, with the matrix
/// and range set explicitly from what *our* decoder detected, bilinear chroma
/// upsampling and accurate rounding.
///
/// (zimg/zscale is not used: with `dither=none` it truncates instead of
/// rounding, e.g. Y=100 → 97 where the exact value is 97.8.)
fn reference_rgb(file: &Path, n: i64, color: ColorSpace, size: Option<(u32, u32)>) -> Result<(Vec<u8>, u32, u32)> {
    let matrix = match color.matrix {
        ColorMatrix::Bt601 => "bt601",
        ColorMatrix::Bt709 => "bt709",
        ColorMatrix::Bt2020 => "bt2020",
    };
    let range = if color.full_range { "pc" } else { "tv" };
    let scale_size = size.map(|(w, h)| format!(":w={w}:h={h}")).unwrap_or_default();
    let info = void_media::probe(file)?;
    let v = info.video_streams().next().context("no video")?;
    let (width, height) = size.unwrap_or((v.width, v.height));
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(file)
        .args([
            "-vf",
            &format!(
                "select=eq(n\\,{n}),scale=in_color_matrix={matrix}:in_range={range}{scale_size}:flags=bilinear+accurate_rnd+full_chroma_int,format=rgb24"
            ),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .context("running ffmpeg")?;
    if !out.status.success() {
        bail!("ffmpeg failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    if out.stdout.len() != (width * height * 3) as usize {
        bail!("unexpected reference size {}", out.stdout.len());
    }
    Ok((out.stdout, width, height))
}

/// Our pipeline's on-screen RGB24 for frame `n`.
pub fn ours_rgb(file: &Path, n: i64, accel: HwAccel) -> Result<(Vec<u8>, VideoFrame)> {
    let (device, queue) = void_render::headless_device().context("no GPU adapter")?;
    let mut dec = VideoDecoder::open(file, accel)?;
    let t = Time::from_frame(n, dec.frame_rate());
    let f = dec.seek_exact(t)?.context("seek past end")?;
    let vf = dec.take_frame(f)?;
    let mut r = VideoRenderer::new(&device);
    r.draw(&device, &queue, &yuv_image(&vf));
    let raw = r.read_output(&device, &queue).context("readback")?;
    Ok((void_render::displayed_rgb(&raw), vf))
}

pub fn yuv_image(vf: &VideoFrame) -> YuvImage<'_> {
    let mut color = vf.color;
    // Diagnostic: VOID_CHROMA=center|left|topleft overrides the detected siting.
    match std::env::var("VOID_CHROMA").as_deref() {
        Ok("center") => color.chroma = ChromaLocation::Center,
        Ok("left") => color.chroma = ChromaLocation::Left,
        Ok("topleft") => color.chroma = ChromaLocation::TopLeft,
        _ => {}
    }
    YuvImage { width: vf.width, height: vf.height, layout: vf.layout, planes: vf.plane_refs(), color }
}

/// Compare our rendering of `file` frame `n` against FFmpeg's conversion of the
/// same frame of `reference` (defaults to `file`; pass the original to check a
/// proxy, which is then scaled to the proxy's size).
pub fn bench_color(file: &Path, n: i64, accel: HwAccel, reference: Option<&Path>) -> Result<()> {
    let (ours, vf) = ours_rgb(file, n, accel)?;
    let (reference, w, h) = match reference {
        Some(r) => reference_rgb(r, n, vf.color, Some((vf.width, vf.height)))?,
        None => reference_rgb(file, n, vf.color, None)?,
    };
    if (vf.width, vf.height) != (w, h) || reference.len() != ours.len() {
        bail!("size mismatch");
    }
    let mut max = [0u8; 3];
    let mut sum = [0u64; 3];
    let mut over2 = 0usize;
    for (i, (a, b)) in ours.iter().zip(&reference).enumerate() {
        let d = a.abs_diff(*b);
        max[i % 3] = max[i % 3].max(d);
        sum[i % 3] += d as u64;
        over2 += (d > 2) as usize;
    }
    let px = (w * h) as f64;
    let mean = sum.map(|s| s as f64 / px);
    let avg = |v: &[u8]| v.iter().map(|&x| x as f64).sum::<f64>() / v.len() as f64;
    println!(
        "  color frame {n} {:?} {:?}/{}/{:?}: mean |diff| R {:.2} G {:.2} B {:.2}  max R {} G {} B {}  >2: {:.2}%  avg level ours {:.1} ref {:.1}",
        accel,
        vf.color.matrix,
        if vf.color.full_range { "full" } else { "limited" },
        vf.color.chroma,
        mean[0],
        mean[1],
        mean[2],
        max[0],
        max[1],
        max[2],
        over2 as f64 * 100.0 / (px * 3.0),
        avg(&ours),
        avg(&reference),
    );
    Ok(())
}

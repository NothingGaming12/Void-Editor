//! `export::render_frame` (Frame to PNG and Freeze frame) draws a frame with
//! the export's own compositor: the same picture as the exported file at that
//! time, zoom and all, and a plain source frame when nothing else is on the
//! timeline. Skips itself without ffmpeg or a GPU.

use std::process::Command;
use std::sync::Arc;
use void_core::{Project, Rational, Time};
use void_engine::export::{Codec, ExportSettings, Framing, Phase, Preset, render_frame, start_export};

const W: u32 = 640;
const H: u32 = 360;

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

/// ffmpeg's decode of the frame at `seconds` as packed RGB.
fn decode_frame(path: &std::path::Path, seconds: f64) -> Option<Vec<u8>> {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-ss", &seconds.to_string(), "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .ok()?;
    (out.status.success() && out.stdout.len() == (W * H * 3) as usize).then_some(out.stdout)
}

fn rgb(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()
}

fn error(a: &[u8], b: &[u8]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len() as f64
}

#[test]
fn a_rendered_frame_is_the_exported_frame() {
    if void_render::headless_device().is_none() {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    }
    let dir = std::env::temp_dir().join(format!("void-frame-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let clip = dir.join("src.mp4");
    let made = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=3"])
        .args(["-c:v", "libx264", "-qp", "12", "-pix_fmt", "yuv420p", "-color_range", "tv", "-colorspace", "bt709"])
        .args(["-color_primaries", "bt709", "-color_trc", "bt709", "-y"])
        .arg(&clip)
        .status();
    if !made.is_ok_and(|s| s.success()) {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    let mut p = Project::new(Rational::new(30, 1), W, H);
    let src = p.add_source(void_engine::probe_source(&clip).unwrap());
    p.place_source(src, Time::ZERO);
    let id = p.add_zoom(secs(1.0), secs(2.0)).unwrap();
    let mut z = p.zoom(id).unwrap().clone();
    z.amount = 2.0;
    z.focus = [0.25, 0.25];
    z.ease_in = secs(0.5);
    z.ease_out = secs(0.5);
    p.set_zoom(id, &z);

    // Outside the zoom: the plain source frame.
    let plain = render_frame(&p, secs(0.5), W, H, Framing::Fit).unwrap();
    assert_eq!((plain.width, plain.height, plain.rgba.len()), (W, H, (W * H * 4) as usize));
    assert!(plain.rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255), "the picture is opaque");
    let want = decode_frame(&clip, 0.5).unwrap();
    let plain_err = error(&rgb(&plain.rgba), &want);
    eprintln!("plain frame vs ffmpeg decode: {plain_err:.3}");
    // testsrc2 is all hard chroma edges, where swscale ignores the chroma siting the shader honours.
    assert!(plain_err < 4.0, "{plain_err}");

    // At full zoom: the same picture the export writes for that time.
    let zoomed = render_frame(&p, secs(1.5), W, H, Framing::Fit).unwrap();
    let out = dir.join("out.mp4");
    let settings = ExportSettings {
        path: out.clone(),
        preset: Preset::matching(W, H, 30),
        codec: Codec::H264,
        bitrate_kbps: 12000,
        range: None,
        framing: Framing::Fit,
        software_fallback: true,
        force_software: true,
        ..Default::default()
    };
    let job = start_export(Arc::new(p.clone()), settings, || {});
    while !job.finished() {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(job.progress.lock().phase.clone(), Phase::Done, "export failed");
    let exported = decode_frame(&out, 1.5).unwrap();
    let zoom_err = error(&rgb(&zoomed.rgba), &exported);
    let unzoomed_err = error(&rgb(&plain.rgba), &exported);
    eprintln!("zoomed frame vs export {zoom_err:.3}, plain frame vs export {unzoomed_err:.3}");
    assert!(zoom_err < 2.0, "the frame differs from the export: {zoom_err}");
    assert!(unzoomed_err > zoom_err * 3.0, "the frame is zoomed");

    // And it writes a PNG that reads back as the same pixels.
    let png = dir.join("frame.png");
    zoomed.write_png(&png).unwrap();
    let back = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(&png)
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .unwrap();
    assert_eq!(back.stdout, rgb(&zoomed.rgba), "PNG round trip is lossless");
    let _ = std::fs::remove_dir_all(&dir);
}

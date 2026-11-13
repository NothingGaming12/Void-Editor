//! Text clips end to end: the compositor draws the rasterized picture where
//! the placement maths says, and the export (own decode/composite/encode
//! path) produces the same picture as the preview. GPU and ffmpeg tests skip
//! themselves when those aren't available.

use std::process::Command;
use std::sync::Arc;
use void_core::{Edge, Project, Rational, TextClip, Time, Transform};
use void_engine::export::{Codec, ExportSettings, Framing, Phase, Preset, start_export};
use void_engine::render_picture;
use void_render::{Compositor, FULL_FRAME, Layer, YuvImage, displayed_rgb, headless_device, native_layer_rect};

const W: u32 = 640;
const H: u32 = 360;

fn caption(text: &str) -> TextClip {
    let mut c = TextClip::new(text);
    c.style.size = 60.0;
    c.style.color = [255, 40, 40, 255];
    c.style.outline_width = 3.0;
    c.style.outline_color = [20, 20, 200, 255];
    c.style.shadow_distance = 5.0;
    c.style.box_color = [10, 120, 10, 200];
    c
}

fn project(t: Transform) -> (Project, void_core::ClipId) {
    let mut p = Project::new(Rational::new(30, 1), W, H);
    let id = p.add_text(caption("Hello, world"), Time::ZERO, Time::from_seconds(2.0), 0);
    p.set_transform(id, t);
    p.set_fade(id, Edge::Start, Time::from_seconds(0.5));
    (p, id)
}

/// The preview's picture of a project at `t`: text pictures composited over black.
fn preview_rgb(p: &Project, t: Time, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<u8> {
    let canvas = [p.width, p.height];
    let track = p.tracks_of(void_core::TrackKind::Video).next().unwrap();
    let mut comp = Compositor::new();
    let mut shown = vec![];
    if let Some(clip) = track.clip_at(t) {
        let pic = render_picture(clip.text.as_ref().unwrap(), canvas, 1.0).unwrap();
        shown.push((pic, clip.transform, clip.transform.opacity * clip.fade_opacity(t)));
    }
    let layers: Vec<Layer> = shown
        .iter()
        .map(|(pic, tr, opacity)| Layer {
            slot: 1,
            frame_id: pic.frame.id,
            image: YuvImage {
                width: pic.frame.width,
                height: pic.frame.height,
                layout: pic.frame.layout,
                planes: pic.frame.plane_refs(),
                color: pic.frame.color,
            },
            rect: native_layer_rect(pic.size, canvas, FULL_FRAME, canvas, tr),
            opacity: *opacity,
            key: None,
            crop: Default::default(),
            text: true,
            mix: None,
            vignette: None,
            grade: None,
            glow: None,
            fill: None,
        })
        .collect();
    comp.draw(device, queue, &layers, W, H);
    displayed_rgb(&comp.read_output(device, queue).unwrap())
}

#[test]
fn compositor_draws_text_where_placement_says() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let t = Transform { x: 0.1, y: -0.2, scale: 1.0, opacity: 1.0 };
    let (p, id) = project(t);
    let at = Time::from_seconds(1.0); // past the fade-in
    let shown = preview_rgb(&p, at, &device, &queue);
    let clip = p.clip(id).unwrap().1;
    let pic = render_picture(clip.text.as_ref().unwrap(), [W, H], 1.0).unwrap();
    let (pw, ph) = (pic.frame.width as i32, pic.frame.height as i32);
    // The bitmap's top left lands on a whole pixel: centre ± half its size.
    let left = ((0.5 + t.x) * W as f32 - pw as f32 / 2.0).round() as i32;
    let top = ((0.5 + t.y) * H as f32 - ph as f32 / 2.0).round() as i32;
    let (data, stride) = &pic.frame.planes[0];
    let mut worst = 0u8;
    for y in 0..ph {
        for x in 0..pw {
            let (sx, sy) = (left + x, top + y);
            if sx < 0 || sy < 0 || sx >= W as i32 || sy >= H as i32 {
                continue;
            }
            let px = &data[y as usize * stride + x as usize * 4..][..4];
            // Premultiplied over black is just the colour channels.
            let got = &shown[((sy as u32 * W + sx as u32) * 3) as usize..][..3];
            for c in 0..3 {
                worst = worst.max(got[c].abs_diff(px[c]));
            }
        }
    }
    assert!(worst <= 2, "composited text differs from its bitmap by {worst} levels");
    // Outside the picture it's black.
    assert_eq!(&shown[..3], &[0, 0, 0]);
    // And the fade: at the first frame the clip is invisible, halfway it's half.
    let first = preview_rgb(&p, Time::ZERO, &device, &queue);
    assert!(first.iter().all(|&v| v == 0), "opacity 0 at the start of the fade");
    let half = preview_rgb(&p, Time::from_seconds(0.25), &device, &queue);
    let sum = |v: &[u8]| v.iter().map(|&b| b as u64).sum::<u64>() as f64;
    let ratio = sum(&half) / sum(&shown);
    assert!((ratio - 0.5).abs() < 0.03, "half-way through the fade the picture is half as bright: {ratio}");
}

/// Decode one frame of `path` at `seconds` as RGB24 (`None` without ffmpeg).
fn decode_frame(path: &std::path::Path, seconds: f64) -> Option<Vec<u8>> {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-ss", &seconds.to_string(), "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .ok()?;
    (out.status.success() && out.stdout.len() == (W * H * 3) as usize).then_some(out.stdout)
}

#[test]
fn export_matches_the_preview() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    let (p, _) = project(Transform { x: -0.15, y: 0.25, scale: 1.0, opacity: 0.9 });
    let out = std::env::temp_dir().join(format!("void-text-export-{}.mp4", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let preset = Preset::matching(W, H, 30);
    let settings = ExportSettings {
        path: out.clone(),
        preset,
        codec: Codec::H264,
        bitrate_kbps: 8000,
        range: None,
        separate_audio: false,
        framing: Framing::Fit,
        software_fallback: true,
        force_software: true,
        ..Default::default()
    };
    let job = start_export(Arc::new(p.clone()), settings, || {});
    while !job.finished() {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let phase = job.progress.lock().phase.clone();
    assert_eq!(phase, Phase::Done, "export failed");
    for at in [1.0, 1.5] {
        let t = Time::from_seconds(at);
        let want = preview_rgb(&p, t, &device, &queue);
        let got = decode_frame(&out, at).expect("decoded frame");
        let mean = want.iter().zip(&got).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / want.len() as f64;
        // H.264 at 8 Mbit/s plus 4:2:0 chroma: small error, nothing like a
        // misplaced or missing caption (which would be ~5+ on this frame).
        eprintln!("export vs preview at {at}s: mean abs error {mean:.3}");
        assert!(mean < 1.5, "export vs preview at {at}s: mean abs error {mean:.2}");
        // The comparison can tell a placement error: the same preview moved by
        // two pixels is clearly further from the export.
        let shifted: Vec<u8> = (0..want.len()).map(|i| want[i.saturating_sub(6)]).collect();
        let off = shifted.iter().zip(&got).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / want.len() as f64;
        eprintln!("same, preview shifted 2 px: {off:.3}");
        assert!(off > mean * 1.5, "a 2 px shift ({off:.2}) must stand out from the match ({mean:.2})");
        let lit = got.iter().filter(|&&v| v > 40).count();
        assert!(lit > 2000, "the caption is visible in the export ({lit} bright samples)");
    }
    let _ = std::fs::remove_file(&out);
}

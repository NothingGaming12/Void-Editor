//! Camera follow end to end: a zoom block whose focus moves (a recorded
//! path, recorded through `Recorder` with a stall and skipped frames, and a
//! glide) exports exactly what the preview shows at every sampled frame.
//! GPU, font and ffmpeg tests skip themselves when those aren't available.

use std::process::Command;
use std::sync::Arc;
use void_core::{FocusMotion, Project, Rational, Recorder, TextClip, Time};
use void_engine::export::{Codec, ExportSettings, Framing, Phase, Preset, start_export};
use void_engine::render_picture;
use void_render::YuvImage;
use void_render::{Compositor, FULL_FRAME, Layer, displayed_rgb, headless_device, native_layer_rect, zoom_window};

const W: u32 = 640;
const H: u32 = 360;
const FPS: Rational = Rational::new(30, 1);

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

fn caption() -> TextClip {
    let mut c = TextClip::new("CAMERA FOLLOW TEST");
    c.style.size = 64.0;
    c.style.max_width = 0.95;
    c.style.color = [255, 40, 40, 255];
    c.style.box_color = [10, 120, 10, 255];
    c
}

fn project() -> Project {
    let mut p = Project::new(FPS, W, H);
    p.add_text(caption(), Time::ZERO, secs(4.0), 0);
    // 0…2 s: a recorded path sweeping left to right and up; 2…4 s: a glide.
    let a = p.add_zoom(secs(0.0), secs(2.0)).unwrap();
    let mut z = p.zoom(a).unwrap().clone();
    z.amount = 2.0;
    z.ease_in = secs(0.3);
    z.ease_out = secs(0.3);
    let mut rec = Recorder::new((z.start, z.end()), FPS);
    let mut n = 0;
    while n < 60 {
        let t = Time::from_frame(n, FPS);
        let s = t.as_seconds() as f32;
        rec.sample(t, [0.2 + 0.3 * s, 0.6 - 0.1 * s]);
        // A stall at frame 20 (the same picture for three UI frames) and frames 40-42 skipped.
        if n == 20 {
            rec.sample(t, [0.2 + 0.3 * s + 0.01, 0.6 - 0.1 * s]);
            rec.sample(t, [0.2 + 0.3 * s, 0.6 - 0.1 * s]);
        }
        n += if n == 40 { 3 } else { 1 };
    }
    assert!(z.apply_take((z.start, z.end()), rec.samples(), FPS));
    p.set_zoom(a, &z);
    let b = p.add_zoom(secs(2.0), secs(2.0)).unwrap();
    let mut z = p.zoom(b).unwrap().clone();
    z.amount = 2.5;
    z.motion = Some(FocusMotion::Glide { from: [0.8, 0.3], to: [0.3, 0.7] });
    p.set_zoom(b, &z);
    p
}
/// The preview's picture at `t`: the caption composited through the zoom window.
fn preview_rgb(p: &Project, t: Time, device: &wgpu::Device, queue: &wgpu::Queue, zoomed: bool) -> Vec<u8> {
    let canvas = [p.width, p.height];
    let track = p.tracks_of(void_core::TrackKind::Video).next().unwrap();
    let clip = track.clip_at(t).unwrap();
    let view = if zoomed { p.zoom_view_at(t) } else { None };
    let window = zoom_window(FULL_FRAME, view);
    // The export draws text at the nearest whole multiple of the zoom.
    let scale = view.map_or(1.0, |v| (1.0 / v[2]).round().max(1.0));
    let pic = render_picture(clip.text.as_ref().unwrap(), canvas, scale).unwrap();
    let layer = Layer {
        slot: 1,
        frame_id: pic.frame.id,
        image: YuvImage {
            width: pic.frame.width,
            height: pic.frame.height,
            layout: pic.frame.layout,
            planes: pic.frame.plane_refs(),
            color: pic.frame.color,
        },
        rect: native_layer_rect(pic.size, canvas, window, canvas, &clip.transform),
        opacity: 1.0,
        key: None,
        crop: Default::default(),
        text: true,
        mix: None,
        vignette: None,
        grade: None,
        effects: None,
        glow: None,
        fill: None,
    };
    let mut comp = Compositor::new();
    comp.draw(device, queue, &[layer], W, H);
    displayed_rgb(&comp.read_output(device, queue).unwrap())
}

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
fn export_follows_the_moving_camera_like_the_preview() {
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
    let p = project();
    // The camera really moves: the window differs from frame to frame.
    assert_ne!(p.zoom_view_at(secs(0.8)), p.zoom_view_at(secs(1.2)));
    assert_ne!(p.zoom_view_at(secs(2.8)), p.zoom_view_at(secs(3.2)));
    let out = std::env::temp_dir().join(format!("void-camera-export-{}.mp4", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let settings = ExportSettings {
        path: out.clone(),
        preset: Preset::matching(W, H, 30),
        codec: Codec::H264,
        bitrate_kbps: 30000,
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
    assert_eq!(job.progress.lock().phase.clone(), Phase::Done, "export failed");
    let err = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len() as f64;
    // Through the path (mid-sweep, at the stall, over the skipped frames) and the glide.
    for at in [0.5, 0.7, 1.0, 1.4, 2.6, 3.0, 3.4] {
        let t = Time::from_frame((at * 30.0f64).round() as i64, FPS);
        let want = preview_rgb(&p, t, &device, &queue, true);
        // The same block with its focus frozen where it was 0.4 s earlier.
        let mut still = p.clone();
        let z = still.zoom_at(t).unwrap().clone();
        let mut frozen = z.clone();
        frozen.focus = z.focus_at(t - secs(0.4));
        frozen.motion = None;
        still.set_zoom(z.id, &frozen);
        let other = preview_rgb(&still, t, &device, &queue, true);
        let got = decode_frame(&out, t.as_seconds()).expect("decoded frame");
        let (e, o) = (err(&want, &got), err(&other, &got));
        let f = Time::from_frame(1, FPS);
        let (prev, next) =
            (preview_rgb(&p, t - f, &device, &queue, true), preview_rgb(&p, t + f, &device, &queue, true));
        let neighbours = err(&prev, &got).min(err(&next, &got));
        eprintln!(
            "at {at}s: export vs preview {e:.3}, vs the next/previous frame {neighbours:.3}, vs a camera 0.4 s behind {o:.3}"
        );
        // The residual is the encoder's 4:2:0 chroma on sharp red-on-green text edges.
        assert!(e < 3.0, "export differs from the preview at {at}s: {e:.2}");
        assert!(neighbours > e * 2.0, "the export shows exactly this frame's camera at {at}s");
        assert!(o > e * 2.0, "the camera moved between them at {at}s ({o:.2} vs {e:.2})");
    }
    let _ = std::fs::remove_file(&out);
}

//! The zoom lane end to end: the compositor draws the zoom window of the
//! canvas, and the export (own decode/composite/encode path) produces the
//! same zoomed picture as the preview. GPU and ffmpeg tests skip themselves
//! when those aren't available.

use std::process::Command;
use std::sync::Arc;
use void_core::{Project, Rational, TextClip, Time};
use void_engine::export::{Codec, ExportSettings, Framing, Phase, Preset, start_export};
use void_engine::render_picture;
use void_render::{
    Compositor, FULL_FRAME, Layer, PixelLayout, YuvImage, displayed_rgb, headless_device, layer_rect,
    native_layer_rect, zoom_window,
};

const W: u32 = 640;
const H: u32 = 360;

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

/// A 640×360 picture in four colour quadrants: red, green / blue, white.
fn quadrants() -> Vec<u8> {
    let mut v = Vec::with_capacity((W * H * 4) as usize);
    for y in 0..H {
        for x in 0..W {
            v.extend_from_slice(match (x < W / 2, y < H / 2) {
                (true, true) => &[255, 0, 0, 255],
                (false, true) => &[0, 255, 0, 255],
                (true, false) => &[0, 0, 255, 255],
                (false, false) => &[255, 255, 255, 255],
            });
        }
    }
    v
}

fn pixel(rgb: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 3) as usize;
    [rgb[i], rgb[i + 1], rgb[i + 2]]
}

fn draw_quadrants(p: &Project, t: Time, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<u8> {
    let data = quadrants();
    let canvas = [p.width, p.height];
    let window = zoom_window(FULL_FRAME, p.zoom_view_at(t));
    let layer = Layer {
        slot: 1,
        frame_id: 0,
        image: YuvImage {
            width: W,
            height: H,
            layout: PixelLayout::Rgba,
            planes: [(&data, (W * 4) as usize), (&[], 0), (&[], 0)],
            color: Default::default(),
        },
        rect: layer_rect([W, H], canvas, window, &void_core::Transform::IDENTITY),
        opacity: 1.0,
        key: None,
        crop: Default::default(),
        text: false,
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

#[test]
fn compositor_shows_the_zoom_window() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let mut p = Project::new(Rational::new(30, 1), W, H);
    let id = p.add_zoom(secs(2.0), secs(4.0)).unwrap();
    let mut z = p.zoom(id).unwrap().clone();
    z.amount = 2.0;
    z.focus = [0.75, 0.25]; // the green quadrant
    z.ease_in = secs(1.0);
    z.ease_out = secs(1.0);
    p.set_zoom(id, &z);

    // Outside the block: the whole frame, four quadrants.
    let plain = draw_quadrants(&p, secs(1.0), &device, &queue);
    assert_eq!(pixel(&plain, 100, 50), [255, 0, 0]);
    assert_eq!(pixel(&plain, 500, 50), [0, 255, 0]);
    assert_eq!(pixel(&plain, 100, 300), [0, 0, 255]);
    assert_eq!(pixel(&plain, 500, 300), [255, 255, 255]);

    // At full zoom: only the green quadrant, filling the frame.
    let full = draw_quadrants(&p, secs(3.0), &device, &queue);
    for (x, y) in [(2, 2), (W - 3, 2), (2, H - 3), (W - 3, H - 3), (W / 2, H / 2)] {
        assert_eq!(pixel(&full, x, y), [0, 255, 0], "at ({x}, {y})");
    }

    // Half-way through the ease-in the window is bigger than the quadrant:
    // the green quadrant's far corner (screen top right) stays put, but the
    // bottom left now shows other colours.
    let mid = draw_quadrants(&p, secs(2.5), &device, &queue);
    assert_eq!(pixel(&mid, W - 3, 2), [0, 255, 0]);
    assert_ne!(pixel(&mid, 2, H - 3), [0, 255, 0]);
    assert_ne!(mid, plain);
    assert_ne!(mid, full);
    // Ease out is the mirror: the same window at the mirrored time.
    let out = draw_quadrants(&p, secs(5.5), &device, &queue);
    assert_eq!(out, mid);
}

fn caption() -> TextClip {
    let mut c = TextClip::new("ZOOM");
    c.style.size = 70.0;
    c.style.color = [255, 40, 40, 255];
    c.style.box_color = [10, 120, 10, 255];
    c
}

fn project() -> Project {
    let mut p = Project::new(Rational::new(30, 1), W, H);
    p.add_text(caption(), Time::ZERO, secs(2.0), 0);
    let id = p.add_zoom(secs(0.0), secs(2.0)).unwrap();
    let mut z = p.zoom(id).unwrap().clone();
    z.amount = 2.0;
    z.focus = [0.5, 0.5];
    z.ease_in = secs(0.5);
    z.ease_out = secs(0.5);
    p.set_zoom(id, &z);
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

/// Generated captions stay put under a zoom, unless the block zooms them too;
/// what the preview's layers say is what the export draws.
#[test]
fn captions_stay_out_of_the_zoom() {
    if !void_text::fonts_available() || headless_device().is_none() {
        eprintln!("SKIPPED: no fonts or no GPU adapter");
        return;
    }
    let frame = |p: &Project| void_engine::export::render_frame(p, secs(1.0), W, H, Framing::Fit).unwrap().rgba;
    let mut p = project();
    let zoom = p.zooms[0].id;
    let zoomed_text = frame(&p);
    let track = p.tracks.iter().position(|t| t.clips.iter().any(|c| c.is_text())).unwrap();
    p.tracks[track].clips[0].text.as_mut().unwrap().caption_set = 1;
    let still = frame(&p);
    let mut plain = p.clone();
    plain.zooms = Default::default();
    assert_eq!(still, frame(&plain), "as if there were no zoom");
    assert_ne!(still, zoomed_text);
    let mut z = p.zoom(zoom).unwrap().clone();
    z.zoom_captions = true;
    assert!(p.set_zoom(zoom, &z));
    assert_eq!(frame(&p), zoomed_text, "switched on: as text that is not a caption");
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
fn export_matches_the_zoomed_preview() {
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
    let out = std::env::temp_dir().join(format!("void-zoom-export-{}.mp4", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let settings = ExportSettings {
        path: out.clone(),
        preset: Preset::matching(W, H, 30),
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
    assert_eq!(job.progress.lock().phase.clone(), Phase::Done, "export failed");
    // Before the block's ease, half-way through it, and at full zoom.
    for at in [0.2, 1.0] {
        let t = Time::from_frame((at * 30.0) as i64, Rational::new(30, 1));
        let want = preview_rgb(&p, t, &device, &queue, true);
        let unzoomed = preview_rgb(&p, t, &device, &queue, false);
        let got = decode_frame(&out, at).expect("decoded frame");
        let err =
            |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len() as f64;
        let (zoomed_err, plain_err) = (err(&want, &got), err(&unzoomed, &got));
        eprintln!("at {at}s: export vs zoomed preview {zoomed_err:.3}, vs unzoomed preview {plain_err:.3}");
        assert!(zoomed_err < 2.0, "export differs from the zoomed preview at {at}s: {zoomed_err:.2}");
        assert!(plain_err > zoomed_err * 2.0, "the export is zoomed at {at}s ({plain_err:.2} vs {zoomed_err:.2})");
    }
    let _ = std::fs::remove_file(&out);
}

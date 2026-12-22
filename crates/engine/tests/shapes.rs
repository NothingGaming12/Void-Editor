//! Shapes and callouts end to end: boxes, an arrow with a wipe-in, a highlight
//! box and a shadow over a still under a zoom and a shake, exported in a
//! vertical (Shorts) frame with a cropping window, match the preview's
//! compositor. The source is a still generated with the `ffmpeg` CLI; the
//! test skips itself without ffmpeg or a GPU.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use void_core::{Project, Rational, Time};
use void_engine::export::{Codec, ExportSettings, Framing, Phase, Preset, framing_rect, start_export};
use void_engine::{decode_still, probe_source};
use void_render::{Compositor, Layer, YuvImage, displayed_rgb, headless_device, layer_rect, zoom_window};

/// Project (canvas) and output sizes: a 16:9 edit exported as a 9:16 short.
const CANVAS: [u32; 2] = [640, 360];
const OUT: [u32; 2] = [360, 640];
const FPS: i64 = 30;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

/// A detailed picture (ffmpeg's testsrc2) as a PNG still.
fn still(dir: &Path) -> Option<PathBuf> {
    let path = dir.join("pattern.png");
    let ok = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=640x360", "-frames:v", "1"])
        .arg(&path)
        .status()
        .is_ok_and(|s| s.success());
    ok.then_some(path)
}

/// The still on V1, a zoom block, a shake and five shapes over the same time.
fn project(png: &Path) -> Project {
    use void_core::{AnimKind, ShapeClip, ShapeKind, ShapeShadow, TextAnim};
    let mut p = Project::new(Rational::new(FPS, 1), CANVAS[0], CANVAS[1]);
    let s = p.add_source(probe_source(png).expect("probe"));
    let id = p.append_source(s)[0];
    let end = p.clip(id).unwrap().1.end();
    p.trim(id, void_core::Edge::End, secs(3.0).max(end), false);
    let z = p.add_zoom(Time::ZERO, secs(3.0)).unwrap();
    let mut zb = p.zoom(z).unwrap().clone();
    zb.amount = 1.5;
    zb.focus = [0.55, 0.45];
    zb.ease_in = secs(0.5);
    zb.ease_out = secs(0.5);
    p.set_zoom(z, &zb);
    p.add_shake(secs(1.0), secs(1.0));
    let mk = |kind, a, b, f: &dyn Fn(&mut ShapeClip)| {
        let mut s = ShapeClip::new(kind);
        (s.a, s.b) = (a, b);
        f(&mut s);
        s
    };
    let shapes = [
        mk(ShapeKind::Rectangle, [0.25, 0.25], [0.45, 0.45], &|s| {
            s.style.fill = [255, 220, 0, 120];
            s.style.shadow = Some(ShapeShadow::default());
        }),
        mk(ShapeKind::Ellipse, [0.5, 0.3], [0.8, 0.55], &|s| s.style.outline = [0, 200, 255, 255]),
        mk(ShapeKind::Arrow, [0.2, 0.8], [0.7, 0.6], &|s| {
            s.anim_in = TextAnim { kind: AnimKind::Wipe, seconds: 1.5, ..TextAnim::NONE };
            s.style.outline_width = 10.0;
        }),
        mk(ShapeKind::RoundedRect, [0.6, 0.65], [0.9, 0.9], &|s| {
            s.anim_in = TextAnim { kind: AnimKind::SlideUp, seconds: 0.8, ..TextAnim::NONE };
            s.anim_out = TextAnim { kind: AnimKind::Fade, seconds: 0.5, ..TextAnim::NONE };
        }),
        mk(ShapeKind::Highlight, [0.3, 0.2], [0.7, 0.7], &|s| s.style.dim = 0.5),
    ];
    for s in shapes {
        p.add_shape(s, Time::ZERO, secs(3.0), 1);
    }
    p
}

/// What the preview's compositor draws at `t` for the export's output frame.
fn preview(p: &Project, png: &Path, t: Time, framing: Framing, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<u8> {
    let frame = decode_still(png).unwrap();
    let clip = p.tracks_of(void_core::TrackKind::Video).next().unwrap().clip_at(t).unwrap();
    let base = framing_rect(CANVAS[0], CANVAS[1], OUT[0], OUT[1], framing);
    let window = zoom_window(base, p.zoom_view_at(t));
    let layer = Layer {
        slot: 1,
        frame_id: 0,
        image: YuvImage {
            width: frame.width,
            height: frame.height,
            layout: frame.layout,
            planes: frame.plane_refs(),
            color: frame.color,
        },
        rect: layer_rect([frame.width, frame.height], CANVAS, window, &clip.transform),
        opacity: 1.0,
        key: None,
        crop: clip.crop,
        text: false,
        mix: None,
        vignette: None,
        grade: None,
        effects: None,
        glow: None,
        fill: None,
    };
    let shake = p.shake_view_at(t, OUT[0] as f32 / OUT[1] as f32);
    let shapes = p.shapes_at(t);
    let mut comp = Compositor::new();
    comp.compose_all(device, queue, &[layer], &[], window, CANVAS, OUT[0], OUT[1], shake, None, &shapes);
    displayed_rgb(&comp.read_output(device, queue).unwrap())
}

fn decode_frame(path: &Path, seconds: f64) -> Option<Vec<u8>> {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-ss", &seconds.to_string(), "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .ok()?;
    (out.status.success() && out.stdout.len() == (OUT[0] * OUT[1] * 3) as usize).then_some(out.stdout)
}

fn mean_abs(a: &[u8], b: &[u8]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len() as f64
}

#[test]
fn export_matches_the_preview_with_shapes() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let dir = Dir(std::env::temp_dir().join(format!("void-shapes-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let Some(png) = still(&dir.0) else {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    };
    let p = project(&png);
    let framing = Framing::Crop { offset: 0.3 };
    let out = dir.0.join("short.mp4");
    let settings = ExportSettings {
        path: out.clone(),
        preset: Preset::matching(OUT[0], OUT[1], FPS),
        codec: Codec::H264,
        bitrate_kbps: 12000,
        range: None,
        separate_audio: false,
        framing,
        software_fallback: true,
        force_software: true,
        ..Default::default()
    };
    let job = start_export(Arc::new(p.clone()), settings, || {});
    while !job.finished() {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(job.progress.lock().phase.clone(), Phase::Done, "export failed");

    // The same project without shapes, for contrast.
    let mut plain = p.clone();
    for t in &mut plain.tracks {
        t.clips.retain(|c| !c.is_shape());
    }
    // 0.2 s: arrow mostly unwritten; 1.2 s: shake and zoom, arrow drawing; 2.8 s: fade out begun.
    for at in [0.2, 1.2, 2.8] {
        let t = Time::from_frame((at * FPS as f64) as i64, Rational::new(FPS, 1));
        let want = preview(&p, &png, t, framing, &device, &queue);
        let without = preview(&plain, &png, t, framing, &device, &queue);
        let got = decode_frame(&out, at).expect("decoded frame");
        let (err, err_without) = (mean_abs(&want, &got), mean_abs(&without, &got));
        eprintln!("at {at}s: export vs preview {err:.3}, vs preview without shapes {err_without:.3}");
        assert!(err < 3.0, "export differs from the preview at {at}s: {err:.2}");
        assert!(err_without > err * 1.5, "the shapes are in the export at {at}s ({err_without:.2} vs {err:.2})");
    }
}

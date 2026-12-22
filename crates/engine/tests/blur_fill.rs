//! Blurred background end to end: the export matches the preview's compositor
//! (one path) for a 16:9 still fitted in a vertical project, and for a wide
//! project exported as a vertical "fit" with blurred bars. The source is a
//! still generated with the `ffmpeg` CLI; the test skips itself without
//! ffmpeg or a GPU.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use void_core::{BlurFill, Project, Rational, Time};
use void_engine::export::{Codec, ExportSettings, Framing, Phase, Preset, framing_rect, start_export};
use void_engine::{decode_still, probe_source};
use void_render::{Compositor, Layer, YuvImage, displayed_rgb, headless_device, layer_fill, layer_rect};

const FPS: i64 = 30;
const WIDE: [u32; 2] = [640, 360];
const TALL: [u32; 2] = [360, 640];

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn still(dir: &Path) -> Option<PathBuf> {
    let path = dir.join("pattern.png");
    let ok = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=640x360", "-frames:v", "1"])
        .arg(&path)
        .status()
        .is_ok_and(|s| s.success());
    ok.then_some(path)
}

fn project(png: &Path, canvas: [u32; 2], fill: Option<BlurFill>) -> Project {
    project_zoomed(png, canvas, fill, false)
}

/// `zoom`: a 2x zoom on the left part of the frame for the whole clip.
fn project_zoomed(png: &Path, canvas: [u32; 2], fill: Option<BlurFill>, zoom: bool) -> Project {
    let mut p = Project::new(Rational::new(FPS, 1), canvas[0], canvas[1]);
    let s = p.add_source(probe_source(png).expect("probe"));
    let id = p.append_source(s)[0];
    let end = p.clip(id).unwrap().1.end();
    p.trim(id, void_core::Edge::End, Time::from_seconds(2.0).max(end), false);
    p.set_blur_fill(&[id], fill);
    if zoom {
        let z = p.add_zoom(Time::ZERO, Time::from_seconds(2.0)).unwrap();
        let mut zb = p.zoom(z).unwrap().clone();
        zb.amount = 2.0;
        zb.focus = [0.3, 0.5];
        zb.ease_in = Time::ZERO;
        zb.ease_out = Time::ZERO;
        p.set_zoom(z, &zb);
    }
    p
}

/// The preview's compositor for the export's output frame.
fn preview(
    p: &Project,
    png: &Path,
    out: [u32; 2],
    framing: Framing,
    bars: Option<BlurFill>,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> Vec<u8> {
    let canvas = [p.width, p.height];
    let frame = decode_still(png).unwrap();
    let clip = p.tracks_of(void_core::TrackKind::Video).next().unwrap().clips[0].clone();
    let window = void_render::zoom_window(
        framing_rect(canvas[0], canvas[1], out[0], out[1], framing),
        p.zoom_view_at(Time::from_seconds(0.5)),
    );
    let size = [frame.width, frame.height];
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
        rect: layer_rect(size, canvas, window, &clip.transform),
        opacity: 1.0,
        key: None,
        crop: clip.crop,
        text: false,
        mix: None,
        vignette: None,
        grade: None,
        effects: None,
        glow: None,
        fill: layer_fill(clip.blur_fill.as_ref(), size, canvas, window, &clip.crop),
    };
    let mut comp = Compositor::new();
    comp.compose_framed(device, queue, &[layer], &[], window, canvas, out[0], out[1], None, bars);
    displayed_rgb(&comp.read_output(device, queue).unwrap())
}

fn decode_frame(path: &Path, out: [u32; 2]) -> Option<Vec<u8>> {
    let o = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-ss", "0.5", "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .ok()?;
    (o.status.success() && o.stdout.len() == (out[0] * out[1] * 3) as usize).then_some(o.stdout)
}

/// With `VOID_DUMP=<dir>`, write the picture as a PPM there (to look at it).
fn dump(name: &str, rgb: &[u8], size: [u32; 2]) {
    if let Some(dir) = std::env::var_os("VOID_DUMP") {
        let mut data = format!("P6\n{} {}\n255\n", size[0], size[1]).into_bytes();
        data.extend_from_slice(rgb);
        std::fs::write(Path::new(&dir).join(name), data).unwrap();
    }
}

fn mean_abs(a: &[u8], b: &[u8]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len() as f64
}

fn export(p: &Project, out: [u32; 2], path: &Path, framing: Framing, fit_blur: Option<BlurFill>) {
    let settings = ExportSettings {
        path: path.to_path_buf(),
        preset: Preset::matching(out[0], out[1], FPS),
        codec: Codec::H264,
        bitrate_kbps: 12000,
        framing,
        force_software: true,
        fit_blur,
        ..Default::default()
    };
    let job = start_export(Arc::new(p.clone()), settings, || {});
    while !job.finished() {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(job.progress.lock().phase.clone(), Phase::Done, "export failed");
}

fn setup(name: &str) -> Option<(Dir, PathBuf, wgpu::Device, wgpu::Queue)> {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return None;
    };
    let dir = Dir(std::env::temp_dir().join(format!("void-{name}-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let Some(png) = still(&dir.0) else {
        eprintln!("SKIPPED: no ffmpeg");
        return None;
    };
    Some((dir, png, device, queue))
}

/// A per-clip fill in a vertical project: the export is the preview, and it
/// is not the black-bar picture.
#[test]
fn export_matches_the_preview_with_a_clip_fill() {
    let Some((dir, png, device, queue)) = setup("fill-clip") else { return };
    let fill = BlurFill { strength: 0.5, dim: 0.3, zoom: 1.2 };
    let p = project(&png, TALL, Some(fill));
    let out = dir.0.join("tall.mp4");
    export(&p, TALL, &out, Framing::Crop { offset: 0.0 }, None);
    let want = preview(&p, &png, TALL, Framing::Crop { offset: 0.0 }, None, &device, &queue);
    let black = preview(&project(&png, TALL, None), &png, TALL, Framing::Crop { offset: 0.0 }, None, &device, &queue);
    let got = decode_frame(&out, TALL).expect("decoded frame");
    let (err, err_black) = (mean_abs(&want, &got), mean_abs(&black, &got));
    dump("clip-fill.ppm", &want, TALL);
    eprintln!("clip fill: export vs preview {err:.3}, vs black bars {err_black:.3}");
    assert!(err < 2.5, "export differs from the preview: {err:.2}");
    assert!(err_black > err * 4.0, "the export has black bars ({err_black:.2} vs {err:.2})");
}

/// Shorts "fit" with blurred bars: a wide project exported vertical.
#[test]
fn export_matches_the_preview_with_blurred_fit_bars() {
    let Some((dir, png, device, queue)) = setup("fill-bars") else { return };
    let p = project(&png, WIDE, None);
    let bars = BlurFill { strength: 0.6, dim: 0.35, zoom: 1.1 };
    let out = dir.0.join("fit.mp4");
    export(&p, TALL, &out, Framing::Fit, Some(bars));
    let want = preview(&p, &png, TALL, Framing::Fit, Some(bars), &device, &queue);
    let black = preview(&p, &png, TALL, Framing::Fit, None, &device, &queue);
    let got = decode_frame(&out, TALL).expect("decoded frame");
    let (err, err_black) = (mean_abs(&want, &got), mean_abs(&black, &got));
    dump("fit-bars.ppm", &want, TALL);
    eprintln!("fit bars: export vs preview {err:.3}, vs black bars {err_black:.3}");
    assert!(err < 2.5, "export differs from the preview: {err:.2}");
    assert!(err_black > err * 4.0, "the export has black bars ({err_black:.2} vs {err:.2})");
}

/// The fill under a zoom: the background is part of the canvas, so it is
/// magnified with the window like everything else, and the export agrees.
#[test]
fn export_matches_the_preview_under_a_zoom() {
    let Some((dir, png, device, queue)) = setup("fill-zoom") else { return };
    let fill = BlurFill { strength: 0.4, dim: 0.2, zoom: 1.0 };
    let p = project_zoomed(&png, TALL, Some(fill), true);
    let out = dir.0.join("zoom.mp4");
    export(&p, TALL, &out, Framing::Crop { offset: 0.0 }, None);
    let want = preview(&p, &png, TALL, Framing::Crop { offset: 0.0 }, None, &device, &queue);
    let flat =
        preview(&project(&png, TALL, Some(fill)), &png, TALL, Framing::Crop { offset: 0.0 }, None, &device, &queue);
    let got = decode_frame(&out, TALL).expect("decoded frame");
    let (err, err_flat) = (mean_abs(&want, &got), mean_abs(&flat, &got));
    eprintln!("zoomed fill: export vs preview {err:.3}, vs unzoomed {err_flat:.3}");
    assert!(err < 2.5, "export differs from the preview: {err:.2}");
    assert!(err_flat > err * 4.0, "the export is not zoomed ({err_flat:.2} vs {err:.2})");
}

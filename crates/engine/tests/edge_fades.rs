//! Fades from and to black at a clip's free edges, end to end: an export
//! matches the preview (the player's layers composited as the app does) at
//! the start, middle and end of each fade, and the picture really is the
//! unfaded one scaled by the ramp. Skips itself without ffmpeg or a GPU.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use void_core::{Edge, Project, Rational, Time};
use void_engine::export::{Codec, ExportSettings, Phase, Preset, start_export};
use void_engine::probe_source;
use void_render::{Compositor, FULL_FRAME, Layer, YuvImage, displayed_rgb, headless_device};

const CANVAS: [u32; 2] = [640, 360];
const FPS: i64 = 30;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(name: &str) -> Dir {
    let dir = Dir(std::env::temp_dir().join(format!("void-transitions-{name}-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    dir
}

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

fn ffmpeg(args: &[&str], out: &Path) -> bool {
    Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y"])
        .args(args)
        .arg(out)
        .status()
        .is_ok_and(|s| s.success())
}

fn mean_abs(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len() as f64
}

fn export(p: &Project, out: &Path) {
    let settings = ExportSettings {
        path: out.to_path_buf(),
        preset: Preset::matching(CANVAS[0], CANVAS[1], FPS),
        codec: Codec::H264,
        bitrate_kbps: 16000,
        software_fallback: true,
        force_software: true,
        ..Default::default()
    };
    let job = start_export(Arc::new(p.clone()), settings, || {});
    while !job.finished() {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(job.progress.lock().phase.clone(), Phase::Done, "export failed");
}

fn exported_frame(path: &Path, seconds: f64) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-ss", &seconds.to_string(), "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .expect("ffmpeg");
    assert_eq!(out.stdout.len(), (CANVAS[0] * CANVAS[1] * 3) as usize, "decoded frame at {seconds}s");
    out.stdout
}

/// What the preview draws at `t`: the player's layers (its two workers per
/// track with transitions), composited as the app does.
fn previewed(
    player: &mut void_engine::Player,
    t: Time,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> (usize, Vec<u8>) {
    player.seek(t);
    // Every worker answers the seek, maybe with nearby frames first: wait
    // until each layer shows the exact frame (a quiet spell isn't proof on
    // a busy machine).
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        player.update();
        if player.settled() {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "the preview never showed the frame at {t}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let layers = player.layers();
    let drawn: Vec<Layer> = layers
        .iter()
        .map(|l| Layer {
            slot: l.slot,
            frame_id: 0,
            image: YuvImage {
                width: l.frame.width,
                height: l.frame.height,
                layout: l.frame.layout,
                planes: l.frame.plane_refs(),
                color: l.frame.color,
            },
            rect: void_render::layer_rect([l.frame.width, l.frame.height], CANVAS, FULL_FRAME, &l.transform),
            opacity: l.transform.opacity,
            key: l.key,
            crop: l.crop,
            text: false,
            mix: l.mix,
            vignette: None,
            grade: None,
            effects: None,
            glow: None,
            fill: None,
        })
        .collect();
    let mut comp = Compositor::new();
    comp.compose(device, queue, &drawn, &[], FULL_FRAME, CANVAS, CANVAS[0], CANVAS[1], None);
    (layers.len(), displayed_rgb(&comp.read_output(device, queue).unwrap()))
}

fn project(moving: &Path, fades: bool) -> Project {
    let mut p = Project::new(Rational::new(FPS, 1), CANVAS[0], CANVAS[1]);
    let s = p.add_source(probe_source(moving).expect("probe"));
    let clip = p.append_source(s)[0];
    p.trim(clip, Edge::End, secs(4.0), false);
    if fades {
        assert!(p.set_edge_fade(clip, Edge::Start, secs(1.0), true));
        assert!(p.set_edge_fade(clip, Edge::End, secs(1.0), true));
    }
    p
}

#[test]
fn fades_render_the_same_in_preview_and_export() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let dir = temp("edge-fades");
    let moving = dir.0.join("moving.mp4");
    let made = ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=s=640x360:r=30:d=4",
            "-c:v",
            "libx264",
            "-qp",
            "8",
            "-g",
            "15",
            "-pix_fmt",
            "yuv420p",
        ],
        &moving,
    );
    if !made {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    let (faded, plain) = (project(&moving, true), project(&moving, false));
    let (out, out_plain) = (dir.0.join("faded.mp4"), dir.0.join("plain.mp4"));
    export(&faded, &out);
    export(&plain, &out_plain);

    let mut player = match void_engine::Player::new(void_media::HwAccel::Software, || {}) {
        Ok(player) => player,
        Err(e) => {
            eprintln!("SKIPPED: no player ({e:#})");
            return;
        }
    };
    player.set_project(Arc::new(faded.clone()));
    let mean = |v: &[u8]| v.iter().map(|b| *b as f64).sum::<f64>() / v.len() as f64;
    // (time, expected opacity): black on the first frame, half way up, full,
    // half way down.
    for (at, opacity) in [(0.0, 0.0), (0.5, 0.5), (2.0, 1.0), (3.5, 0.5)] {
        let (n, want) = previewed(&mut player, secs(at), &device, &queue);
        let got = exported_frame(&out, at);
        let err = mean_abs(&want, &got);
        // The picture is the unfaded one times the opacity (the video is shown over black).
        let reference: Vec<u8> =
            exported_frame(&out_plain, at).iter().map(|b| (*b as f64 * opacity).round() as u8).collect();
        let ramp = mean_abs(&got, &reference);
        eprintln!(
            "at {at}s: {n} layer(s), export vs preview {err:.2}, export vs unfaded x {opacity}: {ramp:.2} (mean level {:.1})",
            mean(&got)
        );
        assert_eq!(n, 1, "layers at {at}s");
        assert!(err < 3.0, "export differs from the preview at {at}s: {err:.2}");
        assert!(ramp < 6.0, "faded picture is not the unfaded x {opacity} at {at}s: {ramp:.2}");
    }
    assert!(mean(&exported_frame(&out, 0.0)) < 1.5, "the first frame fades in from black");
}

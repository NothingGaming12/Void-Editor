//! Colour grade and LUT end to end: an export matches the preview (the
//! player's layers composited as the app does) and clearly differs from the
//! same edit ungraded, alone and across a transition (which blends the two
//! already-graded pictures). Skips itself without ffmpeg or a GPU.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use void_core::{ColorGrade, Crop, Edge, LutUse, Project, Rational, Time, TransitionKind, Vignette};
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
    let dir = Dir(std::env::temp_dir().join(format!("void-look-{name}-{}", std::process::id())));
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
            vignette: l.vignette,
            grade: l.grade.clone(),
            effects: l.effects,
            glow: l.glow,
            fill: None,
        })
        .collect();
    let mut comp = Compositor::new();
    // The shake as the app evaluates it: the project at this frame time.
    let shake = player.project().shake_view_at(t, CANVAS[0] as f32 / CANVAS[1] as f32);
    comp.compose(device, queue, &drawn, &[], FULL_FRAME, CANVAS, CANVAS[0], CANVAS[1], shake);
    (layers.len(), displayed_rgb(&comp.read_output(device, queue).unwrap()))
}

/// A 17-point LUT that cools the shadows and warms the highlights.
fn write_lut(path: &Path) {
    let n = 17;
    let mut text = format!("TITLE \"test look\"\nLUT_3D_SIZE {n}\n");
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let (r, g, b) = (r as f32 / 16.0, g as f32 / 16.0, b as f32 / 16.0);
                let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let (rr, gg, bb) = (r + 0.12 * (l - 0.4), g + 0.02 * (l - 0.5), b - 0.14 * (l - 0.4));
                text += &format!("{} {} {}\n", rr.clamp(0.0, 1.0), gg.clamp(0.0, 1.0), bb.clamp(0.0, 1.0));
            }
        }
    }
    std::fs::write(path, text).unwrap();
}

fn grade(lut: Option<u64>, k: f32) -> ColorGrade {
    ColorGrade {
        exposure: 1.3 * k,
        contrast: 0.6 * k,
        saturation: 0.8 * k,
        vibrance: 0.2,
        temperature: 0.8 * k,
        tint: -0.1,
        highlights: -0.2,
        shadows: 0.25,
        lut: lut.map(|id| LutUse { id, intensity: 0.7 }),
        ..Default::default()
    }
}

fn project(moving: &Path, lut: &Path, graded: bool) -> Project {
    let mut p = Project::new(Rational::new(FPS, 1), CANVAS[0], CANVAS[1]);
    let s = p.add_source(probe_source(moving).expect("probe"));
    let clip = p.append_source(s)[0];
    p.trim(clip, Edge::End, secs(3.0), false);
    p.set_crop(&[clip], Crop { left: 0.1, top: 0.05, ..Crop::NONE });
    p.set_vignette(&[clip], Some(Vignette { amount: 0.5, softness: 0.5, ..Default::default() }));
    if graded {
        let id = p.add_lut("test look", lut.to_path_buf(), None);
        assert!(p.set_color(&[clip], Some(grade(Some(id), 1.0))));
    }
    p
}

/// Two clips back to back with a dissolve across their cut, each graded its own way.
fn transition_project(moving: &Path, lut: &Path, graded: bool) -> (Project, f64) {
    let mut p = Project::new(Rational::new(FPS, 1), CANVAS[0], CANVAS[1]);
    let s = p.add_source(probe_source(moving).expect("probe"));
    let a = p.append_source(s)[0];
    p.trim(a, Edge::End, secs(1.5), false);
    let b = p.append_source(s)[0];
    p.trim(b, Edge::End, secs(3.0), false);
    let cut = p.clip(b).unwrap().1.start;
    assert!(!p.add_transition(b, TransitionKind::CrossDissolve, secs(0.6), false).is_empty());
    if graded {
        let id = p.add_lut("test look", lut.to_path_buf(), None);
        assert!(p.set_color(&[a], Some(grade(Some(id), 1.0))));
        assert!(p.set_color(&[b], Some(grade(None, -1.0))));
    }
    (p, cut.as_seconds())
}

fn make_source(dir: &Dir) -> Option<PathBuf> {
    let moving = dir.0.join("moving.mp4");
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "gradients=s=640x360:r=30:d=3:speed=0.02:c0=0x806040:c1=0x4080a0:c2=0x90a070:c3=0x305060:nb_colors=4",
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
    )
    .then_some(moving)
}

fn player() -> Option<void_engine::Player> {
    match void_engine::Player::new(void_media::HwAccel::Software, || {}) {
        Ok(player) => Some(player),
        Err(e) => {
            eprintln!("SKIPPED: no player ({e:#})");
            None
        }
    }
}

#[test]
fn grade_and_lut_render_the_same_in_preview_and_export() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let dir = temp("color");
    let Some(moving) = make_source(&dir) else {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    };
    let lut = dir.0.join("look.cube");
    write_lut(&lut);
    let (graded, plain) = (project(&moving, &lut, true), project(&moving, &lut, false));
    let (out, out_plain) = (dir.0.join("graded.mp4"), dir.0.join("plain.mp4"));
    export(&graded, &out);
    export(&plain, &out_plain);
    let Some(mut player) = player() else { return };
    player.set_project(Arc::new(graded.clone()));
    for at in [0.5, 1.5, 2.5] {
        let t = Time::from_frame((at * FPS as f64).round() as i64, Rational::new(FPS, 1));
        let (n, want) = previewed(&mut player, t, &device, &queue);
        let got = exported_frame(&out, t.as_seconds());
        let err = mean_abs(&want, &got);
        let changed = mean_abs(&got, &exported_frame(&out_plain, t.as_seconds()));
        eprintln!("at {at}s: export vs preview {err:.2}, vs the ungraded edit {changed:.2}");
        assert_eq!(n, 1);
        assert!(err < 3.0, "export differs from the preview at {at}s: {err:.2}");
        assert!(changed > 20.0, "the grade shows at {at}s: {changed:.2}");
    }
}

#[test]
fn a_transition_blends_the_two_graded_pictures_in_preview_and_export() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let dir = temp("color-transition");
    let Some(moving) = make_source(&dir) else {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    };
    let lut = dir.0.join("look.cube");
    write_lut(&lut);
    let (graded, cut) = transition_project(&moving, &lut, true);
    let (plain, _) = transition_project(&moving, &lut, false);
    let (out, out_plain) = (dir.0.join("graded.mp4"), dir.0.join("plain.mp4"));
    export(&graded, &out);
    export(&plain, &out_plain);
    let Some(mut player) = player() else { return };
    player.set_project(Arc::new(graded.clone()));
    // Before, in the middle of and after the 0.6 s dissolve.
    for at in [cut - 0.5, cut, cut + 0.5] {
        let t = Time::from_frame((at * FPS as f64).round() as i64, Rational::new(FPS, 1));
        let (n, want) = previewed(&mut player, t, &device, &queue);
        let got = exported_frame(&out, t.as_seconds());
        let err = mean_abs(&want, &got);
        let changed = mean_abs(&got, &exported_frame(&out_plain, t.as_seconds()));
        eprintln!("at {at:.2}s ({n} layers): export vs preview {err:.2}, vs ungraded {changed:.2}");
        assert!(err < 3.0, "export differs from the preview at {at}s: {err:.2}");
        assert!(changed > 15.0, "the grade shows at {at}s: {changed:.2}");
        if (at - cut).abs() < 0.01 {
            assert_eq!(n, 2, "both sides are drawn mid-transition");
        }
    }
}

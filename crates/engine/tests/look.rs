//! Vignette, glow and shake end to end: an export matches the preview (the
//! player's layers composited as the app does, with the project's shake at
//! that frame) and clearly differs from the same edit without them. Skips
//! itself without ffmpeg or a GPU.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use void_core::{Edge, Glow, Project, Rational, Time, Vignette};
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

fn project(moving: &Path, look: bool) -> Project {
    let mut p = Project::new(Rational::new(FPS, 1), CANVAS[0], CANVAS[1]);
    let s = p.add_source(probe_source(moving).expect("probe"));
    let clip = p.append_source(s)[0];
    p.trim(clip, Edge::End, secs(3.0), false);
    if look {
        assert!(p.set_vignette(&[clip], Some(Vignette { amount: 0.8, softness: 0.6, ..Default::default() })));
        assert!(p.set_glow(&[clip], Some(Glow { threshold: 0.5, amount: 1.0, radius: 0.4, ..Default::default() })));
        let shake = p.add_shake(secs(1.0), secs(1.5)).unwrap();
        let mut b = p.shake(shake).unwrap().clone();
        b.amount = 1.0;
        b.decay = 0.3;
        assert!(p.set_shake(shake, &b));
    }
    p
}

/// Every effect of the stack, with vignette, glow and colour options, on a
/// clip at a fifth of a second into a frame-seeded pattern: the exported
/// picture is the previewed one.
#[test]
fn an_effect_stack_renders_the_same_in_preview_and_export() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let dir = temp("stack");
    let moving = dir.0.join("moving.mp4");
    let source = ["-f", "lavfi", "-i", "testsrc=s=640x360:r=30:d=2", "-c:v", "libx264", "-qp", "8"];
    if !ffmpeg(&[&source[..], &["-g", "15", "-pix_fmt", "yuv420p"]].concat(), &moving) {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    let plain = project(&moving, false);
    let mut p = plain.clone();
    let clip = p.tracks_of(void_core::TrackKind::Video).next().unwrap().clips[0].id;
    for s in void_core::EFFECTS {
        assert!(p.edit_effects(&[clip], &void_core::StackEdit::Add(s.id)));
    }
    // Coarse grain survives the encoder.
    for (key, value) in [("size", 8.0), ("amount", 0.6)] {
        let set = void_core::StackEdit::Set { effect: "grain".into(), nth: 0, key, value };
        assert!(p.edit_effects(&[clip], &set));
    }
    p.set_vignette(&[clip], Some(Vignette { size: 0.8, roundness: 1.0, color: [60, 0, 80], ..Default::default() }));
    p.set_glow(&[clip], Some(Glow { tint: Some([255, 160, 60]), ..Default::default() }));
    let out = dir.0.join("out.mp4");
    export(&p, &out);
    let player_of = |p: Project| {
        let mut player = void_engine::Player::new(void_media::HwAccel::Software, || {}).ok()?;
        player.set_project(Arc::new(p));
        Some(player)
    };
    let (Some(mut player), Some(mut without)) = (player_of(p), player_of(plain)) else {
        eprintln!("SKIPPED: no player");
        return;
    };
    for frame in [6, 37] {
        let t = Time::from_frame(frame, Rational::new(FPS, 1));
        let seen = previewed(&mut player, t, &device, &queue).1;
        let exported = exported_frame(&out, t.as_seconds());
        let same = mean_abs(&seen, &exported);
        let next = previewed(&mut player, t + Time::from_frame(1, Rational::new(FPS, 1)), &device, &queue).1;
        let other = mean_abs(&next, &exported);
        // On brightness alone: the file has half the colour resolution, which
        // the fringes of the aberration lose.
        let luma = |v: &[u8]| -> Vec<u8> {
            v.chunks(3).map(|p| ((p[0] as u32 * 54 + p[1] as u32 * 183 + p[2] as u32 * 19) >> 8) as u8).collect()
        };
        let bright = mean_abs(&luma(&seen), &luma(&exported));
        let bright_next = mean_abs(&luma(&next), &luma(&exported));
        eprintln!("frame {frame}: {same:.2} (next {other:.2}), brightness {bright:.2} (next {bright_next:.2})");
        assert!(bright < 2.5 && same < 6.0, "frame {frame}: {same:.2} levels apart, {bright:.2} in brightness");
        assert!(bright_next > 2.0 * bright, "the grain is the one of this very frame");
        let bare = previewed(&mut without, t, &device, &queue).1;
        assert!(mean_abs(&bare, &exported) > 10.0, "and the effects are visible");
    }
}

#[test]
fn vignette_glow_and_shake_render_the_same_in_preview_and_export() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let dir = temp("look");
    let moving = dir.0.join("moving.mp4");
    let made = ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=s=640x360:r=30:d=3",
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
    let (look, plain) = (project(&moving, true), project(&moving, false));
    let (out, out_plain) = (dir.0.join("look.mp4"), dir.0.join("plain.mp4"));
    export(&look, &out);
    export(&plain, &out_plain);

    let mut player = match void_engine::Player::new(void_media::HwAccel::Software, || {}) {
        Ok(player) => player,
        Err(e) => {
            eprintln!("SKIPPED: no player ({e:#})");
            return;
        }
    };
    player.set_project(Arc::new(look.clone()));
    // Before the shake (vignette and glow), early in it (strong), and late in it.
    for at in [0.5, 1.1, 1.6, 2.3] {
        let t = Time::from_frame((at * FPS as f64).round() as i64, Rational::new(FPS, 1));
        let (n, want) = previewed(&mut player, t, &device, &queue);
        let got = exported_frame(&out, t.as_seconds());
        let err = mean_abs(&want, &got);
        let changed = mean_abs(&got, &exported_frame(&out_plain, t.as_seconds()));
        eprintln!("at {at}s: export vs preview {err:.2}, vs the plain edit {changed:.2}");
        assert_eq!(n, 1);
        assert!(err < 3.0, "export differs from the preview at {at}s: {err:.2}");
        assert!(changed > 8.0, "the effects show at {at}s: {changed:.2}");
    }
}

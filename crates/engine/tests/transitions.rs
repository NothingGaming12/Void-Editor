//! Transitions end to end.
//!
//! Video: an export with a cross dissolve and a wipe matches the preview's
//! compositor fed the same two pictures and weights, and a clip that starts
//! at the first frame of its file (no handle) holds that frame for the part
//! of the transition before the cut. Media is generated with the `ffmpeg`
//! CLI; those tests skip themselves without ffmpeg or a GPU.
//!
//! Audio: a crossfade through the real mixer (`TimelineAudio`, shared by
//! playback and export) keeps the loudness constant, plays each side's
//! handle, and is silent where a file has none.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use void_core::{Edge, Project, Rational, Source, SourceAudio, Time, TrackKind, TransitionKind};
use void_engine::export::{Codec, ExportSettings, Phase, Preset, start_export};
use void_engine::{TimelineAudio, decode_still, probe_source};
use void_media::{HwAccel, VideoDecoder, VideoFrame};
use void_render::{Compositor, FULL_FRAME, Layer, YuvImage, displayed_rgb, headless_device, transition_mix};

const CANVAS: [u32; 2] = [640, 360];
const FPS: i64 = 30;
const RATE: u32 = 48_000;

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

/// The frame of `path` shown at source time `at`.
fn video_frame(path: &Path, at: Time) -> VideoFrame {
    let mut dec = VideoDecoder::open(path, HwAccel::Software).unwrap();
    while let Some(f) = dec.next_frame().unwrap() {
        if dec.current_covers(at) || f.time > at {
            return dec.take_frame(f).unwrap();
        }
    }
    panic!("no frame at {at:?}");
}

/// What the compositor draws for the outgoing picture `a` and the incoming
/// `b` of a transition at `progress` (`None` = that picture alone).
fn blended(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    a: &VideoFrame,
    b: &VideoFrame,
    transition: Option<(TransitionKind, f32)>,
) -> Vec<u8> {
    fn layer(slot: u64, f: &VideoFrame, mix: Option<void_render::Mix>) -> Layer<'_> {
        Layer {
            slot,
            frame_id: 0,
            image: YuvImage {
                width: f.width,
                height: f.height,
                layout: f.layout,
                planes: f.plane_refs(),
                color: f.color,
            },
            rect: FULL_FRAME,
            opacity: 1.0,
            key: None,
            crop: Default::default(),
            text: false,
            mix: mix.map(|m| (1, m)),
            vignette: None,
            grade: None,
            effects: None,
            glow: None,
            fill: None,
        }
    }
    let layers: Vec<Layer> = match transition {
        Some((kind, p)) => [(1, a, false), (2, b, true)]
            .into_iter()
            .filter_map(|(slot, f, incoming)| Some(layer(slot, f, Some(transition_mix(kind, p, incoming, CANVAS)?))))
            .collect(),
        None => vec![layer(1, a, None)],
    };
    let mut comp = Compositor::new();
    comp.compose(device, queue, &layers, &[], FULL_FRAME, CANVAS, CANVAS[0], CANVAS[1], None);
    displayed_rgb(&comp.read_output(device, queue).unwrap())
}

#[test]
fn export_blends_like_the_preview_and_holds_the_edge_frame() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let dir = temp("video");
    let (bars, pattern, moving) = (dir.0.join("bars.png"), dir.0.join("pattern.png"), dir.0.join("moving.mp4"));
    let made = ffmpeg(&["-f", "lavfi", "-i", "smptebars=s=640x360", "-frames:v", "1"], &bars)
        && ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360", "-frames:v", "1"], &pattern)
        // Changes a lot from frame to frame, so a held frame can be told from a playing one.
        && ffmpeg(
            &[
                "-f", "lavfi", "-i", "testsrc=s=640x360:r=30:d=2,hue=H=6*t", "-c:v", "libx264", "-qp", "8", "-g", "15",
                "-pix_fmt", "yuv420p",
            ],
            &moving,
        );
    if !made {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    // V1: bars 0–2 s, pattern 2–4 s, the video 4–6 s (from its first frame).
    let mut p = Project::new(Rational::new(FPS, 1), CANVAS[0], CANVAS[1]);
    let mut ids = vec![];
    for (path, len) in [(&bars, 2.0), (&pattern, 2.0), (&moving, 2.0)] {
        let s = p.add_source(probe_source(path).expect("probe"));
        let id = p.append_source(s)[0];
        let start = p.clip(id).unwrap().1.start;
        p.trim(id, Edge::End, start + secs(len), false);
        ids.push(id);
    }
    assert_eq!(p.clip(ids[2]).unwrap().1.start, secs(4.0));
    assert_eq!(p.add_transition(ids[1], TransitionKind::WipeRight, secs(1.0), true).len(), 1);
    assert_eq!(p.add_transition(ids[2], TransitionKind::CrossDissolve, secs(1.0), true).len(), 1);
    assert_eq!(p.duration(), secs(6.0), "transitions don't change the timeline's length");
    let out = dir.0.join("out.mp4");
    export(&p, &out);

    let (a, b) = (decode_still(&bars).unwrap(), decode_still(&pattern).unwrap());
    // The wipe, half way (the cut): left half incoming, right half outgoing.
    let got = exported_frame(&out, 2.0);
    let want = blended(&device, &queue, &a, &b, Some((TransitionKind::WipeRight, 0.5)));
    let (err, plain) = (mean_abs(&want, &got), mean_abs(&blended(&device, &queue, &b, &b, None), &got));
    eprintln!("wipe at the cut: export vs preview {err:.2}, vs the incoming clip alone {plain:.2}");
    assert!(err < 2.5 && plain > err * 4.0, "{err:.2} / {plain:.2}");
    // Outside the transition: one clip only.
    let got = exported_frame(&out, 1.0);
    assert!(mean_abs(&blended(&device, &queue, &a, &a, None), &got) < 2.5);

    // The dissolve into the video. Before the cut the video has no media
    // (it starts at its first frame), so that frame is held; after the cut
    // it plays.
    let first = video_frame(&moving, Time::ZERO);
    let later = video_frame(&moving, secs(0.2));
    // Whole frames: 3.8 s and 4.2 s are frames 114 and 126 of the output.
    for (at, p_, frame, other, what) in
        [(3.8, 0.3, &first, &later, "held first frame"), (4.2, 0.7, &later, &first, "playing frame")]
    {
        let got = exported_frame(&out, at);
        let want = blended(&device, &queue, &b, frame, Some((TransitionKind::CrossDissolve, p_)));
        let wrong = blended(&device, &queue, &b, other, Some((TransitionKind::CrossDissolve, p_)));
        let (err, err_wrong) = (mean_abs(&want, &got), mean_abs(&wrong, &got));
        eprintln!("dissolve at {at}s ({what}): export vs preview {err:.2}, vs the other frame {err_wrong:.2}");
        assert!(err < 3.0, "export differs from the preview at {at}s: {err:.2}");
        assert!(err_wrong > err * 2.0, "{what} at {at}s ({err_wrong:.2} vs {err:.2})");
    }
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

#[test]
fn the_preview_shows_what_export_writes() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let dir = temp("preview");
    let (bars, moving) = (dir.0.join("bars.png"), dir.0.join("moving.mp4"));
    let made = ffmpeg(&["-f", "lavfi", "-i", "smptebars=s=640x360", "-frames:v", "1"], &bars)
        && ffmpeg(
            &[
                "-f",
                "lavfi",
                "-i",
                "testsrc=s=640x360:r=30:d=4,hue=H=6*t",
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
    // V1: the video's 1–3 s (handles both sides), a wipe into the still
    // (2–4 s), a dissolve back into the video from its first frame (4–6 s).
    let mut p = Project::new(Rational::new(FPS, 1), CANVAS[0], CANVAS[1]);
    let video = p.add_source(probe_source(&moving).expect("probe"));
    let still = p.add_source(probe_source(&bars).expect("probe"));
    let a = p.append_source(video)[0];
    p.trim(a, Edge::Start, secs(1.0), true);
    p.trim(a, Edge::End, secs(2.0), true);
    let b = p.append_source(still)[0];
    p.trim(b, Edge::End, secs(4.0), false);
    let c = p.append_source(video)[0];
    p.trim(c, Edge::End, secs(6.0), false);
    assert_eq!(p.add_transition(b, TransitionKind::WipeDown, secs(1.0), true).len(), 1);
    assert_eq!(p.add_transition(c, TransitionKind::CrossDissolve, secs(1.0), true).len(), 1);
    let out = dir.0.join("out.mp4");
    export(&p, &out);

    let mut player = match void_engine::Player::new(HwAccel::Software, || {}) {
        Ok(player) => player,
        Err(e) => {
            eprintln!("SKIPPED: no player ({e:#})");
            return;
        }
    };
    player.set_project(Arc::new(p.clone()));
    assert_eq!(player.transition_slots().len(), 2, "one track, two sub-lanes");
    // (time, layers expected): a plain clip, the middle of each transition
    // (two pictures), just inside each one, and the last frame before a cut.
    for (at, layers) in [(1.0, 1), (1.8, 2), (2.0, 2), (2.2, 2), (3.0, 1), (3.6, 2), (4.0, 2), (4.4, 2), (5.0, 1)] {
        let (n, want) = previewed(&mut player, secs(at), &device, &queue);
        let got = exported_frame(&out, at);
        let err = mean_abs(&want, &got);
        eprintln!("at {at}s: {n} layer(s), export vs preview {err:.2}");
        assert_eq!(n, layers, "layers at {at}s");
        assert!(err < 3.0, "export differs from the preview at {at}s: {err:.2}");
    }
}

/// The transitions that combine whole pictures, on cuts between two videos:
/// what the player's layers draw is what export writes.
#[test]
fn new_transitions_export_as_previewed() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let dir = temp("new-kinds");
    let (bars, moving) = (dir.0.join("bars.png"), dir.0.join("moving.mp4"));
    let encode = ["-c:v", "libx264", "-qp", "8", "-g", "15", "-pix_fmt", "yuv420p"];
    let made = ffmpeg(&["-f", "lavfi", "-i", "smptebars=s=640x360", "-frames:v", "1"], &bars)
        && ffmpeg(&[&["-f", "lavfi", "-i", "testsrc=s=640x360:r=30:d=4"][..], &encode[..]].concat(), &moving);
    if !made {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    let kinds: Vec<TransitionKind> = TransitionKind::ALL.into_iter().skip(6).collect();
    let mut p = Project::new(Rational::new(FPS, 1), CANVAS[0], CANVAS[1]);
    let sources = [&bars, &moving].map(|f| p.add_source(probe_source(f).expect("probe")));
    let mut cuts = vec![];
    for i in 0..=kinds.len() {
        let id = p.append_source(sources[i % 2])[0];
        let start = p.clip(id).unwrap().1.start;
        p.trim(id, Edge::End, start + secs(1.0), false);
        if i > 0 {
            assert_eq!(p.add_transition(id, kinds[i - 1], secs(0.4), true).len(), 1);
            cuts.push(start);
        }
    }
    let out = dir.0.join("out.mp4");
    export(&p, &out);
    let mut player = match void_engine::Player::new(HwAccel::Software, || {}) {
        Ok(player) => player,
        Err(e) => {
            eprintln!("SKIPPED: no player ({e:#})");
            return;
        }
    };
    player.set_project(Arc::new(p));
    for (kind, cut) in kinds.iter().zip(cuts) {
        let at = cut + Time::from_frame(1, Rational::new(FPS, 1));
        let (n, want) = previewed(&mut player, at, &device, &queue);
        let err = mean_abs(&want, &exported_frame(&out, at.as_seconds()));
        eprintln!("{kind:?}: export vs preview {err:.2}");
        assert_eq!(n, 2, "{kind:?}");
        // Glitches and splits are all colour edges, which 4:2:0 softens.
        assert!(err < 6.0, "{kind:?}: export differs from the preview: {err:.2}");
    }
}

/// A 4 s stereo WAV of a sine at `hz`, amplitude 0.5.
fn sine_wav(path: &Path, hz: f64) {
    let frames = RATE as usize * 4;
    let data_len = frames * 4;
    let mut b = Vec::with_capacity(44 + data_len);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(data_len as u32).to_le_bytes());
    for i in 0..frames {
        let v = (0.5 * (2.0 * std::f64::consts::PI * hz * i as f64 / RATE as f64).sin() * i16::MAX as f64) as i16;
        b.extend_from_slice(&v.to_le_bytes());
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

/// Two audio clips, 440 Hz then 880 Hz, cut at 2 s with a 1 s crossfade.
/// `handles`: each clip is the middle of its file; otherwise the first runs
/// to the end of its file and the second starts at the beginning of its own.
fn crossfade_project(dir: &Path, handles: bool) -> Project {
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let mut ids = vec![];
    for (name, hz) in [("a.wav", 440.0), ("b.wav", 880.0)] {
        let path = dir.join(name);
        sine_wav(&path, hz);
        let src = p.add_source(Source {
            id: 0,
            path,
            name: name.into(),
            duration: secs(4.0),
            video: None,
            audio: vec![SourceAudio { stream: 0, channels: 2, sample_rate: RATE, title: None }],
            fingerprint: None,
        });
        ids.push(p.append_source(src)[0]);
    }
    if handles {
        // 1–3 s of each file, back to back from 0.
        p.trim(ids[0], Edge::Start, secs(1.0), true);
        p.trim(ids[0], Edge::End, secs(2.0), true);
        p.trim(ids[1], Edge::Start, secs(3.0), true);
        p.trim(ids[1], Edge::End, secs(4.0), true);
    } else {
        p.trim(ids[0], Edge::Start, secs(2.0), true);
    }
    let track = p.tracks_of(TrackKind::Audio).next().unwrap();
    assert_eq!((track.clips[0].end(), track.clips[1].start), (secs(2.0), secs(2.0)));
    assert_eq!(p.add_transition(ids[1], TransitionKind::CrossDissolve, secs(1.0), true).len(), 1);
    p
}

/// Left channel of `[from, to)` seconds, rendered in chunks of `chunk` frames.
fn render(p: &Project, from: f64, to: f64, chunk: usize) -> Vec<f32> {
    let mut audio = TimelineAudio::new(Arc::new(p.clone()), RATE);
    let (mut out, mut buf, mut pos) = (vec![], vec![0f32; chunk * 2], secs(from));
    while pos < secs(to) {
        audio.render(pos, &mut buf);
        out.extend(buf.iter().step_by(2));
        pos += audio.frames_to_time(chunk);
    }
    out.truncate(((to - from) * RATE as f64) as usize);
    out
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

/// Amplitude of the `hz` component of `x` (a single-bin Fourier sum).
fn tone(x: &[f32], hz: f64) -> f64 {
    let w = 2.0 * std::f64::consts::PI * hz / RATE as f64;
    let (s, c) = x.iter().enumerate().fold((0.0, 0.0), |(s, c), (i, v)| {
        (s + *v as f64 * (w * i as f64).sin(), c + *v as f64 * (w * i as f64).cos())
    });
    2.0 * (s * s + c * c).sqrt() / x.len() as f64
}

#[test]
fn crossfade_keeps_loudness_and_plays_both_handles() {
    let dir = temp("audio");
    let p = crossfade_project(&dir.0, true);
    let x = render(&p, 0.0, 4.0, 1024);
    let at = |s: f64| &x[(s * RATE as f64) as usize..((s + 0.05) * RATE as f64) as usize];
    let full = 0.5 / 2f64.sqrt();
    // Outside the crossfade: one clip, untouched.
    assert!((rms(at(1.0)) - full).abs() < 0.01 && tone(at(1.0), 880.0) < 0.01);
    assert!((rms(at(3.0)) - full).abs() < 0.01 && tone(at(3.0), 440.0) < 0.01);
    // Inside (1.5–2.5 s): constant power all the way through …
    for s in [1.5, 1.6, 1.75, 1.9, 2.0, 2.1, 2.25, 2.4] {
        let r = rms(at(s));
        assert!((r - full).abs() < 0.05 * full + 0.012, "rms {r:.4} at {s}s (want {full:.4})");
    }
    // … with the outgoing clip still playing after the cut and the incoming
    // one already before it, equal at the cut.
    let (a, b) = (tone(at(1.975), 440.0), tone(at(1.975), 880.0));
    assert!((a - b).abs() < 0.03 && (a - 0.5 * (0.5f64).sqrt()).abs() < 0.03, "{a:.3} / {b:.3}");
    assert!(tone(at(2.3), 440.0) > 0.08 && tone(at(1.65), 880.0) > 0.08);
    // The same whatever the chunking (playback uses ~21 ms chunks, export larger ones).
    let y = render(&p, 0.0, 4.0, 4800);
    let worst = x.iter().zip(&y).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
    assert!(worst < 1e-4, "chunk sizes differ by {worst}");
    // A seek into the middle of the crossfade lands on the same samples.
    let z = render(&p, 1.75, 2.25, 1024);
    let from = (1.75 * RATE as f64) as usize;
    let worst = z.iter().zip(&x[from..]).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
    assert!(worst < 1e-3, "seek differs by {worst}");
}

#[test]
fn crossfade_without_handles_fades_each_side_to_silence() {
    let dir = temp("audio-edge");
    let p = crossfade_project(&dir.0, false);
    let x = render(&p, 0.0, 4.0, 1024);
    let at = |s: f64| &x[(s * RATE as f64) as usize..((s + 0.05) * RATE as f64) as usize];
    // Before the cut only the outgoing clip (the incoming file hasn't
    // started), fading out; after it only the incoming one, fading in.
    assert!(tone(at(1.7), 880.0) < 0.01 && tone(at(1.7), 440.0) > 0.3);
    assert!(tone(at(2.2), 440.0) < 0.01 && tone(at(2.2), 880.0) > 0.3);
    let gain = |p: f64| (p * std::f64::consts::FRAC_PI_2).sin();
    let (out, inc) = (tone(at(1.75), 440.0), tone(at(2.2), 880.0));
    assert!((out - 0.5 * gain(0.725)).abs() < 0.03, "outgoing {out:.3}");
    assert!((inc - 0.5 * gain(0.725)).abs() < 0.03, "incoming {inc:.3}");
}

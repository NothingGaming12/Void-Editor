//! Speed ramps end to end. A ramp is a run of constant-speed pieces, so the
//! checks are about what happens *between* pieces: the audio keeps the
//! picture's time mapping through every piece (clicks land where the
//! picture shows their source time), pitch is kept or follows the speed,
//! the speed changes don't click, the mix doesn't depend on the chunk size
//! or on prefetching, the export matches the preview through a ramp, and in
//! an exported file each audio click stays with its flash frame.
//! The video/export parts skip themselves without ffmpeg or a GPU.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use void_core::{ClipId, Project, RampParams, RampPreset, Rational, Source, SourceAudio, Speed, Time, ramp_window};
use void_engine::TimelineAudio;

const RATE: u32 = 48_000;
const SOURCE_SECONDS: f64 = 6.0;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(name: &str) -> Dir {
    let dir = Dir(std::env::temp_dir().join(format!("void-ramps-{name}-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    dir
}

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

/// One audio clip of a 6 s WAV whose frame `i` is `f(i)`, with `preset`
/// (default numbers, `target` speed) centred at 3 s.
fn audio_project(dir: &Path, preset: RampPreset, target: f64, keep_pitch: bool, f: impl Fn(usize) -> f32) -> Project {
    let wav = dir.join("src.wav");
    write_wav(&wav, f);
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let src = p.add_source(Source {
        id: 0,
        path: wav,
        name: "src".into(),
        duration: secs(SOURCE_SECONDS),
        video: None,
        audio: vec![SourceAudio { stream: 0, channels: 2, sample_rate: RATE, title: None }],
        fingerprint: None,
    });
    let clip = p.place_source(src, Time::ZERO)[0];
    p.set_keep_pitch(&[clip], keep_pitch);
    add_ramp(&mut p, clip, preset, target, secs(3.0));
    p
}

/// The same source as one plain clip at a constant `speed` (the reference:
/// what Rubber Band does to a click or a tone without any ramp).
fn plain_project(dir: &Path, speed: f64, keep_pitch: bool, f: impl Fn(usize) -> f32) -> Project {
    let wav = dir.join("plain.wav");
    write_wav(&wav, f);
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let src = p.add_source(Source {
        id: 0,
        path: wav,
        name: "plain".into(),
        duration: secs(SOURCE_SECONDS),
        video: None,
        audio: vec![SourceAudio { stream: 0, channels: 2, sample_rate: RATE, title: None }],
        fingerprint: None,
    });
    let clip = p.place_source(src, Time::ZERO)[0];
    p.set_keep_pitch(&[clip], keep_pitch);
    assert!(p.set_speed(&[clip], Speed::from_f64(speed)));
    p
}

/// Clicks heard (rendered from `from`) against where the mapping puts them:
/// (clicks expected, clicks missing, worst distance in s of the ones found).
fn click_error(p: &Project, from: f64) -> (usize, usize, f64) {
    let end = p.duration().as_seconds();
    let out = render(p, from, end, 1024, false);
    let got: Vec<f64> = onsets(&out, 0.15, 0.06).into_iter().map(|t| t + from).collect();
    let want: Vec<f64> = (0..24)
        .map(|k| secs(0.125 + 0.25 * k as f64))
        .filter_map(|s| timeline_of(p, s))
        .map(Time::as_seconds)
        .filter(|t| *t > from + 0.02 && *t < end - 0.05)
        .collect();
    let mut missing = 0;
    let mut worst = 0.0f64;
    for w in &want {
        match got.iter().map(|g| (g - w).abs()).min_by(f64::total_cmp) {
            Some(d) if d < 0.03 => worst = worst.max(d),
            _ => missing += 1,
        }
    }
    (want.len(), missing, worst)
}

fn add_ramp(p: &mut Project, clip: ClipId, preset: RampPreset, target: f64, playhead: Time) {
    let c = p.clip(clip).unwrap().1.clone();
    let (a, lo, hi) = ramp_window(&c, preset, playhead, None, Time::from_frame(1, p.frame_rate));
    let params = RampParams { target: Speed::from_f64(target), ..RampParams::preset(preset) };
    p.add_ramp(clip, params, a, lo, hi).expect("ramp");
}

/// Render `[from, to)` in chunks of `chunk` frames (left channel only).
fn render(project: &Project, from: f64, to: f64, chunk: usize, prefetch: bool) -> Vec<f32> {
    let mut audio = TimelineAudio::new(Arc::new(project.clone()), RATE);
    if prefetch {
        audio.enable_prefetch();
    }
    let mut out = vec![];
    let mut buf = vec![0f32; chunk * 2];
    let mut pos = secs(from);
    while pos < secs(to) {
        if prefetch {
            audio.prefetch(pos);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        audio.render(pos, &mut buf);
        out.extend(buf.iter().step_by(2));
        pos += audio.frames_to_time(chunk);
    }
    out
}

/// Timeline time at which source time `s` plays on the clip's track: the
/// picture's mapping (each piece's own [`void_core::Clip::timeline_time`]).
fn timeline_of(p: &Project, s: Time) -> Option<Time> {
    p.tracks.iter().flat_map(|t| &t.clips).find(|c| c.source_in <= s && s < c.source_end()).map(|c| c.timeline_time(s))
}

/// Clicks: where each burst over `threshold` (at least `gap` s after the
/// last) peaks, within 40 ms. The peak, not the first sample over the
/// threshold: a time-stretched click spreads both ways (its pre-echo grows
/// with the stretch), but stays centred on where it belongs.
fn onsets(mono: &[f32], threshold: f32, gap: f64) -> Vec<f64> {
    let mut out: Vec<f64> = vec![];
    let mut i = 0;
    while i < mono.len() {
        let t = i as f64 / RATE as f64;
        if mono[i].abs() > threshold && out.last().is_none_or(|l| t - l > gap) {
            let end = (i + RATE as usize / 25).min(mono.len());
            let peak = (i..end).max_by(|a, b| mono[*a].abs().total_cmp(&mono[*b].abs())).unwrap();
            out.push(peak as f64 / RATE as f64);
            i = end;
            continue;
        }
        i += 1;
    }
    out
}

/// Clicks (2 ms bursts) every 0.25 s from 0.125 s.
fn click(i: usize) -> f32 {
    let period = RATE as usize / 4;
    let at = RATE as usize / 8;
    if i >= at && (i - at) % period < 96 { 0.9 } else { 0.0 }
}

/// Frequency from the spacing of the first and last rising zero crossings
/// (crossings in between can be doubled by tiny ripples near zero).
fn frequency(mono: &[f32]) -> f64 {
    let rising: Vec<usize> =
        mono.windows(2).enumerate().filter(|(_, w)| w[0] < 0.0 && w[1] >= 0.0).map(|(i, _)| i).collect();
    // Count only crossings at least half a period apart (ripple doubles).
    let mut kept: Vec<usize> = vec![];
    for i in rising {
        if kept.last().is_none_or(|l| i - l > RATE as usize / 2000) {
            kept.push(i);
        }
    }
    (kept.len() - 1) as f64 * RATE as f64 / (kept[kept.len() - 1] - kept[0]) as f64
}

fn sine(hz: f64) -> impl Fn(usize) -> f32 {
    move |i| (0.5 * (2.0 * std::f64::consts::PI * hz * i as f64 / RATE as f64).sin()) as f32
}

#[test]
fn audio_follows_the_pictures_time_mapping_through_every_piece() {
    for (preset, target, keep) in [
        (RampPreset::SlowDip, 0.3, true),
        (RampPreset::SlowDip, 0.3, false),
        (RampPreset::SpeedUp, 3.0, true),
        (RampPreset::HitSlow, 0.2, true),
    ] {
        let dir = temp(&format!("clicks-{preset:?}-{keep}"));
        let p = audio_project(&dir.0, preset, target, keep, click);
        let (n, missing, worst) = click_error(&p, 0.0);
        // Clicks stretched at the ramp's extreme speed spread (or, sped up,
        // thin out) the most; a plain clip at that constant speed is the
        // reference for what Rubber Band does without any ramp.
        let (_, plain_missing, reference) = click_error(&plain_project(&dir.0, target, keep, click), 0.0);
        eprintln!(
            "{preset:?} {target}x keep_pitch={keep}: {n} clicks, {missing} not heard, worst offset {:.1} ms \
             (plain clip at {target}x: {plain_missing} not heard, {:.1} ms)",
            worst * 1e3,
            reference * 1e3
        );
        assert!(missing <= plain_missing, "{preset:?} keep={keep}: {missing} clicks lost");
        assert!(worst < reference.max(0.004) + 0.004, "{preset:?} keep={keep}: a click is {:.1} ms off", worst * 1e3);
    }
}

#[test]
fn pitch_is_kept_or_follows_the_ramp() {
    for (keep, hz) in [(true, 440.0), (false, 132.0)] {
        let dir = temp(&format!("pitch-{keep}"));
        let p = audio_project(&dir.0, RampPreset::SlowDip, 0.3, keep, sine(440.0));
        // The middle of the hold (0.8 s at 0.3x, centred on source 3 s).
        let mid = timeline_of(&p, secs(3.0)).unwrap().as_seconds();
        let out = render(&p, mid - 0.3, mid + 0.3, 1024, false);
        let got = frequency(&out);
        // The same speed without a ramp, for reference.
        let plain = plain_project(&dir.0, 0.3, keep, sine(440.0));
        let len = plain.duration().as_seconds();
        let reference = frequency(&render(&plain, len / 2.0 - 0.3, len / 2.0 + 0.3, 1024, false));
        eprintln!("keep_pitch={keep}: {got:.1} Hz in the hold, plain clip at 0.3x {reference:.1} Hz, expected {hz}");
        assert!((got - reference).abs() < hz * 0.01, "keep_pitch={keep}: {got:.1} Hz vs {reference:.1} Hz");
        assert!((got - hz).abs() < hz * 0.05, "keep_pitch={keep}: {got:.1} Hz, expected {hz}");
    }
}

#[test]
fn speed_changes_do_not_click() {
    // A steady 440 Hz sine through a dip: no sample jumps more than the sine
    // itself can (0.5 x 2 pi x 440 / 48000 = 0.029 per sample) by much.
    for keep in [true, false] {
        let dir = temp(&format!("seams-{keep}"));
        let p = audio_project(&dir.0, RampPreset::SlowDip, 0.3, keep, sine(440.0));
        let end = p.duration().as_seconds();
        let out = render(&p, 0.1, end - 0.1, 1024, false);
        let worst = out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0f32, f32::max);
        let quiet = out.iter().filter(|s| s.abs() < 0.05).count() as f64 / out.len() as f64;
        eprintln!("keep_pitch={keep}: largest step {worst:.3}, near-silent samples {:.1}%", quiet * 100.0);
        assert!(worst < 0.08, "keep_pitch={keep}: a step of {worst:.3}");
        // A sine spends ~6% of its time under 0.05 of 0.5; gaps would add more.
        assert!(quiet < 0.09, "keep_pitch={keep}: dropouts ({:.1}% near silent)", quiet * 100.0);
    }
}

#[test]
fn chunk_size_and_prefetch_do_not_change_the_mix() {
    let dir = temp("chunks");
    let p = audio_project(&dir.0, RampPreset::SlowDip, 0.3, true, sine(330.0));
    let end = p.duration().as_seconds();
    let a = render(&p, 0.0, end, 1024, false);
    let b = render(&p, 0.0, end, 4800, false);
    let c = render(&p, 0.0, end, 1024, true);
    let diff = |x: &[f32], y: &[f32]| x.iter().zip(y).map(|(x, y)| (x - y).abs()).fold(0f32, f32::max);
    let (chunks, prefetch) = (diff(&a, &b), diff(&a, &c));
    eprintln!("max difference: chunk sizes {chunks:.2e}, prefetch {prefetch:.2e}");
    assert!(chunks < 1e-4, "chunk sizes: {chunks}");
    assert!(prefetch < 1e-4, "prefetch: {prefetch}");
    // Starting in the middle of the ramp (a seek: a fresh reader) puts the
    // clicks where they belong too.
    let p = audio_project(&dir.0, RampPreset::SlowDip, 0.3, true, click);
    let mid = timeline_of(&p, secs(2.6)).unwrap().as_seconds();
    let (_, missing, worst) = click_error(&p, mid);
    let (_, _, reference) = click_error(&plain_project(&dir.0, 0.3, true, click), 0.0);
    eprintln!("from {mid:.3} s (a seek into the ramp): {missing} not heard, worst {:.1} ms", worst * 1e3);
    assert!(missing == 0 && worst < reference + 0.004, "after a seek: {missing} lost, {:.1} ms", worst * 1e3);
}

fn ffmpeg(args: &[&str], out: &Path) -> bool {
    Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y"])
        .args(args)
        .arg(out)
        .status()
        .is_ok_and(|s| s.success())
}

fn export(p: &Project, out: &Path, size: [u32; 2], fps: i64) {
    use void_engine::export::{Codec, ExportSettings, Phase, Preset, start_export};
    let settings = ExportSettings {
        path: out.to_path_buf(),
        preset: Preset::matching(size[0], size[1], fps as _),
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

#[test]
fn exported_clicks_stay_with_their_flash_frames() {
    // A source whose picture flashes white on the frame of each audio click
    // (every 0.5 s), ramped at 60 and 120 fps; in the exported file each
    // click must sound within a frame of its flash appearing.
    for fps in [60i64, 120] {
        let dir = temp(&format!("flash-{fps}"));
        let src = dir.0.join("flash.mov");
        let r = format!("{fps}");
        let half = fps / 2;
        let video = format!(
            "nullsrc=s=320x180:r={r}:d=6,geq=lum='if(eq(mod(N,{half}),{q}),235,16)':cb=128:cr=128",
            q = half / 4
        );
        let audio = "aevalsrc='if(between(mod(t-0.125,0.5),0,0.002),0.9,0)':s=48000:d=6";
        let made = ffmpeg(
            &[
                "-f",
                "lavfi",
                "-i",
                &video,
                "-f",
                "lavfi",
                "-i",
                audio,
                "-c:v",
                "libx264",
                "-qp",
                "0",
                "-g",
                "30",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "pcm_s16le",
            ],
            &src,
        );
        if !made {
            eprintln!("SKIPPED: no ffmpeg");
            return;
        }
        let mut p = Project::new(Rational::new(fps, 1), 320, 180);
        let s = p.add_source(void_engine::probe_source(&src).expect("probe"));
        let clip = p.append_source(s)[0];
        // Two ramps: Hit-slow at 1 s on the first half, a dip at 3.5 s on the second.
        let right = p.split(&[clip], secs(2.0));
        let v1 = p.tracks[0].id;
        let second = right.into_iter().find(|&id| p.clip(id).unwrap().0.id == v1).unwrap();
        add_ramp(&mut p, clip, RampPreset::HitSlow, 0.2, secs(1.0));
        let at = p.clip(second).unwrap().1.start + secs(1.5);
        add_ramp(&mut p, second, RampPreset::SlowDip, 0.3, at);
        assert_eq!(p.ramps.len(), 2);
        let out = dir.0.join("out.mp4");
        export(&p, &out, [320, 180], fps);
        // Flash frames: first frame of each run of bright frames.
        let frames = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(&out)
            .args(["-vf", "scale=32:18", "-f", "rawvideo", "-pix_fmt", "gray", "-"])
            .output()
            .unwrap()
            .stdout;
        let lum: Vec<f64> =
            frames.chunks(32 * 18).map(|f| f.iter().map(|b| *b as f64).sum::<f64>() / f.len() as f64).collect();
        let mut flashes = vec![];
        for i in 0..lum.len() {
            if lum[i] > 120.0 && (i == 0 || lum[i - 1] <= 120.0) {
                flashes.push(i as f64 / fps as f64);
            }
        }
        let pcm = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(&out)
            .args(["-ac", "1", "-ar", "48000", "-f", "f32le", "-"])
            .output()
            .unwrap()
            .stdout;
        let mono: Vec<f32> = pcm.chunks(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let clicks = onsets(&mono, 0.25, 0.1);
        assert_eq!(
            flashes.len(),
            clicks.len(),
            "{fps} fps: flashes {flashes:?} clicks {clicks:?} lum {:?}",
            &lum[..lum.len().min(200)]
        );
        assert!(flashes.len() >= 10);
        let frame = 1.0 / fps as f64;
        // Each flash: (first frame time, time it stops showing).
        let mut shown = vec![];
        for (k, f) in flashes.iter().enumerate() {
            let i = (f * fps as f64).round() as usize;
            let n = lum[i..].iter().take_while(|l| **l > 120.0).count();
            shown.push((*f, f + n as f64 * frame, k));
        }
        let mut worst = 0.0f64;
        for ((from, to, k), c) in shown.iter().zip(&clicks) {
            // The click sounds while its flash frame is on screen (its peak
            // is a few ms into a stretched click; AAC adds ~1 ms).
            // The picture shows the source frame that holds each output
            // frame's time, so a flash starting inside an output frame
            // appears at the next one: up to a frame after the click.
            let from = from - frame;
            let outside = if *c < from {
                from - c
            } else if c > to {
                c - to
            } else {
                0.0
            };
            // And it is where the project's mapping (the picture's) puts it.
            let want = timeline_of(&p, secs(0.125 + 0.5 * *k as f64)).unwrap().as_seconds();
            let speed = p.tracks[0].clips.iter().find(|x| x.contains(secs(*c))).map(|x| x.speed.label());
            eprintln!(
                "  flash {from:.4}..{to:.4} click {c:.4} mapped {want:.4} ({:+.1} ms) speed {speed:?}",
                (c - want) * 1e3
            );
            assert!(
                outside < 0.004,
                "{fps} fps: the click at {c:.4} s sounds {:.1} ms outside its flash",
                outside * 1e3
            );
            assert!((c - want).abs() < 0.012, "{fps} fps: click {:.1} ms from where it belongs", (c - want) * 1e3);
            worst = worst.max(outside);
        }
        eprintln!(
            "{fps} fps: {} flashes, {} ramps, every click within its flash frame (worst outside {:.1} ms)",
            flashes.len(),
            p.ramps.len(),
            worst * 1e3
        );
    }
}

#[test]
fn export_matches_the_preview_through_a_ramp() {
    use void_render::{Compositor, FULL_FRAME, Layer, YuvImage, displayed_rgb, headless_device};
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    const CANVAS: [u32; 2] = [640, 360];
    let dir = temp("preview");
    let src = dir.0.join("moving.mp4");
    let made = ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=s=640x360:r=60:d=6",
            "-c:v",
            "libx264",
            "-qp",
            "8",
            "-g",
            "30",
            "-pix_fmt",
            "yuv420p",
        ],
        &src,
    );
    if !made {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    let mut p = Project::new(Rational::new(60, 1), CANVAS[0], CANVAS[1]);
    let s = p.add_source(void_engine::probe_source(&src).expect("probe"));
    let clip = p.append_source(s)[0];
    add_ramp(&mut p, clip, RampPreset::SlowDip, 0.3, secs(3.0));
    let out = dir.0.join("out.mp4");
    export(&p, &out, CANVAS, 60);
    let mut player = match void_engine::Player::new(void_media::HwAccel::Software, || {}) {
        Ok(player) => player,
        Err(e) => {
            eprintln!("SKIPPED: no player ({e:#})");
            return;
        }
    };
    player.set_project(Arc::new(p.clone()));
    let exported = |seconds: f64| {
        Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-ss", &seconds.to_string(), "-i"])
            .arg(&out)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
            .output()
            .unwrap()
            .stdout
    };
    let mean_abs =
        |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len() as f64;
    let mid = timeline_of(&p, secs(3.0)).unwrap().as_seconds();
    let pieces = &p.tracks[0].clips;
    // Before, on the way down, in the hold, on the way up, after.
    let down = pieces.iter().find(|c| c.speed.as_f64() < 0.9 && c.speed.as_f64() > 0.5).unwrap();
    let up = pieces.iter().rev().find(|c| c.speed.as_f64() < 0.9 && c.speed.as_f64() > 0.5).unwrap();
    let times =
        [1.0, down.start.as_seconds() + 0.004, mid, up.start.as_seconds() + 0.004, p.duration().as_seconds() - 0.5];
    for at in times {
        let t = Time::from_frame(secs(at).to_frame(p.frame_rate), p.frame_rate);
        player.seek(t);
        // Wait for the exact frame, not a quiet spell (see `Player::settled`).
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
        comp.compose(&device, &queue, &drawn, &[], FULL_FRAME, CANVAS, CANVAS[0], CANVAS[1], None);
        let want = displayed_rgb(&comp.read_output(&device, &queue).unwrap());
        let got = exported(t.as_seconds());
        assert_eq!(got.len(), want.len());
        let err = mean_abs(&want, &got);
        // The neighbouring source frame, for scale: a one-frame mismatch.
        let clip = pieces.iter().find(|c| c.contains(t)).unwrap();
        eprintln!("at {:.3}s ({}): export vs preview {err:.2}", t.as_seconds(), clip.speed.label());
        assert_eq!(layers.len(), 1);
        assert!(err < 3.0, "export differs from the preview at {:.3}s: {err:.2}", t.as_seconds());
    }
}

/// Write a 6-second stereo 16-bit WAV whose frame `i` has value `f(i)` (−1..1).
fn write_wav(path: &Path, f: impl Fn(usize) -> f32) {
    let frames = (RATE as f64 * SOURCE_SECONDS) as usize;
    let data_len = frames * 4;
    let mut b = Vec::with_capacity(44 + data_len);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&2u16.to_le_bytes()); // stereo
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(data_len as u32).to_le_bytes());
    for i in 0..frames {
        let v = (f(i) * i16::MAX as f32) as i16;
        b.extend_from_slice(&v.to_le_bytes());
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

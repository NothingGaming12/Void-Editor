//! Clip speed through the real audio renderer (`TimelineAudio`, shared by
//! playback and export): resampled speed (pitch follows), time-stretched
//! speed (pitch kept), alignment after seeks, and chunk-size independence.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use void_core::{ClipId, Project, Rational, Source, SourceAudio, Speed, Time};
use void_engine::TimelineAudio;

const RATE: u32 = 48_000;
const SOURCE_SECONDS: f64 = 4.0;

struct Fixture {
    dir: PathBuf,
    project: Project,
    clip: ClipId,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// One audio clip of a 4 s WAV whose frame `i` is `f(i)`, at `speed`.
fn fixture(name: &str, speed: f64, keep_pitch: bool, f: impl Fn(usize) -> f32) -> Fixture {
    let dir = std::env::temp_dir().join(format!("void-speed-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wav = dir.join("src.wav");
    write_wav(&wav, f);
    let mut project = Project::new(Rational::new(60, 1), 1920, 1080);
    let src = project.add_source(Source {
        id: 0,
        path: wav,
        name: "src".into(),
        duration: Time::from_seconds(SOURCE_SECONDS),
        video: None,
        audio: vec![SourceAudio { stream: 0, channels: 2, sample_rate: RATE, title: None }],
        fingerprint: None,
    });
    let clip = project.place_source(src, Time::ZERO)[0];
    assert!(project.set_speed(&[clip], Speed::from_f64(speed)) || speed == 1.0);
    project.set_keep_pitch(&[clip], keep_pitch);
    Fixture { dir, project, clip }
}

/// Render `[from, to)` in chunks of `chunk` frames (left channel only).
fn render(project: &Project, from: f64, to: f64, chunk: usize) -> Vec<f32> {
    let mut audio = TimelineAudio::new(Arc::new(project.clone()), RATE);
    let mut out = vec![];
    let mut buf = vec![0f32; chunk * 2];
    let mut pos = Time::from_seconds(from);
    while pos < Time::from_seconds(to) {
        audio.render(pos, &mut buf);
        out.extend(buf.iter().step_by(2));
        pos += audio.frames_to_time(chunk);
    }
    out
}

/// Positive-going zero crossings per second.
fn frequency(mono: &[f32]) -> f64 {
    let crossings = mono.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
    crossings as f64 / (mono.len() as f64 / RATE as f64)
}

fn sine(hz: f64) -> impl Fn(usize) -> f32 {
    move |i| (0.5 * (2.0 * std::f64::consts::PI * hz * i as f64 / RATE as f64).sin()) as f32
}

#[test]
fn clip_length_follows_speed() {
    let f = fixture("len", 2.0, true, sine(440.0));
    assert_eq!(f.project.clip(f.clip).unwrap().1.duration, Time::from_seconds(2.0));
    let f = fixture("len-slow", 0.5, false, sine(440.0));
    assert_eq!(f.project.clip(f.clip).unwrap().1.duration, Time::from_seconds(8.0));
}

#[test]
fn resampled_speed_reads_the_source_faster() {
    // A slow ramp: the value tells which source time is playing.
    let ramp = |i: usize| i as f32 / (RATE as f64 * SOURCE_SECONDS) as f32 * 0.8;
    let f = fixture("ramp", 2.0, false, ramp);
    let out = render(&f.project, 0.0, 2.5, 1024);
    for t in [0.25, 0.5, 1.0, 1.5, 1.9] {
        let got = out[(t * RATE as f64) as usize];
        let want = ramp((2.0 * t * RATE as f64) as usize);
        assert!((got - want).abs() < 0.005, "timeline {t} s: {got} (source {} s = {want})", 2.0 * t);
    }
    assert!(out[(2.1 * RATE as f64) as usize..].iter().all(|s| *s == 0.0), "silent after the clip");
}

#[test]
fn pitch_is_kept_or_follows_speed() {
    for (speed, keep, hz) in [(2.0, true, 440.0), (2.0, false, 880.0), (0.5, true, 440.0), (0.5, false, 220.0)] {
        let f = fixture(&format!("pitch-{speed}-{keep}"), speed, keep, sine(440.0));
        let len = SOURCE_SECONDS / speed;
        let out = render(&f.project, len * 0.25, len * 0.75, 1024);
        let got = frequency(&out);
        assert!((got - hz).abs() < hz * 0.01, "{speed}× keep_pitch={keep}: {got:.1} Hz, expected {hz}");
        let rms = (out.iter().map(|s| s * s).sum::<f32>() / out.len() as f32).sqrt();
        assert!((rms - 0.354).abs() < 0.05, "{speed}× keep_pitch={keep}: level {rms}");
    }
}

#[test]
fn stretched_audio_stays_aligned_after_seeks() {
    // A click at source 2.0 s plays at timeline 1.0 s at 2× (and 4.0 s at
    // 0.5×), whether rendered from the start or straight after a seek.
    let click = |i: usize| if (2 * RATE as usize..2 * RATE as usize + 96).contains(&i) { 0.9 } else { 0.0 };
    for (speed, at) in [(2.0, 1.0), (0.5, 4.0)] {
        let f = fixture(&format!("click-{speed}"), speed, true, click);
        for from in [0.0, at - 0.3] {
            let out = render(&f.project, from, at + 0.3, 1024);
            let peak = out.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
            let t = from + peak as f64 / RATE as f64;
            assert!((t - at).abs() < 0.012, "{speed}× from {from} s: click at {t:.4} s, expected {at}");
        }
    }
}

#[test]
fn chunk_size_does_not_change_the_mix() {
    // Realtime playback and export render in different chunk sizes.
    for keep in [true, false] {
        let f = fixture(&format!("chunks-{keep}"), 1.5, keep, sine(330.0));
        let a = render(&f.project, 0.0, 2.5, 1024);
        let b = render(&f.project, 0.0, 2.5, 4800);
        let n = a.len().min(b.len());
        let max = a[..n].iter().zip(&b[..n]).map(|(x, y)| (x - y).abs()).fold(0f32, f32::max);
        assert!(max < 1e-4, "keep_pitch={keep}: max difference {max}");
    }
}

#[test]
fn prefetched_stretched_clip_matches_direct_render() {
    // The realtime worker opens upcoming readers on a helper thread; a
    // stretched clip must come out the same as when opened on demand.
    let mut f = fixture("prefetch", 1.5, true, sine(440.0));
    // Start the clip at 1 s so it's an upcoming cut for the prefetcher.
    let ids = f.project.with_links(&[f.clip]);
    assert!(f.project.move_clips(&ids, Time::from_seconds(1.0), 0, 0));
    let project = Arc::new(f.project.clone());
    let run = |prefetch: bool| {
        let mut audio = TimelineAudio::new(project.clone(), RATE);
        if prefetch {
            audio.enable_prefetch();
            audio.prefetch(Time::ZERO);
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        let mut out = vec![];
        let mut buf = vec![0f32; 1024 * 2];
        let mut pos = Time::ZERO;
        while pos < Time::from_seconds(3.0) {
            audio.render(pos, &mut buf);
            out.extend_from_slice(&buf);
            pos += audio.frames_to_time(1024);
        }
        out
    };
    let (direct, prefetched) = (run(false), run(true));
    let max = direct.iter().zip(&prefetched).map(|(x, y)| (x - y).abs()).fold(0f32, f32::max);
    assert!(max < 1e-4, "max difference {max}");
    assert!(direct[RATE as usize * 4..].iter().any(|s| s.abs() > 0.1), "the clip is audible");
}

/// Write a 4-second stereo 16-bit WAV whose frame `i` has value `f(i)` (−1..1).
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

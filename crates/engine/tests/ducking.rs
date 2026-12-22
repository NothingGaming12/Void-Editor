//! Music ducking through the real renderer: playback, any starting point and
//! export give the same sound. The peak cache goes to a folder of its own.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use void_core::{DuckRole, Ducking, Project, Rational, Time, TrackId, TrackKind};
use void_engine::export::{AUDIO_RATE, AudioFormat, ExportSettings, Phase, start_export};
use void_engine::{TimelineAudio, probe_source};

const RATE: usize = AUDIO_RATE as usize;

/// The folder of this run; the first call points the cache into it.
fn dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("void-ducking-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: every test starts here, so nothing reads the environment yet.
        unsafe { std::env::set_var("VOID_CACHE_DIR", dir.join("cache")) };
        dir
    })
}

fn wav(name: &str, seconds: usize, f: impl Fn(f64) -> f32) -> PathBuf {
    let path = dir().join(name);
    let data: Vec<u8> = (0..RATE * seconds)
        .map(|i| (f(i as f64 / RATE as f64) * f32::from(i16::MAX)) as i16)
        .flat_map(|v| [v.to_le_bytes(), v.to_le_bytes()].concat())
        .collect();
    let mut b = b"RIFF".to_vec();
    b.extend((36 + data.len() as u32).to_le_bytes());
    b.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    b.extend((RATE as u32).to_le_bytes());
    b.extend((RATE as u32 * 4).to_le_bytes());
    b.extend(b"\x04\0\x10\0data");
    b.extend((data.len() as u32).to_le_bytes());
    b.extend(data);
    std::fs::write(&path, b).unwrap();
    path
}

/// Removes a test's sounds when it ends.
struct Files(&'static str);

impl Drop for Files {
    fn drop(&mut self) {
        for part in ["voice", "music"] {
            let _ = std::fs::remove_file(dir().join(format!("{}-{part}.wav", self.0)));
        }
    }
}

/// A voice (a tone from 3 to 5 s) and steady music, 9 s each.
fn project(name: &'static str) -> (Project, TrackId, TrackId, Files) {
    let voice =
        |t: f64| if (3.0..5.0).contains(&t) { 0.4 * (t * 300.0 * std::f64::consts::TAU).sin() as f32 } else { 0.0 };
    let mut p = Project::new(Rational::new(60, 1), 1280, 720);
    let mut tracks = vec![];
    for path in [wav(&format!("{name}-voice.wav"), 9, voice), wav(&format!("{name}-music.wav"), 9, |_| 0.2)] {
        let id = p.add_source(probe_source(&path).unwrap());
        let clip = p.place_source(id, Time::ZERO)[0];
        tracks.push(p.clip(clip).unwrap().0.id);
    }
    p.set_ducking(Ducking { amount_db: 20.0, ..Default::default() });
    (p, tracks[0], tracks[1], Files(name))
}

fn sound(audio: &mut TimelineAudio, from: usize, frames: usize, chunk: usize) -> Vec<f32> {
    let mut out = vec![0f32; frames * 2];
    for (i, part) in out.chunks_mut(chunk * 2).enumerate() {
        let at = audio.frames_to_time(from + i * chunk);
        audio.render(at, part);
    }
    out
}

fn offline(p: &Project) -> TimelineAudio {
    TimelineAudio::new(Arc::new(p.clone()), AUDIO_RATE)
}

fn differ(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

#[test]
fn music_goes_down_under_the_voice_only_when_asked() {
    let (mut p, voice, music, _files) = project("asked");
    let plain = sound(&mut offline(&p), 0, RATE * 9, 1024);
    assert!(p.set_duck_role(voice, DuckRole::Voice));
    assert_eq!(sound(&mut offline(&p), 0, RATE * 9, 1024), plain, "one role alone changes nothing");
    assert!(p.set_duck_role(music, DuckRole::Music));
    // The music alone: what is added to the same voice.
    let ducked = sound(&mut offline(&p), 0, RATE * 9, 1024);
    let music_at = |s: f64| {
        let i = (s * RATE as f64) as usize * 2;
        0.2 + ducked[i] - plain[i]
    };
    for (at, want) in [(1.0, 0.2), (2.7, 0.2), (3.0, 0.02), (4.0, 0.02), (5.2, 0.02), (6.5, 0.2), (8.5, 0.2)] {
        assert!((music_at(at) - want).abs() < 0.002, "{at} s: {} not {want}", music_at(at));
    }
    p.set_track_mute(voice, true);
    let quiet = sound(&mut offline(&p), RATE * 4, RATE, 1024);
    assert!(quiet.iter().all(|s| (s - 0.2).abs() < 0.001), "a muted voice lowers nothing");
}

#[test]
fn every_starting_point_and_chunk_size_sounds_the_same() {
    let (mut p, voice, music, _files) = project("same");
    p.set_duck_role(voice, DuckRole::Voice);
    p.set_duck_role(music, DuckRole::Music);
    let all = sound(&mut offline(&p), 0, RATE * 9, 4096);
    for (from, chunk) in [(RATE * 2, 1024), (RATE * 3 + 777, 333), (RATE * 5 + RATE / 3, 1024)] {
        let part = sound(&mut offline(&p), from, RATE, chunk);
        let d = differ(&part, &all[from * 2..(from + RATE) * 2]);
        assert!(d < 1e-3, "from frame {from}: off by {d}");
    }
}

#[test]
fn playback_and_export_match() {
    let (mut p, voice, music, _files) = project("export");
    p.set_duck_role(voice, DuckRole::Voice);
    p.set_duck_role(music, DuckRole::Music);
    let want = sound(&mut offline(&p), 0, RATE * 9, 4096);

    // Playback: the plan comes from the helper thread a moment later.
    let mut live = TimelineAudio::new(Arc::new(Project::default()), AUDIO_RATE);
    live.enable_prefetch();
    live.set_project(Arc::new(p.clone()));
    let t0 = Instant::now();
    loop {
        let got = sound(&mut live, RATE * 4, RATE / 10, 1024);
        if differ(&got, &want[RATE * 8..RATE * 8 + RATE / 10 * 2]) < 1e-3 {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(20), "playback never ducked");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(differ(&sound(&mut live, 0, RATE * 9, 1024), &want) < 1e-3);
    // Turned off again: at once.
    p.set_duck_role(music, DuckRole::None);
    live.set_project(Arc::new(p.clone()));
    assert!(differ(&sound(&mut live, 0, RATE * 9, 1024), &sound(&mut offline(&p), 0, RATE * 9, 1024)) < 1e-3);
    p.set_duck_role(music, DuckRole::Music);

    let path = dir().join("out.wav");
    let settings =
        ExportSettings { path: path.clone(), audio_only: true, audio_format: AudioFormat::Wav, ..Default::default() };
    let job = start_export(Arc::new(p.clone()), settings, || {});
    while !job.finished() {
        std::thread::sleep(Duration::from_millis(20));
    }
    let phase = job.progress.lock().phase.clone();
    if matches!(&phase, Phase::Failed(e) if e.contains("No such file") || e.contains("not found")) {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    assert_eq!(phase, Phase::Done);
    let mut dec = void_media::AudioDecoder::open(&path, None, AUDIO_RATE, 2).unwrap();
    let mut got = vec![];
    while let Some(c) = dec.next_chunk().unwrap() {
        got.extend(c.samples);
    }
    let _ = std::fs::remove_file(&path);
    assert!(got.len().abs_diff(want.len()) <= 4, "{} {}", got.len(), want.len());
    let n = got.len().min(want.len());
    assert!(differ(&got[..n], &want[..n]) < 1e-3, "off by {}", differ(&got[..n], &want[..n]));
    assert_eq!(p.tracks_of(TrackKind::Audio).count(), 2);
}

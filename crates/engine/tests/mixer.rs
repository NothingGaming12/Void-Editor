//! End-to-end mixer test: real decoding (a generated WAV), the real
//! `TimelineAudio` renderer (the same code export will use offline), and the
//! project's mixer settings.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use void_core::{Edge, Project, Rational, Source, SourceAudio, StreamRef, Time, TrackKind};
use void_engine::TimelineAudio;

const RATE: u32 = 48_000;

/// Write a 2-second stereo 16-bit WAV with a constant value `amp` (0..1).
fn write_wav(path: &Path, amp: f32) {
    let frames = RATE as usize * 2;
    let v = (amp * i16::MAX as f32) as i16;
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
    for _ in 0..frames * 2 {
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

struct Fixture {
    dir: PathBuf,
    project: Project,
    a1_clip: u64,
    a2_clip: u64,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Two audio tracks, each with a 2 s clip of a 0.25-amplitude WAV at t=0.
fn fixture(name: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("void-mixer-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wav = dir.join("tone.wav");
    write_wav(&wav, 0.25);
    let mut project = Project::new(Rational::new(60, 1), 1920, 1080);
    let mut ids = vec![];
    for _ in 0..2 {
        let src = project.add_source(Source {
            id: 0,
            path: wav.clone(),
            name: "tone".into(),
            duration: Time::from_seconds(2.0),
            video: None,
            audio: vec![SourceAudio { stream: 0, channels: 2, sample_rate: RATE, title: None }],
            fingerprint: None,
        });
        ids.extend(project.place_source(src, Time::ZERO));
    }
    assert_eq!(project.tracks_of(TrackKind::Audio).count(), 2);
    for &id in &ids {
        assert_eq!(project.clip(id).unwrap().1.stream, StreamRef::Audio(0));
    }
    Fixture { dir, project, a1_clip: ids[0], a2_clip: ids[1] }
}

/// Mean absolute sample over `[t, t + 0.1 s)`.
fn level(project: &Project, t: f64) -> f32 {
    let mut audio = TimelineAudio::new(Arc::new(project.clone()), RATE);
    let mut buf = vec![0f32; (RATE as usize / 10) * 2];
    audio.render(Time::from_seconds(t), &mut buf);
    buf.iter().map(|s| s.abs()).sum::<f32>() / buf.len() as f32
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn tracks_sum_and_clip_gain_applies() {
    let mut f = fixture("sum");
    assert!(close(level(&f.project, 0.5), 0.5), "two 0.25 tracks sum to 0.5: {}", level(&f.project, 0.5));
    f.project.set_clip_gain(&[f.a1_clip], -6.0206); // ×0.5
    assert!(close(level(&f.project, 0.5), 0.375));
}

#[test]
fn track_volume_mute_and_solo() {
    let mut f = fixture("tracks");
    let tracks: Vec<_> = f.project.tracks_of(TrackKind::Audio).map(|t| t.id).collect();
    f.project.set_track_volume(tracks[0], -60.0); // silence
    assert!(close(level(&f.project, 0.5), 0.25));
    f.project.set_track_volume(tracks[0], 0.0);
    f.project.set_track_mute(tracks[1], true);
    assert!(close(level(&f.project, 0.5), 0.25));
    f.project.set_track_mute(tracks[1], false);
    f.project.set_track_solo(tracks[1], true);
    assert!(close(level(&f.project, 0.5), 0.25), "solo leaves only track 2");
    let _ = f.a2_clip;
}

#[test]
fn fades_ramp_in_and_out() {
    let mut f = fixture("fades");
    for id in [f.a1_clip, f.a2_clip] {
        f.project.set_fade(id, Edge::Start, Time::from_seconds(1.0));
        f.project.set_fade(id, Edge::End, Time::from_seconds(0.5));
    }
    let start = level(&f.project, 0.0); // 0..0.1 s into a 1 s fade-in
    let mid = level(&f.project, 1.2);
    let end = level(&f.project, 1.9); // last 0.1 s of a 0.5 s fade-out
    assert!(start < 0.1, "start of fade-in is quiet: {start}");
    assert!(close(mid, 0.5), "full level between fades: {mid}");
    assert!(end < 0.1, "end of fade-out is quiet: {end}");
}

/// Regression: PCM WAV frames have an unspecified channel order, which the
/// resampler used to reject ("Input changed"), so WAV music/SFX played silent.
#[test]
fn pcm_wav_decodes_and_seeks() {
    let f = fixture("wav");
    let wav = f.dir.join("tone.wav");
    let mut d = void_media::AudioDecoder::open(&wav, Some(0), RATE, 2).expect("open");
    let c = d.next_chunk().expect("decode").expect("samples");
    assert!(close(c.samples[0], 0.25), "{}", c.samples[0]);
    d.seek(Time::from_seconds(0.5)).unwrap();
    let c = d.next_chunk().expect("decode after seek").expect("samples");
    assert_eq!(c.time, Time::from_seconds(0.5));
}

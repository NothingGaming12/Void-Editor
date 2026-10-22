//! Audio-only export: the file holds the same mix the live mixer plays, for
//! the chosen range, in each format. The source is generated with the
//! `ffmpeg` CLI; the test is skipped without it (or an encoder).

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use void_core::{Edge, Project, Rational, Time};
use void_engine::export::{AUDIO_RATE, AudioFormat, ExportSettings, Phase, start_export};
use void_engine::{TimelineAudio, probe_source};
use void_media::AudioDecoder;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tone(test: &str) -> Option<(Dir, Project)> {
    let dir = std::env::temp_dir().join(format!("void-audio-export-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    let dir = Dir(dir);
    let wav = dir.0.join("tone.wav");
    let ok = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=f=440:d=4", "-ar", "48000"])
        .arg(&wav)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        return None;
    }
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let id = p.add_source(probe_source(&wav).ok()?);
    let clips = p.place_source(id, Time::ZERO);
    p.set_clip_gain(&clips, -6.0);
    p.set_fade(clips[0], Edge::Start, Time::from_seconds(0.5));
    Some((dir, p))
}

fn export(p: &Project, dir: &Dir, format: AudioFormat, range: Option<(Time, Time)>) -> Option<PathBuf> {
    let path = dir.0.join(format!("out.{}", format.ext()));
    let settings =
        ExportSettings { path: path.clone(), range, audio_only: true, audio_format: format, ..Default::default() };
    let job = start_export(Arc::new(p.clone()), settings, || {});
    while !job.finished() {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let phase = job.progress.lock().phase.clone();
    match phase {
        Phase::Done => Some(path),
        // A missing encoder (libmp3lame, libopus) isn't a failure of ours.
        Phase::Failed(e) if e.contains("Unknown encoder") || e.contains("Encoder not found") => None,
        other => panic!("{format:?} export ended with {other:?}"),
    }
}

fn decode(path: &std::path::Path) -> Vec<f32> {
    let mut d = AudioDecoder::open(path, None, AUDIO_RATE, 2).unwrap();
    let mut out = vec![];
    while let Some(c) = d.next_chunk().unwrap() {
        out.extend(c.samples);
    }
    out
}

#[test]
fn audio_only_matches_the_mixer() {
    let Some((dir, p)) = tone("mixer") else {
        eprintln!("skipped: ffmpeg CLI not available");
        return;
    };
    // A range that starts inside the fade-in, on frame boundaries.
    let (a, b) = (Time::from_seconds(0.25), Time::from_seconds(2.75));
    let frames = ((b - a).as_seconds() * AUDIO_RATE as f64).round() as usize;
    let mut reference = vec![0f32; frames * 2];
    TimelineAudio::new(Arc::new(p.clone()), AUDIO_RATE).render(a, &mut reference);
    assert!(reference.iter().any(|s| s.abs() > 0.02), "the reference isn't silent");

    for format in AudioFormat::ALL {
        let Some(path) = export(&p, &dir, format, Some((a, b))) else {
            eprintln!("skipped {format:?}: encoder not available");
            continue;
        };
        assert!(!dir.0.join(format!("out.partial.{}", format.ext())).exists(), "partial file removed");
        let info = void_media::probe(&path).unwrap();
        assert_eq!(info.video_streams().count(), 0, "{format:?}: no video stream");
        assert!((info.duration.as_seconds() - 2.5).abs() < 0.1, "{format:?} lasts {}", info.duration);
        let got = decode(&path);
        if format.lossless() {
            // 24-bit samples: exact sample count and error below 24-bit resolution.
            assert_eq!(got.len(), reference.len(), "{format:?} sample count");
            let worst = got.iter().zip(&reference).map(|(g, r)| (g - r).abs()).fold(0f32, f32::max);
            assert!(worst < 2e-6, "{format:?}: worst sample error {worst}");
        } else {
            // Lossy codecs add priming/padding (tens of ms) and noise: judge by level.
            assert!((got.len() as i64 - reference.len() as i64).abs() < 2 * AUDIO_RATE as i64 / 10, "{format:?}");
            let rms = |v: &[f32]| (v.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
            let ratio = rms(&got) / rms(&reference);
            assert!((0.9..1.1).contains(&ratio), "{format:?} level ratio {ratio}");
        }
        let _ = std::fs::remove_file(path);
    }
}

#[test]
fn whole_timeline_and_cancel() {
    let Some((dir, p)) = tone("whole") else { return };
    let path = export(&p, &dir, AudioFormat::Wav, None).unwrap();
    // Whole timeline = the clip's 4 s, exact.
    assert_eq!(decode(&path).len(), 4 * AUDIO_RATE as usize * 2);

    // Cancelling leaves no output and no partial file.
    let out = dir.0.join("cancelled.flac");
    let settings =
        ExportSettings { path: out.clone(), audio_only: true, audio_format: AudioFormat::Flac, ..Default::default() };
    let job = start_export(Arc::new(p), settings, || {});
    job.cancel();
    assert!(job.cancel_and_wait(std::time::Duration::from_secs(5)));
    assert!(!out.exists());
    assert!(!void_engine::export::partial_path(&out).exists());
}

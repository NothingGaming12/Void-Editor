//! Sound and picture that start apart in the file stay in sync: a click
//! recorded together with a picture is heard with that picture, however the
//! streams start. Skips itself without the `ffmpeg` CLI.

use std::path::{Path, PathBuf};
use std::process::Command;
use void_core::Time;
use void_media::AudioDecoder;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const RATE: u32 = 48000;

/// When the first loud sample comes, seconds, reading on from `from` (`None`: no seek).
fn click(path: &Path, from: Option<f64>) -> f64 {
    let mut dec = AudioDecoder::open(path, None, RATE, 1).unwrap();
    if let Some(t) = from {
        dec.seek(Time::from_seconds(t)).unwrap();
    }
    // Counted in samples, as the mixer does: it never looks at later chunks' times.
    let mut n = 0;
    while let Some(c) = dec.next_chunk().unwrap() {
        assert!(c.samples.len() <= RATE as usize * 2, "a chunk of {} samples", c.samples.len());
        if let Some(i) = c.samples.iter().position(|s| s.abs() > 0.3) {
            return from.unwrap_or(0.0) + (n + i) as f64 / RATE as f64;
        }
        n += c.samples.len();
    }
    f64::NAN
}

#[test]
fn streams_that_start_apart_stay_in_sync() {
    let dir = Dir(std::env::temp_dir().join(format!("void-stream-offset-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    // 6 s of sound with a tone from 4 s on; the picture is cut to start later or earlier than the sound.
    let sound = "aevalsrc='0.8*sin(2000*t)*gte(t,4)':d=6:s=48000";
    let picture = "testsrc2=s=160x90:r=30:d=6";
    for (name, video_from, audio_from, want) in [
        ("together.mkv", 0.0, 0.0, 4.0),
        ("late_sound.mkv", 0.0, 2.5, 4.0),
        ("late_sound.mp4", 0.0, 2.5, 4.0),
        ("late_picture.mkv", 1.5, 0.0, 2.5),
        ("late_picture.mp4", 1.5, 0.0, 2.5),
    ] {
        let path = dir.0.join(name);
        let filter = format!("[0:v]select='gte(t,{video_from})'[v];[1:a]aselect='gte(t,{audio_from})'[a]");
        let ok = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", picture, "-f", "lavfi", "-i", sound])
            .args(["-filter_complex", &filter, "-map", "[v]", "-map", "[a]", "-fps_mode", "passthrough"])
            .args(["-c:v", "libx264", "-c:a", "aac"])
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            eprintln!("SKIPPED: no ffmpeg");
            return;
        }
        for from in [None, Some(0.0), Some(0.7), Some(want - 0.2)] {
            let got = click(&path, from);
            assert!((got - want).abs() < 0.06, "{name} from {from:?}: the tone starts at {got}, expected {want}");
        }
    }
}

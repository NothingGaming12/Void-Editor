//! The sound library on real audio files (generated with the `ffmpeg` CLI;
//! skipped without it): recursive scan, durations, waveforms, the cached
//! index and the preview decode.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use void_engine::{SoundLibrary, SoundSnapshot, decode_sound_preview};

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ffmpeg(args: &[&str]) -> bool {
    Command::new("ffmpeg").args(["-nostdin", "-v", "error", "-y"]).args(args).status().is_ok_and(|s| s.success())
}

fn library(test: &str) -> Option<Dir> {
    let dir = std::env::temp_dir().join(format!("void-sounds-{test}-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("impacts/deep")).ok()?;
    let d = Dir(dir);
    let p = |name: &str| d.0.join(name).display().to_string();
    // A tone with a silent second half, a short beep, and one in a sub-folder.
    let ok =
        ffmpeg(&["-f", "lavfi", "-i", "aevalsrc=if(lt(t\\,1)\\,0.5*sin(2*PI*440*t)\\,0):d=2:s=48000", &p("half.wav")])
            && ffmpeg(&["-f", "lavfi", "-i", "sine=f=880:d=0.5", "-c:a", "flac", &p("impacts/beep.flac")])
            && ffmpeg(&["-f", "lavfi", "-i", "sine=f=220:d=1", "-c:a", "libvorbis", &p("impacts/deep/low.ogg")]);
    if !ok {
        return None;
    }
    std::fs::write(d.0.join("notes.txt"), "x").ok()?;
    Some(d)
}

fn wait(lib: &SoundLibrary) -> SoundSnapshot {
    let start = Instant::now();
    loop {
        let s = lib.snapshot();
        if s.done {
            return s;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "scan did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn scan_finds_durations_waveforms_and_reuses_its_cache() {
    let Some(dir) = library("scan") else {
        eprintln!("skipped: ffmpeg cannot generate the test files");
        return;
    };
    let lib = SoundLibrary::scan(&dir.0);
    let snap = wait(&lib);
    let rels: Vec<_> = snap.entries.iter().map(|e| e.rel.as_str()).collect();
    assert_eq!(rels, ["half.wav", "impacts/beep.flac", "impacts/deep/low.ogg"]);
    let by = |n: &str| snap.entries.iter().find(|e| e.rel == n).unwrap();
    assert!((by("half.wav").duration_secs - 2.0).abs() < 0.05);
    assert!((by("impacts/beep.flac").duration_secs - 0.5).abs() < 0.05);
    // Loud first half, silent second half.
    let w = &by("half.wav").wave;
    assert!(w[..20].iter().all(|&v| v > 90), "first half is audible: {w:?}");
    assert!(w[28..].iter().all(|&v| v < 5), "second half is silent: {w:?}");
    drop(lib);

    // Second scan: entries come from the cache and match exactly.
    let again = wait(&SoundLibrary::scan(&dir.0));
    assert_eq!(again.entries, snap.entries);
    let cache = void_engine_cache_path(&dir.0);
    assert!(cache.exists(), "index cached at {}", cache.display());
    let _ = std::fs::remove_file(cache);

    // A changed file is analysed again.
    std::fs::write(dir.0.join("half.wav"), b"not audio").unwrap();
    let broken = wait(&SoundLibrary::scan(&dir.0));
    assert!(broken.entries.iter().all(|e| e.rel != "half.wav"), "an undecodable file is skipped");
    assert_eq!(broken.entries.len(), 2);
    let _ = std::fs::remove_file(void_engine_cache_path(&dir.0));
}

fn void_engine_cache_path(folder: &Path) -> PathBuf {
    void_engine::sound_cache_path(folder).unwrap()
}

#[test]
fn preview_decodes_stereo_at_the_device_rate_and_is_capped() {
    let Some(dir) = library("preview") else {
        eprintln!("skipped: ffmpeg cannot generate the test files");
        return;
    };
    let samples = decode_sound_preview(&dir.0.join("impacts/beep.flac"), 44_100).unwrap();
    // 0.5 s of stereo at 44.1 kHz.
    let expected = 22_050 * 2;
    assert!(samples.len().abs_diff(expected) < 4_000, "{} vs {expected}", samples.len());
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(peak > 0.05, "peak {peak}");
    let long = dir.0.join("long.wav");
    if ffmpeg(&["-f", "lavfi", "-i", "sine=f=300:d=45", &long.display().to_string()]) {
        let capped = decode_sound_preview(&long, 48_000).unwrap();
        assert_eq!(capped.len(), 30 * 48_000 * 2, "previews stop at 30 s");
    }
}

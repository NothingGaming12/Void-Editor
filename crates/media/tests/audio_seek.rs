//! Audio seeks are sample-accurate on a real AAC-in-MP4 file (generated with
//! the `ffmpeg` CLI; skipped without it): after `AudioDecoder::seek(t)` the
//! next chunk starts at `t`, and its samples are the samples a decode from the
//! start has there.
//!
//! Readers such as the engine's audio renderer (playback and export) take the
//! samples after a seek as starting at the target. FFmpeg 9.0 dropped the
//! first AAC frame decoded after a seek, so the first chunk began up to one
//! frame (1024 samples, 21.3 ms) after the target and audio played that much
//! early after every seek and cut. FFmpeg 9.1 returns the frame; the decoder
//! now fills such a gap with silence so the contract holds on both.

use std::path::{Path, PathBuf};
use std::process::Command;
use void_core::Time;
use void_media::AudioDecoder;

const RATE: u32 = 48_000;
/// One AAC frame.
const FRAME: usize = 1024;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 10 s of 48 kHz stereo AAC in an MP4 with a video track, like an OBS
/// recording. The audio is gliding tones: never periodic, so any offset shows,
/// and coded exactly (noise would be coded as noise substitution, whose
/// samples differ between any two decodes).
fn sweep_clip() -> Option<(Dir, PathBuf)> {
    let dir = std::env::temp_dir().join(format!("void-audio-seek-{}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    let d = Dir(dir);
    let out = d.0.join("sweep.mp4");
    let audio =
        "aevalsrc=0.2*sin(2*PI*(150+40*t)*t)+0.1*sin(2*PI*(1300-55*t)*t)|0.2*sin(2*PI*(220+30*t)*t):d=10:s=48000";
    let ok = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=duration=10:size=160x120:rate=30"])
        .args(["-f", "lavfi", "-i", audio])
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"])
        .arg(&out)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        eprintln!("skipped: the ffmpeg CLI could not generate the test clip");
    }
    ok.then_some((d, out))
}

/// Mono samples from `dec` until at least `frames` are collected, and the first chunk's time.
fn collect(dec: &mut AudioDecoder, frames: usize) -> (Time, Vec<f32>) {
    let first = dec.next_chunk().expect("decode").expect("a chunk");
    let mut out = first.samples;
    while out.len() < frames {
        match dec.next_chunk().expect("decode") {
            Some(c) => out.extend_from_slice(&c.samples),
            None => break,
        }
    }
    (first.time, out)
}

fn linear(path: &Path) -> Vec<f32> {
    let mut dec = AudioDecoder::open(path, None, RATE, 1).expect("open");
    let (t, s) = collect(&mut dec, usize::MAX);
    assert_eq!(t, Time::ZERO, "a decode from the start starts at 0");
    s
}

/// The offset (in samples, within ±2048) at which `got` best matches
/// `reference` around `at`, and the residual there in dB below the signal.
fn best_offset(reference: &[f32], at: usize, got: &[f32]) -> (i64, f64) {
    let energy = got.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().max(1e-20);
    let mut best = (0i64, f64::MAX);
    for lag in -2048i64..=2048 {
        let i = at as i64 + lag;
        if i < 0 || i as usize + got.len() > reference.len() {
            continue;
        }
        let r = &reference[i as usize..i as usize + got.len()];
        let e: f64 = r.iter().zip(got).map(|(a, b)| (*a as f64 - *b as f64).powi(2)).sum();
        if e < best.1 {
            best = (lag, e);
        }
    }
    (best.0, 10.0 * (best.1 / energy).max(1e-20).log10())
}

#[test]
fn seeks_land_on_the_same_samples_as_a_linear_decode() {
    let Some((_dir, path)) = sweep_clip() else { return };
    let reference = linear(&path);
    assert!(reference.len() >= 9 * RATE as usize, "{}", reference.len());
    // On and between AAC frame boundaries, early and late in the file.
    for target in [0.5, 1.0, 2.3456, 4.0213, 5.0, 7.777] {
        let t = Time::from_seconds(target);
        let mut dec = AudioDecoder::open(&path, None, RATE, 1).expect("open");
        dec.seek(t).expect("seek");
        let (time, got) = collect(&mut dec, 16_384);
        assert_eq!(time, t, "the first chunk after a seek starts at the target");
        // Compare from one frame after the target on: the frame decoded right
        // after a seek lacks its predecessor's overlap (FFmpeg 9.1) or is
        // dropped and replaced by silence (9.0), so its samples may differ.
        let at = (target * RATE as f64).round() as usize + FRAME;
        let (offset, residual_db) = best_offset(&reference, at, &got[FRAME..FRAME + 8192]);
        assert_eq!(offset, 0, "target {target}: the samples after a seek are {offset} samples off");
        assert!(residual_db < -60.0, "target {target}: residual {residual_db:.1} dB");
    }
}

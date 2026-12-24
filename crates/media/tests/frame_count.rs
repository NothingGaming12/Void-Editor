//! `count_video_frames` is exact in every container, with or without an
//! audio track that runs past the video, and still sees a missing frame.
//! Playing a clip through never asks for a seek, not even at its keyframes.
//! Skips itself without the `ffmpeg` CLI (or without an encoder it needs).

use std::path::{Path, PathBuf};
use std::process::Command;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `frames` frames at 60 fps, plus a 4 s AAC/Opus tone when `audio` is set.
fn make(dir: &Path, name: &str, frames: u32, video: &[&str], audio: Option<&[&str]>) -> Option<PathBuf> {
    let out = dir.join(name);
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=60:d=4"]);
    if audio.is_some() {
        cmd.args(["-f", "lavfi", "-i", "sine=frequency=440:duration=4:sample_rate=48000"]);
    }
    cmd.args(["-frames:v", &frames.to_string(), "-pix_fmt", "yuv420p"]).args(video);
    if let Some(a) = audio {
        cmd.args(a);
    }
    let ok = cmd.arg(&out).status().is_ok_and(|s| s.success());
    if !ok {
        eprintln!("SKIPPED {name}: ffmpeg or its encoder is missing");
    }
    ok.then_some(out)
}

#[test]
fn frame_counts_are_exact_in_every_container() {
    let dir = Dir(std::env::temp_dir().join(format!("void-frame-count-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let h264: &[&str] = &["-c:v", "libx264", "-g", "60"];
    let vp9: &[&str] = &["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-b:v", "500k"];
    let aac: &[&str] = &["-c:a", "aac"];
    let opus: &[&str] = &["-c:a", "libopus"];
    type Case<'a> = (&'a str, u32, &'a [&'a str], Option<&'a [&'a str]>);
    let cases: [Case; 7] = [
        ("a.mp4", 240, h264, Some(aac)),
        ("a.mkv", 240, h264, Some(aac)),
        ("v.mkv", 240, h264, None),
        ("a.mov", 240, h264, Some(aac)),
        ("a.webm", 240, vp9, Some(opus)),
        // One frame short: the count must still say so, audio or not.
        ("short.mkv", 239, h264, Some(aac)),
        ("short.webm", 239, vp9, Some(opus)),
    ];
    for (name, frames, video, audio) in cases {
        let Some(path) = make(&dir.0, name, frames, video, audio) else { continue };
        let got = void_media::count_video_frames(&path).unwrap();
        assert_eq!(got, Some(frames as u64), "{name}");
    }
}

/// With B-frames a keyframe's index time (DTS) lies before its picture's: the
/// frame before each keyframe used to look like it needed a seek, which landed
/// a whole GOP back (two 1080p60 layers dropped frames every keyframe).
#[test]
fn playing_through_keyframes_takes_no_seek() {
    use void_core::Time;
    let dir = Dir(std::env::temp_dir().join(format!("void-forward-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let video = &["-c:v", "libx264", "-g", "30", "-bf", "2"];
    let Some(path) = make(&dir.0, "b.mp4", 240, video, None) else { return };
    let mut dec = void_media::VideoDecoder::open(&path, void_media::HwAccel::Software).unwrap();
    let time = |n: i64| Time::from_frame(n, void_core::Rational::new(60, 1));
    let first = dec.seek_exact(time(0)).unwrap().unwrap();
    assert_eq!(first.time, time(0));
    for n in 1..240 {
        assert!(dec.can_decode_forward_to(time(n), Time::from_seconds(2.0)), "frame {n} would seek");
        let f = dec.next_frame().unwrap().unwrap();
        assert!((f.time.as_seconds() - time(n).as_seconds()).abs() < 0.001, "frame {n} is at {:?}", f.time);
    }
    // Behind, or past a keyframe further on, still seeks.
    dec.seek_exact(time(10)).unwrap();
    assert!(!dec.can_decode_forward_to(time(5), Time::from_seconds(2.0)));
    assert!(!dec.can_decode_forward_to(time(80), Time::from_seconds(2.0)));
}

/// Proxies are all keyframes. A scrub step over a few of their frames must
/// jump: decoding every frame it passes made scrubbing fall behind.
#[test]
fn a_step_over_frames_of_an_all_keyframe_file_seeks() {
    use void_core::Time;
    let dir = Dir(std::env::temp_dir().join(format!("void-intra-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let time = |n: i64| Time::from_frame(n, void_core::Rational::new(60, 1));
    let window = Time::from_seconds(2.0);
    // OBS writes MP4 with one tick per frame: a long GOP there looked all-keyframe, and playing it at half its
    // frame rate went back a whole GOP for every picture.
    let tick: &[&str] = &["-video_track_timescale", "60"];
    for (name, gop, extra, jumps) in [
        ("intra.mp4", "1", &[][..], true),
        ("intra.mkv", "1", &[], true),
        ("intra-tick.mp4", "1", tick, true),
        ("gop.mp4", "30", &[], false),
        ("gop.mkv", "30", &[], false),
        ("gop-tick.mp4", "30", tick, false),
    ] {
        let video = [&["-c:v", "libx264", "-g", gop, "-bf", "0"], extra].concat();
        let Some(path) = make(&dir.0, name, 240, &video, None) else { return };
        let mut dec = void_media::VideoDecoder::open(&path, void_media::HwAccel::Software).unwrap();
        for at in [28, 58, 235] {
            dec.seek_exact(time(at)).unwrap().unwrap();
            // Matroska rounds to milliseconds: count from the frame it is on.
            let ahead = |n: i64| dec.position().unwrap() + time(n);
            assert!(dec.can_decode_forward_to(ahead(1), window), "{name}: the frame after {at}");
            assert_eq!(!dec.can_decode_forward_to(ahead(4), window), jumps, "{name}: 4 frames after {at}");
        }
    }
}

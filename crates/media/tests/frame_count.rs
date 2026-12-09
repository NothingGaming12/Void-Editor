//! `count_video_frames` is exact in every container, with or without an
//! audio track that runs past the video, and still sees a missing frame.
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

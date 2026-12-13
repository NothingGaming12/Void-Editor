//! A video export with an AAC soundtrack passes the frame-count check in
//! every container (audit bug 23: Matroska stores no frame count, and the
//! estimate from the container duration counted the AAC padding as one more
//! frame, so MKV exports failed and wrote nothing). Software x264 always,
//! hardware (VAAPI, AMF) H.264 where this machine has it. Skips itself without ffmpeg or a GPU.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use void_core::{Project, Rational};
use void_engine::export::{Codec, Container, ExportSettings, Phase, Preset, hardware_encoder_here, start_export};
use void_engine::probe_source;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 4 s at 60 fps with a tone: 4 s of 48 kHz AAC ends half a 1024-sample
/// frame (10.7 ms) after the video, more than half a video frame.
fn source(dir: &Path) -> Option<PathBuf> {
    let out = dir.join("clip.mp4");
    let ok = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=640x360:r=60:d=4"])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=4:sample_rate=48000"])
        .args(["-c:v", "libx264", "-g", "60", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"])
        .arg(&out)
        .status()
        .is_ok_and(|s| s.success());
    ok.then_some(out)
}

fn counted_frames(path: &Path) -> String {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-count_frames", "-show_entries", "stream=nb_read_frames"])
        .args(["-of", "csv=p=0"])
        .arg(path)
        .output()
        .expect("ffprobe");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn aac_video_exports_pass_the_frame_check_in_every_container() {
    if void_render::headless_device().is_none() {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    }
    let dir = Dir(std::env::temp_dir().join(format!("void-containers-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let Some(clip) = source(&dir.0) else {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    };
    let mut p = Project::new(Rational::new(60, 1), 640, 360);
    let s = p.add_source(probe_source(&clip).expect("probe"));
    p.append_source(s);

    let mut encoders = vec![true];
    if hardware_encoder_here(Codec::H264, 640, 360).is_some() {
        encoders.push(false);
    } else {
        eprintln!("no hardware H.264 encoder here: software only");
    }
    for software in encoders {
        for container in Container::ALL {
            let out = dir.0.join(format!("out-{software}.{}", container.ext()));
            let preset = Preset::matching(640, 360, 60);
            let settings = ExportSettings {
                path: out.clone(),
                preset,
                codec: Codec::H264,
                bitrate_kbps: preset.default_kbps(Codec::H264),
                force_software: software,
                software_fallback: software,
                ..Default::default()
            };
            let job = start_export(Arc::new(p.clone()), settings, || {});
            while !job.finished() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let phase = job.progress.lock().phase.clone();
            assert_eq!(phase, Phase::Done, "{container:?} software={software}");
            assert_eq!(counted_frames(&out), "240", "{container:?} software={software}");
        }
    }
}

fn stream_entry(path: &Path, stream: &str, entry: &str) -> String {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", stream, "-show_entries", entry, "-of", "csv=p=0"])
        .arg(path)
        .output()
        .expect("ffprobe");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A 29.97 fps project exports at exactly 30000/1001 (audit bug 12: it was
/// exported at 30), with the frame count of its own grid and the audio as
/// long as the video.
#[test]
fn an_ntsc_project_exports_at_its_exact_rate() {
    if void_render::headless_device().is_none() {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    }
    let dir = Dir(std::env::temp_dir().join(format!("void-ntsc-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let clip = dir.0.join("clip.mp4");
    let ok = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=640x360:r=30000/1001:d=4"])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=4:sample_rate=48000"])
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"])
        .arg(&clip)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    let rate = Rational::new(30000, 1001);
    let mut p = Project::new(rate, 640, 360);
    let s = p.add_source(probe_source(&clip).expect("probe"));
    p.append_source(s);
    let (start, end) = (void_core::Time::ZERO, void_core::Time::from_seconds(3.0));
    let frames = (end - start).to_frame(rate); // 89 whole frames of 33.37 ms
    let mut encoders = vec![true];
    if hardware_encoder_here(Codec::H264, 640, 360).is_some() {
        encoders.push(false);
    }
    for software in encoders {
        for container in [Container::Mp4, Container::Mkv] {
            let out = dir.0.join(format!("ntsc-{software}.{}", container.ext()));
            let preset = Preset::matching_rate(640, 360, rate);
            let settings = ExportSettings {
                path: out.clone(),
                preset,
                codec: Codec::H264,
                bitrate_kbps: preset.default_kbps(Codec::H264),
                range: Some((start, end)),
                force_software: software,
                software_fallback: software,
                ..Default::default()
            };
            let job = start_export(Arc::new(p.clone()), settings, || {});
            while !job.finished() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let phase = job.progress.lock().phase.clone();
            assert_eq!(phase, Phase::Done, "{container:?} software={software}");
            assert_eq!(stream_entry(&out, "v:0", "stream=r_frame_rate"), "30000/1001", "{container:?}");
            assert_eq!(counted_frames(&out), frames.to_string(), "{container:?} software={software}");
            // A/V sync: the soundtrack is as long as the frames (to an AAC frame).
            let video = frames as f64 * 1001.0 / 30000.0;
            let audio = void_media::probe(&out).unwrap().duration.as_seconds();
            assert!((audio - video).abs() < 0.05, "{container:?}: {audio} s of file for {video} s of frames");
        }
    }
}

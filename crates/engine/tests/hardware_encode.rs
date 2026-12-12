//! Whole exports through the platform's hardware encoder (VAAPI on Linux, AMF
//! on Windows), in every codec it has: the right encoder, size, frame rate
//! and frame count, audio as long as the video, and a picture close to the
//! source. Skips what this machine can't do.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use void_core::{Project, Rational};
use void_engine::export::{
    Codec, ExportSettings, Phase, Preset, RateMode, encoder_label, hardware_encoder_here, partial_path, start_export,
};
use void_engine::probe_source;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ffprobe(path: &Path, args: &[&str]) -> String {
    let out =
        Command::new("ffprobe").args(["-v", "error"]).args(args).args(["-of", "csv=p=0"]).arg(path).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Mean PSNR of `a` against `b` (same size and rate).
fn psnr(a: &Path, b: &Path) -> f64 {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-hide_banner", "-i"])
        .arg(a)
        .arg("-i")
        .arg(b)
        .args(["-lavfi", "[0:v]settb=1/120,setpts=N[x];[1:v]settb=1/120,setpts=N[y];[x][y]psnr", "-f", "null", "-"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    let at = text.rfind("average:").expect("a PSNR") + 8;
    let value: String = text[at..].chars().take_while(|c| !c.is_whitespace()).collect();
    if value == "inf" { f64::INFINITY } else { value.parse().unwrap() }
}

#[test]
fn hardware_exports_are_exact_in_every_codec() {
    if void_render::headless_device().is_none() {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    }
    let dir = Dir(std::env::temp_dir().join(format!("void-hw-encode-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let clip = dir.0.join("clip.mp4");
    let made = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=1280x720:r=120:d=3"])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=3:sample_rate=48000"])
        .args(["-c:v", "libx264", "-qp", "8", "-pix_fmt", "yuv420p", "-colorspace", "bt709", "-color_range", "tv"])
        .args(["-color_primaries", "bt709", "-color_trc", "bt709", "-c:a", "aac", "-shortest"])
        .arg(&clip)
        .status()
        .is_ok_and(|s| s.success());
    if !made {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    let mut p = Project::new(Rational::new(120, 1), 1280, 720);
    let s = p.add_source(probe_source(&clip).expect("probe"));
    p.append_source(s);
    let p = Arc::new(p);
    for codec in Codec::ALL {
        let Some(backend) = hardware_encoder_here(codec, 1280, 720) else {
            eprintln!("SKIPPED: no hardware {} encoder here", codec.label());
            continue;
        };
        for rate_mode in [RateMode::Vbr, RateMode::Cbr] {
            let out = dir.0.join(format!("{}-{rate_mode:?}.mp4", codec.id()));
            let preset = Preset::matching(1280, 720, 120);
            let settings = ExportSettings {
                path: out.clone(),
                preset,
                codec,
                bitrate_kbps: preset.default_kbps(codec),
                rate_mode,
                software_fallback: false,
                ..Default::default()
            };
            let job = start_export(p.clone(), settings, || {});
            while !job.finished() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let what = format!("{} {rate_mode:?}", encoder_label(backend, codec));
            {
                let pr = job.progress.lock();
                assert_eq!(pr.phase, Phase::Done, "{what}");
                assert_eq!(pr.encoder, encoder_label(backend, codec));
            }
            assert!(!partial_path(&out).exists());
            let v = ["-select_streams", "v:0", "-show_entries"];
            assert_eq!(
                ffprobe(&out, &[&v[..], &["stream=codec_name,width,height,r_frame_rate"]].concat()),
                format!("{},1280,720,120/1", codec.id()),
                "{what}"
            );
            assert_eq!(ffprobe(&out, &[&v[..], &["stream=nb_read_frames", "-count_frames"]].concat()), "360", "{what}");
            let audio = ffprobe(&out, &["-select_streams", "a:0", "-show_entries", "stream=duration"]);
            let audio: f64 = audio.parse().unwrap();
            assert!((audio - 3.0).abs() < 0.03, "{what}: {audio} s of audio for 3 s of video");
            let db = psnr(&out, &clip);
            eprintln!("{what}: PSNR {db:.1} dB");
            assert!(db > 32.0, "{what}: PSNR {db}");
        }
    }
}

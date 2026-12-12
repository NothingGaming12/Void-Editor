//! "Fit under a size limit", end to end: a noisy 720p60 clip (hard to
//! compress) exported under a small limit comes out under it, as an MP4 at
//! the frame rate and size the plan chose, with every frame. Software x264
//! always; hardware (VAAPI, AMF) H.264, HEVC and AV1 where this machine has them. Skips
//! itself without ffmpeg or a GPU.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use void_core::{Project, Rational};
use void_engine::export::{Codec, ExportSettings, Phase, Preset, fit_plan, hardware_encoder_here, start_export};
use void_engine::probe_source;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn source(dir: &Path) -> Option<PathBuf> {
    let out = dir.join("noisy.mp4");
    let ok = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=s=1280x720:r=60:d=8,noise=alls=12:allf=t")
        .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=8"])
        .args(["-c:v", "libx264", "-qp", "12", "-g", "60", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"])
        .arg(&out)
        .status()
        .is_ok_and(|s| s.success());
    ok.then_some(out)
}

fn probe(path: &Path, entries: &str) -> String {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", entries, "-of", "csv=p=0"])
        .arg(path)
        .output()
        .expect("ffprobe");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn export(project: &Project, settings: ExportSettings) -> (Phase, Option<String>) {
    let job = start_export(Arc::new(project.clone()), settings, || {});
    while !job.finished() {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let p = job.progress.lock();
    (p.phase.clone(), p.fit.clone())
}

#[test]
fn exports_fit_under_the_limit_on_every_encoder_here() {
    if void_render::headless_device().is_none() {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    }
    let dir = Dir(std::env::temp_dir().join(format!("void-size-fit-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let Some(clip) = source(&dir.0) else {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    };
    let mut p = Project::new(Rational::new(60, 1), 1280, 720);
    let s = p.add_source(probe_source(&clip).expect("probe"));
    p.append_source(s);

    const LIMIT: u64 = 1_500_000;
    let mut cases = vec![(Codec::H264, true)];
    for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
        if hardware_encoder_here(codec, 1280, 720).is_some() {
            cases.push((codec, false));
        } else {
            eprintln!("no hardware {codec:?} encoder here: not tested");
        }
    }
    for (codec, software) in cases {
        let out = dir.0.join(format!("fit-{codec:?}-{software}.mp4"));
        let preset = Preset::matching(1280, 720, 60);
        let settings = ExportSettings {
            path: out.clone(),
            preset,
            codec,
            bitrate_kbps: preset.default_kbps(codec),
            size_limit: Some(LIMIT),
            force_software: software,
            software_fallback: software,
            ..Default::default()
        };
        let plan = fit_plan(&p, &settings).unwrap().unwrap();
        eprintln!("{codec:?} software={software}: {}", plan.summary());
        // A 720p60 clip in 1.5 MB for 8 s: the audio and the frame rate give way.
        assert_eq!((plan.fps, plan.audio_kbps), (30, 96), "{plan:?}");
        let (phase, fit) = export(&p, settings);
        assert_eq!(phase, Phase::Done, "{codec:?} software={software}");
        let fit = fit.expect("the progress says what it chose");
        assert!(fit.contains("To fit 1.5 MB"), "{fit}");
        let size = std::fs::metadata(&out).unwrap().len();
        eprintln!("  -> {size} bytes ({fit})");
        assert!(size <= LIMIT, "{codec:?} software={software}: {size} > {LIMIT}");
        // Not wastefully small either: the budget is used.
        assert!(size as f64 > LIMIT as f64 * 0.4, "{codec:?} software={software}: only {size} bytes");
        assert_eq!(probe(&out, "stream=r_frame_rate"), "30/1");
        assert!(probe(&out, "format=format_name").contains("mp4"));
        // The engine already checked the frame count and a decode; the frames are 30 fps × 8 s.
        assert_eq!(probe(&out, "stream=nb_frames"), "240");
    }
}

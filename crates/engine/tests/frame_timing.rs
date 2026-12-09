//! Sources with unusual frame timing (audit bug 10): a variable frame rate,
//! a raw `.h264` stream whose container rate is wrong and which has no
//! timestamps, and, for contrast, ordinary constant-rate files, which must
//! import exactly as before. Files are generated with the `ffmpeg` CLI; the
//! test skips itself without it.

use std::path::{Path, PathBuf};
use std::process::Command;
use void_core::{Edge, Project, Rational, Time};
use void_engine::{probe_source, probe_source_noted, reverse};

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ffmpeg(dir: &Path, name: &str, args: &[&str]) -> Option<PathBuf> {
    let out = dir.join(name);
    Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y"])
        .args(args)
        .arg(&out)
        .status()
        .is_ok_and(|s| s.success())
        .then_some(out)
}

fn x264() -> [&'static str; 4] {
    ["-c:v", "libx264", "-pix_fmt", "yuv420p"]
}

#[test]
fn frame_timing_is_measured_and_reported() {
    let dir = Dir(std::env::temp_dir().join(format!("void-frame-timing-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let src = "testsrc2=s=320x180:r=30:d=4";
    let Some(raw) = ffmpeg(&dir.0, "raw30.h264", &[&["-f", "lavfi", "-i", src][..], &x264()].concat()) else {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    };

    // Constant rates import exactly as the container reports them, silently.
    for (name, rate, fps) in
        [("cfr.mp4", "60", Rational::new(60, 1)), ("ntsc.mkv", "30000/1001", Rational::new(30000, 1001))]
    {
        let input = format!("testsrc2=s=320x180:r={rate}:d=3");
        let path = ffmpeg(&dir.0, name, &[&["-f", "lavfi", "-i", &input][..], &x264()].concat()).unwrap();
        let (s, note) = probe_source_noted(&path).unwrap();
        assert_eq!(s.video.as_ref().unwrap().frame_rate, fps, "{name}");
        assert_eq!(note, None, "{name}");
    }

    // A raw stream: no timestamps, the container's 25 fps is wrong, and it
    // has no duration (was: 25 fps and a length of zero).
    let (s, note) = probe_source_noted(&raw).unwrap();
    assert_eq!(s.video.as_ref().unwrap().frame_rate, Rational::new(30, 1));
    assert_eq!(s.duration, Time::from_seconds(4.0));
    assert!(note.as_deref().unwrap_or_default().contains("without timestamps"), "{note:?}");
    let mut dec = void_media::VideoDecoder::open(&raw, void_media::HwAccel::Software).unwrap();
    let mut times = vec![];
    while let Some(f) = dec.next_frame().unwrap() {
        times.push(f.time);
    }
    // Frames without timestamps follow one another (was: every one at 0).
    assert_eq!(times.len(), 120);
    let last = times[119].as_seconds();
    assert!((last - 119.0 / 30.0).abs() < 0.001, "last frame at {last}");

    // Variable: 2 s at 30 fps, then 1 s at 60 fps (90 + 60 frames in 3 s).
    let vfr = ffmpeg(
        &dir.0,
        "vfr.mp4",
        &[
            &["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=5"][..],
            &["-vf", "setpts='if(lt(N,60),N/30/TB,(2+(N-60)/60)/TB)',trim=end=3", "-fps_mode", "passthrough"],
            &x264(),
        ]
        .concat(),
    )
    .unwrap();
    let (s, note) = probe_source_noted(&vfr).unwrap();
    assert!(note.as_deref().unwrap_or_default().contains("variable frame rate"), "{note:?}");
    let fps = s.video.as_ref().unwrap().frame_rate;
    assert!((fps.as_f64() - 40.0).abs() < 1.0, "the average rate: {fps}");

    // A reversed clip of it renders with exactly the frames the clip needs
    // on its frame grid (was: the pieces held the file's own frames, so the
    // frame count check failed and the clip never got its render).
    let mut p = Project::new(Rational::new(30, 1), 320, 180);
    let id = p.add_source(probe_source(&vfr).unwrap());
    let clip = p.place_source(id, Time::ZERO)[0];
    let f = |n: i64| Time::from_frame(n, fps);
    p.trim(clip, Edge::Start, f(10), false);
    p.trim(clip, Edge::End, f(100), false);
    assert!(p.set_reverse(&[clip], true));
    let cache = dir.0.join("cache");
    let ready = reverse::render_all_in(&cache, &p, &|| false, &|_| {}).expect("the reverse render");
    assert_eq!(ready.len(), 1);
    let r = &ready[0];
    let frames = void_media::count_video_frames(&r.path).unwrap().unwrap() as i64;
    assert_eq!(frames, r.need.hi.to_frame(fps) - r.need.lo.to_frame(fps));
}

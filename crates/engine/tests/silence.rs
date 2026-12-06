//! Remove silence on real encoded files: a clip with known silent stretches
//! (generated with the `ffmpeg` CLI; skipped without it) is analysed and the
//! cut positions checked, through speed and reverse, then applied.
//! `real_footage_with_a_muted_stretch` uses the owner's footage when present.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use void_core::{ClipId, Project, Rational, Speed, Time};
use void_engine::probe_source;
use void_engine::silence::{self, Analysis, Scope, Settings, SilenceJob, State};

const FPS: Rational = Rational::new(30, 1);

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ffmpeg(args: &[&str]) -> bool {
    Command::new("ffmpeg").args(["-nostdin", "-v", "error", "-y"]).args(args).status().is_ok_and(|s| s.success())
}

/// 12 s of 320x240 video with a 440 Hz tone at -10 dBFS that is silent from
/// 3 to 5 s and from 8 to 9 s.
fn clip_with_gaps(test: &str) -> Option<(Dir, PathBuf)> {
    let dir = std::env::temp_dir().join(format!("void-silence-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    let d = Dir(dir);
    let out = d.0.join("gaps.mp4");
    let ok = ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc=duration=12:size=320x240:rate=30",
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=0.3*sin(2*PI*440*t)*not(between(t\\,3\\,5))*not(between(t\\,8\\,9)):d=12:s=48000",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-b:a",
        "128k",
        &out.display().to_string(),
    ]);
    ok.then_some((d, out))
}

fn t(s: f64) -> Time {
    Time::from_seconds(s)
}

fn project_of(path: &Path) -> (Project, Vec<ClipId>) {
    let mut p = Project::new(FPS, 320, 240);
    let source = p.add_source(probe_source(path).expect("probe"));
    let ids = p.place_source_at(source, Time::ZERO, 0);
    (p, ids)
}

fn audio_scope(p: &Project, range: Option<(Time, Time)>) -> Scope {
    let clips: BTreeSet<ClipId> = p
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| matches!(c.stream, void_core::StreamRef::Audio(_)))
        .map(|c| c.id)
        .collect();
    Scope { clips, range }
}

fn analyse(p: &Project, scope: &Scope) -> Analysis {
    let job = SilenceJob::start(silence::pieces(p, scope).expect("pieces"));
    let start = Instant::now();
    while !job.finished() {
        assert!(start.elapsed() < Duration::from_secs(60), "analysis did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(job.state(), State::Done);
    assert_eq!(job.fraction(), 1.0);
    job.take_result().expect("result")
}

fn near(a: Time, b: f64) -> bool {
    (a.as_seconds() - b).abs() < 0.08
}

#[test]
fn cuts_land_on_the_silent_stretches() {
    let Some((_dir, path)) = clip_with_gaps("plain") else { return };
    let (p, _) = project_of(&path);
    let a = analyse(&p, &audio_scope(&p, None));
    // Default settings: -40 dB, 0.4 s minimum, 0.1 s kept on each side.
    let cuts = a.cuts(&Settings::default(), FPS);
    assert_eq!(cuts.len(), 2, "{cuts:?}");
    assert!(near(cuts[0].0, 3.1) && near(cuts[0].1, 4.9), "{cuts:?}");
    assert!(near(cuts[1].0, 8.1) && near(cuts[1].1, 8.9), "{cuts:?}");
    for (s, e) in &cuts {
        assert_eq!(Time::from_frame(s.to_frame(FPS), FPS), *s, "start on a frame");
        assert_eq!(Time::from_frame(e.to_frame(FPS), FPS), *e, "end on a frame");
    }

    // The settings change the cuts without decoding again.
    let long = a.cuts(&Settings { min_seconds: 1.5, ..Settings::default() }, FPS);
    assert_eq!(long.len(), 1, "only the 2 s gap passes a 1.5 s minimum: {long:?}");
    let bare = a.cuts(&Settings { padding_seconds: 0.0, ..Settings::default() }, FPS);
    assert!(near(bare[0].0, 3.0) && near(bare[0].1, 5.0), "{bare:?}");
    let strict = a.cuts(&Settings { threshold_db: -80.0, ..Settings::default() }, FPS);
    assert!(strict.len() <= 2);
    // An in/out range limits the analysis to inside it (and treats its edge as an edge).
    let part = analyse(&p, &audio_scope(&p, Some((t(6.0), t(12.0)))));
    let cuts = part.cuts(&Settings::default(), FPS);
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert!(near(cuts[0].0, 8.1) && near(cuts[0].1, 8.9), "{cuts:?}");
}

#[test]
fn applying_the_cuts_removes_them_everywhere_in_one_step() {
    let Some((_dir, path)) = clip_with_gaps("apply") else { return };
    let (mut p, _) = project_of(&path);
    let before = p.duration();
    let a = analyse(&p, &audio_scope(&p, None));
    let cuts = a.cuts(&Settings::default(), FPS);
    // The 3-5 s and 8-9 s gaps less 0.1 s of padding at each side.
    assert_eq!(cuts.len(), 2, "{cuts:?}");
    assert!(near(cuts[0].0, 3.1) && near(cuts[0].1, 4.9), "{cuts:?}");
    assert!(near(cuts[1].0, 8.1) && near(cuts[1].1, 8.9), "{cuts:?}");
    let removed = silence::total(&cuts);
    assert!(near(removed, 1.8 + 0.8), "{removed:?}");
    assert_eq!(p.ripple_cut(&cuts), removed);
    assert_eq!(p.duration(), before - removed);
    // Video and audio stay in step: same cuts, no gaps.
    let v: Vec<_> =
        p.tracks.iter().map(|t| t.clips.iter().map(|c| (c.start, c.duration)).collect::<Vec<_>>()).collect();
    assert!(v.windows(2).all(|w| w[0] == w[1]), "{v:?}");
    for clips in &v {
        assert_eq!(clips.len(), 3);
        for w in clips.windows(2) {
            assert_eq!(w[0].0 + w[0].1, w[1].0, "gap");
        }
    }
    // What is left: no silence longer than the two paddings that meet.
    let again = analyse(&p, &audio_scope(&p, None));
    let rest = again.cuts(&Settings { min_seconds: 0.25, padding_seconds: 0.0, ..Settings::default() }, FPS);
    assert!(rest.is_empty(), "silence left over: {rest:?}");
}

#[test]
fn cuts_follow_speed_and_direction() {
    let Some((_dir, path)) = clip_with_gaps("speed") else { return };
    // Double speed: the source gaps pass in half the time.
    let (mut p, ids) = project_of(&path);
    assert!(p.set_speed(&ids, Speed::from_f64(2.0)));
    let cuts = analyse(&p, &audio_scope(&p, None)).cuts(&Settings::default(), FPS);
    assert_eq!(cuts.len(), 2, "{cuts:?}");
    assert!(near(cuts[0].0, 1.55) && near(cuts[0].1, 2.45), "{cuts:?}");
    assert!(near(cuts[1].0, 4.05) && near(cuts[1].1, 4.45), "{cuts:?}");

    // Reversed: mirrored within the clip's length (its audio is as long as the file).
    let (mut p, ids) = project_of(&path);
    assert!(p.set_reverse(&ids, true));
    let len = p.duration().as_seconds();
    let cuts = analyse(&p, &audio_scope(&p, None)).cuts(&Settings::default(), FPS);
    assert_eq!(cuts.len(), 2, "{cuts:?}");
    assert!(near(cuts[0].0, len - 8.9) && near(cuts[0].1, len - 8.1), "{cuts:?} len {len}");
    assert!(near(cuts[1].0, len - 4.9) && near(cuts[1].1, len - 3.1), "{cuts:?} len {len}");

    // Trimmed and moved: the clip plays source 2..10 starting at 20 s.
    let (mut p, ids) = project_of(&path);
    p.trim(ids[0], void_core::Edge::Start, t(2.0), false);
    p.trim(ids[0], void_core::Edge::End, t(10.0), false);
    assert!(p.move_clips(&p.with_links(&ids), t(18.0), 0, 0));
    let cuts = analyse(&p, &audio_scope(&p, None)).cuts(&Settings::default(), FPS);
    assert_eq!(cuts.len(), 2, "{cuts:?}");
    assert!(near(cuts[0].0, 21.1) && near(cuts[0].1, 22.9), "{cuts:?}");
    assert!(near(cuts[1].0, 26.1) && near(cuts[1].1, 26.9), "{cuts:?}");
}

#[test]
fn cancel_stops_the_analysis() {
    let Some((_dir, path)) = clip_with_gaps("cancel") else { return };
    let (p, _) = project_of(&path);
    let job = SilenceJob::start(silence::pieces(&p, &audio_scope(&p, None)).unwrap());
    job.cancel();
    let start = Instant::now();
    while !job.finished() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(2));
    }
    // Either it was cancelled in time or it had already finished; never failed.
    assert!(matches!(job.state(), State::Cancelled | State::Done), "{:?}", job.state());
}

/// The owner's recording with one stretch of its audio muted by ffmpeg: that
/// stretch must be inside a cut. Skipped when the footage isn't there.
#[test]
fn real_footage_with_a_muted_stretch() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testclips/testclip audio check.mp4");
    if !src.exists() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("void-silence-real-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let _guard = Dir(dir.clone());
    let out = dir.join("muted.mp4");
    let ok = ffmpeg(&[
        "-ss",
        "10",
        "-t",
        "30",
        "-i",
        &src.display().to_string(),
        "-map",
        "0:v:0",
        "-map",
        "0:a:0",
        "-c:v",
        "copy",
        "-af",
        "volume=enable='between(t,12,17)':volume=0",
        "-c:a",
        "aac",
        &out.display().to_string(),
    ]);
    if !ok {
        return;
    }
    let (p, _) = project_of(&out);
    let cuts = analyse(&p, &audio_scope(&p, None)).cuts(&Settings::default(), FPS);
    // 12..17 is digital silence; with 0.1 s kept each side (unless the audio
    // around it is quiet too, which only widens the cut) it covers 12.1..16.9.
    assert!(
        cuts.iter().any(|(s, e)| s.as_seconds() <= 12.1 + 0.08 && e.as_seconds() >= 16.9 - 0.08),
        "muted stretch not cut: {cuts:?}"
    );
}

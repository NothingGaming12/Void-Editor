//! Malformed and extreme `.void` files: each must load cleanly (repaired, with
//! a note) or fail with an error, and never panic. Regression tests for the
//! file-load bugs of `docs/audit-bugs.md` (1, 2, 6, 8, 11, 13) live here too.

use std::collections::HashSet;
use void_core::file::{self, FileError};
use void_core::{Project, ProjectFile, Rational, Time};

const V19: &str = include_str!("fixtures/v19.void");

/// The v19 fixture with the first occurrence of `from` replaced by `to`.
fn with(from: &str, to: &str) -> String {
    assert!(V19.contains(from), "fixture has no `{from}`");
    V19.replacen(from, to, 1)
}

/// Like [`with`] for several edits.
fn with_all(edits: &[(&str, &str)]) -> String {
    edits.iter().fold(V19.to_string(), |s, (from, to)| {
        assert!(s.contains(from), "fixture has no `{from}`");
        s.replacen(from, to, 1)
    })
}

fn load(text: &str) -> (ProjectFile, Vec<String>) {
    file::from_str_notes(text).unwrap_or_else(|e| panic!("should load: {e}"))
}

/// Everything a freshly opened project gets asked, in debug mode (overflow
/// checks on). None of it may panic.
fn exercise(p: &Project) {
    let _ = p.duration();
    let fps = p.frame_rate;
    for t in [Time::ZERO, Time(1), Time::from_seconds(10.0), Time::MAX, Time(i64::MAX), Time(i64::MIN)] {
        let _ = p.top_video_at(t);
        let _ = t.to_frame(fps);
        let _ = Time::from_frame(t.to_frame(fps), fps);
        let _ = p.zoom_view_at(t);
        let _ = p.shake_view_at(t, 16.0 / 9.0);
        let _ = p.blurs_at(t).count();
    }
    for s in &p.sources {
        let _ = s.held(Time(i64::MAX));
        let _ = s.held(Time(i64::MIN));
    }
    for c in p.tracks.iter().flat_map(|t| &t.clips) {
        let _ = c.end();
        let _ = c.source_time(c.start);
        let _ = c.source_time(c.end());
    }
    let mut q = p.clone();
    let at = Time::from_seconds(5.0);
    let _ = q.split_all_at(at);
    let _ = q.split_all_at(Time::MAX);
    let _ = q.split_all_at(Time::ZERO);
    // A load of what we would save again is stable.
    let text = file::to_string(&ProjectFile::new(p.clone()));
    let (again, notes) = file::from_str_notes(&text).expect("saved file reloads");
    assert!(notes.is_empty(), "a repaired project needs no further repair: {notes:?}");
    assert_eq!(&again.project, p);
}

/// Every id of the project that the selection and edit ops treat as unique.
fn all_ids(p: &Project) -> Vec<u64> {
    let mut ids: Vec<u64> = p.sources.iter().map(|s| s.id as u64).collect();
    ids.extend(p.tracks.iter().map(|t| t.id as u64));
    for c in p.tracks.iter().flat_map(|t| &t.clips) {
        ids.push(c.id);
        ids.extend(c.transition_in.map(|t| t.id));
    }
    ids.extend(p.zooms.iter().map(|b| b.id));
    ids.extend(p.blurs.iter().map(|b| b.id));
    ids.extend(p.shakes.iter().map(|b| b.id));
    ids.extend(p.markers.iter().map(|b| b.id));
    ids.extend(p.ramps.iter().map(|b| b.id));
    ids.extend(p.luts.iter().map(|b| b.id));
    ids
}

fn assert_unique(p: &Project) {
    let ids = all_ids(p);
    let set: HashSet<_> = ids.iter().collect();
    assert_eq!(set.len(), ids.len(), "duplicate ids: {ids:?}");
    assert!(!ids.contains(&0), "id 0 is reserved");
}

#[test]
fn the_fixture_is_healthy() {
    let (f, notes) = load(V19);
    assert!(notes.is_empty(), "{notes:?}");
    assert_unique(&f.project);
    exercise(&f.project);
}

// ---- bug 1: frame rate -------------------------------------------------

#[test]
fn project_frame_rate_zero_negative_or_absurd_falls_back_to_60() {
    for bad in [
        "num: 0,\n      den: 1,",
        "num: 60,\n      den: 0,",
        "num: -60,\n      den: 1,",
        "num: 0,\n      den: 0,",
        "num: 9000000000,\n      den: 1,",
        "num: 1,\n      den: 100,",
    ] {
        let (f, notes) = load(&with("num: 60,\n      den: 1,", bad));
        assert_eq!(f.project.frame_rate, Rational::new(60, 1), "{bad}");
        assert!(notes.iter().any(|n| n.contains("frame rate")), "{bad}: {notes:?}");
        exercise(&f.project);
    }
}

#[test]
fn source_frame_rate_zero_takes_the_project_rate() {
    let bad = "frame_rate: (\n            num: 0,\n            den: 0,\n          )";
    let (f, notes) = load(&with("frame_rate: (\n            num: 60,\n            den: 1,\n          )", bad));
    let v = f.project.sources[0].video.as_ref().unwrap();
    assert_eq!(v.frame_rate, f.project.frame_rate);
    assert!(notes.iter().any(|n| n.contains("frame rate")), "{notes:?}");
    exercise(&f.project);
}

#[test]
fn other_project_rates_are_kept() {
    let (f, notes) = load(&with("num: 60,\n      den: 1,", "num: 30000,\n      den: 1001,"));
    assert_eq!(f.project.frame_rate, Rational::new(30000, 1001));
    assert!(notes.is_empty());
}

// ---- bug 2: size -------------------------------------------------------

#[test]
fn project_size_is_validated_on_load() {
    for (w, h, expect) in [
        // (width, height, expected)
        (0u32, 1080u32, (1920u32, 1080u32)),
        (1920, 0, (1920, 1080)),
        (0, 0, (1920, 1080)),
        (1, 1, (16, 16)),
        (1921, 1081, (1920, 1080)),
        (4_000_000_000, 4_000_000_000, (8192, 8192)),
        (u32::MAX, 720, (8192, 720)),
    ] {
        let text = with_all(&[
            ("width: 1920,", &format!("width: {w},")),
            ("height: 1080,\n    sources", &format!("height: {h},\n    sources")),
        ]);
        let (f, notes) = load(&text);
        assert_eq!((f.project.width, f.project.height), expect, "{w}x{h}");
        assert!(notes.iter().any(|n| n.contains("size")), "{w}x{h}: {notes:?}");
        exercise(&f.project);
    }
}

#[test]
fn new_projects_are_validated_too() {
    let p = Project::new(Rational::new(0, 1), 0, u32::MAX);
    assert_eq!(p.frame_rate, Rational::new(60, 1));
    assert_eq!((p.width, p.height), (1920, 8192));
    let p = Project::new(Rational::new(24, 1), 1081, 1921);
    assert_eq!((p.width, p.height), (1080, 1920));
}

#[test]
fn source_picture_size_zero_or_huge_is_repaired() {
    let text = with_all(&[(
        "video: Some((\n          width: 1920,\n          height: 1080,",
        "video: Some((\n          width: 0,\n          height: 4000000000,",
    )]);
    let (f, notes) = load(&text);
    let v = f.project.sources[0].video.as_ref().unwrap();
    assert_eq!((v.width, v.height), (f.project.width, f.project.height));
    assert!(!notes.is_empty());
    exercise(&f.project);
}

// ---- bug 6: duplicate ids ----------------------------------------------

#[test]
fn a_clip_sharing_the_sources_id_is_renumbered_and_the_source_keeps_its_clips() {
    // clip `id: 5` -> 3, the id of the source.
    let (f, notes) = load(&with("id: 5,\n            source: 3,", "id: 3,\n            source: 3,"));
    assert_unique(&f.project);
    assert!(notes.iter().any(|n| n.contains("id")), "{notes:?}");
    assert_eq!(f.project.sources[0].id, 3, "the first holder keeps the id");
    let clip = &f.project.tracks[0].clips[0];
    assert_ne!(clip.id, 3);
    assert_eq!(clip.source, 3, "the reference still points at the source");
    assert!(f.project.clip(clip.id).is_some());
    // The counter is past every id, so new items can't collide.
    let mut p = f.project.clone();
    let new_track = p.add_track(void_core::TrackKind::Video) as u64;
    assert!(!all_ids(&f.project).contains(&new_track));
    exercise(&f.project);
}

#[test]
fn duplicate_tracks_and_clips_are_renumbered() {
    // Both tracks id 1; the audio clips copy the video clip's id.
    let text = V19.replace("id: 2,\n        kind: Audio", "id: 1,\n        kind: Audio");
    let (f, _) = load(&text);
    assert_unique(&f.project);
    let ids: Vec<_> = f.project.tracks.iter().map(|t| t.id).collect();
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
    exercise(&f.project);
}

#[test]
fn every_clip_with_the_same_id_gets_its_own() {
    let text = V19.replace("id: 4,\n            source: 3,", "id: 5,\n            source: 3,");
    let (f, _) = load(&text);
    assert_unique(&f.project);
    let n: usize = f.project.tracks.iter().map(|t| t.clips.len()).sum();
    assert!(n >= 2);
    for t in &f.project.tracks {
        for c in &t.clips {
            assert_eq!(f.project.clip(c.id).unwrap().1.start, c.start, "lookup finds its own clip");
            assert_eq!(f.project.clip(c.id).unwrap().1.stream, c.stream);
        }
    }
}

#[test]
fn id_zero_and_huge_ids_are_renumbered() {
    for bad in ["0", "18446744073709551615", "4294967296"] {
        let (f, _) = load(&with("id: 5,\n            source: 3,", &format!("id: {bad},\n            source: 3,")));
        assert_unique(&f.project);
        exercise(&f.project);
    }
}

// ---- bug 8: time overflow ----------------------------------------------

#[test]
fn huge_times_are_clamped_and_never_overflow() {
    for t in ["9223372036854775000", "9223372036854775807", "-9223372036854775807"] {
        let text = with_all(&[
            ("start: 0,", &format!("start: {t},")),
            ("source_in: 7056000000,", &format!("source_in: {t},")),
            ("duration: 42336000000,", &format!("duration: {t},")),
        ]);
        match file::from_str_notes(&text) {
            Ok((f, _)) => {
                for c in f.project.tracks.iter().flat_map(|t| &t.clips) {
                    assert!(c.start.0.abs() <= Time::MAX.0 && c.duration > Time::ZERO);
                }
                exercise(&f.project);
            }
            Err(e) => panic!("{t}: {e}"),
        }
    }
}

#[test]
fn clips_without_a_positive_length_are_dropped() {
    for d in ["0", "-42336000000"] {
        let (f, notes) = load(&with("duration: 42336000000,", &format!("duration: {d},")));
        assert!(notes.iter().any(|n| n.contains("no length")), "{notes:?}");
        assert!(f.project.tracks.iter().flat_map(|t| &t.clips).all(|c| c.duration > Time::ZERO));
        exercise(&f.project);
    }
}

#[test]
fn time_arithmetic_saturates() {
    assert_eq!(Time(i64::MAX) + Time(i64::MAX), Time(i64::MAX));
    assert_eq!(Time(i64::MIN) - Time(i64::MAX), Time(i64::MIN));
    assert_eq!(-Time(i64::MIN), Time(i64::MAX));
}

// ---- bug 13: NaN and infinity ------------------------------------------

#[test]
fn nan_and_infinity_in_floats_are_neutralised() {
    for bad in ["NaN", "inf", "-inf"] {
        let text = with_all(&[
            ("gain_db: 0.0,", &format!("gain_db: {bad},")),
            ("amount: 0.6,", &format!("amount: {bad},")),
            ("threshold: 0.55,", &format!("threshold: {bad},")),
            ("volume_db: 0.0,", &format!("volume_db: {bad},")),
        ]);
        let (f, _) = load(&text);
        for t in &f.project.tracks {
            assert!(t.volume_db.is_finite());
            for c in &t.clips {
                assert!(c.gain_db.is_finite());
                assert!(c.transform.x.is_finite() && c.transform.scale.is_finite() && c.transform.opacity.is_finite());
                if let Some(v) = c.vignette {
                    assert!(v.amount.is_finite() && v.softness.is_finite());
                }
                if let Some(g) = c.glow {
                    assert!(g.threshold.is_finite() && g.amount.is_finite());
                }
            }
        }
        exercise(&f.project);
    }
}

#[test]
fn transform_clamp_rejects_nan() {
    let t =
        void_core::Transform { x: f32::NAN, y: f32::INFINITY, scale: f32::NAN, opacity: f32::NEG_INFINITY }.clamped();
    assert_eq!(t.x, 0.0);
    assert_eq!(t.y, 0.0, "infinity is not a position either");
    assert_eq!(t.scale, 1.0);
    assert_eq!(t.opacity, 1.0, "a non-finite opacity is opaque, like the default");
    assert!(t.x.is_finite() && t.y.is_finite() && t.scale.is_finite() && t.opacity.is_finite());
}

#[test]
fn view_and_export_prefs_floats_are_sanitised() {
    let text = with_all(&[
        (
            "playhead: 0,\n    px_per_sec: 20.0,\n    scroll: 0.0,\n    scroll_y: 0.0,",
            "playhead: -5,\n    px_per_sec: NaN,\n    scroll: inf,\n    scroll_y: NaN,",
        ),
        (
            "export: None,",
            "export: Some((crop_offset: NaN, dual_offset: inf, bitrate_mbps: Some(NaN), size_limit_mb: -inf)),",
        ),
    ]);
    let (f, _) = load(&text);
    let v = f.view;
    assert!(v.px_per_sec.is_finite() && v.scroll.is_finite() && v.scroll_y.is_finite() && v.playhead >= Time::ZERO);
    let e = f.export.unwrap();
    assert!(e.crop_offset.is_finite() && e.dual_offset.is_finite() && e.size_limit_mb.is_finite());
    assert_eq!(e.bitrate_mbps, None);
}

// ---- never panic -------------------------------------------------------

fn must_not_panic(text: &str) -> Result<(ProjectFile, Vec<String>), FileError> {
    let r = file::from_str_notes(text);
    if let Ok((f, _)) = &r {
        exercise(&f.project);
    }
    r
}

#[test]
fn malformed_files_fail_with_an_error() {
    let truncated_half = &V19[..V19.len() / 2];
    let truncated_header = &V19[..V19.find("project").unwrap() + 4];
    for (name, text) in [
        ("empty", ""),
        ("whitespace", "  \n\t "),
        ("garbage", "this is not a project"),
        ("only a comment", "// nothing"),
        ("truncated in half", truncated_half),
        ("truncated at the header", truncated_header),
        ("version only", "(version: 20)"),
        ("version 20 without project", "(version: 20, media: [])"),
        ("wrong type", "(version: 20, project: 5)"),
        ("negative version", "(version: -1)"),
        ("version 0", "(version: 0)"),
        ("version huge", "(version: 4294967295)"),
        ("version overflow", "(version: 99999999999999999999)"),
        ("unclosed", "((((((("),
        ("brackets", "))))))))"),
        ("null bytes", "\0\0\0\0"),
        ("project is a list", "(version: 20, project: [1,2,3])"),
    ] {
        match must_not_panic(text) {
            Err(e) => assert!(!e.to_string().is_empty(), "{name}"),
            Ok(_) => panic!("{name} should not load"),
        }
    }
}

#[test]
fn newer_and_unknown_versions_are_refused_by_name() {
    assert!(matches!(file::from_str(&with("version: 19", "version: 9999")), Err(FileError::Newer(9999))));
    assert!(matches!(file::from_str("(version: 0)"), Err(FileError::Unknown(0))));
}

#[test]
fn deeply_nested_input_is_an_error_not_a_stack_overflow() {
    let deep = format!("(version: 20, project: {}{})", "(".repeat(100_000), ")".repeat(100_000));
    assert!(must_not_panic(&deep).is_err());
    let deep_list = format!("(version: 20, project: {}{})", "[".repeat(100_000), "]".repeat(100_000));
    assert!(must_not_panic(&deep_list).is_err());
}

#[test]
fn missing_fields_are_errors() {
    for (from, to) in [
        ("    width: 1920,\n", ""),
        ("    frame_rate: (\n      num: 60,\n      den: 1,\n    ),\n", ""),
        ("            duration: 42336000000,\n", ""),
        ("        volume_db: 0.0,\n", ""),
    ] {
        let text = with(from, to);
        assert!(must_not_panic(&text).is_err(), "removed `{}`", from.trim());
    }
}

#[test]
fn wrong_types_are_errors() {
    for (from, to) in [
        ("width: 1920,", "width: -5,"),
        ("width: 1920,", "width: \"wide\","),
        ("start: 0,", "start: 1.5,"),
        ("num: 60,", "num: 60.5,"),
        ("kind: Video,\n        name", "kind: Sideways,\n        name"),
    ] {
        let text = with(from, to);
        assert!(must_not_panic(&text).is_err(), "`{to}`");
    }
}

#[test]
fn a_clip_of_a_missing_source_loads_and_is_safe() {
    let (f, _) = load(&with("id: 5,\n            source: 3,", "id: 5,\n            source: 77,"));
    exercise(&f.project);
}

#[test]
fn extreme_combinations_load_and_survive_edits() {
    let text = with_all(&[
        ("num: 60,\n      den: 1,", "num: 0,\n      den: 0,"),
        ("width: 1920,", "width: 0,"),
        ("start: 0,", "start: 9223372036854775000,"),
        ("duration: 79674000235,", "duration: -9223372036854775807,"),
        ("gain_db: 0.0,", "gain_db: NaN,"),
    ]);
    let (f, notes) = load(&text);
    assert!(notes.len() >= 2, "{notes:?}");
    exercise(&f.project);
}

#[test]
fn byte_flips_never_panic() {
    // A cheap fuzz: damage the file at many places and load it each time.
    let bytes = V19.as_bytes();
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..600 {
        let mut b = bytes.to_vec();
        for _ in 0..(1 + next() % 4) {
            let i = (next() % b.len() as u64) as usize;
            b[i] = b"0123456789-.:(),[]NaNinf9 "[(next() % 26) as usize];
        }
        if let Ok(text) = String::from_utf8(b) {
            let _ = must_not_panic(&text);
        }
    }
}

#[test]
fn real_files_of_every_version_need_no_repair() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut n = 0;
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let (f, notes) = file::load_notes(&e.path()).unwrap_or_else(|err| panic!("{:?}: {err}", e.path()));
        assert!(notes.is_empty(), "{:?}: {notes:?}", e.path());
        assert_unique(&f.project);
        exercise(&f.project);
        n += 1;
    }
    assert!(n >= 19);
}

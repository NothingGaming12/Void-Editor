//! `.void` files: round trip of a complex project, and migration of an old version.

use std::path::{Path, PathBuf};
use void_core::file::{self, ExportPrefs, ViewState};
use void_core::{
    AnimKind, BlurKind, BlurRegion, BlurShape, BuiltinCaptionStyle, CaptionItem, CaptionStyle, CaptionWord, ChromaKey,
};
use void_core::{BlurFill, ColorGrade, Glow, Highlight, LutUse, RampParams, RampPreset, TextAnim, Transform, Vignette};
use void_core::{
    Edge, Fingerprint, Project, ProjectFile, Rational, Source, SourceAudio, SourceVideo, Speed, StreamRef, TextAlign,
    TextClip, Time, TrackKind,
};
use void_core::{FocusMotion, Recorder, ZoomBlock};
use void_core::{ShapeClip, ShapeKind, ShapeShadow};

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

fn source(path: &str, audio_streams: usize, len: f64, fps: i64) -> Source {
    Source {
        id: 0,
        path: path.into(),
        name: Path::new(path).file_name().unwrap().to_string_lossy().into_owned(),
        duration: secs(len),
        video: Some(SourceVideo {
            width: 1920,
            height: 1080,
            frame_rate: Rational::new(fps, 1),
            codec: "h264".into(),
            bit_rate: 80_000_000,
            kind: Default::default(),
        }),
        audio: (0..audio_streams)
            .map(|i| SourceAudio {
                stream: i + 1,
                channels: 2,
                sample_rate: 48000,
                title: Some(format!("Track \"{i}\" ünïcode")),
            })
            .collect(),
        fingerprint: Some(Fingerprint { size: 9_200_000_000 + len as u64, mtime: 1_760_000_000, hash: 0xdead_beef }),
    }
}

/// Several sources (one with two audio streams), cuts, a ripple delete, moves
/// onto extra tracks, gains, fades, track mixer state and in/out marks.
fn complex_project() -> Project {
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let a = p.add_source(source("/home/u/videos/dual audio.mp4", 2, 368.0, 120));
    let b = p.add_source(source("/home/u/videos/cbr80.mp4", 1, 87.0, 120));
    let c = p.add_source(source("/mnt/other/music.mp4", 1, 60.0, 60));
    p.append_source(a);
    p.append_source(b);
    p.place_source(c, secs(30.0));
    // An end-screen PNG (still image, no audio), stretched to 12 s.
    let mut png = source("/home/u/videos/end screen.png", 0, 5.0, 25);
    png.video.as_mut().unwrap().kind = void_core::VideoKind::Still;
    let png = p.add_source(png);
    let still = p.append_source(png)[0];
    let end = p.clip(still).unwrap().1.end();
    p.trim(still, Edge::End, end + secs(7.0), false);
    // Overlaid on a second video track, scaled down in a corner, translucent.
    let v1 = p.tracks_of(TrackKind::Video).next().unwrap().id;
    let logo = p.place_source_at(png, secs(2.0), 1)[0];
    assert_ne!(p.clip(logo).unwrap().0.id, v1, "an overlay, above V1");
    p.set_transform(logo, void_core::Transform { x: 0.3, y: -0.3, scale: 0.25, opacity: 0.8 });
    let split = p.split_all_at(secs(100.0));
    p.split_all_at(secs(200.0));
    p.split_all_at(secs(250.0));
    let v1: Vec<_> = p.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
    p.ripple_delete(&[v1[2]]);
    p.trim(v1[0], Edge::Start, secs(5.0), false);
    let audio: Vec<_> = p.tracks_of(TrackKind::Audio).flat_map(|t| t.clips.iter().map(|c| c.id)).collect();
    p.set_clip_gain(&audio[..2], 3.5);
    p.set_fade(audio[0], Edge::Start, secs(1.0));
    p.set_fade(audio[1], Edge::End, secs(0.25));
    let tracks: Vec<_> = p.tracks_of(TrackKind::Audio).map(|t| t.id).collect();
    p.set_track_volume(tracks[1], -6.0);
    p.set_track_mute(tracks[0], true);
    p.set_track_solo(tracks[2], true);
    p.in_point = Some(secs(12.5));
    p.out_point = Some(secs(180.0));
    assert!(!split.is_empty());
    // Slow motion on one clip, a pitch-shifting speed-up on another.
    let v1: Vec<_> = p.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
    assert!(p.set_speed(&[v1[1]], Speed::from_f64(0.5)));
    assert!(p.set_speed(&[v1[2]], Speed::from_f64(1.5)));
    assert!(p.set_keep_pitch(&[v1[2]], false));
    // A styled caption on an overlay track, with a fade.
    let mut caption = TextClip::new("Line one\nünïcode \"quoted\" ✓");
    caption.style.family = "Noto Sans".into();
    caption.style.size = 96.5;
    caption.style.bold = true;
    caption.style.color = [250, 200, 20, 255];
    caption.style.box_color = [10, 10, 10, 180];
    caption.style.align = TextAlign::Left;
    let id = p.add_text(caption, secs(40.0), secs(3.0), 1);
    p.set_transform(id, void_core::Transform { x: 0.0, y: 0.3, scale: 1.0, opacity: 1.0 });
    assert!(p.set_fade(id, Edge::Start, secs(0.5)));
    // The effects: a chroma-keyed overlay and a blur block with two regions.
    let v1: Vec<_> = p.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
    assert!(p.set_chroma_key(
        &[v1[0]],
        Some(ChromaKey { color: [12, 200, 40], tolerance: 0.42, softness: 0.15, spill: 0.75 })
    ));
    let blur = p.add_blur(secs(20.0), secs(5.0)).unwrap();
    let mut b = p.blur(blur).unwrap().clone();
    b.kind = BlurKind::Mosaic;
    b.strength = 0.8;
    b.regions = vec![
        BlurRegion { shape: BlurShape::Ellipse, rect: [0.1, 0.2, 0.3, 0.25] },
        BlurRegion { shape: BlurShape::Rectangle, rect: [0.6, 0.55, 0.2, 0.3] },
    ];
    assert!(p.set_blur(blur, &b));
    // Chapters.
    p.add_marker(secs(0.0), "Intro");
    p.add_marker(secs(61.5), "Boss fight, \"round 2\" \u{00e9}");
    p.add_marker(secs(90.0), "");
    p
}

#[test]
fn complex_project_round_trips_exactly() {
    let project = complex_project();
    assert!(project.tracks.iter().map(|t| t.clips.len()).sum::<usize>() > 10);
    let mut f = ProjectFile::new(project.clone());
    f.set_relative_paths(Path::new("/home/u/projects/edit.void"));
    f.view = ViewState { playhead: secs(123.456), px_per_sec: 37.5, scroll: 88.25, scroll_y: 40.0 };
    f.export = Some(ExportPrefs {
        path: "/home/u/Videos/out.mp4".into(),
        preset: "Shorts 1080×1920".into(),
        codec: "hevc".into(),
        bitrate_mbps: Some(18.5),
        use_marks: false,
        separate_audio: true,
        crop: true,
        crop_offset: -0.3,
        software_fallback: false,
        simple: false,
        quality: "high".into(),
        resolution: "1080x1920".into(),
        fps: "30".into(),
        rate_mode: "cbr".into(),
        container: "mkv".into(),
        audio_codec: "opus".into(),
        audio_kbps: Some(128),
        audio_only: true,
        audio_format: "flac".into(),
        chapters: true,
        dual: true,
        dual_offset: 0.4,
        dual_resolution: "720x1280".into(),
        dual_bitrate_mbps: Some(9.0),
        fit_blur: true,
        dual_fit: true,
        size_limit: true,
        size_limit_choice: "custom".into(),
        size_limit_mb: 8.5,
    });
    f.proxy_resolution = Some("540p".into());
    let text = file::to_string(&f);
    let loaded = file::from_str(&text).unwrap();
    assert_eq!(loaded, f);
    assert_eq!(loaded.project, project);
    // Human-readable: relative media paths and plain fields.
    assert!(text.contains("\"../videos/dual audio.mp4\""), "{text}");
    assert!(text.contains("\"../../../mnt/other/music.mp4\""));
    assert!(text.contains("solo: true"));
    assert!(text.contains("kind: Still"));
    assert!(text.contains("scale: 0.25"), "transform saved");
    assert_eq!(text.matches("transform:").count(), 2, "identity transforms aren't written");
    let compact: String = text.split_whitespace().collect();
    assert!(compact.contains("speed:(num:1,den:2,)"), "speed saved as an exact ratio");
    assert!(text.contains("keep_pitch: false"));
    assert_eq!(text.matches("text: Some(").count(), 1, "only text clips carry text");
    assert!(text.contains("stream: Text"));
    assert!(!text.contains("keep_pitch: true"), "the default isn't written");
    // Ids keep counting from where they were: the next edit makes the same ids.
    let (mut x, mut y) = (project, loaded.project);
    assert_eq!(x.split_all_at(secs(20.0)), y.split_all_at(secs(20.0)));
    assert_eq!(x, y);
}

#[test]
fn files_without_kind_load_as_video() {
    // Version 2 files saved before images existed have no `kind`.
    let f = ProjectFile::new(complex_project());
    let text = file::to_string(&f);
    // Drop `kind` only where it follows `bit_rate` (SourceVideo), not Track's.
    let mut out = String::new();
    let mut after_bitrate = false;
    for line in text.lines() {
        if after_bitrate && line.trim_start().starts_with("kind:") {
            after_bitrate = false;
            continue;
        }
        after_bitrate = line.trim_start().starts_with("bit_rate:");
        out.push_str(line);
        out.push('\n');
    }
    assert!(!out.contains("kind: Still"));
    let text = out;
    let loaded = file::from_str(&text).unwrap();
    assert!(loaded.project.sources.iter().all(|s| s.video.as_ref().unwrap().kind == void_core::VideoKind::Video));
}

#[test]
fn media_candidates_prefer_relative() {
    let mut f = ProjectFile::new(complex_project());
    f.set_relative_paths(Path::new("/home/u/projects/edit.void"));
    let id = f.project.sources[0].id;
    // Project folder moved together with its media: relative first.
    let c = f.candidates(id, Path::new("/backup/u/projects/edit.void"));
    assert_eq!(
        c,
        vec![PathBuf::from("/backup/u/videos/dual audio.mp4"), PathBuf::from("/home/u/videos/dual audio.mp4")]
    );
    // Unmoved: both resolve to the same file, listed once.
    assert_eq!(f.candidates(id, Path::new("/home/u/projects/edit.void")).len(), 1);
}

#[test]
fn version_1_file_migrates() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    let p = &f.project;
    assert_eq!(p.sources.len(), 1);
    assert_eq!(p.sources[0].path, PathBuf::from("/media/obs/game.mp4"));
    assert_eq!(p.sources[0].fingerprint, None);
    assert_eq!(p.sources[0].audio[0].title.as_deref(), Some("Game"));
    assert_eq!(p.tracks.len(), 3);
    let v1 = p.tracks_of(TrackKind::Video).next().unwrap();
    assert_eq!(v1.clips.len(), 2);
    assert_eq!(v1.clips[1].start, secs(5.0));
    assert_eq!(v1.clips[0].link, Some(7));
    let a2 = p.tracks_of(TrackKind::Audio).nth(1).unwrap();
    assert_eq!(a2.clips[0].stream, StreamRef::Audio(2));
    // New fields get neutral defaults.
    assert!(p.tracks.iter().all(|t| t.volume_db == 0.0 && !t.mute && !t.solo));
    assert!(p.tracks.iter().flat_map(|t| &t.clips).all(|c| c.gain_db == 0.0 && c.fade_in == Time::ZERO));
    assert_eq!((p.in_point, p.out_point), (None, None));
    assert_eq!(f.view, ViewState::default());
    assert!(f.media.is_empty() && f.export.is_none());
    // Edits after migration don't reuse ids.
    let mut p = p.clone();
    let new = p.split_all_at(secs(1.0));
    assert!(new.iter().all(|&id| id >= 11), "{new:?}");
    // And it saves as the current version.
    let again = file::from_str(&file::to_string(&f)).unwrap();
    assert_eq!(again, f);
}

#[test]
fn version_2_file_migrates() {
    // Saved by the v2 build (before clip speed): every clip plays at normal
    // speed with pitch kept, and it re-saves as the current version.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v2.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    let clips: Vec<_> = f.project.tracks.iter().flat_map(|t| &t.clips).collect();
    assert_eq!(clips.len(), 4);
    assert!(clips.iter().all(|c| c.speed == Speed::NORMAL && c.keep_pitch));
    assert_eq!(clips[0].source_time(secs(1.0)), secs(3.0), "source_in 2 s");
    assert_eq!(f.view.playhead, secs(1.5));
    let again = file::from_str(&file::to_string(&f)).unwrap();
    assert_eq!(again, f);
    assert!(file::to_string(&f).contains(&format!("version: {}", file::VERSION)));
}

#[test]
fn version_3_file_migrates() {
    // Saved by the v3 build (clip speed, before text clips): a 2× clip with a
    // transform. It loads unchanged, has no text, and re-saves as v4.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v3.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    let clips: Vec<_> = f.project.tracks.iter().flat_map(|t| &t.clips).collect();
    assert_eq!(clips.len(), 2);
    assert!(clips.iter().all(|c| c.text.is_none() && c.stream != StreamRef::Text));
    assert_eq!(clips[0].speed, Speed::from_f64(2.0));
    assert_eq!(clips[0].transform.scale, 0.5);
    assert_eq!(f.view.playhead, secs(1.5));
    let again = file::from_str(&file::to_string(&f)).unwrap();
    assert_eq!(again, f);
    assert!(file::to_string(&f).contains(&format!("version: {}", file::VERSION)));
}

#[test]
fn bad_speeds_are_repaired() {
    let mut f = ProjectFile::new(complex_project());
    let c = f.project.tracks.iter_mut().flat_map(|t| &mut t.clips).next().unwrap();
    c.speed = Speed(Rational::new(-3, 0));
    let id = c.id;
    let text = file::to_string(&f);
    let loaded = file::from_str(&text).unwrap();
    assert_eq!(loaded.project.clip(id).unwrap().1.speed, Speed::NORMAL);
}

#[test]
fn version_4_file_migrates() {
    // Saved by the real v4 build (text clips, before the zoom lane): loads
    // with an empty zoom lane and re-saves as v6, still without a `zooms` key.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v4.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    assert!(f.project.zooms.is_empty());
    assert!(f.project.tracks.iter().flat_map(|t| &t.clips).any(|c| c.is_text()));
    let text = file::to_string(&f);
    assert!(text.contains(&format!("version: {}", file::VERSION)) && !text.contains("zooms"));
    assert_eq!(file::from_str(&text).unwrap(), f);
}

#[test]
fn zoom_blocks_round_trip_and_repair() {
    let mut p = complex_project();
    let a = p.add_zoom(secs(4.0), secs(3.0)).unwrap();
    let b = p.add_zoom(secs(10.0), secs(2.0)).unwrap();
    let mut z = p.zoom(a).unwrap().clone();
    z.amount = 3.0;
    z.focus = [0.2, 0.7];
    z.ease_out = secs(1.25);
    assert!(p.set_zoom(a, &z));
    let f = ProjectFile::new(p.clone());
    let text = file::to_string(&f);
    let loaded = file::from_str(&text).unwrap();
    assert_eq!(loaded, f);
    assert_eq!(loaded.project.zooms.len(), 2);
    // Ids continue past the blocks: a new clip or block never reuses one.
    let mut again = loaded.project;
    let c = again.add_zoom(secs(20.0), secs(1.0)).unwrap();
    assert!(c > a.max(b));

    // A hand-edited file with out-of-range values and overlapping blocks is repaired.
    let bad = text.replace("amount: 3.0", "amount: 40.0");
    let fixed = file::from_str(&bad).unwrap();
    assert_eq!(fixed.project.zooms[0].amount, void_core::MAX_ZOOM_AMOUNT);
}

#[test]
fn version_5_file_migrates() {
    // Saved with the zoom lane but before the effects: loads with an empty
    // blur lane and no keys, and re-saves as the current version without either key in the file.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v5.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    assert!(f.project.blurs.is_empty());
    assert!(!f.project.zooms.is_empty(), "the zoom lane survives");
    assert!(f.project.tracks.iter().flat_map(|t| &t.clips).all(|c| c.chroma_key.is_none()));
    let text = file::to_string(&f);
    assert!(
        text.contains(&format!("version: {}", file::VERSION))
            && !text.contains("blurs")
            && !text.contains("chroma_key")
    );
    assert_eq!(file::from_str(&text).unwrap(), f);
}

#[test]
fn version_6_file_migrates() {
    // Saved with one blur lane, where text was blurred with the picture: the
    // blocks load in the first sub-lane with the text switch off, and nothing
    // about them is written until a block uses a second lane or the switch.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v6.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    let blurs = &f.project.blurs;
    assert_eq!(blurs.len(), 2);
    assert!(blurs.iter().all(|b| b.lane == 0 && !b.blur_text));
    assert_eq!((blurs[0].kind, blurs[0].strength, blurs[0].regions.len()), (BlurKind::Mosaic, 0.8, 2));
    assert!(f.project.tracks.iter().flat_map(|t| &t.clips).any(|c| c.chroma_key.is_some()));
    let text = file::to_string(&f);
    assert!(
        text.contains(&format!("version: {}", file::VERSION)) && !text.contains("lane") && !text.contains("blur_text")
    );
    assert_eq!(file::from_str(&text).unwrap(), f);
}

#[test]
fn version_7_file_migrates() {
    // Saved by the v7 build (main at 3b3f23a: keyed, transformed overlay,
    // zoom, two blur lanes): loads with nothing cropped, and no crop is
    // written back for uncropped clips.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v7.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    let clips: Vec<_> = f.project.tracks.iter().flat_map(|t| &t.clips).collect();
    assert!(clips.iter().all(|c| c.crop.is_none()));
    assert!(clips.iter().any(|c| c.chroma_key.is_some() && !c.transform.is_identity()));
    assert_eq!(f.project.blur_lanes(), 2);
    assert_eq!(f.project.zooms.len(), 1);
    let text = file::to_string(&f);
    assert!(text.contains(&format!("version: {}", file::VERSION)) && !text.contains("crop:"));
    assert_eq!(file::from_str(&text).unwrap(), f);
}

#[test]
fn version_8_file_migrates() {
    // Saved by the v8 build (main at f373591: three clips cut from one
    // recording with their linked audio, a sped-up clip, crops, a keyed and
    // transformed overlay, a zoom, two blur lanes): every cut loads as a hard
    // cut, and no transition is written back.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v8.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    let clips: Vec<_> = f.project.tracks.iter().flat_map(|t| &t.clips).collect();
    assert!(clips.iter().all(|c| c.transition_in.is_none()));
    assert!(f.project.transitions().is_empty());
    assert!(clips.iter().any(|c| !c.crop.is_none() && c.chroma_key.is_some() && !c.transform.is_identity()));
    assert!(clips.iter().any(|c| !c.speed.is_normal()));
    assert_eq!((f.project.blur_lanes(), f.project.zooms.len()), (2, 1));
    let v1 = f.project.tracks_of(TrackKind::Video).next().unwrap();
    assert_eq!(v1.resolved_lanes(), [(*v1.clips).clone(), vec![]], "plays exactly as before");
    let text = file::to_string(&f);
    assert!(text.contains(&format!("version: {}", file::VERSION)) && !text.contains("transition_in"));
    assert_eq!(file::from_str(&text).unwrap(), f);
    // The cuts are there to take transitions now.
    let mut p = f.project.clone();
    assert_eq!(p.add_transition(v1.clips[1].id, void_core::TransitionKind::CrossDissolve, secs(0.5), true).len(), 2);
}

#[test]
fn version_9_file_migrates() {
    // Saved by the v9 build (main at 5444f5f, `void-bench transitions`
    // trans-all: shots from two recordings with a transition on each cut,
    // crops, a scaled shot, zoom and blur blocks, captions): every clip loads
    // playing forwards, and nothing about reverse is written back.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v9.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    let clips: Vec<_> = f.project.tracks.iter().flat_map(|t| &t.clips).collect();
    assert!(clips.iter().all(|c| !c.reverse));
    assert!(!f.project.transitions().is_empty(), "transitions survive the migration");
    let text = file::to_string(&f);
    assert!(text.contains(&format!("version: {}", file::VERSION)) && !text.contains("reverse"));
    assert_eq!(file::from_str(&text).unwrap(), f);
    // The clips can be reversed now, and the choice is saved and loaded.
    let mut p = f.project.clone();
    let v1 = p.tracks_of(TrackKind::Video).next().unwrap().clips[0].id;
    assert!(p.set_reverse(&[v1], true));
    let g = file::from_str(&file::to_string(&ProjectFile::new(p.clone()))).unwrap();
    assert_eq!(g.project, p);
    assert!(g.project.clip(v1).unwrap().1.reverse);
}

#[test]
fn reversed_clips_round_trip_with_every_other_edit() {
    let mut p = complex_project();
    let ids: Vec<_> = p.tracks_of(TrackKind::Video).flat_map(|t| t.clips.iter().map(|c| c.id)).collect();
    assert!(p.set_reverse(&ids[..2], true));
    let f = ProjectFile::new(p.clone());
    let text = file::to_string(&f);
    assert!(text.contains("reverse: true"));
    assert_eq!(file::from_str(&text).unwrap(), f);
}

#[test]
fn transitions_round_trip_and_repair() {
    let mut p = complex_project();
    let v1: Vec<_> = p.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
    let cut = v1.iter().copied().find(|&c| p.cut_before(c).is_some()).expect("a cut on V1");
    let ids = p.add_transition(cut, void_core::TransitionKind::WipeDown, secs(0.5), true);
    assert!(!ids.is_empty());
    let text = file::to_string(&ProjectFile::new(p.clone()));
    assert!(text.contains("transition_in: Some((") && text.contains("kind: WipeDown"));
    let back = file::from_str(&text).unwrap().project;
    assert_eq!(back, p);
    // Ids continue past transition ids after a load.
    let mut back = back;
    let fresh = back.add_text(TextClip::new("x"), secs(0.0), secs(1.0), 3);
    assert!(fresh > *ids.iter().max().unwrap());
    // Hand-edited nonsense: an absurd length is cut down to what fits, and a
    // transition on a clip with no cut before it is dropped.
    let d = p.transition(ids[0]).unwrap().transition.duration;
    let wild =
        text.replacen(&format!("duration: {},\n            )),", d.0), "duration: 99999999999999,\n            )),", 1);
    assert_ne!(wild, text);
    let fixed = file::from_str(&wild).unwrap().project;
    let t = fixed.transition(ids[0]).unwrap();
    assert!(t.transition.duration <= fixed.transition_limit(t.incoming), "{t:?}");
    let mut gap = p.clone();
    let (_, c) = gap.clip(cut).unwrap();
    let (id, end) = (c.id, c.end());
    gap.trim(id, Edge::Start, end - Time::from_frame(1, gap.frame_rate), false);
    assert!(gap.clip(cut).unwrap().1.transition_in.is_none());
}

#[test]
fn crops_round_trip_and_repair() {
    let mut p = complex_project();
    let v1: Vec<_> = p.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
    let crop = void_core::Crop { left: 0.125, top: 0.25, right: 0.5, bottom: 0.0625 };
    assert!(p.set_crop(&v1[..2], crop));
    let text = file::to_string(&ProjectFile::new(p.clone()));
    assert!(text.contains("crop: (") && text.contains("left: 0.125"));
    assert_eq!(file::from_str(&text).unwrap().project, p);
    // Hand-edited nonsense is clamped on load.
    let wild = text.replace("left: 0.125", "left: 7.0").replace("top: 0.25", "top: -2.0");
    let fixed = file::from_str(&wild).unwrap().project;
    let c = fixed.clip(v1[0]).unwrap().1.crop;
    assert!(c.left + c.right <= 1.0 - void_core::Crop::MIN_VISIBLE + 1e-6 && c.top == 0.0, "{c:?}");
}

#[test]
fn blur_lanes_round_trip_and_repair() {
    let mut p = complex_project();
    let first = p.blurs[0].clone();
    // A second block over the first, which also blurs text.
    let over = p.add_blur(first.start + secs(1.0), first.duration + secs(1.0)).unwrap();
    let mut b = p.blur(over).unwrap().clone();
    assert_eq!(b.lane, 1);
    b.blur_text = true;
    assert!(p.set_blur(over, &b));
    let text = file::to_string(&ProjectFile::new(p.clone()));
    assert!(text.contains("lane: 1") && text.contains("blur_text: true"));
    assert_eq!(file::from_str(&text).unwrap().project, p);
    // Hand-edited: both blocks in one lane (the later one loses its head), or
    // a lane number with holes (closed up).
    let same = file::from_str(&text.replace("lane: 1", "lane: 0")).unwrap().project;
    assert_eq!(same.blur_lanes(), 1);
    assert_eq!(same.blur(over).unwrap().start, first.end());
    let holes = file::from_str(&text.replace("lane: 1", "lane: 700")).unwrap().project;
    assert_eq!(holes.blur(over).unwrap().lane, 1);
    assert_eq!(holes, p);
}

#[test]
fn effects_round_trip_and_repair() {
    let project = complex_project();
    let f = ProjectFile::new(project.clone());
    let text = file::to_string(&f);
    assert!(text.contains("blurs") && text.contains("chroma_key"));
    let back = file::from_str(&text).unwrap();
    assert_eq!(back.project, project);
    assert_eq!(back.project.blurs[0].regions.len(), 2);
    // A hand-edited file with nonsense parameters is clamped, and ids go on.
    let wild = text.replace("strength: 0.8", "strength: 9.0").replace("tolerance: 0.42", "tolerance: -3.0");
    let fixed = file::from_str(&wild).unwrap().project;
    assert_eq!(fixed.blurs[0].strength, 1.0);
    let key = fixed.tracks.iter().flat_map(|t| &t.clips).find_map(|c| c.chroma_key).unwrap();
    assert_eq!(key.tolerance, 0.0);
}

#[test]
fn text_effects_round_trip() {
    use void_core::{AnimKind, LoopKind, TextAnim, TextClip, TextLoop};
    let mut p = Project::new(void_core::Rational::new(60, 1), 1080, 1920);
    let mut t = TextClip::new("two words");
    t.anim_in = TextAnim { kind: AnimKind::SlideUp, seconds: 0.4, distance: 0.5 };
    t.anim_out = TextAnim::new(AnimKind::Unknown("FromTheFuture"));
    t.emphasis = TextLoop { kind: LoopKind::Shake, amount: 0.8, hz: 12.0 };
    t.style.word_reveal = true;
    let id = p.add_text(t.clone(), secs(0.0), secs(2.0), 1);
    let text = file::to_string(&ProjectFile::new(p.clone()));
    let back = file::from_str(&text).unwrap().project;
    assert_eq!((&back, back.clip(id).unwrap().1.text.as_ref()), (&p, Some(&t)));
    assert_eq!(file::to_string(&ProjectFile::new(back)), text, "saved the same again, unknown name included");
}

#[test]
fn version_10_file_migrates() {
    // Saved by the v10 build (main at 929fbbb, `void-bench effects` blur-stack:
    // 60 Gaussian / mosaic blocks in three sub-lanes with captions): everything
    // loads unchanged, and a block can become a black box and be saved.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v10.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    assert!(f.project.blurs.len() >= 60);
    assert!(f.project.blurs.iter().all(|b| b.kind != BlurKind::BlackBox));
    let text = file::to_string(&f);
    assert!(!text.contains("BlackBox"));
    assert_eq!(file::from_str(&text).unwrap(), f);
    let mut p = f.project.clone();
    let id = p.blurs[0].id;
    let mut b = p.blurs[0].clone();
    b.kind = BlurKind::BlackBox;
    assert!(p.set_blur(id, &b));
    let g = file::from_str(&file::to_string(&ProjectFile::new(p.clone()))).unwrap();
    assert_eq!(g.project, p);
    assert_eq!(g.project.blur(id).unwrap().kind, BlurKind::BlackBox);
}

#[test]
fn version_11_file_migrates() {
    // Saved by the v11 build (phase-7-blackbox, `void-bench text` text-few:
    // five styled captions with fades): the text clips load as ordinary text
    // (no caption set) and nothing about sets is written back until one exists.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v11.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    let texts: Vec<_> = f.project.tracks.iter().flat_map(|t| &t.clips).filter_map(|c| c.text.as_ref()).collect();
    assert!(texts.len() >= 5 && texts.iter().all(|t| t.caption_set == 0));
    let text = file::to_string(&f);
    assert!(text.contains(&format!("version: {}", file::VERSION)) && !text.contains("caption_set"));
    assert_eq!(file::from_str(&text).unwrap(), f);
}

#[test]
fn caption_sets_round_trip() {
    use void_core::{CaptionItem, Transform};
    let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
    let items = [
        CaptionItem { start: secs(1.0), duration: secs(1.0), text: "one".into(), ..Default::default() },
        CaptionItem { start: secs(2.5), duration: secs(1.0), text: "two\nlines".into(), ..Default::default() },
    ];
    let (set, clips) = p.add_caption_set(&items, &void_core::TextStyle::default(), Transform::IDENTITY).unwrap();
    let f = ProjectFile::new(p.clone());
    let text = file::to_string(&f);
    assert!(text.contains("caption_set"));
    let g = file::from_str(&text).unwrap();
    assert_eq!(g.project, p);
    assert_eq!(g.project.caption_set_clips(set), clips);
    // Ids continue past the set's.
    let mut q = g.project;
    let next = q.add_text(void_core::TextClip::new("x"), secs(10.0), secs(1.0), 1);
    assert!(next > set);
}

#[test]
fn markers_round_trip_and_ids_continue() {
    let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
    let a = p.add_marker(secs(12.0), "Boss").unwrap();
    let text = file::to_string(&ProjectFile::new(p.clone()));
    assert!(text.contains("markers"));
    let g = file::from_str(&text).unwrap();
    assert_eq!(g.project, p);
    // An empty list writes nothing, and ids continue past the markers'.
    assert!(!file::to_string(&ProjectFile::new(Project::default())).contains("markers"));
    let mut q = g.project;
    assert!(q.add_marker(secs(20.0), "x").unwrap() > a);
}

#[test]
fn version_12_file_migrates() {
    // Saved by the v12 build (main at abf45e4, `void-bench text` text-few,
    // paths rewritten to `/clips/`): no markers, everything else unchanged.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v12.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    assert!(f.project.markers.is_empty());
    assert!(f.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.text.is_some()).count() >= 5);
    // Markers can be added, saved and loaded back, and ids don't collide.
    let mut p = f.project.clone();
    let id = p.add_marker(secs(4.0), "Chapter").unwrap();
    assert!(p.tracks.iter().flat_map(|t| &t.clips).all(|c| c.id != id));
    let text = file::to_string(&ProjectFile { project: p.clone(), ..f.clone() });
    assert!(text.contains(&format!("version: {}", file::VERSION)));
    assert_eq!(file::from_str(&text).unwrap().project, p);
    assert_eq!(file::from_str(&file::to_string(&f)).unwrap(), f);
}

#[test]
fn version_13_file_migrates() {
    // Saved by the v13 build (main at 896dfc8, `void-bench text` text-few,
    // paths rewritten to `/clips/`): text clips with no animation, no word
    // timings and no highlight, all of which keep working as before.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v13.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    let texts: Vec<_> = f.project.tracks.iter().flat_map(|t| &t.clips).filter_map(|c| c.text.as_ref()).collect();
    assert!(texts.len() >= 5);
    assert!(texts.iter().all(|t| t.anim_in.is_none() && t.anim_out.is_none() && t.words.is_empty()));
    assert!(texts.iter().all(|t| t.style.highlight == Highlight::Off && !t.has_word_timing()));
    // They animate, save and load back like new ones.
    let mut p = f.project.clone();
    let id = p.tracks.iter().flat_map(|t| &t.clips).find(|c| c.text.is_some()).unwrap().id;
    let c = p.tracks.iter_mut().flat_map(|t| &mut t.clips).find(|c| c.id == id).unwrap();
    c.text.as_mut().unwrap().anim_in = TextAnim::new(AnimKind::Pop);
    let text = file::to_string(&ProjectFile { project: p.clone(), ..f.clone() });
    assert!(text.contains(&format!("version: {}", file::VERSION)));
    assert_eq!(file::from_str(&text).unwrap().project, p);
    assert_eq!(file::from_str(&file::to_string(&f)).unwrap(), f);
}

#[test]
fn version_14_file_migrates() {
    // Saved by the v14 build (main at d669f79, `void-bench effects`
    // key-blur, paths rewritten to `/clips/`): a keyed overlay and blur
    // blocks, no vignette, glow or shake, which load as off.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v14.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    let clips: Vec<_> = f.project.tracks.iter().flat_map(|t| &t.clips).collect();
    assert!(clips.iter().any(|c| c.chroma_key.is_some()));
    assert!(!f.project.blurs.is_empty());
    assert!(clips.iter().all(|c| c.vignette.is_none() && c.glow.is_none()));
    assert!(f.project.shakes.is_empty());
    // The new effects save and load back.
    let mut p = f.project.clone();
    let id = p.tracks[0].clips[0].id;
    assert!(p.set_vignette(&[id], Some(Vignette { amount: 0.7, softness: 0.4, ..Default::default() })));
    assert!(p.set_glow(&[id], Some(Glow::default())));
    let shake = p.add_shake(Time::from_seconds(2.0), Time::from_seconds(1.0)).unwrap();
    let text = file::to_string(&ProjectFile { project: p.clone(), ..f.clone() });
    assert!(text.contains(&format!("version: {}", file::VERSION)));
    let back = file::from_str(&text).unwrap().project;
    assert_eq!(back, p);
    assert_eq!(back.shake(shake), p.shake(shake), "the shake block, with its id (its seed)");
    assert_eq!(file::from_str(&file::to_string(&f)).unwrap(), f);
}

#[test]
fn version_15_file_migrates() {
    // Saved by the v15 build (main at 546af7d, `void-bench speed`
    // speed-mixed, paths rewritten to `/clips/`): clips at seven speeds,
    // some resampled, no ramps, which load as plain clips.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v15.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    let clips: Vec<_> = f.project.tracks.iter().flat_map(|t| &t.clips).collect();
    assert!(clips.iter().any(|c| !c.speed.is_normal()) && clips.iter().any(|c| !c.keep_pitch));
    assert!(clips.iter().all(|c| c.ramp.is_none()) && f.project.ramps.is_empty());
    // A ramp on one of its clips saves and loads back with its pieces.
    let mut p = f.project.clone();
    let v = p.tracks[0].clips[0].clone();
    let mid = v.start + Time(v.duration.0 / 2);
    let id = p.add_ramp(v.id, RampParams::preset(RampPreset::HitSlow), mid, v.start, v.end()).unwrap();
    let text = file::to_string(&ProjectFile { project: p.clone(), ..f.clone() });
    assert!(text.contains(&format!("version: {}", file::VERSION)));
    let back = file::from_str(&text).unwrap().project;
    assert_eq!(back, p);
    assert_eq!(back.ramp(id), p.ramp(id));
    assert!(back.ramp_pieces(id).iter().all(|(_, v)| v.len() > 2));
    assert_eq!(file::from_str(&file::to_string(&f)).unwrap(), f);
}

#[test]
fn animated_and_word_timed_captions_round_trip() {
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let word = |from, to, a: f64, b: f64| CaptionWord { from, to, start: secs(a), end: secs(b) };
    let items = vec![CaptionItem {
        start: secs(1.0),
        duration: secs(2.0),
        text: "hello big\nworld".into(),
        words: vec![word(0, 5, 0.0, 0.4), word(6, 9, 0.5, 0.8), word(10, 15, 1.0, 1.5)],
    }];
    let style = CaptionStyle::builtin(BuiltinCaptionStyle::Karaoke, [1920, 1080]);
    let (set, ids) = p.add_caption_set(&items, &style.style, Transform::IDENTITY).unwrap();
    assert!(p.apply_caption_style(set, &style));
    assert!(!p.apply_caption_style(set, &style), "applying twice changes nothing");
    let f = ProjectFile {
        project: p.clone(),
        ..file::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v13.void")).unwrap()
    };
    let back = file::from_str(&file::to_string(&f)).unwrap();
    assert_eq!(back.project, p);
    let t = back.project.clip(ids[0]).unwrap().1.text.clone().unwrap();
    assert_eq!(t.words.len(), 3);
    assert_eq!(t.style.highlight, Highlight::Fill);
    assert_eq!(t.anim_in.kind, AnimKind::Fade);
}

#[test]
fn markers_follow_ripple_edits() {
    let mut p = complex_project();
    let times = |p: &Project| p.markers.iter().map(|m| m.time).collect::<Vec<_>>();
    assert_eq!(times(&p), vec![secs(0.0), secs(61.5), secs(90.0)]);
    // A ripple insert at 50 s moves the later markers with the clips.
    assert_eq!(p.shift_after(secs(50.0), secs(5.0), &[]), secs(5.0));
    assert_eq!(times(&p), vec![secs(0.0), secs(66.5), secs(95.0)]);
    // And back; an edit before every marker moves all but the one at 0.
    p.shift_after(secs(50.0), secs(-5.0), &[]);
    assert_eq!(times(&p), vec![secs(0.0), secs(61.5), secs(90.0)]);
}

#[test]
fn version_16_file_migrates() {
    // Saved by the real v16 build (main at bdc54cc): `void-bench speed`
    // speed-mixed with a hit-slow ramp on the first clip and a vignette on
    // the last. No colour grades, no LUTs.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v16.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    assert!(!f.project.ramps.is_empty() && f.project.luts.is_empty());
    let clips: Vec<_> = f.project.tracks.iter().flat_map(|t| &t.clips).collect();
    assert!(clips.iter().all(|c| c.color.is_none()));
    assert!(clips.iter().any(|c| c.vignette.is_some()));
    // Grading a clip and adding a LUT saves and loads back exactly; ids continue.
    let mut p = f.project.clone();
    let id = p.tracks[0].clips[0].id;
    let lut = p.add_lut("look", "/luts/look.cube".into(), None);
    assert_eq!(p.add_lut("look", "/luts/look.cube".into(), None), lut, "same file, same entry");
    let g = ColorGrade {
        exposure: 0.5,
        temperature: -0.25,
        lut: Some(LutUse { id: lut, intensity: 0.6 }),
        ..Default::default()
    };
    assert!(p.set_color(&[id], Some(g)));
    assert!(!p.set_color(&[id], Some(g)), "same grade changes nothing");
    let back = file::from_str(&file::to_string(&ProjectFile { project: p.clone(), ..f.clone() })).unwrap().project;
    assert_eq!(back, p);
    assert_eq!(back.clip(id).unwrap().1.color, Some(g));
    // A neutral grade is stored as none; a dangling LUT reference is dropped on load.
    assert!(p.set_color(&[id], Some(ColorGrade::default())));
    assert!(p.clip(id).unwrap().1.color.is_none());
    let mut q = p.clone();
    q.set_color(&[id], Some(ColorGrade { lut: Some(LutUse { id: 999_999, intensity: 1.0 }), ..g }));
    q.repair();
    let c = q.clip(id).unwrap().1.color.unwrap();
    assert!(c.lut.is_none() && c.exposure == 0.5);
    assert_eq!(file::from_str(&file::to_string(&f)).unwrap(), f);
}

#[test]
fn version_17_file_migrates() {
    // Saved by the real v17 build (main at 9675944): `void-bench zoom`
    // zoom-few (six fixed-focus zoom blocks), paths rewritten to `/clips/`.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v17.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    assert_eq!(f.project.zooms.len(), 6);
    assert!(f.project.zooms.iter().all(|z| z.motion.is_none()));
    // A fixed block samples exactly as before: its focus all along.
    let z = &f.project.zooms[0];
    assert_eq!(z.focus_at(z.start + Time(z.duration.0 / 2)), z.focus);
    assert!(!file::to_string(&f).contains("motion"), "fixed blocks write nothing new");
    // A glide and a recorded path save and load back exactly; ids continue.
    let mut p = f.project.clone();
    let fps = p.frame_rate;
    let (a, b) = (p.zooms[0].clone(), p.zooms[1].clone());
    let glide = ZoomBlock { motion: Some(FocusMotion::Glide { from: [0.2, 0.3], to: [0.7, 0.6] }), ..a.clone() };
    assert!(p.set_zoom(a.id, &glide));
    let mut rec = Recorder::new((b.start, b.end()), fps);
    let mut t = b.start;
    let mut i = 0.0f32;
    while t < b.end() {
        rec.sample(t, [0.5 + 0.3 * (i * 0.05).sin(), 0.4 + 0.1 * (i * 0.03).cos()]);
        t += Time::from_frame(1, fps);
        i += 1.0;
    }
    let mut path = b.clone();
    assert!(path.apply_take((b.start, b.end()), rec.samples(), fps));
    if let Some(FocusMotion::Path(fp)) = &mut path.motion {
        fp.offset = [0.05, -0.02];
        fp.scale = 0.8;
        fp.smoothing = 0.5;
    }
    assert!(p.set_zoom(b.id, &path));
    let text = file::to_string(&ProjectFile { project: p.clone(), ..f.clone() });
    let back = file::from_str(&text).unwrap().project;
    assert_eq!(back, p);
    // …and every frame of the reloaded project shows the same window, bit for bit.
    for z in &p.zooms[..2] {
        let mut t = z.start;
        while t < z.end() {
            assert_eq!(back.zoom_view_at(t), p.zoom_view_at(t));
            t += Time::from_frame(1, fps);
        }
    }
    assert_eq!(file::from_str(&file::to_string(&f)).unwrap(), f);
}

#[test]
fn version_18_file_migrates() {
    // Saved by the real v18 build (main at 32527ab): `void-bench effects`
    // key-blur (a keyed overlay on V1 and a blur block), paths rewritten to
    // `/clips/`.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v18.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    assert!(!f.project.blurs.is_empty());
    let clips = || f.project.tracks.iter().flat_map(|t| &t.clips);
    assert!(clips().count() > 2);
    assert!(clips().all(|c| c.blur_fill.is_none()), "old clips have no blurred background");
    // Off writes nothing new, so an old project saves byte-for-byte what its own build wrote.
    let text = file::to_string(&f);
    assert!(!text.contains("blur_fill"));
    assert!(f.export.is_none() || !f.export.as_ref().unwrap().fit_blur);
    // On: saved, loaded back exactly, clamped when hand-edited.
    let mut p = f.project.clone();
    let id = p
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .find(|c| !c.is_text() && matches!(c.stream, StreamRef::Video))
        .map(|c| c.id)
        .unwrap();
    assert!(p.set_blur_fill(&[id], Some(BlurFill { strength: 0.8, dim: 0.5, zoom: 1.5 })));
    let back = file::from_str(&file::to_string(&ProjectFile { project: p.clone(), ..f.clone() })).unwrap().project;
    assert_eq!(back, p);
    assert_eq!(back.clip(id).unwrap().1.blur_fill, Some(BlurFill { strength: 0.8, dim: 0.5, zoom: 1.5 }));
    let wild = file::to_string(&ProjectFile { project: p, ..f.clone() }).replace("zoom: 1.5", "zoom: 99.0");
    assert_eq!(file::from_str(&wild).unwrap().project.clip(id).unwrap().1.blur_fill.unwrap().zoom, BlurFill::MAX_ZOOM);
}

#[test]
fn version_19_file_migrates() {
    // Saved by the real v19 build (main at 2f6ee37): `void-bench effects`
    // look-shake (a keyed overlay, vignette and glow, shakes and a caption),
    // paths rewritten to `/clips/`.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v19.void");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    assert!(!f.project.shakes.is_empty());
    let clips = || f.project.tracks.iter().flat_map(|t| &t.clips);
    assert!(clips().any(|c| c.is_text()), "the caption survives");
    assert!(clips().all(|c| c.shape.is_none() && !c.is_shape()), "old projects have no shapes");
    assert!(f.project.shapes_at(Time::from_seconds(1.0)).is_empty(), "nothing is drawn");
    // Without shapes nothing new is written.
    let text = file::to_string(&f);
    assert!(!text.contains("shape") && !text.contains("Shape"));
    // With shapes: saved, loaded back exactly, clamped when hand-edited.
    let mut p = f.project.clone();
    let mut arrow = ShapeClip::new(ShapeKind::Arrow);
    arrow.style.both_ends = true;
    arrow.style.shadow = Some(ShapeShadow::default());
    arrow.anim_in = TextAnim { kind: AnimKind::Wipe, seconds: 0.7, ..TextAnim::NONE };
    let a = p.add_shape(arrow, Time::from_seconds(2.0), Time::from_seconds(3.0), 1);
    p.add_shape(ShapeClip::new(ShapeKind::Highlight), Time::from_seconds(1.0), Time::from_seconds(2.0), 1);
    let back = file::from_str(&file::to_string(&ProjectFile { project: p.clone(), ..f.clone() })).unwrap().project;
    assert_eq!(back, p);
    assert!(back.clip(a).unwrap().1.is_shape());
    assert_eq!(back.shapes_at(Time::from_seconds(2.5)).len(), 2);
    let wild = file::to_string(&ProjectFile { project: p, ..f.clone() })
        .replace("outline_width: 6.0", "outline_width: 9999.0");
    let loaded = file::from_str(&wild).unwrap().project;
    assert!(loaded.clip(a).unwrap().1.shape.as_ref().unwrap().style.outline_width <= void_core::ShapeStyle::MAX_WIDTH);
}

#[test]
fn version_20_file_migrates() {
    // Saved by the real v20 build (main at c4aae97): `void-bench shapes`
    // shapes-many-60, paths rewritten to `/clips/`.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v20.void");
    let raw = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    let clips = || f.project.tracks.iter().flat_map(|t| &t.clips);
    assert!(clips().any(|c| c.is_shape()), "the shapes survive");
    assert!(clips().all(|c| c.effects.is_empty()), "old clips have no effect stack");
    // Without the new features only the version line differs from what v20 wrote.
    let text = file::to_string(&f);
    let body = |s: &str| s.split_once("project: (").unwrap().1.split_once("\n  media: [").unwrap().0.to_string();
    assert_eq!(body(&text), body(&raw));

    // Every effect and option: saved and loaded back exactly.
    let video =
        clips().find(|c| matches!(c.stream, StreamRef::Video) && !c.is_shape() && !c.is_text()).map(|c| c.id).unwrap();
    let mut p = f.project.clone();
    for s in void_core::EFFECTS {
        assert!(p.edit_effects(&[video], &void_core::StackEdit::Add(s.id)));
    }
    let off = void_core::StackEdit::Enable { effect: "blur".into(), nth: 0, on: false };
    assert!(p.edit_effects(&[video], &off));
    let vignette = Vignette { size: 0.7, roundness: 1.0, color: [10, 20, 30], off: true, ..Default::default() };
    p.set_vignette(&[video], Some(vignette));
    p.set_glow(&[video], Some(Glow { tint: Some([1, 2, 3]), ..Default::default() }));
    p.set_color(
        &[video],
        Some(ColorGrade { brightness: 0.1, gamma: -0.2, hue: 30.0, mono: true, ..Default::default() }),
    );
    let saved = file::to_string(&ProjectFile { project: p.clone(), ..f.clone() });
    assert_eq!(file::from_str(&saved).unwrap().project, p);

    // An effect of a later build: the clip and the effect are kept, and saved again.
    let later = saved.replace("effect: \"grain\"", "effect: \"hologram\"");
    assert_ne!(later, saved);
    let q = file::from_str(&later).unwrap().project;
    let c = q.clip(video).unwrap().1;
    assert_eq!(c.effects.len(), void_core::EFFECTS.len());
    assert_eq!(c.effects[2].label(), "Unavailable effect");
    assert_eq!(c.effect_chain(Time::ZERO, q.frame_rate).unwrap().iter().count(), 2, "the others still draw");
    let again = file::to_string(&ProjectFile { project: q, ..f.clone() });
    assert!(again.contains("effect: \"hologram\""));
}

#[test]
fn version_21_file_migrates() {
    // Saved by the real v21 build (main at c6385f8, 1.1.0): `void-bench zoom`
    // zoom-text, paths rewritten to `/clips/`.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v21.void");
    let raw = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
    let f = file::load(&path).unwrap();
    assert_eq!(f.version, file::VERSION);
    assert!(!f.project.zooms.is_empty());
    assert!(f.project.zooms.iter().all(|z| !z.zoom_captions));
    // Without the new features only the version line differs from what v21 wrote.
    let text = file::to_string(&f);
    let body = |s: &str| s.split_once("project: (").unwrap().1.split_once("\n  media: [").unwrap().0.to_string();
    assert_eq!(body(&text), body(&raw));

    let mut p = f.project.clone();
    let z = ZoomBlock { zoom_captions: true, ..p.zooms[0].clone() };
    assert!(p.set_zoom(z.id, &z));
    let saved = file::to_string(&ProjectFile { project: p.clone(), ..f.clone() });
    assert_eq!(file::from_str(&saved).unwrap().project, p);
}

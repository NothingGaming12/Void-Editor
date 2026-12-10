//! `void-bench timeline <clips...> [--out DIR]`: projects that show every
//! kind of thing the timeline draws, for screenshots of the timeline's look
//! and for comparing its draw cost (docs/design-system.md, restyle slice 2).
//!
//! - `timeline-showcase.void`: about 2 minutes on four video and three audio
//!   tracks: cuts, transitions, fades, a sped-up, a reversed and a ramped
//!   clip, picture in picture, a still image (when one of the files is an
//!   image), titles, shapes and captions, sound effects with gain and fades,
//!   a muted track, zoom, blur (two sub-lanes) and shake blocks, named
//!   markers and an in/out range.
//! - `timeline-long.void`: 90 minutes of long-form footage cut every few
//!   seconds (hundreds of clips per track), with captions, zooms and
//!   markers: the zoomed-out view and the many-clips draw cost.
//! - `timeline-empty.void`: a new project with nothing on it (the empty state).

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use void_core::file;
use void_core::{
    BlurKind, BlurRegion, BlurShape, Edge, Project, ProjectFile, Rational, ShapeClip, ShapeKind, Source, SourceId,
    Speed, TextClip, Time, TrackKind, Transform, TransitionKind, VideoKind,
};

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

/// Places `len` seconds of `src` from `from` at `at` on video track `video_min` or above; returns the clip ids.
fn shot(p: &mut Project, src: SourceId, at: f64, from: f64, len: f64, video_min: usize) -> Vec<void_core::ClipId> {
    let ids = p.place_source_at(src, secs(at), video_min);
    for t in &mut p.tracks {
        for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
            c.source_in = secs(from);
            c.duration = secs(len);
        }
    }
    ids
}

fn write(p: Project, out: &Path, name: &str) -> Result<()> {
    let path = out.join(format!("{name}.void"));
    let mut f = ProjectFile::new(p);
    f.set_relative_paths(&path);
    file::write_atomic(&path, file::to_string(&f).as_bytes())?;
    let clips: usize = f.project.tracks.iter().map(|t| t.clips.len()).sum();
    println!(
        "wrote {} ({:.1} s, {} tracks, {clips} clips, {} zooms, {} blurs, {} shakes, {} markers)",
        path.display(),
        f.project.duration().as_seconds(),
        f.project.tracks.len(),
        f.project.zooms.len(),
        f.project.blurs.len(),
        f.project.shakes.len(),
        f.project.markers.len()
    );
    Ok(())
}

pub fn run(files: &[PathBuf], out: &Path) -> Result<()> {
    std::fs::create_dir_all(out)?;
    let sources: Vec<Source> = files.iter().map(|f| void_engine::probe_source(f)).collect::<Result<_>>()?;
    let is_still = |s: &Source| s.video.as_ref().is_some_and(|v| v.kind == VideoKind::Still);
    let footage: Vec<&Source> = sources.iter().filter(|s| !is_still(s) && s.video.is_some()).collect();
    anyhow::ensure!(!footage.is_empty(), "timeline needs at least one video clip");
    let still = sources.iter().find(|s| is_still(s));
    showcase(&footage, still, out).context("showcase")?;
    // The empty state: a new project with nothing on it.
    write(Project::new(Rational::new(60, 1), 1920, 1080), out, "timeline-empty")?;
    long(&footage, out).context("long")?;
    Ok(())
}

fn showcase(footage: &[&Source], still: Option<&Source>, out: &Path) -> Result<()> {
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let ids: Vec<SourceId> = footage.iter().map(|s| p.add_source((*s).clone())).collect();
    let room = |i: usize, len: f64| (footage[i].duration.as_seconds() - len - 2.0).max(0.5);
    // V1: shots back to back.
    let lengths = [6.0, 4.0, 7.5, 3.0, 5.0, 8.0, 2.5, 6.0, 4.5, 7.0, 5.5, 3.5, 6.5, 5.0, 4.0, 8.0, 6.0, 5.0];
    let mut at = 0.0;
    let mut v1 = vec![];
    for (i, len) in lengths.iter().enumerate() {
        let s = i % ids.len();
        let from = 2.0 + (i as f64 * 9.7) % room(s, *len);
        v1.push(shot(&mut p, ids[s], at, from, *len, 0)[0]);
        at += len;
    }
    // Transitions on some cuts, fades at both ends of the edit.
    for (n, i) in [2usize, 5, 9, 13].iter().enumerate() {
        p.add_transition(v1[*i], TransitionKind::ALL[n % TransitionKind::ALL.len()], secs(1.0), true);
    }
    p.set_edge_fade(v1[0], Edge::Start, secs(1.5), true);
    p.set_edge_fade(*v1.last().unwrap(), Edge::End, secs(2.0), true);
    p.set_speed(&[v1[3]], Speed::from_f64(2.0));
    p.set_speed(&[v1[11]], Speed::from_f64(0.5));
    p.set_reverse_only(&[v1[7]], true);
    {
        use void_core::{RampParams, RampPreset, ramp_window};
        let clip = p.clip(v1[15]).unwrap().1.clone();
        let mid = clip.start + Time(clip.duration.0 / 2);
        let frame = Time::from_frame(1, p.frame_rate);
        let (a, lo, hi) = ramp_window(&clip, RampPreset::SlowDip, mid, None, frame);
        let params = RampParams { target: Speed::from_f64(0.3), ..RampParams::preset(RampPreset::SlowDip) };
        let _ = p.add_ramp(v1[15], params, a, lo, hi);
    }
    // V2: picture in picture, a still.
    let pip_src = ids[(ids.len() > 1) as usize];
    for (at, len) in [(8.0, 12.0), (31.0, 9.0), (60.0, 14.0), (92.0, 10.0)] {
        let c = shot(&mut p, pip_src, at, 20.0 + at / 3.0, len, 1)[0];
        p.set_transform(c, Transform { x: 0.3, y: -0.28, scale: 0.36, opacity: 1.0 });
    }
    if let Some(still) = still {
        let id = p.add_source(still.clone());
        let c = p.place_source_at(id, secs(45.0), 1)[0];
        for t in &mut p.tracks {
            for cl in t.clips.iter_mut().filter(|cl| cl.id == c) {
                cl.duration = secs(8.0);
            }
        }
        p.set_transform(c, Transform { x: -0.3, y: 0.28, scale: 0.3, opacity: 1.0 });
    }
    // V3: titles and shapes.
    while p.tracks_of(TrackKind::Video).count() < 4 {
        p.add_track(TrackKind::Video);
    }
    for (i, (text, at, len)) in [
        ("Void Editor: the timeline", 1.0, 6.0),
        ("Round 2", 22.0, 4.0),
        ("Subscribe for more", 70.0, 7.0),
        ("GG", 101.0, 3.0),
    ]
    .iter()
    .enumerate()
    {
        let mut t = TextClip::new(*text);
        t.style.size = 90.0 - 10.0 * i as f32;
        let c = p.add_text(t, secs(*at), secs(*len), 2);
        p.set_fade(c, Edge::Start, secs(0.5));
        p.set_fade(c, Edge::End, secs(0.5));
    }
    for (kind, at, len) in [
        (ShapeKind::Arrow, 12.0, 5.0),
        (ShapeKind::Highlight, 40.0, 9.0),
        (ShapeKind::RoundedRect, 55.0, 6.0),
        (ShapeKind::Ellipse, 82.0, 8.0),
    ] {
        let mut s = ShapeClip::new(kind);
        (s.a, s.b) = ([0.2, 0.2], [0.6, 0.5]);
        p.add_shape(s, secs(at), secs(len), 2);
    }
    // V4: captions every couple of seconds.
    let words = ["so this is the plan", "we go left here", "watch the timer", "no way", "that was close", "okay"];
    let mut t = 3.0;
    let mut i = 0;
    while t < at - 3.0 {
        let c = TextClip::new(words[i % words.len()]);
        p.add_text(c, secs(t), secs(1.6 + (i % 3) as f64 * 0.4), 3);
        t += 2.4 + (i % 4) as f64 * 0.3;
        i += 1;
    }
    // A third audio track of sound effects: short pieces with gain and fades.
    let sfx_src = ids[ids.len() - 1];
    let audio_tracks = p.tracks_of(TrackKind::Audio).count();
    let sfx_track = p.add_track(TrackKind::Audio);
    for (n, at) in [5.0, 18.0, 27.5, 44.0, 63.0, 77.0, 96.0].iter().enumerate() {
        let placed = p.place_source_on(sfx_src, secs(*at), 3, audio_tracks);
        // Keep the audio piece only (the video goes elsewhere): delete the video half.
        let video: Vec<_> =
            placed.iter().copied().filter(|id| p.clip(*id).is_some_and(|(t, _)| t.kind == TrackKind::Video)).collect();
        p.delete(&video);
        for t in &mut p.tracks {
            for c in t.clips.iter_mut().filter(|c| placed.contains(&c.id)) {
                c.source_in = secs(5.0 + n as f64 * 3.0);
                c.duration = secs(1.5 + (n % 3) as f64);
                c.link = None;
            }
        }
        let audio: Vec<_> = placed.iter().copied().filter(|id| !video.contains(id)).collect();
        p.set_clip_gain(&audio, [-6.0, 3.0, 0.0][n % 3]);
        for id in audio {
            p.set_fade(id, Edge::Start, secs(0.3));
            p.set_fade(id, Edge::End, secs(0.6));
        }
    }
    let _ = sfx_track;
    // Mute the second audio track (the dual-audio file's microphone, say).
    let a2 = p.tracks_of(TrackKind::Audio).nth(1).map(|t| t.id);
    if let Some(a2) = a2 {
        p.set_track_mute(a2, true);
    }
    let a1 = p.tracks_of(TrackKind::Audio).next().map(|t| t.id);
    if let Some(a1) = a1 {
        p.set_track_volume(a1, -3.0);
    }
    // Blocks.
    for (at, len, amount) in [(4.0, 6.0, 1.5), (24.0, 4.0, 2.0), (48.0, 10.0, 1.3), (85.0, 7.0, 1.8)] {
        if let Some(z) = p.add_zoom(secs(at), secs(len))
            && let Some(mut b) = p.zooms.iter().find(|b| b.id == z).cloned()
        {
            b.amount = amount;
            p.set_zoom(z, &b);
        }
    }
    for (at, len, lane, kind, regions) in [
        (10.0, 8.0, 0, BlurKind::Gaussian, 1),
        (14.0, 6.0, 1, BlurKind::Mosaic, 2),
        (52.0, 12.0, 0, BlurKind::BlackBox, 1),
        (88.0, 5.0, 1, BlurKind::Gaussian, 3),
    ] {
        if let Some(id) = p.add_blur(secs(at), secs(len))
            && let Some(mut b) = p.blurs.iter().find(|b| b.id == id).cloned()
        {
            b.kind = kind;
            b.lane = lane;
            b.regions = (0..regions).map(|_| BlurRegion::centred(BlurShape::Rectangle)).collect();
            p.set_blur(id, &b);
        }
    }
    for (at, len) in [(23.0, 1.5), (66.0, 2.0), (99.0, 1.0)] {
        p.add_shake(secs(at), secs(len));
    }
    for (at, name) in [(0.0, "Intro"), (21.5, "Round 2"), (36.0, ""), (58.0, "Clutch"), (80.0, "Outro"), (81.5, "")] {
        p.add_marker(secs(at), name);
    }
    p.in_point = Some(secs(30.0));
    p.out_point = Some(secs(42.0));
    write(p, out, "timeline-showcase")
}

fn long(footage: &[&Source], out: &Path) -> Result<()> {
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let ids: Vec<SourceId> = footage.iter().map(|s| p.add_source((*s).clone())).collect();
    let total = 90.0 * 60.0;
    let mut at = 0.0;
    let mut i = 0usize;
    while at < total {
        let s = i % ids.len();
        let len = 3.0 + (i % 7) as f64 * 1.3;
        let room = (footage[s].duration.as_seconds() - len - 2.0).max(0.5);
        shot(&mut p, ids[s], at, 1.0 + (i as f64 * 5.3) % room, len, 0);
        at += len;
        i += 1;
    }
    p.add_track(TrackKind::Video);
    let mut t = 2.0;
    let mut n = 0;
    while t < total {
        p.add_text(TextClip::new(format!("caption {n}")), secs(t), secs(1.8), 1);
        t += 6.0;
        n += 1;
    }
    let mut t = 10.0;
    while t < total {
        p.add_zoom(secs(t), secs(4.0));
        t += 45.0;
    }
    let mut t = 0.0;
    let mut n = 1;
    while t < total {
        p.add_marker(secs(t), &format!("Part {n}"));
        t += 300.0;
        n += 1;
    }
    write(p, out, "timeline-long")
}

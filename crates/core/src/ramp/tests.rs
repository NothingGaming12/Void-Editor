use super::*;
use crate::project::TrackKind;
use crate::project::tests::src;
use crate::{Edge, TextClip};

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

/// Two back-to-back 10 s clips of a 30 s source (video + 2 linked audio
/// streams) at `fps`, plus a marker at 15 s. Returns (project, first video clip).
fn project(fps: i64) -> (Project, ClipId) {
    let mut p = Project::new(Rational::new(fps, 1), 1920, 1080);
    let s = p.add_source(src(2, 30.0));
    let ids = p.place_source(s, Time::ZERO);
    p.append_source(s);
    for t in &mut p.tracks {
        t.clips[0].duration = secs(10.0);
        t.clips[1].start = secs(10.0);
        t.clips[1].source_in = secs(10.0);
        t.clips[1].duration = secs(10.0);
    }
    p.add_marker(secs(15.0), "later");
    (p, ids[0])
}

fn pieces(p: &Project, kind: TrackKind) -> Vec<Clip> {
    p.tracks_of(kind).next().unwrap().clips.iter().filter(|c| c.ramp.is_some()).cloned().collect()
}

fn check_run(p: &Project, id: RampId) {
    for (_, v) in p.ramp_pieces(id) {
        assert!(v.len() >= 2);
        for w in v.windows(2) {
            assert!(Project::continues(w[0], w[1]), "{:?} -> {:?}", w[0], w[1]);
        }
    }
}

#[test]
fn pieces_are_about_fifty_ms_and_follow_the_curve() {
    let p = RampParams::preset(RampPreset::SlowDip);
    for (fps, step) in [(60, 3), (120, 6), (30, 2)] {
        let pcs = p.pieces(Speed::NORMAL, Rational::new(fps, 1), 1.0);
        let frames: i64 = pcs.iter().map(|x| x.0).sum();
        assert_eq!(frames, ((0.3 + 0.8 + 0.3) * fps as f64).round() as i64);
        let ease: Vec<_> = pcs.iter().take_while(|x| x.1 != p.target).collect();
        assert!(ease.iter().all(|x| x.0 >= step - 1 && x.0 <= step + 1), "{fps}: {ease:?}");
        // Monotonic down, held, monotonic back up.
        let s: Vec<f64> = pcs.iter().map(|x| x.1.as_f64()).collect();
        let lowest = s.iter().cloned().fold(f64::MAX, f64::min);
        let i = s.iter().position(|&x| x == lowest).unwrap();
        assert!(s[..=i].windows(2).all(|w| w[1] <= w[0]) && s[i..].windows(2).all(|w| w[1] >= w[0]));
        assert!((lowest - 0.3).abs() < 1e-9);
        assert!(s[0] < 1.0 && s[0] > 0.9, "the first step is small: {}", s[0]);
    }
    // Hit-slow snaps: the first piece is already at the target.
    let h = RampParams::preset(RampPreset::HitSlow).pieces(Speed::NORMAL, Rational::new(60, 1), 1.0);
    assert_eq!(h[0].1, Speed::from_f64(0.2));
    // The drawn curve matches the pieces' ends.
    assert_eq!(p.speed_at(Speed::NORMAL, 0.0), 1.0);
    assert!((p.speed_at(Speed::NORMAL, 0.7) - 0.3).abs() < 1e-9);
    assert_eq!(p.speed_at(Speed::NORMAL, 99.0), 1.0);
}

#[test]
fn a_dip_slows_the_middle_keeps_the_source_range_and_ripples() {
    let (mut p, v) = project(60);
    let c = p.clip(v).unwrap().1.clone();
    let (a, lo, hi) = ramp_window(&c, RampPreset::SlowDip, secs(5.0), None, secs(1.0 / 60.0));
    assert_eq!((a, lo, hi), (secs(5.0), Time::ZERO, secs(10.0)));
    let id = p.add_ramp(v, RampParams::preset(RampPreset::SlowDip), a, lo, hi).unwrap();
    check_run(&p, id);
    let vs = pieces(&p, TrackKind::Video);
    assert_eq!(vs[0].id, v, "the first piece keeps the clip's id");
    assert_eq!(vs[0].source_in, Time::ZERO);
    let end_src = vs.last().unwrap().source_end();
    assert!((end_src - secs(10.0)).0.abs() <= Time::from_frame(1, Rational::new(60, 1)).0, "{end_src}");
    // Every audio stream has the same cuts, each piece linked to its picture.
    for t in p.tracks_of(TrackKind::Audio) {
        let a: Vec<_> = t.clips.iter().filter(|c| c.ramp == Some(id)).collect();
        assert_eq!(
            a.iter().map(|c| (c.start, c.speed, c.source_in)).collect::<Vec<_>>(),
            vs.iter().map(|c| (c.start, c.speed, c.source_in)).collect::<Vec<_>>()
        );
        assert!(a.iter().zip(&vs).all(|(x, y)| x.link == y.link && x.link.is_some()));
    }
    // Whole frames, the slowest piece around the playhead, normal at both ends.
    let frame = Time::from_frame(1, p.frame_rate);
    assert!(vs.iter().all(|c| c.start.0 % frame.0 == 0 || c.start == Time::ZERO));
    assert_eq!(vs[0].speed, Speed::NORMAL);
    assert_eq!(vs.last().unwrap().speed, Speed::NORMAL);
    let slow = vs.iter().find(|c| c.speed == Speed::from_f64(0.3)).unwrap();
    let slow_src = slow.source_time(slow.start + Time(slow.duration.0 / 2));
    assert!((slow_src - secs(5.0)).as_seconds().abs() < 0.05, "centred on the anchor: {slow_src}");
    // Longer by (timeline − source) of the shape, ±a frame; the rest moved.
    let grow = p.tracks_of(TrackKind::Video).next().unwrap().clips[vs.len()].start - secs(10.0);
    let shape = RampParams::preset(RampPreset::SlowDip);
    let expect = shape.shape_seconds(Speed::NORMAL) - shape.anchor_and_span(Speed::NORMAL).1;
    assert!((grow.as_seconds() - expect).abs() < 1.5 / 60.0, "{} vs {expect}", grow.as_seconds());
    assert_eq!(p.markers[0].time, secs(15.0) + grow, "markers ripple with the clips");
    // Remove puts back the original layout exactly.
    assert!(p.remove_ramp(id));
    let (orig, _) = project(60);
    assert_eq!(p.tracks, orig.tracks);
    assert_eq!(p.markers[0].time, secs(15.0));
    assert!(p.ramps.is_empty());
}

#[test]
fn speed_up_shortens_and_edits_regenerate() {
    let (mut p, v) = project(120);
    let id = p.add_ramp(v, RampParams::preset(RampPreset::SpeedUp), secs(5.0), Time::ZERO, secs(10.0)).unwrap();
    check_run(&p, id);
    let after = p.tracks_of(TrackKind::Video).next().unwrap().clips.iter().find(|c| c.ramp.is_none()).unwrap().start;
    assert!(after < secs(10.0) - secs(0.5));
    assert_eq!(p.ramp(id).unwrap().peak(), Speed::from_f64(3.0));
    assert_eq!(p.play_speed(p.clip(v).unwrap().1), Speed::from_f64(3.0), "pieces play as the peak");
    // Editing: a lower target, then a slower base; still one run.
    let params = RampParams { target: Speed::from_f64(2.0), ..p.ramp(id).unwrap().params };
    p.set_ramp(id, params).unwrap();
    check_run(&p, id);
    assert_eq!(p.ramp(id).unwrap().params.target, Speed::from_f64(2.0));
    p.set_ramp_base(id, Speed::from_f64(0.5)).unwrap();
    check_run(&p, id);
    let vs = pieces(&p, TrackKind::Video);
    assert_eq!(vs[0].speed, Speed::from_f64(0.5));
    // Removing returns one clip at the new base speed playing the same range.
    assert!(p.remove_ramp(id));
    let c = p.clip(v).unwrap().1.clone();
    assert_eq!((c.speed, c.source_in, c.ramp), (Speed::from_f64(0.5), Time::ZERO, None));
    assert!((c.duration.as_seconds() - 20.0).abs() < 1.0 / 120.0);
}

#[test]
fn ease_in_ends_slow_and_ease_out_starts_slow() {
    let (mut p, v) = project(60);
    let c = p.clip(v).unwrap().1.clone();
    let f = secs(1.0 / 60.0);
    let (a, lo, hi) = ramp_window(&c, RampPreset::EaseIn, secs(3.0), None, f);
    assert_eq!(a, secs(10.0));
    p.add_ramp(v, RampParams::preset(RampPreset::EaseIn), a, lo, hi).unwrap();
    let vs = pieces(&p, TrackKind::Video);
    assert_eq!(vs.last().unwrap().speed, Speed::from_f64(0.3));
    assert_eq!(vs[0].speed, Speed::NORMAL);
    let (mut p, v) = project(60);
    let (a, lo, hi) = ramp_window(&c, RampPreset::EaseOut, secs(3.0), None, f);
    assert_eq!(a, Time::ZERO);
    p.add_ramp(v, RampParams::preset(RampPreset::EaseOut), a, lo, hi).unwrap();
    let vs = pieces(&p, TrackKind::Video);
    assert_eq!(vs[0].speed, Speed::from_f64(0.3));
    assert_eq!(vs.last().unwrap().speed, Speed::NORMAL);
}

#[test]
fn the_window_follows_the_marks_and_shortens_a_shape_that_does_not_fit() {
    let (mut p, v) = project(60);
    let c = p.clip(v).unwrap().1.clone();
    let f = secs(1.0 / 60.0);
    // Marks on the clip: the dip is centred in them and stays inside.
    let (a, lo, hi) = ramp_window(&c, RampPreset::SlowDip, secs(9.0), Some((secs(2.0), secs(3.0))), f);
    assert_eq!((a, lo, hi), (secs(2.5), secs(2.0), secs(3.0)));
    assert_eq!(ramp_window(&c, RampPreset::HitSlow, secs(9.0), Some((secs(2.0), secs(3.0))), f).0, secs(2.0));
    assert_eq!(ramp_window(&c, RampPreset::EaseIn, secs(0.0), Some((secs(2.0), secs(3.0))), f).0, secs(3.0));
    // Marks covering the whole clip (or off it) mean the clip.
    assert_eq!(ramp_window(&c, RampPreset::SlowDip, secs(4.0), Some((secs(0.0), secs(20.0))), f).1, Time::ZERO);
    assert_eq!(ramp_window(&c, RampPreset::SlowDip, secs(15.0), None, f).0, secs(5.0), "playhead off the clip");
    let id = p.add_ramp(v, RampParams::preset(RampPreset::SlowDip), a, lo, hi).unwrap();
    let vs = pieces(&p, TrackKind::Video);
    let ramped: Vec<_> = vs.iter().filter(|c| c.speed != Speed::NORMAL).collect();
    let (first, last) = (ramped[0].source_in, ramped.last().unwrap().source_end());
    assert!(first >= secs(2.0) - f && last <= secs(3.0) + f, "{first} .. {last}");
    assert!(ramped.iter().any(|c| c.speed == Speed::from_f64(0.3)), "shortened, still reaches the target");
    check_run(&p, id);
}

#[test]
fn reversed_clips_ramp_down_their_range() {
    let (mut p, v) = project(60);
    assert!(p.set_reverse(&[v], true));
    let id = p.add_ramp(v, RampParams::preset(RampPreset::SlowDip), secs(5.0), Time::ZERO, secs(10.0)).unwrap();
    check_run(&p, id);
    let vs = pieces(&p, TrackKind::Video);
    assert!(vs.iter().all(|c| c.reverse));
    assert!((vs[0].source_end() - secs(10.0)).0.abs() <= secs(1.0 / 60.0).0, "plays from the top");
    assert!(vs.windows(2).all(|w| w[1].source_in < w[0].source_in));
    assert!(p.remove_ramp(id));
    let c = p.clip(v).unwrap().1.clone();
    assert!(c.reverse && c.speed == Speed::NORMAL);
    assert!((c.source_end() - secs(10.0)).0.abs() <= secs(1.0 / 60.0).0);
}

#[test]
fn edits_that_break_the_run_dissolve_the_ramp() {
    let (base, v) = project(60);
    let mut p = base.clone();
    let id = p.add_ramp(v, RampParams::preset(RampPreset::SlowDip), secs(5.0), Time::ZERO, secs(10.0)).unwrap();
    let ramped = p.clone();
    // A split inside a piece keeps the run (the halves continue each other).
    let mid = pieces(&p, TrackKind::Video)[3].clone();
    p.split(&[mid.id], mid.start + Time(mid.duration.0 / 2));
    assert!(p.ramp(id).is_some());
    check_run(&p, id);
    // Outer trims keep it too.
    let first = pieces(&p, TrackKind::Video)[0].clone();
    p.trim(first.id, Edge::Start, secs(1.0), false);
    assert!(p.ramp(id).is_some());
    // Trimming an inner edge opens a gap: dissolved, speeds kept.
    let mut q = ramped.clone();
    let inner = pieces(&q, TrackKind::Video)[4].clone();
    q.trim(inner.id, Edge::End, inner.end() - secs(1.0 / 60.0), false);
    assert!(q.ramp(id).is_none() && q.ramps.is_empty());
    assert!(q.tracks.iter().flat_map(|t| &t.clips).all(|c| c.ramp.is_none()));
    assert!(q.tracks.iter().flat_map(|t| &t.clips).any(|c| c.speed == Speed::from_f64(0.3)));
    // Deleting a piece dissolves it as well.
    let mut q = ramped.clone();
    let inner = pieces(&q, TrackKind::Video)[4].id;
    let all = q.with_links(&[inner]);
    q.delete(&all);
    assert!(q.ramps.is_empty());
    // with_ramps selects the whole ramp on every track.
    assert_eq!(
        ramped.with_ramps(&[v]).len(),
        ramped.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.ramp.is_some()).count()
    );
}

#[test]
fn outer_fades_and_transitions_stay_on_the_outer_pieces() {
    let (mut p, v) = project(60);
    let next = p.tracks_of(TrackKind::Video).next().unwrap().clips[1].id;
    p.add_transition(next, crate::TransitionKind::CrossDissolve, secs(0.5), true);
    for id in p.with_links(&[v]) {
        let c = p.clip_mut(id).unwrap();
        c.fade_in = secs(0.5);
    }
    let id = p.add_ramp(v, RampParams::preset(RampPreset::SlowDip), secs(5.0), Time::ZERO, secs(10.0)).unwrap();
    let vs = pieces(&p, TrackKind::Video);
    assert_eq!(vs[0].fade_in, secs(0.5));
    assert!(vs[1..].iter().all(|c| c.fade_in == Time::ZERO && c.transition_in.is_none()));
    let after = p.tracks_of(TrackKind::Video).next().unwrap().clips[vs.len()].clone();
    assert!(after.transition_in.is_some(), "the transition after the ramp is kept");
    check_run(&p, id);
}

#[test]
fn ramps_are_refused_where_they_cannot_go() {
    let (mut p, v) = project(60);
    let f = secs(1.0 / 60.0);
    // Linked clips trimmed differently.
    let mut q = p.clone();
    let audio = q.with_links(&[v]).into_iter().find(|&id| id != v).unwrap();
    q.clip_mut(audio).unwrap().duration = secs(9.0);
    assert_eq!(q.add_ramp(v, RampParams::default(), secs(5.0), Time::ZERO, secs(9.0)), Err(RampError::LinksDiffer));
    // Target equal to the base: nothing to do.
    let same = RampParams { target: Speed::NORMAL, ..RampParams::default() };
    assert_eq!(p.add_ramp(v, same, secs(5.0), Time::ZERO, secs(10.0)), Err(RampError::TooShort));
    // A one-frame window can't hold a ramp.
    assert_eq!(p.add_ramp(v, RampParams::default(), secs(5.0), secs(5.0), secs(5.0) + f), Err(RampError::TooShort));
    // Text has no speed.
    let t = p.add_text(TextClip::default(), secs(0.0), secs(2.0), 1);
    assert_eq!(p.add_ramp(t, RampParams::default(), secs(1.0), Time::ZERO, secs(2.0)), Err(RampError::NoSpeed));
    assert!(p.ramps.is_empty());
}

#[test]
fn a_new_ramp_on_a_ramped_clip_replaces_it() {
    let (mut p, v) = project(60);
    let a = p.add_ramp(v, RampParams::preset(RampPreset::SlowDip), secs(5.0), Time::ZERO, secs(10.0)).unwrap();
    let b = p.add_ramp(v, RampParams::preset(RampPreset::SpeedUp), secs(5.0), Time::ZERO, secs(10.0)).unwrap();
    assert_ne!(a, b);
    assert_eq!(p.ramps.len(), 1);
    assert_eq!(p.ramps[0].params.preset, RampPreset::SpeedUp);
    check_run(&p, b);
    assert!(p.ramp_of(v).is_some_and(|r| r.id == b));
}

#[test]
fn reversing_a_ramp_turns_it_round_whole() {
    let (mut p, v) = project(60);
    let id = p.add_ramp(v, RampParams::preset(RampPreset::SlowDip), secs(5.0), Time::ZERO, secs(10.0)).unwrap();
    let audio = pieces(&p, TrackKind::Audio)[3].id;
    assert!(p.set_reverse(&[audio], true), "any piece reverses the whole ramp");
    let id2 = p.ramp_of(v).unwrap().id;
    assert_eq!(id2, id, "the same ramp");
    check_run(&p, id);
    assert!(p.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.ramp == Some(id)).all(|c| c.reverse));
    // The slow part stays on the same source moment.
    let slow = pieces(&p, TrackKind::Video).into_iter().find(|c| c.speed == Speed::from_f64(0.3)).unwrap();
    let mid = slow.source_time(slow.start + Time(slow.duration.0 / 2));
    assert!((mid - secs(5.0)).as_seconds().abs() < 0.05, "{mid}");
    assert!(p.set_reverse(&[v], false));
    check_run(&p, id);
    assert!(p.tracks.iter().flat_map(|t| &t.clips).all(|c| !c.reverse));
}

#[test]
fn every_piece_of_a_ramp_keeps_the_colour_grade_and_removing_it_restores_it() {
    let (mut p, v) = project(60);
    let grade = crate::ColorGrade { exposure: 0.4, contrast: 0.2, ..Default::default() };
    assert!(p.set_color(&[v], Some(grade)));
    let c = p.clip(v).unwrap().1.clone();
    let (a, lo, hi) = ramp_window(&c, RampPreset::SlowDip, secs(5.0), None, secs(1.0 / 60.0));
    let id = p.add_ramp(v, RampParams::preset(RampPreset::SlowDip), a, lo, hi).unwrap();
    let vs = pieces(&p, TrackKind::Video);
    assert!(vs.len() > 3 && vs.iter().all(|c| c.color == Some(grade)), "the grade rides on every piece");
    // Grading the whole ramp afterwards reaches every piece.
    let ids: Vec<_> = vs.iter().map(|c| c.id).collect();
    let other = crate::ColorGrade { saturation: 0.5, ..Default::default() };
    assert!(p.set_color(&ids, Some(other)));
    assert!(pieces(&p, TrackKind::Video).iter().all(|c| c.color == Some(other)));
    // Removing the ramp merges the pieces back into one clip with the grade.
    assert!(p.remove_ramp(id));
    let merged = p.clip(v).unwrap().1;
    assert_eq!(merged.color, Some(other));
}

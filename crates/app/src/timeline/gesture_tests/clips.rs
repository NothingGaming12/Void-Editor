//! Clip gestures: select, move, trim, fades, transitions, track headers.

use super::*;

#[test]
fn transitions_select_resize_and_leave_the_cut_trimmable() {
    // The box is a band along the bottom of the row (V1: y 113..137).
    const BAND_Y: f32 = 125.0;
    let secs = Time::from_seconds;
    let mut h = Harness::new();
    let v1: Vec<ClipId> = h.project.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
    let ids = h.project.add_transition(v1[1], void_core::TransitionKind::CrossDissolve, secs(1.0), true);
    assert_eq!(ids.len(), 2, "the picture's transition and the linked audio's crossfade");
    h.player.set_project(std::sync::Arc::new(h.project.clone()));
    let lengths =
        |h: &Harness| h.project.transitions().iter().map(|t| t.transition.duration.as_seconds()).collect::<Vec<_>>();

    // A click in the box selects it with its linked crossfade; Alt, it alone.
    h.click(pos(10.0, BAND_Y), egui::Modifiers::NONE);
    assert_eq!(h.selection, ids.iter().copied().collect());
    h.click(pos(10.0, BAND_Y), egui::Modifiers::ALT);
    assert_eq!(h.selection, [ids[0]].into_iter().collect());
    // Outside the band the click is on the clip as before.
    h.click(pos(10.2, V1_Y), egui::Modifiers::NONE);
    assert!(h.selection.contains(&v1[1]) && !h.selection.contains(&ids[0]));

    // Drag the right end out to 12 s: 2 s each side of the cut, on both.
    let a = h.drag(pos(10.5, BAND_Y) - Vec2::new(2.0, 0.0), pos(12.0, BAND_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Transition length");
    assert_eq!(lengths(&h), vec![4.0, 4.0]);
    assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)], "the clips don't move");
    // Drag the left end in to a quarter second before the cut.
    let a = h.drag(pos(8.0, BAND_Y) + Vec2::new(2.0, 0.0), pos(9.75, BAND_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Transition length");
    assert_eq!(lengths(&h), vec![0.5, 0.5]);
    // Past what the clips have room for: stops at the limit (10 s clips).
    let a = h.drag(pos(10.25, BAND_Y) - Vec2::new(2.0, 0.0), pos(22.0, BAND_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Transition length");
    assert_eq!(lengths(&h), vec![void_core::MAX_TRANSITION_SECONDS; 2]);
    h.project.set_transition(&ids, void_core::TransitionKind::CrossDissolve, secs(1.0));

    // Above the band the cut still trims; opening a gap drops the transition.
    let a = h.drag(pos(10.0, V1_Y) - Vec2::new(3.0, 0.0), pos(8.0, V1_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Trim");
    assert_eq!(h.v1(), vec![(0.0, 8.0), (10.0, 10.0)]);
    assert!(h.project.transitions().is_empty());
}

#[test]
fn fades_from_black_resize_with_snapping_and_the_cut_stays_trimmable() {
    const BAND_Y: f32 = 125.0;
    let secs = Time::from_seconds;
    let mut h = Harness::new();
    let v1: Vec<ClipId> = h.project.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
    let audio = h.project.with_links(&[v1[0]]).into_iter().find(|&id| id != v1[0]).unwrap();
    // The cut between the clips has no free edge; the outer ones do.
    assert!(!h.project.set_edge_fade(v1[1], Edge::Start, secs(1.0), true));
    assert!(h.project.set_edge_fade(v1[0], Edge::Start, secs(1.0), true));
    assert!(h.project.set_edge_fade(v1[1], Edge::End, secs(1.0), true));
    h.player.set_project(std::sync::Arc::new(h.project.clone()));
    let fade_in = |h: &Harness| h.project.clip(v1[0]).unwrap().1.fade_in.as_seconds();

    // Drag the inner end of the fade-in box from 1 s to 3.5 s (nothing to snap to there).
    let a = h.drag(pos(1.0, BAND_Y) - Vec2::new(2.0, 0.0), pos(3.5, BAND_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Fade length");
    assert!((fade_in(&h) - 3.5).abs() < 0.02, "{}", fade_in(&h));
    assert_eq!(h.project.clip(audio).unwrap().1.fade_in, h.project.clip(v1[0]).unwrap().1.fade_in, "audio follows");
    assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)], "the clips don't move");
    // The playhead is a snap point: the fade-out's inner end dragged to 15.1 s lands on 15 s.
    h.player.seek(secs(15.0));
    let a = h.drag(pos(19.0, BAND_Y) + Vec2::new(2.0, 0.0), pos(15.1, BAND_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Fade length");
    let out = h.project.clip(v1[1]).unwrap().1.fade_out.as_seconds();
    assert!((out - 5.0).abs() < 0.02, "snapped to the playhead: {out}");
    // Past the clip's length it stops at what the clip has room for.
    let a = h.drag(pos(15.0, BAND_Y) - Vec2::new(2.0, 0.0), pos(5.0, BAND_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Fade length");
    assert!((h.project.clip(v1[1]).unwrap().1.fade_out.as_seconds() - 10.0).abs() < 0.02);
    // Above the band the clip's start still trims, and the box doesn't block the clip body.
    h.click(pos(5.0, V1_Y), egui::Modifiers::NONE);
    assert!(h.selection.contains(&v1[0]));
    // Resizing never touches the transitions or the clips of other tracks.
    assert!(h.project.transitions().is_empty());
}

#[test]
fn a_click_selects_the_whole_ramp_and_its_inner_cuts_do_not_trim() {
    let mut h = Harness::new();
    let v1: Vec<ClipId> = h.project.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
    let params = void_core::RampParams {
        ramp_seconds: 1.0,
        hold_seconds: 2.0,
        target: void_core::Speed::from_f64(0.5),
        ..void_core::RampParams::preset(void_core::RampPreset::SlowDip)
    };
    let id = h.project.add_ramp(v1[0], params, Time::from_seconds(5.0), Time::ZERO, Time::from_seconds(10.0)).unwrap();
    h.player.set_project(std::sync::Arc::new(h.project.clone()));
    let all: BTreeSet<ClipId> = h.project.ramp_pieces(id).iter().flat_map(|(_, v)| v.iter().map(|c| c.id)).collect();
    assert!(all.len() > 20, "pieces on V1 and A1");
    let hold = h.project.tracks[0].clips.iter().find(|c| c.speed == params.target).unwrap().clone();
    let (h0, h1) = (hold.start.as_seconds() as f32, hold.end().as_seconds() as f32);
    // A click in the hold selects every piece of the ramp, picture and sound.
    h.click(pos((h0 + h1) / 2.0, V1_Y), egui::Modifiers::NONE);
    assert_eq!(h.selection, all);
    // The hold's edges are cuts inside the ramp: dragging there is no trim.
    let a = h.drag(pos(h1, V1_Y), pos(h1 - 0.5, V1_Y), egui::Modifiers::NONE);
    assert_ne!(h.apply(a), "Trim");
    assert!(h.project.ramp(id).is_some(), "the ramp is still whole");
    // The ramp's outer end still trims, and the ramp stays.
    let end = h.project.ramp_pieces(id)[0].1.last().unwrap().end().as_seconds() as f32;
    let a = h.drag(pos(end, V1_Y), pos(end - 1.0, V1_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Trim");
    assert!(h.project.ramp(id).is_some());
}

#[test]
fn transition_ends_snap_to_edit_points() {
    const BAND_Y: f32 = 125.0;
    let secs = Time::from_seconds;
    let mut h = Harness::new();
    let v1: Vec<ClipId> = h.project.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
    let ids = h.project.add_transition(v1[1], void_core::TransitionKind::CrossDissolve, secs(1.0), true);
    h.player.set_project(std::sync::Arc::new(h.project.clone()));
    let length = |h: &Harness| h.project.transition(ids[0]).unwrap().transition.duration.as_seconds();
    // The playhead at 7 s is 3 s from the cut: the right end dragged to 13.04 s snaps
    // the half to exactly 3 s (6 s in all).
    h.player.seek(secs(7.0));
    let a = h.drag(pos(10.5, BAND_Y) - Vec2::new(2.0, 0.0), pos(13.04, BAND_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Transition length");
    assert!((length(&h) - 6.0).abs() < 0.001, "{}", length(&h));
    // Away from any edit point the length follows the pointer to the frame.
    let a = h.drag(pos(13.0, BAND_Y) - Vec2::new(2.0, 0.0), pos(14.3, BAND_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Transition length");
    assert!((length(&h) - 8.6).abs() < 0.001, "{}", length(&h));
}

#[test]
fn drag_end_edge_trims() {
    let mut h = Harness::new();
    let a = h.drag(pos(10.0, V1_Y) - Vec2::new(3.0, 0.0), pos(8.0, V1_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Trim");
    assert_eq!(h.v1(), vec![(0.0, 8.0), (10.0, 10.0)]);
}

#[test]
fn ctrl_drag_edge_ripple_trims() {
    let mut h = Harness::new();
    let a = h.drag(pos(10.0, V1_Y) - Vec2::new(3.0, 0.0), pos(8.0, V1_Y), egui::Modifiers::COMMAND);
    assert_eq!(h.apply(a), "Ripple trim");
    assert_eq!(h.v1(), vec![(0.0, 8.0), (8.0, 10.0)]);
}

#[test]
fn drag_body_moves_and_snaps() {
    let mut h = Harness::new();
    // Move clip 2 right by ~2 s.
    let a = h.drag(pos(15.0, V1_Y), pos(17.0, V1_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Move");
    assert_eq!(h.v1(), vec![(0.0, 10.0), (12.0, 10.0)]);
    // Drag it back to within a few px of clip 1's end: snaps exactly onto it.
    let a = h.drag(pos(15.0, V1_Y), pos(13.0 + 0.06, V1_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Move");
    assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)]);
}

#[test]
fn a_move_into_a_flush_neighbour_stays_put() {
    // Clip 1 already touches clip 2: the move clamps to where it is, so
    // nothing is committed (was: refused and snapped back).
    let mut h = Harness::new();
    let a = h.drag(pos(5.0, V1_Y), pos(7.0, V1_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "none");
    assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)]);
}

#[test]
fn drag_up_moves_to_new_track() {
    let mut h = Harness::new();
    // Drop over the zoom lane (above V1): one track up → V2 is created.
    let a = h.drag(pos(5.0, V1_Y), pos(5.0, 35.0), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Move");
    assert_eq!(h.project.tracks_of(TrackKind::Video).count(), 2);
    assert_eq!(h.v1(), vec![(10.0, 10.0)]);
}

// A1 row: 110..154. Audio clip top = 111; fade handles sit ~4 px below it.
const A1_HANDLE_Y: f32 = 141.0;

#[test]
fn drag_fade_handle_sets_fade_on_that_clip() {
    let mut h = Harness::new();
    let audio_clip = h.project.tracks_of(TrackKind::Audio).next().unwrap().clips[1].id;
    let a = h.drag(Pos2::new(x_at(10.0) + FADE_HANDLE, A1_HANDLE_Y), pos(12.0, A1_HANDLE_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Fade");
    let c = h.project.clip(audio_clip).unwrap().1;
    assert!((c.fade_in.as_seconds() - 2.0).abs() < 0.05, "fade-in {}", c.fade_in);
    assert_eq!(c.start, Time::from_seconds(10.0), "clip didn't move");
    let video = h.project.tracks_of(TrackKind::Video).next().unwrap().clips[1].clone();
    assert_eq!(video.fade_in, Time::ZERO, "linked video untouched");
}

#[test]
fn header_mute_toggle() {
    let mut h = Harness::new();
    // A1 header: M button at x 10..30, y 156..172.
    h.click(Pos2::new(20.0, 164.0), egui::Modifiers::NONE);
    let a1 = h.project.tracks_of(TrackKind::Audio).next().unwrap().id;
    assert!(h.project.track(a1).unwrap().mute, "track muted");
}

#[test]
fn clicks_select_and_seek() {
    let mut h = Harness::new();
    h.click(pos(5.0, V1_Y), egui::Modifiers::NONE);
    assert_eq!(h.selection.len(), 2, "clip + its linked audio");
    h.click(pos(15.0, V1_Y), egui::Modifiers::SHIFT);
    assert_eq!(h.selection.len(), 4, "shift-click adds the second pair");
    h.click(pos(5.0, V1_Y), egui::Modifiers::ALT);
    assert_eq!(h.selection.len(), 1, "Alt-click selects just that clip");
    // Click on empty lane space (below the tracks): deselects and moves the playhead.
    h.click(pos(4.0, 228.0), egui::Modifiers::NONE);
    assert!(h.selection.is_empty());
    assert!((h.player.position().as_seconds() - 4.0).abs() < 0.05, "playhead at {}", h.player.position());
}

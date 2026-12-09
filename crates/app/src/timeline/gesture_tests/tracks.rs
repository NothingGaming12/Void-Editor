//! Moving clips between tracks: the row under the pointer maps to the right
//! track whichever effect lanes (zoom, blur sub-lanes, shake) are shown, and
//! tracks a drag created are removed again once a move leaves them empty
//! (the + Video / + Audio tracks and tracks with clips stay).

use super::*;
use crate::history::History;

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

/// Far below the last track row: "one more track down".
const BELOW_Y: f32 = H - 4.0;

impl Harness {
    fn audio_tracks(&self) -> Vec<TrackId> {
        self.project.tracks_of(TrackKind::Audio).map(|t| t.id).collect()
    }

    fn video_tracks(&self) -> Vec<TrackId> {
        self.project.tracks_of(TrackKind::Video).map(|t| t.id).collect()
    }

    /// Show the shake lane and two blur sub-lanes above the tracks.
    fn with_every_lane(&mut self) {
        self.project.add_zoom(secs(25.0), secs(2.0)).unwrap();
        self.project.add_shake(secs(25.0), secs(2.0)).unwrap();
        self.project.add_blur(secs(25.0), secs(2.0)).unwrap();
        self.project.add_blur(secs(25.5), secs(2.0)).unwrap();
        assert_eq!(self.project.blur_lanes(), 2);
    }
}

#[test]
fn video_clip_moves_between_video_tracks_with_any_lanes_shown() {
    for lanes in [false, true] {
        let mut h = Harness::new();
        if lanes {
            h.with_every_lane();
        }
        let v1 = h.video_tracks()[0];
        let v2 = h.project.add_track(TrackKind::Video);
        let [_, clip] = h.pair();
        assert!(h.project.move_clips(&[clip], Time::ZERO, 1, 0));
        assert_eq!(h.track_of(clip), v2);
        // V2 down onto V1 (was: stayed on V2, the blur and shake rows weren't counted).
        let (y2, y1) = (h.row_y(v2), h.row_y(v1));
        let g = h.gesture(pos(15.0, y2), pos(15.0, y1), egui::Modifiers::NONE);
        assert_eq!(g.landed().clip(clip).unwrap().0.id, v1, "lanes shown: {lanes}");
        assert_eq!(h.track_of(clip), v1);
        // And back up onto V2.
        let g = h.gesture(pos(15.0, y1), pos(15.0, y2), egui::Modifiers::NONE);
        g.landed();
        assert_eq!(h.track_of(clip), v2, "lanes shown: {lanes}");
        assert_eq!(h.video_tracks(), vec![v1, v2], "the deliberate V2 stays");
    }
}

#[test]
fn audio_clip_moves_between_audio_tracks_with_any_lanes_shown() {
    for lanes in [false, true] {
        let mut h = Harness::new();
        if lanes {
            h.with_every_lane();
        }
        let a1 = h.audio_tracks()[0];
        let a2 = h.project.add_track(TrackKind::Audio);
        let [_, video] = h.pair();
        let audio = h.audio_of(video);
        let (y1, y2) = (h.row_y(a1), h.row_y(a2));
        // Alt: the audio alone, without its video.
        let g = h.gesture(pos(15.0, y1), pos(15.0, y2), egui::Modifiers::ALT);
        g.landed();
        assert_eq!(h.track_of(audio), a2, "lanes shown: {lanes}");
        assert_eq!(h.track_of(video), h.video_tracks()[0], "the video stays");
        let g = h.gesture(pos(15.0, y2), pos(15.0, y1), egui::Modifiers::ALT);
        g.landed();
        assert_eq!(h.track_of(audio), a1, "lanes shown: {lanes}");
        assert_eq!(h.audio_tracks(), vec![a1, a2]);
    }
}

#[test]
fn a_track_made_by_a_drag_goes_away_when_the_clip_is_dragged_back() {
    let alt = egui::Modifiers::ALT;
    let mut h = Harness::new();
    let mut history = History::default();
    let mut states = vec![h.project.clone()];
    let a1 = h.audio_tracks()[0];
    let [_, video] = h.pair();
    let audio = h.audio_of(video);

    // Below the last track: a new A2, made by the drag.
    let before = h.project.clone();
    let y1 = h.row_y(a1);
    let g = h.gesture(pos(15.0, y1), pos(15.0, BELOW_Y), alt);
    assert_eq!(g.edits.len(), 1, "one undo step");
    g.landed();
    let tracks = h.audio_tracks();
    assert_eq!(tracks.len(), 2);
    assert_eq!(h.track_of(audio), tracks[1]);
    assert!(h.project.track(tracks[1]).unwrap().implicit);
    history.push("Move", before);
    states.push(h.project.clone());

    // Back up onto A1: the empty A2 is removed with the same edit.
    let before = h.project.clone();
    let y2 = h.row_y(tracks[1]);
    let g = h.gesture(pos(15.0, y2), pos(15.0, y1), alt);
    assert_eq!(g.edits.len(), 1, "one undo step");
    g.landed();
    assert_eq!(h.audio_tracks(), vec![a1], "no empty track left behind");
    assert_eq!(h.track_of(audio), a1);
    history.push("Move", before);
    states.push(h.project.clone());

    // Undo brings A2 back with the clip on it, redo removes it again.
    for want in states.iter().rev().skip(1) {
        h.project = history.undo(&h.project).unwrap().1;
        assert_eq!(&h.project, want);
    }
    for want in states.iter().skip(1) {
        h.project = history.redo(&h.project).unwrap().1;
        assert_eq!(&h.project, want);
    }
    assert_eq!(h.audio_tracks(), vec![a1]);
}

#[test]
fn a_video_track_made_by_a_drag_goes_away_too() {
    let mut h = Harness::new();
    let v1 = h.video_tracks()[0];
    let [_, clip] = h.pair();
    // Above the tracks (over the zoom lane): a new V2.
    let y1 = h.row_y(v1);
    h.gesture(pos(15.0, y1), pos(15.0, ZOOM_Y), egui::Modifiers::NONE).landed();
    let v2 = h.video_tracks()[1];
    assert_eq!(h.track_of(clip), v2);
    let y2 = h.row_y(v2);
    let y1 = h.row_y(v1);
    h.gesture(pos(15.0, y2), pos(15.0, y1), egui::Modifiers::NONE).landed();
    assert_eq!(h.video_tracks(), vec![v1]);
    assert_eq!(h.track_of(clip), v1);
}

#[test]
fn tracks_a_drag_passes_through_go_away_during_the_same_drag() {
    let alt = egui::Modifiers::ALT;
    let mut h = Harness::new();
    let a1 = h.audio_tracks()[0];
    let [_, video] = h.pair();
    let audio = h.audio_of(video);
    let y1 = h.row_y(a1);

    // Down past the last track and back up in one drag: nothing to commit,
    // and the preview had the new track only while the clip was on it.
    let g = h.gesture_path(&[pos(15.0, y1), pos(15.0, BELOW_Y), pos(15.0, y1)], alt);
    assert!(g.edits.is_empty(), "the clip is back where it was");
    let counts: Vec<usize> =
        g.trace.iter().map(|f| f.preview.as_ref().map_or(1, |p| p.tracks_of(TrackKind::Audio).count())).collect();
    assert!(counts.contains(&2), "the preview showed the new track: {counts:?}");
    assert_eq!(counts.last(), Some(&1));
    assert_eq!(h.audio_tracks(), vec![a1]);

    // A track an earlier drag made disappears from the preview as soon as
    // the clip leaves it, and the release commits the same.
    h.gesture(pos(15.0, y1), pos(15.0, BELOW_Y), alt).landed();
    let a2 = h.audio_tracks()[1];
    let y2 = h.row_y(a2);
    let g = h.gesture_path(&[pos(15.0, y2), pos(15.0, BELOW_Y), pos(15.0, y1)], alt);
    let counts: Vec<usize> =
        g.trace.iter().map(|f| f.preview.as_ref().map_or(2, |p| p.tracks_of(TrackKind::Audio).count())).collect();
    // Below the last track the clip takes a new track and the A2 it left
    // goes in the same frame, so there are never more than two.
    assert!(counts.iter().all(|&n| n <= 2), "{counts:?}");
    assert_eq!(counts.last(), Some(&1), "A2 gone once the clip left it");
    g.landed();
    assert_eq!(h.audio_tracks(), vec![a1]);
    assert_eq!(h.track_of(audio), a1);
}

#[test]
fn deliberate_and_occupied_tracks_stay() {
    let alt = egui::Modifiers::ALT;
    let mut h = Harness::new();
    let a1 = h.audio_tracks()[0];
    // An empty track from + Audio.
    let a2 = h.project.add_track(TrackKind::Audio);
    let [first, second] = h.pair();
    let (x, y) = (h.audio_of(first), h.audio_of(second));
    // Both audio clips down to a new A3 (made by the first drag), one at a time.
    let y1 = h.row_y(a1);
    h.gesture(pos(15.0, y1), pos(15.0, BELOW_Y), alt).landed();
    let a3 = h.audio_tracks()[2];
    let (y1, y3) = (h.row_y(a1), h.row_y(a3));
    h.gesture(pos(5.0, y1), pos(5.0, y3), alt).landed();
    assert_eq!(h.audio_tracks(), vec![a1, a2, a3], "the second joins A3");
    assert_eq!((h.track_of(x), h.track_of(y)), (a3, a3));
    // One back up: A3 still holds the other, so it stays.
    let (y3, y1) = (h.row_y(a3), h.row_y(a1));
    h.gesture(pos(15.0, y3), pos(15.0, y1), alt).landed();
    assert_eq!(h.audio_tracks(), vec![a1, a2, a3]);
    // The other back up too: A3 goes, the empty + Audio track stays.
    let (y3, y1) = (h.row_y(a3), h.row_y(a1));
    h.gesture(pos(5.0, y3), pos(5.0, y1), alt).landed();
    assert_eq!(h.audio_tracks(), vec![a1, a2]);
    assert_eq!(h.project.track(a2).unwrap().name, "A2");
}

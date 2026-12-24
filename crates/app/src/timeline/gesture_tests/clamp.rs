//! Moves that would overlap a neighbour or go before zero clamp: the clip,
//! block or group lands flush against what is in the way, the live preview
//! follows the clamped position, no danger outline is drawn, and the
//! release commits exactly the previewed spot as one edit. Only a move with
//! no room on the way is refused.

use super::*;
use void_core::{ShapeClip, ShapeKind, TextClip};

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

/// What a whole drag produced: the edits the app received (one per
/// gesture) and every live frame.
pub(super) struct Gesture {
    pub(super) edits: Vec<(&'static str, Project)>,
    pub(super) trace: Vec<LiveTrace>,
}

impl Gesture {
    /// The one edit, which must be exactly the last previewed project, with
    /// no danger outline on any frame.
    fn clamped(&self) -> &Project {
        assert_eq!(self.edits.len(), 1, "one edit (one undo step) per gesture");
        assert!(self.trace.iter().all(|f| !f.invalid), "no danger outline while clamping");
        let last = self.trace.last().and_then(|f| f.preview.as_ref()).expect("a live preview");
        assert_eq!(&self.edits[0].1, last, "the release commits the previewed position");
        &self.edits[0].1
    }

    /// The one edit is exactly the last previewed project, and the last
    /// frame shows no danger outline (earlier frames may, where the pointer
    /// crossed a spot with no room on the way).
    pub(super) fn landed(&self) -> &Project {
        assert_eq!(self.edits.len(), 1, "one edit (one undo step) per gesture");
        let last = self.trace.last().expect("live frames");
        assert!(!last.invalid);
        assert_eq!(Some(&self.edits[0].1), last.preview.as_ref(), "the release commits the previewed position");
        &self.edits[0].1
    }

    /// Refused: no edit, and the danger outline drawn at the end.
    fn refused(&self) {
        assert!(self.edits.is_empty(), "nothing committed");
        assert!(self.trace.last().is_some_and(|f| f.invalid && f.preview.is_none()), "danger outline");
    }
}

impl Harness {
    /// Like [`Harness::drag`], keeping every live frame and every edit, and
    /// applying the edit.
    pub(super) fn gesture(&mut self, from: Pos2, to: Pos2, modifiers: egui::Modifiers) -> Gesture {
        self.gesture_path(&[from, to], modifiers)
    }

    /// A drag through `points` (8 steps between each pair), released at the
    /// last; otherwise like [`Harness::gesture`].
    pub(super) fn gesture_path(&mut self, points: &[Pos2], modifiers: egui::Modifiers) -> Gesture {
        let button =
            |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
        self.view.trace.clear();
        let (from, to) = (points[0], points[points.len() - 1]);
        let mut frames = vec![vec![egui::Event::PointerMoved(from)], vec![button(from, true)]];
        for w in points.windows(2) {
            let (a, b) = (w[0], w[1]);
            frames.extend((1..=8).map(|i| vec![egui::Event::PointerMoved(a + (b - a) * (i as f32 / 8.0))]));
        }
        frames.push(vec![button(to, false)]);
        frames.push(vec![]);
        let mut edits = vec![];
        for events in frames {
            if let Some(TimelineAction::Edit(label, p)) = self.frame(events, modifiers) {
                edits.push((label, p));
            }
        }
        if let Some((_, p)) = edits.last() {
            self.project = p.clone();
        }
        Gesture { edits, trace: std::mem::take(&mut self.view.trace) }
    }

    /// A y inside the clip body of `track`'s row (above the transition band).
    pub(super) fn row_y(&mut self, track: TrackId) -> f32 {
        let body = Rect::from_min_size(Pos2::new(0.0, ruler_h()), Vec2::new(W, H));
        let rows = self.view.layout(&self.project, body);
        let r = rows.iter().find(|l| l.track == Some(track)).expect("a row for the track").rect;
        r.top() + r.height() * 0.4
    }

    pub(super) fn track_of(&self, id: ClipId) -> TrackId {
        self.project.clip(id).unwrap().0.id
    }

    fn start(&self, id: ClipId) -> f64 {
        self.project.clip(id).unwrap().1.start.as_seconds()
    }

    /// V1's clips (each with linked audio on A1): `[first, second]`.
    pub(super) fn pair(&self) -> [ClipId; 2] {
        let v: Vec<ClipId> =
            self.project.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
        [v[0], v[1]]
    }

    pub(super) fn audio_of(&self, video: ClipId) -> ClipId {
        self.project.with_links(&[video]).into_iter().find(|&id| id != video).unwrap()
    }
}

fn close(got: f64, want: f64) {
    assert!((got - want).abs() < 1.0 / 60.0 + 1e-9, "{got} != {want}");
}

/// Two pairs (video + linked audio): 0-10 and 15-25.
fn spaced() -> (Harness, [ClipId; 2]) {
    let mut h = Harness::new();
    let v = h.pair();
    assert!(h.project.move_clips(&h.project.with_links(&[v[1]]), secs(5.0), 0, 0));
    (h, v)
}

#[test]
fn video_clip_dragged_past_zero_lands_at_zero_with_its_audio() {
    let (mut h, v) = spaced();
    assert!(h.project.move_clips(&h.project.with_links(&[v[0]]), secs(3.0), 0, 0)); // 3-13
    let g = h.gesture(pos(8.0, V1_Y), pos(2.0, V1_Y), egui::Modifiers::NONE);
    g.clamped();
    assert_eq!(g.edits[0].0, "Move");
    assert_eq!((h.start(v[0]), h.start(h.audio_of(v[0]))), (0.0, 0.0));
    // The preview followed the pointer and then held at zero.
    let starts: Vec<f64> =
        g.trace.iter().filter_map(|f| f.preview.as_ref().map(|p| p.clip(v[0]).unwrap().1.start.as_seconds())).collect();
    assert!(starts.windows(2).all(|w| w[1] <= w[0]), "{starts:?}");
    assert!(starts.iter().any(|&s| s > 0.0) && starts.last() == Some(&0.0), "{starts:?}");
}

#[test]
fn video_clip_dragged_into_a_right_neighbour_lands_flush_against_it() {
    let (mut h, v) = spaced();
    let g = h.gesture(pos(5.0, V1_Y), pos(13.0, V1_Y), egui::Modifiers::NONE);
    g.clamped();
    assert_eq!(h.v1(), vec![(5.0, 10.0), (15.0, 10.0)]);
    assert_eq!(h.start(h.audio_of(v[0])), 5.0, "the linked audio clamps with it");
}

#[test]
fn video_clip_dragged_into_a_left_neighbour_lands_flush_against_it() {
    let (mut h, v) = spaced();
    let g = h.gesture(pos(20.0, V1_Y), pos(12.0, V1_Y), egui::Modifiers::NONE);
    g.clamped();
    assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)]);
    assert_eq!(h.start(h.audio_of(v[1])), 10.0);
}

#[test]
fn a_free_spot_past_a_neighbour_is_still_taken_whole() {
    let (mut h, _) = spaced();
    let g = h.gesture(pos(5.0, V1_Y), pos(35.0, V1_Y), egui::Modifiers::NONE);
    g.clamped();
    assert_eq!(h.v1(), vec![(15.0, 10.0), (30.0, 10.0)]);
}

#[test]
fn alt_drag_clamps_one_clip_alone_and_audio_clips_clamp_too() {
    let (mut h, v) = spaced();
    // Alt: the video alone, flush against the first clip; its audio stays.
    let g = h.gesture(pos(20.0, V1_Y), pos(12.0, V1_Y), egui::Modifiers::ALT);
    g.clamped();
    assert_eq!((h.start(v[1]), h.start(h.audio_of(v[1]))), (10.0, 15.0));
    // The audio alone on A1, dragged left into the first pair's audio.
    let a1 = h.track_of(h.audio_of(v[1]));
    let y = h.row_y(a1);
    let g = h.gesture(pos(20.0, y), pos(11.0, y), egui::Modifiers::ALT);
    g.clamped();
    assert_eq!(h.start(h.audio_of(v[1])), 10.0);
    // And past zero (the first pair's audio, after its video moves away).
    let first_audio = h.audio_of(v[0]);
    assert!(h.project.move_clips(&[first_audio], secs(40.0), 0, 0));
    let g = h.gesture(pos(15.0, y), pos(1.0, y), egui::Modifiers::ALT);
    g.clamped();
    assert_eq!(h.start(h.audio_of(v[1])), 0.0);
}

#[test]
fn text_and_shape_clips_clamp_on_their_track() {
    let mut h = Harness::new();
    let a = h.project.add_text(TextClip::new("a"), secs(2.0), secs(2.0), 1);
    let b = h.project.add_shape(ShapeClip::new(ShapeKind::Ellipse), secs(8.0), secs(2.0), 1);
    let v2 = h.track_of(a);
    assert_eq!(v2, h.track_of(b), "both on V2");
    let y = h.row_y(v2);
    // The text clip into the shape: flush against it at 6-8.
    let g = h.gesture(pos(3.0, y), pos(8.0, y), egui::Modifiers::NONE);
    g.clamped();
    assert_eq!(h.start(a), 6.0);
    // The shape moved right, then back left into the text (6-8): flush at 8.
    let g = h.gesture(pos(9.0, y), pos(14.0, y), egui::Modifiers::NONE);
    g.clamped();
    assert_eq!(h.start(b), 13.0);
    let g = h.gesture(pos(14.0, y), pos(8.0, y), egui::Modifiers::NONE);
    g.clamped();
    assert_eq!(h.start(b), 8.0);
    // The text past zero.
    let g = h.gesture(pos(7.0, y), pos(0.5, y), egui::Modifiers::NONE);
    g.clamped();
    assert_eq!(h.start(a), 0.0);
}

#[test]
fn a_group_clamps_by_its_most_restrictive_member() {
    let mut h = Harness::new();
    let v = h.pair();
    // Pair 1 at 1-11, pair 2 at 15-25; on V2 a text at 2-4 and another at 6-8.
    assert!(h.project.move_clips(&h.project.with_links(&[v[1]]), secs(5.0), 0, 0));
    assert!(h.project.move_clips(&h.project.with_links(&[v[0]]), secs(1.0), 0, 0));
    let t = h.project.add_text(TextClip::new("moving"), secs(2.0), secs(2.0), 1);
    let blocker = h.project.add_text(TextClip::new("blocker"), secs(6.0), secs(2.0), 1);
    let (v1_y, v2_y) = (h.row_y(h.track_of(v[0])), h.row_y(h.track_of(t)));
    // Select pair 1 and the moving text, drag 5 s right: the text meets the
    // blocker after 2 s (pair 1 would have had 4), so all move 2 s.
    h.click(pos(6.0, v1_y), egui::Modifiers::NONE);
    h.click(pos(3.0, v2_y), egui::Modifiers::SHIFT);
    assert_eq!(h.selection.len(), 3);
    let g = h.gesture(pos(6.0, v1_y), pos(11.0, v1_y), egui::Modifiers::NONE);
    g.clamped();
    assert_eq!((h.start(t), h.start(v[0]), h.start(h.audio_of(v[0]))), (4.0, 3.0, 3.0));
    assert_eq!((h.start(blocker), h.start(v[1])), (6.0, 15.0), "unselected clips stay");
    // Left past zero: pair 1 (3 s from zero) decides, the text keeps its 1 s lead.
    let g = h.gesture(pos(6.0, v1_y), pos(0.5, v1_y), egui::Modifiers::NONE);
    g.clamped();
    assert_eq!((h.start(t), h.start(v[0])), (1.0, 0.0));
}

#[test]
fn snap_points_win_only_where_they_fit() {
    for snapping in [true, false] {
        let (mut h, v) = spaced();
        h.snapping = snapping;
        h.player.seek(secs(4.0));
        // 3.95 s right: the start lands 0.05 s from the playhead (a valid snap).
        let g = h.gesture(pos(5.0, V1_Y), pos(8.95, V1_Y), egui::Modifiers::NONE);
        g.clamped();
        if snapping {
            assert_eq!(h.start(v[0]), 4.0);
            assert_eq!(g.trace.last().unwrap().snap_line, Some(secs(4.0)));
        } else {
            close(h.start(v[0]), 3.95);
            assert!(g.trace.iter().all(|f| f.snap_line.is_none()));
        }
        // A zoom block ending at 16 is a snap point inside the neighbour:
        // 1.9 s further puts the end at 15.85 (0.15 s from it), but that
        // spot overlaps, so the clip clamps flush against 15 instead.
        h.project.add_zoom(secs(14.0), secs(2.0)).unwrap();
        let g = h.gesture(pos(5.0, V1_Y), pos(6.85, V1_Y), egui::Modifiers::NONE);
        g.clamped();
        close(h.start(v[0]), 5.0);
        assert_eq!(g.trace.last().unwrap().snap_line, None);
    }
}

#[test]
fn no_room_on_the_way_is_still_refused() {
    let mut h = Harness::new();
    let v = h.pair();
    let (a0, a1) = (h.audio_of(v[0]), h.audio_of(v[1]));
    // The first audio on A2 at 5-15; the second stays on A1 at 10-20.
    assert!(h.project.move_clips(&[a0], secs(5.0), 0, 1));
    let (a1_y, a2_y) = (h.row_y(h.track_of(a1)), h.row_y(h.track_of(a0)));
    let before = h.project.clone();
    // Straight down onto A2 (Alt: the audio alone), over the clip there:
    // no position on the way.
    let g = h.gesture(pos(15.0, a1_y), pos(15.0, a2_y), egui::Modifiers::ALT);
    g.refused();
    // Down and 2 s left: still over it the whole way.
    let g = h.gesture(pos(15.0, a1_y), pos(13.0, a2_y), egui::Modifiers::ALT);
    g.refused();
    assert_eq!(h.project, before);
    // Down and 4 s right (14-24): still no room between 10 and 14.
    let g = h.gesture(pos(15.0, a1_y), pos(19.0, a2_y), egui::Modifiers::ALT);
    g.refused();
    // Down and 6 s right: a free spot past it, taken whole.
    let g = h.gesture(pos(15.0, a1_y), pos(21.0, a2_y), egui::Modifiers::ALT);
    g.landed();
    assert_eq!((h.track_of(a1), h.start(a1)), (h.track_of(a0), 16.0));
}

#[test]
fn blocks_clamp_at_zero_and_against_neighbours_for_every_kind() {
    use void_core::BlockKind;
    for (kind, y) in [(BlockKind::Zoom, ZOOM_Y), (BlockKind::Blur, BLUR_Y), (BlockKind::Shake, SHAKE_Y)] {
        for snapping in [true, false] {
            let mut h = Harness::new();
            h.snapping = snapping;
            let add = |p: &mut Project, start: f64, len: f64| match kind {
                BlockKind::Zoom => p.add_zoom(secs(start), secs(len)),
                BlockKind::Blur => p.add_blur(secs(start), secs(len)),
                BlockKind::Shake => p.add_shake(secs(start), secs(len)),
            };
            let a = add(&mut h.project, 3.0, 2.0).unwrap();
            let b = add(&mut h.project, 12.0, 2.0).unwrap();
            let start = |h: &Harness, id| h.project.block_span(id).unwrap().start.as_seconds();
            // Past zero.
            let g = h.gesture(pos(4.0, y), pos(0.5, y), egui::Modifiers::NONE);
            g.clamped();
            assert_eq!(start(&h, a), 0.0, "{kind:?}");
            // Into the right neighbour: flush at 10-12.
            let g = h.gesture(pos(1.0, y), pos(12.7, y), egui::Modifiers::NONE);
            g.clamped();
            assert_eq!(start(&h, a), 10.0, "{kind:?}");
            // The neighbour into it from the right: flush at 12 (already there),
            // so moved right first, then back into it.
            let g = h.gesture(pos(13.0, y), pos(18.0, y), egui::Modifiers::NONE);
            g.clamped();
            let g = h.gesture(pos(18.0, y), pos(11.3, y), egui::Modifiers::NONE);
            g.clamped();
            assert_eq!(start(&h, b), 12.0, "{kind:?}");
            // Both selected: together, until the first reaches zero.
            h.click(pos(11.0, y), egui::Modifiers::NONE);
            h.click(pos(13.0, y), egui::Modifiers::SHIFT);
            assert_eq!(h.selection, [a, b].into_iter().collect());
            let g = h.gesture(pos(11.0, y), pos(0.1, y), egui::Modifiers::NONE);
            g.clamped();
            assert_eq!((start(&h, a), start(&h, b)), (0.0, 2.0), "{kind:?}");
        }
    }
}

#[test]
fn a_blur_block_straight_onto_another_in_its_sub_lane_is_still_refused() {
    const LANE_1: f32 = 85.0;
    let mut h = Harness::new();
    let a = h.project.add_blur(secs(4.0), secs(4.0)).unwrap();
    let b = h.project.add_blur(secs(6.0), secs(4.0)).unwrap();
    assert_eq!((h.project.blur(a).unwrap().lane, h.project.blur(b).unwrap().lane), (0, 1));
    let g = h.gesture(pos(9.0, LANE_1), pos(9.0, BLUR_Y), egui::Modifiers::NONE);
    g.refused();
    // Up and right into free room past it: taken (lane 0, 8-12 is free).
    let g = h.gesture(pos(9.0, LANE_1), pos(11.0, BLUR_Y), egui::Modifiers::NONE);
    g.landed();
    assert_eq!(h.project.blur(b).unwrap().start, secs(8.0));
}

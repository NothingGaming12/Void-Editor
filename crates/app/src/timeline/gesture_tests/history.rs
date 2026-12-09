//! Clip gestures and track header controls through the real widget, each
//! one undo step, with undo and redo walking back and forth through every
//! state (as the app's `History` does it).

use super::*;
use crate::history::History;

/// Runs `gesture` on `h`, expects an edit labelled `label`, and records it
/// in `history` and `states`.
fn step(
    h: &mut Harness,
    history: &mut History,
    states: &mut Vec<Project>,
    label: &str,
    gesture: impl FnOnce(&mut Harness) -> Option<TimelineAction>,
) {
    let before = h.project.clone();
    let a = gesture(h);
    assert_eq!(h.apply(a), label);
    assert_ne!(h.project, before, "{label} changed something");
    history.push(label, before);
    states.push(h.project.clone());
}

/// Undoes every step back to the first state, then redoes them all.
fn walk(h: &mut Harness, history: &mut History, states: &[Project]) {
    for want in states.iter().rev().skip(1) {
        h.project = history.undo(&h.project).expect("an undo step").1;
        assert_eq!(&h.project, want);
    }
    assert!(history.undo(&h.project).is_none());
    for want in states.iter().skip(1) {
        h.project = history.redo(&h.project).expect("a redo step").1;
        assert_eq!(&h.project, want);
    }
    assert!(history.redo(&h.project).is_none());
}

#[test]
fn every_clip_gesture_is_one_undo_step() {
    const BAND_Y: f32 = 125.0;
    const A1_HANDLE_Y: f32 = 141.0;
    let none = egui::Modifiers::NONE;
    let mut h = Harness::new();
    let v1: Vec<ClipId> = h.project.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
    let mut history = History::default();
    let mut states = vec![h.project.clone()];

    // Trim the first clip's end to 8 s (its linked audio follows).
    step(&mut h, &mut history, &mut states, "Trim", |h| {
        h.drag(pos(10.0, V1_Y) - Vec2::new(3.0, 0.0), pos(8.0, V1_Y), none)
    });
    assert_eq!(h.v1(), vec![(0.0, 8.0), (10.0, 10.0)]);
    // Move the second clip into the gap, snapping onto the first one's end.
    step(&mut h, &mut history, &mut states, "Move", |h| h.drag(pos(15.0, V1_Y), pos(13.0 + 0.06, V1_Y), none));
    assert_eq!(h.v1(), vec![(0.0, 8.0), (8.0, 10.0)]);
    // Ripple trim the first clip's end back to 6 s: the second follows.
    step(&mut h, &mut history, &mut states, "Ripple trim", |h| {
        h.drag(pos(8.0, V1_Y) - Vec2::new(3.0, 0.0), pos(6.0, V1_Y), egui::Modifiers::COMMAND)
    });
    assert_eq!(h.v1(), vec![(0.0, 6.0), (6.0, 10.0)]);
    // A fade-in on the second clip's audio by its handle.
    step(&mut h, &mut history, &mut states, "Fade", |h| {
        h.drag(Pos2::new(x_at(6.0) + FADE_HANDLE, A1_HANDLE_Y), pos(8.0, A1_HANDLE_Y), none)
    });
    // A transition on the cut, then its length by the box's end.
    let before = h.project.clone();
    let ids = h.project.add_transition(v1[1], void_core::TransitionKind::CrossDissolve, Time::from_seconds(1.0), true);
    assert_eq!(ids.len(), 2);
    history.push("Add transition", before);
    states.push(h.project.clone());
    step(&mut h, &mut history, &mut states, "Transition length", |h| {
        h.drag(pos(6.5, BAND_Y) - Vec2::new(2.0, 0.0), pos(7.0, BAND_Y), none)
    });
    // A fade from black on the first clip, then its length by the inner end.
    let before = h.project.clone();
    assert!(h.project.set_edge_fade(v1[0], Edge::Start, Time::from_seconds(1.0), true));
    history.push("Add fade", before);
    states.push(h.project.clone());
    step(&mut h, &mut history, &mut states, "Fade length", |h| {
        h.drag(pos(1.0, BAND_Y) - Vec2::new(2.0, 0.0), pos(2.0, BAND_Y), none)
    });
    assert_eq!(h.project.clip(v1[0]).unwrap().1.fade_in, Time::from_seconds(2.0));

    walk(&mut h, &mut history, &states);
}

#[test]
fn alt_drag_moves_one_clip_without_its_links() {
    let mut h = Harness::new();
    let audio = |h: &Harness| {
        h.project
            .tracks_of(TrackKind::Audio)
            .next()
            .unwrap()
            .clips
            .iter()
            .map(|c| c.start.as_seconds())
            .collect::<Vec<_>>()
    };
    let a = h.drag(pos(15.0, V1_Y), pos(17.0, V1_Y), egui::Modifiers::ALT);
    assert_eq!(h.apply(a), "Move");
    assert_eq!(h.v1(), vec![(0.0, 10.0), (12.0, 10.0)]);
    assert_eq!(audio(&h), vec![0.0, 10.0], "the linked audio stays");
    // Without Alt the clip takes its link along.
    let a = h.drag(pos(15.0, V1_Y), pos(16.0, V1_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Move");
    assert_eq!(h.v1(), vec![(0.0, 10.0), (13.0, 10.0)]);
    assert_eq!(audio(&h), vec![0.0, 11.0], "the pair moved together");
}

#[test]
fn header_mute_solo_and_volume_are_undoable() {
    let none = egui::Modifiers::NONE;
    let mut h = Harness::new();
    let a1 = h.project.tracks_of(TrackKind::Audio).next().unwrap().id;
    let mut history = History::default();
    let mut states = vec![h.project.clone()];
    // A1 header controls sit at y 162..178: M at x 10..30, S at 34..54, volume from 58.
    let click = |h: &mut Harness, x: f32| {
        let at = Pos2::new(x, 170.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: none,
        };
        let mut action = None;
        for events in [vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![]] {
            action = h.frame(events, none).or(action);
        }
        action
    };
    step(&mut h, &mut history, &mut states, "Mute track", |h| click(h, 20.0));
    step(&mut h, &mut history, &mut states, "Solo track", |h| click(h, 44.0));
    step(&mut h, &mut history, &mut states, "Unmute track", |h| click(h, 20.0));
    let track = h.project.track(a1).unwrap();
    assert!(!track.mute && track.solo);

    // Dragging the volume: live updates, the last one ends the gesture (the
    // app makes the whole drag one undo step).
    let before = h.project.clone();
    let (from, to) = (Pos2::new(90.0, 170.0), Pos2::new(110.0, 170.0));
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: none,
    };
    h.frame(vec![egui::Event::PointerMoved(from)], none);
    h.frame(vec![button(from, true)], none);
    // Each live edit is applied as it comes, as the app does.
    let mut live = vec![];
    for i in 1..=9 {
        let event = match i {
            9 => button(to, false),
            _ => egui::Event::PointerMoved(from + (to - from) * (i as f32 / 8.0)),
        };
        if let Some(TimelineAction::Live { label, project, done }) = h.frame(vec![event], none) {
            live.push((label, done));
            h.project = project;
        }
    }
    assert!(live.len() > 1, "the drag changes the volume live");
    assert!(live.iter().all(|(label, _)| *label == "Track volume"));
    let ends: Vec<bool> = live.iter().map(|(_, done)| *done).collect();
    assert_eq!(ends.iter().filter(|d| **d).count(), 1, "one end of the gesture: {ends:?}");
    assert!(ends[ends.len() - 1], "the release ends it");
    assert!(h.project.track(a1).unwrap().volume_db > 1.0, "louder: {}", h.project.track(a1).unwrap().volume_db);
    history.push("Track volume", before);
    states.push(h.project.clone());

    walk(&mut h, &mut history, &states);
}

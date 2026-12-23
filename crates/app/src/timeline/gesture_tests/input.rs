//! Navigation (wheel, Ctrl+wheel, Shift+wheel, middle-drag), scrubbing,
//! drag and drop from the media list and the Sounds tab, and what a
//! right-click opens the menu on, through the real widget.

use super::*;

fn wheel(h: &mut Harness, at: Pos2, delta: Vec2, modifiers: egui::Modifiers) -> Option<TimelineAction> {
    let event = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers,
    };
    let mut action = h.frame(vec![egui::Event::PointerMoved(at), event], modifiers);
    // Let smooth scrolling play out.
    for _ in 0..30 {
        action = h.frame(vec![], modifiers).or(action);
    }
    action
}

/// Enough audio tracks that the rows are taller than the widget.
fn tall(h: &mut Harness) {
    for _ in 0..6 {
        h.project.add_track(TrackKind::Audio);
    }
}

#[test]
fn wheel_pans_ctrl_wheel_zooms_at_the_cursor_and_shift_wheel_scrolls_tracks() {
    let mut h = Harness::new();
    tall(&mut h);
    let none = egui::Modifiers::NONE;
    assert!(wheel(&mut h, pos(5.0, V1_Y), Vec2::new(0.0, -100.0), none).is_none());
    assert!(h.view.scroll > 0.5, "the wheel pans later in time: {}", h.view.scroll);
    assert_eq!(h.view.px_per_sec, PX_PER_SEC);
    assert_eq!(h.view.scroll_y, 0.0);

    // Ctrl+wheel zooms in, keeping the time under the pointer where it is.
    let at = pos(5.0, V1_Y);
    let time_under = |v: &TimelineView| v.scroll + ((at.x - HEADER_W) / v.px_per_sec) as f64;
    let before = time_under(&h.view);
    assert!(wheel(&mut h, at, Vec2::new(0.0, 100.0), egui::Modifiers::COMMAND).is_none());
    assert!(h.view.px_per_sec > PX_PER_SEC * 1.2, "zoomed in: {}", h.view.px_per_sec);
    assert!((time_under(&h.view) - before).abs() < 1e-3, "anchored at the cursor");

    // Shift+wheel scrolls the track rows; the time view stays.
    let (scroll, px) = (h.view.scroll, h.view.px_per_sec);
    assert!(wheel(&mut h, pos(5.0, V1_Y), Vec2::new(0.0, -100.0), egui::Modifiers::SHIFT).is_none());
    assert!(h.view.scroll_y > 0.0, "rows scrolled: {}", h.view.scroll_y);
    assert_eq!((h.view.scroll, h.view.px_per_sec), (scroll, px));
    assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)], "no edit");
}

#[test]
fn middle_drag_pans_time_and_tracks() {
    let mut h = Harness::new();
    tall(&mut h);
    let none = egui::Modifiers::NONE;
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: none,
    };
    let from = pos(10.0, 200.0);
    let to = from + Vec2::new(-100.0, -30.0);
    h.frame(vec![egui::Event::PointerMoved(from)], none);
    h.frame(vec![button(from, true)], none);
    for i in 1..=8 {
        let a = h.frame(vec![egui::Event::PointerMoved(from + (to - from) * (i as f32 / 8.0))], none);
        assert!(a.is_none());
    }
    assert!(h.frame(vec![button(to, false)], none).is_none());
    // The drag starts once the pointer has moved a little, so a few pixels go to
    // recognising it.
    assert!((h.view.scroll - 2.0).abs() < 0.2, "panned about 100 px = 2 s: {}", h.view.scroll);
    assert!(h.view.scroll_y > 20.0 && h.view.scroll_y <= 30.0, "rows panned: {}", h.view.scroll_y);
    assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)], "no edit");
    assert!(h.selection.is_empty());
}

#[test]
fn dragging_on_the_ruler_scrubs_and_keeps_the_selection() {
    let mut h = Harness::new();
    h.click(pos(5.0, V1_Y), egui::Modifiers::NONE);
    let selected = h.selection.clone();
    assert_eq!(selected.len(), 2);
    let a = h.drag(pos(2.0, 13.0), pos(7.0, 13.0), egui::Modifiers::NONE);
    assert!(a.is_none(), "scrubbing makes no edit");
    assert!((h.player.position().as_seconds() - 7.0).abs() < 0.05, "playhead at {}", h.player.position());
    assert_eq!(h.selection, selected, "the ruler doesn't deselect");
    // Scrubbing on empty lane space deselects.
    let a = h.drag(pos(2.0, 300.0), pos(3.0, 300.0), egui::Modifiers::NONE);
    assert!(a.is_none());
    assert!((h.player.position().as_seconds() - 3.0).abs() < 0.05, "playhead at {}", h.player.position());
    assert!(h.selection.is_empty());
}

/// Hovers `at` carrying `payload` (as the media list or Sounds tab would),
/// then releases there; returns the action of the release frame.
fn drop_at<P: std::any::Any + Send + Sync>(h: &mut Harness, payload: P, at: Pos2) -> Option<TimelineAction> {
    let none = egui::Modifiers::NONE;
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: none,
    };
    // The drag starts outside the timeline (in the media list).
    let outside = Pos2::new(-50.0, -50.0);
    assert!(h.frame(vec![egui::Event::PointerMoved(outside), button(outside, true)], none).is_none());
    egui::DragAndDrop::set_payload(&h.ctx, payload);
    for i in 1..=4 {
        let p = outside + (at - outside) * (i as f32 / 4.0);
        assert!(h.frame(vec![egui::Event::PointerMoved(p)], none).is_none(), "hovering only draws");
    }
    h.frame(vec![button(at, false)], none)
}

#[test]
fn dropping_a_sound_places_it_on_the_audio_row_under_the_pointer() {
    let mut h = Harness::new();
    // On A1 (y 140..184), away from any snap point: frame-quantised.
    let path = std::path::PathBuf::from("/sounds/whoosh.wav");
    match drop_at(&mut h, crate::sounds_ui::SoundDrag(path.clone()), pos(4.5, 170.0)) {
        Some(TimelineAction::PlaceSound(p, t, row)) => {
            assert_eq!((p, row), (path.clone(), 0));
            assert!((t.as_seconds() - 4.5).abs() < 1.0 / 60.0, "at {t}");
        }
        _ => panic!("expected PlaceSound"),
    }
    // 3 px past the cut at 10 s: snaps onto it.
    match drop_at(&mut h, crate::sounds_ui::SoundDrag(path.clone()), pos(10.0, 170.0) + Vec2::new(3.0, 0.0)) {
        Some(TimelineAction::PlaceSound(_, t, _)) => assert_eq!(t, Time::from_seconds(10.0)),
        _ => panic!("expected PlaceSound"),
    }
    // Over the headers: not a drop target.
    assert!(drop_at(&mut h, crate::sounds_ui::SoundDrag(path), Pos2::new(60.0, 170.0)).is_none());
}

/// Media-list items dropped on the lanes are placed (the sound check that
/// runs first used to take their payload, so they were lost).
#[test]
fn dropping_media_places_it_snapped_on_the_video_row_under_the_pointer() {
    let mut h = Harness::new();
    let src = h.project.sources[0].id;
    // 3 px past the cut at 10 s on V1: snaps onto it.
    match drop_at(&mut h, src, pos(10.0, V1_Y) + Vec2::new(3.0, 0.0)) {
        Some(TimelineAction::PlaceSource(s, t, row)) => assert_eq!((s, t, row), (src, Time::from_seconds(10.0), 0)),
        _ => panic!("expected PlaceSource"),
    }
    // Over the headers: not a drop target.
    assert!(drop_at(&mut h, src, Pos2::new(60.0, V1_Y)).is_none());
}

fn right_click(h: &mut Harness, at: Pos2) {
    let none = egui::Modifiers::NONE;
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: none,
    };
    for events in [vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![]] {
        assert!(h.frame(events, none).is_none(), "opening the menu makes no edit");
    }
}

#[test]
fn right_click_opens_the_menu_on_a_cut_a_free_edge_or_a_transition() {
    const BAND_Y: f32 = 125.0;
    let mut h = Harness::new();
    let v1: Vec<ClipId> = h.project.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
    // The cut between the clips: a transition goes on the incoming clip.
    right_click(&mut h, pos(10.0, V1_Y) + Vec2::new(2.0, 0.0));
    assert!(matches!(h.view.menu, Some(CutMenu::Cut(c)) if c == v1[1]));
    // The first clip's start is a free edge: fade from black.
    right_click(&mut h, pos(0.0, V1_Y) + Vec2::new(2.0, 0.0));
    assert!(matches!(h.view.menu, Some(CutMenu::Edge(c, Edge::Start)) if c == v1[0]));
    // A transition's box.
    let ids = h.project.add_transition(v1[1], void_core::TransitionKind::CrossDissolve, Time::from_seconds(1.0), true);
    right_click(&mut h, pos(10.0, BAND_Y));
    assert!(matches!(h.view.menu, Some(CutMenu::Transition(t)) if t == ids[0]));
    assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)]);
}

/// Dragging the playhead past the last clip puts it at that clip's exact end,
/// where the line is drawn, not a frame before it.
#[test]
fn dragging_past_the_end_reaches_the_exact_end() {
    let mut h = Harness::new();
    h.drag(pos(15.0, 13.0), pos(21.0, 13.0), egui::Modifiers::NONE);
    assert_eq!(h.player.position(), Time::from_seconds(20.0));
    assert_eq!(h.player.position(), h.player.duration());
    // And back off it.
    h.drag(pos(20.0, 13.0), pos(12.0, 13.0), egui::Modifiers::NONE);
    assert!((h.player.position().as_seconds() - 12.0).abs() < 0.05, "playhead at {}", h.player.position());
}

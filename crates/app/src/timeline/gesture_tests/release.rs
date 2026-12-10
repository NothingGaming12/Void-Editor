//! The frame a drag ends on, and the ones after it: the moved item is drawn at
//! its new place throughout, never back at the old one (it flashed there for
//! a frame because the release frame drew the committed project before the
//! edit landed).

use super::*;

/// Drag like the app runs it: every frame draws, then its action is applied
/// before the next frame. Returns the value `at` measures on the project
/// drawn by each frame from the first press on.
fn drawn_through_release(h: &mut Harness, from: Pos2, to: Pos2, at: &dyn Fn(&Project) -> f64) -> Vec<f64> {
    let m = egui::Modifiers::NONE;
    let button =
        |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: m };
    let mut frames = vec![vec![egui::Event::PointerMoved(from)], vec![button(from, true)]];
    frames.extend((1..=8).map(|i| vec![egui::Event::PointerMoved(from + (to - from) * (i as f32 / 8.0))]));
    frames.push(vec![button(to, false)]);
    // Idle frames after the release (egui keeps painting while anything animates).
    frames.extend((0..4).map(|_| vec![]));
    h.view.drawn.clear();
    for events in frames {
        let a = h.frame(events, m);
        h.apply(a);
    }
    h.view.drawn.iter().map(at).collect()
}

/// After the first frame that shows the item moved, every frame shows it at
/// the final place or on the way, never back at `old`; the last frames show
/// exactly what was committed.
fn assert_no_flash(name: &str, values: &[f64], old: f64, committed: f64) {
    assert!((committed - old).abs() > 0.1, "{name}: the drag moved nothing ({values:?})");
    let first_moved = values.iter().position(|v| (v - old).abs() > 1e-6).expect("never drawn moved");
    for (i, v) in values.iter().enumerate().skip(first_moved) {
        assert!((v - old).abs() > 1e-6, "{name}: frame {i} drew the old position again: {values:?}");
    }
    let tail = &values[values.len() - 5..];
    assert!(
        tail.iter().all(|v| (v - committed).abs() < 1e-6),
        "{name}: release and after: {tail:?}, committed {committed}"
    );
}

#[test]
fn a_released_drag_never_draws_the_item_at_its_old_place() {
    let secs = Time::from_seconds;
    let clip_start = |p: &Project| p.tracks_of(TrackKind::Video).next().unwrap().clips[1].start.as_seconds();
    let clip_end = |p: &Project| p.tracks_of(TrackKind::Video).next().unwrap().clips[1].end().as_seconds();
    let zoom_start = |p: &Project| p.zooms[0].start.as_seconds();
    let blur_start = |p: &Project| p.blurs[0].start.as_seconds();
    let shake_end = |p: &Project| (p.shakes[0].start + p.shakes[0].duration).as_seconds();

    // Clip move (the second clip, 10..20, to the right).
    let mut h = Harness::new();
    let v = drawn_through_release(&mut h, pos(15.0, V1_Y), pos(18.0, V1_Y), &clip_start);
    assert_no_flash("clip move", &v, 10.0, clip_start(&h.project));
    // Trim handle (the second clip's end, to the left).
    let mut h = Harness::new();
    let v = drawn_through_release(&mut h, pos(20.0, V1_Y) - Vec2::new(2.0, 0.0), pos(17.0, V1_Y), &clip_end);
    assert_no_flash("trim", &v, 20.0, clip_end(&h.project));
    // Zoom and blur block moves.
    let mut h = Harness::new();
    h.project.add_zoom(secs(4.0), secs(2.0)).unwrap();
    let v = drawn_through_release(&mut h, pos(5.0, ZOOM_Y), pos(9.0, ZOOM_Y), &zoom_start);
    assert_no_flash("zoom move", &v, 4.0, zoom_start(&h.project));
    let mut h = Harness::new();
    h.project.add_blur(secs(4.0), secs(2.0)).unwrap();
    let v = drawn_through_release(&mut h, pos(5.0, BLUR_Y), pos(9.0, BLUR_Y), &blur_start);
    assert_no_flash("blur move", &v, 4.0, blur_start(&h.project));
    // Shake block resize (its end edge).
    let mut h = Harness::new();
    h.project.add_shake(secs(4.0), secs(2.0)).unwrap();
    let v = drawn_through_release(&mut h, pos(6.0, SHAKE_Y) - Vec2::new(2.0, 0.0), pos(9.0, SHAKE_Y), &shake_end);
    assert_no_flash("shake resize", &v, 6.0, shake_end(&h.project));
}

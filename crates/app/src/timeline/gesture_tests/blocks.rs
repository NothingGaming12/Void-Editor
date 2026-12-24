//! Zoom, blur and shake block gestures: select, move, resize, box select.

use super::*;

#[test]
fn shake_blocks_select_move_resize_and_join_a_block_selection() {
    let secs = Time::from_seconds;
    let mut h = Harness::new();
    let id = h.project.add_shake(secs(4.0), secs(4.0)).unwrap();
    let other = h.project.add_shake(secs(14.0), secs(2.0)).unwrap();
    let shakes = |h: &Harness| {
        h.project.shakes.iter().map(|z| (z.start.as_seconds(), z.duration.as_seconds())).collect::<Vec<_>>()
    };
    h.click(pos(6.0, SHAKE_Y), egui::Modifiers::NONE);
    assert_eq!(h.selection, [id].into_iter().collect());
    let a = h.drag(pos(6.0, SHAKE_Y), pos(8.0, SHAKE_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Move shake");
    assert_eq!(shakes(&h), vec![(6.0, 4.0), (14.0, 2.0)]);
    // Into the neighbour: lands flush against it (was: refused, snapped back).
    let before = h.project.clone();
    let a = h.drag(pos(8.0, SHAKE_Y), pos(14.0, SHAKE_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Move shake");
    assert_eq!(shakes(&h), vec![(10.0, 4.0), (14.0, 2.0)]);
    h.project = before;
    // The end edge resizes, stopping at the neighbour.
    let a = h.drag(pos(10.0, SHAKE_Y) + Vec2::new(2.0, 0.0), pos(20.0, SHAKE_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Resize shake");
    assert_eq!(shakes(&h), vec![(6.0, 8.0), (14.0, 2.0)]);
    // A box from the zoom lane down into the shake lane selects a zoom
    // block and both shakes; dragging one moves them all together.
    let zoom = h.project.add_zoom(secs(6.0), secs(2.0)).unwrap();
    let act = h.drag(pos(5.0, ZOOM_Y), pos(17.0, SHAKE_Y), egui::Modifiers::NONE);
    assert!(act.is_none());
    assert_eq!(h.selection, [id, other, zoom].into_iter().collect());
    let a = h.drag(pos(15.0, SHAKE_Y), pos(16.0, SHAKE_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Move blocks");
    assert_eq!(shakes(&h), vec![(7.0, 8.0), (15.0, 2.0)]);
    assert_eq!(h.zooms(), vec![(7.0, 2.0)]);
    assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)], "clips are untouched");
}

#[test]
fn the_shake_lane_exists_only_while_there_is_a_shake_and_is_slim() {
    let secs = Time::from_seconds;
    let body = Rect::from_min_size(Pos2::new(0.0, 26.0), Vec2::new(W, H));
    let mut h = Harness::new();
    let rows = |h: &mut Harness| h.view.layout(&h.project, body);
    let without = rows(&mut h);
    assert!(without.iter().all(|l| !l.shake), "hidden without shake blocks");
    let v1_y = without.iter().find(|l| l.track.is_some()).unwrap().rect.top();
    assert!((v1_y - (body.top() + zoom_lane_h() + blur_lane_h() + 2.0 * row_gap())).abs() < 0.01, "takes no height");
    // Adding one (what J does) shows a lane slimmer than the zoom and blur lanes.
    let id = h.project.add_shake(secs(4.0), secs(1.0)).unwrap();
    let with = rows(&mut h);
    let lane = with.iter().find(|l| l.shake).expect("shown with a shake");
    assert!(lane.rect.height() < blur_lane_h() && lane.rect.height() < zoom_lane_h());
    let v1_with = with.iter().find(|l| l.track.is_some()).unwrap().rect.top();
    assert!((v1_with - v1_y - (shake_lane_h() + row_gap())).abs() < 0.01);
    // Deleting the last one hides it again, and everything below returns.
    h.project.delete_shakes(&[id]);
    let back = rows(&mut h);
    assert!(back.iter().all(|l| !l.shake));
    assert_eq!(back.iter().find(|l| l.track.is_some()).unwrap().rect.top(), v1_y);
}

/// The same gestures on a zoom, a blur and a shake block (the shared
/// block code): select, move, a refused move, both edges; one undo step
/// per gesture, and undo/redo walk back and forth through every state.
#[test]
fn every_block_kind_takes_the_same_gestures_with_one_undo_step_each() {
    use void_core::BlockKind;
    let secs = Time::from_seconds;
    let none = egui::Modifiers::NONE;
    for (kind, y, noun) in
        [(BlockKind::Zoom, ZOOM_Y, "zoom"), (BlockKind::Blur, BLUR_Y, "blur"), (BlockKind::Shake, SHAKE_Y, "shake")]
    {
        let mut h = Harness::new();
        let add = |p: &mut Project, start: f64, len: f64| match kind {
            BlockKind::Zoom => p.add_zoom(secs(start), secs(len)),
            BlockKind::Blur => p.add_blur(secs(start), secs(len)),
            BlockKind::Shake => p.add_shake(secs(start), secs(len)),
        };
        let id = add(&mut h.project, 4.0, 4.0).unwrap();
        add(&mut h.project, 14.0, 2.0).unwrap();
        let span = |h: &Harness| {
            let s = h.project.block_span(id).unwrap();
            (s.start.as_seconds(), s.end.as_seconds())
        };
        h.click(pos(6.0, y), none);
        assert_eq!(h.selection, [id].into_iter().collect(), "{noun}");

        let mut history = crate::history::History::default();
        let mut states = vec![h.project.clone()];
        let gestures = [
            (pos(6.0, y), pos(8.0, y), format!("Move {noun}"), (6.0, 10.0)),
            (pos(10.0, y) + Vec2::new(2.0, 0.0), pos(12.0, y), format!("Resize {noun}"), (6.0, 12.0)),
            (pos(6.0, y) - Vec2::new(2.0, 0.0), pos(5.0, y), format!("Resize {noun}"), (5.0, 12.0)),
        ];
        for (from, to, label, want) in gestures {
            let before = h.project.clone();
            let a = h.drag(from, to, none);
            assert_eq!(h.apply(a), label);
            assert_eq!(span(&h), want, "{label}");
            history.push(label, before);
            states.push(h.project.clone());
        }
        // Into the neighbour (14-16): lands flush against it, one more step
        // (was: refused, nothing to undo).
        let before = h.project.clone();
        let a = h.drag(pos(8.0, y), pos(15.0, y), none);
        let label = format!("Move {noun}");
        assert_eq!(h.apply(a), label);
        assert_eq!(span(&h), (7.0, 14.0), "{noun}");
        history.push(label, before);
        states.push(h.project.clone());
        // Delete (the app's Delete action): one more step.
        let before = h.project.clone();
        assert!(h.project.delete_blocks(&[id]));
        history.push("Delete", before);
        states.push(h.project.clone());

        for want in states.iter().rev().skip(1) {
            h.project = history.undo(&h.project).expect("an undo step").1;
            assert_eq!(&h.project, want, "{noun}");
        }
        assert!(history.undo(&h.project).is_none());
        for want in states.iter().skip(1) {
            h.project = history.redo(&h.project).expect("a redo step").1;
            assert_eq!(&h.project, want, "{noun}");
        }
    }
}

#[test]
fn zoom_blocks_select_move_and_resize() {
    let mut h = Harness::new();
    let id = h.project.add_zoom(Time::from_seconds(4.0), Time::from_seconds(4.0)).unwrap();
    h.project.add_zoom(Time::from_seconds(14.0), Time::from_seconds(2.0)).unwrap();
    // Click selects the block (and only it).
    h.click(pos(6.0, ZOOM_Y), egui::Modifiers::NONE);
    assert_eq!(h.selection, [id].into_iter().collect());
    // Drag the body: moves along the lane.
    let a = h.drag(pos(6.0, ZOOM_Y), pos(8.0, ZOOM_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Move zoom");
    assert_eq!(h.zooms(), vec![(6.0, 4.0), (14.0, 2.0)]);
    // Moving into the neighbour lands flush against it (was: refused).
    let before = h.project.clone();
    let a = h.drag(pos(8.0, ZOOM_Y), pos(14.0, ZOOM_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Move zoom");
    assert_eq!(h.zooms(), vec![(10.0, 4.0), (14.0, 2.0)]);
    h.project = before;
    // Drag the end edge: resizes, stopping at the neighbour.
    let a = h.drag(pos(10.0, ZOOM_Y) + Vec2::new(2.0, 0.0), pos(12.0, ZOOM_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Resize zoom");
    assert_eq!(h.zooms(), vec![(6.0, 6.0), (14.0, 2.0)]);
    // The start edge too.
    let a = h.drag(pos(6.0, ZOOM_Y) - Vec2::new(2.0, 0.0), pos(5.0, ZOOM_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Resize zoom");
    assert_eq!(h.zooms(), vec![(5.0, 7.0), (14.0, 2.0)]);
    // Clips are untouched.
    assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)]);
}

#[test]
fn clicking_empty_zoom_lane_seeks_and_deselects() {
    let mut h = Harness::new();
    let id = h.project.add_zoom(Time::from_seconds(4.0), Time::from_seconds(2.0)).unwrap();
    h.selection = [id].into_iter().collect();
    h.click(pos(12.0, ZOOM_Y), egui::Modifiers::NONE);
    assert!(h.selection.is_empty());
}

#[test]
fn blur_blocks_select_move_and_resize() {
    let mut h = Harness::new();
    let id = h.project.add_blur(Time::from_seconds(4.0), Time::from_seconds(4.0)).unwrap();
    h.project.add_blur(Time::from_seconds(14.0), Time::from_seconds(2.0)).unwrap();
    // Click selects the block, not the clip under the lane.
    h.click(pos(6.0, BLUR_Y), egui::Modifiers::NONE);
    assert!(h.selection.contains(&id) && h.selection.len() == 1);
    // Drag moves it by whole frames, snapped to nothing here.
    let a = h.drag(pos(6.0, BLUR_Y), pos(8.0, BLUR_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Move blur");
    assert_eq!(h.blurs(), vec![(6.0, 4.0), (14.0, 2.0)]);
    // Into the neighbour: lands flush against it (was: refused).
    let before = h.project.clone();
    let a = h.drag(pos(8.0, BLUR_Y), pos(14.0, BLUR_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Move blur");
    assert_eq!(h.blurs(), vec![(10.0, 4.0), (14.0, 2.0)]);
    h.project = before;
    // End edge, then start edge.
    let a = h.drag(pos(10.0, BLUR_Y) + Vec2::new(2.0, 0.0), pos(12.0, BLUR_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Resize blur");
    assert_eq!(h.blurs(), vec![(6.0, 6.0), (14.0, 2.0)]);
    let a = h.drag(pos(6.0, BLUR_Y) - Vec2::new(2.0, 0.0), pos(5.0, BLUR_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(a), "Resize blur");
    assert_eq!(h.blurs(), vec![(5.0, 7.0), (14.0, 2.0)]);
    // The zoom lane above it is untouched.
    assert!(h.project.zooms.is_empty());
}

#[test]
fn clicking_empty_blur_lane_seeks_and_deselects() {
    let mut h = Harness::new();
    let id = h.project.add_blur(Time::from_seconds(4.0), Time::from_seconds(2.0)).unwrap();
    h.selection.insert(id);
    h.click(pos(12.0, BLUR_Y), egui::Modifiers::NONE);
    assert!(h.selection.is_empty());
}
#[test]
fn overlapping_blur_blocks_stack_and_drag_between_lanes() {
    // Two sub-lanes: blur row 52..96 (lane 0: 52..74, lane 1: 74..96), V1 below.
    const LANE_1: f32 = 85.0;
    let mut h = Harness::new();
    let a = h.project.add_blur(Time::from_seconds(4.0), Time::from_seconds(4.0)).unwrap();
    let b = h.project.add_blur(Time::from_seconds(6.0), Time::from_seconds(4.0)).unwrap();
    let lanes = |h: &Harness| (h.project.blur(a).unwrap().lane, h.project.blur(b).unwrap().lane);
    let spans = |h: &Harness| [a, b].map(|id| h.project.blur(id).map(|b| b.start.as_seconds()).unwrap());
    assert_eq!(lanes(&h), (0, 1));
    // Each block is picked in its own sub-lane.
    h.click(pos(7.0, LANE_1), egui::Modifiers::NONE);
    assert_eq!(h.selection.iter().copied().collect::<Vec<_>>(), vec![b]);
    h.click(pos(7.0, BLUR_Y), egui::Modifiers::NONE);
    assert_eq!(h.selection.iter().copied().collect::<Vec<_>>(), vec![a]);
    h.click(pos(9.0, BLUR_Y), egui::Modifiers::NONE);
    assert!(h.selection.is_empty(), "lane 0 is empty at 9 s");
    // Up into free room in lane 0: the emptied lane closes.
    let act = h.drag(pos(9.0, LANE_1), pos(13.0, BLUR_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(act), "Move blur");
    assert_eq!((lanes(&h), spans(&h)), ((0, 0), [4.0, 10.0]));
    // Along the lane onto the other block: flush against its end (was: refused).
    let before = h.project.clone();
    let act = h.drag(pos(11.0, BLUR_Y), pos(7.0, BLUR_Y), egui::Modifiers::NONE);
    assert_eq!(h.apply(act), "Move blur");
    assert_eq!((lanes(&h), spans(&h)), ((0, 0), [4.0, 8.0]));
    h.project = before;
    // Below the last sub-lane: a new one, so the blocks can overlap.
    let act = h.drag(pos(11.0, BLUR_Y), pos(7.0, 100.0), egui::Modifiers::NONE);
    assert_eq!(h.apply(act), "Move blur");
    assert_eq!((lanes(&h), spans(&h)), ((0, 1), [4.0, 6.0]));
    // Straight up onto the other block: refused.
    let act = h.drag(pos(9.0, LANE_1), pos(9.0, BLUR_Y), egui::Modifiers::NONE);
    assert!(act.is_none());
    // The top block dragged below the other: the order swaps.
    let act = h.drag(pos(5.0, BLUR_Y), pos(5.0, 115.0), egui::Modifiers::NONE);
    assert_eq!(h.apply(act), "Move blur");
    assert_eq!((lanes(&h), spans(&h)), ((1, 0), [4.0, 6.0]));
    // Edges resize within the block's own lane, past the other block.
    let act = h.drag(pos(8.0, LANE_1) - Vec2::new(2.0, 0.0), pos(12.0, LANE_1), egui::Modifiers::NONE);
    assert_eq!(h.apply(act), "Resize blur");
    assert_eq!(h.project.blur(a).unwrap().end(), Time::from_seconds(12.0));
    assert_eq!(h.project.blur(b).unwrap().end(), Time::from_seconds(10.0));
}

/// Several blocks selected (a box across the three blur sub-lanes, or
/// Shift-click) move and resize together, one undo step per gesture, and
/// a resize stops where the first of them would run into a neighbour.
#[test]
fn selected_blocks_move_and_resize_together() {
    // Three sub-lanes: blur row 52..118 (lanes at 63, 85, 107), V1 below.
    const LANES: [f32; 3] = [63.0, 85.0, 107.0];
    let secs = Time::from_seconds;
    let mut h = Harness::new();
    let ids: Vec<ClipId> = (0..3).map(|_| h.project.add_blur(secs(2.0), secs(4.0)).unwrap()).collect();
    for (id, kind) in ids.iter().zip([BlurKind::Gaussian, BlurKind::Mosaic, BlurKind::BlackBox]) {
        let mut b = h.project.blur(*id).unwrap().clone();
        b.kind = kind;
        h.project.set_blur(*id, &b);
    }
    let all: BTreeSet<ClipId> = ids.iter().copied().collect();
    let spans = |h: &Harness| {
        ids.iter()
            .map(|id| {
                let b = h.project.blur(*id).unwrap();
                (b.lane, b.start.as_seconds(), b.end().as_seconds())
            })
            .collect::<Vec<_>>()
    };

    // A box from empty zoom-lane space down across the sub-lanes selects all three.
    let act = h.drag(pos(1.0, ZOOM_Y), pos(3.0, LANES[2]), egui::Modifiers::NONE);
    assert!(act.is_none(), "selecting is not an edit");
    assert_eq!(h.selection, all);

    // Dragging one body moves all of them, each in its own sub-lane: one step.
    let act = h.drag(pos(4.0, LANES[1]), pos(6.0, LANES[1]), egui::Modifiers::NONE);
    assert_eq!(h.apply(act), "Move blocks");
    assert_eq!(spans(&h), vec![(0, 4.0, 8.0), (1, 4.0, 8.0), (2, 4.0, 8.0)]);
    assert_eq!(h.selection, all, "the selection survives the move");

    // Dragging one end edge resizes them all by the same amount.
    let act = h.drag(pos(8.0, LANES[0]) - Vec2::new(2.0, 0.0), pos(9.0, LANES[0]), egui::Modifiers::NONE);
    assert_eq!(h.apply(act), "Resize blocks");
    assert_eq!(spans(&h), vec![(0, 4.0, 9.0), (1, 4.0, 9.0), (2, 4.0, 9.0)]);

    // Shift-click builds a selection too; clicking without Shift starts over.
    h.click(pos(6.0, LANES[0]), egui::Modifiers::NONE);
    assert_eq!(h.selection.len(), 1);
    h.click(pos(6.0, LANES[2]), egui::Modifiers::SHIFT);
    assert_eq!(h.selection, [ids[0], ids[2]].into_iter().collect());

    // An unselected block at 10 s in the top sub-lane: growing the ends of
    // the top two by 3 s stops at 10 for both; the unselected bottom one
    // is left alone.
    let other = h.project.add_blur(secs(10.0), secs(2.0)).unwrap();
    assert_eq!(h.project.blur(other).unwrap().lane, 0);
    h.click(pos(6.0, LANES[0]), egui::Modifiers::NONE);
    h.click(pos(6.0, LANES[1]), egui::Modifiers::SHIFT);
    let act = h.drag(pos(9.0, LANES[1]) - Vec2::new(2.0, 0.0), pos(12.0, LANES[1]), egui::Modifiers::NONE);
    assert_eq!(h.apply(act), "Resize blocks");
    assert_eq!(spans(&h), vec![(0, 4.0, 10.0), (1, 4.0, 10.0), (2, 4.0, 9.0)]);
}

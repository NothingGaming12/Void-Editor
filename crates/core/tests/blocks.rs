//! The shared block rules, run once per block kind (zoom, blur, shake)
//! through the generic `Block` code and the per-kind wrappers: add, move,
//! trim, split, delete, overlap, ripple and a save/load round trip.

use void_core::file::{self, ProjectFile};
use void_core::{
    Block, BlockKind, BlurBlock, ClipId, Edge, Project, Rational, ShakeBlock, Source, SourceVideo, Time, ZoomBlock,
};

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

/// A project with one 30 s video clip on V1.
fn project() -> (Project, Vec<ClipId>) {
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let src = p.add_source(Source {
        id: 0,
        path: "/clips/a.mp4".into(),
        name: "a".into(),
        duration: secs(30.0),
        video: Some(SourceVideo {
            width: 1920,
            height: 1080,
            frame_rate: Rational::new(60, 1),
            codec: "h264".into(),
            bit_rate: 0,
            kind: Default::default(),
        }),
        audio: vec![],
        fingerprint: None,
    });
    let ids = p.append_source(src);
    (p, ids)
}

/// Add a block of kind `B` through its own `add_*` (blur stacks into a free
/// sub-lane where the others refuse an occupied start).
fn add<B: Block>(p: &mut Project, start: f64, len: f64) -> Option<ClipId> {
    match B::KIND {
        BlockKind::Zoom => p.add_zoom(secs(start), secs(len)),
        BlockKind::Blur => p.add_blur(secs(start), secs(len)),
        BlockKind::Shake => p.add_shake(secs(start), secs(len)),
    }
}

/// `(start, end)` of the block, in seconds.
fn span<B: Block>(p: &Project, id: ClipId) -> (f64, f64) {
    let b = p.block_of::<B>(id).expect("block exists");
    (b.start().as_seconds(), b.end().as_seconds())
}

fn starts<B: Block>(p: &Project) -> Vec<f64> {
    B::all(p).iter().map(|b| b.start().as_seconds()).collect()
}

/// Runs `$test::<B>()` for every block kind.
macro_rules! for_every_kind {
    ($($name:ident => $test:ident;)*) => {$(
        mod $name {
            use super::*;
            #[test]
            fn zoom() {
                $test::<ZoomBlock>();
            }
            #[test]
            fn blur() {
                $test::<BlurBlock>();
            }
            #[test]
            fn shake() {
                $test::<ShakeBlock>();
            }
        }
    )*};
}

for_every_kind! {
    add => add_registers_a_block;
    moves => move_stops_at_neighbours_and_zero;
    trims => trim_stops_at_neighbours_zero_and_a_frame;
    splits => splitting_clips_leaves_blocks_alone;
    deletes => delete_removes_only_the_given_blocks;
    overlap => group_moves_stop_against_a_neighbour;
    clamp => drags_clamp_to_the_nearest_free_spot;
    ripple => ripple_edits_carry_blocks_and_cut_overlaps;
    ripple_cut => ripple_cut_drops_blocks_inside_a_range;
    round_trip => save_and_load_keep_blocks_byte_identical;
}

fn add_registers_a_block<B: Block>() {
    let (mut p, clips) = project();
    let id = add::<B>(&mut p, 4.0, 2.0).unwrap();
    assert_eq!(span::<B>(&p, id), (4.0, 6.0));
    assert_eq!(p.block_kind(id), Some(B::KIND));
    assert!(p.is_block(id) && !p.is_block(clips[0]));
    assert_eq!(p.blocks_in([id, clips[0]]), vec![id]);
    let s = p.block_span(id).unwrap();
    assert_eq!((s.id, s.kind, s.lane, s.start, s.end), (id, B::KIND, 0, secs(4.0), secs(6.0)));
    // Ids share the clip id space: a new block never reuses one.
    let other = add::<B>(&mut p, 10.0, 1.0).unwrap();
    assert!(other != id && !clips.contains(&other));
    // Less than a frame: refused. A negative start begins at zero.
    assert!(add::<B>(&mut p, 20.0, 0.001).is_none());
    let early = add::<B>(&mut p, -1.0, 1.0).unwrap();
    assert_eq!(span::<B>(&p, early).0, 0.0);
    assert_eq!(starts::<B>(&p), vec![0.0, 4.0, 10.0], "kept sorted by start");
}

fn move_stops_at_neighbours_and_zero<B: Block>() {
    let (mut p, _) = project();
    let a = add::<B>(&mut p, 2.0, 2.0).unwrap();
    let b = add::<B>(&mut p, 6.0, 2.0).unwrap();
    assert!(!p.move_block(a, secs(3.0), 0), "would overlap b");
    assert!(!p.move_block(a, secs(-3.0), 0), "before zero");
    assert!(!p.move_block(a, Time::ZERO, 0), "no change");
    assert!(p.move_block(a, secs(1.0), 0));
    assert_eq!(span::<B>(&p, a), (3.0, 5.0));
    // Past the neighbour into free space: allowed, and the order follows.
    assert!(p.move_block(a, secs(7.0), 0));
    assert_eq!(starts::<B>(&p), vec![6.0, 10.0]);
    assert_eq!(B::all(&p)[0].id(), b);
    // The per-kind wrapper does the same thing.
    let moved = match B::KIND {
        BlockKind::Zoom => p.move_zoom(a, secs(-1.0)),
        BlockKind::Blur => p.move_blur(a, secs(-1.0), 0),
        BlockKind::Shake => p.move_shake(a, secs(-1.0)),
    };
    assert!(moved);
    assert_eq!(span::<B>(&p, a), (9.0, 11.0));
}

fn trim_stops_at_neighbours_zero_and_a_frame<B: Block>() {
    let (mut p, _) = project();
    let frame = Time::from_frame(1, p.frame_rate);
    let a = add::<B>(&mut p, 2.0, 2.0).unwrap();
    let b = add::<B>(&mut p, 6.0, 2.0).unwrap();
    assert!(p.trim_block(a, Edge::End, secs(20.0)));
    assert_eq!(span::<B>(&p, a), (2.0, 6.0), "stops at b");
    assert!(!p.trim_block(b, Edge::Start, secs(0.0)), "already touching a");
    assert!(p.trim_block(a, Edge::Start, secs(-5.0)));
    assert_eq!(span::<B>(&p, a).0, 0.0, "stops at zero");
    assert!(p.trim_block(b, Edge::End, secs(0.0)));
    assert_eq!(p.block_of::<B>(b).unwrap().duration(), frame, "at least a frame");
    assert!(p.trim_block(b, Edge::End, secs(7.0)));
    // Group resize: every edge by the same amount.
    assert!(p.trim_blocks(&[a, b], Edge::End, secs(-0.5)));
    assert_eq!((span::<B>(&p, a).1, span::<B>(&p, b).1), (5.5, 6.5));
    // A missing id is not trimmed.
    assert!(!p.trim_block(9999, Edge::End, secs(1.0)));
}

fn splitting_clips_leaves_blocks_alone<B: Block>() {
    let (mut p, clips) = project();
    let id = add::<B>(&mut p, 4.0, 4.0).unwrap();
    let before = p.block_of::<B>(id).unwrap().clone();
    let right = p.split(&clips, secs(6.0));
    assert_eq!(right.len(), 1);
    assert_eq!(p.block_of::<B>(id), Some(&before), "blocks have no split; a razor cut keeps them whole");
}

fn delete_removes_only_the_given_blocks<B: Block>() {
    let (mut p, clips) = project();
    let a = add::<B>(&mut p, 1.0, 1.0).unwrap();
    let b = add::<B>(&mut p, 3.0, 1.0).unwrap();
    let zoom = p.add_zoom(secs(20.0), secs(1.0)).unwrap();
    let blur = p.add_blur(secs(20.0), secs(1.0)).unwrap();
    let shake = p.add_shake(secs(20.0), secs(1.0)).unwrap();
    assert!(p.delete_blocks(&[a, clips[0]]));
    assert!(p.block_of::<B>(a).is_none() && p.block_of::<B>(b).is_some());
    assert!(p.clip(clips[0]).is_some(), "delete_blocks leaves clips alone");
    assert!(!p.delete_blocks(&[a]), "already gone");
    // Every kind in one call.
    assert!(p.delete_blocks(&[zoom, blur, shake]));
    assert!(p.zoom(zoom).is_none() && p.blur(blur).is_none() && p.shake(shake).is_none());
    assert_eq!(B::all(&p).len(), 1);
}

fn group_moves_stop_against_a_neighbour<B: Block>() {
    let (mut p, _) = project();
    let a = add::<B>(&mut p, 0.0, 2.0).unwrap();
    let b = add::<B>(&mut p, 5.0, 2.0).unwrap();
    // A block of another kind at the same time is no obstacle.
    let other =
        if B::KIND == BlockKind::Zoom { p.add_shake(secs(2.0), secs(3.0)) } else { p.add_zoom(secs(2.0), secs(3.0)) };
    assert!(other.is_some());
    assert!(p.blocks_can_move(&[a], secs(1.0)));
    assert!(!p.blocks_can_move(&[a], secs(4.0)), "overlaps b");
    assert!(!p.blocks_can_move(&[a], secs(-1.0)), "before zero");
    assert_eq!(p.block_move_limit(&[a], secs(10.0)), secs(3.0));
    assert!(p.move_blocks(&[a], secs(4.0)));
    assert_eq!(span::<B>(&p, a), (3.0, 5.0), "stops against b");
    assert!(p.move_blocks(&[a], secs(7.0)));
    assert_eq!(span::<B>(&p, a), (10.0, 12.0), "a free spot past b is taken whole");
    assert!(p.move_blocks(&[a], secs(-9.0)));
    assert!(p.move_blocks(&[a, b], secs(-2.0)));
    assert_eq!((span::<B>(&p, a).0, span::<B>(&p, b).0), (0.0, 4.0), "together, until a reaches zero");
}

fn drags_clamp_to_the_nearest_free_spot<B: Block>() {
    let (mut p, _) = project();
    let a = add::<B>(&mut p, 2.0, 2.0).unwrap();
    let b = add::<B>(&mut p, 6.0, 2.0).unwrap();
    add::<B>(&mut p, 12.0, 2.0).unwrap();
    // Free: the whole way, past a neighbour too.
    assert_eq!(p.block_move_clamp(a, secs(1.0), 0), Some(secs(1.0)));
    assert_eq!(p.block_move_clamp(a, secs(6.0), 0), Some(secs(6.0)));
    // Before zero: flush against zero.
    assert_eq!(p.block_move_clamp(a, secs(-5.0), 0), Some(secs(-2.0)));
    // Into the right neighbour (6-8): flush against it.
    assert_eq!(p.block_move_clamp(a, secs(3.0), 0), Some(secs(2.0)));
    // Past it into the next (12-14): flush against that one, in the gap.
    assert_eq!(p.block_move_clamp(a, secs(9.0), 0), Some(secs(8.0)));
    // Into the left neighbour (2-4): flush against its end.
    assert_eq!(p.block_move_clamp(b, secs(-3.0), 0), Some(secs(-2.0)));
    // A sub-lane that can't exist: refused.
    assert_eq!(p.block_move_clamp(a, secs(1.0), B::LANES), None);
    // Groups clamp by the most restrictive block.
    assert_eq!(p.blocks_move_clamp(&[a, b], secs(5.0)), Some(secs(4.0)));
    assert_eq!(p.blocks_move_clamp(&[a, b], secs(-5.0)), Some(secs(-2.0)));
    assert!(p.move_blocks(&[a, b], secs(-5.0)));
    assert_eq!(starts::<B>(&p), vec![0.0, 4.0, 12.0]);
}

fn ripple_edits_carry_blocks_and_cut_overlaps<B: Block>() {
    let (mut p, clips) = project();
    let right = p.split(&clips, secs(10.0));
    let late = add::<B>(&mut p, 15.0, 3.0).unwrap();
    p.ripple_delete(&clips);
    assert_eq!(p.clip(right[0]).unwrap().1.start, Time::ZERO);
    assert_eq!(span::<B>(&p, late), (5.0, 8.0), "moves left with the clips");
    // A later block shifted onto an earlier one loses its head.
    let early = add::<B>(&mut p, 1.0, 2.0).unwrap();
    p.shift_after(secs(4.0), secs(-3.0), &[]);
    assert_eq!(span::<B>(&p, early), (1.0, 3.0), "starts before the cut: stays");
    assert_eq!(span::<B>(&p, late), (3.0, 5.0), "cut where the earlier one ends");
}

fn ripple_cut_drops_blocks_inside_a_range<B: Block>() {
    let (mut p, _) = project();
    add::<B>(&mut p, 11.0, 1.0).unwrap();
    let kept = add::<B>(&mut p, 20.0, 2.0).unwrap();
    assert_eq!(p.ripple_cut(&[(secs(10.0), secs(13.0))]), secs(3.0));
    assert_eq!(B::all(&p).len(), 1, "the block inside the range goes with it");
    assert_eq!(span::<B>(&p, kept), (17.0, 19.0));
}

fn save_and_load_keep_blocks_byte_identical<B: Block>() {
    let (mut p, _) = project();
    let a = add::<B>(&mut p, 1.0, 2.0).unwrap();
    add::<B>(&mut p, 5.0, 2.0).unwrap();
    p.trim_block(a, Edge::Start, secs(1.5));
    let text = file::to_string(&ProjectFile::new(p.clone()));
    let loaded = file::from_str(&text).unwrap();
    assert_eq!(loaded.project, p);
    assert_eq!(file::to_string(&loaded), text);
}

/// The blur lane's stacking, which the one-lane kinds don't have: a lane
/// change closes an emptied sub-lane, and a group move keeps every block in
/// its own sub-lane.
#[test]
fn blur_sub_lanes_close_up_and_group_moves_keep_rows() {
    let (mut p, _) = project();
    let a = p.add_blur(secs(0.0), secs(4.0)).unwrap();
    let b = p.add_blur(secs(2.0), secs(4.0)).unwrap();
    assert_eq!(p.block_span(b).unwrap().lane, 1);
    assert!(!p.move_block(a, Time::ZERO, 1), "overlaps b");
    assert!(p.move_block(a, secs(10.0), 1));
    assert_eq!((p.blur(a).unwrap().lane, p.blur(b).unwrap().lane), (0, 0), "lane 0 emptied and closed");
    assert!(!p.move_block(a, Time::ZERO, void_core::MAX_BLUR_LANES), "no lane there");
    let c = p.add_blur(secs(2.0), secs(1.0)).unwrap();
    assert!(p.move_blocks(&[b, c], secs(1.0)));
    assert_eq!((p.blur(b).unwrap().lane, p.blur(c).unwrap().lane), (0, 1));
    // A zoom or shake id can't change lanes.
    let z = p.add_zoom(secs(0.0), secs(1.0)).unwrap();
    assert!(!p.move_block(z, Time::ZERO, 1));
}

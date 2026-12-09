//! The drag in progress, frame by frame: one handler per gesture computes
//! the edit it would make with the pointer where it is now (drawn as a live
//! preview) and the hints to draw (snap line, refused positions, selection box).

use super::*;

impl TimelineView {
    /// The live update of the gesture in progress.
    pub(super) fn drag_update(
        &self,
        ui: &egui::Ui,
        cx: &FrameCtx,
        pointer: Option<Pos2>,
        player: &mut Player,
        selection: &mut BTreeSet<ClipId>,
    ) -> LiveGesture {
        let mut live = LiveGesture::default();
        match &self.drag {
            Drag::None => {}
            Drag::Scrub => self.drag_scrub(cx, pointer, player),
            Drag::Trim { clip, edge, ripple } => self.drag_trim(cx, pointer, clip, edge, ripple, &mut live),
            Drag::Fade { clip, edge } => self.drag_fade(ui, cx, pointer, clip, edge, &mut live),
            Drag::EdgeFade { clip, edge } => self.drag_edge_fade(ui, cx, pointer, clip, edge, &mut live),
            Drag::Transition { ids, cut } => self.drag_transition(ui, cx, pointer, ids, cut, &mut live),
            Drag::ZoomTrim { id, edge, group } | Drag::BlurTrim { id, edge, group } if group.len() > 1 => {
                self.drag_trim_blocks(ui, cx, pointer, id, edge, group, &mut live)
            }
            Drag::ZoomMove { id, grab, group } | Drag::BlurMove { id, grab, group } if group.len() > 1 => {
                self.drag_move_blocks(ui, cx, pointer, id, grab, group, &mut live)
            }
            Drag::BoxSelect { from, keep } => self.drag_box_select(cx, pointer, from, keep, selection, &mut live),
            Drag::ZoomTrim { id, edge, .. } | Drag::BlurTrim { id, edge, .. } => {
                self.drag_trim_block(ui, cx, pointer, id, edge, &mut live)
            }
            Drag::ZoomMove { id, grab, .. } | Drag::BlurMove { id, grab, .. } => {
                self.drag_move_block(ui, cx, pointer, id, grab, &mut live)
            }
            Drag::Move { ids, grab, row, kind } => {
                self.drag_move_clips(ui, cx, pointer, ids, grab, row, kind, &mut live)
            }
        }
        live
    }

    /// Scrubbing: the playhead follows the pointer.
    fn drag_scrub(&self, cx: &FrameCtx, pointer: Option<Pos2>, player: &mut Player) {
        let lanes = cx.area.lanes;
        if let Some(p) = pointer {
            player.seek(self.time_at(lanes, p.x).max(Time::ZERO));
        }
    }

    /// Trimming a clip edge (with its linked clips; a ripple trim with Ctrl), snapped.
    fn drag_trim(
        &self,
        cx: &FrameCtx,
        pointer: Option<Pos2>,
        clip: &ClipId,
        edge: &Edge,
        ripple: &bool,
        live: &mut LiveGesture,
    ) {
        let (base, lanes, playhead, snapping) = (cx.base, cx.area.lanes, cx.playhead, cx.snapping);
        if let (Some(p), Some((_, c))) = (pointer, base.clip(*clip)) {
            let group = base.with_links(&[*clip]);
            let (t, snapped) = self.snap(base, self.time_at(lanes, p.x), &group, playhead, snapping);
            live.snap_line = snapped;
            let mut edited = base.clone();
            let _ = c;
            edited.trim(*clip, *edge, t, *ripple);
            live.preview = Some(edited);
        }
    }

    /// A fade handle of an audio or text clip: the fade length, in whole frames.
    fn drag_fade(
        &self,
        ui: &egui::Ui,
        cx: &FrameCtx,
        pointer: Option<Pos2>,
        clip: &ClipId,
        edge: &Edge,
        live: &mut LiveGesture,
    ) {
        let (base, lanes) = (cx.base, cx.area.lanes);
        if let (Some(p), Some((_, c))) = (pointer, base.clip(*clip)) {
            let fps = base.frame_rate;
            let t = self.time_at(lanes, p.x);
            let len = match edge {
                Edge::Start => t - c.start,
                Edge::End => c.end() - t,
            };
            let len = Time::from_frame(len.to_frame(fps).max(0), fps);
            let mut edited = base.clone();
            edited.set_fade(*clip, *edge, len);
            live.preview = Some(edited);
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
    }

    /// The inner end of a fade from / to black: its length (at least a frame), snapped.
    fn drag_edge_fade(
        &self,
        ui: &egui::Ui,
        cx: &FrameCtx,
        pointer: Option<Pos2>,
        clip: &ClipId,
        edge: &Edge,
        live: &mut LiveGesture,
    ) {
        let (base, lanes, playhead, snapping) = (cx.base, cx.area.lanes, cx.playhead, cx.snapping);
        if let (Some(p), Some((_, c))) = (pointer, base.clip(*clip)) {
            let fps = base.frame_rate;
            let group = base.with_links(&[*clip]);
            let (t, snapped) = self.snap(base, self.time_at(lanes, p.x), &group, playhead, snapping);
            live.snap_line = snapped;
            let len = match edge {
                Edge::Start => t - c.start,
                Edge::End => c.end() - t,
            };
            let len = Time::from_frame(len.to_frame(fps).max(1), fps);
            let mut edited = base.clone();
            edited.set_edge_fade(*clip, *edge, len, true);
            live.preview = Some(edited);
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
    }

    /// An end of a transition's box: its length, symmetric about the cut.
    fn drag_transition(
        &self,
        ui: &egui::Ui,
        cx: &FrameCtx,
        pointer: Option<Pos2>,
        ids: &[void_core::TransitionId],
        cut: &Time,
        live: &mut LiveGesture,
    ) {
        let (base, lanes, playhead, snapping) = (cx.base, cx.area.lanes, cx.playhead, cx.snapping);
        if let Some(p) = pointer
            && let Some(t) = ids.first().and_then(|id| base.transition(*id))
        {
            // The pointer's distance from the cut is half the length;
            // both ends sit that far from it, so snapping the half to
            // the distance of any edit point (clip edges, the playhead,
            // other transitions' ends) aligns whichever end is nearest.
            let fps = base.frame_rate;
            let mut half = Time((self.time_at(lanes, p.x) - *cut).0.abs());
            if snapping {
                let tol = Time::from_seconds((SNAP_PX / self.px_per_sec) as f64);
                let frame = Time::from_frame(1, fps);
                let best = self
                    .snap_targets(base, ids, playhead)
                    .into_iter()
                    .map(|e| (e, Time((e - *cut).0.abs())))
                    .filter(|(_, d)| *d >= frame && (*d - half).0.abs() <= tol.0)
                    .min_by_key(|(_, d)| (*d - half).0.abs());
                if let Some((e, d)) = best {
                    half = d;
                    live.snap_line = Some(e);
                }
            }
            let half = Time::from_frame(half.to_frame(fps).max(1), fps);
            let mut edited = base.clone();
            edited.set_transition(ids, t.transition.kind, Time(half.0 * 2));
            live.preview = Some(edited);
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
    }

    /// An edge of several selected blocks: each moves by the grabbed one's amount.
    #[allow(clippy::too_many_arguments)]
    fn drag_trim_blocks(
        &self,
        ui: &egui::Ui,
        cx: &FrameCtx,
        pointer: Option<Pos2>,
        id: &ClipId,
        edge: &Edge,
        group: &[ClipId],
        live: &mut LiveGesture,
    ) {
        let (base, lanes, playhead, snapping) = (cx.base, cx.area.lanes, cx.playhead, cx.snapping);
        // Every selected block's edge moves by the grabbed one's amount.
        let at = block_span(base, *id);
        if let (Some(p), Some((start, end))) = (pointer, at) {
            let (t, snapped) = self.snap(base, self.time_at(lanes, p.x), group, playhead, snapping);
            live.snap_line = snapped;
            let from = if *edge == Edge::Start { start } else { end };
            let mut edited = base.clone();
            edited.trim_blocks(group, *edge, t - from);
            live.preview = Some(edited);
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
    }

    /// Several selected blocks moving together.
    #[allow(clippy::too_many_arguments)]
    fn drag_move_blocks(
        &self,
        ui: &egui::Ui,
        cx: &FrameCtx,
        pointer: Option<Pos2>,
        id: &ClipId,
        grab: &Time,
        group: &[ClipId],
        live: &mut LiveGesture,
    ) {
        let (base, lanes, playhead, snapping) = (cx.base, cx.area.lanes, cx.playhead, cx.snapping);
        let span = block_span(base, *id);
        if let (Some(p), Some((start, end))) = (pointer, span) {
            let raw = self.time_at(lanes, p.x) - *grab;
            let fits = |d| base.blocks_move_clamp(group, d) == Some(d);
            let (delta, snapped) = self.snap_move(base, group, &[start, end], raw, playhead, snapping, fits);
            // Moves the whole way when it fits, else up against what is in
            // the way (zero or the nearest block towards the pointer).
            let clamped = base.blocks_move_clamp(group, delta).unwrap_or(Time::ZERO);
            live.snap_line = snapped.filter(|_| clamped == delta);
            let mut edited = base.clone();
            if edited.move_blocks(group, clamped) {
                live.preview = Some(edited);
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
    }

    /// The selection box: every block it touches, plus `keep`.
    fn drag_box_select(
        &self,
        cx: &FrameCtx,
        pointer: Option<Pos2>,
        from: &Pos2,
        keep: &[ClipId],
        selection: &mut BTreeSet<ClipId>,
        live: &mut LiveGesture,
    ) {
        let (base, base_layout, lanes) = (cx.base, cx.layout, cx.area.lanes);
        if let Some(p) = pointer {
            let rect = Rect::from_two_pos(*from, p);
            live.select_box = Some(rect);
            *selection = keep.iter().copied().collect();
            selection.extend(self.blocks_in_rect(base, base_layout, lanes, rect));
        }
    }

    /// An edge of one zoom, blur or shake block, snapped.
    fn drag_trim_block(
        &self,
        ui: &egui::Ui,
        cx: &FrameCtx,
        pointer: Option<Pos2>,
        id: &ClipId,
        edge: &Edge,
        live: &mut LiveGesture,
    ) {
        let (base, lanes, playhead, snapping) = (cx.base, cx.area.lanes, cx.playhead, cx.snapping);
        if let Some(p) = pointer {
            let (t, snapped) = self.snap(base, self.time_at(lanes, p.x), &[*id], playhead, snapping);
            live.snap_line = snapped;
            let mut edited = base.clone();
            edited.trim_block(*id, *edge, t);
            live.preview = Some(edited);
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
    }

    /// One zoom, blur or shake block along its lane (a blur block also
    /// between sub-lanes); a move into a neighbour or before zero clamps, and
    /// only one with no room on the way is refused (danger colour).
    fn drag_move_block(
        &self,
        ui: &egui::Ui,
        cx: &FrameCtx,
        pointer: Option<Pos2>,
        id: &ClipId,
        grab: &Time,
        live: &mut LiveGesture,
    ) {
        let (base, base_layout, lanes, playhead, snapping) =
            (cx.base, cx.layout, cx.area.lanes, cx.playhead, cx.snapping);
        let blur = matches!(self.drag, Drag::BlurMove { .. });
        let span = block_span(base, *id);
        let shake = base.shake(*id).is_some();
        if let (Some(p), Some((start, end))) = (pointer, span) {
            let raw = self.time_at(lanes, p.x) - *grab;
            // A blur block also follows the pointer between sub-lanes.
            let from = base.blur(*id).map_or(0, |b| b.lane);
            let lane = base_layout
                .iter()
                .find(|l| blur && l.blur)
                .map_or(from, |l| blur_lane_at(l.rect, p.y, base.blur_lanes()));
            let fits = |d| base.block_move_clamp(*id, d, lane) == Some(d);
            let (delta, snapped) = self.snap_move(base, &[*id], &[start, end], raw, playhead, snapping, fits);
            match base.block_move_clamp(*id, delta, lane) {
                // Where it fits, or up against zero or the block in the way.
                Some(clamped) => {
                    live.snap_line = snapped.filter(|_| clamped == delta);
                    let mut edited = base.clone();
                    if edited.move_block(*id, clamped, lane) {
                        live.preview = Some(edited);
                    }
                }
                // No room on the way (e.g. straight onto a block in another
                // sub-lane): show it in the danger colour.
                None if delta != Time::ZERO || (lane != from && lane < base.blur_lanes()) => {
                    live.invalid_zoom = Some((start + delta, end + delta, blur, shake, lane));
                }
                None => {}
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
    }

    /// Moving clips in time and between tracks, whichever moving edge lands
    /// closest to a snap point snapped. A move into a neighbour or before zero
    /// clamps (flush against it); only one with no room on the way is
    /// refused and shown in the danger colour.
    #[allow(clippy::too_many_arguments)]
    fn drag_move_clips(
        &self,
        ui: &egui::Ui,
        cx: &FrameCtx,
        pointer: Option<Pos2>,
        ids: &[ClipId],
        grab: &Time,
        row: &usize,
        kind: &TrackKind,
        live: &mut LiveGesture,
    ) {
        let (base, base_layout, lanes, playhead, snapping) =
            (cx.base, cx.layout, cx.area.lanes, cx.playhead, cx.snapping);
        if let Some(p) = pointer {
            let raw = self.time_at(lanes, p.x) - *grab;
            let (vt, at) = self.track_deltas(base, base_layout, p, *row, *kind);
            let edges: Vec<Time> =
                ids.iter().filter_map(|id| base.clip(*id)).flat_map(|(_, c)| [c.start, c.end()]).collect();
            // Snap whichever moving edge lands closest to a snap point (where that fits).
            let fits = |d| base.clip_move_clamp(ids, d, vt, at) == Some(d);
            let (delta, snapped) = self.snap_move(base, ids, &edges, raw, playhead, snapping, fits);
            match base.clip_move_clamp(ids, delta, vt, at) {
                // Where it fits, or up against zero or the clip in the way
                // (the group keeps its shape: its most restrictive clip decides).
                Some(clamped) => {
                    live.snap_line = snapped.filter(|_| clamped == delta);
                    let mut edited = base.clone();
                    if (clamped != Time::ZERO || vt != 0 || at != 0) && edited.move_clips(ids, clamped, vt, at) {
                        live.preview = Some(edited);
                    }
                }
                None => {
                    // No room on the way: show where it would go, in the danger colour.
                    live.invalid_ghost = Some(
                        ids.iter()
                            .filter_map(|id| base.clip(*id))
                            .filter_map(|(t, c)| {
                                let row = base_layout.iter().position(|l| l.track == Some(t.id))?;
                                Some((row, c.start + delta, c.end() + delta))
                            })
                            .collect(),
                    );
                }
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
    }
}

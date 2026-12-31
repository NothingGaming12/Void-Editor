//! Hit-testing: what is under the pointer (clips and their trim edges and
//! fade handles, transition and fade boxes, zoom/blur/shake blocks), and the
//! groups a press acts on.

use super::*;

/// Start and end of the zoom, blur or shake block `id`.
pub(super) fn block_span(project: &Project, id: ClipId) -> Option<(Time, Time)> {
    project.block_span(id).map(|s| (s.start, s.end))
}

/// The blocks a drag on block `id` acts on: every selected zoom/blur block
/// when `id` is one of several selected, else `id` alone.
pub(super) fn block_group(project: &Project, selection: &BTreeSet<ClipId>, id: ClipId) -> Vec<ClipId> {
    let mut group = project.blocks_in(selection.iter().copied());
    if !group.contains(&id) {
        group = vec![id];
    }
    group.sort();
    group
}

/// Whether `edge` of `clip` is a cut inside a speed ramp (a piece carries on
/// from or into a neighbour; see `Project::continues`).
pub(super) fn ramp_inner(track: &Track, clip: &Clip, edge: Edge) -> bool {
    clip.ramp.is_some()
        && track.clips.iter().any(|o| match edge {
            Edge::Start => Project::continues(o, clip),
            Edge::End => Project::continues(clip, o),
        })
}

pub(super) struct Hit {
    pub(super) clip: ClipId,
    pub(super) edge: Option<Edge>,
    /// A fade handle (audio clips) rather than a trim edge.
    pub(super) fade: Option<Edge>,
    pub(super) row: usize,
}

impl TimelineView {
    /// Clip (and edge, if within grabbing distance) under `p`.
    pub(super) fn hit(&self, project: &Project, layout: &[RowLayout], lanes: Rect, p: Pos2) -> Option<Hit> {
        if !lanes.contains(p) {
            return None;
        }
        let (row, l) = layout.iter().enumerate().find(|(_, l)| l.rect.contains(p))?;
        let track = project.track(l.track?)?;
        let t = self.time_at(lanes, p.x);
        let tol = Time::from_seconds((EDGE_PX / self.px_per_sec) as f64);
        // Fade handles (audio and text clips, top strip) take priority over trim edges.
        if p.y <= l.rect.top() + label_h() {
            for c in track.clips.iter().filter(|c| track.kind == TrackKind::Audio || c.is_text()) {
                let (x0, x1) = (self.x(lanes, c.start), self.x(lanes, c.end()));
                if x1 - x0 < 4.0 * FADE_HANDLE {
                    continue;
                }
                let hx_in = x0 + (c.fade_in.as_seconds() as f32 * self.px_per_sec).max(FADE_HANDLE);
                let hx_out = x1 - (c.fade_out.as_seconds() as f32 * self.px_per_sec).max(FADE_HANDLE);
                if (p.x - hx_in).abs() <= FADE_HANDLE && !ramp_inner(track, c, Edge::Start) {
                    return Some(Hit { clip: c.id, edge: None, fade: Some(Edge::Start), row });
                }
                if (p.x - hx_out).abs() <= FADE_HANDLE && !ramp_inner(track, c, Edge::End) {
                    return Some(Hit { clip: c.id, edge: None, fade: Some(Edge::End), row });
                }
            }
        }
        // Edges first (a hit just outside the clip still grabs its edge).
        for c in &track.clips {
            let (x0, x1) = (self.x(lanes, c.start), self.x(lanes, c.end()));
            if x1 - x0 < 3.0 * EDGE_PX {
                continue;
            }
            // The cuts inside a speed ramp are not edit points: trimming
            // there would break the ramp up.
            if (p.x - x0).abs() <= EDGE_PX && !ramp_inner(track, c, Edge::Start) {
                return Some(Hit { clip: c.id, edge: Some(Edge::Start), fade: None, row });
            }
            if (p.x - x1).abs() <= EDGE_PX && !ramp_inner(track, c, Edge::End) {
                return Some(Hit { clip: c.id, edge: Some(Edge::End), fade: None, row });
            }
        }
        let _ = tol;
        track.clip_at(t).map(|c| Hit { clip: c.id, edge: None, fade: None, row })
    }

    /// The fade box under `p`: its clip and edge. With `inner_only` just the
    /// end away from the clip's edge (the handle that sets the length; all of
    /// a narrow box), else anywhere on the box.
    pub(super) fn edge_fade_hit(
        &self,
        project: &Project,
        layout: &[RowLayout],
        lanes: Rect,
        p: Pos2,
        inner_only: bool,
    ) -> Option<(ClipId, Edge)> {
        if !lanes.contains(p) {
            return None;
        }
        let row = layout.iter().find(|l| l.track.is_some() && l.rect.contains(p))?;
        let track = project.track(row.track?)?;
        if track.kind != TrackKind::Video {
            return None;
        }
        track.clips.iter().filter(|c| !c.is_synthetic()).find_map(|c| {
            [Edge::Start, Edge::End].into_iter().find_map(|edge| {
                let rect = self.edge_fade_rect(lanes, row.rect, c, edge)?.expand2(Vec2::new(EDGE_PX / 2.0, 0.0));
                if !rect.contains(p) {
                    return None;
                }
                let inner = match edge {
                    Edge::Start => rect.right() - p.x <= EDGE_PX * 1.5,
                    Edge::End => p.x - rect.left() <= EDGE_PX * 1.5,
                };
                (!inner_only || inner || rect.width() < 4.0 * EDGE_PX).then_some((c.id, edge))
            })
        })
    }

    /// The transition whose box is under `p`, and the end of the box if `p`
    /// is within grabbing distance of one (a narrow box is all ends: the
    /// half the pointer is in).
    pub(super) fn transition_hit(
        &self,
        project: &Project,
        layout: &[RowLayout],
        lanes: Rect,
        p: Pos2,
    ) -> Option<(void_core::PlacedTransition, Option<Edge>)> {
        if !lanes.contains(p) {
            return None;
        }
        let row = layout.iter().find(|l| l.track.is_some() && l.rect.contains(p))?;
        let track = row.track?;
        project.transitions().into_iter().filter(|t| t.track == track).find_map(|t| {
            let rect = self.transition_rect(lanes, row.rect, &t).expand2(Vec2::new(EDGE_PX / 2.0, 0.0));
            if !rect.contains(p) {
                return None;
            }
            let edge = if rect.width() < 4.0 * EDGE_PX {
                Some(if p.x < rect.center().x { Edge::Start } else { Edge::End })
            } else if p.x - rect.left() <= EDGE_PX * 1.5 {
                Some(Edge::Start)
            } else if rect.right() - p.x <= EDGE_PX * 1.5 {
                Some(Edge::End)
            } else {
                None
            };
            Some((t, edge))
        })
    }

    /// The zoom, blur or shake block (and edge, if within grabbing distance)
    /// under `p` on its lane (the rows without a track); the flag is `true`
    /// for a blur block (zoom and shake blocks share their drags).
    pub(super) fn lane_hit(
        &self,
        project: &Project,
        layout: &[RowLayout],
        lanes: Rect,
        p: Pos2,
    ) -> Option<(ClipId, Option<Edge>, bool)> {
        if !lanes.contains(p) {
            return None;
        }
        let row = layout.iter().find(|l| l.track.is_none() && l.rect.contains(p))?;
        // Blur rows: only the sub-lane under the pointer.
        let lane = if row.blur { ((p.y - row.rect.top()) / blur_lane_h()).floor().max(0.0) as u32 } else { 0 };
        let spans = project.block_spans().filter(|b| b.kind == row.kind() && b.lane == lane);
        for void_core::BlockSpan { id, start, end, .. } in spans {
            let (x0, x1) = (self.x(lanes, start), self.x(lanes, end));
            if x1 - x0 >= 3.0 * EDGE_PX {
                if (p.x - x0).abs() <= EDGE_PX {
                    return Some((id, Some(Edge::Start), row.blur));
                }
                if (p.x - x1).abs() <= EDGE_PX {
                    return Some((id, Some(Edge::End), row.blur));
                }
            }
            if p.x >= x0 && p.x <= x1 {
                return Some((id, None, row.blur));
            }
        }
        None
    }

    /// Zoom, blur and shake blocks whose drawn rectangles touch `rect` (a selection box).
    pub(super) fn blocks_in_rect(
        &self,
        project: &Project,
        layout: &[RowLayout],
        lanes: Rect,
        rect: Rect,
    ) -> Vec<ClipId> {
        let mut found = vec![];
        let span = |start: Time, end: Time, row: Rect| {
            Rect::from_min_max(Pos2::new(self.x(lanes, start), row.top()), Pos2::new(self.x(lanes, end), row.bottom()))
        };
        for l in layout.iter().filter(|l| l.track.is_none()) {
            for b in project.block_spans().filter(|b| b.kind == l.kind()) {
                let row = if l.blur { blur_lane_rect(l.rect, b.lane) } else { l.rect };
                if span(b.start, b.end, row).intersects(rect) {
                    found.push(b.id);
                }
            }
        }
        found
    }
}

//! Several effect-lane blocks edited together: zoom, blur and shake blocks
//! (they share the clip id space) moved or resized as one selection. Each
//! block stays in its own row (the zoom lane, its blur sub-lane, or the
//! shake lane) and keeps
//! that row's rules: no overlap with the row's other blocks, nothing before
//! zero, at least one frame long.

use crate::{ClipId, Edge, Project, Time};

/// The row a block lives in.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Row {
    Zoom,
    Blur(u32),
    Shake,
}

#[derive(Copy, Clone, Debug)]
struct Span {
    id: ClipId,
    row: Row,
    start: Time,
    end: Time,
}

impl Project {
    /// Every zoom and blur block with its row.
    fn block_spans(&self) -> Vec<Span> {
        let zooms = self.zooms.iter().map(|z| Span { id: z.id, row: Row::Zoom, start: z.start, end: z.end() });
        let blurs = self.blurs.iter().map(|b| Span { id: b.id, row: Row::Blur(b.lane), start: b.start, end: b.end() });
        let shakes = self.shakes.iter().map(|b| Span { id: b.id, row: Row::Shake, start: b.start, end: b.end() });
        zooms.chain(blurs).chain(shakes).collect()
    }

    /// Whether `id` is a zoom, blur or shake block.
    pub fn is_block(&self, id: ClipId) -> bool {
        self.zoom(id).is_some() || self.blur(id).is_some() || self.shake(id).is_some()
    }

    /// The zoom, blur and shake blocks among `ids`, in no particular order.
    pub fn blocks_in(&self, ids: impl IntoIterator<Item = ClipId>) -> Vec<ClipId> {
        ids.into_iter().filter(|&id| self.is_block(id)).collect()
    }

    /// Whether moving the blocks `ids` by `delta` keeps every row free of
    /// overlaps and every block at or after zero.
    pub fn blocks_can_move(&self, ids: &[ClipId], delta: Time) -> bool {
        let spans = self.block_spans();
        let moving: Vec<Span> = spans.iter().filter(|s| ids.contains(&s.id)).copied().collect();
        !moving.is_empty()
            && moving.iter().all(|m| {
                let (start, end) = (m.start + delta, m.end + delta);
                start >= Time::ZERO
                    && !spans.iter().any(|o| !ids.contains(&o.id) && o.row == m.row && o.start < end && o.end > start)
            })
    }

    /// The part of `delta` the blocks `ids` can move together before one of
    /// them reaches zero or a block of its row that isn't moving (they stop
    /// there; they never jump over it). Same sign as `delta`, or zero.
    pub fn block_move_limit(&self, ids: &[ClipId], delta: Time) -> Time {
        let spans = self.block_spans();
        let mut d = delta;
        for m in spans.iter().filter(|s| ids.contains(&s.id)) {
            if d < Time::ZERO {
                d = d.max(Time::ZERO - m.start);
            }
            for o in spans.iter().filter(|o| !ids.contains(&o.id) && o.row == m.row) {
                if d > Time::ZERO && o.start >= m.end {
                    d = d.min(o.start - m.end);
                } else if d < Time::ZERO && o.end <= m.start {
                    d = d.max(o.end - m.start);
                }
            }
        }
        if (d > Time::ZERO) != (delta > Time::ZERO) { Time::ZERO } else { d }
    }

    /// Move the blocks `ids` by `delta` together, each in its own row: the
    /// whole `delta` when it fits, else as far as they can go towards it
    /// ([`Self::block_move_limit`]). Returns whether anything moved.
    pub fn move_blocks(&mut self, ids: &[ClipId], delta: Time) -> bool {
        let delta = if self.blocks_can_move(ids, delta) { delta } else { self.block_move_limit(ids, delta) };
        if delta == Time::ZERO || !self.blocks_can_move(ids, delta) {
            return false;
        }
        for z in self.zooms.iter_mut().filter(|z| ids.contains(&z.id)) {
            z.start += delta;
        }
        for b in self.blurs.iter_mut().filter(|b| ids.contains(&b.id)) {
            b.start += delta;
        }
        for b in self.shakes.iter_mut().filter(|b| ids.contains(&b.id)) {
            b.start += delta;
        }
        self.zooms.sort_by_key(|z| z.start);
        self.shakes.sort_by_key(|z| z.start);
        self.blurs.sort_by_key(|b| (b.lane, b.start));
        true
    }

    /// The part of `amount` by which `edge` of every block in `ids` can move:
    /// each keeps at least a frame, stays at or after zero and stops at the
    /// next block of its row (selected ones included: their other edge stays).
    pub fn block_trim_limit(&self, ids: &[ClipId], edge: Edge, amount: Time) -> Time {
        let frame = Time::from_frame(1, self.frame_rate);
        let spans = self.block_spans();
        let mut a = amount;
        for m in spans.iter().filter(|s| ids.contains(&s.id)) {
            let others = || spans.iter().filter(|o| o.id != m.id && o.row == m.row);
            match edge {
                Edge::End => {
                    a = a.max(frame - (m.end - m.start));
                    if let Some(next) = others().filter(|o| o.start >= m.end).map(|o| o.start).min() {
                        a = a.min(next - m.end);
                    }
                }
                Edge::Start => {
                    a = a.min((m.end - m.start) - frame);
                    let prev = others().filter(|o| o.end <= m.start).map(|o| o.end).max().unwrap_or(Time::ZERO);
                    a = a.max(prev - m.start);
                }
            }
        }
        if (a > Time::ZERO) != (amount > Time::ZERO) { Time::ZERO } else { a }
    }

    /// Move `edge` of every block in `ids` by the same amount (clamped by
    /// [`Self::block_trim_limit`], so all of them change alike). Eases are
    /// re-fitted as in a single trim. Returns whether anything changed.
    pub fn trim_blocks(&mut self, ids: &[ClipId], edge: Edge, amount: Time) -> bool {
        let a = self.block_trim_limit(ids, edge, amount);
        if a == Time::ZERO {
            return false;
        }
        let mut changed = false;
        for &id in ids {
            let at = |start: Time, end: Time| if edge == Edge::Start { start + a } else { end + a };
            if let Some(z) = self.zoom(id) {
                let to = at(z.start, z.end());
                changed |= self.trim_zoom(id, edge, to);
            } else if let Some(b) = self.blur(id) {
                let to = at(b.start, b.end());
                changed |= self.trim_blur(id, edge, to);
            } else if let Some(b) = self.shake(id) {
                let to = at(b.start, b.end());
                changed |= self.trim_shake(id, edge, to);
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use crate::{Edge, Project, Rational, Time};

    fn t(s: f64) -> Time {
        Time::from_seconds(s)
    }

    /// Zoom blocks at 0–2 and 5–7, blur blocks in three sub-lanes at 1–3,
    /// 1–3 and 4–6 (the "three blur styles" stacked).
    fn project() -> (Project, [crate::ClipId; 5]) {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let z1 = p.add_zoom(t(0.0), t(2.0)).unwrap();
        let z2 = p.add_zoom(t(5.0), t(2.0)).unwrap();
        let b1 = p.add_blur(t(1.0), t(2.0)).unwrap();
        let b2 = p.add_blur(t(1.0), t(2.0)).unwrap();
        let b3 = p.add_blur(t(1.0), t(2.0)).unwrap();
        assert_eq!([p.blur(b1).unwrap().lane, p.blur(b2).unwrap().lane, p.blur(b3).unwrap().lane], [0, 1, 2]);
        assert!(p.move_blur(b3, t(3.0), 2));
        (p, [z1, z2, b1, b2, b3])
    }

    fn span(p: &Project, id: crate::ClipId) -> (Time, Time) {
        p.zoom(id)
            .map(|z| (z.start, z.end()))
            .or_else(|| p.blur(id).map(|b| (b.start, b.end())))
            .or_else(|| span_of_shake(p, id))
            .unwrap()
    }

    #[test]
    fn selected_blocks_move_together_in_their_rows() {
        let (mut p, [z1, z2, b1, b2, b3]) = project();
        let ids = [b1, b2, b3];
        assert!(p.move_blocks(&ids, t(1.0)));
        assert_eq!(span(&p, b1), (t(2.0), t(4.0)));
        assert_eq!(span(&p, b2), (t(2.0), t(4.0)));
        assert_eq!(span(&p, b3), (t(5.0), t(7.0)));
        assert_eq!([p.blur(b1).unwrap().lane, p.blur(b2).unwrap().lane, p.blur(b3).unwrap().lane], [0, 1, 2]);
        // Zoom and blur blocks together.
        assert!(p.move_blocks(&[z1, b1], t(0.5)));
        assert_eq!(span(&p, z1), (t(0.5), t(2.5)));
        assert_eq!(span(&p, b1), (t(2.5), t(4.5)));
        assert_eq!(span(&p, z2), (t(5.0), t(7.0)), "unselected blocks stay");
    }

    #[test]
    fn moves_stop_at_neighbours_and_zero() {
        let (mut p, [z1, z2, b1, _, _]) = project();
        // z1 (0-2) can't go left at all; together nothing moves.
        assert_eq!(p.block_move_limit(&[z1, b1], t(-1.0)), Time::ZERO);
        assert!(!p.move_blocks(&[z1, b1], t(-1.0)));
        // 4 s would put z1 over z2 (5-7): it stops against it, 3 s along.
        assert!(!p.blocks_can_move(&[z1, b1], t(4.0)));
        assert!(p.move_blocks(&[z1, b1], t(4.0)));
        assert_eq!(span(&p, z1), (t(3.0), t(5.0)));
        assert_eq!(span(&p, b1), (t(4.0), t(6.0)));
        assert_eq!(span(&p, z2), (t(5.0), t(7.0)));
        // Moving both zooms together has no zoom neighbour in the way.
        assert!(p.move_blocks(&[z1, z2], t(-3.0)));
        assert_eq!((span(&p, z1).0, span(&p, z2).0), (t(0.0), t(2.0)));
    }

    #[test]
    fn shake_blocks_move_and_resize_with_the_others_in_their_own_row() {
        let (mut p, [z1, _, b1, _, _]) = project();
        let s1 = p.add_shake(t(0.0), t(1.0)).unwrap();
        let s2 = p.add_shake(t(3.0), t(1.0)).unwrap();
        assert!(p.is_block(s1));
        assert_eq!(p.blocks_in([s1, s2, 999]).len(), 2);
        // s1 (0-1) moves right with z1 and b1 until it meets s2 at 3.
        assert_eq!(p.block_move_limit(&[s1, z1, b1], t(5.0)), t(2.0));
        assert!(p.move_blocks(&[s1, z1, b1], t(1.0)));
        assert_eq!(span(&p, s1), (t(1.0), t(2.0)));
        assert!(p.trim_blocks(&[s1, s2], Edge::End, t(0.5)));
        assert_eq!((span(&p, s1).1, span(&p, s2).1), (t(2.5), t(4.5)));
    }

    fn span_of_shake(p: &Project, id: crate::ClipId) -> Option<(Time, Time)> {
        p.shake(id).map(|b| (b.start, b.end()))
    }

    #[test]
    fn a_free_spot_past_a_neighbour_is_taken_whole() {
        let (mut p, [z1, _, _, _, _]) = project();
        // z1 0-2 jumps over z2 (5-7) to 8-10: fits, so it goes there.
        assert!(p.blocks_can_move(&[z1], t(8.0)));
        assert!(p.move_blocks(&[z1], t(8.0)));
        assert_eq!(span(&p, z1), (t(8.0), t(10.0)));
    }

    #[test]
    fn edges_resize_every_selected_block_by_the_same_amount() {
        let (mut p, [_, _, b1, b2, b3]) = project();
        let ids = [b1, b2, b3];
        assert!(p.trim_blocks(&ids, Edge::End, t(0.5)));
        assert_eq!(span(&p, b1), (t(1.0), t(3.5)));
        assert_eq!(span(&p, b2), (t(1.0), t(3.5)));
        assert_eq!(span(&p, b3), (t(4.0), t(6.5)));
        assert!(p.trim_blocks(&ids, Edge::Start, t(-0.25)));
        assert_eq!(span(&p, b1).0, t(0.75));
        assert_eq!(span(&p, b3).0, t(3.75));
    }

    #[test]
    fn resizes_clamp_so_none_overlaps_or_vanishes() {
        let (mut p, [z1, z2, _, _, _]) = project();
        // Growing z1's end (0-2) is limited by z2 at 5: 3 s for both.
        assert_eq!(p.block_trim_limit(&[z1, z2], Edge::End, t(10.0)), t(3.0));
        assert!(p.trim_blocks(&[z1, z2], Edge::End, t(10.0)));
        assert_eq!((span(&p, z1), span(&p, z2)), ((t(0.0), t(5.0)), (t(5.0), t(10.0))));
        // Shrinking stops at one frame for the shortest.
        let frame = Time::from_frame(1, p.frame_rate);
        assert!(p.trim_blocks(&[z1, z2], Edge::End, t(-100.0)));
        assert_eq!(span(&p, z1).1 - span(&p, z1).0, frame);
        assert_eq!(span(&p, z2).1 - span(&p, z2).0, frame);
        // Start edges stop at zero (z1 already starts there): nothing moves.
        assert_eq!(p.block_trim_limit(&[z1, z2], Edge::Start, t(-1.0)), Time::ZERO);
        assert!(!p.trim_blocks(&[z1, z2], Edge::Start, t(-1.0)));
    }
}

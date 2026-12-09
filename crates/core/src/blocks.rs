//! Effect-lane blocks: what zoom, blur and shake blocks share.
//!
//! The three kinds live in their own lanes (the zoom lane, the blur lane with
//! its sub-lanes, the shake lane) but follow the same rules: no overlap with
//! another block of the same (sub-)lane, nothing before zero, at least one
//! frame long, ripple edits carry them (sync-lock) and cut the head off a
//! later block that ends up overlapping. [`Block`] describes a kind; the
//! generic `Project` methods here (`*_block_of`, `*_blocks_of`) implement
//! those rules once. A one-lane kind (zoom, shake) is a lane with a single
//! sub-lane, so the blur lane's stacking is the general case.
//!
//! The type-specific parts (parameters, defaults, evaluation, how a blur
//! block picks its sub-lane when added) stay in `zoom.rs`, `shake.rs` and
//! `effects.rs`, which keep their `add_zoom`, `move_shake`, ... functions
//! as thin wrappers.
//!
//! Several blocks of any kinds (they share the clip id space) can also be
//! moved or resized as one selection ([`Project::move_blocks`],
//! [`Project::trim_blocks`]); each block stays in its own row and keeps that
//! row's rules.

use crate::{BlurBlock, ClipId, Edge, Project, ShakeBlock, Time, ZoomBlock};

/// The kinds of effect-lane block.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum BlockKind {
    Zoom,
    Blur,
    Shake,
}

/// One kind of effect-lane block (zoom, blur, shake): its span, its sub-lane
/// and where the project keeps it. Blocks of one sub-lane never overlap; the
/// project keeps them sorted by `(lane, start)`.
pub trait Block: Clone + PartialEq + std::fmt::Debug {
    const KIND: BlockKind;
    /// Number of sub-lanes the kind's lane may stack into (1 = blocks never overlap).
    const LANES: u32 = 1;

    /// A block with the kind's default parameters.
    fn create(id: ClipId, start: Time, duration: Time) -> Self;
    fn id(&self) -> ClipId;
    fn id_mut(&mut self) -> &mut ClipId;
    fn start(&self) -> Time;
    fn duration(&self) -> Time;
    fn set_span(&mut self, start: Time, duration: Time);
    fn end(&self) -> Time {
        self.start() + self.duration()
    }
    /// Sub-lane, 0 = top. Always 0 for a one-lane kind.
    fn lane(&self) -> u32 {
        0
    }
    fn set_lane(&mut self, _lane: u32) {}
    /// Clamp every parameter (the kind's own `clamped`).
    fn clamped(self) -> Self;
    /// The start moved by `by` while what is on screen stays put (a ripple
    /// cut its head off). Zoom blocks shift their camera path.
    fn head_cut(&mut self, _by: Time) {}
    /// After a single-block trim moved the start by `moved` (zoom blocks
    /// shift their camera path and re-fit their eases).
    fn trimmed(&mut self, _moved: Time) {}
    /// The project's blocks of this kind.
    fn all(p: &Project) -> &Vec<Self>;
    fn all_mut(p: &mut Project) -> &mut Vec<Self>;
}

/// Implements the span accessors for a block type with `id`, `start` and
/// `duration` fields.
macro_rules! span_accessors {
    () => {
        fn id(&self) -> ClipId {
            self.id
        }
        fn id_mut(&mut self) -> &mut ClipId {
            &mut self.id
        }
        fn start(&self) -> Time {
            self.start
        }
        fn duration(&self) -> Time {
            self.duration
        }
        fn set_span(&mut self, start: Time, duration: Time) {
            (self.start, self.duration) = (start, duration);
        }
    };
}

impl Block for ZoomBlock {
    const KIND: BlockKind = BlockKind::Zoom;
    span_accessors!();
    fn create(id: ClipId, start: Time, duration: Time) -> Self {
        ZoomBlock::new(id, start, duration)
    }
    fn clamped(self) -> Self {
        ZoomBlock::clamped(self)
    }
    fn head_cut(&mut self, by: Time) {
        self.rebase(by);
    }
    fn trimmed(&mut self, moved: Time) {
        self.rebase(moved);
        *self = ZoomBlock::clamped(self.clone());
    }
    fn all(p: &Project) -> &Vec<Self> {
        &p.zooms
    }
    fn all_mut(p: &mut Project) -> &mut Vec<Self> {
        &mut p.zooms
    }
}

impl Block for ShakeBlock {
    const KIND: BlockKind = BlockKind::Shake;
    span_accessors!();
    fn create(id: ClipId, start: Time, duration: Time) -> Self {
        ShakeBlock::new(id, start, duration)
    }
    fn clamped(self) -> Self {
        ShakeBlock::clamped(self)
    }
    fn all(p: &Project) -> &Vec<Self> {
        &p.shakes
    }
    fn all_mut(p: &mut Project) -> &mut Vec<Self> {
        &mut p.shakes
    }
}

impl Block for BlurBlock {
    const KIND: BlockKind = BlockKind::Blur;
    const LANES: u32 = crate::MAX_BLUR_LANES;
    span_accessors!();
    fn create(id: ClipId, start: Time, duration: Time) -> Self {
        BlurBlock::new(id, start, duration)
    }
    fn lane(&self) -> u32 {
        self.lane
    }
    fn set_lane(&mut self, lane: u32) {
        self.lane = lane;
    }
    fn clamped(self) -> Self {
        BlurBlock::clamped(self)
    }
    fn all(p: &Project) -> &Vec<Self> {
        &p.blurs
    }
    fn all_mut(p: &mut Project) -> &mut Vec<Self> {
        &mut p.blurs
    }
}

/// Where one block of any kind is.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BlockSpan {
    pub id: ClipId,
    pub kind: BlockKind,
    pub lane: u32,
    pub start: Time,
    pub end: Time,
}

impl BlockSpan {
    fn of<B: Block>(b: &B) -> Self {
        BlockSpan { id: b.id(), kind: B::KIND, lane: b.lane(), start: b.start(), end: b.end() }
    }

    /// Whether two blocks share a row (kind and sub-lane), so may not overlap.
    fn same_row(&self, o: &BlockSpan) -> bool {
        self.kind == o.kind && self.lane == o.lane
    }
}

/// Blocks are kept in lane order, then by start (stable).
fn sort<B: Block>(list: &mut [B]) {
    list.sort_by_key(|b| (b.lane(), b.start()));
}

/// Renumber sub-lanes so none is empty, keeping their order, then sort.
fn close_lanes<B: Block>(list: &mut [B]) {
    let mut used: Vec<u32> = list.iter().map(B::lane).collect();
    used.sort_unstable();
    used.dedup();
    for b in list.iter_mut() {
        let lane = used.binary_search(&b.lane()).expect("its own lane") as u32;
        b.set_lane(lane);
    }
    sort(list);
}

/// Generic per-kind operations.
impl Project {
    /// The block of kind `B` with this id.
    pub fn block_of<B: Block>(&self, id: ClipId) -> Option<&B> {
        B::all(self).iter().find(|b| b.id() == id)
    }

    /// The block of a one-lane kind under time `t` (blocks sorted by start).
    pub(crate) fn block_of_at<B: Block>(&self, t: Time) -> Option<&B> {
        let all = B::all(self);
        let i = all.partition_point(|b| b.start() <= t);
        all[..i].last().filter(|b| t >= b.start() && t < b.end())
    }

    /// One frame: the shortest a block can be.
    pub(crate) fn block_frame(&self) -> Time {
        Time::from_frame(1, self.frame_rate)
    }

    /// Whether `[start, end)` is free in sub-lane `lane`, ignoring block `except`.
    pub(crate) fn block_room<B: Block>(&self, lane: u32, start: Time, end: Time, except: Option<ClipId>) -> bool {
        !B::all(self).iter().any(|o| o.lane() == lane && Some(o.id()) != except && o.start() < end && o.end() > start)
    }

    /// Add a block of a one-lane kind over `[start, start + duration)`, cut
    /// short where the next block begins. `None` if `start` is inside
    /// another block or less than a frame is free.
    pub(crate) fn add_block_of<B: Block>(&mut self, start: Time, duration: Time) -> Option<ClipId> {
        let start = start.max(Time::ZERO);
        if self.block_of_at::<B>(start).is_some() {
            return None;
        }
        let limit = B::all(self).iter().find(|b| b.start() > start).map_or(Time(i64::MAX), |b| b.start());
        let end = (start + duration).min(limit);
        if end - start < self.block_frame() {
            return None;
        }
        let id = self.next_id();
        let all = B::all_mut(self);
        let i = all.partition_point(|b| b.start() < start);
        all.insert(i, B::create(id, start, end - start));
        Some(id)
    }

    /// The delta a drag of block `id` by `delta` into sub-lane `lane`
    /// actually makes: `delta` when that spot is free and at or after zero,
    /// else the free delta between zero and `delta` closest to it (flush
    /// against zero or the block in the way), see [`crate::clamp_move`].
    /// `None` if there is no such sub-lane or no room on the way.
    pub fn block_move_clamp_of<B: Block>(&self, id: ClipId, delta: Time, lane: u32) -> Option<Time> {
        let b = self.block_of::<B>(id)?;
        if lane >= B::LANES {
            return None;
        }
        let forbidden: Vec<(Time, Time)> = B::all(self)
            .iter()
            .filter(|o| o.lane() == lane && o.id() != id)
            .map(|o| crate::clamp::overlap_deltas((b.start(), b.end()), (o.start(), o.end())))
            .collect();
        crate::clamp_move(delta, Time::ZERO - b.start(), &forbidden)
    }

    /// Move a block by `delta` into sub-lane `lane` (one past the last makes
    /// a new one; a sub-lane left empty closes up). Refused (false) if it
    /// would overlap another block of that sub-lane, start before zero or
    /// change nothing; [`Self::block_move_clamp_of`] gives the delta a drag
    /// clamps to.
    pub fn move_block_of<B: Block>(&mut self, id: ClipId, delta: Time, lane: u32) -> bool {
        let Some(b) = self.block_of::<B>(id) else { return false };
        let start = b.start() + delta;
        if (delta == Time::ZERO && lane == b.lane()) || self.block_move_clamp_of::<B>(id, delta, lane) != Some(delta) {
            return false;
        }
        let all = B::all_mut(self);
        let before = all.clone();
        let b = all.iter_mut().find(|b| b.id() == id).unwrap();
        b.set_span(start, b.duration());
        b.set_lane(lane);
        close_lanes(all);
        // A block alone in the last sub-lane dragged "below" lands where it was.
        *all != before
    }

    /// Trim one edge of a block to `to`, limited by its neighbours in the
    /// same sub-lane, zero and a minimum of one frame. Returns whether the
    /// block changed.
    pub fn trim_block_of<B: Block>(&mut self, id: ClipId, edge: Edge, to: Time) -> bool {
        let frame = self.block_frame();
        let Some(b) = self.block_of::<B>(id) else { return false };
        let others = || B::all(self).iter().filter(|o| o.id() != id && o.lane() == b.lane());
        let prev_end = others().filter(|o| o.end() <= b.start()).map(B::end).max();
        let next_start = others().filter(|o| o.start() >= b.end()).map(B::start).min();
        let (start, end) = match edge {
            Edge::Start => (to.max(prev_end.unwrap_or(Time::ZERO)).min(b.end() - frame), b.end()),
            Edge::End => (b.start(), to.max(b.start() + frame).min(next_start.unwrap_or(Time(i64::MAX)))),
        };
        if (start, end) == (b.start(), b.end()) {
            return false;
        }
        let all = B::all_mut(self);
        let b = all.iter_mut().find(|b| b.id() == id).unwrap();
        let moved = start - b.start();
        b.set_span(start, end - start);
        b.trimmed(moved);
        sort(all);
        true
    }

    /// Remove blocks of kind `B` (sub-lanes left empty close up). Returns
    /// whether any existed.
    pub fn delete_blocks_of<B: Block>(&mut self, ids: &[ClipId]) -> bool {
        let all = B::all_mut(self);
        let before = all.len();
        all.retain(|b| !ids.contains(&b.id()));
        close_lanes(all);
        all.len() != before
    }

    /// Ripple edits: blocks starting at or after `from` move by `delta` like
    /// clips do (sync-lock), then any overlap this causes within a sub-lane
    /// is resolved by cutting the head off the later block (dropped if
    /// nothing is left).
    pub(crate) fn shift_blocks_of<B: Block>(&mut self, from: Time, delta: Time) {
        let all = B::all_mut(self);
        if all.is_empty() || delta == Time::ZERO {
            return;
        }
        for b in all.iter_mut().filter(|b| b.start() >= from) {
            b.set_span((b.start() + delta).max(Time::ZERO), b.duration());
        }
        self.fit_blocks_of::<B>();
    }

    /// Sort blocks, cut overlaps within each sub-lane (the later block loses
    /// its head; dropped below a frame), clamp every parameter and close
    /// empty sub-lanes. Never reorders ids.
    pub(crate) fn fit_blocks_of<B: Block>(&mut self) {
        let frame = self.block_frame();
        let all = B::all_mut(self);
        for b in all.iter_mut() {
            b.set_lane(b.lane().min(B::LANES - 1));
        }
        sort(all);
        let mut last: Option<(u32, Time)> = None;
        let mut kept: Vec<B> = Vec::with_capacity(all.len());
        for mut b in std::mem::take(all) {
            let end = last.filter(|(lane, _)| *lane == b.lane()).map_or(Time::ZERO, |(_, end)| end);
            if b.start() < end {
                let cut = end - b.start();
                b.set_span(end, b.end() - end);
                b.head_cut(cut);
            }
            if b.duration() >= frame {
                last = Some((b.lane(), b.end()));
                kept.push(b.clamped());
            }
        }
        close_lanes(&mut kept);
        *all = kept;
    }

    /// Clamp the start and duration of every block of kind `B` to the
    /// supported range (loading hand-edited files).
    pub(crate) fn bound_blocks_of<B: Block>(&mut self) {
        for b in B::all_mut(self) {
            b.set_span(b.start().bounded(), b.duration().bounded().max(Time::ZERO));
        }
    }

    /// Delete the blocks of kind `B` that lie wholly inside `[a, b]`.
    fn delete_blocks_within_of<B: Block>(&mut self, a: Time, b: Time) {
        let inside: Vec<ClipId> = B::all(self).iter().filter(|x| x.start() >= a && x.end() <= b).map(B::id).collect();
        self.delete_blocks_of::<B>(&inside);
    }

    /// Move the blocks of kind `B` among `ids` by `delta` (unchecked), keeping the order.
    fn nudge_blocks_of<B: Block>(&mut self, ids: &[ClipId], delta: Time) {
        let all = B::all_mut(self);
        for b in all.iter_mut().filter(|b| ids.contains(&b.id())) {
            b.set_span(b.start() + delta, b.duration());
        }
        sort(all);
    }
}

/// Operations on blocks of every kind (zoom, then blur, then shake).
impl Project {
    /// Every block with its kind and sub-lane: zoom, then blur, then shake blocks.
    pub fn block_spans(&self) -> impl Iterator<Item = BlockSpan> + '_ {
        let zooms = self.zooms.iter().map(BlockSpan::of);
        let blurs = self.blurs.iter().map(BlockSpan::of);
        let shakes = self.shakes.iter().map(BlockSpan::of);
        zooms.chain(blurs).chain(shakes)
    }

    /// The span of block `id`, of any kind.
    pub fn block_span(&self, id: ClipId) -> Option<BlockSpan> {
        let zoom = || self.block_of::<ZoomBlock>(id).map(BlockSpan::of);
        let blur = || self.block_of::<BlurBlock>(id).map(BlockSpan::of);
        let shake = || self.block_of::<ShakeBlock>(id).map(BlockSpan::of);
        zoom().or_else(blur).or_else(shake)
    }

    /// The kind of block `id`, if it is a block.
    pub fn block_kind(&self, id: ClipId) -> Option<BlockKind> {
        self.block_span(id).map(|s| s.kind)
    }

    /// Whether `id` is a zoom, blur or shake block.
    pub fn is_block(&self, id: ClipId) -> bool {
        self.block_kind(id).is_some()
    }

    /// The zoom, blur and shake blocks among `ids`, in no particular order.
    pub fn blocks_in(&self, ids: impl IntoIterator<Item = ClipId>) -> Vec<ClipId> {
        ids.into_iter().filter(|&id| self.is_block(id)).collect()
    }

    /// The ids of every block, for id bookkeeping (zoom, blur, shake order).
    pub(crate) fn block_ids_mut(&mut self) -> impl Iterator<Item = &mut ClipId> {
        let zooms = self.zooms.iter_mut().map(Block::id_mut);
        let blurs = self.blurs.iter_mut().map(Block::id_mut);
        let shakes = self.shakes.iter_mut().map(Block::id_mut);
        zooms.chain(blurs).chain(shakes)
    }

    /// Move block `id` (any kind) by `delta` into sub-lane `lane` (0 for a
    /// one-lane kind): [`Self::move_block_of`].
    pub fn move_block(&mut self, id: ClipId, delta: Time, lane: u32) -> bool {
        match self.block_kind(id) {
            Some(BlockKind::Zoom) => self.move_block_of::<ZoomBlock>(id, delta, lane),
            Some(BlockKind::Blur) => self.move_block_of::<BlurBlock>(id, delta, lane),
            Some(BlockKind::Shake) => self.move_block_of::<ShakeBlock>(id, delta, lane),
            None => false,
        }
    }

    /// The delta a drag of block `id` (any kind) clamps to:
    /// [`Self::block_move_clamp_of`].
    pub fn block_move_clamp(&self, id: ClipId, delta: Time, lane: u32) -> Option<Time> {
        match self.block_kind(id) {
            Some(BlockKind::Zoom) => self.block_move_clamp_of::<ZoomBlock>(id, delta, lane),
            Some(BlockKind::Blur) => self.block_move_clamp_of::<BlurBlock>(id, delta, lane),
            Some(BlockKind::Shake) => self.block_move_clamp_of::<ShakeBlock>(id, delta, lane),
            None => None,
        }
    }

    /// Trim one edge of block `id` (any kind) to `to`: [`Self::trim_block_of`].
    pub fn trim_block(&mut self, id: ClipId, edge: Edge, to: Time) -> bool {
        match self.block_kind(id) {
            Some(BlockKind::Zoom) => self.trim_block_of::<ZoomBlock>(id, edge, to),
            Some(BlockKind::Blur) => self.trim_block_of::<BlurBlock>(id, edge, to),
            Some(BlockKind::Shake) => self.trim_block_of::<ShakeBlock>(id, edge, to),
            None => false,
        }
    }

    /// Remove the blocks (any kind) among `ids`. Returns whether any existed.
    pub fn delete_blocks(&mut self, ids: &[ClipId]) -> bool {
        // `|`, not `||`: every kind is cleared.
        self.delete_blocks_of::<ZoomBlock>(ids)
            | self.delete_blocks_of::<BlurBlock>(ids)
            | self.delete_blocks_of::<ShakeBlock>(ids)
    }

    /// Delete the blocks (any kind) that lie wholly inside `[a, b]`.
    pub(crate) fn delete_blocks_within(&mut self, a: Time, b: Time) {
        self.delete_blocks_within_of::<ZoomBlock>(a, b);
        self.delete_blocks_within_of::<BlurBlock>(a, b);
        self.delete_blocks_within_of::<ShakeBlock>(a, b);
    }

    /// Ripple every kind of block: [`Self::shift_blocks_of`].
    pub(crate) fn shift_blocks(&mut self, from: Time, delta: Time) {
        self.shift_blocks_of::<ZoomBlock>(from, delta);
        self.shift_blocks_of::<BlurBlock>(from, delta);
        self.shift_blocks_of::<ShakeBlock>(from, delta);
    }

    /// Fit every kind of block: [`Self::fit_blocks_of`].
    pub(crate) fn fit_blocks(&mut self) {
        self.fit_blocks_of::<ZoomBlock>();
        self.fit_blocks_of::<BlurBlock>();
        self.fit_blocks_of::<ShakeBlock>();
    }

    /// Whether moving the blocks `ids` by `delta` keeps every row free of
    /// overlaps and every block at or after zero.
    pub fn blocks_can_move(&self, ids: &[ClipId], delta: Time) -> bool {
        self.blocks_move_clamp(ids, delta) == Some(delta)
    }

    /// The delta a drag of the blocks `ids` together (each in its own row)
    /// by `delta` actually makes: `delta` when it fits, else the delta
    /// between zero and `delta` closest to it at which every block is
    /// free (the most restrictive block decides), see [`crate::clamp_move`].
    /// `None` if none of `ids` is a block.
    pub fn blocks_move_clamp(&self, ids: &[ClipId], delta: Time) -> Option<Time> {
        let spans: Vec<BlockSpan> = self.block_spans().collect();
        let moving: Vec<BlockSpan> = spans.iter().filter(|s| ids.contains(&s.id)).copied().collect();
        let floor = Time::ZERO - moving.iter().map(|m| m.start).min()?;
        let forbidden: Vec<(Time, Time)> = moving
            .iter()
            .flat_map(|m| {
                spans
                    .iter()
                    .filter(move |o| !ids.contains(&o.id) && o.same_row(m))
                    .map(move |o| crate::clamp::overlap_deltas((m.start, m.end), (o.start, o.end)))
            })
            .collect();
        crate::clamp_move(delta, floor, &forbidden)
    }

    /// The part of `delta` the blocks `ids` can move together before one of
    /// them reaches zero or a block of its row that isn't moving (they stop
    /// there; they never jump over it). Same sign as `delta`, or zero.
    pub fn block_move_limit(&self, ids: &[ClipId], delta: Time) -> Time {
        let spans: Vec<BlockSpan> = self.block_spans().collect();
        let mut d = delta;
        for m in spans.iter().filter(|s| ids.contains(&s.id)) {
            if d < Time::ZERO {
                d = d.max(Time::ZERO - m.start);
            }
            for o in spans.iter().filter(|o| !ids.contains(&o.id) && o.same_row(m)) {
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
    /// whole `delta` when it fits, else as far towards it as they can go
    /// ([`Self::blocks_move_clamp`]). Returns whether anything moved.
    pub fn move_blocks(&mut self, ids: &[ClipId], delta: Time) -> bool {
        let Some(delta) = self.blocks_move_clamp(ids, delta) else { return false };
        if delta == Time::ZERO {
            return false;
        }
        self.nudge_blocks_of::<ZoomBlock>(ids, delta);
        self.nudge_blocks_of::<BlurBlock>(ids, delta);
        self.nudge_blocks_of::<ShakeBlock>(ids, delta);
        true
    }

    /// The part of `amount` by which `edge` of every block in `ids` can move:
    /// each keeps at least a frame, stays at or after zero and stops at the
    /// next block of its row (selected ones included: their other edge stays).
    pub fn block_trim_limit(&self, ids: &[ClipId], edge: Edge, amount: Time) -> Time {
        let frame = self.block_frame();
        let spans: Vec<BlockSpan> = self.block_spans().collect();
        let mut a = amount;
        for m in spans.iter().filter(|s| ids.contains(&s.id)) {
            let others = || spans.iter().filter(|o| o.id != m.id && o.same_row(m));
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
            if let Some(s) = self.block_span(id) {
                let to = if edge == Edge::Start { s.start + a } else { s.end + a };
                changed |= self.trim_block(id, edge, to);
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

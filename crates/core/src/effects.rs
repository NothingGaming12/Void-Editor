//! Effects: per-clip chroma key, vignette and glow, and blur blocks on the blur lane.
//!
//! - [`Vignette`] darkens a video clip towards the edges of its (cropped)
//!   picture and [`Glow`] adds a soft bloom around its bright parts; both are
//!   evaluated by the shared compositor, so preview and export match.
//! - [`ChromaKey`] is a property of a video clip: pixels near a key colour
//!   become transparent, so the layers below show through. It is evaluated in
//!   the layer shader, so preview and export share the one implementation.
//! - A [`BlurBlock`] blurs the *composited* footage and overlays inside one or
//!   more shapes, for a stretch of the timeline. Text on top of the picture
//!   is drawn over the blur unless the block's `blur_text` is on. Blocks live
//!   on the blur lane (under the zoom lane), which stacks into sub-lanes:
//!   blocks in one sub-lane never overlap, blocks in different ones may, and
//!   all blocks under the playhead are applied in lane order. Shapes are
//!   rectangles in canvas fractions, so they follow the content when a zoom
//!   block is active.

use crate::Time;
use crate::edit::Edge;
use crate::project::{ClipId, Project};
use serde::{Deserialize, Serialize};

/// Ids share the clip id space (the timeline selection holds both).
pub type BlurId = u64;

/// Length of a block made without a range, in seconds.
pub const DEFAULT_BLUR_SECONDS: f64 = 3.0;
/// Smallest shape side, as a fraction of the frame.
pub const MIN_SHAPE_SIDE: f32 = 0.01;

/// Keys one colour out of a clip.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChromaKey {
    /// The colour to remove, sRGB.
    pub color: [u8; 3],
    /// How far from the key colour (in chroma) a pixel is still removed, 0…1.
    pub tolerance: f32,
    /// Width of the soft edge beyond the tolerance, 0…1.
    pub softness: f32,
    /// How much of the key colour's cast is removed from what stays, 0…1.
    pub spill: f32,
}

impl ChromaKey {
    /// A typical green screen.
    pub const GREEN: [u8; 3] = [0, 177, 64];

    /// Clamp every parameter (hand-edited files, drags).
    pub fn clamped(self) -> ChromaKey {
        let unit = |x: f32, default: f32| if x.is_finite() { x.clamp(0.0, 1.0) } else { default };
        ChromaKey {
            color: self.color,
            tolerance: unit(self.tolerance, 0.3),
            softness: unit(self.softness, 0.1),
            spill: unit(self.spill, 0.5),
        }
    }
}

impl Default for ChromaKey {
    fn default() -> Self {
        ChromaKey { color: Self::GREEN, tolerance: 0.3, softness: 0.1, spill: 0.5 }
    }
}

/// Darkens a clip's picture towards its edges (in the layer shader).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Vignette {
    /// How dark the corners get, 0 (no change) … 1 (black).
    pub amount: f32,
    /// Width of the falloff, 0 (only the corners) … 1 (from the centre).
    pub softness: f32,
}

impl Vignette {
    /// Clamp every parameter (hand-edited files, drags).
    pub fn clamped(self) -> Vignette {
        let d = Vignette::default();
        Vignette { amount: unit(self.amount, d.amount), softness: unit(self.softness, d.softness) }
    }
}

impl Default for Vignette {
    fn default() -> Self {
        Vignette { amount: 0.5, softness: 0.5 }
    }
}

/// "Fit with blurred background": the clip is drawn fitted inside the frame
/// (nothing cropped) over a blurred, scaled-to-fill copy of itself, so a
/// 16:9 clip in a 9:16 project fills the screen. Evaluated by the shared
/// compositor, so preview and export match.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlurFill {
    /// How blurred the background is, 0 … 1.
    pub strength: f32,
    /// How much the background is darkened, 0 (not at all) … 1 (black).
    pub dim: f32,
    /// Extra enlargement of the background beyond covering the frame,
    /// 1 … [`BlurFill::MAX_ZOOM`].
    pub zoom: f32,
}

impl BlurFill {
    /// Largest background zoom.
    pub const MAX_ZOOM: f32 = 3.0;

    /// Clamp every parameter (hand-edited files, drags).
    pub fn clamped(self) -> BlurFill {
        let d = BlurFill::default();
        BlurFill {
            strength: unit(self.strength, d.strength),
            dim: unit(self.dim, d.dim),
            zoom: if self.zoom.is_finite() { self.zoom.clamp(1.0, Self::MAX_ZOOM) } else { d.zoom },
        }
    }
}

impl Default for BlurFill {
    fn default() -> Self {
        BlurFill { strength: 0.6, dim: 0.35, zoom: 1.1 }
    }
}

/// A soft bloom around the bright parts of a clip's picture: its pixels
/// brighter than `threshold` are blurred and added on top of it.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glow {
    /// Luma above which a pixel glows, 0 … 1.
    pub threshold: f32,
    /// Strength of the added light, 0 … [`Glow::MAX_AMOUNT`].
    pub amount: f32,
    /// Size of the bloom, 0 … 1 (see `void_render`'s glow radius mapping).
    pub radius: f32,
}

impl Glow {
    pub const MAX_AMOUNT: f32 = 2.0;

    /// Clamp every parameter (hand-edited files, drags).
    pub fn clamped(self) -> Glow {
        let d = Glow::default();
        Glow {
            threshold: unit(self.threshold, d.threshold),
            amount: if self.amount.is_finite() { self.amount.clamp(0.0, Self::MAX_AMOUNT) } else { d.amount },
            radius: unit(self.radius, d.radius),
        }
    }
}

impl Default for Glow {
    fn default() -> Self {
        Glow { threshold: 0.6, amount: 0.8, radius: 0.3 }
    }
}

fn unit(x: f32, default: f32) -> f32 {
    if x.is_finite() { x.clamp(0.0, 1.0) } else { default }
}

/// The outline of a blurred region.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlurShape {
    #[default]
    Rectangle,
    Ellipse,
}

/// How the region is blurred.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlurKind {
    #[default]
    Gaussian,
    /// Pixelate: the region becomes a grid of flat cells.
    Mosaic,
    /// A solid opaque black fill; strength does not apply.
    BlackBox,
}

/// One region of a blur block, in canvas fractions (`[x, y, w, h]`, y down).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlurRegion {
    pub shape: BlurShape,
    pub rect: [f32; 4],
}

impl BlurRegion {
    /// The default region: a centred box, a quarter of the frame wide.
    pub fn centred(shape: BlurShape) -> Self {
        BlurRegion { shape, rect: [0.375, 0.375, 0.25, 0.25] }
    }

    /// Keep the rectangle inside the frame with a minimum size.
    pub fn clamped(mut self) -> Self {
        let r = &mut self.rect;
        for v in r.iter_mut() {
            if !v.is_finite() {
                *v = 0.0;
            }
        }
        r[2] = r[2].clamp(MIN_SHAPE_SIDE, 1.0);
        r[3] = r[3].clamp(MIN_SHAPE_SIDE, 1.0);
        r[0] = r[0].clamp(0.0, 1.0 - r[2]);
        r[1] = r[1].clamp(0.0, 1.0 - r[3]);
        self
    }
}

/// Most sub-lanes of the blur lane (blocks stacked at one time).
pub const MAX_BLUR_LANES: u32 = 8;

fn is_zero(v: &u32) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// A stretch of the timeline in which regions of the picture are blurred.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlurBlock {
    pub id: BlurId,
    pub start: Time,
    pub duration: Time,
    pub kind: BlurKind,
    /// 0 (almost none) … 1 (very strong): blur radius, or mosaic cell size.
    pub strength: f32,
    pub regions: Vec<BlurRegion>,
    /// Sub-lane of the blur lane, 0 = top. Blocks in one sub-lane never
    /// overlap; blocks in different ones may, and are applied in lane order.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub lane: u32,
    /// Also blur text. Off by default: the block blurs the footage and
    /// overlays, and text is drawn over the result.
    #[serde(default, skip_serializing_if = "is_false")]
    pub blur_text: bool,
}

impl BlurBlock {
    pub fn new(id: BlurId, start: Time, duration: Time) -> Self {
        Self {
            id,
            start,
            duration,
            kind: BlurKind::Gaussian,
            strength: 0.5,
            regions: vec![BlurRegion::centred(BlurShape::Rectangle)],
            lane: 0,
            blur_text: false,
        }
    }

    pub fn end(&self) -> Time {
        self.start + self.duration
    }

    pub fn contains(&self, t: Time) -> bool {
        t >= self.start && t < self.end()
    }

    /// Clamp every parameter; a block always keeps at least one region.
    pub fn clamped(mut self) -> Self {
        self.strength = if self.strength.is_finite() { self.strength.clamp(0.0, 1.0) } else { 0.5 };
        self.regions = self.regions.into_iter().map(BlurRegion::clamped).collect();
        if self.regions.is_empty() {
            self.regions.push(BlurRegion::centred(BlurShape::Rectangle));
        }
        self.lane = self.lane.min(MAX_BLUR_LANES - 1);
        self
    }
}

impl Project {
    pub fn blur(&self, id: BlurId) -> Option<&BlurBlock> {
        self.blurs.iter().find(|b| b.id == id)
    }

    /// The blur blocks under time `t`, in lane order (the order they are
    /// applied in).
    pub fn blurs_at(&self, t: Time) -> impl Iterator<Item = &BlurBlock> {
        self.blurs.iter().filter(move |b| b.contains(t))
    }

    /// Number of sub-lanes in use (lanes are numbered without holes).
    pub fn blur_lanes(&self) -> u32 {
        self.blurs.iter().map(|b| b.lane + 1).max().unwrap_or(0)
    }

    /// Whether `[start, end)` is free in `lane`, ignoring block `except`.
    fn blur_room(&self, lane: u32, start: Time, end: Time, except: Option<BlurId>) -> bool {
        !self.blurs.iter().any(|o| o.lane == lane && Some(o.id) != except && o.start < end && o.end() > start)
    }

    /// Add a block over `[start, start + duration)` in the first sub-lane
    /// with room for all of it (a new one below the others if none has).
    /// `None` if it is shorter than a frame or [`MAX_BLUR_LANES`] blocks
    /// already overlap there.
    pub fn add_blur(&mut self, start: Time, duration: Time) -> Option<BlurId> {
        let start = start.max(Time::ZERO);
        let end = start + duration;
        if duration < self.effect_frame() {
            return None;
        }
        let lane = (0..MAX_BLUR_LANES).find(|l| self.blur_room(*l, start, end, None))?;
        let id = self.next_id();
        self.blurs.push(BlurBlock { lane, ..BlurBlock::new(id, start, duration) });
        self.sort_blurs();
        Some(id)
    }

    /// Replace a block's kind, strength, regions and text switch with
    /// `params`' (clamped); its id, position and lane are kept. Returns
    /// whether anything changed.
    pub fn set_blur(&mut self, id: BlurId, params: &BlurBlock) -> bool {
        let Some(b) = self.blurs.iter_mut().find(|b| b.id == id) else { return false };
        let new = BlurBlock {
            kind: params.kind,
            strength: params.strength,
            regions: params.regions.clone(),
            blur_text: params.blur_text,
            ..b.clone()
        }
        .clamped();
        let changed = *b != new;
        *b = new;
        changed
    }

    /// Move a block by `delta` into sub-lane `lane` (one past the last makes
    /// a new one; a sub-lane left empty closes up). Refused (false) if it
    /// would overlap another block of that sub-lane or start before zero.
    pub fn move_blur(&mut self, id: BlurId, delta: Time, lane: u32) -> bool {
        let Some(b) = self.blur(id) else { return false };
        let (start, end) = (b.start + delta, b.end() + delta);
        if (delta == Time::ZERO && lane == b.lane)
            || start < Time::ZERO
            || lane >= MAX_BLUR_LANES
            || !self.blur_room(lane, start, end, Some(id))
        {
            return false;
        }
        let before = self.blurs.clone();
        let b = self.blurs.iter_mut().find(|b| b.id == id).unwrap();
        b.start = start;
        b.lane = lane;
        self.close_blur_lanes();
        // A block alone in the last sub-lane dragged "below" lands where it was.
        self.blurs != before
    }

    /// Trim one edge of a block to `to`, limited by its neighbours in the
    /// same sub-lane, zero and a minimum of one frame. Returns whether the
    /// block changed.
    pub fn trim_blur(&mut self, id: BlurId, edge: Edge, to: Time) -> bool {
        let frame = self.effect_frame();
        let Some(b) = self.blur(id) else { return false };
        let others = || self.blurs.iter().filter(|o| o.id != id && o.lane == b.lane);
        let prev_end = others().filter(|o| o.end() <= b.start).map(BlurBlock::end).max();
        let next_start = others().filter(|o| o.start >= b.end()).map(|o| o.start).min();
        let (start, end) = match edge {
            Edge::Start => (to.max(prev_end.unwrap_or(Time::ZERO)).min(b.end() - frame), b.end()),
            Edge::End => (b.start, to.max(b.start + frame).min(next_start.unwrap_or(Time(i64::MAX)))),
        };
        if (start, end) == (b.start, b.end()) {
            return false;
        }
        let b = self.blurs.iter_mut().find(|b| b.id == id).unwrap();
        b.start = start;
        b.duration = end - start;
        self.sort_blurs();
        true
    }

    /// Remove blocks (sub-lanes left empty close up). Returns whether any existed.
    pub fn delete_blurs(&mut self, ids: &[BlurId]) -> bool {
        let before = self.blurs.len();
        self.blurs.retain(|b| !ids.contains(&b.id));
        self.close_blur_lanes();
        self.blurs.len() != before
    }

    /// Set (or with `None` remove) the chroma key of video clips. Text clips
    /// and audio are skipped. Returns whether anything changed.
    pub fn set_chroma_key(&mut self, ids: &[ClipId], key: Option<ChromaKey>) -> bool {
        let key = key.map(ChromaKey::clamped);
        let mut changed = false;
        for t in self.tracks.iter_mut().filter(|t| t.kind == crate::TrackKind::Video) {
            for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id) && !c.is_synthetic()) {
                changed |= c.chroma_key != key;
                c.chroma_key = key;
            }
        }
        changed
    }

    /// Set (or with `None` remove) the vignette of video clips. Text clips
    /// and audio are skipped. Returns whether anything changed.
    pub fn set_vignette(&mut self, ids: &[ClipId], vignette: Option<Vignette>) -> bool {
        let vignette = vignette.map(Vignette::clamped);
        self.set_on_video(ids, |c| std::mem::replace(&mut c.vignette, vignette) != vignette)
    }

    /// Set (or with `None` remove) the glow of video clips. Text clips and
    /// audio are skipped. Returns whether anything changed.
    pub fn set_glow(&mut self, ids: &[ClipId], glow: Option<Glow>) -> bool {
        let glow = glow.map(Glow::clamped);
        self.set_on_video(ids, |c| std::mem::replace(&mut c.glow, glow) != glow)
    }

    /// Set (or with `None` remove) the blurred-background fill of video
    /// clips (text clips and audio are skipped). Returns whether anything
    /// changed.
    pub fn set_blur_fill(&mut self, ids: &[ClipId], fill: Option<BlurFill>) -> bool {
        let fill = fill.map(BlurFill::clamped);
        self.set_on_video(ids, |c| std::mem::replace(&mut c.blur_fill, fill) != fill)
    }

    fn set_on_video(&mut self, ids: &[ClipId], mut f: impl FnMut(&mut crate::Clip) -> bool) -> bool {
        let mut changed = false;
        for t in self.tracks.iter_mut().filter(|t| t.kind == crate::TrackKind::Video) {
            for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id) && !c.is_synthetic()) {
                changed |= f(c);
            }
        }
        changed
    }

    fn effect_frame(&self) -> Time {
        Time::from_frame(1, self.frame_rate)
    }

    /// Ripple edits: blocks starting at or after `from` move by `delta` like
    /// clips do (sync-lock), then any overlap this causes within a sub-lane
    /// is resolved by cutting the head off the later block (dropped if
    /// nothing is left).
    pub(crate) fn shift_blurs(&mut self, from: Time, delta: Time) {
        if self.blurs.is_empty() || delta == Time::ZERO {
            return;
        }
        for b in self.blurs.iter_mut().filter(|b| b.start >= from) {
            b.start = (b.start + delta).max(Time::ZERO);
        }
        self.fit_blurs();
    }

    /// Sort blocks, cut overlaps within each sub-lane (the later block loses
    /// its head), clamp every parameter and close empty sub-lanes.
    pub(crate) fn fit_blurs(&mut self) {
        let frame = self.effect_frame();
        for b in &mut self.blurs {
            b.lane = b.lane.min(MAX_BLUR_LANES - 1);
        }
        self.sort_blurs();
        let mut last: Option<(u32, Time)> = None;
        let mut kept: Vec<BlurBlock> = Vec::with_capacity(self.blurs.len());
        for mut b in std::mem::take(&mut self.blurs) {
            let end = last.filter(|(lane, _)| *lane == b.lane).map_or(Time::ZERO, |(_, end)| end);
            if b.start < end {
                b.duration = b.end() - end;
                b.start = end;
            }
            if b.duration >= frame {
                last = Some((b.lane, b.end()));
                kept.push(b.clamped());
            }
        }
        self.blurs = kept;
        self.close_blur_lanes();
    }

    /// Renumber sub-lanes so none is empty, keeping their order.
    fn close_blur_lanes(&mut self) {
        let mut used: Vec<u32> = self.blurs.iter().map(|b| b.lane).collect();
        used.sort_unstable();
        used.dedup();
        for b in &mut self.blurs {
            b.lane = used.binary_search(&b.lane).expect("its own lane") as u32;
        }
        self.sort_blurs();
    }

    /// Blocks are kept in lane order, then by start.
    fn sort_blurs(&mut self) {
        self.blurs.sort_by_key(|b| (b.lane, b.start));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: f64) -> Time {
        Time::from_seconds(s)
    }

    #[test]
    fn blocks_add_move_trim_within_a_lane() {
        let mut p = Project::default();
        let a = p.add_blur(secs(2.0), secs(2.0)).unwrap();
        let b = p.add_blur(secs(6.0), secs(2.0)).unwrap();
        let c = p.add_blur(secs(4.0), secs(2.0)).unwrap();
        assert_eq!(p.blur_lanes(), 1, "blocks that fit share the first lane");
        assert!(!p.move_blur(c, secs(1.0), 0), "would overlap b in its lane");
        assert!(p.move_blur(a, secs(-1.0), 0));
        assert!(!p.move_blur(a, secs(-2.0), 0), "before zero");
        assert!(p.trim_blur(b, Edge::Start, secs(7.0)), "shorter");
        assert!(p.trim_blur(b, Edge::Start, secs(0.0)), "longer, but only up to the neighbour");
        assert_eq!(p.blur(b).unwrap().start, p.blur(c).unwrap().end());
        assert!(p.trim_blur(b, Edge::End, secs(6.0)));
        assert_eq!(p.blur(b).unwrap().duration, Time::from_frame(1, p.frame_rate), "at least one frame");
        assert!(p.add_blur(secs(1.0), Time(1)).is_none(), "shorter than a frame");
        assert!(p.delete_blurs(&[a, b, c]) && p.blurs.is_empty());
    }

    #[test]
    fn overlapping_blocks_stack_into_lanes() {
        let mut p = Project::default();
        let a = p.add_blur(secs(2.0), secs(4.0)).unwrap();
        let b = p.add_blur(secs(3.0), secs(4.0)).unwrap();
        let c = p.add_blur(secs(5.0), secs(1.0)).unwrap();
        let lane = |p: &Project, id| p.blur(id).unwrap().lane;
        assert_eq!((lane(&p, a), lane(&p, b), lane(&p, c)), (0, 1, 2));
        // The whole range has to be free: d starts clear of a but runs into it.
        let d = p.add_blur(secs(1.0), secs(2.0)).unwrap();
        assert_eq!(lane(&p, d), 1, "fits before b, not beside a");
        // All active blocks, in lane order.
        let at = |p: &Project, s: f64| p.blurs_at(secs(s)).map(|b| b.id).collect::<Vec<_>>();
        assert_eq!(at(&p, 5.5), vec![a, b, c]);
        assert_eq!(at(&p, 2.5), vec![a, d]);
        assert!(at(&p, 9.0).is_empty());
        // Trims are limited by the block's own lane only.
        assert!(p.trim_blur(c, Edge::Start, secs(0.0)));
        assert_eq!(p.blur(c).unwrap().start, Time::ZERO);
        assert!(p.trim_blur(b, Edge::Start, secs(3.5)));
        assert!(p.trim_blur(b, Edge::Start, secs(0.0)));
        assert_eq!(p.blur(b).unwrap().start, p.blur(d).unwrap().end(), "stops at d in lane 1");
        // Changing lanes: refused onto an occupied stretch, allowed onto a free one.
        assert!(!p.move_blur(a, Time::ZERO, 1));
        assert!(p.move_blur(a, secs(10.0), 2));
        assert_eq!(lane(&p, a), 1, "lane 0 emptied, so the others closed up");
        assert_eq!(p.blur_lanes(), 2);
        // One past the last lane makes a new one: the order of two blocks swaps.
        assert!(p.move_blur(d, Time::ZERO, p.blur_lanes()));
        assert_eq!(lane(&p, d), 2);
        assert!(!p.move_blur(d, Time::ZERO, p.blur_lanes()), "already alone at the bottom");
        assert!(!p.move_blur(d, Time::ZERO, MAX_BLUR_LANES), "no lane there");
        // Deleting a lane's only block closes the gap.
        assert!(p.delete_blurs(&[a, c]));
        assert_eq!((lane(&p, b), lane(&p, d)), (0, 1));
        assert!(p.blurs.windows(2).all(|w| (w[0].lane, w[0].start) <= (w[1].lane, w[1].start)));
        // At most MAX_BLUR_LANES blocks at one time.
        let mut q = Project::default();
        for _ in 0..MAX_BLUR_LANES {
            assert!(q.add_blur(secs(0.0), secs(1.0)).is_some());
        }
        assert!(q.add_blur(secs(0.5), secs(1.0)).is_none());
        assert!(q.add_blur(secs(1.0), secs(1.0)).is_some());
    }

    #[test]
    fn ripple_shifts_blocks_and_cuts_overlaps_per_lane() {
        let mut p = Project::default();
        let a = p.add_blur(secs(2.0), secs(2.0)).unwrap();
        let b = p.add_blur(secs(5.0), secs(2.0)).unwrap();
        let c = p.add_blur(secs(5.0), secs(2.0)).unwrap();
        p.shift_blurs(secs(5.0), secs(-2.0));
        assert_eq!(p.blur(b).unwrap().start, p.blur(a).unwrap().end(), "cut by its lane neighbour");
        assert_eq!(p.blur(c).unwrap().start, secs(3.0), "the other lane just moves");
        assert_eq!(p.blur(c).unwrap().duration, secs(2.0));
        p.shift_blurs(secs(0.0), secs(-100.0));
        assert!(p.blurs.iter().all(|b| b.start >= Time::ZERO));
        assert_eq!(p.blur_lanes(), 2);
    }

    #[test]
    fn parameters_are_clamped() {
        let mut p = Project::default();
        let id = p.add_blur(secs(0.0), secs(1.0)).unwrap();
        let mut b = p.blur(id).unwrap().clone();
        b.strength = 7.0;
        b.regions = vec![BlurRegion { shape: BlurShape::Ellipse, rect: [0.9, -1.0, 0.5, f32::NAN] }];
        b.blur_text = true;
        b.lane = 5;
        assert!(p.set_blur(id, &b));
        assert!(p.blur(id).unwrap().blur_text);
        assert_eq!(p.blur(id).unwrap().lane, 0, "set_blur never moves a block");
        let b = p.blur(id).unwrap();
        assert_eq!(b.strength, 1.0);
        let r = b.regions[0].rect;
        assert!(r[0] + r[2] <= 1.0 && r[1] >= 0.0 && r[3] >= MIN_SHAPE_SIDE, "{r:?}");
        let mut empty = b.clone();
        empty.regions.clear();
        p.set_blur(id, &empty);
        assert_eq!(p.blur(id).unwrap().regions.len(), 1, "a block keeps a region");
        assert!(!p.set_blur(id, &p.blur(id).unwrap().clone()), "unchanged");
    }

    #[test]
    fn blur_fill_applies_to_video_clips_clamped_and_survives_splits() {
        let mut p = Project::default();
        let text = p.add_text(crate::TextClip::new("x"), secs(0.0), secs(1.0), 0);
        assert!(!p.set_blur_fill(&[text], Some(BlurFill::default())), "text is skipped");
        let s = p.add_source(crate::project::tests::src(1, 10.0));
        let ids = p.append_source(s);
        assert!(p.set_blur_fill(&ids, Some(BlurFill { strength: 4.0, dim: f32::NAN, zoom: 0.2 })));
        let c = p.clip(ids[0]).unwrap().1;
        assert_eq!(c.blur_fill, Some(BlurFill { strength: 1.0, dim: BlurFill::default().dim, zoom: 1.0 }));
        assert!(p.clip(ids[1]).unwrap().1.blur_fill.is_none(), "audio is skipped");
        assert!(!p.set_blur_fill(&ids, c.blur_fill), "unchanged");
        let right = p.split(&[ids[0]], secs(5.0));
        assert!(p.clip(right[0]).unwrap().1.blur_fill.is_some(), "both halves keep it");
        assert!(p.set_blur_fill(&[ids[0]], None));
        assert!(p.clip(ids[0]).unwrap().1.blur_fill.is_none());
    }

    #[test]
    fn vignette_and_glow_apply_to_video_clips_clamped_and_survive_splits() {
        let mut p = Project::default();
        let text = p.add_text(crate::TextClip::new("x"), secs(0.0), secs(1.0), 0);
        assert!(!p.set_vignette(&[text], Some(Vignette::default())), "text is skipped");
        assert!(!p.set_glow(&[text], Some(Glow::default())), "text is skipped");
        let s = p.add_source(crate::project::tests::src(1, 10.0));
        let ids = p.append_source(s);
        assert!(p.set_vignette(&ids, Some(Vignette { amount: 2.0, softness: f32::NAN })));
        assert!(p.set_glow(&ids, Some(Glow { threshold: -1.0, amount: 9.0, radius: 0.5 })));
        let c = p.clip(ids[0]).unwrap().1;
        assert_eq!(c.vignette, Some(Vignette { amount: 1.0, softness: 0.5 }), "clamped");
        assert_eq!(c.glow, Some(Glow { threshold: 0.0, amount: Glow::MAX_AMOUNT, radius: 0.5 }));
        assert!(p.clip(ids[1]).unwrap().1.vignette.is_none(), "audio is skipped");
        assert!(!p.set_glow(&ids, Some(Glow { threshold: 0.0, amount: 2.0, radius: 0.5 })), "unchanged");
        let right = p.split(&[ids[0]], secs(5.0));
        let r = p.clip(right[0]).unwrap().1;
        assert!(r.vignette.is_some() && r.glow.is_some(), "both halves keep them");
        assert!(p.set_vignette(&[ids[0]], None));
        assert!(p.set_glow(&[ids[0]], None));
        assert!(p.clip(ids[0]).unwrap().1.glow.is_none());
    }

    #[test]
    fn chroma_key_applies_to_video_clips_only() {
        let mut p = Project::default();
        let text = p.add_text(crate::TextClip::new("x"), secs(0.0), secs(1.0), 0);
        assert!(!p.set_chroma_key(&[text], Some(ChromaKey::default())), "text is skipped");
        let key = ChromaKey { tolerance: 3.0, ..Default::default() };
        let s = p.add_source(crate::project::tests::src(0, 10.0));
        let id = p.append_source(s)[0];
        assert!(p.set_chroma_key(&[id], Some(key)));
        assert_eq!(p.clip(id).unwrap().1.chroma_key.unwrap().tolerance, 1.0, "clamped");
        let right = p.split(&[id], secs(5.0));
        assert!(p.clip(right[0]).unwrap().1.chroma_key.is_some(), "both halves keep the key");
        assert!(p.set_chroma_key(&[id], None));
        assert!(!p.set_chroma_key(&[id], None));
    }
}

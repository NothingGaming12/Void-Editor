//! Effects for v1: a per-clip chroma key and blur blocks on the blur lane.
//!
//! - [`ChromaKey`] is a property of a video clip: pixels near a key colour
//!   become transparent, so the layers below show through. It is evaluated in
//!   the layer shader, so preview and export share the one implementation.
//! - A [`BlurBlock`] blurs the *composited* picture (everything under it,
//!   overlays and text included) inside one or more shapes, for a stretch of
//!   the timeline. Blocks live on the blur lane (under the zoom lane), sorted
//!   by start and non-overlapping like zoom blocks. Shapes are rectangles in
//!   canvas fractions, so they follow the content when a zoom block is active.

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
        self
    }
}

impl Project {
    pub fn blur(&self, id: BlurId) -> Option<&BlurBlock> {
        self.blurs.iter().find(|b| b.id == id)
    }

    /// The blur block under time `t`.
    pub fn blur_at(&self, t: Time) -> Option<&BlurBlock> {
        let i = self.blurs.partition_point(|b| b.start <= t);
        self.blurs[..i].last().filter(|b| b.contains(t))
    }

    /// Add a block over `[start, start + duration)`, cut short where the next
    /// block begins. `None` if `start` is inside another block or less than a
    /// frame is free.
    pub fn add_blur(&mut self, start: Time, duration: Time) -> Option<BlurId> {
        let start = start.max(Time::ZERO);
        if self.blur_at(start).is_some() {
            return None;
        }
        let limit = self.blurs.iter().find(|b| b.start > start).map_or(Time(i64::MAX), |b| b.start);
        let end = (start + duration).min(limit);
        if end - start < self.effect_frame() {
            return None;
        }
        let id = self.next_id();
        let i = self.blurs.partition_point(|b| b.start < start);
        self.blurs.insert(i, BlurBlock::new(id, start, end - start));
        Some(id)
    }

    /// Replace a block's kind, strength and regions with `params`' (clamped);
    /// its id and position are kept. Returns whether anything changed.
    pub fn set_blur(&mut self, id: BlurId, params: &BlurBlock) -> bool {
        let Some(b) = self.blurs.iter_mut().find(|b| b.id == id) else { return false };
        let new =
            BlurBlock { kind: params.kind, strength: params.strength, regions: params.regions.clone(), ..b.clone() }
                .clamped();
        let changed = *b != new;
        *b = new;
        changed
    }

    /// Move a block by `delta`. Refused (false) if it would overlap another
    /// block or start before zero.
    pub fn move_blur(&mut self, id: BlurId, delta: Time) -> bool {
        let Some(b) = self.blur(id) else { return false };
        let (start, end) = (b.start + delta, b.end() + delta);
        if delta == Time::ZERO
            || start < Time::ZERO
            || self.blurs.iter().any(|o| o.id != id && o.start < end && o.end() > start)
        {
            return false;
        }
        let b = self.blurs.iter_mut().find(|b| b.id == id).unwrap();
        b.start = start;
        self.blurs.sort_by_key(|b| b.start);
        true
    }

    /// Trim one edge of a block to `to`, limited by its neighbours, zero and
    /// a minimum of one frame. Returns whether the block changed.
    pub fn trim_blur(&mut self, id: BlurId, edge: Edge, to: Time) -> bool {
        let frame = self.effect_frame();
        let Some(b) = self.blur(id) else { return false };
        let prev_end = self.blurs.iter().filter(|o| o.id != id && o.end() <= b.start).map(BlurBlock::end).max();
        let next_start = self.blurs.iter().filter(|o| o.id != id && o.start >= b.end()).map(|o| o.start).min();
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
        true
    }

    /// Remove blocks. Returns whether any existed.
    pub fn delete_blurs(&mut self, ids: &[BlurId]) -> bool {
        let before = self.blurs.len();
        self.blurs.retain(|b| !ids.contains(&b.id));
        self.blurs.len() != before
    }

    /// Set (or with `None` remove) the chroma key of video clips. Text clips
    /// and audio are skipped. Returns whether anything changed.
    pub fn set_chroma_key(&mut self, ids: &[ClipId], key: Option<ChromaKey>) -> bool {
        let key = key.map(ChromaKey::clamped);
        let mut changed = false;
        for t in self.tracks.iter_mut().filter(|t| t.kind == crate::TrackKind::Video) {
            for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id) && !c.is_text()) {
                changed |= c.chroma_key != key;
                c.chroma_key = key;
            }
        }
        changed
    }

    fn effect_frame(&self) -> Time {
        Time::from_frame(1, self.frame_rate)
    }

    /// Ripple edits: blocks starting at or after `from` move by `delta` like
    /// clips do (sync-lock), then any overlap this causes is resolved by
    /// cutting the head off the later block (dropped if nothing is left).
    pub(crate) fn shift_blurs(&mut self, from: Time, delta: Time) {
        if self.blurs.is_empty() || delta == Time::ZERO {
            return;
        }
        for b in self.blurs.iter_mut().filter(|b| b.start >= from) {
            b.start = (b.start + delta).max(Time::ZERO);
        }
        self.fit_blurs();
    }

    /// Sort blocks, cut overlaps (the later block loses its head) and clamp
    /// every parameter.
    pub(crate) fn fit_blurs(&mut self) {
        let frame = self.effect_frame();
        self.blurs.sort_by_key(|b| b.start);
        let mut end = Time::ZERO;
        let mut kept: Vec<BlurBlock> = Vec::with_capacity(self.blurs.len());
        for mut b in std::mem::take(&mut self.blurs) {
            if b.start < end {
                b.duration = b.end() - end;
                b.start = end;
            }
            if b.duration >= frame {
                end = b.end();
                kept.push(b.clamped());
            }
        }
        self.blurs = kept;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: f64) -> Time {
        Time::from_seconds(s)
    }

    #[test]
    fn blocks_add_move_trim_without_overlap() {
        let mut p = Project::default();
        let a = p.add_blur(secs(2.0), secs(2.0)).unwrap();
        let b = p.add_blur(secs(6.0), secs(2.0)).unwrap();
        assert!(p.add_blur(secs(3.0), secs(1.0)).is_none(), "start inside a block");
        // Cut short by the next block.
        let c = p.add_blur(secs(4.0), secs(10.0)).unwrap();
        assert_eq!(p.blur(c).unwrap().end(), secs(6.0));
        assert!(!p.move_blur(c, secs(1.0)), "would overlap b");
        assert!(p.move_blur(a, secs(-1.0)));
        assert!(!p.move_blur(a, secs(-2.0)), "before zero");
        assert!(p.trim_blur(b, Edge::Start, secs(7.0)), "shorter");
        assert!(p.trim_blur(b, Edge::Start, secs(0.0)), "longer, but only up to the neighbour");
        assert_eq!(p.blur(b).unwrap().start, p.blur(c).unwrap().end());
        assert!(p.trim_blur(b, Edge::End, secs(6.0)));
        assert_eq!(p.blur(b).unwrap().duration, Time::from_frame(1, p.frame_rate), "at least one frame");
        assert!(p.delete_blurs(&[a, b, c]) && p.blurs.is_empty());
    }

    #[test]
    fn ripple_shifts_blocks_and_cuts_overlaps() {
        let mut p = Project::default();
        let a = p.add_blur(secs(2.0), secs(2.0)).unwrap();
        let b = p.add_blur(secs(5.0), secs(2.0)).unwrap();
        p.shift_blurs(secs(5.0), secs(-2.0));
        assert_eq!(p.blur(b).unwrap().start, secs(3.0).max(p.blur(a).unwrap().end()));
        assert!(p.blurs.windows(2).all(|w| w[0].end() <= w[1].start));
        p.shift_blurs(secs(0.0), secs(-100.0));
        assert!(p.blurs.iter().all(|b| b.start >= Time::ZERO));
    }

    #[test]
    fn parameters_are_clamped() {
        let mut p = Project::default();
        let id = p.add_blur(secs(0.0), secs(1.0)).unwrap();
        let mut b = p.blur(id).unwrap().clone();
        b.strength = 7.0;
        b.regions = vec![BlurRegion { shape: BlurShape::Ellipse, rect: [0.9, -1.0, 0.5, f32::NAN] }];
        assert!(p.set_blur(id, &b));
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

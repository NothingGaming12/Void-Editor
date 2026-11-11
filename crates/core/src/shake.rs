//! Shake blocks: the shake lane, under the zoom and blur lanes.
//!
//! A [`ShakeBlock`] is an "impact" camera shake of the composited picture
//! (footage, overlays and the blur under them; text on top of the picture
//! stays steady, like it stays sharp under a blur) for a stretch of the
//! timeline. There are no keyframes: a block has an `amount`, a `frequency`
//! and a `decay` (it starts strong and fades out), plus `edge`, how much of
//! the automatic over-scale is used to keep black edges out of the frame.
//!
//! The motion is deterministic: smooth value noise seeded by the block's id,
//! evaluated at the time into the block, so the preview and export (which
//! both call [`Project::shake_view_at`] at the timeline-frame time) are
//! identical, and a moved block shakes exactly as before. Blocks never
//! overlap.

use crate::Time;
use crate::edit::Edge;
use crate::project::Project;
use serde::{Deserialize, Serialize};

pub type ShakeId = u64;

/// Length of a block made at the playhead, in seconds.
pub const DEFAULT_SHAKE_SECONDS: f64 = 1.0;
/// Largest offset at amount 1, as a fraction of the frame height.
pub const MAX_SHAKE_OFFSET: f32 = 0.06;
/// Largest rotation at amount 1, in degrees.
pub const MAX_SHAKE_DEGREES: f32 = 3.0;
pub const MIN_SHAKE_HZ: f32 = 1.0;
pub const MAX_SHAKE_HZ: f32 = 40.0;
/// Most over-scale multiplier ([`ShakeBlock::edge`]).
pub const MAX_SHAKE_EDGE: f32 = 2.0;
/// The last part of a block (seconds, at most a fifth of it) eases the
/// shake to rest, so the picture never jumps back at the block's end.
const SETTLE_SECONDS: f64 = 0.12;

/// One shake on the shake lane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShakeBlock {
    pub id: ShakeId,
    pub start: Time,
    pub duration: Time,
    /// Strength, 0…1 (1 = [`MAX_SHAKE_OFFSET`] and [`MAX_SHAKE_DEGREES`]).
    #[serde(default = "default_amount")]
    pub amount: f32,
    /// How fast it shakes, [`MIN_SHAKE_HZ`]…[`MAX_SHAKE_HZ`] (noise cycles per second).
    #[serde(default = "default_frequency")]
    pub frequency: f32,
    /// How fast it fades out over the block, 0 (stays strong) … 1 (dies quickly).
    #[serde(default = "default_decay")]
    pub decay: f32,
    /// Share of the over-scale that hides the frame's edges: 1 = just enough
    /// that no black shows, 0 = none (edges may show), up to [`MAX_SHAKE_EDGE`].
    #[serde(default = "one")]
    pub edge: f32,
}

fn default_amount() -> f32 {
    0.5
}

fn default_frequency() -> f32 {
    12.0
}

fn default_decay() -> f32 {
    0.6
}

fn one() -> f32 {
    1.0
}

/// The picture's motion at one moment: an offset (fractions of the frame
/// height, x right, y down), a rotation about the frame centre (radians,
/// clockwise on screen) and a scale (≥ 1 to hide the edges).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ShakeView {
    pub x: f32,
    pub y: f32,
    pub angle: f32,
    pub scale: f32,
}

impl ShakeView {
    pub const NONE: ShakeView = ShakeView { x: 0.0, y: 0.0, angle: 0.0, scale: 1.0 };
}

impl ShakeBlock {
    /// A block with the default amount, frequency, decay and edge.
    pub fn new(id: ShakeId, start: Time, duration: Time) -> Self {
        Self {
            id,
            start,
            duration,
            amount: default_amount(),
            frequency: default_frequency(),
            decay: default_decay(),
            edge: 1.0,
        }
    }

    pub fn end(&self) -> Time {
        self.start + self.duration
    }

    pub fn contains(&self, t: Time) -> bool {
        t >= self.start && t < self.end()
    }

    /// Clamp every parameter (hand-edited files, drags).
    pub fn clamped(mut self) -> Self {
        let fin = |x: f32, d: f32| if x.is_finite() { x } else { d };
        self.amount = fin(self.amount, default_amount()).clamp(0.0, 1.0);
        self.frequency = fin(self.frequency, default_frequency()).clamp(MIN_SHAKE_HZ, MAX_SHAKE_HZ);
        self.decay = fin(self.decay, default_decay()).clamp(0.0, 1.0);
        self.edge = fin(self.edge, 1.0).clamp(0.0, MAX_SHAKE_EDGE);
        self
    }

    /// Strength at `t`, 0…1: full at the start, decaying exponentially
    /// (`decay` 1 = down to 1/400 by the end), and eased to 0 over the
    /// last moments. 0 outside the block.
    pub fn envelope(&self, t: Time) -> f32 {
        if !self.contains(t) || self.duration <= Time::ZERO {
            return 0.0;
        }
        let into = (t - self.start).as_seconds();
        let len = self.duration.as_seconds();
        let u = into / len;
        let fall = (-(self.decay as f64) * 6.0 * u).exp();
        let settle = SETTLE_SECONDS.min(len / 5.0);
        let left = len - into;
        let rest = if left >= settle { 1.0 } else { smoothstep(left / settle) };
        (fall * rest) as f32
    }

    /// The motion at `t` for an output of aspect `aspect` (width / height),
    /// or `None` when the block doesn't move the picture then.
    pub fn view(&self, t: Time, aspect: f32) -> Option<ShakeView> {
        let env = self.envelope(t) * self.amount.clamp(0.0, 1.0);
        if env <= 0.0 {
            return None;
        }
        let s = (t - self.start).as_seconds() * self.frequency.clamp(MIN_SHAKE_HZ, MAX_SHAKE_HZ) as f64;
        let offset = MAX_SHAKE_OFFSET * env;
        let angle = MAX_SHAKE_DEGREES.to_radians() * env;
        let x = noise(self.id, 0, s) * offset;
        let y = noise(self.id, 1, s) * offset;
        let r = noise(self.id, 2, s * 0.8) * angle;
        // Over-scale for the largest motion the envelope allows right now, so
        // it follows the decay smoothly instead of pumping with the noise.
        let need = cover_scale(offset, offset, angle, aspect);
        let scale = 1.0 + (need - 1.0) * self.edge.clamp(0.0, MAX_SHAKE_EDGE);
        Some(ShakeView { x, y, angle: r, scale })
    }
}

/// The smallest scale at which a frame of `aspect` (width / height), moved
/// by up to `dx`, `dy` (frame heights) and rotated by up to `angle`
/// radians about its centre, still covers the whole frame.
pub fn cover_scale(dx: f32, dy: f32, angle: f32, aspect: f32) -> f32 {
    let (hw, hh) = (aspect * 0.5, 0.5);
    let mut need = 1.0f32;
    for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
        for (ox, oy) in [(dx, dy), (dx, -dy), (-dx, dy), (-dx, -dy)] {
            for a in [angle, -angle] {
                // A frame corner, in the moved picture's own (unrotated) frame.
                let (px, py) = (sx * hw - ox, sy * hh - oy);
                let (c, s) = (a.cos(), a.sin());
                let (qx, qy) = (c * px + s * py, -s * px + c * py);
                need = need.max(qx.abs() / hw).max(qy.abs() / hh);
            }
        }
    }
    need
}

/// Smooth value noise in −1…1: a seeded random value at every whole `s`,
/// joined by smootherstep (continuous in value and slope), two octaves.
fn noise(seed: u64, channel: u64, s: f64) -> f32 {
    let octave = |s: f64, salt: u64| {
        let i = s.floor();
        let f = s - i;
        let a = hashed(seed, channel * 2 + salt, i as i64);
        let b = hashed(seed, channel * 2 + salt, i as i64 + 1);
        let w = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
        a + (b - a) * w
    };
    ((octave(s, 0) * 0.75 + octave(s * 2.0 + 17.0, 1) * 0.25) as f32).clamp(-1.0, 1.0)
}

/// A random value in −1…1 for (seed, channel, step): splitmix64.
fn hashed(seed: u64, channel: u64, step: i64) -> f64 {
    let mut z = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ channel.wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ step as u64;
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
}

fn smoothstep(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl Project {
    /// The shake block with this id.
    pub fn shake(&self, id: ShakeId) -> Option<&ShakeBlock> {
        self.shakes.iter().find(|z| z.id == id)
    }

    /// The shake block under time `t`.
    pub fn shake_at(&self, t: Time) -> Option<&ShakeBlock> {
        let i = self.shakes.partition_point(|z| z.start <= t);
        self.shakes[..i].last().filter(|z| z.contains(t))
    }

    /// The picture's motion at `t` for an output of aspect `aspect`, or
    /// `None` when nothing shakes. The preview and the export both use this.
    pub fn shake_view_at(&self, t: Time, aspect: f32) -> Option<ShakeView> {
        self.shake_at(t)?.view(t, aspect)
    }

    /// Add a block over `[start, start + duration)`, cut short where the next
    /// block begins. `None` if `start` is inside another block or less than a
    /// frame is free.
    pub fn add_shake(&mut self, start: Time, duration: Time) -> Option<ShakeId> {
        let start = start.max(Time::ZERO);
        if self.shake_at(start).is_some() {
            return None;
        }
        let limit = self.shakes.iter().find(|z| z.start > start).map_or(Time(i64::MAX), |z| z.start);
        let end = (start + duration).min(limit);
        if end - start < self.shake_frame() {
            return None;
        }
        let id = self.next_id();
        let i = self.shakes.partition_point(|z| z.start < start);
        self.shakes.insert(i, ShakeBlock::new(id, start, end - start));
        Some(id)
    }

    /// Set a block's amount, frequency, decay and edge from `params`
    /// (clamped); its id and position are kept. Returns whether anything changed.
    pub fn set_shake(&mut self, id: ShakeId, params: &ShakeBlock) -> bool {
        let Some(z) = self.shakes.iter_mut().find(|z| z.id == id) else { return false };
        let new = ShakeBlock {
            amount: params.amount,
            frequency: params.frequency,
            decay: params.decay,
            edge: params.edge,
            ..z.clone()
        }
        .clamped();
        let changed = *z != new;
        *z = new;
        changed
    }

    /// Move a block by `delta`. Refused (false) if it would overlap another
    /// block or start before zero.
    pub fn move_shake(&mut self, id: ShakeId, delta: Time) -> bool {
        let Some(z) = self.shake(id) else { return false };
        let (start, end) = (z.start + delta, z.end() + delta);
        if delta == Time::ZERO
            || start < Time::ZERO
            || self.shakes.iter().any(|o| o.id != id && o.start < end && o.end() > start)
        {
            return false;
        }
        let z = self.shakes.iter_mut().find(|z| z.id == id).unwrap();
        z.start = start;
        self.shakes.sort_by_key(|z| z.start);
        true
    }

    /// Trim one edge of a block to `to`, limited by its neighbours, zero and
    /// a minimum of one frame. Returns whether the block changed.
    pub fn trim_shake(&mut self, id: ShakeId, edge: Edge, to: Time) -> bool {
        let frame = self.shake_frame();
        let Some(z) = self.shake(id) else { return false };
        let prev_end = self.shakes.iter().filter(|o| o.id != id && o.end() <= z.start).map(ShakeBlock::end).max();
        let next_start = self.shakes.iter().filter(|o| o.id != id && o.start >= z.end()).map(|o| o.start).min();
        let (start, end) = match edge {
            Edge::Start => (to.max(prev_end.unwrap_or(Time::ZERO)).min(z.end() - frame), z.end()),
            Edge::End => (z.start, to.max(z.start + frame).min(next_start.unwrap_or(Time(i64::MAX)))),
        };
        if (start, end) == (z.start, z.end()) {
            return false;
        }
        let z = self.shakes.iter_mut().find(|z| z.id == id).unwrap();
        z.start = start;
        z.duration = end - start;
        true
    }

    /// Remove blocks. Returns whether any existed.
    pub fn delete_shakes(&mut self, ids: &[ShakeId]) -> bool {
        let before = self.shakes.len();
        self.shakes.retain(|z| !ids.contains(&z.id));
        self.shakes.len() != before
    }

    fn shake_frame(&self) -> Time {
        Time::from_frame(1, self.frame_rate)
    }

    /// Ripple edits: blocks starting at or after `from` move by `delta` like
    /// clips do (sync-lock), then any overlap this causes is resolved by
    /// cutting the head off the later block (dropped if nothing is left).
    pub(crate) fn shift_shakes(&mut self, from: Time, delta: Time) {
        if self.shakes.is_empty() || delta == Time::ZERO {
            return;
        }
        for z in self.shakes.iter_mut().filter(|z| z.start >= from) {
            z.start = (z.start + delta).max(Time::ZERO);
        }
        self.fit_shakes();
    }

    /// Sort blocks, cut overlaps (the later block loses its head) and clamp
    /// every parameter.
    pub(crate) fn fit_shakes(&mut self) {
        let frame = self.shake_frame();
        self.shakes.sort_by_key(|z| z.start);
        let mut end = Time::ZERO;
        let mut kept: Vec<ShakeBlock> = Vec::with_capacity(self.shakes.len());
        for mut z in std::mem::take(&mut self.shakes) {
            if z.start < end {
                z.duration = z.end() - end;
                z.start = end;
            }
            if z.duration >= frame {
                end = z.end();
                kept.push(z.clamped());
            }
        }
        self.shakes = kept;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rational;

    fn t(s: f64) -> Time {
        Time::from_seconds(s)
    }

    fn block() -> ShakeBlock {
        ShakeBlock { amount: 1.0, ..ShakeBlock::new(7, t(10.0), t(2.0)) }
    }

    #[test]
    fn the_same_block_shakes_the_same_way_and_ids_differ() {
        let b = block();
        let at = t(10.4);
        assert_eq!(b.view(at, 16.0 / 9.0), b.clone().view(at, 16.0 / 9.0));
        // Moving a block moves its motion with it.
        let moved = ShakeBlock { start: t(20.0), ..b.clone() };
        assert_eq!(b.view(at, 1.5), moved.view(at + t(10.0), 1.5));
        let other = ShakeBlock { id: 8, ..b.clone() };
        assert_ne!(b.view(at, 1.5), other.view(at, 1.5), "seeded per block");
    }

    #[test]
    fn starts_strong_and_fades_out_to_rest() {
        let b = ShakeBlock { decay: 1.0, ..block() };
        assert!(b.envelope(b.start) > 0.99);
        assert!(b.envelope(t(11.0)) < 0.1, "decayed by half way: {}", b.envelope(t(11.0)));
        assert_eq!(b.envelope(b.end()), 0.0);
        assert!(b.envelope(b.end() - Time(1)) < 0.01, "eased to rest at the end");
        let mut last = 2.0;
        for i in 0..200 {
            let e = b.envelope(b.start + t(i as f64 * 0.01));
            assert!(e <= last + 1e-6);
            last = e;
        }
        // No decay: full strength until the settle at the end.
        let flat = ShakeBlock { decay: 0.0, ..block() };
        assert!((flat.envelope(t(11.5)) - 1.0).abs() < 1e-6);
        assert!(b.view(b.start - Time(1), 1.0).is_none() && b.view(b.end(), 1.0).is_none());
    }

    #[test]
    fn motion_is_smooth_bounded_and_follows_frequency() {
        let b = block();
        let fps = 600.0;
        let mut prev = b.view(b.start, 16.0 / 9.0).unwrap();
        let mut crossings = 0;
        for i in 1..(fps as usize) {
            let v = b.view(b.start + t(i as f64 / fps), 16.0 / 9.0).unwrap_or(ShakeView::NONE);
            assert!(v.x.abs() <= MAX_SHAKE_OFFSET && v.y.abs() <= MAX_SHAKE_OFFSET);
            assert!(v.angle.abs() <= MAX_SHAKE_DEGREES.to_radians() + 1e-6);
            assert!((v.x - prev.x).abs() < 0.01, "smooth: no jumps between close samples");
            if (v.x > 0.0) != (prev.x > 0.0) {
                crossings += 1;
            }
            prev = v;
        }
        assert!(crossings >= 4, "12 Hz noise moves back and forth: {crossings}");
        let slow = ShakeBlock { frequency: 1.0, ..block() };
        let mut slow_cross = 0;
        let mut p = 0.0f32;
        for i in 0..600 {
            let x = slow.view(slow.start + t(i as f64 / fps), 1.0).map_or(0.0, |v| v.x);
            if i > 0 && (x > 0.0) != (p > 0.0) {
                slow_cross += 1;
            }
            p = x;
        }
        assert!(slow_cross < crossings);
    }

    #[test]
    fn over_scale_keeps_the_frame_covered() {
        for aspect in [16.0 / 9.0, 9.0 / 16.0, 1.0] {
            let b = block();
            for i in 0..120 {
                let at = b.start + t(i as f64 / 60.0);
                let Some(v) = b.view(at, aspect) else { continue };
                // Every output corner maps inside the moved picture.
                for (cx, cy) in [(-0.5f32, -0.5f32), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)] {
                    let (px, py) = (cx * aspect - v.x, cy - v.y);
                    let (c, s) = (v.angle.cos(), v.angle.sin());
                    let (qx, qy) = ((c * px + s * py) / v.scale, (-s * px + c * py) / v.scale);
                    assert!(qx.abs() <= aspect * 0.5 + 1e-4 && qy.abs() <= 0.5 + 1e-4, "{aspect} {i}");
                }
            }
        }
        assert_eq!(cover_scale(0.0, 0.0, 0.0, 1.7), 1.0);
        // Edge 0: no over-scale at all.
        let none = ShakeBlock { edge: 0.0, ..block() };
        assert_eq!(none.view(none.start, 1.0).unwrap().scale, 1.0);
    }

    #[test]
    fn blocks_add_move_trim_and_never_overlap() {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let a = p.add_shake(t(1.0), t(1.0)).unwrap();
        let b = p.add_shake(t(3.0), t(1.0)).unwrap();
        assert!(p.add_shake(t(1.5), t(1.0)).is_none(), "start inside a block");
        let c = p.add_shake(t(2.5), t(1.0)).unwrap();
        assert_eq!(p.shake(c).unwrap().end(), t(3.0), "cut short at the next block");
        assert!(!p.move_shake(a, t(1.0)), "would overlap");
        assert!(p.move_shake(a, t(4.0)));
        assert!(p.trim_shake(b, Edge::End, t(10.0)));
        assert_eq!(p.shake(b).unwrap().end(), t(5.0), "stops at the moved block");
        assert!(p.set_shake(b, &ShakeBlock { amount: 3.0, frequency: 0.0, ..ShakeBlock::new(0, t(0.0), t(1.0)) }));
        assert_eq!((p.shake(b).unwrap().amount, p.shake(b).unwrap().frequency), (1.0, MIN_SHAKE_HZ));
        assert!(p.delete_shakes(&[a, c]));
        assert_eq!(p.shakes.len(), 1);
    }

    #[test]
    fn ripple_shifts_blocks_and_cuts_overlaps() {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let a = p.add_shake(t(1.0), t(2.0)).unwrap();
        let b = p.add_shake(t(4.0), t(2.0)).unwrap();
        p.shift_shakes(t(4.0), t(-2.0));
        assert_eq!(p.shake(b).unwrap().start, t(3.0), "cut where the earlier one ends");
        assert_eq!(p.shake(b).unwrap().duration, t(1.0));
        assert_eq!(p.shake(a).unwrap().start, t(1.0));
    }
}

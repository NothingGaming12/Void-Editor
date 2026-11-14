//! Camera follow: zoom blocks whose focus moves over time, without keyframes.
//!
//! A [`ZoomBlock`] has an optional [`FocusMotion`]:
//! - [`FocusMotion::Glide`]: from a start focus to an end focus, eased
//!   (smootherstep) over the block's full-zoom hold;
//! - [`FocusMotion::Path`]: a path recorded live with the mouse
//!   ([`Recorder`]), stored simplified ([`simplify`]) and smoothed when it is
//!   sampled ([`FocusPath::at`]), with a hand adjustment (offset and scale).
//!
//! [`ZoomBlock::focus_at`] is the one function that says where the camera
//! looks at a time; [`ZoomBlock::view`] uses it, so the preview and the export
//! (which both call `Project::zoom_view_at`) always agree. Everything here is
//! pure, deterministic maths on integer flicks and the stored f32 points.
//!
//! Path times are relative to the block's start, so moving or rippling a
//! block carries its path; trims re-base it ([`ZoomBlock::rebase`]). See
//! `docs/camera-follow-design.md`.

use crate::time::{Rational, Time};
use crate::zoom::ZoomBlock;
use serde::{Deserialize, Serialize};

/// Smoothing of a new recording (0…1).
pub const DEFAULT_SMOOTHING: f32 = 0.35;
/// The Gaussian's sigma at smoothing 1, in seconds.
pub const MAX_SMOOTHING_SECONDS: f64 = 0.5;
/// Largest deviation (frame fractions) the simplifier may introduce.
pub const SIMPLIFY_TOLERANCE: f32 = 0.001;
/// A re-recorded sub-range is cross-faded into the old path over this long at each end.
pub const SEAM_SECONDS: f64 = 0.2;
/// Range of the hand-adjust scale (how far the path moves about its centre).
pub const MAX_PATH_SCALE: f32 = 2.0;
/// Range of the hand-adjust offset, frame fractions.
pub const MAX_PATH_OFFSET: f32 = 1.0;
/// Gaussian taps over ±3 sigma.
const TAPS: usize = 33;

/// One recorded sample: time relative to the block's start, and the focus
/// (frame fractions). Written as a tuple `(time, x, y)`.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FocusPoint(pub Time, pub f32, pub f32);

/// How a zoom block's focus moves (`None` on the block = fixed focus).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FocusMotion {
    /// From `from` to `to` (frame fractions), smootherstep over the full-zoom hold.
    Glide { from: [f32; 2], to: [f32; 2] },
    /// A recorded path.
    Path(FocusPath),
}

/// A recorded focus path and its hand adjustment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FocusPath {
    /// Simplified samples, sorted by time (relative to the block's start;
    /// may lie outside the block after a trim).
    pub points: Vec<FocusPoint>,
    /// 0…1: Gaussian smoothing, sigma = smoothing × [`MAX_SMOOTHING_SECONDS`].
    #[serde(default = "default_smoothing")]
    pub smoothing: f32,
    /// Added to the path (frame fractions).
    #[serde(default, skip_serializing_if = "is_zero2")]
    pub offset: [f32; 2],
    /// How far the path moves about its centre (1 = as recorded).
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub scale: f32,
}

fn default_smoothing() -> f32 {
    DEFAULT_SMOOTHING
}
fn one() -> f32 {
    1.0
}
fn is_one(v: &f32) -> bool {
    *v == 1.0
}
fn is_zero2(v: &[f32; 2]) -> bool {
    *v == [0.0, 0.0]
}

impl FocusPath {
    /// A path of `points` with default smoothing and no adjustment.
    pub fn new(points: Vec<FocusPoint>) -> Self {
        Self { points, smoothing: DEFAULT_SMOOTHING, offset: [0.0, 0.0], scale: 1.0 }
    }

    /// The raw (unsmoothed, unadjusted) path at `tau` flicks from the block
    /// start: linear between samples, holding the ends.
    pub fn raw_at(&self, tau: f64) -> [f64; 2] {
        let p = &self.points;
        let Some(first) = p.first() else { return [0.5, 0.5] };
        let i = p.partition_point(|q| (q.0.0 as f64) <= tau);
        if i == 0 {
            return [first.1 as f64, first.2 as f64];
        }
        if i == p.len() {
            let l = p[i - 1];
            return [l.1 as f64, l.2 as f64];
        }
        let (a, b) = (p[i - 1], p[i]);
        let span = (b.0.0 - a.0.0) as f64;
        let u = if span > 0.0 { (tau - a.0.0 as f64) / span } else { 1.0 };
        [a.1 as f64 + (b.1 as f64 - a.1 as f64) * u, a.2 as f64 + (b.2 as f64 - a.2 as f64) * u]
    }

    /// The smoothed path at `tau` (no adjustment): a Gaussian of the raw
    /// path with fixed taps, so the cost is constant and the result exact
    /// for a given `tau`.
    pub fn smoothed_at(&self, tau: f64) -> [f64; 2] {
        let sigma =
            self.smoothing.clamp(0.0, 1.0) as f64 * MAX_SMOOTHING_SECONDS * crate::time::TICKS_PER_SECOND as f64;
        if sigma <= 0.0 || self.points.len() < 2 {
            return self.raw_at(tau);
        }
        let (mut sum, mut acc) = (0.0, [0.0, 0.0]);
        for k in 0..TAPS {
            let x = (k as f64 / (TAPS - 1) as f64 * 2.0 - 1.0) * 3.0; // -3…3 sigmas
            let w = (-0.5 * x * x).exp();
            let p = self.raw_at(tau + x * sigma);
            acc[0] += w * p[0];
            acc[1] += w * p[1];
            sum += w;
        }
        [acc[0] / sum, acc[1] / sum]
    }

    /// The centre the scale works about: the time-weighted mean of the raw
    /// path (the plain mean when every point has one time).
    pub fn centre(&self) -> [f64; 2] {
        let p = &self.points;
        let (mut total, mut acc) = (0.0, [0.0, 0.0]);
        for w in p.windows(2) {
            let dt = (w[1].0.0 - w[0].0.0) as f64;
            acc[0] += dt * (w[0].1 as f64 + w[1].1 as f64) / 2.0;
            acc[1] += dt * (w[0].2 as f64 + w[1].2 as f64) / 2.0;
            total += dt;
        }
        if total > 0.0 {
            return [acc[0] / total, acc[1] / total];
        }
        let n = p.len().max(1) as f64;
        [p.iter().map(|q| q.1 as f64).sum::<f64>() / n, p.iter().map(|q| q.2 as f64).sum::<f64>() / n]
    }

    /// Apply the hand adjustment to a path position (not clamped).
    fn adjust(&self, p: [f64; 2], centre: [f64; 2]) -> [f64; 2] {
        let s = self.scale as f64;
        [
            centre[0] + s * (p[0] - centre[0]) + self.offset[0] as f64,
            centre[1] + s * (p[1] - centre[1]) + self.offset[1] as f64,
        ]
    }

    /// The focus at `tau` flicks from the block start: smoothed, adjusted and
    /// clamped to the frame.
    pub fn at(&self, tau: f64) -> [f32; 2] {
        let p = self.adjust(self.smoothed_at(tau), self.centre());
        [p[0].clamp(0.0, 1.0) as f32, p[1].clamp(0.0, 1.0) as f32]
    }

    /// The same path with the offset and scale baked into the points (the
    /// adjustment becomes the identity; sampling gives the same result).
    pub fn baked(&self) -> FocusPath {
        let c = self.centre();
        let points = self
            .points
            .iter()
            .map(|q| {
                let p = self.adjust([q.1 as f64, q.2 as f64], c);
                FocusPoint(q.0, p[0] as f32, p[1] as f32)
            })
            .collect();
        FocusPath { points, smoothing: self.smoothing, offset: [0.0, 0.0], scale: 1.0 }
    }

    /// Clamp the settings and drop broken points (hand-edited files). `None`
    /// when no point is left.
    pub fn clamped(mut self) -> Option<Self> {
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        self.smoothing = fin(self.smoothing, DEFAULT_SMOOTHING).clamp(0.0, 1.0);
        self.scale = fin(self.scale, 1.0).clamp(0.0, MAX_PATH_SCALE);
        for o in &mut self.offset {
            *o = fin(*o, 0.0).clamp(-MAX_PATH_OFFSET, MAX_PATH_OFFSET);
        }
        // Points may sit a little outside the frame (a baked offset); keep them sane.
        self.points.retain(|p| p.1.is_finite() && p.2.is_finite());
        for p in &mut self.points {
            p.1 = p.1.clamp(-2.0, 3.0);
            p.2 = p.2.clamp(-2.0, 3.0);
        }
        for p in &mut self.points {
            p.0 = p.0.bounded();
        }
        self.points.sort_by_key(|p| p.0);
        (!self.points.is_empty()).then_some(self)
    }
}

impl FocusMotion {
    fn clamped(self) -> Option<Self> {
        let c = |p: [f32; 2]| p.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.5 });
        match self {
            FocusMotion::Glide { from, to } => Some(FocusMotion::Glide { from: c(from), to: c(to) }),
            FocusMotion::Path(p) => p.clamped().map(FocusMotion::Path),
        }
    }
}

/// Ramer–Douglas–Peucker on a time-stamped path: keep the fewest points such
/// that the linear interpolation at every dropped point's time is within
/// `tolerance` (in x and in y). The first and last points are always kept.
pub fn simplify(points: &[FocusPoint], tolerance: f32) -> Vec<FocusPoint> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (pa, pb) = (points[a], points[b]);
        let span = (pb.0.0 - pa.0.0) as f64;
        let (mut worst, mut at) = (0.0f64, a);
        for (i, q) in points.iter().enumerate().take(b).skip(a + 1) {
            let u = if span > 0.0 { (q.0.0 - pa.0.0) as f64 / span } else { 0.0 };
            let ex = pa.1 as f64 + (pb.1 as f64 - pa.1 as f64) * u;
            let ey = pa.2 as f64 + (pb.2 as f64 - pa.2 as f64) * u;
            let d = (q.1 as f64 - ex).abs().max((q.2 as f64 - ey).abs());
            if d > worst {
                worst = d;
                at = i;
            }
        }
        if worst > tolerance as f64 {
            keep[at] = true;
            stack.push((a, at));
            stack.push((at, b));
        }
    }
    points.iter().zip(keep).filter_map(|(p, k)| k.then_some(*p)).collect()
}

fn smootherstep(x: f64) -> f64 {
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

impl ZoomBlock {
    /// Where the camera looks at `t` (frame fractions): the fixed focus, the
    /// glide, or the recorded path. The one function preview and export use.
    pub fn focus_at(&self, t: Time) -> [f32; 2] {
        let tau = (t - self.start).0 as f64;
        match &self.motion {
            None => self.focus,
            Some(FocusMotion::Glide { from, to }) => {
                let u = smootherstep(self.glide_progress(tau)) as f32;
                [from[0] + (to[0] - from[0]) * u, from[1] + (to[1] - from[1]) * u]
            }
            Some(FocusMotion::Path(p)) => p.at(tau),
        }
    }

    /// 0…1 through a glide at `tau` flicks from the start: linear over the
    /// full-zoom hold (the whole block when it has none).
    fn glide_progress(&self, tau: f64) -> f64 {
        let (mut a, mut b) = (self.ease_in.0 as f64, (self.duration - self.ease_out).0 as f64);
        if b <= a {
            (a, b) = (0.0, self.duration.0 as f64);
        }
        if b <= a { 1.0 } else { ((tau - a) / (b - a)).clamp(0.0, 1.0) }
    }

    /// The window at full zoom around the focus at `t` (what the preview's
    /// focus rectangle shows at that moment).
    pub fn focus_rect_at(&self, t: Time) -> [f32; 4] {
        crate::zoom::view_at(self.amount.clamp(crate::MIN_ZOOM_AMOUNT, crate::MAX_ZOOM_AMOUNT), self.focus_at(t), 1.0)
    }

    /// The focus sampled at `n` evenly spaced times across the block (for
    /// drawing the path on the preview).
    pub fn focus_trace(&self, n: usize) -> Vec<[f32; 2]> {
        let n = n.max(2);
        (0..n).map(|i| self.focus_at(self.start + Time(self.duration.0 * i as i64 / (n - 1) as i64))).collect()
    }

    /// The block's `start` changed by `delta` while what is on screen stayed
    /// put (a start trim, a head cut): shift the path so every point keeps
    /// its timeline time.
    pub fn rebase(&mut self, delta: Time) {
        if let Some(FocusMotion::Path(p)) = &mut self.motion {
            for q in &mut p.points {
                q.0 -= delta;
            }
        }
    }

    /// Clamp the motion (called from [`ZoomBlock::clamped`]).
    pub(crate) fn clamp_motion(&mut self) {
        self.motion = self.motion.take().and_then(FocusMotion::clamped);
    }

    /// The current motion as a recorded path with the adjustment baked in
    /// (relative times): a fixed focus is one point, a glide is sampled at
    /// every frame of `fps` and simplified.
    pub fn as_path(&self, fps: Rational) -> FocusPath {
        match &self.motion {
            Some(FocusMotion::Path(p)) => p.baked(),
            None => FocusPath::new(vec![
                FocusPoint(Time::ZERO, self.focus[0], self.focus[1]),
                FocusPoint(self.duration, self.focus[0], self.focus[1]),
            ]),
            Some(FocusMotion::Glide { .. }) => {
                let frames = self.duration.to_frame(fps).max(1);
                let pts: Vec<_> = (0..=frames)
                    .map(|i| {
                        let rel = Time::from_frame(i, fps).min(self.duration);
                        let f = self.focus_at(self.start + rel);
                        FocusPoint(rel, f[0], f[1])
                    })
                    .collect();
                FocusPath::new(simplify(&pts, SIMPLIFY_TOLERANCE * 0.25))
            }
        }
    }

    /// Put a recorded take on the block. `range` is what was recorded
    /// (timeline time); `take` holds samples in timeline time, sorted (as a
    /// [`Recorder`] makes them). A take covering the whole block replaces
    /// the motion (and resets the offset and scale); a shorter one replaces
    /// only its part of the path, cross-faded over [`SEAM_SECONDS`] at each
    /// end. Returns whether anything changed (needs at least 2 samples).
    pub fn apply_take(&mut self, range: (Time, Time), take: &[FocusPoint], fps: Rational) -> bool {
        let rel: Vec<FocusPoint> = take
            .iter()
            .filter(|p| p.0 >= self.start && p.0 <= self.end())
            .map(|p| FocusPoint(p.0 - self.start, p.1.clamp(0.0, 1.0), p.2.clamp(0.0, 1.0)))
            .collect();
        if rel.len() < 2 {
            return false;
        }
        let smoothing = match &self.motion {
            Some(FocusMotion::Path(p)) => p.smoothing,
            _ => DEFAULT_SMOOTHING,
        };
        let whole = range.0 <= self.start && range.1 >= self.end();
        let path = if whole {
            FocusPath { smoothing, ..FocusPath::new(simplify(&rel, SIMPLIFY_TOLERANCE)) }
        } else {
            let base = self.as_path(fps);
            let (t0, t1) = (rel[0].0, rel[rel.len() - 1].0);
            let seam = SEAM_SECONDS * crate::time::TICKS_PER_SECOND as f64;
            // No seam where the take reaches the block's edge: nothing is kept beyond it.
            let (fade_in, fade_out) = (range.0 > self.start, range.1 < self.end());
            let blended: Vec<FocusPoint> = rel
                .iter()
                .map(|p| {
                    let tau = p.0.0 as f64;
                    let ramp = |d: f64, on: bool| if on { smootherstep((d / seam).clamp(0.0, 1.0)) } else { 1.0 };
                    let w = ramp(tau - t0.0 as f64, fade_in).min(ramp(t1.0 as f64 - tau, fade_out));
                    let old = base.raw_at(tau);
                    FocusPoint(
                        p.0,
                        (old[0] * (1.0 - w) + p.1 as f64 * w) as f32,
                        (old[1] * (1.0 - w) + p.2 as f64 * w) as f32,
                    )
                })
                .collect();
            let blended = simplify(&blended, SIMPLIFY_TOLERANCE);
            let mut points: Vec<FocusPoint> = base.points.iter().filter(|p| p.0 < t0).copied().collect();
            // Keep the old path's value at the seam so the part before stays as it was.
            if base.points.first().is_some_and(|p| p.0 < t0) {
                let v = base.raw_at(t0.0 as f64 - 1.0);
                points.push(FocusPoint(t0 - Time(1), v[0] as f32, v[1] as f32));
            }
            points.extend(blended);
            if base.points.last().is_some_and(|p| p.0 > t1) {
                let v = base.raw_at(t1.0 as f64 + 1.0);
                points.push(FocusPoint(t1 + Time(1), v[0] as f32, v[1] as f32));
            }
            points.extend(base.points.iter().filter(|p| p.0 > t1).copied());
            points.dedup_by_key(|p| p.0);
            FocusPath { smoothing, ..FocusPath::new(points) }
        };
        let new = Some(FocusMotion::Path(path));
        let changed = self.motion != new;
        self.motion = new;
        changed
    }
}

/// Collects a live take: one sample per displayed frame, stamped with the
/// timeline time of the picture on screen.
///
/// - Samples outside the recorded range (the pre-roll) are dropped.
/// - A stalled picture (the same frame for several UI frames) keeps one
///   sample, the latest pointer position.
/// - A time earlier than the last sample (a late frame after a seek) is ignored.
/// - Skipped frames get no sample; the path interpolates over them.
#[derive(Clone, Debug)]
pub struct Recorder {
    pub range: (Time, Time),
    fps: Rational,
    samples: Vec<FocusPoint>,
}

impl Recorder {
    pub fn new(range: (Time, Time), fps: Rational) -> Self {
        Self { range, fps, samples: Vec::new() }
    }

    /// The pointer was at `pos` (frame fractions) while the picture of time
    /// `shown` was on screen.
    pub fn sample(&mut self, shown: Time, pos: [f32; 2]) {
        let t = Time::from_frame(shown.to_frame(self.fps), self.fps);
        if t < self.range.0 || t >= self.range.1 {
            return;
        }
        let pos = pos.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.5 });
        match self.samples.last_mut() {
            Some(last) if last.0 == t => *last = FocusPoint(t, pos[0], pos[1]),
            Some(last) if t < last.0 => {}
            _ => self.samples.push(FocusPoint(t, pos[0], pos[1])),
        }
    }

    /// The samples so far (timeline time).
    pub fn samples(&self) -> &[FocusPoint] {
        &self.samples
    }

    /// Whether the picture has reached the end of the range.
    pub fn finished(&self, shown: Time) -> bool {
        shown >= self.range.1 - Time::from_frame(1, self.fps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;

    fn secs(s: f64) -> Time {
        Time::from_seconds(s)
    }
    const FPS: Rational = Rational::new(60, 1);

    fn block() -> ZoomBlock {
        let mut b = ZoomBlock::new(1, secs(10.0), secs(4.0));
        b.amount = 2.0;
        b
    }

    /// A take of `f(seconds into the block)` at every frame of the block.
    fn take(b: &ZoomBlock, mut f: impl FnMut(f64) -> [f32; 2]) -> Vec<FocusPoint> {
        let mut r = Recorder::new((b.start, b.end()), FPS);
        let mut t = b.start;
        while t < b.end() {
            r.sample(t, f((t - b.start).as_seconds()));
            t += Time::from_frame(1, FPS);
        }
        r.samples().to_vec()
    }

    #[test]
    fn fixed_focus_is_unchanged() {
        let mut b = block();
        b.focus = [0.3, 0.6];
        assert_eq!(b.focus_at(b.start + secs(2.0)), [0.3, 0.6]);
        assert_eq!(b.focus_rect_at(b.start + secs(2.0)), b.focus_rect());
    }

    #[test]
    fn glide_eases_over_the_hold() {
        let mut b = block(); // 0.5 s eases → hold 0.5…3.5 s
        b.motion = Some(FocusMotion::Glide { from: [0.2, 0.3], to: [0.8, 0.7] });
        assert_eq!(b.focus_at(b.start), [0.2, 0.3]);
        assert_eq!(b.focus_at(b.start + secs(0.5)), [0.2, 0.3]);
        let mid = b.focus_at(b.start + secs(2.0));
        assert!((mid[0] - 0.5).abs() < 1e-5 && (mid[1] - 0.5).abs() < 1e-5, "{mid:?}");
        assert_eq!(b.focus_at(b.start + secs(3.5)), [0.8, 0.7]);
        assert_eq!(b.focus_at(b.end() - Time(1)), [0.8, 0.7]);
        // Monotonic, and the zoom window stays inside the frame all along.
        let mut last = 0.0;
        for i in 0..=400 {
            let t = b.start + Time(b.duration.0 * i / 400);
            let f = b.focus_at(t);
            assert!(f[0] >= last);
            last = f[0];
            if let Some([x, y, w, h]) = b.view(t) {
                assert!(x >= -1e-6 && y >= -1e-6 && x + w <= 1.0 + 1e-5 && y + h <= 1.0 + 1e-5);
            }
        }
        // No hold: over the whole block.
        b.ease_in = Time::ZERO;
        b.ease_out = Time::ZERO;
        let mid = b.focus_at(b.start + secs(2.0));
        assert!((mid[0] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn recorder_keeps_one_sample_per_shown_frame() {
        let range = (secs(1.0), secs(2.0));
        let mut r = Recorder::new(range, FPS);
        r.sample(secs(0.5), [0.1, 0.1]); // pre-roll: dropped
        let f = |n: i64| secs(1.0) + Time::from_frame(n, FPS);
        r.sample(f(0), [0.2, 0.2]);
        // A stall: the same picture for three UI frames, the pointer moving.
        r.sample(f(1), [0.3, 0.3]);
        r.sample(f(1) + Time(5), [0.31, 0.3]);
        r.sample(f(1), [0.32, 0.3]);
        // Skipped frames 2 and 3; a late picture from the past is ignored.
        r.sample(f(4), [0.5, 0.5]);
        r.sample(f(3), [0.9, 0.9]);
        r.sample(secs(2.0), [0.9, 0.9]); // at the range end: dropped
        r.sample(secs(-1.0), [f32::NAN, 2.0]);
        let s = r.samples();
        assert_eq!(s.len(), 3);
        assert_eq!(s[1], FocusPoint(f(1), 0.32, 0.3), "the latest position wins on a stall");
        assert_eq!(s[2].0, f(4));
        assert!(!r.finished(f(4)) && r.finished(secs(2.0) - Time::from_frame(1, FPS)));
    }

    #[test]
    fn record_then_replay_follows_the_pointer() {
        let mut b = block();
        let wave = |s: f64| [(0.5 + 0.3 * (s * 1.3).sin()) as f32, (0.5 + 0.2 * (s * 0.7).cos()) as f32];
        let points = take(&b, wave);
        assert!(b.apply_take((b.start, b.end()), &points, FPS));
        let Some(FocusMotion::Path(p)) = &b.motion else { panic!() };
        assert!(p.points.len() < points.len() / 2, "simplified: {} of {}", p.points.len(), points.len());
        // With no smoothing, replaying at every recorded frame gives the
        // pointer back within the simplifier's tolerance.
        let mut raw = b.clone();
        if let Some(FocusMotion::Path(p)) = &mut raw.motion {
            p.smoothing = 0.0;
        }
        for q in &points {
            let f = raw.focus_at(q.0);
            assert!((f[0] - q.1).abs() <= SIMPLIFY_TOLERANCE + 1e-5 && (f[1] - q.2).abs() <= SIMPLIFY_TOLERANCE + 1e-5);
        }
        // Smoothed: close to the slow wave, and the same every time it is asked.
        for q in &points {
            let f = b.focus_at(q.0);
            assert!((f[0] - q.1).abs() < 0.03, "{f:?} {q:?}");
            assert_eq!(f, b.focus_at(q.0));
        }
        // Recording again from the same samples gives the same block.
        let mut again = block();
        again.apply_take((again.start, again.end()), &points, FPS);
        assert_eq!(again, b);
    }

    #[test]
    fn smoothing_removes_jitter_without_lag() {
        let mut b = block();
        // A slow ramp with frame-to-frame jitter.
        let mut n = 0u32;
        let points = take(&b, |s| {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let j = (n >> 16) as f32 / 65536.0 - 0.5;
            [(0.3 + 0.1 * s) as f32 + 0.02 * j, 0.5]
        });
        b.apply_take((b.start, b.end()), &points, FPS);
        let at = |b: &ZoomBlock, s: f64| b.focus_at(b.start + secs(s))[0];
        let mut rough = b.clone();
        if let Some(FocusMotion::Path(p)) = &mut rough.motion {
            p.smoothing = 0.0;
        }
        let step = |b: &ZoomBlock| {
            (100..140)
                .map(|i| (at(b, i as f64 / 60.0 + 1.0 / 60.0) - at(b, i as f64 / 60.0)).abs())
                .fold(0.0f32, f32::max)
        };
        assert!(step(&b) < step(&rough) / 3.0, "{} vs {}", step(&b), step(&rough));
        // No lag: the middle of the ramp is where the ramp is.
        assert!((at(&b, 2.0) - 0.5).abs() < 0.005, "{}", at(&b, 2.0));
    }

    #[test]
    fn offset_and_scale_adjust_without_touching_the_points() {
        let mut b = block();
        let points = take(&b, |s| [(0.4 + 0.05 * s) as f32, 0.5]);
        b.apply_take((b.start, b.end()), &points, FPS);
        let before = b.clone();
        let Some(FocusMotion::Path(p)) = &mut b.motion else { panic!() };
        let c = p.centre();
        assert!((c[0] - 0.5).abs() < 0.002, "{c:?}");
        p.offset = [0.1, -0.05];
        p.scale = 0.0; // stand still at the centre
        let f = b.focus_at(b.start + secs(1.0));
        assert!((f[0] - 0.6).abs() < 0.002 && (f[1] - 0.45).abs() < 1e-5, "{f:?}");
        let Some(FocusMotion::Path(p)) = &mut b.motion else { panic!() };
        p.scale = 2.0;
        p.offset = [0.0, 0.0];
        let (a, z) = (b.focus_at(b.start + secs(1.0))[0], before.focus_at(before.start + secs(1.0))[0]);
        let c = c[0] as f32;
        assert!(((a - c) - 2.0 * (z - c)).abs() < 1e-4);
        // Baking the adjustment keeps every sample.
        let Some(FocusMotion::Path(p)) = &b.motion else { panic!() };
        let mut baked = b.clone();
        baked.motion = Some(FocusMotion::Path(p.baked()));
        for i in 0..40 {
            let t = b.start + Time(b.duration.0 * i / 40);
            let (x, y) = (b.focus_at(t), baked.focus_at(t));
            assert!((x[0] - y[0]).abs() < 1e-5 && (x[1] - y[1]).abs() < 1e-5);
        }
    }

    #[test]
    fn a_sub_range_take_replaces_only_its_part() {
        let mut b = block();
        let points = take(&b, |_| [0.3, 0.5]);
        b.apply_take((b.start, b.end()), &points, FPS);
        // Re-record 1.5…2.5 s at x = 0.7.
        let range = (b.start + secs(1.5), b.start + secs(2.5));
        let mut r = Recorder::new(range, FPS);
        let mut t = range.0;
        while t < range.1 {
            r.sample(t, [0.7, 0.5]);
            t += Time::from_frame(1, FPS);
        }
        assert!(b.apply_take(range, r.samples(), FPS));
        let mut raw = b.clone();
        if let Some(FocusMotion::Path(p)) = &mut raw.motion {
            p.smoothing = 0.0;
        }
        let x = |s: f64| raw.focus_at(raw.start + secs(s))[0];
        assert!((x(0.5) - 0.3).abs() < 1e-5 && (x(1.4) - 0.3).abs() < 1e-5 && (x(3.5) - 0.3).abs() < 1e-5);
        assert!((x(2.0) - 0.7).abs() < 1e-5, "{}", x(2.0));
        // The seams cross-fade instead of jumping.
        assert!(x(1.55) > 0.3 && x(1.55) < 0.7);
        for i in 0..120 {
            let s = 1.4 + i as f64 / 100.0;
            assert!((x(s + 0.01) - x(s)).abs() < 0.05, "jump at {s}");
        }
    }

    #[test]
    fn a_sub_range_take_on_a_glide_keeps_the_glide_elsewhere() {
        let mut b = block();
        b.motion = Some(FocusMotion::Glide { from: [0.2, 0.5], to: [0.8, 0.5] });
        let glide = b.clone();
        let range = (b.start + secs(3.6), b.start + secs(4.0));
        let mut r = Recorder::new(range, FPS);
        let mut t = range.0;
        while t < range.1 {
            r.sample(t, [0.5, 0.2]);
            t += Time::from_frame(1, FPS);
        }
        assert!(b.apply_take(range, r.samples(), FPS));
        if let Some(FocusMotion::Path(p)) = &mut b.motion {
            p.smoothing = 0.0;
        }
        for s in [0.2, 1.0, 2.0, 3.0] {
            let (a, g) = (b.focus_at(b.start + secs(s)), glide.focus_at(glide.start + secs(s)));
            assert!((a[0] - g[0]).abs() < 0.001 && (a[1] - g[1]).abs() < 0.001, "{s}: {a:?} {g:?}");
        }
        assert!((b.focus_at(b.start + secs(3.9))[1] - 0.2).abs() < 1e-4);
    }

    #[test]
    fn short_takes_change_nothing() {
        let mut b = block();
        assert!(!b.apply_take((b.start, b.end()), &[FocusPoint(b.start, 0.1, 0.1)], FPS));
        assert!(b.motion.is_none());
    }

    #[test]
    fn simplify_keeps_corners_and_drops_straight_runs() {
        let f = |i: i64, x: f32| FocusPoint(Time(i * 1000), x, 0.5);
        let line: Vec<_> = (0..100).map(|i| f(i, i as f32 / 100.0)).collect();
        assert_eq!(simplify(&line, 0.001), vec![line[0], line[99]]);
        let corner: Vec<_> = (0..100).map(|i| f(i, if i < 50 { 0.0 } else { (i - 50) as f32 / 50.0 })).collect();
        let s = simplify(&corner, 0.001);
        assert_eq!(s.len(), 3);
        assert_eq!(s[1], corner[50]);
    }

    #[test]
    fn paths_follow_moves_and_ripples_and_trims_keep_them_in_place() {
        let mut p = Project::default();
        let id = p.add_zoom(secs(10.0), secs(4.0)).unwrap();
        let mut b = p.zoom(id).unwrap().clone();
        let pts = take(&b, |s| [(0.3 + 0.1 * s) as f32, 0.5]);
        b.apply_take((b.start, b.end()), &pts, FPS);
        p.set_zoom(id, &b);
        let at = |p: &Project, t: f64| p.zoom(id).unwrap().focus_at(secs(t));
        let before = at(&p, 12.0);
        // A move carries the path.
        assert!(p.move_zoom(id, secs(5.0)));
        assert_eq!(at(&p, 17.0), before);
        p.shift_zooms(Time::ZERO, secs(-5.0));
        assert_eq!(at(&p, 12.0), before);
        // A start trim leaves the path where it is on the timeline, and
        // trimming back out restores it.
        assert!(p.trim_zoom(id, crate::Edge::Start, secs(11.0)));
        let x = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-5;
        assert!(x(at(&p, 12.0), before));
        assert!(p.trim_zoom(id, crate::Edge::Start, secs(10.0)));
        assert!(x(at(&p, 12.0), before));
        // A head cut (a block before it now overlapping) keeps it too.
        p.zooms.push(ZoomBlock::new(999, secs(8.0), secs(3.0)));
        p.fit_zooms();
        assert_eq!(p.zoom(id).unwrap().start, secs(11.0));
        assert!(x(at(&p, 12.0), before));
    }

    #[test]
    fn clamping_drops_broken_paths() {
        let mut b = block();
        b.motion = Some(FocusMotion::Path(FocusPath {
            points: vec![FocusPoint(Time(5), f32::NAN, 0.0)],
            smoothing: 9.0,
            offset: [5.0, f32::NAN],
            scale: -1.0,
        }));
        assert!(b.clone().clamped().motion.is_none());
        b.motion = Some(FocusMotion::Path(FocusPath {
            points: vec![FocusPoint(Time(5), 0.2, 0.0), FocusPoint(Time(1), 0.1, 0.0)],
            smoothing: 9.0,
            offset: [5.0, f32::NAN],
            scale: -1.0,
        }));
        let Some(FocusMotion::Path(p)) = b.clamped().motion else { panic!() };
        assert_eq!((p.smoothing, p.offset, p.scale), (1.0, [MAX_PATH_OFFSET, 0.0], 0.0));
        assert_eq!(p.points[0].0, Time(1));
    }
}

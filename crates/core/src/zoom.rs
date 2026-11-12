//! Zoom blocks: the zoom lane above V1.
//!
//! A [`ZoomBlock`] zooms the *composited* picture (everything under it,
//! overlays and text included) for a stretch of the timeline. There are no
//! keyframes: a block has an `amount` (1×–4×), an ease-in and an ease-out
//! length, and a `focus` point that the zoom ends up centred on.
//!
//! The picture shown at time `t` is a *view*: a square-scaled window of the
//! canvas, [`ZoomBlock::view`], as a normalised rectangle `[x, y, w, h]`.
//! The renderer draws every layer through that window (see
//! `void_render::zoom_window`), so preview and export share this one function.
//!
//! Motion: the zoom factor goes `1 → amount` as `amount^e`, where `e` is a
//! smootherstep ramp over the ease length (equal perceived speed, zero
//! velocity and acceleration at both ends). The window scales about a fixed
//! *pivot* chosen so that at full zoom the window is centred on the focus
//! point (clamped to keep the window inside the frame): the point under the
//! pivot stays put on screen while zooming, which reads as a natural push-in.

use crate::Time;
use crate::camera::FocusMotion;
use crate::edit::Edge;
use crate::project::Project;
use serde::{Deserialize, Serialize};

pub type ZoomId = u64;

/// Length of a block made without a range, in seconds.
pub const DEFAULT_ZOOM_SECONDS: f64 = 3.0;
/// Default zoom factor of a new block.
pub const DEFAULT_ZOOM_AMOUNT: f32 = 2.0;
/// Default ease-in and ease-out length, in seconds (shortened for short blocks).
pub const DEFAULT_ZOOM_EASE_SECONDS: f64 = 0.5;
pub const MIN_ZOOM_AMOUNT: f32 = 1.0;
pub const MAX_ZOOM_AMOUNT: f32 = 4.0;

/// One zoom on the zoom lane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ZoomBlock {
    pub id: ZoomId,
    pub start: Time,
    pub duration: Time,
    /// Zoom factor at full zoom, [`MIN_ZOOM_AMOUNT`]…[`MAX_ZOOM_AMOUNT`].
    pub amount: f32,
    /// Time to reach full zoom, and to leave it (`ease_in + ease_out <= duration`).
    pub ease_in: Time,
    pub ease_out: Time,
    /// What the zoom centres on, as fractions of the frame (0…1, y down),
    /// when it has no [`ZoomBlock::motion`].
    pub focus: [f32; 2],
    /// A moving focus (camera follow): a glide or a recorded path. `None` =
    /// the fixed `focus`. See [`crate::camera`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<FocusMotion>,
}

impl ZoomBlock {
    /// A block with default amount, ease and focus (the frame centre).
    pub fn new(id: ZoomId, start: Time, duration: Time) -> Self {
        let ease = Time::from_seconds(DEFAULT_ZOOM_EASE_SECONDS).min(Time(duration.0 / 2));
        Self {
            id,
            start,
            duration,
            amount: DEFAULT_ZOOM_AMOUNT,
            ease_in: ease,
            ease_out: ease,
            focus: [0.5, 0.5],
            motion: None,
        }
    }

    pub fn end(&self) -> Time {
        self.start + self.duration
    }

    pub fn contains(&self, t: Time) -> bool {
        t >= self.start && t < self.end()
    }

    /// Clamp every parameter to its valid range (hand-edited files, drags),
    /// shrinking the eases to fit the block.
    pub fn clamped(mut self) -> Self {
        self.amount = if self.amount.is_finite() { self.amount.clamp(MIN_ZOOM_AMOUNT, MAX_ZOOM_AMOUNT) } else { 1.0 };
        for f in &mut self.focus {
            *f = if f.is_finite() { f.clamp(0.0, 1.0) } else { 0.5 };
        }
        self.ease_in = self.ease_in.max(Time::ZERO).min(self.duration);
        self.ease_out = self.ease_out.max(Time::ZERO).min(self.duration - self.ease_in);
        self.clamp_motion();
        self
    }

    /// How far into the zoom the block is at `t`: 0 = not zoomed, 1 = full
    /// zoom. Smootherstep ramps over the ease lengths; 0 outside the block.
    pub fn progress(&self, t: Time) -> f32 {
        if !self.contains(t) {
            return 0.0;
        }
        let ramp = |into: Time, len: Time| {
            if len <= Time::ZERO { 1.0 } else { smootherstep((into.0 as f64 / len.0 as f64).clamp(0.0, 1.0)) }
        };
        ramp(t - self.start, self.ease_in).min(ramp(self.end() - t, self.ease_out)) as f32
    }

    /// The window of the canvas shown at full zoom (normalised `[x, y, w, h]`),
    /// centred on the fixed `focus` and kept inside the frame. A block with
    /// motion has one per time: [`ZoomBlock::focus_rect_at`].
    pub fn focus_rect(&self) -> [f32; 4] {
        view_at(self.amount.clamp(MIN_ZOOM_AMOUNT, MAX_ZOOM_AMOUNT), self.focus, 1.0)
    }

    /// The window of the canvas shown at `t` (normalised `[x, y, w, h]`);
    /// `None` outside the block or when it isn't zoomed at that moment.
    pub fn view(&self, t: Time) -> Option<[f32; 4]> {
        let e = self.progress(t);
        (e > 0.0 && self.amount > 1.0)
            .then(|| view_at(self.amount.clamp(MIN_ZOOM_AMOUNT, MAX_ZOOM_AMOUNT), self.focus_at(t), e))
    }

    /// The focus point and amount for a rectangle dragged on the frame: the
    /// block zooms so the rectangle fills the frame (its larger side decides).
    pub fn from_rect(rect: [f32; 4]) -> ([f32; 2], f32) {
        let side = rect[2].max(rect[3]).clamp(1.0 / MAX_ZOOM_AMOUNT, 1.0);
        ([rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0], 1.0 / side)
    }
}

/// The window at zoom progress `e` (0…1) for a block of `amount` and `focus`.
pub(crate) fn view_at(amount: f32, focus: [f32; 2], e: f32) -> [f32; 4] {
    let zoom = amount.powf(e);
    let size = 1.0 / zoom;
    if amount <= 1.0 + 1e-6 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    // Pivot: the fixed point of the scaling, so the final window is centred on
    // the (clamped) focus. In [0, 1] because the centre is clamped to
    // [0.5/amount, 1 - 0.5/amount].
    let half = 0.5 / amount;
    let pivot = |f: f32| {
        let c = f.clamp(half, 1.0 - half);
        ((c - half) / (1.0 - 1.0 / amount)).clamp(0.0, 1.0)
    };
    let keep = 1.0 - size;
    [pivot(focus[0]) * keep, pivot(focus[1]) * keep, size, size]
}

fn smootherstep(x: f64) -> f64 {
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

impl Project {
    /// The zoom block with this id.
    pub fn zoom(&self, id: ZoomId) -> Option<&ZoomBlock> {
        self.zooms.iter().find(|z| z.id == id)
    }

    /// The zoom block under time `t`.
    pub fn zoom_at(&self, t: Time) -> Option<&ZoomBlock> {
        let i = self.zooms.partition_point(|z| z.start <= t);
        self.zooms[..i].last().filter(|z| z.contains(t))
    }

    /// The window of the canvas the composited picture shows at `t`
    /// (normalised `[x, y, w, h]`), or `None` when it isn't zoomed. The
    /// preview and the export both draw through this.
    pub fn zoom_view_at(&self, t: Time) -> Option<[f32; 4]> {
        self.zoom_at(t)?.view(t)
    }

    /// Add a block over `[start, start + duration)`, cut short where the next
    /// block begins. `None` if `start` is inside another block or less than a
    /// frame is free.
    pub fn add_zoom(&mut self, start: Time, duration: Time) -> Option<ZoomId> {
        let start = start.max(Time::ZERO);
        if self.zoom_at(start).is_some() {
            return None;
        }
        let limit = self.zooms.iter().find(|z| z.start > start).map_or(Time(i64::MAX), |z| z.start);
        let end = (start + duration).min(limit);
        if end - start < self.zoom_frame() {
            return None;
        }
        let id = self.next_id();
        let i = self.zooms.partition_point(|z| z.start < start);
        self.zooms.insert(i, ZoomBlock::new(id, start, end - start));
        Some(id)
    }

    /// Set a block's amount, eases, focus and motion from `params` (clamped); its
    /// id and position are kept. Returns whether anything changed.
    pub fn set_zoom(&mut self, id: ZoomId, params: &ZoomBlock) -> bool {
        let Some(z) = self.zooms.iter_mut().find(|z| z.id == id) else { return false };
        let new = ZoomBlock {
            amount: params.amount,
            ease_in: params.ease_in,
            ease_out: params.ease_out,
            focus: params.focus,
            motion: params.motion.clone(),
            ..z.clone()
        }
        .clamped();
        let changed = *z != new;
        *z = new;
        changed
    }

    /// Move a block by `delta`. Refused (false) if it would overlap another
    /// block or start before zero.
    pub fn move_zoom(&mut self, id: ZoomId, delta: Time) -> bool {
        let Some(z) = self.zoom(id) else { return false };
        let (start, end) = (z.start + delta, z.end() + delta);
        if delta == Time::ZERO
            || start < Time::ZERO
            || self.zooms.iter().any(|o| o.id != id && o.start < end && o.end() > start)
        {
            return false;
        }
        let z = self.zooms.iter_mut().find(|z| z.id == id).unwrap();
        z.start = start;
        self.zooms.sort_by_key(|z| z.start);
        true
    }

    /// Trim one edge of a block to `to`, limited by its neighbours, zero and
    /// a minimum of one frame. The eases shrink if they no longer fit.
    /// Returns whether the block changed.
    pub fn trim_zoom(&mut self, id: ZoomId, edge: Edge, to: Time) -> bool {
        let frame = self.zoom_frame();
        let Some(z) = self.zoom(id) else { return false };
        let prev_end = self.zooms.iter().filter(|o| o.id != id && o.end() <= z.start).map(ZoomBlock::end).max();
        let next_start = self.zooms.iter().filter(|o| o.id != id && o.start >= z.end()).map(|o| o.start).min();
        let (start, end) = match edge {
            Edge::Start => (to.max(prev_end.unwrap_or(Time::ZERO)).min(z.end() - frame), z.end()),
            Edge::End => (z.start, to.max(z.start + frame).min(next_start.unwrap_or(Time(i64::MAX)))),
        };
        if (start, end) == (z.start, z.end()) {
            return false;
        }
        let z = self.zooms.iter_mut().find(|z| z.id == id).unwrap();
        let moved = start - z.start;
        z.start = start;
        z.duration = end - start;
        z.rebase(moved);
        *z = z.clone().clamped();
        true
    }

    /// Remove blocks. Returns whether any existed.
    pub fn delete_zooms(&mut self, ids: &[ZoomId]) -> bool {
        let before = self.zooms.len();
        self.zooms.retain(|z| !ids.contains(&z.id));
        self.zooms.len() != before
    }

    fn zoom_frame(&self) -> Time {
        Time::from_frame(1, self.frame_rate)
    }

    /// Ripple edits: blocks starting at or after `from` move by `delta` like
    /// clips do (sync-lock), then any overlap this causes is resolved by
    /// cutting the head off the later block (dropped if nothing is left).
    pub(crate) fn shift_zooms(&mut self, from: Time, delta: Time) {
        if self.zooms.is_empty() || delta == Time::ZERO {
            return;
        }
        for z in self.zooms.iter_mut().filter(|z| z.start >= from) {
            z.start = (z.start + delta).max(Time::ZERO);
        }
        self.fit_zooms();
    }

    /// Sort blocks, cut overlaps (the later block loses its head) and clamp
    /// every parameter. Never reorders ids.
    pub(crate) fn fit_zooms(&mut self) {
        let frame = self.zoom_frame();
        self.zooms.sort_by_key(|z| z.start);
        let mut end = Time::ZERO;
        let mut kept: Vec<ZoomBlock> = Vec::with_capacity(self.zooms.len());
        for mut z in std::mem::take(&mut self.zooms) {
            if z.start < end {
                let cut = end - z.start;
                z.duration = z.end() - end;
                z.start = end;
                z.rebase(cut);
            }
            if z.duration >= frame {
                end = z.end();
                kept.push(z.clamped());
            }
        }
        self.zooms = kept;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block() -> ZoomBlock {
        let mut b = ZoomBlock::new(1, Time::from_seconds(10.0), Time::from_seconds(4.0));
        b.amount = 2.0;
        b
    }

    #[test]
    fn full_zoom_is_centred_on_the_focus() {
        let mut b = block();
        b.focus = [0.3, 0.6];
        let [x, y, w, h] = b.focus_rect();
        assert!((w - 0.5).abs() < 1e-6 && (h - 0.5).abs() < 1e-6);
        assert!((x + w / 2.0 - 0.3).abs() < 1e-5, "{x}");
        assert!((y + h / 2.0 - 0.6).abs() < 1e-5, "{y}");
    }

    #[test]
    fn focus_near_an_edge_keeps_the_window_inside() {
        let mut b = block();
        b.focus = [1.0, 0.0];
        let [x, y, w, h] = b.focus_rect();
        assert!((x + w - 1.0).abs() < 1e-5 && y.abs() < 1e-5 && (w - 0.5).abs() < 1e-6 && (h - 0.5).abs() < 1e-6);
        // Every moment of the zoom stays inside the frame.
        for i in 0..=100 {
            let [x, y, w, h] = view_at(4.0, [1.0, 0.0], i as f32 / 100.0);
            assert!(x >= -1e-6 && y >= -1e-6 && x + w <= 1.0 + 1e-5 && y + h <= 1.0 + 1e-5, "{x} {y} {w} {h}");
        }
    }

    #[test]
    fn eases_in_and_out_smoothly() {
        let b = block(); // 4 s, 0.5 s eases
        assert_eq!(b.progress(b.start - Time(1)), 0.0);
        assert_eq!(b.progress(b.start), 0.0);
        assert!(b.view(b.start).is_none(), "no zoom yet at the very first frame");
        let quarter = b.progress(b.start + Time::from_seconds(0.25));
        assert!((quarter - 0.5).abs() < 1e-6, "smootherstep(0.5) = 0.5, got {quarter}");
        assert_eq!(b.progress(b.start + Time::from_seconds(1.0)), 1.0);
        assert_eq!(b.progress(b.start + Time::from_seconds(3.0)), 1.0);
        let out = b.progress(b.start + Time::from_seconds(3.75));
        assert!((out - 0.5).abs() < 1e-6);
        assert_eq!(b.progress(b.end()), 0.0);
        // Monotonic ramp.
        let mut last = 0.0;
        for i in 0..=50 {
            let p = b.progress(b.start + Time::from_seconds(i as f64 * 0.01));
            assert!(p >= last);
            last = p;
        }
    }

    #[test]
    fn zero_eases_jump_to_full_zoom() {
        let mut b = block();
        b.ease_in = Time::ZERO;
        b.ease_out = Time::ZERO;
        assert_eq!(b.progress(b.start), 1.0);
        assert_eq!(b.progress(b.end() - Time(1)), 1.0);
    }

    #[test]
    fn amount_one_never_zooms() {
        let mut b = block();
        b.amount = 1.0;
        assert!(b.view(b.start + Time::from_seconds(2.0)).is_none());
    }

    #[test]
    fn clamping_fits_the_eases_and_ranges() {
        let mut b = block();
        b.amount = 9.0;
        b.focus = [-1.0, f32::NAN];
        b.ease_in = Time::from_seconds(3.0);
        b.ease_out = Time::from_seconds(3.0);
        let b = b.clamped();
        assert_eq!(b.amount, MAX_ZOOM_AMOUNT);
        assert_eq!(b.focus, [0.0, 0.5]);
        assert!(b.ease_in + b.ease_out <= b.duration);
    }

    #[test]
    fn a_dragged_rectangle_sets_focus_and_amount() {
        let (focus, amount) = ZoomBlock::from_rect([0.25, 0.25, 0.5, 0.4]);
        assert_eq!(focus, [0.5, 0.45]);
        assert!((amount - 2.0).abs() < 1e-6);
        // Tiny rectangles stop at the maximum zoom, huge ones at 1×.
        assert_eq!(ZoomBlock::from_rect([0.4, 0.4, 0.05, 0.05]).1, MAX_ZOOM_AMOUNT);
        assert_eq!(ZoomBlock::from_rect([0.0, 0.0, 1.0, 1.0]).1, 1.0);
    }

    fn project() -> Project {
        Project::default()
    }

    fn secs(s: f64) -> Time {
        Time::from_seconds(s)
    }

    #[test]
    fn add_cuts_to_the_gap_and_refuses_overlap() {
        let mut p = project();
        let a = p.add_zoom(secs(5.0), secs(3.0)).unwrap();
        assert!(p.add_zoom(secs(6.0), secs(1.0)).is_none(), "start inside a block");
        // Starts free, runs into the next block: cut short.
        let b = p.add_zoom(secs(2.0), secs(10.0)).unwrap();
        assert_eq!(p.zoom(b).unwrap().end(), secs(5.0));
        assert_eq!(p.zooms.iter().map(|z| z.id).collect::<Vec<_>>(), vec![b, a]);
        // The eases of a short block fit inside it.
        let c = p.add_zoom(secs(8.0), secs(0.4)).unwrap();
        let c = p.zoom(c).unwrap();
        assert!(c.ease_in + c.ease_out <= c.duration);
        assert!(p.add_zoom(secs(8.0), secs(1.0)).is_none());
    }

    #[test]
    fn move_and_trim_respect_neighbours() {
        let mut p = project();
        let a = p.add_zoom(secs(2.0), secs(2.0)).unwrap();
        let b = p.add_zoom(secs(6.0), secs(2.0)).unwrap();
        assert!(!p.move_zoom(a, secs(3.0)), "would overlap b");
        assert!(p.move_zoom(a, secs(1.0)));
        assert_eq!(p.zoom(a).unwrap().start, secs(3.0));
        assert!(!p.move_zoom(a, secs(-4.0)), "before zero");
        // Trims stop at the neighbour and at one frame.
        assert!(p.trim_zoom(a, Edge::End, secs(20.0)));
        assert_eq!(p.zoom(a).unwrap().end(), secs(6.0));
        assert!(!p.trim_zoom(b, Edge::Start, secs(0.0)), "a touches b already");
        assert_eq!(p.zoom(b).unwrap().start, secs(6.0));
        assert!(p.trim_zoom(b, Edge::End, secs(0.0)));
        assert_eq!(p.zoom(b).unwrap().duration, Time::from_frame(1, p.frame_rate));
        assert!(p.trim_zoom(a, Edge::Start, secs(0.0)));
        assert_eq!(p.zoom(a).unwrap().start, Time::ZERO);
        let z = p.zoom(a).unwrap();
        assert!(z.ease_in + z.ease_out <= z.duration);
        assert!(p.delete_zooms(&[a]));
        assert!(!p.delete_zooms(&[a]));
    }

    #[test]
    fn ripple_edits_carry_zoom_blocks() {
        use crate::{Rational, Source, SourceVideo};
        let mut p = project();
        let src = p.add_source(Source {
            id: 0,
            path: "x.mp4".into(),
            name: "x".into(),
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
        let split = p.split(&ids, secs(10.0));
        let z = p.add_zoom(secs(15.0), secs(3.0)).unwrap();
        // Delete the first 10 s with ripple: the later block moves 10 s left, like the clips.
        p.ripple_delete(&ids);
        assert_eq!(p.clip(split[0]).unwrap().1.start, Time::ZERO);
        assert_eq!(p.zoom(z).unwrap().start, secs(5.0));
        // A block straddling the cut isn't moved, and a later one can't overlap it.
        let w = p.add_zoom(secs(0.0), secs(4.0)).unwrap();
        p.shift_zooms(secs(2.0), secs(-3.0));
        let (w, z) = (p.zoom(w).unwrap(), p.zoom(z).unwrap());
        assert!(w.end() <= z.start, "{:?} {:?}", w, z);
    }
}

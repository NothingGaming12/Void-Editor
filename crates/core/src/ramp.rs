//! Speed ramps: eased speed changes inside a clip, made from presets (no
//! keyframes).
//!
//! A ramp is not a new kind of time mapping. It is generated as a run of
//! short consecutive *pieces* of the clip (about [`PIECE_SECONDS`] each),
//! every piece an ordinary clip with its own constant [`Speed`], so the whole
//! engine (decode, keep-pitch audio, scrubbing, reverse, export) plays it
//! with the code it already has. The pieces of one ramp share
//! [`Clip::ramp`], the id of a [`SpeedRamp`] in [`Project::ramps`] that keeps
//! the preset and its parameters, so the ramp can be edited (pieces merged
//! back into one clip and generated again) or removed (merged back).
//!
//! Pieces of a ramp follow each other with no gap, play one continuous
//! stretch of the source and have no transitions between them
//! ([`Project::continues`]). The engine uses that: at a cut between two such
//! pieces it keeps decoding with the same video decoder and the same audio
//! reader instead of treating it as a cut. An edit that breaks the run (a
//! piece moved away, an inner edge trimmed, a transition between pieces)
//! dissolves the ramp ([`Project::fit_ramps`]): the pieces stay, with their
//! speeds, as plain clips.
//!
//! Shapes ([`RampPreset`]), in timeline time, `b` = the clip's own (base)
//! speed, `T` = target, `R` = ramp length, `H` = hold length:
//! - Slow-mo dip / Speed-up: ease `b → T` over `R`, hold `T` for `H`, ease
//!   back over `R`. Centred on the anchor.
//! - Ease in: ease `b → T` over `R`, then hold `T` for `H`, ending at the anchor.
//! - Ease out: hold `T` for `H`, then ease `T → b` over `R`, starting at the anchor.
//! - Hit-slow: snap to `T` at the anchor (the hit), hold `H`, ease back over `R`.
//!
//! Where the anchor is and how far the ramp may reach is [`ramp_window`]:
//! the in/out range when it lies on the clip, else the whole clip. A shape
//! that doesn't fit is shortened (all its parts in proportion).

use crate::edit::clamp_fades;
use crate::project::{Clip, ClipId, LinkId, Project, Speed};
use crate::time::{Rational, Time};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub type RampId = u64;

/// Target length of one constant-speed piece of a ramp (rounded to whole
/// frames: 3 at 60 fps, 6 at 120 fps).
pub const PIECE_SECONDS: f64 = 0.05;
pub const MIN_RAMP_SECONDS: f64 = 0.05;
pub const MAX_RAMP_SECONDS: f64 = 3.0;
pub const MAX_HOLD_SECONDS: f64 = 10.0;

/// The ramp shapes. See the module docs.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RampPreset {
    #[default]
    SlowDip,
    SpeedUp,
    EaseIn,
    EaseOut,
    HitSlow,
}

impl RampPreset {
    pub const ALL: [RampPreset; 5] =
        [RampPreset::SlowDip, RampPreset::SpeedUp, RampPreset::EaseIn, RampPreset::EaseOut, RampPreset::HitSlow];

    pub fn label(self) -> &'static str {
        match self {
            RampPreset::SlowDip => "Slow-mo dip",
            RampPreset::SpeedUp => "Speed-up",
            RampPreset::EaseIn => "Ease in",
            RampPreset::EaseOut => "Ease out",
            RampPreset::HitSlow => "Hit-slow",
        }
    }

    /// One line on what it does (dialog tooltip).
    pub fn describe(self) -> &'static str {
        match self {
            RampPreset::SlowDip => "Normal, then slow, then normal again; centred on the playhead or the in/out range",
            RampPreset::SpeedUp => "Normal, then fast, then normal again; centred on the playhead or the in/out range",
            RampPreset::EaseIn => "Slows down into the end of the clip or of the in/out range",
            RampPreset::EaseOut => "Starts slow and speeds up to normal, from the clip or in/out start",
            RampPreset::HitSlow => "Snaps to slow at the playhead (the hit), holds, then eases back",
        }
    }
}

/// What a ramp does: the preset and its three numbers.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RampParams {
    pub preset: RampPreset,
    /// Length of each eased part, seconds of timeline.
    pub ramp_seconds: f64,
    /// Speed held in the middle (slow or fast).
    pub target: Speed,
    /// How long the target speed is held, seconds of timeline.
    pub hold_seconds: f64,
}

impl Default for RampParams {
    fn default() -> Self {
        Self::preset(RampPreset::SlowDip)
    }
}

impl RampParams {
    /// The preset with its default numbers.
    pub fn preset(preset: RampPreset) -> Self {
        let (ramp, target, hold) = match preset {
            RampPreset::SlowDip => (0.3, 0.3, 0.8),
            RampPreset::SpeedUp => (0.3, 3.0, 0.6),
            RampPreset::EaseIn => (0.5, 0.3, 1.0),
            RampPreset::EaseOut => (0.5, 0.3, 1.0),
            RampPreset::HitSlow => (0.4, 0.2, 0.5),
        };
        Self { preset, ramp_seconds: ramp, target: Speed::from_f64(target), hold_seconds: hold }
    }

    /// Lengths in range, speed valid (hand-edited files, dialog fields).
    pub fn clamped(self) -> Self {
        let fin = |x: f64, d: f64| if x.is_finite() { x } else { d };
        Self {
            preset: self.preset,
            ramp_seconds: fin(self.ramp_seconds, 0.3).clamp(MIN_RAMP_SECONDS, MAX_RAMP_SECONDS),
            target: self.target.checked(),
            hold_seconds: fin(self.hold_seconds, 0.5).clamp(0.0, MAX_HOLD_SECONDS),
        }
    }

    /// The shape as segments of timeline time, starting at the shape's start.
    pub fn segments(&self, base: Speed) -> Vec<Segment> {
        let (b, t) = (base.as_f64(), self.target.as_f64());
        let (r, h) = (self.ramp_seconds, self.hold_seconds);
        let ease = |from, to| Segment { seconds: r, from, to };
        let hold = Segment { seconds: h, from: t, to: t };
        match self.preset {
            RampPreset::SlowDip | RampPreset::SpeedUp => vec![ease(b, t), hold, ease(t, b)],
            RampPreset::EaseIn => vec![ease(b, t), hold],
            RampPreset::EaseOut | RampPreset::HitSlow => vec![hold, ease(t, b)],
        }
    }

    /// Source seconds from the start of the shape to its anchor (see the
    /// module docs), and the source seconds the whole shape plays.
    fn anchor_and_span(&self, base: Speed) -> (f64, f64) {
        let segs = self.segments(base);
        let total: f64 = segs.iter().map(Segment::source_seconds).sum();
        let anchor = match self.preset {
            RampPreset::SlowDip | RampPreset::SpeedUp => segs[0].source_seconds() + segs[1].source_seconds() / 2.0,
            RampPreset::EaseIn => total,
            RampPreset::EaseOut | RampPreset::HitSlow => 0.0,
        };
        (anchor, total)
    }

    /// How much longer (positive) or shorter the clip gets when the whole
    /// shape fits (seconds): the shape's length against playing the same
    /// source at the base speed.
    pub fn timeline_change(&self, base: Speed) -> f64 {
        let (_, source) = self.anchor_and_span(base);
        self.shape_seconds(base) - source / base.as_f64()
    }

    /// Timeline length of the shape (seconds).
    pub fn shape_seconds(&self, base: Speed) -> f64 {
        self.segments(base).iter().map(|s| s.seconds).sum()
    }

    /// Speed at `u` seconds into the shape (the smooth curve the pieces
    /// follow; for drawing).
    pub fn speed_at(&self, base: Speed, u: f64) -> f64 {
        let mut u = u.max(0.0);
        let segs = self.segments(base);
        for s in &segs {
            if u <= s.seconds {
                return s.speed_at(u);
            }
            u -= s.seconds;
        }
        segs.last().map_or(base.as_f64(), |s| s.to)
    }

    /// The constant-speed pieces of the shape at frame rate `fps`, scaled
    /// in time by `k` (≤ 1 when shortened to fit): (whole frames, speed).
    /// Neighbours with equal speeds are merged.
    pub fn pieces(&self, base: Speed, fps: Rational, k: f64) -> Vec<(i64, Speed)> {
        let fps_f = fps.as_f64();
        let step = ((PIECE_SECONDS * fps_f).round() as i64).max(1);
        let mut out: Vec<(i64, Speed)> = vec![];
        let mut push = |frames: i64, speed: Speed| {
            if frames <= 0 {
                return;
            }
            match out.last_mut() {
                Some(last) if last.1 == speed => last.0 += frames,
                _ => out.push((frames, speed)),
            }
        };
        for s in self.segments(base) {
            let frames = (s.seconds * k * fps_f).round() as i64;
            if frames <= 0 {
                continue;
            }
            if s.from == s.to {
                push(frames, Speed::from_f64(s.from));
                continue;
            }
            let m = ((frames as f64 / step as f64).round() as i64).clamp(1, frames);
            let mut done = 0;
            for i in 0..m {
                let end = frames * (i + 1) / m;
                let mid = (done + end) as f64 / 2.0 / frames as f64;
                push(end - done, Speed::from_f64(s.from + (s.to - s.from) * smootherstep(mid)));
                done = end;
            }
        }
        out
    }
}

/// One part of a ramp shape: `seconds` of timeline easing from speed `from`
/// to `to` (equal for a hold).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Segment {
    pub seconds: f64,
    pub from: f64,
    pub to: f64,
}

impl Segment {
    pub fn speed_at(&self, u: f64) -> f64 {
        if self.seconds <= 0.0 {
            return self.to;
        }
        self.from + (self.to - self.from) * smootherstep((u / self.seconds).clamp(0.0, 1.0))
    }

    /// Source seconds played (smootherstep is symmetric: its mean is ½).
    fn source_seconds(&self) -> f64 {
        self.seconds * (self.from + self.to) / 2.0
    }
}

fn smootherstep(x: f64) -> f64 {
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

/// A ramp on [`Project::ramps`]: its parameters and where it sits in the
/// source, so it can be generated again after an edit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpeedRamp {
    pub id: RampId,
    pub params: RampParams,
    /// The clip's own speed outside the ramp (what Remove restores).
    pub base: Speed,
    /// Source time of the anchor, and the source range the ramp stays
    /// within (`lo < hi`; direction-independent: for a reversed clip `lo`
    /// plays last).
    pub anchor: Time,
    pub lo: Time,
    pub hi: Time,
}

impl SpeedRamp {
    /// Highest speed any piece plays at (proxy/original choice for the
    /// whole ramp, so it never switches in the middle).
    pub fn peak(&self) -> Speed {
        if self.params.target.as_f64() > self.base.as_f64() { self.params.target } else { self.base }
    }
}

/// Where a ramp on `clip` goes, in timeline time: `(anchor, lo, hi)`.
///
/// The ramp stays within the marked in/out range where it overlaps the clip
/// (at least a frame), else within the whole clip. The anchor (see the module
/// docs) is: Slow-mo dip and Speed-up, the middle of the marked range, else
/// the playhead when it is on the clip, else the clip's middle; Hit-slow, the
/// in point, else the playhead on the clip, else the clip start; Ease in, the
/// end of the range; Ease out, its start.
pub fn ramp_window(
    clip: &Clip,
    preset: RampPreset,
    playhead: Time,
    marks: Option<(Time, Time)>,
    frame: Time,
) -> (Time, Time, Time) {
    let marked = marks
        .map(|(a, b)| (a.max(clip.start), b.min(clip.end())))
        .filter(|(a, b)| *b - *a >= frame && (*a > clip.start || *b < clip.end()));
    let (lo, hi) = marked.unwrap_or((clip.start, clip.end()));
    let on_clip = playhead >= lo && playhead < hi;
    let anchor = match preset {
        RampPreset::SlowDip | RampPreset::SpeedUp => match marked {
            Some(_) => Time((lo.0 + hi.0) / 2),
            None if on_clip => playhead,
            None => Time((lo.0 + hi.0) / 2),
        },
        RampPreset::HitSlow => match marked {
            Some(_) => lo,
            None if on_clip => playhead,
            None => lo,
        },
        RampPreset::EaseIn => hi,
        RampPreset::EaseOut => lo,
    };
    (anchor, lo, hi)
}

/// Why a ramp couldn't be made (shown in the status line).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RampError {
    NoClip,
    /// Text, still images and clips without a source have no speed.
    NoSpeed,
    /// Linked clips are trimmed or timed differently (Alt-edited), so one
    /// set of pieces can't fit them all.
    LinksDiffer,
    /// The ramp would be under a frame, or change nothing.
    TooShort,
    /// The new length would run into a clip on another track.
    NoRoom,
}

impl RampError {
    pub fn message(self) -> &'static str {
        match self {
            RampError::NoClip => "select a clip, or put the playhead on one",
            RampError::NoSpeed => "text, images and freeze frames have no speed",
            RampError::LinksDiffer => "its linked clips are trimmed differently; line them up first",
            RampError::TooShort => "the ramp would be shorter than a frame or change nothing",
            RampError::NoRoom => "no room, it would overlap another clip",
        }
    }
}

impl Project {
    /// The ramp with this id.
    pub fn ramp(&self, id: RampId) -> Option<&SpeedRamp> {
        self.ramps.iter().find(|r| r.id == id)
    }

    /// The ramp `clip` is a piece of.
    pub fn ramp_of(&self, clip: ClipId) -> Option<&SpeedRamp> {
        self.clip(clip).and_then(|(_, c)| c.ramp).and_then(|r| self.ramp(r))
    }

    /// Speed that decides how `clip` is played (proxy or original): a
    /// ramp's peak for its pieces, else the clip's own speed.
    pub fn play_speed(&self, clip: &Clip) -> Speed {
        clip.ramp.and_then(|r| self.ramp(r)).map_or(clip.speed, SpeedRamp::peak)
    }

    /// The pieces of ramp `id`, per track (each in timeline order).
    pub fn ramp_pieces(&self, id: RampId) -> Vec<(crate::TrackId, Vec<&Clip>)> {
        self.tracks
            .iter()
            .map(|t| (t.id, t.clips.iter().filter(|c| c.ramp == Some(id)).collect::<Vec<_>>()))
            .filter(|(_, v)| !v.is_empty())
            .collect()
    }

    /// `ids` plus every piece of any ramp among them (a click selects a
    /// whole ramp, like a link group).
    pub fn with_ramps(&self, ids: &[ClipId]) -> Vec<ClipId> {
        let ramps: BTreeSet<RampId> = ids.iter().filter_map(|&id| self.clip(id)?.1.ramp).collect();
        let mut out: BTreeSet<ClipId> = ids.iter().copied().collect();
        if !ramps.is_empty() {
            for t in &self.tracks {
                out.extend(t.clips.iter().filter(|c| c.ramp.is_some_and(|r| ramps.contains(&r))).map(|c| c.id));
            }
        }
        out.into_iter().collect()
    }

    /// Whether `next` carries on exactly where `prev` stops: the same ramp,
    /// source and stream and direction, no gap on the timeline or in the
    /// source, and no transition between them. The engine plays such a cut
    /// as one stretch (same decoder, same audio reader).
    pub fn continues(prev: &Clip, next: &Clip) -> bool {
        prev.ramp.is_some()
            && prev.ramp == next.ramp
            && prev.source == next.source
            && prev.stream == next.stream
            && prev.reverse == next.reverse
            && prev.end() == next.start
            && next.transition_in.is_none()
            && if prev.reverse { next.source_end() == prev.source_in } else { next.source_in == prev.source_end() }
    }

    /// Put a speed ramp on `clip` (and its linked clips): `anchor`, `lo` and
    /// `hi` are timeline times on the clip ([`ramp_window`]). The clip is
    /// replaced by its pieces (the first keeps its id), later clips ripple
    /// on every track by the change in length (sync-lock, like
    /// [`Project::set_speed`]). Nothing changes on an error.
    pub fn add_ramp(
        &mut self,
        clip: ClipId,
        params: RampParams,
        anchor: Time,
        lo: Time,
        hi: Time,
    ) -> Result<RampId, RampError> {
        let (_, c) = self.clip(clip).ok_or(RampError::NoClip)?;
        let c = c.clone();
        if self.is_still(&c) || c.is_synthetic() {
            return Err(RampError::NoSpeed);
        }
        let mut next = self.clone();
        // A clip already in a ramp gets a new ramp in place of the old one.
        if let Some(old) = c.ramp {
            next.merge_ramp(old)?;
        }
        let c = next.clip(clip).ok_or(RampError::NoClip)?.1.clone();
        let src = |t: Time| c.source_time(t.clamp(c.start, c.end()));
        let (a, b) = (src(lo), src(hi));
        let ramp = SpeedRamp {
            id: next.next_id(),
            params: params.clamped(),
            base: c.speed,
            anchor: src(anchor),
            lo: a.min(b),
            hi: a.max(b),
        };
        let id = ramp.id;
        next.generate(clip, ramp)?;
        *self = next;
        Ok(id)
    }

    /// Change ramp `id` to `params` (merged back and generated again).
    pub fn set_ramp(&mut self, id: RampId, params: RampParams) -> Result<(), RampError> {
        let ramp = self.ramp(id).ok_or(RampError::NoClip)?.clone();
        if ramp.params == params.clamped() {
            return Err(RampError::TooShort);
        }
        self.regenerate(id, SpeedRamp { params: params.clamped(), ..ramp })
    }

    /// Change the speed outside ramp `id` (the faster/slower keys on a ramp).
    pub fn set_ramp_base(&mut self, id: RampId, base: Speed) -> Result<(), RampError> {
        let ramp = self.ramp(id).ok_or(RampError::NoClip)?.clone();
        let base = base.checked();
        if ramp.base == base {
            return Err(RampError::TooShort);
        }
        self.regenerate(id, SpeedRamp { base, ..ramp })
    }

    /// Play ramp `id` backwards (or forwards again), with all its pieces: the
    /// pieces are merged, reversed together and generated again, so the ramp
    /// keeps its shape around the same source moment.
    pub fn set_ramp_reverse(&mut self, id: RampId, reverse: bool) -> Result<(), RampError> {
        let ramp = self.ramp(id).ok_or(RampError::NoClip)?.clone();
        if self.ramp_pieces(id).iter().all(|(_, v)| v.iter().all(|c| c.reverse == reverse)) {
            return Err(RampError::TooShort);
        }
        let mut next = self.clone();
        let lead = next.merge_ramp(id)?;
        for g in next.with_links(&[lead]) {
            if let Some(c) = next.clip_mut(g) {
                c.reverse = reverse;
            }
        }
        next.generate(lead, ramp)?;
        *self = next;
        Ok(())
    }

    /// Remove ramp `id`: its pieces become one clip at the base speed again.
    pub fn remove_ramp(&mut self, id: RampId) -> bool {
        let mut next = self.clone();
        if next.merge_ramp(id).is_err() {
            return false;
        }
        next.fit_transitions();
        *self = next;
        true
    }

    fn regenerate(&mut self, id: RampId, ramp: SpeedRamp) -> Result<(), RampError> {
        let mut next = self.clone();
        let lead = next.merge_ramp(id)?;
        if next.clip(lead).is_some_and(|(_, c)| c.speed != ramp.base) {
            let ids = [lead];
            if !next.set_speed(&ids, ramp.base) {
                return Err(RampError::NoRoom);
            }
        }
        next.generate(lead, ramp)?;
        *self = next;
        Ok(())
    }

    /// Merge the pieces of ramp `id` back into one clip per track at the
    /// ramp's base speed, rippling later clips by the change. Removes the
    /// ramp entry. Returns the merged clip on the first track (the first
    /// piece's id).
    fn merge_ramp(&mut self, id: RampId) -> Result<ClipId, RampError> {
        let ramp = self.ramp(id).ok_or(RampError::NoClip)?.clone();
        let frame = Time::from_frame(1, self.frame_rate);
        let per_track: Vec<(crate::TrackId, Vec<Clip>)> =
            self.ramp_pieces(id).into_iter().map(|(t, v)| (t, v.into_iter().cloned().collect::<Vec<_>>())).collect();
        let lead = per_track.first().map(|(_, v)| v[0].id).ok_or(RampError::NoClip)?;
        let old_end = per_track.iter().map(|(_, v)| v.last().unwrap().end()).max().unwrap();
        let mut all: Vec<ClipId> = vec![];
        let mut merged_ids = vec![];
        for (track, pieces) in &per_track {
            let first = &pieces[0];
            let last = pieces.last().unwrap();
            let lo = pieces.iter().map(|p| p.source_in).min().unwrap();
            let hi = pieces.iter().map(|p| p.source_end()).max().unwrap();
            let duration = round_frames(ramp.base.timeline_span(hi - lo), self.frame_rate).max(frame);
            let mut m = Clip {
                duration,
                source_in: lo,
                speed: ramp.base,
                fade_out: last.fade_out,
                ramp: None,
                ..first.clone()
            };
            clamp_fades(&mut m);
            all.extend(pieces.iter().map(|p| p.id));
            merged_ids.push(m.id);
            let t = self.track_mut(*track).unwrap();
            t.clips.retain(|c| c.ramp != Some(id));
            t.clips.push(m);
            t.clips.sort_by_key(|c| c.start);
        }
        self.ramps.retain(|r| r.id != id);
        let new_end = merged_ids.iter().filter_map(|&m| self.clip(m)).map(|(_, c)| c.end()).max().unwrap();
        if new_end != old_end {
            self.shift_after(old_end, new_end - old_end, &merged_ids);
        }
        if overlaps(self) {
            return Err(RampError::NoRoom);
        }
        Ok(lead)
    }

    /// Replace `clip` and its links (one ordinary clip each, timed alike) by
    /// the pieces of `ramp`, and record the ramp.
    fn generate(&mut self, clip: ClipId, ramp: SpeedRamp) -> Result<(), RampError> {
        let fps = self.frame_rate;
        let frame = Time::from_frame(1, fps);
        let lead = self.clip(clip).ok_or(RampError::NoClip)?.1.clone();
        let group: Vec<ClipId> = self.with_links(&[clip]);
        let members: Vec<(crate::TrackId, Clip)> =
            group.iter().filter_map(|&g| self.clip(g)).map(|(t, c)| (t.id, c.clone())).collect();
        if members.iter().any(|(_, m)| {
            m.start != lead.start
                || m.duration != lead.duration
                || m.source_in != lead.source_in
                || m.speed != lead.speed
                || m.reverse != lead.reverse
        }) {
            return Err(RampError::LinksDiffer);
        }
        let base = ramp.base;
        let (s0, s1) = (lead.source_in, lead.source_end());
        let span = s1 - s0;
        // Offsets in playing order (a reversed clip plays its range downwards).
        let off = |src: Time| if lead.reverse { s1 - src } else { src - s0 }.clamp(Time::ZERO, span);
        let anchor = off(ramp.anchor);
        let (lo, hi) = {
            let (a, b) = (off(ramp.lo), off(ramp.hi));
            (a.min(b), a.max(b))
        };
        let anchor = anchor.clamp(lo, hi);
        let (a_s, total_s) = ramp.params.anchor_and_span(base);
        let room_before = (anchor - lo).as_seconds();
        let room_after = (hi - anchor).as_seconds();
        let mut k: f64 = 1.0;
        if a_s > 0.0 {
            k = k.min(room_before / a_s);
        }
        if total_s - a_s > 0.0 {
            k = k.min(room_after / (total_s - a_s));
        }
        let shape = ramp.params.pieces(base, fps, k.max(0.0));
        if shape.is_empty() || shape.iter().all(|(_, s)| *s == base) {
            return Err(RampError::TooShort);
        }
        // Timeline pieces: (duration, speed); the source they play follows.
        let mut plan: Vec<(Time, Speed)> = vec![];
        let start_src = (anchor - Time::from_seconds(a_s * k)).max(Time::ZERO);
        let pre = round_frames(base.timeline_span(start_src), fps);
        let mut used = Time::ZERO;
        if pre >= frame {
            plan.push((pre, base));
            used += base.source_span(pre);
        }
        for (frames, speed) in shape {
            let mut d = Time::from_frame(frames, fps);
            let left = span - used;
            if speed.source_span(d) > left {
                d = floor_frames(speed.timeline_span(left), fps);
            }
            if d < frame {
                break;
            }
            plan.push((d, speed));
            used += speed.source_span(d);
        }
        let rest = span - used;
        let post = round_frames(base.timeline_span(rest), fps);
        if post >= frame {
            match plan.last_mut() {
                Some(last) if last.1 == base => last.0 += post,
                _ => plan.push((post, base)),
            }
        }
        if plan.len() < 2 {
            return Err(RampError::TooShort);
        }

        // Links: piece i of every member shares one link id (piece 0 keeps the old).
        let links: Vec<Option<LinkId>> =
            (0..plan.len()).map(|i| if i == 0 { lead.link } else { lead.link.map(|_| self.next_id()) }).collect();
        let old_end = lead.end();
        let mut new_ids = vec![];
        for (track, m) in &members {
            let mut at = m.start;
            let mut played = Time::ZERO;
            let mut pieces = vec![];
            for (i, &(d, speed)) in plan.iter().enumerate() {
                let adv = speed.source_span(d);
                // (The last piece's whole frames may reach a little past the start of the file.)
                let source_in = if m.reverse { (s1 - played - adv).max(Time::ZERO) } else { s0 + played };
                let mut p = Clip {
                    id: if i == 0 { m.id } else { self.next_id() },
                    start: at,
                    source_in,
                    duration: d,
                    speed,
                    link: if m.link.is_some() { links[i] } else { None },
                    fade_in: if i == 0 { m.fade_in } else { Time::ZERO },
                    fade_out: if i + 1 == plan.len() { m.fade_out } else { Time::ZERO },
                    transition_in: if i == 0 { m.transition_in } else { None },
                    ramp: Some(ramp.id),
                    ..m.clone()
                };
                clamp_fades(&mut p);
                at += d;
                played += adv;
                pieces.push(p);
            }
            new_ids.extend(pieces.iter().map(|p| p.id));
            let t = self.track_mut(*track).unwrap();
            t.clips.retain(|c| c.id != m.id);
            t.clips.extend(pieces);
            t.clips.sort_by_key(|c| c.start);
        }
        let new_end = lead.start + plan.iter().map(|(d, _)| *d).fold(Time::ZERO, |a, b| a + b);
        if new_end != old_end {
            self.shift_after(old_end, new_end - old_end, &new_ids);
        }
        if overlaps(self) {
            return Err(RampError::NoRoom);
        }
        self.ramps.push(ramp);
        self.ramps.sort_by_key(|r| r.id);
        self.fit_transitions();
        Ok(())
    }

    /// Keep ramps consistent after an edit: a ramp whose pieces no longer
    /// follow each other on every track (see [`Project::continues`]), or
    /// whose tracks no longer cut at the same times, is dissolved (its
    /// pieces keep their speeds as plain clips). Entries without pieces and
    /// pieces of unknown ramps are cleared. Called through
    /// [`Project::fit_transitions`], so by every edit op and `repair()`.
    pub fn fit_ramps(&mut self) {
        if self.ramps.is_empty() && self.tracks.iter().all(|t| t.clips.iter().all(|c| c.ramp.is_none())) {
            return;
        }
        let mut broken: BTreeSet<RampId> = BTreeSet::new();
        let mut used: BTreeSet<RampId> = BTreeSet::new();
        for r in &self.ramps {
            let per_track = self.ramp_pieces(r.id);
            if per_track.is_empty() {
                broken.insert(r.id);
                continue;
            }
            used.insert(r.id);
            let starts = |v: &Vec<&Clip>| v.iter().map(|c| c.start).collect::<Vec<_>>();
            let first = starts(&per_track[0].1);
            let ok = per_track.iter().all(|(_, v)| {
                starts(v) == first && v.windows(2).all(|w| Project::continues(w[0], w[1])) && v.len() >= 2
            });
            if !ok {
                broken.insert(r.id);
            }
        }
        self.ramps.retain(|r| !broken.contains(&r.id));
        for t in &mut self.tracks {
            for c in &mut t.clips {
                if c.ramp.is_some_and(|r| broken.contains(&r) || !used.contains(&r)) {
                    c.ramp = None;
                }
            }
        }
    }
}

fn overlaps(p: &Project) -> bool {
    p.tracks.iter().any(|t| t.clips.windows(2).any(|w| w[1].start < w[0].end()))
}

fn round_frames(t: Time, fps: Rational) -> Time {
    let half = Time::from_frame(1, fps).0 / 2;
    Time::from_frame(Time(t.0 + half).to_frame(fps), fps)
}

fn floor_frames(t: Time, fps: Rational) -> Time {
    Time::from_frame(t.to_frame(fps), fps)
}

#[cfg(test)]
mod tests;

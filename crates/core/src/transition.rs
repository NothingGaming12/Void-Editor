//! Transitions between adjacent clips on one track.
//!
//! A transition belongs to a *cut*: it is stored on the incoming clip
//! ([`Clip::transition_in`]) and exists only while the previous clip on the
//! same track ends exactly where that clip starts. It is centred on the cut:
//! for half its duration before the cut the incoming clip already plays, and
//! for half after it the outgoing clip still does. Clips never overlap in the
//! model and the timeline's length doesn't change; the overlap comes from
//! *handles*, the source media just outside each clip. Where a clip has no
//! handle (it runs to the start or end of its file) its edge frame is held
//! and its audio is silent.
//!
//! [`Project::resolved_lanes`] is the one place that turns a track with
//! transitions into what plays: two sub-lanes of ordinary, non-overlapping
//! clips (an A/B roll) with each clip extended by its handles. The preview's
//! video workers, export and the audio mixer all consume it, so they cannot
//! disagree about what plays when. On video tracks the two pictures are
//! blended by kind ([`TransitionKind`]); on audio tracks a transition is an
//! equal-power crossfade.

use crate::edit::Edge;
use crate::project::{Clip, ClipId, Project, Track, TrackId, TrackKind};
use crate::{Rational, Time};
use serde::{Deserialize, Serialize};

/// Transition ids come from the project's id counter (shared with clips and
/// lane blocks), so a selection set can hold them all.
pub type TransitionId = u64;

/// Default length of a new transition, seconds.
pub const DEFAULT_TRANSITION_SECONDS: f64 = 0.5;
/// Longest transition, seconds.
pub const MAX_TRANSITION_SECONDS: f64 = 10.0;

/// How the outgoing picture becomes the incoming one. Stored by name
/// ([`TransitionKind::id`]), which never changes once released.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum TransitionKind {
    /// Both pictures blended, `(1 − p)·A + p·B`.
    #[default]
    CrossDissolve,
    /// The outgoing picture fades to black, then the incoming one fades up.
    DipToBlack,
    /// The incoming picture is revealed by an edge moving to the left.
    WipeLeft,
    /// … moving to the right.
    WipeRight,
    /// … moving up.
    WipeUp,
    /// … moving down.
    WipeDown,
    /// A cross dissolve through a blur.
    BlurDissolve,
    /// As dip to black, through a colour of choice.
    DipToColor,
    /// A flash (white by default): fast up, slower down.
    Flash,
    /// The incoming picture pushes the outgoing one out to the left.
    PushLeft,
    PushRight,
    PushUp,
    PushDown,
    /// The incoming picture slides over the outgoing one, moving left.
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    /// Both pictures grow while one blends into the other.
    ZoomIn,
    /// Both shrink.
    ZoomOut,
    /// Half a turn, enlarged so no corner shows.
    Spin,
    /// Torn slices and blocks with split colours.
    Glitch,
    /// Red, green and blue pull apart and change over one after the other.
    RgbSplit,
    /// From a later version (its name): drawn as a plain cut.
    Unknown(&'static str),
}

/// Where a transition is listed in menus.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TransitionGroup {
    Dissolve,
    Wipe,
    Push,
    Slide,
    Zoom,
    Stylize,
}

impl TransitionGroup {
    pub const ALL: [TransitionGroup; 6] =
        [Self::Dissolve, Self::Wipe, Self::Push, Self::Slide, Self::Zoom, Self::Stylize];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dissolve => "Dissolve",
            Self::Wipe => "Wipe",
            Self::Push => "Push",
            Self::Slide => "Slide",
            Self::Zoom => "Zoom and spin",
            Self::Stylize => "Stylize",
        }
    }

    /// The transitions of this group, in menu order.
    pub fn kinds(self) -> impl Iterator<Item = TransitionKind> {
        TransitionKind::ALL.into_iter().filter(move |k| k.group() == Some(self))
    }
}

impl TransitionKind {
    pub const ALL: [TransitionKind; 22] = [
        Self::CrossDissolve,
        Self::DipToBlack,
        Self::WipeLeft,
        Self::WipeRight,
        Self::WipeUp,
        Self::WipeDown,
        Self::BlurDissolve,
        Self::DipToColor,
        Self::Flash,
        Self::PushLeft,
        Self::PushRight,
        Self::PushUp,
        Self::PushDown,
        Self::SlideLeft,
        Self::SlideRight,
        Self::SlideUp,
        Self::SlideDown,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::Spin,
        Self::Glitch,
        Self::RgbSplit,
    ];

    /// The name in project files.
    pub fn id(self) -> &'static str {
        match self {
            Self::CrossDissolve => "CrossDissolve",
            Self::DipToBlack => "DipToBlack",
            Self::WipeLeft => "WipeLeft",
            Self::WipeRight => "WipeRight",
            Self::WipeUp => "WipeUp",
            Self::WipeDown => "WipeDown",
            Self::BlurDissolve => "BlurDissolve",
            Self::DipToColor => "DipToColor",
            Self::Flash => "Flash",
            Self::PushLeft => "PushLeft",
            Self::PushRight => "PushRight",
            Self::PushUp => "PushUp",
            Self::PushDown => "PushDown",
            Self::SlideLeft => "SlideLeft",
            Self::SlideRight => "SlideRight",
            Self::SlideUp => "SlideUp",
            Self::SlideDown => "SlideDown",
            Self::ZoomIn => "ZoomIn",
            Self::ZoomOut => "ZoomOut",
            Self::Spin => "Spin",
            Self::Glitch => "Glitch",
            Self::RgbSplit => "RgbSplit",
            Self::Unknown(name) => name,
        }
    }

    /// The kind with this [`TransitionKind::id`], if this build has it.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CrossDissolve => "Cross dissolve",
            Self::DipToBlack => "Dip to black",
            Self::WipeLeft => "Wipe left",
            Self::WipeRight => "Wipe right",
            Self::WipeUp => "Wipe up",
            Self::WipeDown => "Wipe down",
            Self::BlurDissolve => "Blur dissolve",
            Self::DipToColor => "Dip to color",
            Self::Flash => "Flash",
            Self::PushLeft => "Push left",
            Self::PushRight => "Push right",
            Self::PushUp => "Push up",
            Self::PushDown => "Push down",
            Self::SlideLeft => "Slide left",
            Self::SlideRight => "Slide right",
            Self::SlideUp => "Slide up",
            Self::SlideDown => "Slide down",
            Self::ZoomIn => "Zoom in",
            Self::ZoomOut => "Zoom out",
            Self::Spin => "Spin",
            Self::Glitch => "Glitch",
            Self::RgbSplit => "RGB split",
            Self::Unknown(_) => "Unavailable transition",
        }
    }

    /// The menu it is in (`None` for one this build doesn't have).
    pub fn group(self) -> Option<TransitionGroup> {
        use TransitionGroup as G;
        Some(match self {
            Self::CrossDissolve | Self::BlurDissolve | Self::DipToBlack | Self::DipToColor => G::Dissolve,
            Self::WipeLeft | Self::WipeRight | Self::WipeUp | Self::WipeDown => G::Wipe,
            Self::PushLeft | Self::PushRight | Self::PushUp | Self::PushDown => G::Push,
            Self::SlideLeft | Self::SlideRight | Self::SlideUp | Self::SlideDown => G::Slide,
            Self::ZoomIn | Self::ZoomOut | Self::Spin => G::Zoom,
            Self::Flash | Self::Glitch | Self::RgbSplit => G::Stylize,
            Self::Unknown(_) => return None,
        })
    }

    /// Direction of travel in canvas space (y down) of a wipe's edge, a push
    /// or a slide.
    pub fn direction(self) -> Option<[f32; 2]> {
        match self {
            Self::WipeLeft | Self::PushLeft | Self::SlideLeft => Some([-1.0, 0.0]),
            Self::WipeRight | Self::PushRight | Self::SlideRight => Some([1.0, 0.0]),
            Self::WipeUp | Self::PushUp | Self::SlideUp => Some([0.0, -1.0]),
            Self::WipeDown | Self::PushDown | Self::SlideDown => Some([0.0, 1.0]),
            _ => None,
        }
    }

    pub fn is_wipe(self) -> bool {
        self.group() == Some(TransitionGroup::Wipe)
    }

    /// The colour it goes through unless [`TransitionLook::color`] says
    /// otherwise; `None` for a transition without one.
    pub fn default_color(self) -> Option<[u8; 3]> {
        match self {
            Self::DipToColor => Some([0; 3]),
            Self::Flash => Some([255; 3]),
            _ => None,
        }
    }

    /// The pace unless [`TransitionLook::ease`] says otherwise: things that
    /// move start and stop gently, blends run evenly.
    pub fn default_ease(self) -> Ease {
        match self.group() {
            Some(TransitionGroup::Push | TransitionGroup::Slide | TransitionGroup::Zoom) => Ease::InOut,
            _ => Ease::Linear,
        }
    }

    /// Whether choosing a pace makes sense (a glitch or a flash has its own).
    pub fn has_ease(self) -> bool {
        !matches!(self, Self::Glitch | Self::RgbSplit | Self::Flash | Self::Unknown(_))
    }
}

crate::open_enum::open_enum_serde!(TransitionKind);

/// The pace of a transition.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Ease {
    Linear,
    /// Starts gently.
    In,
    /// Ends gently.
    Out,
    /// Both.
    InOut,
}

impl Ease {
    pub const ALL: [Ease; 4] = [Self::Linear, Self::In, Self::Out, Self::InOut];

    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Even",
            Self::In => "Ease in",
            Self::Out => "Ease out",
            Self::InOut => "Ease in and out",
        }
    }

    /// Progress `p` (0…1) at this pace: 0 at 0, 1 at 1, never backwards.
    /// Cubic curves.
    pub fn apply(self, p: f32) -> f32 {
        let p = p.clamp(0.0, 1.0);
        let q = 1.0 - p;
        match self {
            Self::Linear => p,
            Self::In => p * p * p,
            Self::Out => 1.0 - q * q * q,
            Self::InOut if p < 0.5 => 4.0 * p * p * p,
            Self::InOut => 1.0 - 4.0 * q * q * q,
        }
    }
}

/// Options of a transition; `None` = what its kind does by default, so a
/// transition nobody touched stays as short in the file as it always was.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionLook {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<Ease>,
    /// The colour of a dip to colour or a flash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
    /// Width of a wipe's soft edge in percent of the way it travels;
    /// `None` = a thin fixed edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness: Option<u8>,
}

impl TransitionLook {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Values in range (hand-edited files).
    pub fn clamped(self) -> Self {
        Self { softness: self.softness.map(|s| s.min(100)), ..self }
    }
}

/// A transition from the previous clip on the track into the clip holding it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transition {
    pub id: TransitionId,
    #[serde(default)]
    pub kind: TransitionKind,
    /// Total length, centred on the cut: two halves of whole frames.
    pub duration: Time,
    #[serde(default, skip_serializing_if = "TransitionLook::is_default")]
    pub look: TransitionLook,
}

impl Transition {
    /// Length on each side of the cut.
    pub fn half(&self) -> Time {
        Time(self.duration.0 / 2)
    }

    pub fn ease(&self) -> Ease {
        self.look.ease.unwrap_or(self.kind.default_ease())
    }

    /// The colour it goes through (black for a kind that has none).
    pub fn color(&self) -> [u8; 3] {
        self.look.color.or(self.kind.default_color()).unwrap_or_default()
    }
}

/// A transition in progress at some time on a track.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ActiveTransition {
    pub transition: Transition,
    /// The clip being left and the clip being entered.
    pub outgoing: ClipId,
    pub incoming: ClipId,
    /// 0 at the transition's start, 1 at its end.
    pub progress: f32,
}

/// A transition as the timeline draws and edits it.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PlacedTransition {
    pub transition: Transition,
    pub track: TrackId,
    pub outgoing: ClipId,
    pub incoming: ClipId,
    /// Timeline time of the cut it is centred on.
    pub cut: Time,
}

impl PlacedTransition {
    pub fn start(&self) -> Time {
        self.cut - self.transition.half()
    }

    pub fn end(&self) -> Time {
        self.cut + self.transition.half()
    }
}

/// The options `t` keeps when it becomes a `kind`: all of them for the same
/// kind or another direction of it, else those of the new kind start fresh.
fn look_for(t: &Transition, kind: TransitionKind) -> TransitionLook {
    if t.kind == kind || (kind.group() == t.kind.group() && kind.direction().is_some()) {
        t.look
    } else {
        TransitionLook::default()
    }
}

/// `half` rounded down to whole frames.
fn whole_frames(half: Time, rate: Rational) -> Time {
    Time::from_frame(half.to_frame(rate), rate)
}

impl Track {
    /// Index of the clip that ends exactly where `clips[i]` starts and can
    /// transition into it (text clips have fades, not transitions).
    fn joined(&self, i: usize) -> Option<usize> {
        let c = self.clips.get(i)?;
        let p = self.clips.get(i.checked_sub(1)?)?;
        (p.end() == c.start && !c.is_synthetic() && !p.is_synthetic()).then_some(i - 1)
    }

    /// Does any clip on this track have a transition?
    pub fn has_transitions(&self) -> bool {
        self.clips.iter().any(|c| c.transition_in.is_some())
    }

    /// The transition in progress at `t`, if any.
    pub fn transition_at(&self, t: Time) -> Option<ActiveTransition> {
        self.clips.iter().enumerate().find_map(|(i, c)| {
            let tr = c.transition_in?;
            let prev = &self.clips[self.joined(i)?];
            let (start, end) = (c.start - tr.half(), c.start + tr.half());
            (t >= start && t < end && end > start).then(|| ActiveTransition {
                transition: tr,
                outgoing: prev.id,
                incoming: c.id,
                progress: ((t - start).0 as f64 / (end - start).0 as f64) as f32,
            })
        })
    }

    /// The track as it plays: two sub-lanes of non-overlapping clips, each
    /// clip extended over the transitions it takes part in (see the module
    /// docs). Clips joined by a transition alternate between the sub-lanes;
    /// all others are on the first. On audio tracks the transition replaces
    /// the clips' own fades on that edge with a fade as long as the
    /// transition (the mixer's fades are equal-power, so the pair is an
    /// equal-power crossfade).
    ///
    /// An extended clip's source range may reach outside its file
    /// (`source_time` below zero or past the end): video holds the edge
    /// frame there ([`Project::top_video_at`] clamps), audio is silent.
    pub fn resolved_lanes(&self) -> [Vec<Clip>; 2] {
        let mut lanes = [Vec::new(), Vec::new()];
        let mut lane = 0;
        for (i, c) in self.clips.iter().enumerate() {
            let before = c.transition_in.filter(|_| self.joined(i).is_some());
            let after = self.clips.get(i + 1).and_then(|n| n.transition_in).filter(|_| self.joined(i + 1).is_some());
            lane = if before.is_some() { 1 - lane } else { 0 };
            let mut r = c.clone();
            if let Some(tr) = before {
                let half = tr.half();
                r.start -= half;
                r.duration += half;
                // A reversed clip's head is the top of its range: it extends
                // upwards, which leaves `source_in` alone.
                if !c.reverse {
                    r.source_in -= c.speed.source_span(half);
                }
                if self.kind == TrackKind::Audio {
                    r.fade_in = tr.duration;
                }
            }
            if let Some(tr) = after {
                r.duration += tr.half();
                if c.reverse {
                    r.source_in -= c.speed.source_span(tr.half());
                }
                if self.kind == TrackKind::Audio {
                    r.fade_out = tr.duration;
                }
            }
            lanes[lane].push(r);
        }
        lanes
    }
}

impl Project {
    /// Every transition with its cut, in track order.
    pub fn transitions(&self) -> Vec<PlacedTransition> {
        let mut out = vec![];
        for t in &self.tracks {
            for (i, c) in t.clips.iter().enumerate() {
                if let (Some(tr), Some(p)) = (c.transition_in, t.joined(i)) {
                    out.push(PlacedTransition {
                        transition: tr,
                        track: t.id,
                        outgoing: t.clips[p].id,
                        incoming: c.id,
                        cut: c.start,
                    });
                }
            }
        }
        out
    }

    /// The transition with this id.
    pub fn transition(&self, id: TransitionId) -> Option<PlacedTransition> {
        self.transitions().into_iter().find(|t| t.transition.id == id)
    }

    /// `ids` plus the transitions on the same cut of linked clips (a video
    /// transition and the crossfades of its audio streams).
    pub fn with_linked_transitions(&self, ids: &[TransitionId]) -> Vec<TransitionId> {
        let all = self.transitions();
        let mut out: Vec<TransitionId> = vec![];
        for placed in all.iter().filter(|p| ids.contains(&p.transition.id)) {
            let group = self.with_links(&[placed.incoming]);
            for other in &all {
                if other.cut == placed.cut && group.contains(&other.incoming) && !out.contains(&other.transition.id) {
                    out.push(other.transition.id);
                }
            }
        }
        out
    }

    /// The clip that could transition into clip `id`: the one on its track
    /// ending exactly at its start. Not a cut between two pieces of a speed
    /// ramp (a transition there would break the ramp up).
    pub fn cut_before(&self, id: ClipId) -> Option<ClipId> {
        let (track, _) = self.clip(id)?;
        let i = track.clips.iter().position(|c| c.id == id)?;
        track.joined(i).filter(|&p| !Project::continues(&track.clips[p], &track.clips[i])).map(|p| track.clips[p].id)
    }

    /// Whether `edge` of footage clip `id` is a free edge that can take a
    /// fade from or to black: a video clip (not text, which has its own
    /// fades) with no clip on its track touching that edge.
    pub fn edge_is_free(&self, id: ClipId, edge: Edge) -> bool {
        let Some((track, clip)) = self.clip(id) else { return false };
        if track.kind != TrackKind::Video || clip.is_synthetic() {
            return false;
        }
        match edge {
            Edge::Start => !track.clips.iter().any(|c| c.id != id && c.end() == clip.start),
            Edge::End => !track.clips.iter().any(|c| c.id != id && c.start == clip.end()),
        }
    }

    /// Longest fade `edge` of clip `id` can have: the clip's length less the
    /// fade on its other edge.
    pub fn edge_fade_limit(&self, id: ClipId, edge: Edge) -> Time {
        self.clip(id).map_or(Time::ZERO, |(_, c)| {
            c.duration
                - match edge {
                    Edge::Start => c.fade_out,
                    Edge::End => c.fade_in,
                }
        })
    }

    /// Set the fade from black (`Edge::Start`) or to black (`Edge::End`) of
    /// footage clip `id` to `len` (whole frames, clamped to
    /// [`Project::edge_fade_limit`]; zero removes it). The picture's opacity
    /// ramps linearly (the same path as text fades, in preview and export).
    /// With `links` the linked audio clips get a fade of the same length, so
    /// the sound fades with the picture. Refused (false) on an edge that
    /// isn't free ([`Project::edge_is_free`]) unless `len` is zero.
    pub fn set_edge_fade(&mut self, id: ClipId, edge: Edge, len: Time, links: bool) -> bool {
        let fps = self.frame_rate;
        let len = Time::from_frame(len.max(Time::ZERO).to_frame(fps), fps);
        if len > Time::ZERO && !self.edge_is_free(id, edge) {
            return false;
        }
        let len = len.min(self.edge_fade_limit(id, edge));
        let ids = if links { self.with_links(&[id]) } else { vec![id] };
        let mut changed = false;
        for c in ids {
            changed |= self.set_fade(c, edge, len);
        }
        changed
    }

    /// Longest transition the cut into clip `id` has room for: each half
    /// must fit in its clip next to that clip's other transition.
    pub fn transition_limit(&self, id: ClipId) -> Time {
        let Some((track, _)) = self.clip(id) else { return Time::ZERO };
        let Some(i) = track.clips.iter().position(|c| c.id == id) else { return Time::ZERO };
        let Some(p) = track.joined(i) else { return Time::ZERO };
        let (prev, clip) = (&track.clips[p], &track.clips[i]);
        let before = prev.transition_in.filter(|_| track.joined(p).is_some()).map_or(Time::ZERO, |t| t.half());
        let after = track
            .clips
            .get(i + 1)
            .and_then(|n| n.transition_in)
            .filter(|_| track.joined(i + 1).is_some())
            .map_or(Time::ZERO, |t| t.half());
        let half = (prev.duration - before).min(clip.duration - after);
        let max = Time::from_seconds(MAX_TRANSITION_SECONDS / 2.0);
        Time(whole_frames(half.min(max), self.frame_rate).0.max(0) * 2)
    }

    /// `duration` as a valid length for the cut into clip `id`: two halves
    /// of whole frames, at least a frame each, within
    /// [`Self::transition_limit`]. `None` if the cut has no room at all.
    fn fitted_duration(&self, id: ClipId, duration: Time) -> Option<Time> {
        let limit = self.transition_limit(id);
        let frame = Time::from_frame(1, self.frame_rate);
        if limit < Time(frame.0 * 2) {
            return None;
        }
        let half = whole_frames(Time(duration.0 / 2), self.frame_rate).max(frame);
        Some(Time(half.0 * 2).min(limit))
    }

    /// Add a transition (or replace the one there) on the cut into clip
    /// `incoming`. With `links`, the linked clips that share the cut get one
    /// too (the audio crossfade of a video transition), all of one length.
    /// Returns the ids of the transitions set; empty if there is no cut
    /// before the clip or no room.
    pub fn add_transition(
        &mut self,
        incoming: ClipId,
        kind: TransitionKind,
        duration: Time,
        links: bool,
    ) -> Vec<TransitionId> {
        if self.cut_before(incoming).is_none() {
            return vec![];
        }
        let Some(start) = self.clip(incoming).map(|(_, c)| c.start) else { return vec![] };
        let mut targets = vec![incoming];
        if links {
            targets.extend(self.with_links(&[incoming]).into_iter().filter(|&g| {
                g != incoming && self.cut_before(g).is_some() && self.clip(g).is_some_and(|(_, c)| c.start == start)
            }));
        }
        // One length for the whole group: the shortest any member has room for.
        targets.retain(|&g| self.fitted_duration(g, duration).is_some());
        let Some(duration) = targets.iter().filter_map(|&g| self.fitted_duration(g, duration)).min() else {
            return vec![];
        };
        let mut out = vec![];
        for g in targets {
            let (id, look) = match self.clip(g).and_then(|(_, c)| c.transition_in) {
                Some(t) => (t.id, look_for(&t, kind)),
                None => (self.next_id(), TransitionLook::default()),
            };
            self.clip_mut(g).unwrap().transition_in = Some(Transition { id, kind, duration, look });
            out.push(id);
        }
        out
    }

    /// Change the kind and length of transitions `ids` (clamped to what
    /// each cut has room for; ids are kept). Returns true if anything changed.
    pub fn set_transition(&mut self, ids: &[TransitionId], kind: TransitionKind, duration: Time) -> bool {
        let placed: Vec<PlacedTransition> =
            self.transitions().into_iter().filter(|p| ids.contains(&p.transition.id)).collect();
        // Fit against the cuts without these transitions' own current length
        // being in the way: the limit only depends on the *other* transitions.
        let Some(duration) = placed.iter().filter_map(|p| self.fitted_duration(p.incoming, duration)).min() else {
            return false;
        };
        let mut changed = false;
        for p in placed {
            let new = Transition { id: p.transition.id, kind, duration, look: look_for(&p.transition, kind) };
            if p.transition != new {
                self.clip_mut(p.incoming).unwrap().transition_in = Some(new);
                changed = true;
            }
        }
        changed
    }

    /// Set the options of transitions `ids`. Returns true if anything changed.
    pub fn set_transition_look(&mut self, ids: &[TransitionId], look: TransitionLook) -> bool {
        let look = look.clamped();
        let mut changed = false;
        for p in self.transitions().into_iter().filter(|p| ids.contains(&p.transition.id) && p.transition.look != look)
        {
            if let Some(t) = self.clip_mut(p.incoming).and_then(|c| c.transition_in.as_mut()) {
                t.look = look;
                changed = true;
            }
        }
        changed
    }

    /// Remove transitions (does not expand links; see
    /// [`Self::with_linked_transitions`]). Returns true if any was removed.
    pub fn remove_transitions(&mut self, ids: &[TransitionId]) -> bool {
        let mut changed = false;
        for t in &mut self.tracks {
            for c in &mut t.clips {
                if c.transition_in.is_some_and(|t| ids.contains(&t.id)) {
                    c.transition_in = None;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Make transitions consistent after an edit: one whose cut is gone (a
    /// gap opened, a side was removed) is dropped, one that no longer fits
    /// its clips is shortened, and one with less than a frame per side left
    /// is dropped. Called by every edit operation and by [`Self::repair`].
    pub fn fit_transitions(&mut self) {
        let rate = self.frame_rate;
        let frame = Time::from_frame(1, rate);
        let max = Time::from_seconds(MAX_TRANSITION_SECONDS / 2.0);
        for t in &mut self.tracks {
            // Half used at the end of the previous clip's own start (its
            // incoming transition), so two transitions never overlap in a clip.
            let mut prev_in = Time::ZERO;
            for i in 0..t.clips.len() {
                let Some(tr) = t.clips[i].transition_in else {
                    prev_in = Time::ZERO;
                    continue;
                };
                let fitted = t.joined(i).and_then(|p| {
                    let room = (t.clips[p].duration - prev_in).min(t.clips[i].duration).min(max);
                    let half = whole_frames(tr.half().min(room), rate);
                    (half >= frame).then_some(half)
                });
                t.clips[i].transition_in = fitted.map(|half| Transition { duration: Time(half.0 * 2), ..tr });
                prev_in = fitted.unwrap_or(Time::ZERO);
            }
        }
        self.fit_ramps();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eases_run_from_0_to_1_and_never_back() {
        for e in Ease::ALL {
            assert_eq!((e.apply(0.0), e.apply(1.0), e.apply(-1.0), e.apply(2.0)), (0.0, 1.0, 0.0, 1.0), "{e:?}");
            let steps: Vec<f32> = (0..=100).map(|i| e.apply(i as f32 / 100.0)).collect();
            assert!(steps.windows(2).all(|w| w[1] >= w[0]), "{e:?}");
        }
        assert!(Ease::In.apply(0.5) < 0.2 && Ease::Out.apply(0.5) > 0.8);
        assert!((Ease::InOut.apply(0.5) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn every_kind_has_its_own_name_and_one_menu() {
        for (i, k) in TransitionKind::ALL.into_iter().enumerate() {
            assert_eq!(TransitionKind::from_id(k.id()), Some(k));
            assert_eq!(k.id(), format!("{k:?}"), "the name old files use");
            assert!(TransitionKind::ALL[..i].iter().all(|o| o.id() != k.id() && o.label() != k.label()));
        }
        let listed: usize = TransitionGroup::ALL.into_iter().map(|g| g.kinds().count()).sum();
        assert_eq!(listed, TransitionKind::ALL.len());
    }

    #[test]
    fn a_kind_from_a_later_version_is_kept() {
        let t = Transition { id: 5, kind: TransitionKind::WipeUp, duration: secs(1.0), look: Default::default() };
        let text = ron::to_string(&t).unwrap();
        assert!(text.contains("kind:WipeUp") && !text.contains("look"), "{text}");
        assert_eq!(ron::from_str::<Transition>(&text).unwrap(), t);
        let later: Transition = ron::from_str(&text.replace("WipeUp", "Teleport")).unwrap();
        assert_eq!(later.kind, TransitionKind::Unknown("Teleport"));
        assert_eq!(later.kind.label(), "Unavailable transition");
        assert_eq!(ron::to_string(&later).unwrap(), text.replace("WipeUp", "Teleport"));
    }

    #[test]
    fn options_stay_with_their_kind() {
        let (mut p, v, _) = cut_project();
        let ids = p.add_transition(v[1], TransitionKind::WipeLeft, secs(1.0), false);
        let look = TransitionLook { softness: Some(200), ease: Some(Ease::Out), color: None };
        assert!(p.set_transition_look(&ids, look));
        let of = |p: &Project| p.clip(v[1]).unwrap().1.transition_in.unwrap();
        assert_eq!(of(&p).look.softness, Some(100), "clamped");
        p.set_transition(&ids, TransitionKind::WipeUp, secs(1.0));
        assert_eq!(of(&p).ease(), Ease::Out, "another direction keeps them");
        p.set_transition(&ids, TransitionKind::Flash, secs(1.0));
        assert!(of(&p).look.is_default());
        assert_eq!(of(&p).color(), [255; 3]);
        assert!(!p.set_transition_look(&ids, TransitionLook::default()), "unchanged");
    }

    use crate::project::{Source, SourceAudio, SourceVideo, Speed};
    use crate::{Edge, StreamRef};

    fn secs(s: f64) -> Time {
        Time::from_seconds(s)
    }

    /// One 60 s source with audio, cut at 10 s and 20 s: three linked pairs.
    fn cut_project() -> (Project, Vec<ClipId>, Vec<ClipId>) {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let s = p.add_source(Source {
            id: 0,
            path: "/a.mp4".into(),
            name: "a".into(),
            duration: secs(60.0),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: Rational::new(60, 1),
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: vec![SourceAudio { stream: 1, channels: 2, sample_rate: 48000, title: None }],
            fingerprint: None,
        });
        p.append_source(s);
        p.split_all_at(secs(10.0));
        p.split_all_at(secs(20.0));
        let ids = |p: &Project, kind| p.tracks_of(kind).next().unwrap().clips.iter().map(|c| c.id).collect::<Vec<_>>();
        let (v, a) = (ids(&p, TrackKind::Video), ids(&p, TrackKind::Audio));
        (p, v, a)
    }

    #[test]
    fn add_sets_linked_crossfade_and_quantises() {
        let (mut p, v, a) = cut_project();
        // No cut before the first clip.
        assert!(p.add_transition(v[0], TransitionKind::CrossDissolve, secs(0.5), true).is_empty());
        let ids = p.add_transition(v[1], TransitionKind::WipeLeft, secs(0.51), true);
        assert_eq!(ids.len(), 2, "video and its linked audio");
        let tv = p.clip(v[1]).unwrap().1.transition_in.unwrap();
        let ta = p.clip(a[1]).unwrap().1.transition_in.unwrap();
        assert_eq!(tv.duration, secs(0.5), "halves are whole frames");
        assert_eq!((tv.kind, ta.duration), (TransitionKind::WipeLeft, tv.duration));
        assert_ne!(tv.id, ta.id);
        assert!(p.clip(tv.id).is_none(), "ids are not clip ids");
        assert_eq!(p.with_linked_transitions(&[tv.id]).len(), 2);
        // Video only.
        let only = p.add_transition(v[2], TransitionKind::DipToBlack, secs(1.0), false);
        assert_eq!(only.len(), 1);
        assert!(p.clip(a[2]).unwrap().1.transition_in.is_none());
        // Adding again replaces, keeping the id.
        let again = p.add_transition(v[2], TransitionKind::WipeUp, secs(2.0), false);
        assert_eq!(again, only);
        assert_eq!(p.transition(only[0]).unwrap().transition.duration, secs(2.0));
        assert_eq!(p.transition(only[0]).unwrap().cut, secs(20.0));
    }

    #[test]
    fn edge_fades_need_a_free_video_edge_and_link_to_the_audio() {
        let (mut p, v, a) = cut_project();
        // Only the timeline's outer edges are free; audio and cuts are not.
        assert!(p.edge_is_free(v[0], Edge::Start) && p.edge_is_free(v[2], Edge::End));
        assert!(!p.edge_is_free(v[0], Edge::End) && !p.edge_is_free(v[1], Edge::Start));
        assert!(!p.edge_is_free(a[0], Edge::Start), "audio has its own fades");
        assert!(!p.set_edge_fade(v[1], Edge::Start, secs(1.0), true), "refused on a cut");
        // Whole frames, on the picture and the linked audio.
        assert!(p.set_edge_fade(v[0], Edge::Start, secs(1.004), true));
        assert_eq!(p.clip(v[0]).unwrap().1.fade_in, secs(1.0));
        assert_eq!(p.clip(a[0]).unwrap().1.fade_in, secs(1.0));
        assert!(!p.set_edge_fade(v[0], Edge::Start, secs(1.0), true), "no change");
        // Picture opacity ramps from black.
        let c = p.clip(v[0]).unwrap().1;
        assert_eq!(c.fade_opacity(secs(0.0)), 0.0);
        assert!((c.fade_opacity(secs(0.5)) - 0.5).abs() < 1e-3);
        assert_eq!(c.fade_opacity(secs(5.0)), 1.0);
        // The two fades of a clip share its length; picture alone with `links` off.
        assert!(!p.set_edge_fade(v[0], Edge::End, secs(100.0), false), "the end is a cut");
        assert!(p.set_edge_fade(v[2], Edge::End, secs(100.0), false));
        assert_eq!(p.clip(v[2]).unwrap().1.fade_out, secs(40.0), "clamped to the clip");
        assert_eq!(p.clip(a[2]).unwrap().1.fade_out, Time::ZERO);
        assert_eq!(p.edge_fade_limit(v[2], Edge::Start), Time::ZERO);
        // Zero removes (also on an edge that stopped being free).
        assert!(p.set_edge_fade(v[2], Edge::End, Time::ZERO, false));
        assert_eq!(p.clip(v[2]).unwrap().1.fade_out, Time::ZERO);
        // Text clips keep their own fades.
        let t = p.add_text(crate::TextClip::default(), secs(1.0), secs(2.0), 1);
        assert!(!p.edge_is_free(t, Edge::Start));
    }

    #[test]
    fn durations_are_limited_by_the_clips_and_each_other() {
        let (mut p, v, _) = cut_project();
        // The middle clip is 10 s: the first transition may take all of it …
        let a = p.add_transition(v[1], TransitionKind::CrossDissolve, secs(100.0), false);
        assert_eq!(p.transition(a[0]).unwrap().transition.duration, secs(MAX_TRANSITION_SECONDS));
        p.set_transition(&a, TransitionKind::CrossDissolve, secs(8.0));
        assert_eq!(p.transition(a[0]).unwrap().transition.half(), secs(4.0));
        // … and the second only gets what is left of the middle clip.
        let b = p.add_transition(v[2], TransitionKind::CrossDissolve, secs(100.0), false);
        assert_eq!(p.transition(b[0]).unwrap().transition.half(), secs(5.0));
        assert_eq!(p.transition_limit(v[1]), secs(10.0));
        // At least a frame per side.
        p.set_transition(&b, TransitionKind::CrossDissolve, Time::ZERO);
        assert_eq!(p.transition(b[0]).unwrap().transition.duration, Time::from_frame(2, p.frame_rate));
    }

    #[test]
    fn resolved_lanes_alternate_and_extend_with_handles() {
        let (mut p, v, a) = cut_project();
        p.add_transition(v[1], TransitionKind::CrossDissolve, secs(1.0), true);
        p.add_transition(v[2], TransitionKind::CrossDissolve, secs(2.0), true);
        let track = p.tracks_of(TrackKind::Video).next().unwrap();
        let [l0, l1] = track.resolved_lanes();
        assert_eq!(l0.iter().map(|c| c.id).collect::<Vec<_>>(), vec![v[0], v[2]]);
        assert_eq!(l1.iter().map(|c| c.id).collect::<Vec<_>>(), vec![v[1]]);
        // Outgoing plays half past its end; incoming starts half early, from
        // the source half earlier.
        assert_eq!((l0[0].start, l0[0].end()), (Time::ZERO, secs(10.5)));
        assert_eq!((l1[0].start, l1[0].end(), l1[0].source_in), (secs(9.5), secs(21.0), secs(9.5)));
        assert_eq!((l0[1].start, l0[1].source_in), (secs(19.0), secs(19.0)));
        assert_eq!(l1[0].source_time(secs(10.0)), secs(10.0), "the cut still shows the same source frame");
        for lane in [&l0, &l1] {
            assert!(lane.windows(2).all(|w| w[0].end() <= w[1].start), "no overlap within a sub-lane");
        }
        // Audio: fades as long as the transition replace the clip's own.
        let audio = p.tracks_of(TrackKind::Audio).next().unwrap();
        let [a0, a1] = audio.resolved_lanes();
        assert_eq!((a0[0].fade_out, a1[0].fade_in, a1[0].fade_out), (secs(1.0), secs(1.0), secs(2.0)));
        assert_eq!(a1[0].id, a[1]);
        // Progress.
        let at = |t: f64| track.transition_at(secs(t)).map(|x| (x.outgoing, x.incoming, x.progress));
        assert_eq!(at(9.4), None);
        assert_eq!(at(9.5), Some((v[0], v[1], 0.0)));
        assert_eq!(at(10.0), Some((v[0], v[1], 0.5)));
        assert_eq!(at(10.5), None);
        assert_eq!(at(20.5), Some((v[1], v[2], 0.75)));
        // A track without transitions resolves to itself.
        let (plain, ..) = cut_project();
        let t = plain.tracks_of(TrackKind::Video).next().unwrap();
        assert_eq!(t.resolved_lanes(), [(*t.clips).clone(), vec![]]);
    }

    #[test]
    fn reversed_clips_extend_up_at_the_head_and_down_at_the_tail() {
        let (mut p, v, _) = cut_project();
        assert!(p.set_reverse(&[v[1]], true));
        let orig = p.clip(v[1]).unwrap().1.clone();
        p.add_transition(v[1], TransitionKind::CrossDissolve, secs(1.0), true); // into it
        p.add_transition(v[2], TransitionKind::CrossDissolve, secs(2.0), true); // out of it
        let [_, l1] = p.tracks_of(TrackKind::Video).next().unwrap().resolved_lanes();
        let c = &l1[0];
        assert_eq!((c.start, c.end()), (orig.start - secs(0.5), orig.end() + secs(1.0)));
        // The head plays the part of the range *above* the clip's, the tail the part below it.
        assert_eq!(c.source_end(), orig.source_end() + secs(0.5));
        assert_eq!(c.source_in, orig.source_in - secs(1.0));
        assert!(c.reverse);
        assert_eq!(c.source_time(orig.start), orig.source_time(orig.start), "the cut shows the same frame");
        assert_eq!(c.source_time(orig.end()), orig.source_time(orig.end()), "and so does the end");
    }

    #[test]
    fn handles_follow_speed_and_may_leave_the_file() {
        let (mut p, v, _) = cut_project();
        assert!(p.set_speed(&[v[1]], Speed::from_f64(2.0)));
        p.add_transition(v[1], TransitionKind::CrossDissolve, secs(1.0), true);
        let track = p.tracks_of(TrackKind::Video).next().unwrap();
        let [_, l1] = track.resolved_lanes();
        assert_eq!(l1[0].source_in, secs(9.0), "half a second at 2× is a second of source");
        // A clip at the very start of its file has no handle: its source
        // time goes negative, and video holds the first frame there.
        let (mut q, v, _) = cut_project();
        q.ripple_delete(&[v[1], v[2]]);
        let s = q.sources[0].id;
        let again = q.place_source_at(s, secs(10.0), 0);
        q.add_transition(again[0], TransitionKind::CrossDissolve, secs(1.0), true);
        let [_, l1] = q.tracks_of(TrackKind::Video).next().unwrap().resolved_lanes();
        assert_eq!(l1[0].source_in, secs(-0.5));
        let mut lane = q.clone();
        let vt = lane.tracks_of(TrackKind::Video).next().unwrap().id;
        lane.track_mut(vt).unwrap().clips = l1.into();
        assert_eq!(lane.top_video_at(secs(9.7)).unwrap().source_time, Time::ZERO);
    }

    #[test]
    fn edits_keep_drop_or_shorten_transitions() {
        let has = |p: &Project, id: ClipId| p.clip(id).unwrap().1.transition_in.map(|t| t.duration);
        let (mut p, v, a) = cut_project();
        p.add_transition(v[1], TransitionKind::CrossDissolve, secs(1.0), true);
        p.add_transition(v[2], TransitionKind::CrossDissolve, secs(1.0), true);

        // Split: the left half keeps the incoming transition, the new cut has none.
        let mut q = p.clone();
        let right = q.split(&[v[1]], secs(15.0));
        assert_eq!(has(&q, v[1]), Some(secs(1.0)));
        assert!(right.iter().all(|&r| has(&q, r).is_none()));
        assert_eq!(has(&q, v[2]), Some(secs(1.0)));

        // Ripple trim keeps the cut; a normal trim opens a gap and drops it.
        let mut q = p.clone();
        q.trim(v[0], Edge::End, secs(8.0), true);
        assert_eq!((has(&q, v[1]), has(&q, a[1])), (Some(secs(1.0)), Some(secs(1.0))));
        q.trim(v[0], Edge::End, secs(6.0), false);
        assert_eq!((has(&q, v[1]), has(&q, a[1])), (None, None));
        assert_eq!(has(&q, v[2]), Some(secs(1.0)));

        // Trimming a clip short shortens its transitions.
        let mut q = p.clone();
        q.trim(v[1], Edge::End, secs(10.5), true);
        assert_eq!(has(&q, v[1]), Some(secs(1.0)));
        assert_eq!(has(&q, v[2]), None, "no room left next to the first");
        let mut q = p.clone();
        q.trim(v[1], Edge::End, secs(10.75), true);
        assert_eq!(has(&q, v[2]), Some(secs(0.5)));

        // Deleting either side removes it, also when rippled shut.
        let mut q = p.clone();
        q.ripple_delete(&[v[1]]);
        assert_eq!((has(&q, v[2]), has(&q, a[2])), (None, None));
        let mut q = p.clone();
        q.delete(&[v[0]]);
        assert_eq!(has(&q, v[1]), None);
        assert_eq!(has(&q, a[1]), Some(secs(1.0)), "delete doesn't expand links");

        // Moving one side away drops it; moving both keeps it.
        let mut q = p.clone();
        assert!(q.move_clips(&q.with_links(&[v[2]]), secs(5.0), 0, 0));
        assert_eq!(has(&q, v[2]), None);
        assert_eq!(has(&q, v[1]), Some(secs(1.0)));
        let mut q = p.clone();
        assert!(q.move_clips(&q.with_links(&[v[0], v[1], v[2]]), secs(5.0), 1, 1));
        assert_eq!((has(&q, v[1]), has(&q, v[2])), (Some(secs(1.0)), Some(secs(1.0))));

        // Speed: the cut survives (ripple), the transition is re-fitted.
        let mut q = p.clone();
        assert!(q.set_speed(&[v[1]], Speed::from_f64(10.0)));
        assert_eq!(q.clip(v[1]).unwrap().1.duration, secs(1.0));
        assert_eq!((has(&q, v[1]), has(&q, v[2])), (Some(secs(1.0)), Some(secs(1.0))));

        // Removal.
        let id = p.clip(v[1]).unwrap().1.transition_in.unwrap().id;
        let group = p.with_linked_transitions(&[id]);
        assert!(p.remove_transitions(&group));
        assert_eq!((has(&p, v[1]), has(&p, a[1])), (None, None));
    }

    #[test]
    fn text_clips_take_no_transitions() {
        let (mut p, ..) = cut_project();
        let a = p.add_text(crate::TextClip::new("a"), secs(0.0), secs(2.0), 1);
        let b = p.add_text(crate::TextClip::new("b"), secs(2.0), secs(2.0), 1);
        assert_eq!(p.clip(a).unwrap().0.id, p.clip(b).unwrap().0.id);
        assert_eq!(p.clip(b).unwrap().1.stream, StreamRef::Text);
        assert!(p.add_transition(b, TransitionKind::CrossDissolve, secs(0.5), true).is_empty());
    }
}

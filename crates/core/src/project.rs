//! Project and timeline model.
//!
//! Tracks hold non-overlapping clips sorted by start time. Video tracks stack
//! upwards (V2 draws over V1). Source files with several audio streams are
//! placed as one video clip plus one *linked* audio clip per stream, each on
//! its own audio track.

use crate::effects::{BlurBlock, BlurFill, ChromaKey, Glow, Vignette};
use crate::file::Fingerprint;
use crate::markers::Marker;
use crate::repair::finite_or;
use crate::shared::Shared;
use crate::text::TextClip;
use crate::transition::Transition;
use crate::zoom::ZoomBlock;
use crate::{Rational, Time};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub type SourceId = u32;
pub type TrackId = u32;
pub type ClipId = u64;
pub type LinkId = u64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceVideo {
    pub width: u32,
    pub height: u32,
    pub frame_rate: Rational,
    /// FFmpeg codec name ("h264", "hevc", "av1", ...).
    pub codec: String,
    /// Average video bitrate in bit/s (0 if unknown).
    pub bit_rate: u64,
    /// Ordinary video, a still image, or an animated image (GIF/WebP).
    #[serde(default)]
    pub kind: VideoKind,
}

/// What kind of picture a source's video stream is.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoKind {
    #[default]
    Video,
    /// A single image (PNG, JPEG, WebP, single-frame GIF): shown for the whole
    /// clip, which can be any length.
    Still,
    /// An animated GIF or WebP: plays like video.
    Animated,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceAudio {
    /// Stream index inside the file.
    pub stream: usize,
    pub channels: u32,
    pub sample_rate: u32,
    pub title: Option<String>,
}

/// An imported media file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub id: SourceId,
    pub path: PathBuf,
    pub name: String,
    pub duration: Time,
    pub video: Option<SourceVideo>,
    pub audio: Vec<SourceAudio>,
    /// Identity of the file's content when it was imported or relinked, used
    /// to detect moved or replaced media on load (`None`: not computed).
    #[serde(default)]
    pub fingerprint: Option<Fingerprint>,
}

impl Source {
    /// `source_time` kept inside the file's picture: before the start it is
    /// the first frame, past the end the last one. A clip extended over a
    /// transition reaches outside its file when it has no handle there, and
    /// holds its edge frame.
    pub fn held(&self, source_time: Time) -> Time {
        let frame = self.video.as_ref().map_or(Time::ZERO, |v| Time::from_frame(1, v.frame_rate));
        source_time.min(self.duration - frame).max(Time::ZERO)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    Video,
    Audio,
}

/// Which stream of the source a clip plays.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StreamRef {
    Video,
    /// Audio stream index inside the file.
    Audio(usize),
    /// A text clip: no file, the picture comes from [`Clip::text`].
    Text,
    /// A shape or callout: no file, the picture comes from [`Clip::shape`].
    Shape,
}

/// The `source` of clips without a file (text, shapes). Real sources never get this id.
pub const NO_SOURCE: SourceId = 0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: ClipId,
    pub source: SourceId,
    pub stream: StreamRef,
    /// Position on the timeline.
    pub start: Time,
    /// Offset into the source where the clip begins.
    pub source_in: Time,
    pub duration: Time,
    /// Clips sharing a link id move/trim together (video + its audio streams).
    pub link: Option<LinkId>,
    /// Clip volume in dB (0 = unchanged).
    pub gain_db: f32,
    /// Fade-in and fade-out lengths (`fade_in + fade_out <= duration`).
    pub fade_in: Time,
    pub fade_out: Time,
    /// Placement of a video/image clip in the frame (identity = fitted, centred).
    #[serde(default, skip_serializing_if = "Transform::is_identity")]
    pub transform: Transform,
    /// Playback speed: source time advances `speed` × as fast as the
    /// timeline. `duration` is the length *on the timeline*, so the clip
    /// covers `duration × speed` of the source.
    #[serde(default, skip_serializing_if = "Speed::is_normal")]
    pub speed: Speed,
    /// With a speed change, keep the audio's pitch (time-stretch) instead of
    /// resampling it (higher/lower pitch, like a tape).
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub keep_pitch: bool,
    /// Plays the clip's source range backwards: the first frame shown is the
    /// last frame of the range. `source_in` is still the *lowest* source time
    /// of the range, so trims and splits move it the other way round (see
    /// [`Clip::source_time`]).
    #[serde(default, skip_serializing_if = "is_false")]
    pub reverse: bool,
    /// What a text clip says and how it looks (`stream == Text`). Its fades
    /// (`fade_in`, `fade_out`) fade the text's opacity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<TextClip>,
    /// What a shape clip draws (`stream == Shape`); see [`crate::shape`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<crate::shape::ShapeClip>,
    /// Makes pixels near a colour transparent (green screen); video clips only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chroma_key: Option<ChromaKey>,
    /// Edges cut off the picture (video and image clips): the rest stays where
    /// it was, the cut parts become transparent.
    #[serde(default, skip_serializing_if = "Crop::is_none")]
    pub crop: Crop,
    /// Transition from the previous clip on the track into this one. It
    /// exists only while that clip ends exactly where this one starts (see
    /// [`crate::transition`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_in: Option<Transition>,
    /// Darkens the picture towards its edges; video clips only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vignette: Option<Vignette>,
    /// Soft bloom around the bright parts of the picture; video clips only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glow: Option<Glow>,
    /// Fitted into the frame over a blurred copy of itself; video clips only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur_fill: Option<BlurFill>,
    /// The speed ramp this clip is a piece of ([`crate::ramp`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<crate::ramp::RampId>,
    /// Colour correction and LUT (video and image clips); `None` = neutral.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<crate::grade::ColorGrade>,
    /// The effect stack ([`crate::fx`]), first drawn first; video and image
    /// clips only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<crate::fx::ClipEffect>,
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// A clip's playback speed as an exact ratio (source seconds per timeline
/// second), so timeline ↔ source mapping stays integer flicks with no drift.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Speed(pub Rational);

impl Speed {
    pub const NORMAL: Speed = Speed(Rational::new(1, 1));
    pub const MIN: f64 = 0.1;
    pub const MAX: f64 = 10.0;
    /// Steps for the faster/slower keys (Ctrl+] / Ctrl+[).
    pub const STEPS: &[f64] = &[0.1, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 10.0];

    /// Nearest ratio with denominator ≤ 1000 (0.1 % steps), clamped to
    /// [`MIN`](Self::MIN)…[`MAX`](Self::MAX).
    pub fn from_f64(x: f64) -> Speed {
        let x = if x.is_finite() { x.clamp(Self::MIN, Self::MAX) } else { 1.0 };
        let num = (x * 1000.0).round() as i64;
        let g = gcd(num, 1000);
        Speed(Rational::new(num / g, 1000 / g)).checked()
    }

    pub fn as_f64(self) -> f64 {
        self.0.as_f64()
    }

    pub fn is_normal(&self) -> bool {
        self.0.num == self.0.den
    }

    /// Valid and within range (a hand-edited file could hold anything).
    pub fn checked(self) -> Speed {
        let Rational { num, den } = self.0;
        if num <= 0 || den <= 0 || num > 1_000_000 || den > 1_000_000 {
            return Speed::NORMAL;
        }
        let x = self.as_f64();
        if (Self::MIN - 1e-9..=Self::MAX + 1e-9).contains(&x) {
            let g = gcd(num, den);
            Speed(Rational::new(num / g, den / g))
        } else {
            Speed::from_f64(x)
        }
    }

    /// Source time covered by `timeline` time at this speed (floor).
    pub fn source_span(self, timeline: Time) -> Time {
        Time(crate::time::mul_div(timeline.0, self.0.num as i128, self.0.den as i128))
    }

    /// Timeline time needed to play `source` time at this speed (floor).
    pub fn timeline_span(self, source: Time) -> Time {
        Time(crate::time::mul_div(source.0, self.0.den as i128, self.0.num as i128))
    }

    /// The next step up (`faster`) or down from [`STEPS`](Self::STEPS).
    pub fn step(self, faster: bool) -> Speed {
        let x = self.as_f64();
        let next = if faster {
            Self::STEPS.iter().copied().find(|&s| s > x + 1e-6).unwrap_or(Self::MAX)
        } else {
            Self::STEPS.iter().rev().copied().find(|&s| s < x - 1e-6).unwrap_or(Self::MIN)
        };
        Speed::from_f64(next)
    }

    /// "200%", "33.3%".
    pub fn label(self) -> String {
        let pct = self.as_f64() * 100.0;
        if (pct - pct.round()).abs() < 0.05 { format!("{:.0}%", pct) } else { format!("{:.1}%", pct) }
    }
}

impl Default for Speed {
    fn default() -> Self {
        Self::NORMAL
    }
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a.abs().max(1) } else { gcd(b, a % b) }
}

/// Where a video or image clip sits in the project frame, on top of the
/// default placement (fitted whole and centred, see `void_render::fit_rect`).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transform {
    /// Centre offset, as a fraction of the frame width / height (+x right, +y down).
    pub x: f32,
    pub y: f32,
    /// Size relative to the fitted size (1 = fits the frame).
    pub scale: f32,
    /// 0 = invisible, 1 = opaque.
    pub opacity: f32,
}

impl Transform {
    pub const IDENTITY: Transform = Transform { x: 0.0, y: 0.0, scale: 1.0, opacity: 1.0 };
    pub const MIN_SCALE: f32 = 0.02;
    pub const MAX_SCALE: f32 = 10.0;

    pub fn is_identity(&self) -> bool {
        *self == Self::IDENTITY
    }

    /// Clamp to sane ranges (hand-edited files, extreme drags).
    pub fn clamped(self) -> Transform {
        Transform {
            x: finite_or(self.x, 0.0).clamp(-4.0, 4.0),
            y: finite_or(self.y, 0.0).clamp(-4.0, 4.0),
            scale: finite_or(self.scale, 1.0).clamp(Self::MIN_SCALE, Self::MAX_SCALE),
            opacity: finite_or(self.opacity, 1.0).clamp(0.0, 1.0),
        }
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// How much of each edge of a video or image clip's picture is cut off, as
/// fractions of the source frame (0 = nothing, `left + right` < 1). The
/// remaining picture keeps its place and size: cropping never moves or
/// rescales it, the cut edges become transparent (layers below show through).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Crop {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Crop {
    pub const NONE: Crop = Crop { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 };
    /// The smallest part of the frame that stays visible on each axis.
    pub const MIN_VISIBLE: f32 = 0.01;

    pub fn is_none(&self) -> bool {
        *self == Self::NONE
    }

    /// Clamped to sane values: every edge in 0…1 and at least
    /// [`MIN_VISIBLE`](Self::MIN_VISIBLE) left on each axis (opposite edges
    /// that cut too much both give way in proportion). Non-finite values are 0.
    pub fn clamped(self) -> Crop {
        let edge = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let pair = |a: f32, b: f32| {
            let (a, b) = (edge(a), edge(b));
            let max = 1.0 - Self::MIN_VISIBLE;
            if a + b > max { (a * max / (a + b), b * max / (a + b)) } else { (a, b) }
        };
        let (left, right) = pair(self.left, self.right);
        let (top, bottom) = pair(self.top, self.bottom);
        Crop { left, top, right, bottom }
    }

    /// The visible part of a rectangle `r` (x, y, w, h) that shows the whole
    /// frame: the same rectangle with the cut edges taken off.
    pub fn of_rect(&self, r: [f32; 4]) -> [f32; 4] {
        [
            r[0] + self.left * r[2],
            r[1] + self.top * r[3],
            r[2] * (1.0 - self.left - self.right),
            r[3] * (1.0 - self.top - self.bottom),
        ]
    }
}

impl Default for Crop {
    fn default() -> Self {
        Self::NONE
    }
}

impl Clip {
    pub fn end(&self) -> Time {
        self.start + self.duration
    }

    /// Opacity from the clip's fade-in and fade-out at `t`: linear ramps up
    /// and down, 1 in between (text fades; audio fades are equal-power in the mixer).
    pub fn fade_opacity(&self, t: Time) -> f32 {
        let ramp = |into: Time, len: Time| {
            if len <= Time::ZERO { 1.0 } else { (into.0 as f64 / len.0 as f64).clamp(0.0, 1.0) as f32 }
        };
        ramp(t - self.start, self.fade_in).min(ramp(self.end() - t, self.fade_out))
    }

    /// Whether this is a generated caption (rather than any other text).
    pub fn is_caption(&self) -> bool {
        self.text.as_ref().is_some_and(|t| t.caption_set != 0)
    }

    /// A text clip (no source file; any length).
    pub fn is_text(&self) -> bool {
        self.stream == StreamRef::Text
    }

    pub fn contains(&self, t: Time) -> bool {
        t >= self.start && t < self.end()
    }

    /// Source time shown/heard at timeline time `t`. A reversed clip walks
    /// its range from the top down: the picture at the clip's start is the
    /// one just below [`Self::source_end`] (one flick under it, so the frame
    /// *containing* that instant is chosen, never the next one).
    pub fn source_time(&self, t: Time) -> Time {
        let into = self.speed.source_span(t - self.start);
        if self.reverse { self.source_end() - into - Time(1) } else { self.source_in + into }
    }

    /// Timeline time at which source time `st` plays (inverse of
    /// [`Self::source_time`]; for a reversed clip, where the frame starting at
    /// `st` stops being shown, within a frame).
    pub fn timeline_time(&self, st: Time) -> Time {
        let into = if self.reverse { self.source_end() - st } else { st - self.source_in };
        self.start + self.speed.timeline_span(into)
    }

    /// The top of the source range the clip plays (exclusive). Independent of
    /// the direction: the range is `source_in..source_end()`.
    pub fn source_end(&self) -> Time {
        self.source_in + self.speed.source_span(self.duration)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: TrackId,
    pub kind: TrackKind,
    pub name: String,
    /// Sorted by `start`, non-overlapping. Shared copy-on-write between
    /// project snapshots ([`Shared`]).
    pub clips: Shared<Vec<Clip>>,
    /// Track volume in dB (audio tracks).
    pub volume_db: f32,
    pub mute: bool,
    pub solo: bool,
    /// The track's part in music ducking.
    #[serde(default, skip_serializing_if = "crate::DuckRole::is_none")]
    pub duck: crate::DuckRole,
    /// Created implicitly by dragging clips past the last track (not with
    /// the + Video / + Audio buttons): such a track is removed again when a
    /// move leaves it empty ([`Project::move_clips`]). Old builds ignore it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub implicit: bool,
}

impl Track {
    pub fn clip_at(&self, t: Time) -> Option<&Clip> {
        let i = self.clips.partition_point(|c| c.start <= t);
        self.clips[..i].last().filter(|c| c.contains(t))
    }

    /// First clip starting at or after `t`.
    pub fn next_clip_after(&self, t: Time) -> Option<&Clip> {
        let i = self.clips.partition_point(|c| c.start < t);
        self.clips.get(i)
    }

    pub fn is_free(&self, start: Time, end: Time) -> bool {
        self.clips.iter().all(|c| c.end() <= start || c.start >= end)
    }

    pub(crate) fn insert(&mut self, clip: Clip) {
        let i = self.clips.partition_point(|c| c.start < clip.start);
        self.clips.insert(i, clip);
    }
}

/// The topmost visible video clip at a time, resolved for playback.
#[derive(Clone, Debug)]
pub struct VideoHit<'a> {
    pub clip: &'a Clip,
    pub source: &'a Source,
    pub source_time: Time,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub frame_rate: Rational,
    pub width: u32,
    pub height: u32,
    pub sources: Shared<Vec<Source>>,
    /// Video tracks (bottom → top) and audio tracks, in creation order per kind.
    pub tracks: Vec<Track>,
    /// In / out marks (I / O), used for range export.
    pub in_point: Option<Time>,
    pub out_point: Option<Time>,
    /// The zoom lane: zoom blocks sorted by start, non-overlapping.
    #[serde(default, skip_serializing_if = "crate::shared::is_empty")]
    pub zooms: Shared<Vec<ZoomBlock>>,
    /// The blur lane: blur blocks sorted by sub-lane, then start; blocks of
    /// one sub-lane never overlap.
    #[serde(default, skip_serializing_if = "crate::shared::is_empty")]
    pub blurs: Shared<Vec<BlurBlock>>,
    /// The shake lane: shake blocks sorted by start, non-overlapping.
    #[serde(default, skip_serializing_if = "crate::shared::is_empty")]
    pub shakes: Shared<Vec<crate::shake::ShakeBlock>>,
    /// Markers / chapters, sorted by time, one per time.
    #[serde(default, skip_serializing_if = "crate::shared::is_empty")]
    pub markers: Shared<Vec<Marker>>,
    /// Speed ramps, sorted by id; their pieces carry [`Clip::ramp`].
    #[serde(default, skip_serializing_if = "crate::shared::is_empty")]
    pub ramps: Shared<Vec<crate::ramp::SpeedRamp>>,
    /// 3D LUT files that clips refer to ([`Clip::color`]).
    #[serde(default, skip_serializing_if = "crate::shared::is_empty")]
    pub luts: Shared<Vec<crate::grade::LutEntry>>,
    /// The look new text clips get ([`Self::new_text`]); `None`: the plain default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_look: Option<Box<crate::CaptionStyle>>,
    /// How music tracks are lowered under a voice.
    #[serde(default, skip_serializing_if = "crate::Ducking::is_default")]
    pub ducking: crate::Ducking,
    next_id: u64,
}

impl Default for Project {
    fn default() -> Self {
        Self::new(Rational::new(60, 1), 1920, 1080)
    }
}

impl Project {
    /// A new project. A frame rate or size outside what the editor supports
    /// (see [`crate::repair`]) is replaced by the nearest valid one, so a
    /// project can never be created that would crash the renderer.
    pub fn new(frame_rate: Rational, width: u32, height: u32) -> Self {
        let frame_rate = if frame_rate.is_sane_fps() { frame_rate } else { crate::repair::DEFAULT_FPS };
        let (width, height) = (crate::repair::sane_dim(width, 1920), crate::repair::sane_dim(height, 1080));
        let mut p = Self {
            frame_rate,
            width,
            height,
            sources: Shared::default(),
            tracks: vec![],
            in_point: None,
            out_point: None,
            zooms: Shared::default(),
            blurs: Shared::default(),
            shakes: Shared::default(),
            markers: Shared::default(),
            ramps: Shared::default(),
            luts: Shared::default(),
            text_look: None,
            ducking: Default::default(),
            next_id: 1,
        };
        p.add_track(TrackKind::Video);
        p.add_track(TrackKind::Audio);
        p
    }

    pub(crate) fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id - 1
    }

    pub(crate) fn set_next_id(&mut self, next: u64) {
        self.next_id = next;
    }

    /// Every id handed out so far is below this.
    pub fn ids_end(&self) -> u64 {
        self.next_id
    }

    /// Hand out only ids from `end` on: before an edit of a project that undo
    /// brought back. Pictures, waveforms, proxies and open decoders are kept
    /// by id, so media imported after an undo must not get the id of media
    /// the undo removed.
    pub fn skip_ids_below(&mut self, end: u64) {
        self.next_id = self.next_id.max(end);
    }

    pub(crate) fn peek_next_id(&self) -> u64 {
        self.next_id
    }

    pub fn add_source(&mut self, mut source: Source) -> SourceId {
        source.id = self.next_id() as SourceId;
        let id = source.id;
        self.sources.push(source);
        id
    }

    /// Number of timeline clips that use a source.
    pub fn clips_using(&self, id: SourceId) -> usize {
        self.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.source == id).count()
    }

    /// Remove a source and every clip that uses it. Returns the number of
    /// clips removed, or `None` if there is no such source. Ids are never
    /// reused, so undo (restoring a snapshot) brings both back intact.
    pub fn remove_source(&mut self, id: SourceId) -> Option<usize> {
        let i = self.sources.iter().position(|s| s.id == id)?;
        self.sources.remove(i);
        let ids: Vec<ClipId> =
            self.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.source == id).map(|c| c.id).collect();
        self.delete(&ids);
        Some(ids.len())
    }

    pub fn source(&self, id: SourceId) -> Option<&Source> {
        self.sources.iter().find(|s| s.id == id)
    }

    pub fn add_track(&mut self, kind: TrackKind) -> TrackId {
        let n = self.tracks.iter().filter(|t| t.kind == kind).count() + 1;
        let name = match kind {
            TrackKind::Video => format!("V{n}"),
            TrackKind::Audio => format!("A{n}"),
        };
        let id = self.next_id() as TrackId;
        self.tracks.push(Track {
            id,
            kind,
            name,
            clips: Shared::default(),
            volume_db: 0.0,
            mute: false,
            solo: false,
            duck: Default::default(),
            implicit: false,
        });
        id
    }

    /// Delete a track and its clips. Track names are renumbered (V1, V2, …)
    /// so they stay in stacking order. Returns the number of clips removed.
    pub fn remove_track(&mut self, id: TrackId) -> Option<usize> {
        let i = self.tracks.iter().position(|t| t.id == id)?;
        let removed = self.tracks.remove(i).clips.len();
        self.renumber_tracks();
        // A speed ramp only this track played goes with it.
        self.fit_transitions();
        Some(removed)
    }

    pub(crate) fn renumber_tracks(&mut self) {
        let (mut v, mut a) = (0, 0);
        for t in &mut self.tracks {
            t.name = match t.kind {
                TrackKind::Video => {
                    v += 1;
                    format!("V{v}")
                }
                TrackKind::Audio => {
                    a += 1;
                    format!("A{a}")
                }
            };
        }
    }

    /// Set a clip's transform (clamped). Returns whether it changed.
    pub fn set_transform(&mut self, id: ClipId, transform: Transform) -> bool {
        let Some(c) = self.clip_mut(id) else { return false };
        let t = transform.clamped();
        let changed = c.transform != t;
        c.transform = t;
        changed
    }

    /// Set the crop of the video/image clips among `ids` (clamped; text and
    /// audio clips are skipped). Returns whether anything changed.
    pub fn set_crop(&mut self, ids: &[ClipId], crop: Crop) -> bool {
        let crop = crop.clamped();
        let mut changed = false;
        for t in &mut self.tracks {
            for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id) && c.stream == StreamRef::Video) {
                changed |= c.crop != crop;
                c.crop = crop;
            }
        }
        changed
    }

    /// Replace a text clip's content and style (style clamped). Returns
    /// whether it changed; `false` for clips that aren't text.
    pub fn set_text(&mut self, id: ClipId, mut text: TextClip) -> bool {
        let Some(c) = self.clip_mut(id).filter(|c| c.is_text()) else { return false };
        text.style = text.style.clamped();
        let changed = c.text.as_ref() != Some(&text);
        c.text = Some(text);
        changed
    }

    /// Add a text clip at `at` on the first video track with room at or
    /// above the `video_min`-th (overlay tracks: pass 1 to keep V1 for
    /// footage), creating tracks as needed.
    pub fn add_text(&mut self, text: TextClip, at: Time, duration: Time, video_min: usize) -> ClipId {
        let track = self.free_track(TrackKind::Video, video_min, at, at + duration);
        let id = self.insert_clip(track, NO_SOURCE, StreamRef::Text, at, duration, None);
        if let Some(c) = self.clip_mut(id) {
            c.text = Some(TextClip { style: text.style.clamped(), ..text });
        }
        id
    }

    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    pub(crate) fn track_mut(&mut self, id: TrackId) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.id == id)
    }

    /// Tracks of one kind in stacking order (V1 first / A1 first).
    pub fn tracks_of(&self, kind: TrackKind) -> impl DoubleEndedIterator<Item = &Track> {
        self.tracks.iter().filter(move |t| t.kind == kind)
    }

    /// The marked in→out range, if both are set and ordered.
    pub fn marked_range(&self) -> Option<(Time, Time)> {
        match (self.in_point, self.out_point) {
            (Some(a), Some(b)) if b > a => Some((a, b)),
            (Some(a), None) if self.duration() > a => Some((a, self.duration())),
            (None, Some(b)) if b > Time::ZERO => Some((Time::ZERO, b)),
            _ => None,
        }
    }

    /// End of the last clip.
    pub fn duration(&self) -> Time {
        self.tracks.iter().flat_map(|t| t.clips.last()).map(Clip::end).max().unwrap_or(Time::ZERO)
    }

    pub fn clip(&self, id: ClipId) -> Option<(&Track, &Clip)> {
        self.tracks.iter().find_map(|t| t.clips.iter().find(|c| c.id == id).map(|c| (t, c)))
    }

    /// Topmost video clip at `t` (what the preview shows until compositing lands).
    pub fn top_video_at(&self, t: Time) -> Option<VideoHit<'_>> {
        self.tracks_of(TrackKind::Video).rev().find_map(|track| {
            let clip = track.clip_at(t)?;
            let source = self.source(clip.source)?;
            // A clip extended over a transition can reach outside its file
            // (no handle there): hold the edge frame.
            Some(VideoHit { clip, source, source_time: source.held(clip.source_time(t)) })
        })
    }

    /// Place a source at `at`: its video on the lowest video track with room
    /// (adding tracks as needed), and audio stream *k* on the k-th audio track
    /// at or above which there is room. All clips are linked. Returns the clip ids.
    pub fn place_source(&mut self, source: SourceId, at: Time) -> Vec<ClipId> {
        self.place_source_at(source, at, 0)
    }

    /// Like [`Self::place_source`], with the video going on the first free
    /// video track at or above the `video_min`-th (dropping onto V2 overlays it).
    pub fn place_source_at(&mut self, source: SourceId, at: Time, video_min: usize) -> Vec<ClipId> {
        self.place_source_on(source, at, video_min, 0)
    }

    /// Like [`Self::place_source_at`], with the first audio stream going on the
    /// first free audio track at or above the `audio_min`-th (dropping a sound
    /// onto A2 puts it on A2 or higher).
    pub fn place_source_on(&mut self, source: SourceId, at: Time, video_min: usize, audio_min: usize) -> Vec<ClipId> {
        let Some(src) = self.source(source).cloned() else { return vec![] };
        let dur = src.duration;
        let link = (src.video.is_some() as usize + src.audio.len() > 1).then(|| self.next_id());
        let mut ids = vec![];

        if src.video.is_some() {
            let track = self.free_track(TrackKind::Video, video_min, at, at + dur);
            ids.push(self.insert_clip(track, source, StreamRef::Video, at, dur, link));
        }
        let mut min_audio_track = audio_min;
        for a in &src.audio {
            let track = self.free_track(TrackKind::Audio, min_audio_track, at, at + dur);
            min_audio_track = self.tracks_of(TrackKind::Audio).position(|t| t.id == track).unwrap() + 1;
            ids.push(self.insert_clip(track, source, StreamRef::Audio(a.stream), at, dur, link));
        }
        ids
    }

    /// Place at the end of the timeline.
    pub fn append_source(&mut self, source: SourceId) -> Vec<ClipId> {
        let at = self.duration();
        self.place_source(source, at)
    }

    /// First track of `kind` (from the `min`-th) free over `[start, end)`; creates one if none.
    pub(crate) fn free_track(&mut self, kind: TrackKind, min: usize, start: Time, end: Time) -> TrackId {
        if let Some(t) = self.tracks_of(kind).skip(min).find(|t| t.is_free(start, end)) {
            return t.id;
        }
        loop {
            let id = self.add_track(kind);
            if self.tracks_of(kind).count() > min {
                return id;
            }
        }
    }

    pub(crate) fn insert_clip(
        &mut self,
        track: TrackId,
        source: SourceId,
        stream: StreamRef,
        start: Time,
        duration: Time,
        link: Option<LinkId>,
    ) -> ClipId {
        let id = self.next_id();
        let clip = Clip {
            id,
            source,
            stream,
            start,
            source_in: Time::ZERO,
            duration,
            link,
            gain_db: 0.0,
            fade_in: Time::ZERO,
            fade_out: Time::ZERO,
            transform: Transform::IDENTITY,
            speed: Speed::NORMAL,
            keep_pitch: true,
            reverse: false,
            text: None,
            shape: None,
            chroma_key: None,
            crop: Crop::NONE,
            transition_in: None,
            vignette: None,
            glow: None,
            blur_fill: None,
            ramp: None,
            color: None,
            effects: vec![],
        };
        self.track_mut(track).expect("track exists").insert(clip);
        id
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn src(audio_streams: usize, secs: f64) -> Source {
        Source {
            id: 0,
            path: "x.mp4".into(),
            name: "x".into(),
            duration: Time::from_seconds(secs),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: Rational::new(60, 1),
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: (0..audio_streams)
                .map(|i| SourceAudio { stream: i + 1, channels: 2, sample_rate: 48000, title: None })
                .collect(),
            fingerprint: None,
        }
    }

    #[test]
    fn multi_stream_source_splits_into_linked_audio_tracks() {
        let mut p = Project::default();
        let s = p.add_source(src(2, 10.0));
        let ids = p.place_source(s, Time::ZERO);
        assert_eq!(ids.len(), 3);
        assert_eq!(p.tracks_of(TrackKind::Audio).count(), 2);
        let links: Vec<_> = ids.iter().map(|&id| p.clip(id).unwrap().1.link).collect();
        assert!(links[0].is_some() && links.iter().all(|l| *l == links[0]));
        let a: Vec<_> = p.tracks_of(TrackKind::Audio).map(|t| t.clips[0].stream).collect();
        assert_eq!(a, vec![StreamRef::Audio(1), StreamRef::Audio(2)]);
    }

    #[test]
    fn remove_source_takes_its_clips() {
        let mut p = Project::default();
        let a = p.add_source(src(2, 10.0));
        let b = p.add_source(src(1, 10.0));
        p.append_source(a);
        p.append_source(b);
        p.append_source(a);
        assert_eq!(p.clips_using(a), 6);
        assert_eq!(p.remove_source(a), Some(6));
        assert!(p.source(a).is_none());
        assert_eq!(p.tracks.iter().map(|t| t.clips.len()).sum::<usize>(), 2);
        assert!(p.tracks.iter().flat_map(|t| &t.clips).all(|c| c.source == b));
        assert_eq!(p.remove_source(a), None);
        assert_eq!(p.remove_source(b), Some(2));
        assert_eq!(p.duration(), Time::ZERO);
    }

    #[test]
    fn tracks_add_remove_renumber() {
        let mut p = Project::default();
        let s = p.add_source(src(1, 10.0));
        let v2 = p.add_track(TrackKind::Video);
        let v3 = p.add_track(TrackKind::Video);
        // Dropping onto V2 at a busy time stays at or above V2.
        let ids = p.place_source_at(s, Time::ZERO, 1);
        assert_eq!(p.clip(ids[0]).unwrap().0.id, v2);
        assert_eq!(p.remove_track(v2), Some(1));
        let names: Vec<_> = p.tracks_of(TrackKind::Video).map(|t| t.name.clone()).collect();
        assert_eq!(names, ["V1", "V2"]);
        assert_eq!(p.tracks_of(TrackKind::Video).nth(1).unwrap().id, v3);
        assert_eq!(p.remove_track(v2), None);
        // A clip's audio stays (its own track).
        assert_eq!(p.tracks_of(TrackKind::Audio).map(|t| t.clips.len()).sum::<usize>(), 1);
    }

    #[test]
    fn transforms_are_clamped_and_survive_splits() {
        let mut p = Project::default();
        let s = p.add_source(src(0, 10.0));
        let id = p.append_source(s)[0];
        let t = Transform { x: 0.2, y: -0.1, scale: 0.5, opacity: 0.8 };
        assert!(p.set_transform(id, t));
        assert!(!p.set_transform(id, t), "unchanged");
        p.set_transform(id, Transform { x: 9.0, y: 0.0, scale: 0.0, opacity: 2.0 });
        let c = p.clip(id).unwrap().1.transform;
        assert_eq!((c.x, c.scale, c.opacity), (4.0, Transform::MIN_SCALE, 1.0));
        p.set_transform(id, t);
        let right = p.split(&[id], Time::from_seconds(5.0));
        assert_eq!(p.clip(right[0]).unwrap().1.transform, t, "both halves keep the placement");
    }

    #[test]
    fn crops_are_clamped_video_only_and_survive_splits() {
        let mut p = Project::default();
        let s = p.add_source(src(1, 10.0));
        let ids = p.append_source(s);
        let (video, audio) = (ids[0], ids[1]);
        let text = p.add_text(TextClip::new("x"), Time::ZERO, Time::from_seconds(2.0), 1);
        let c = Crop { left: 0.1, top: 0.2, right: 0.3, bottom: 0.0 };
        assert!(p.set_crop(&[video, audio, text], c));
        assert!(!p.set_crop(&[video], c), "unchanged");
        assert_eq!(p.clip(video).unwrap().1.crop, c);
        assert!(p.clip(audio).unwrap().1.crop.is_none() && p.clip(text).unwrap().1.crop.is_none(), "video only");
        // Too much from both sides: both give way in proportion, 1% stays.
        p.set_crop(&[video], Crop { left: 0.9, right: 0.9, top: -1.0, bottom: f32::NAN });
        let k = p.clip(video).unwrap().1.crop;
        assert!((k.left - 0.495).abs() < 1e-6 && (k.right - 0.495).abs() < 1e-6, "{k:?}");
        assert_eq!((k.top, k.bottom), (0.0, 0.0));
        // The visible part of a rectangle.
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
        assert!(near(c.of_rect([0.0, 0.0, 1.0, 1.0]), [0.1, 0.2, 0.6, 0.8]));
        assert!(near(c.of_rect([0.5, 0.5, 0.2, 0.4]), [0.52, 0.58, 0.12, 0.32]));
        p.set_crop(&[video], c);
        let right = p.split(&[video], Time::from_seconds(5.0));
        assert_eq!(p.clip(right[0]).unwrap().1.crop, c, "both halves keep the crop");
    }

    #[test]
    fn fades_ramp_opacity_linearly() {
        let mut p = Project::default();
        let id = p.add_text(TextClip::new("x"), Time::from_seconds(10.0), Time::from_seconds(4.0), 0);
        p.set_fade(id, crate::Edge::Start, Time::from_seconds(1.0));
        p.set_fade(id, crate::Edge::End, Time::from_seconds(2.0));
        let c = p.clip(id).unwrap().1;
        let at = |s: f64| c.fade_opacity(Time::from_seconds(s));
        assert_eq!(at(10.0), 0.0);
        assert!((at(10.5) - 0.5).abs() < 1e-6);
        assert_eq!((at(11.0), at(11.9)), (1.0, 1.0));
        assert!((at(13.0) - 0.5).abs() < 1e-6);
        assert!(at(13.99) < 0.01);
        let plain = p.add_text(TextClip::new("y"), Time::from_seconds(20.0), Time::from_seconds(1.0), 0);
        assert_eq!(p.clip(plain).unwrap().1.fade_opacity(Time::from_seconds(20.0)), 1.0, "no fades");
    }

    #[test]
    fn marked_range_rules() {
        let mut p = Project::default();
        let s = p.add_source(src(1, 10.0));
        p.append_source(s);
        let t = Time::from_seconds;
        assert_eq!(p.marked_range(), None);
        p.in_point = Some(t(2.0));
        assert_eq!(p.marked_range(), Some((t(2.0), t(10.0))), "in only: to the end");
        p.out_point = Some(t(4.0));
        assert_eq!(p.marked_range(), Some((t(2.0), t(4.0))));
        p.in_point = None;
        assert_eq!(p.marked_range(), Some((Time::ZERO, t(4.0))), "out only: from the start");
        p.in_point = Some(t(5.0));
        assert_eq!(p.marked_range(), None, "out before in");
    }

    #[test]
    fn append_goes_to_end_and_overlap_goes_up() {
        let mut p = Project::default();
        let s = p.add_source(src(1, 10.0));
        p.append_source(s);
        p.append_source(s);
        let v1 = p.tracks_of(TrackKind::Video).next().unwrap();
        assert_eq!(v1.clips.len(), 2);
        assert_eq!(v1.clips[1].start, Time::from_seconds(10.0));
        // Overlapping placement lands on V2.
        p.place_source(s, Time::from_seconds(5.0));
        assert_eq!(p.tracks_of(TrackKind::Video).count(), 2);
        let hit = p.top_video_at(Time::from_seconds(6.0)).unwrap();
        assert_eq!(hit.source_time, Time::from_seconds(1.0));
        assert_eq!(p.duration(), Time::from_seconds(20.0));
    }

    #[test]
    fn audio_min_picks_the_track_at_or_above() {
        let mut p = Project::default();
        let mut sound = src(0, 2.0);
        sound.video = None;
        sound.audio = src(1, 2.0).audio;
        let s = p.add_source(sound);
        let clips_on = |p: &Project, i: usize| p.tracks_of(TrackKind::Audio).nth(i).map_or(0, |t| t.clips.len());
        // Without a minimum it lands on the first audio track.
        p.place_source_on(s, Time::ZERO, 0, 0);
        assert_eq!(clips_on(&p, 0), 1);
        // Dropped on the second audio row: that track (created if needed), not the first.
        p.place_source_on(s, Time::from_seconds(5.0), 0, 1);
        assert_eq!((clips_on(&p, 0), clips_on(&p, 1)), (1, 1));
        // Beyond the last track: a new one is added.
        let n = p.tracks_of(TrackKind::Audio).count();
        p.place_source_on(s, Time::from_seconds(9.0), 0, n);
        assert_eq!(p.tracks_of(TrackKind::Audio).count(), n + 1);
        assert_eq!(clips_on(&p, n), 1);
        // Overlapping the clip on A2 goes to the next free track at or above A2.
        p.place_source_on(s, Time::from_seconds(5.5), 0, 1);
        assert_eq!(clips_on(&p, 1), 1);
        assert_eq!(p.tracks_of(TrackKind::Audio).skip(2).map(|t| t.clips.len()).sum::<usize>(), 2);
        assert_eq!(p.tracks_of(TrackKind::Video).map(|t| t.clips.len()).sum::<usize>(), 0, "no video for a sound");
    }

    #[test]
    fn clip_lookup_edges() {
        let mut p = Project::default();
        let s = p.add_source(src(0, 2.0));
        p.place_source(s, Time::from_seconds(1.0));
        let v1 = p.tracks_of(TrackKind::Video).next().unwrap();
        assert!(v1.clip_at(Time::from_seconds(0.999)).is_none());
        assert!(v1.clip_at(Time::from_seconds(1.0)).is_some());
        assert!(v1.clip_at(Time::from_seconds(3.0)).is_none());
        assert_eq!(v1.next_clip_after(Time::ZERO).unwrap().start, Time::from_seconds(1.0));
    }
}

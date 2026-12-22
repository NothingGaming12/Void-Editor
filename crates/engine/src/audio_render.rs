//! Timeline audio renderer: turns the project's audio tracks into a stereo
//! mix for any time range.
//!
//! Used by the realtime audio worker (playback and scrub snippets), and
//! designed so export (Phase 6) can drive it offline with the same results:
//! call [`TimelineAudio::render`] for consecutive ranges.
//!
//! Per chunk: each audible track (mute/solo rules) mixes its clips with clip
//! gain, fade-in/out (equal-power) and track volume; the sum is metered, then
//! clamped to [-1, 1]. Music tracks are lowered under a voice first
//! ([`crate::duck`]).
//!
//! Clip speed: a clip at speed *s* reads `frames × s` of source per `frames`
//! of output. With `keep_pitch` (the default) the decoded source goes
//! through a Rubber Band [`Stretcher`]; without it the decoder's resampler
//! plays the source *s* × as fast, so the pitch moves with the speed. Both
//! run here, so preview and export sound the same.
//!
//! Opening a decoder and seeking costs 15–45 ms per audio stream on large
//! files, which is too long for the realtime worker: it keeps only ~150 ms
//! queued, and a cut can start two streams at once. With
//! [`TimelineAudio::enable_prefetch`], [`TimelineAudio::prefetch`] opens the
//! readers of upcoming clips on a helper thread, seeked to the clip start
//! with the first samples decoded, so a cut costs the realtime path nothing.
//!
//! Speed ramps ([`void_core::ramp`]) are runs of short clips of one stretch
//! of the source, each at its own speed. They share one *chain* reader per
//! track ([`ReaderKey::Ramp`]) that decodes the source once at 1× and keeps
//! the recent input: at each piece the speed (and pitch mode) changes without
//! a seek. The new speed restarts the stretcher on the kept input from the
//! piece's exact source time, so sync is as exact as after a seek, and the
//! first [`XFADE_SECONDS`] crossfade from the old speed's output (which runs
//! on past the cut) so the change never clicks.

use crossbeam_channel::{Receiver, Sender};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use void_audio::mix::{self, ClipEnvelope};
use void_audio::stretch::Stretcher;
use void_core::time::TICKS_PER_SECOND;
use void_core::{Clip, ClipId, Project, Speed, StreamRef, Time, TrackKind};
use void_media::AudioDecoder;

/// Output channels (stereo).
pub const CHANNELS: usize = 2;

/// Levels of one rendered range.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct MixLevels {
    /// Peak per channel before clamping (linear; > 1.0 means it clipped).
    pub peaks: [f32; 2],
    pub clipped: bool,
}

/// Which reader plays a clip: its own, or the chain of a speed ramp's
/// pieces on one track.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
enum ReaderKey {
    Clip(ClipId),
    Ramp(void_core::RampId, void_core::TrackId),
}

fn reader_key(track: void_core::TrackId, clip: &Clip) -> ReaderKey {
    match clip.ramp {
        Some(r) => ReaderKey::Ramp(r, track),
        None => ReaderKey::Clip(clip.id),
    }
}

/// Crossfade from the old speed to the new one at a ramp piece (s).
pub const XFADE_SECONDS: f64 = 0.008;
/// Decoded input a chain reader keeps for restarting at a piece (s).
const HISTORY_SECONDS: f64 = 1.0;

/// State of a chain reader (see the module docs).
struct Chain {
    /// The latest decoded source samples at 1× (interleaved), oldest first.
    history: VecDeque<f32>,
    /// Source time of the first sample decoded since the last seek, and the
    /// frames decoded since: the end of `history` is `base + decoded`.
    base: Time,
    decoded: u64,
    /// Speed and keep-pitch the next read switches to.
    pending: Option<(Speed, bool)>,
    keep_pitch: bool,
    /// The stretcher while playing at normal speed (passthrough), kept for reuse.
    spare: Option<Stretcher>,
}

struct ClipReader {
    dec: AudioDecoder,
    /// `Some` for a ramp's chain reader.
    chain: Option<Chain>,
    /// File and stream the decoder reads: a clip can change both (reversing
    /// swaps in the reversed render), and its reader must follow.
    origin: (std::path::PathBuf, usize),
    /// Source time of the first sample in `buf` (`None` until the first read).
    next: Option<Time>,
    /// Output samples (after any speed change), interleaved.
    buf: VecDeque<f32>,
    eof: bool,
    /// The speed this reader is set up for.
    speed: Speed,
    /// Pitch-preserving speed change (`keep_pitch` and speed ≠ 1).
    stretch: Option<Stretcher>,
}

/// Open readers for clips starting this far ahead of the playhead.
const PREFETCH_AHEAD: Time = Time(2 * TICKS_PER_SECOND);
/// Audio a prefetched reader decodes ahead (s), so its first chunks need no I/O.
const PREROLL_SECONDS: f64 = 0.25;

/// A reader to open on the helper thread.
struct PrepareRequest {
    key: ReaderKey,
    path: PathBuf,
    name: String,
    stream: usize,
    /// Source time to seek to (the clip's first sample).
    at: Time,
    speed: Speed,
    keep_pitch: bool,
}

/// Helper thread that opens clip readers ahead of the playhead.
struct Prefetcher {
    requests: Sender<PrepareRequest>,
    ready: Receiver<(ReaderKey, Option<ClipReader>)>,
    /// Requested and not yet returned.
    pending: HashSet<ReaderKey>,
    /// Failed to open; not requested again (the realtime path logs the error).
    failed: HashSet<ReaderKey>,
}

pub struct TimelineAudio {
    project: Arc<Project>,
    rate: u32,
    /// Open decoders per clip. Kept across seeks; each re-seeks itself when
    /// asked for a position it isn't at.
    readers: HashMap<ReaderKey, ClipReader>,
    scratch: Vec<f32>,
    prefetcher: Option<Prefetcher>,
    /// How music is lowered under the voice; `None`: not worked out yet.
    duck: Option<crate::duck::DuckPlan>,
    /// Works it out for realtime playback.
    planner: Option<crate::duck::Planner>,
}

impl TimelineAudio {
    pub fn new(project: Arc<Project>, rate: u32) -> Self {
        Self {
            project,
            rate,
            readers: HashMap::new(),
            scratch: Vec::new(),
            prefetcher: None,
            duck: None,
            planner: None,
        }
    }

    /// Start the helper thread used by [`prefetch`](Self::prefetch) (realtime
    /// playback). It exits when this renderer is dropped.
    pub fn enable_prefetch(&mut self) {
        if self.prefetcher.is_some() {
            return;
        }
        let (requests, rx) = crossbeam_channel::unbounded::<PrepareRequest>();
        let (tx, ready) = crossbeam_channel::unbounded();
        let rate = self.rate;
        let spawned = void_media::guard::spawn("audio-prefetch", "the audio file opener", move || {
            for req in rx {
                // A panic marks this clip's audio as failed (silent), not the thread.
                let reader = void_media::guard::catch("opening an audio clip", || ClipReader::prepared(&req, rate))
                    .ok()
                    .flatten();
                if tx.send((req.key, reader)).is_err() {
                    return;
                }
            }
        });
        match spawned {
            Ok(_) => {
                self.prefetcher = Some(Prefetcher { requests, ready, pending: HashSet::new(), failed: HashSet::new() })
            }
            Err(e) => log::warn!("audio prefetch thread: {e}"),
        }
    }

    /// Open readers (on the helper thread) for audio clips that start within
    /// [`PREFETCH_AHEAD`] of `from`, and adopt the ones that are ready. No-op
    /// unless [`enable_prefetch`](Self::enable_prefetch) was called.
    pub fn prefetch(&mut self, from: Time) {
        self.adopt_prefetched();
        let Some(pf) = &mut self.prefetcher else { return };
        let project = self.project.clone();
        let tracks: Vec<_> = project.tracks_of(TrackKind::Audio).map(|t| (t.id, playing_clips(t))).collect();
        for (track, clip) in tracks
            .iter()
            .flat_map(|(id, t)| t.iter().map(move |c| (*id, c)))
            .filter(|(_, c)| c.start >= from && c.start < from + PREFETCH_AHEAD)
        {
            let StreamRef::Audio(stream) = clip.stream else { continue };
            let key = reader_key(track, clip);
            if self.readers.contains_key(&key) || pf.pending.contains(&key) || pf.failed.contains(&key) {
                continue;
            }
            let Some(source) = project.source(clip.source) else { continue };
            let req = PrepareRequest {
                key,
                path: source.path.clone(),
                name: source.name.clone(),
                stream,
                at: clip.source_in.max(Time::ZERO),
                speed: clip.speed,
                keep_pitch: clip.keep_pitch,
            };
            if pf.requests.send(req).is_ok() {
                pf.pending.insert(key);
            }
        }
    }

    /// Move readers the helper thread finished into `readers` (unless the
    /// clip was opened synchronously meanwhile).
    fn adopt_prefetched(&mut self) {
        let Some(pf) = &mut self.prefetcher else { return };
        for (clip, reader) in pf.ready.try_iter() {
            pf.pending.remove(&clip);
            match reader {
                Some(reader) => {
                    self.readers.entry(clip).or_insert(reader);
                }
                None => {
                    pf.failed.insert(clip);
                }
            }
        }
    }

    /// Use `plan` for ducking instead of working it out from the project
    /// (export: one track alone is lowered as in the whole mix).
    pub(crate) fn set_duck_plan(&mut self, plan: crate::duck::DuckPlan) {
        self.duck = Some(plan);
    }

    pub fn set_project(&mut self, project: Arc<Project>) {
        self.project = project;
        if self.prefetcher.is_none() {
            self.duck = None;
            return;
        }
        if !self.project.ducks() {
            // Dropping the planner stops what it is doing.
            (self.duck, self.planner) = (None, None);
            return;
        }
        if self.planner.is_none() {
            self.planner = crate::duck::Planner::start().map_err(|e| log::warn!("ducking thread: {e}")).ok();
        }
        if let Some(p) = &self.planner {
            p.set_project(self.project.clone());
        }
    }

    /// Take the ducking plan: worked out here offline, from the helper thread
    /// in realtime (until it is ready the last one stays in use).
    fn update_duck_plan(&mut self) {
        if let Some(plan) = self.planner.as_ref().and_then(crate::duck::Planner::latest) {
            self.duck = Some(plan);
        }
        if self.duck.is_none() && self.prefetcher.is_none() && self.project.ducks() {
            self.duck = crate::duck::DuckPlan::build(&self.project, &|| false);
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Duration of `frames` sample frames.
    pub fn frames_to_time(&self, frames: usize) -> Time {
        Time(frames as i64 * TICKS_PER_SECOND / self.rate as i64)
    }

    /// Whole frames between two times (rounded).
    fn frames_between(&self, a: Time, b: Time) -> usize {
        (((b - a).0 as i128 * self.rate as i128 + TICKS_PER_SECOND as i128 / 2) / TICKS_PER_SECOND as i128).max(0)
            as usize
    }

    /// Render `out.len() / 2` stereo frames starting at timeline time `start`.
    pub fn render(&mut self, start: Time, out: &mut [f32]) -> MixLevels {
        self.adopt_prefetched();
        self.update_duck_plan();
        out.fill(0.0);
        let frames = out.len() / CHANNELS;
        let end = start + self.frames_to_time(frames);
        let project = self.project.clone();
        let tracks: Vec<_> = project.tracks_of(TrackKind::Audio).collect();
        let audible = mix::audible(&tracks.iter().map(|t| (t.mute, t.solo)).collect::<Vec<_>>());

        for (track, _) in tracks.iter().zip(&audible).filter(|(_, a)| **a) {
            let track_id = track.id;
            let track_gain = mix::db_to_gain(track.volume_db);
            if track_gain == 0.0 {
                continue;
            }
            // A track with crossfades plays as two overlapping sub-lanes, the
            // clips extended over their transitions with fades to match.
            let lanes = playing_clips(track);
            for clip in lanes.iter().filter(|c| c.start < end && c.end() > start) {
                let StreamRef::Audio(stream) = clip.stream else { continue };
                let Some(source) = project.source(clip.source) else { continue };
                // Before the start of the file (a crossfade without a handle
                // there) the clip is silent; past its end the reader is.
                let from = clip.start.max(clip.timeline_time(Time::ZERO));
                let i0 = self.frames_between(start, from.max(start)).min(frames);
                let i1 = self.frames_between(start, clip.end().min(end)).min(frames);
                if i1 <= i0 {
                    continue;
                }
                let at = start + self.frames_to_time(i0);
                let env = ClipEnvelope {
                    gain: mix::db_to_gain(clip.gain_db),
                    fade_in: self.frames_between(Time::ZERO, clip.fade_in) as u64,
                    fade_out: self.frames_between(Time::ZERO, clip.fade_out) as u64,
                    len: self.frames_between(Time::ZERO, clip.duration) as u64,
                };
                if env.gain == 0.0 {
                    continue;
                }
                let first_frame = self.frames_between(clip.start, at) as u64;
                let src_time = clip.source_time(at).max(Time::ZERO);
                let rate = self.rate;
                // A reader opened for another file or stream (the clip was
                // reversed, or relinked) is not this clip's any more.
                let key = reader_key(track_id, clip);
                if self.readers.get(&key).is_some_and(|r| r.origin != (source.path.clone(), stream)) {
                    self.readers.remove(&key);
                }
                let reader = match self.readers.entry(key) {
                    std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::hash_map::Entry::Vacant(e) => {
                        match AudioDecoder::open(&source.path, Some(stream), rate, CHANNELS as u16) {
                            Ok(dec) => e.insert(ClipReader::new(
                                dec,
                                (source.path.clone(), stream),
                                matches!(key, ReaderKey::Ramp(..)),
                            )),
                            Err(err) => {
                                log::warn!("audio {}: {err:#}", source.name);
                                continue;
                            }
                        }
                    }
                };
                let n = (i1 - i0) * CHANNELS;
                self.scratch.clear();
                self.scratch.resize(n, 0.0);
                reader.configure(clip, rate);
                reader.read(src_time, i1 - i0, rate, &mut self.scratch);
                if track.duck == void_core::DuckRole::Music
                    && let Some(plan) = &self.duck
                    && plan.touches(at, at + Time((i1 - i0) as i64 * TICKS_PER_SECOND / i64::from(rate)))
                {
                    plan.apply(&mut self.scratch, CHANNELS, at, rate);
                }
                mix::mix_clip(
                    &mut out[i0 * CHANNELS..i1 * CHANNELS],
                    &self.scratch,
                    CHANNELS,
                    &env,
                    first_frame,
                    track_gain,
                );
            }
        }
        let peaks = mix::peaks(out);
        let clipped = mix::clip_to_unit(out);
        MixLevels { peaks, clipped }
    }

    /// Close decoders for clips not near `around` (keeps memory and file
    /// handles bounded on long timelines).
    pub fn prune(&mut self, around: Time) {
        if self.readers.len() <= 16 {
            return;
        }
        // Wide enough to cover a clip extended over a transition.
        let window = Time(15 * TICKS_PER_SECOND);
        let keep: HashSet<ReaderKey> = self
            .project
            .tracks_of(TrackKind::Audio)
            .flat_map(|t| t.clips.iter().map(move |c| (t.id, c)))
            .filter(|(_, c)| c.end() > around - window && c.start < around + window)
            .map(|(t, c)| reader_key(t, c))
            .collect();
        self.readers.retain(|id, _| keep.contains(id));
    }
}

/// The clips of an audio track as they play: the track's own, or with
/// crossfades both sub-lanes of [`void_core::Track::resolved_lanes`] (which
/// overlap during each crossfade and are summed by the mixer).
pub(crate) fn playing_clips(track: &void_core::Track) -> std::borrow::Cow<'_, [Clip]> {
    let mut clips = if track.has_transitions() {
        let [mut a, b] = track.resolved_lanes();
        a.extend(b);
        std::borrow::Cow::Owned(a)
    } else {
        std::borrow::Cow::Borrowed(&track.clips[..])
    };
    // A clip still reversed here has no render yet (see `crate::reverse`):
    // silent until it is ready.
    if clips.iter().any(|c| c.reverse) {
        clips = std::borrow::Cow::Owned(clips.iter().filter(|c| !c.reverse).cloned().collect());
    }
    clips
}

impl ClipReader {
    /// Open, seek to `req.at` and decode [`PREROLL_SECONDS`] ahead (helper thread).
    fn prepared(req: &PrepareRequest, rate: u32) -> Option<Self> {
        let mut dec = match AudioDecoder::open(&req.path, Some(req.stream), rate, CHANNELS as u16) {
            Ok(dec) => dec,
            Err(err) => {
                log::warn!("audio {}: {err:#}", req.name);
                return None;
            }
        };
        if let Err(e) = dec.seek(req.at) {
            log::warn!("{e:#}");
            return None;
        }
        let mut reader = ClipReader::new(dec, (req.path.clone(), req.stream), matches!(req.key, ReaderKey::Ramp(..)));
        if reader.chain.is_some() {
            reader.apply_mode(req.speed, req.keep_pitch, rate);
        } else {
            reader.set_speed(req.speed, req.keep_pitch, rate);
        }
        reader.restart(req.at);
        reader.next = Some(req.at);
        let preroll = (PREROLL_SECONDS * rate as f64) as usize * CHANNELS;
        reader.fill(preroll, rate);
        Some(reader)
    }

    fn new(dec: AudioDecoder, origin: (std::path::PathBuf, usize), chain: bool) -> Self {
        let chain = chain.then(|| Chain {
            history: VecDeque::new(),
            base: Time::ZERO,
            decoded: 0,
            pending: None,
            keep_pitch: true,
            spare: None,
        });
        Self { dec, chain, origin, next: None, buf: VecDeque::new(), eof: false, speed: Speed::NORMAL, stretch: None }
    }

    /// Follow the clip's speed settings (they change with edits, and from
    /// piece to piece of a ramp). A plain reader seeks on its next read; a
    /// chain reader switches at its next read (see [`Self::read`]).
    fn configure(&mut self, clip: &Clip, rate: u32) {
        if let Some(c) = &mut self.chain {
            let want = (clip.speed, clip.keep_pitch);
            c.pending = (want != (self.speed, c.keep_pitch)).then_some(want);
            return;
        }
        if self.set_speed(clip.speed, clip.keep_pitch, rate) {
            self.next = None;
        }
    }

    /// Returns whether anything changed (plain readers).
    fn set_speed(&mut self, speed: Speed, keep_pitch: bool, rate: u32) -> bool {
        let stretch = keep_pitch && !speed.is_normal();
        if speed == self.speed && stretch == self.stretch.is_some() {
            return false;
        }
        self.speed = speed;
        // Resampling covers the speed unless the stretcher does.
        self.dec.set_speed(if stretch { Speed::NORMAL.0 } else { speed.0 });
        self.stretch = stretch.then(|| Stretcher::new(rate, CHANNELS, speed.as_f64()));
        true
    }

    /// Chain readers: play at `speed` with the pitch kept or following it.
    /// The decoder always runs at 1×; the stretcher does both (reset).
    fn apply_mode(&mut self, speed: Speed, keep_pitch: bool, rate: u32) {
        let c = self.chain.as_mut().expect("chain reader");
        self.speed = speed;
        c.keep_pitch = keep_pitch;
        if speed.is_normal() {
            if let Some(s) = self.stretch.take() {
                c.spare = Some(s);
            }
            return;
        }
        let x = speed.as_f64();
        let pitch = if keep_pitch { 1.0 } else { x };
        let mut s = self.stretch.take().or_else(|| c.spare.take()).unwrap_or_else(|| Stretcher::new(rate, CHANNELS, x));
        s.retune(x, pitch);
        self.stretch = Some(s);
    }

    /// Seek the decoder to source time `at` and drop everything buffered.
    fn restart(&mut self, at: Time) {
        if let Err(e) = self.dec.seek(at) {
            log::warn!("{e:#}");
        }
        self.buf.clear();
        self.eof = false;
        if let Some(s) = &mut self.stretch {
            s.reset();
        }
        if let Some(c) = &mut self.chain {
            c.history.clear();
            c.base = at;
            c.decoded = 0;
        }
    }

    /// The next decoded chunk; a chain reader also keeps it in its history.
    fn next_input(dec: &mut AudioDecoder, chain: &mut Option<Chain>, rate: u32) -> Option<Vec<f32>> {
        let samples = match dec.next_chunk() {
            Ok(Some(c)) => c.samples,
            Ok(None) | Err(_) => return None,
        };
        if let Some(c) = chain {
            c.history.extend(samples.iter().copied());
            let cap = (HISTORY_SECONDS * rate as f64) as usize * CHANNELS;
            if c.history.len() > cap {
                c.history.drain(..c.history.len() - cap);
            }
            c.decoded += (samples.len() / CHANNELS) as u64;
        }
        Some(samples)
    }

    /// Decode until `buf` holds at least `samples` output samples (or the stream ends).
    fn fill(&mut self, samples: usize, rate: u32) {
        while self.buf.len() < samples {
            if let Some(s) = &mut self.stretch {
                let want = (samples - self.buf.len()).div_ceil(CHANNELS);
                if s.pull(&mut self.buf, want) > 0 {
                    continue;
                }
                if s.drained() {
                    return;
                }
                match Self::next_input(&mut self.dec, &mut self.chain, rate) {
                    Some(c) => s.push(&c, false),
                    None => s.push(&[], true),
                }
                continue;
            }
            if self.eof {
                return;
            }
            match Self::next_input(&mut self.dec, &mut self.chain, rate) {
                Some(c) => self.buf.extend(c),
                None => self.eof = true,
            }
        }
    }

    /// Chain readers, at a piece whose speed differs: carry on from source
    /// time `at` at the new speed without seeking (see the module docs).
    fn switch_in_place(&mut self, at: Time, mode: (Speed, bool), rate: u32) {
        let xf = (XFADE_SECONDS * rate as f64).round() as usize;
        // The old speed's output past the cut, to fade out of.
        self.fill(xf * CHANNELS, rate);
        let old: Vec<f32> = self.buf.iter().take(xf * CHANNELS).copied().collect();
        let c = self.chain.as_ref().expect("chain reader");
        let end = c.base + Time((c.decoded as i128 * TICKS_PER_SECOND as i128 / rate as i128) as i64);
        let back = ((end - at).0 as i128 * rate as i128 + TICKS_PER_SECOND as i128 / 2) / TICKS_PER_SECOND as i128;
        if at > end || back as usize * CHANNELS > c.history.len() {
            // Not in the kept input (a jump): an ordinary seek.
            self.apply_mode(mode.0, mode.1, rate);
            self.restart(at);
            return;
        }
        let replay: Vec<f32> = c.history.iter().skip(c.history.len() - back as usize * CHANNELS).copied().collect();
        self.apply_mode(mode.0, mode.1, rate);
        self.buf.clear();
        match &mut self.stretch {
            Some(s) => s.push(&replay, false),
            None => self.buf.extend(replay),
        }
        self.fill(xf * CHANNELS, rate);
        let n = (old.len() / CHANNELS).min(self.buf.len() / CHANNELS);
        for i in 0..n {
            let w = (i as f32 + 0.5) / n as f32;
            for ch in 0..CHANNELS {
                let j = i * CHANNELS + ch;
                self.buf[j] = old[j] * (1.0 - w) + self.buf[j] * w;
            }
        }
    }

    /// Write `frames` output frames starting at source time `at` into `out`
    /// (zero-filled past the end). They cover `frames × speed` of source.
    fn read(&mut self, at: Time, frames: usize, rate: u32, out: &mut [f32]) {
        let tolerance = Time(2 * TICKS_PER_SECOND / 1000);
        let aligned = self.next.is_some_and(|next| (at - next).0.abs() <= tolerance.0);
        match self.chain.as_mut().and_then(|c| c.pending.take()) {
            Some(mode) if aligned => self.switch_in_place(at, mode, rate),
            Some(mode) => {
                self.apply_mode(mode.0, mode.1, rate);
                self.restart(at);
            }
            None if !aligned => self.restart(at),
            None => {}
        }
        self.fill(frames * CHANNELS, rate);
        let n = (frames * CHANNELS).min(self.buf.len());
        for (o, s) in out.iter_mut().zip(self.buf.drain(..n)) {
            *o = s;
        }
        let played = Time(frames as i64 * TICKS_PER_SECOND / rate as i64);
        self.next = Some(at + self.speed.source_span(played));
    }
}

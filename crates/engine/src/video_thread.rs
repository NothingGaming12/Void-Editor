//! Timeline video worker: resolves the timeline to source frames, decodes
//! them, and answers scrub requests latest-wins.
//!
//! Scrubbing strategy (originals have long GOPs, so an exact seek can mean
//! decoding ~120 frames):
//! 1. Cache hit → send immediately.
//! 2. Target ahead of the decoder within the same stretch → keep decoding
//!    forward; a newer target that is still ahead *retargets* without
//!    restarting.
//! 3. Otherwise seek to the keyframe and send it at once as a preview.
//! 4. While decoding forward, send a preview frame every ~30 ms so the picture
//!    keeps moving during a fast drag, then the exact frame.
//!
//! Proxies:
//! - **Scrubbing** decodes the proxy when one is ready (every frame a
//!   keyframe, so seeks cost ~2 ms). Once the playhead rests for
//!   [`REFINE_DELAY`] on a proxy frame, the full-quality original replaces it.
//! - **Playback** decodes the *original* whenever it can sustain the timeline
//!   frame rate, so playback is full quality. The proxy is used only for
//!   sources that can't: "heavy" sources (`playback_risk` > 1) and sources
//!   whose measured decode cost stayed over budget even after the HW/SW
//!   decoder trial (`DecoderPolicy::too_slow`).
//!
//! Decoders and cached frames are keyed by (source, proxy?), so the two never
//! mix, and every frame carries a `proxy` flag for the UI indicator.
//!
//! Clip speed: timeline frame *n* shows source time `clip.source_time(n)`, so
//! playback steps the source by `speed` per frame (slow motion repeats source
//! frames; a speed-up decodes `speed` × as many). Decode cost scales with
//! speed, so clips faster than [`PROXY_SPEED`] play from the proxy when it's
//! ready. The measured [`DecoderPolicy`] describes a source at normal speed:
//! speed-changed clips don't feed its measurement, and the bitrate look-ahead
//! scales by speed only up to [`PROXY_SPEED`].
//!
//! Cuts: entering a clip means a keyframe seek plus decoding up to a GOP (119
//! frames for 1 s at 120 fps: 0.3–0.5 s on heavy footage), which nearly
//! drains the frame queue. So whenever the queue is full, playback *pre-rolls*
//! the next clip ([`Preroll`]): its decoder is opened, seeked and decoded up
//! to the entry frame a frame at a time, so the cut itself costs nothing. A
//! next clip from the same media gets its own decoder instance, swapped in at
//! the cut.

use crate::cache::FrameCache;
use crate::stats::DecodeStats;
use anyhow::Result;
use crossbeam_channel::{Receiver, SendTimeoutError, Sender, TryRecvError};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use void_core::{Project, Source, SourceId, Speed, Time, TrackId};
use void_media::{HwAccel, VideoDecoder, VideoFrame};

/// Decode forward instead of seeking when the target is at most this far ahead.
const FORWARD_WINDOW: Time = Time(3 * void_core::time::TICKS_PER_SECOND);
/// Interval between preview frames while decoding toward a scrub target.
const PREVIEW_INTERVAL: Duration = Duration::from_millis(30);
const MAX_OPEN_DECODERS: usize = 6;
/// Playback of an all-intra reversed render decodes forward instead of
/// seeking when the next picture is at most this many frames ahead.
const INTRA_STEP_FRAMES: i64 = 6;
/// Show the original instead of the proxy once the playhead rests this long.
const REFINE_DELAY: Duration = Duration::from_millis(120);
/// Playback frames per decoder-performance measurement.
const PERF_WINDOW: u32 = 120;
/// Switch decoders when decoding uses more than this share of the frame budget.
const PERF_THRESHOLD: f64 = 0.8;
/// If playback falls this many frames behind the clock, jump ahead…
const CATCHUP_FRAMES: i64 = 3;
/// …to this far past the clock, so the decoder can build a lead again.
const CATCHUP_LEAD: Time = Time(void_core::time::TICKS_PER_SECOND / 4);
const CACHE_BUDGET: usize = 1536 << 20;
/// Compressed bitrate above which a hardware decoder is predicted to fall
/// behind real time. Hardware decoders have a fixed bitstream throughput
/// (RX 9070 XT VAAPI: ~170–210 Mbit/s for H.264 and HEVC), and playback must
/// decode every source frame, so this is per second of source. Conservative:
/// the measured [`DecoderPolicy`] still catches slower hardware.
const HW_BITSTREAM_LIMIT: f64 = 150e6;
/// How far ahead of a clip entry its bitrate is checked against [`HW_BITSTREAM_LIMIT`].
const BITRATE_LOOKAHEAD: Time = Time(2 * void_core::time::TICKS_PER_SECOND);
/// Playback frames ignored after a clip entry before measuring.
const SEEK_WARMUP: u32 = 10;
/// Pre-roll the next clip when its cut is at most this far ahead.
const PREROLL_AHEAD: Time = Time(3 * void_core::time::TICKS_PER_SECOND);
/// Clips faster than this play from the proxy (when ready): decoding an
/// original at more than ~2× its frame rate outruns hardware decoders on
/// 1080p120 footage.
const PROXY_SPEED: f64 = 2.0;

pub(crate) enum VideoCmd {
    /// `play` has the ready reversed renders swapped in; `edited` still has
    /// the clips reversed (scrubbing them through the proxy).
    Project {
        play: Arc<Project>,
        edited: Arc<Project>,
    },
    /// Show the frame at timeline `time`; frames sent afterwards carry `generation`.
    Seek {
        time: Time,
        generation: u64,
    },
    /// Play from timeline `time`.
    Play {
        time: Time,
        generation: u64,
    },
    Pause,
    /// Ready proxies and whether to use them.
    Proxies {
        ready: HashMap<SourceId, PathBuf>,
        enabled: bool,
    },
}

/// Decoders and policies are per (source, proxy?).
type DecKey = (SourceId, bool);

/// What to decode for a source: its proxy or its original.
#[derive(Clone)]
struct Media {
    key: DecKey,
    path: PathBuf,
    name: String,
    fps: void_core::Rational,
}

/// A proxy frame was shown for an exact paused target; replace it with the original.
struct Refine {
    source: Source,
    t: Time,
    st: Time,
}

pub(crate) struct TaggedFrame {
    pub generation: u64,
    /// Timeline time this frame represents.
    pub time: Time,
    /// `None` = nothing on any video track here (black).
    pub frame: Option<Arc<VideoFrame>>,
}

/// The next clip's decoder, being positioned on its entry frame ahead of the
/// cut (see the module docs).
struct Preroll {
    clip: void_core::ClipId,
    key: DecKey,
    /// Source time of the entry frame.
    st: Time,
    /// Own decoder instance when the next clip uses the same media as the
    /// current one (whose decoder is busy); otherwise the shared one in
    /// `Worker::decoders` is positioned.
    own: Option<OpenDecoder>,
    /// Seeked to the entry frame's keyframe (or found decoding forward reaches it).
    positioned: bool,
    /// The entry frame is decoded.
    done: bool,
}

struct OpenDecoder {
    dec: VideoDecoder,
    last_used: Instant,
    /// The last frame we copied out of this decoder (to repeat without re-decoding).
    last_frame: Option<Arc<VideoFrame>>,
    /// Rolling playback decode cost: (frames, total µs, lowest queue depth seen).
    perf: (u32, u64, usize),
    /// Playback frames to ignore before measuring (start-up seek, queue fill).
    warmup: u32,
}

/// Per-source decoder choice, kept across decoder eviction.
///
/// Hardware decoders have a fixed bitstream throughput (RX 9070 XT H.264:
/// ~170–210 Mbit/s), so very high bitrate sources can't keep up in hardware
/// while a 16-thread software decoder can. Playback measures the real cost:
/// if hardware exceeds [`PERF_THRESHOLD`] of the frame budget we try software,
/// measure again, and keep whichever is faster.
///
/// Cuts can land straight in a section hardware can't sustain (OBS quality
/// based rate control spikes past 300 Mbit/s), where measuring first would
/// show late frames for seconds. So on clip entry, and once per second while
/// playing, the next [`BITRATE_LOOKAHEAD`] is checked against
/// [`HW_BITSTREAM_LIMIT`] from the container index, and the source moves to
/// software before the heavy stretch is decoded.
#[derive(Copy, Clone, Debug)]
struct DecoderPolicy {
    accel: HwAccel,
    /// Mean µs per playback frame measured with hardware, when it fell behind.
    hw_cost: Option<f64>,
    /// Decision made; stop re-evaluating HW vs SW.
    settled: bool,
    /// Even the faster decoder can't sustain playback from this source; play
    /// from its proxy (when ready).
    too_slow: bool,
}

struct Worker {
    /// The video track this worker produces frames for (one worker per
    /// track; the player composites them).
    track: TrackId,
    /// Which of the track's two sub-lanes (see [`crate::only_track`]).
    sub: usize,
    project: Arc<Project>,
    /// The same layer with reversed clips still reversed: scrubbing them
    /// goes through the proxy, whose exact seeks are cheap, not through the
    /// render (see [`Worker::scrub_project_at`]).
    scrub_project: Arc<Project>,
    /// The whole timeline's length (this worker's project only holds its own
    /// track, but must play gaps to the end like every other layer).
    duration: Time,
    accel: HwAccel,
    decoders: HashMap<DecKey, OpenDecoder>,
    policy: HashMap<DecKey, DecoderPolicy>,
    cache: FrameCache,
    proxies: HashMap<SourceId, PathBuf>,
    use_proxies: bool,
    cmds: Receiver<VideoCmd>,
    out: Sender<TaggedFrame>,
    notify: Box<dyn Fn() + Send>,
    stats: Arc<DecodeStats>,
    generation: u64,
    playing: bool,
    /// Next timeline frame index to produce while playing.
    play_frame: i64,
    /// Clip of the last playback frame (to spot clip entries).
    play_clip: Option<void_core::ClipId>,
    preroll: Option<Preroll>,
    pending_seek: Option<Time>,
    /// Decoded still images (one frame each, shown for the whole clip).
    stills: HashMap<SourceId, (PathBuf, Arc<VideoFrame>)>,
}

pub(crate) fn run(
    track: TrackId,
    sub: usize,
    accel: HwAccel,
    cmds: Receiver<VideoCmd>,
    out: Sender<TaggedFrame>,
    stats: Arc<DecodeStats>,
    notify: impl Fn() + Send + 'static,
) {
    let mut w = Worker {
        track,
        sub,
        project: Arc::new(Project::default()),
        scrub_project: Arc::new(Project::default()),
        duration: Time::ZERO,
        accel,
        decoders: HashMap::new(),
        policy: HashMap::new(),
        cache: FrameCache::new(CACHE_BUDGET),
        proxies: HashMap::new(),
        use_proxies: true,
        cmds,
        out,
        notify: Box::new(notify),
        stats,
        generation: 0,
        playing: false,
        play_frame: 0,
        play_clip: None,
        preroll: None,
        pending_seek: None,
        stills: HashMap::new(),
    };
    w.run();
}

impl Worker {
    fn run(&mut self) {
        loop {
            loop {
                match self.cmds.try_recv() {
                    Ok(cmd) => self.apply(cmd),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            if let Some(t) = self.pending_seek.take() {
                match self.scrub_to(t) {
                    Ok(Some(refine)) if self.pending_seek.is_none() && !self.playing => {
                        if let Err(e) = self.refine(refine) {
                            log::warn!("original frame for {t}: {e:#}");
                        }
                    }
                    Ok(_) => {}
                    Err(e) => log::warn!("scrub to {t}: {e:#}"),
                }
                continue;
            }
            if self.playing {
                if let Err(e) = self.play_step() {
                    log::warn!("playback: {e:#}");
                    self.playing = false;
                }
                continue;
            }
            match self.cmds.recv() {
                Ok(cmd) => self.apply(cmd),
                Err(_) => return,
            }
        }
    }

    fn apply(&mut self, cmd: VideoCmd) {
        match cmd {
            VideoCmd::Project { play: p, edited } => {
                // Drop decoders for sources that no longer exist.
                self.decoders.retain(|k, _| p.source(k.0).is_some());
                self.stills.retain(|id, (path, _)| p.source(*id).is_some_and(|s| s.path == *path));
                // Clips may have moved; plan the next cut again.
                self.preroll = None;
                self.duration = p.duration();
                self.scrub_project = crate::only_track(crate::without_offline(edited), self.track, self.sub);
                self.project = crate::only_track(crate::without_offline(p), self.track, self.sub);
            }
            VideoCmd::Seek { time, generation } => {
                self.generation = generation;
                self.pending_seek = Some(time);
                self.playing = false;
            }
            VideoCmd::Play { time, generation } => {
                for d in self.decoders.values_mut() {
                    d.warmup = PERF_WINDOW;
                    d.perf = (0, 0, usize::MAX);
                }
                self.generation = generation;
                self.pending_seek = None;
                self.playing = true;
                self.play_clip = None;
                self.preroll = None;
                self.play_frame = time.to_frame(self.project.frame_rate);
            }
            VideoCmd::Pause => self.playing = false,
            VideoCmd::Proxies { ready, enabled } => {
                // Drop decoders whose proxy/original choice changed.
                let changed: Vec<SourceId> = self
                    .decoders
                    .keys()
                    .map(|k| k.0)
                    .filter(|id| {
                        (enabled && ready.contains_key(id)) != (self.use_proxies && self.proxies.contains_key(id))
                    })
                    .collect();
                self.decoders.retain(|k, _| !(k.1 && changed.contains(&k.0)));
                self.preroll = None;
                self.proxies = ready;
                self.use_proxies = enabled;
            }
        }
    }

    /// The project to scrub `t` in. A reversed clip with a ready render is a
    /// forward clip of the render in `project`, but a random access into the
    /// render costs a full intra frame decode (~10-35 ms at 1080p120, and
    /// scrubbing is all random access). With a proxy ready, the reversed clip
    /// is scrubbed through the proxy instead, like any other clip (a ~2 ms
    /// exact seek per frame, then the original at rest).
    fn scrub_project_at(&self, t: Time) -> Arc<Project> {
        match self.scrub_project.top_video_at(t) {
            Some(h) if h.clip.reverse && self.use_proxies && self.proxies.contains_key(&h.source.id) => {
                self.scrub_project.clone()
            }
            _ => self.project.clone(),
        }
    }

    /// The proxy (if ready and enabled, and `original` isn't forced) or the original.
    /// The decoded picture of a still-image source (decoded once).
    fn still(&mut self, source: &Source) -> Result<Arc<VideoFrame>> {
        if let Some((path, f)) = self.stills.get(&source.id)
            && *path == source.path
        {
            return Ok(f.clone());
        }
        let frame = Arc::new(crate::decode_still(&source.path)?);
        self.stills.insert(source.id, (source.path.clone(), frame.clone()));
        Ok(frame)
    }

    fn media(&self, source: &Source, original: bool) -> Media {
        let fps = source.video.as_ref().map(|v| v.frame_rate).unwrap_or(self.project.frame_rate);
        match self.proxies.get(&source.id).filter(|_| self.use_proxies && !original) {
            Some(p) => Media { key: (source.id, true), path: p.clone(), name: format!("{} (proxy)", source.name), fps },
            None => Media { key: (source.id, false), path: source.path.clone(), name: source.name.clone(), fps },
        }
    }

    /// What playback decodes for `source` played at `speed`: the original if
    /// it can sustain real time, else the proxy (when ready). See the module docs.
    fn playback_media(&self, source: &Source, speed: Speed) -> Media {
        let heavy = source
            .video
            .as_ref()
            .is_some_and(|v| crate::playback_risk(&v.codec, v.bit_rate, v.frame_rate.as_f64()) > 1.0);
        let too_slow = self.policy.get(&(source.id, false)).is_some_and(|p| p.too_slow);
        let fast = speed.as_f64() > PROXY_SPEED;
        self.media(source, !(heavy || too_slow || fast))
    }

    /// What playback decodes for `hit`, and the source time it wants.
    ///
    /// A clip still *reversed* here has no render yet ([`crate::reverse`]; a
    /// ready one was swapped for a forward clip of its render). Decoding
    /// backwards from a long-GOP original is hopeless, so meanwhile the clip
    /// plays from the proxy when there is one (every frame a keyframe, an exact
    /// seek per frame) and otherwise holds its first picture.
    fn playback_target(&self, hit: &void_core::VideoHit<'_>) -> (Media, Time) {
        if !hit.clip.reverse {
            return (self.playback_media(hit.source, self.project.play_speed(hit.clip)), hit.source_time);
        }
        let media = self.media(hit.source, false);
        let st = if media.key.1 { hit.source_time } else { hit.source.held(hit.clip.source_time(hit.clip.start)) };
        (media, st)
    }

    /// Why playback uses what it uses (for the stats overlay).
    fn playback_reason(&self, source: &Source, speed: Speed, media: &Media) -> String {
        if media.key.1 {
            let heavy = source
                .video
                .as_ref()
                .is_some_and(|v| crate::playback_risk(&v.codec, v.bit_rate, v.frame_rate.as_f64()) > 1.0);
            let why = if heavy {
                "heavy source".to_string()
            } else if speed.as_f64() > PROXY_SPEED {
                format!("{} speed", speed.label())
            } else {
                "original too slow".to_string()
            };
            return format!("proxy ({why})");
        }
        let dec = self.decoders.get(&media.key).map(|d| &d.dec);
        let accel = dec.map(|d| d.accel()).unwrap_or(self.accel);
        let how = if accel == HwAccel::Software { "software decode" } else { "hardware decode" };
        // The decoder that really runs ("VAAPI av1", "software libdav1d").
        let how = match dec {
            Some(d) => format!("{how}: {}", d.decoder_label()),
            None => how.to_string(),
        };
        if crate::reverse::is_synthetic(source.id) {
            return format!("reversed render ({how})");
        }
        let note = if self.proxies.contains_key(&source.id) || !self.use_proxies { "" } else { ", no proxy yet" };
        format!("original ({how}{note})")
    }

    /// Send a frame, waiting for room but giving up if a command arrives.
    fn send(&mut self, frame: TaggedFrame) -> bool {
        let mut frame = frame;
        loop {
            match self.out.send_timeout(frame, Duration::from_millis(4)) {
                Ok(()) => {
                    (self.notify)();
                    return true;
                }
                Err(SendTimeoutError::Timeout(f)) => {
                    if !self.cmds.is_empty() {
                        return false;
                    }
                    frame = f;
                }
                Err(SendTimeoutError::Disconnected(_)) => return false,
            }
        }
    }

    /// The decoder to open for `media`: the measured choice if there is one.
    /// Reversed renders are all-intra, which software decodes several times
    /// faster than the GPU's fixed-function decoder (~900 against ~120 fps at
    /// 1080p), so they start there instead of waiting for the trial.
    fn initial_accel(&self, media: &Media) -> HwAccel {
        let default = if crate::reverse::is_synthetic(media.key.0) { HwAccel::Software } else { self.accel };
        self.policy.get(&media.key).map_or(default, |p| p.accel)
    }

    fn decoder(&mut self, media: &Media) -> Result<&mut OpenDecoder> {
        if !self.decoders.contains_key(&media.key) {
            if self.decoders.len() >= MAX_OPEN_DECODERS {
                let oldest = *self.decoders.iter().min_by_key(|(_, d)| d.last_used).unwrap().0;
                self.decoders.remove(&oldest);
            }
            let accel = self.initial_accel(media);
            let dec = VideoDecoder::open(&media.path, accel)?;
            log::info!("opened {} ({:?})", media.name, dec.accel());
            self.decoders.insert(
                media.key,
                OpenDecoder {
                    dec,
                    last_used: Instant::now(),
                    last_frame: None,
                    perf: (0, 0, usize::MAX),
                    warmup: PERF_WINDOW,
                },
            );
        }
        let d = self.decoders.get_mut(&media.key).unwrap();
        d.last_used = Instant::now();
        Ok(d)
    }

    /// Produce the next playback frame.
    fn play_step(&mut self) -> Result<()> {
        let fps = self.project.frame_rate;
        let t = Time::from_frame(self.play_frame, fps);
        if t >= self.duration {
            self.playing = false;
            return Ok(());
        }
        // Fallen behind the clock (decoder too slow for a stretch)? Showing every
        // frame late would make video drift ever further behind the audio, so
        // jump ahead and resync instead.
        let clock = Time(self.stats.clock.load(std::sync::atomic::Ordering::Relaxed));
        if clock - t > Time::from_frame(CATCHUP_FRAMES, fps) {
            // Land on the next keyframe past clock + lead: resuming there costs
            // one decode, while resuming mid-GOP means re-decoding up to a GOP
            // of frames and falling behind again (heavy originals while their
            // proxy is still building).
            let mut target = clock + CATCHUP_LEAD;
            let project = self.project.clone();
            if let Some(hit) = project.top_video_at(target).filter(|h| !is_still(h.source) && !h.clip.reverse) {
                let media = self.media(hit.source, false);
                if let Ok(d) = self.decoder(&media)
                    && let Some(k) = d.dec.keyframe_at_or_after(hit.source_time)
                {
                    let at = hit.clip.timeline_time(k);
                    if at < hit.clip.end() {
                        target = at;
                    }
                }
            }
            self.play_frame = target.to_frame(fps);
            self.stats.catchups.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            log::warn!("playback {:.0} ms behind the clock; skipping ahead", (clock - t).as_seconds() * 1000.0);
            return Ok(());
        }
        let project = self.project.clone();
        let hit = project.top_video_at(t);
        let clip = hit.as_ref().map(|h| h.clip.id);
        let entering = clip != self.play_clip;
        // A cut between two pieces of a speed ramp carries on in the same
        // stretch of the same source: the decoder just keeps going, so it is
        // not a clip entry (no measurement restart, no entry bitrate check).
        let continuing = entering
            && match (self.play_clip.and_then(|id| project.clip(id)), &hit) {
                (Some((_, prev)), Some(h)) => Project::continues(prev, h.clip),
                _ => false,
            };
        // Check the bitrate ahead on clip entry, and once per second while
        // playing (a long clip can run into a heavy stretch).
        let per_second = (fps.as_f64().round() as i64).max(1);
        if entering {
            self.play_clip = clip;
            // Take over the pre-rolled decoder, if it was for this clip (a
            // pre-roll for a later cut stays: ramp pieces pass on the way).
            if self.preroll.as_ref().is_some_and(|p| Some(p.clip) == clip)
                && let Some(own) = self.preroll.take().and_then(|p| p.own.map(|o| (p.key, o)))
            {
                self.decoders.insert(own.0, own.1);
            }
        }
        if let Some(hit) = &hit
            && !hit.clip.reverse
            && ((entering && !continuing) || self.play_frame % per_second == 0)
        {
            self.check_bitrate(hit.source, project.play_speed(hit.clip), hit.source_time, hit.clip.end() - t, true)?;
        }
        if entering {
            if let Some(hit) = hit.as_ref().filter(|h| !h.clip.reverse && !continuing) {
                // Measure the new clip on its own (cuts can move between very
                // different bitrates), minus its entry seek. Not on catch-up
                // seeks: those must not keep restarting the measurement.
                let key = self.playback_media(hit.source, project.play_speed(hit.clip)).key;
                if let Some(d) = self.decoders.get_mut(&key) {
                    d.perf = (0, 0, usize::MAX);
                    d.warmup = d.warmup.max(SEEK_WARMUP);
                }
            }
        } else if self.out.len() + 1 >= self.out.capacity().unwrap_or(32) {
            // The queue is full: spend the time preparing the next cut.
            match self.preroll_step(t) {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(e) => {
                    // Not fatal: the cut just costs its usual seek.
                    log::warn!("pre-roll: {e:#}");
                    if let Some(p) = &mut self.preroll {
                        p.done = true;
                    }
                }
            }
        }
        let start = Instant::now();
        let frame = self.frame_at(t)?;
        let budget = Time::from_frame(1, fps).as_seconds() * 1e6;
        let us = start.elapsed().as_micros() as u64;
        self.stats.record_play(us, budget as u64);
        if let Some(hit) = project.top_video_at(t) {
            let speed = project.play_speed(hit.clip);
            let media = self.playback_media(hit.source, speed);
            // The policy describes the source at normal speed.
            if hit.clip.speed.is_normal() && speed.is_normal() && !hit.clip.reverse {
                self.adapt_decoder(&media, us, budget)?;
            }
            let reason = if hit.clip.reverse {
                let (m, _) = self.playback_target(&hit);
                format!("reverse preparing ({})", if m.key.1 { "proxy" } else { "holding the first picture" })
            } else {
                self.playback_reason(hit.source, speed, &media)
            };
            let mut cur = self.stats.source.lock();
            if *cur != reason {
                *cur = reason;
            }
        }
        if self.send(TaggedFrame { generation: self.generation, time: t, frame }) {
            self.play_frame += 1;
        }
        Ok(())
    }

    /// On clip entry (or its pre-roll), and once per second of playback: if hardware is predicted to fall
    /// behind on the next stretch of `source` (see [`HW_BITSTREAM_LIMIT`]),
    /// switch the source to software before decoding it, instead of measuring
    /// late frames first. `reopen` replaces the shared decoder now; the
    /// pre-roll of a cut within the same media passes `false`, because the
    /// current clip is still playing from it.
    fn check_bitrate(
        &mut self,
        source: &Source,
        speed: Speed,
        source_time: Time,
        remaining: Time,
        reopen: bool,
    ) -> Result<()> {
        if is_still(source) {
            return Ok(());
        }
        let media = self.playback_media(source, speed);
        if media.key.1 || std::env::var_os("VOID_NO_ADAPT").is_some() {
            return Ok(());
        }
        let policy = self.policy.get(&media.key).copied();
        if policy.is_some_and(|p| p.accel == HwAccel::Software) {
            // Decided earlier (e.g. by a pre-roll that couldn't reopen the
            // shared decoder): make sure the decoder follows.
            if reopen && self.decoders.get(&media.key).is_some_and(|d| d.dec.accel() != HwAccel::Software) {
                let last_frame = self.decoders.remove(&media.key).and_then(|d| d.last_frame);
                self.decoder(&media)?.last_frame = last_frame;
            }
            return Ok(());
        }
        // Only an undecided hardware choice; a measured decision stands.
        if self.accel == HwAccel::Software || policy.is_some_and(|p| p.settled) {
            return Ok(());
        }
        // Playing at speed s decodes s seconds of source per second. Faster
        // than PROXY_SPEED without a proxy, catch-up copes; switching the
        // whole source to software for it would outlive the clip.
        let factor = speed.as_f64().min(PROXY_SPEED);
        let span = speed.source_span(remaining.min(BITRATE_LOOKAHEAD));
        let Some(bitrate) = self.decoder(&media)?.dec.bitrate_between(source_time, span) else { return Ok(()) };
        let bitrate = bitrate * factor;
        if bitrate <= HW_BITSTREAM_LIMIT {
            return Ok(());
        }
        log::warn!(
            "{}: next {:.1} s of source needs {:.0} Mbit/s at {}, over the ~{:.0} Mbit/s hardware decoders sustain; \
             using software",
            media.name,
            span.as_seconds(),
            bitrate / 1e6,
            speed.label(),
            HW_BITSTREAM_LIMIT / 1e6
        );
        self.stats.decoder_switches.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.policy.insert(
            media.key,
            DecoderPolicy { accel: HwAccel::Software, hw_cost: None, settled: true, too_slow: false },
        );
        // A pre-roll on its own hardware instance of this media starts over.
        if self.preroll.as_ref().is_some_and(|p| p.key == media.key && p.own.is_some()) {
            self.preroll = None;
        }
        if reopen {
            let last_frame = self.decoders.remove(&media.key).and_then(|d| d.last_frame);
            self.decoder(&media)?.last_frame = last_frame;
        }
        Ok(())
    }

    /// The next cut within [`PREROLL_AHEAD`] of `t`: the first frame time
    /// where a different clip is on top, with that clip. Cuts between the
    /// pieces of a speed ramp ([`Project::continues`]) are not cuts here: the
    /// decoder playing the ramp carries on through them.
    fn next_cut(&self, t: Time) -> Option<(Time, void_core::ClipId)> {
        let fps = self.project.frame_rate;
        let mut current = self.project.top_video_at(t).map(|h| h.clip);
        let mut edges: Vec<Time> = self
            .project
            .tracks_of(void_core::TrackKind::Video)
            .flat_map(|tr| tr.clips.iter())
            .flat_map(|c| [c.start, c.end()])
            .filter(|&e| e > t && e <= t + PREROLL_AHEAD)
            .collect();
        edges.sort();
        edges.dedup();
        for e in edges {
            // First timeline frame at or after the edge.
            let mut frame = e.to_frame(fps);
            if Time::from_frame(frame, fps) < e {
                frame += 1;
            }
            let at = Time::from_frame(frame, fps);
            let Some(hit) = self.project.top_video_at(at) else { continue };
            match current {
                Some(c) if c.id == hit.clip.id => {}
                Some(c) if Project::continues(c, hit.clip) => current = Some(hit.clip),
                _ => return Some((at, hit.clip.id)),
            }
        }
        None
    }

    /// One step of pre-rolling the next clip (open, seek, or decode one
    /// frame). Returns false when there is nothing to do.
    fn preroll_step(&mut self, t: Time) -> Result<bool> {
        let Some((at, clip_id)) = self.next_cut(t) else { return Ok(false) };
        let project = self.project.clone();
        let Some(next) = project.top_video_at(at) else { return Ok(false) };
        if is_still(next.source) {
            self.still(next.source)?; // decode it ahead of the cut
            return Ok(false);
        }
        if next.clip.reverse {
            return Ok(false); // not rendered yet: nothing to position
        }
        let current_key =
            project.top_video_at(t).map(|h| self.playback_media(h.source, project.play_speed(h.clip)).key);
        if self.preroll.as_ref().is_none_or(|p| p.clip != clip_id) {
            let media = self.playback_media(next.source, project.play_speed(next.clip));
            // Recorded first, so a failure below marks it done instead of
            // being retried every step.
            self.preroll = Some(Preroll {
                clip: clip_id,
                key: media.key,
                st: next.source_time,
                own: None,
                positioned: false,
                done: false,
            });
            // A different media's shared decoder is idle and may be reopened.
            let same_media = Some(media.key) == current_key;
            let speed = project.play_speed(next.clip);
            self.check_bitrate(next.source, speed, next.source_time, next.clip.end() - at, !same_media)?;
            if same_media {
                let accel = self.initial_accel(&media);
                let dec = VideoDecoder::open(&media.path, accel)?;
                log::info!("opened {} ({:?}) to pre-roll a cut", media.name, dec.accel());
                self.preroll.as_mut().unwrap().own = Some(OpenDecoder {
                    dec,
                    last_used: Instant::now(),
                    last_frame: None,
                    perf: (0, 0, usize::MAX),
                    warmup: PERF_WINDOW,
                });
            }
            return Ok(true);
        }
        let p = self.preroll.as_mut().unwrap();
        if p.done {
            return Ok(false);
        }
        let (st, is_proxy, positioned) = (p.st, p.key.1, p.positioned);
        p.positioned = true;
        let d = match &mut p.own {
            Some(d) => d,
            None => {
                let media = self.playback_media(next.source, project.play_speed(next.clip));
                self.decoder(&media)?
            }
        };
        if d.dec.current_covers(st) && d.last_frame.is_some() {
            self.preroll.as_mut().unwrap().done = true;
            return Ok(true);
        }
        if !positioned && !d.dec.can_decode_forward_to(st, FORWARD_WINDOW) {
            d.dec.seek_keyframe(st)?;
            return Ok(true);
        }
        let done = match d.dec.next_frame()? {
            Some(f) if d.dec.current_covers(st) || f.time > st => {
                d.last_frame = Some(tagged(d.dec.take_frame(f)?, is_proxy));
                true
            }
            Some(_) => false,
            None => true,
        };
        self.preroll.as_mut().unwrap().done = done;
        Ok(true)
    }

    /// Re-evaluate the decoder choice for `source` from playback cost.
    fn adapt_decoder(&mut self, media: &Media, us: u64, budget_us: f64) -> Result<()> {
        let policy = *self.policy.entry(media.key).or_insert(DecoderPolicy {
            accel: self.accel,
            hw_cost: None,
            settled: false,
            too_slow: false,
        });
        let Some(d) = self.decoders.get_mut(&media.key) else { return Ok(()) };
        // VOID_NO_ADAPT=1 pins the initial choice (diagnostics/benchmarks).
        if policy.too_slow || (policy.settled && media.key.1) || std::env::var_os("VOID_NO_ADAPT").is_some() {
            return Ok(());
        }
        if d.warmup > 0 {
            d.warmup -= 1;
            return Ok(());
        }
        d.perf.0 += 1;
        d.perf.1 += us;
        d.perf.2 = d.perf.2.min(self.out.len());
        if d.perf.0 < PERF_WINDOW {
            return Ok(());
        }
        let mean = d.perf.1 as f64 / d.perf.0 as f64;
        // Only act when playback is really losing ground: the queue ahead of
        // the screen dropped below half.
        let falling_behind = d.perf.2 < self.out.capacity().unwrap_or(32) / 2;
        d.perf = (0, 0, usize::MAX);
        // Once HW/SW is settled, only watch for "even the faster decoder can't
        // keep up" (then playback moves to the proxy).
        if policy.settled {
            if !media.key.1 && falling_behind && mean > PERF_THRESHOLD * budget_us {
                log::warn!(
                    "{}: original can't keep up ({:.1} ms/frame); playing from proxy",
                    media.name,
                    mean / 1000.0
                );
                self.policy.insert(media.key, DecoderPolicy { too_slow: true, ..policy });
            }
            return Ok(());
        }
        let next = match (d.dec.accel(), policy.hw_cost) {
            // Hardware falling behind: try software.
            (accel, _) if accel != HwAccel::Software && falling_behind && mean > PERF_THRESHOLD * budget_us => {
                log::warn!(
                    "{}: hardware decode {:.1} ms/frame exceeds {:.0}% of the {:.1} ms budget; trying software",
                    media.name,
                    mean / 1000.0,
                    PERF_THRESHOLD * 100.0,
                    budget_us / 1000.0
                );
                Some(DecoderPolicy { accel: HwAccel::Software, hw_cost: Some(mean), settled: false, too_slow: false })
            }
            // Software trial finished: keep the faster one.
            (HwAccel::Software, Some(hw)) => {
                let keep_sw = mean < hw;
                log::warn!(
                    "{}: software {:.1} ms/frame vs hardware {:.1} ms/frame; using {}",
                    media.name,
                    mean / 1000.0,
                    hw / 1000.0,
                    if keep_sw { "software" } else { "hardware" }
                );
                self.stats.decoder_switches.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let best = mean.min(hw);
                let too_slow = !media.key.1 && best > PERF_THRESHOLD * budget_us;
                if too_slow {
                    log::warn!(
                        "{}: original too slow for real time with either decoder; playing from proxy",
                        media.name
                    );
                }
                Some(DecoderPolicy {
                    accel: if keep_sw { HwAccel::Software } else { self.accel },
                    hw_cost: Some(hw),
                    settled: true,
                    too_slow,
                })
            }
            _ => None,
        };
        let Some(next) = next else { return Ok(()) };
        self.policy.insert(media.key, next);
        if next.accel != d.dec.accel() && !next.too_slow {
            // Reopen; the next frame request seeks the new decoder into place.
            let last_frame = d.last_frame.take();
            let dec = VideoDecoder::open(&media.path, next.accel)?;
            self.decoders.insert(
                media.key,
                OpenDecoder {
                    dec,
                    last_used: Instant::now(),
                    last_frame,
                    perf: (0, 0, usize::MAX),
                    warmup: PERF_WINDOW,
                },
            );
        }
        Ok(())
    }

    /// The source frame shown at timeline `t` (playback path: no caching).
    fn frame_at(&mut self, t: Time) -> Result<Option<Arc<VideoFrame>>> {
        let project = self.project.clone();
        let Some(hit) = project.top_video_at(t) else { return Ok(None) };
        if is_still(hit.source) {
            return self.still(hit.source).map(Some);
        }
        let (media, st) = self.playback_target(&hit);
        let key = (media.key.0, media.key.1, st.to_frame(media.fps));
        if let Some(f) = self.cache.get(key) {
            return Ok(Some(f));
        }
        let d = self.decoder(&media)?;
        if d.dec.current_covers(st)
            && let Some(f) = &d.last_frame
        {
            return Ok(Some(f.clone()));
        }
        // A reversed render is all-intra: a seek never skips work, but a
        // multi-threaded decoder only keeps up while it isn't flushed.
        let intra_step = crate::reverse::is_synthetic(media.key.0) && d.dec.is_just_ahead(st, INTRA_STEP_FRAMES);
        if !intra_step && !d.dec.can_decode_forward_to(st, FORWARD_WINDOW) {
            d.dec.seek_keyframe(st)?;
        }
        while let Some(f) = d.dec.next_frame()? {
            if d.dec.current_covers(st) || f.time > st {
                let frame = tagged(d.dec.take_frame(f)?, media.key.1);
                d.last_frame = Some(frame.clone());
                return Ok(Some(frame));
            }
        }
        Ok(d.last_frame.clone())
    }

    /// Paused seek / scrub: see the module docs. Returns a [`Refine`] when the
    /// exact frame shown came from a proxy.
    fn scrub_to(&mut self, mut t: Time) -> Result<Option<Refine>> {
        let project = self.scrub_project_at(t);
        let Some(hit) = project.top_video_at(t) else {
            self.send(TaggedFrame { generation: self.generation, time: t, frame: None });
            return Ok(None);
        };
        let source = hit.source.clone();
        if is_still(&source) {
            let frame = self.still(&source)?;
            self.send(TaggedFrame { generation: self.generation, time: t, frame: Some(frame) });
            return Ok(None);
        }
        let clip = hit.clip.clone();
        let media = self.media(&source, false);
        let (fps, (id, is_proxy)) = (media.fps, media.key);
        let mut st = hit.source_time;
        let refine = |t: Time, st: Time| is_proxy.then(|| Refine { source: source.clone(), t, st });

        if let Some(f) = self.cache.get((id, is_proxy, st.to_frame(fps))) {
            self.stats.cache_hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.send(TaggedFrame { generation: self.generation, time: t, frame: Some(f) });
            return Ok(refine(t, st));
        }

        // Nearest cached frame first (within half a second), refined below.
        let half_second = (fps.num / fps.den / 2).max(1);
        if let Some((n, f)) = self.cache.nearest((id, is_proxy, st.to_frame(fps)), half_second) {
            let time = clip.timeline_time(Time::from_frame(n, fps));
            self.send(TaggedFrame { generation: self.generation, time, frame: Some(f) });
        }

        let d = self.decoder(&media)?;
        let forward = d.dec.can_decode_forward_to(st, FORWARD_WINDOW);
        if d.dec.current_covers(st)
            && let Some(f) = d.last_frame.clone()
        {
            self.send(TaggedFrame { generation: self.generation, time: t, frame: Some(f) });
            return Ok(refine(t, st));
        }
        // After a keyframe seek, the first decoded frame is shown immediately.
        let mut preview_due = !forward;
        if !forward {
            d.dec.seek_keyframe(st)?;
        }
        let mut last_preview = Instant::now();

        loop {
            let d = self.decoders.get_mut(&media.key).unwrap();
            let Some(f) = d.dec.next_frame()? else {
                // End of stream: show the last frame we have.
                if let Some(frame) = d.last_frame.clone() {
                    self.send(TaggedFrame { generation: self.generation, time: t, frame: Some(frame) });
                }
                return Ok(None);
            };
            let exact = d.dec.current_covers(st) || f.time > st;
            if exact || preview_due || last_preview.elapsed() >= PREVIEW_INTERVAL {
                let frame = tagged(d.dec.take_frame(f)?, is_proxy);
                d.last_frame = Some(frame.clone());
                self.cache.put((id, is_proxy, f.time.to_frame(fps)), frame.clone());
                self.stats.cache_frames.store(self.cache.len() as u64, std::sync::atomic::Ordering::Relaxed);
                self.stats.cache_bytes.store(self.cache.bytes() as u64, std::sync::atomic::Ordering::Relaxed);
                let shown_at = clip.timeline_time(f.time);
                let generation = self.generation;
                let sent =
                    self.send(TaggedFrame { generation, time: if exact { t } else { shown_at }, frame: Some(frame) });
                if exact {
                    return Ok(if sent { refine(t, st) } else { None });
                }
                if !sent {
                    return Ok(None);
                }
                preview_due = false;
                last_preview = Instant::now();
            }

            // Retarget on newer scrub requests reachable by decoding forward
            // (same source, ahead, no keyframe in between); otherwise re-seek.
            loop {
                match self.cmds.try_recv() {
                    Ok(VideoCmd::Seek { time, generation }) => {
                        self.generation = generation;
                        let d = &self.decoders[&media.key].dec;
                        let retarget = project.top_video_at(time).filter(|h| {
                            h.source.id == source.id && d.can_decode_forward_to(h.source_time, FORWARD_WINDOW)
                        });
                        match retarget {
                            Some(h) => {
                                t = time;
                                st = h.source_time;
                            }
                            None => {
                                self.pending_seek = Some(time);
                                return Ok(None);
                            }
                        }
                    }
                    Ok(cmd) => {
                        self.apply(cmd);
                        if self.playing || self.pending_seek.is_some() {
                            return Ok(None);
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    }

    /// The playhead rests on a proxy frame: after [`REFINE_DELAY`] without new
    /// commands, show the original frame at full quality.
    fn refine(&mut self, r: Refine) -> Result<()> {
        match self.cmds.recv_timeout(REFINE_DELAY) {
            Ok(cmd) => {
                self.apply(cmd);
                return Ok(());
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return Ok(()),
        }
        let media = self.media(&r.source, true);
        let key = (media.key.0, false, r.st.to_frame(media.fps));
        let frame = match self.cache.get(key) {
            Some(f) => f,
            None => {
                let cmds = self.cmds.clone();
                let d = self.decoder(&media)?;
                if !d.dec.can_decode_forward_to(r.st, FORWARD_WINDOW) {
                    d.dec.seek_keyframe(r.st)?;
                }
                // Interruptible: decoding an exact frame of a heavy original can
                // take seconds (long GOP), and a new scrub must not wait for it.
                let mut found = None;
                while let Some(f) = d.dec.next_frame()? {
                    if d.dec.current_covers(r.st) || f.time > r.st {
                        found = Some(f);
                        break;
                    }
                    if !cmds.is_empty() {
                        return Ok(());
                    }
                }
                let Some(f) = found else { return Ok(()) };
                let frame = tagged(d.dec.take_frame(f)?, false);
                d.last_frame = Some(frame.clone());
                self.cache.put(key, frame.clone());
                frame
            }
        };
        // Still the latest request? (A command may have arrived while decoding.)
        if self.cmds.is_empty() {
            self.send(TaggedFrame { generation: self.generation, time: r.t, frame: Some(frame) });
        }
        Ok(())
    }
}

/// Wrap a decoded frame, marking whether it came from a proxy.
fn is_still(source: &Source) -> bool {
    source.video.as_ref().is_some_and(|v| v.kind == void_core::VideoKind::Still)
}

fn tagged(mut frame: VideoFrame, proxy: bool) -> Arc<VideoFrame> {
    frame.proxy = proxy;
    Arc::new(frame)
}

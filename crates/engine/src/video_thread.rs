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

use crate::cache::FrameCache;
use crate::stats::DecodeStats;
use anyhow::Result;
use crossbeam_channel::{Receiver, SendTimeoutError, Sender, TryRecvError};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use void_core::{Project, Source, SourceId, Time};
use void_media::{HwAccel, VideoDecoder, VideoFrame};

/// Decode forward instead of seeking when the target is at most this far ahead.
const FORWARD_WINDOW: Time = Time(3 * void_core::time::TICKS_PER_SECOND);
/// Interval between preview frames while decoding toward a scrub target.
const PREVIEW_INTERVAL: Duration = Duration::from_millis(30);
const MAX_OPEN_DECODERS: usize = 4;
/// Playback frames per decoder-performance measurement.
const PERF_WINDOW: u32 = 120;
/// Switch decoders when decoding uses more than this share of the frame budget.
const PERF_THRESHOLD: f64 = 0.8;
/// If playback falls this many frames behind the clock, jump ahead…
const CATCHUP_FRAMES: i64 = 3;
/// …to this far past the clock, so the decoder can build a lead again.
const CATCHUP_LEAD: Time = Time(void_core::time::TICKS_PER_SECOND / 4);
const CACHE_BUDGET: usize = 1536 << 20;

pub(crate) enum VideoCmd {
    Project(Arc<Project>),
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
}

pub(crate) struct TaggedFrame {
    pub generation: u64,
    /// Timeline time this frame represents.
    pub time: Time,
    /// `None` = nothing on any video track here (black).
    pub frame: Option<Arc<VideoFrame>>,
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
#[derive(Copy, Clone, Debug)]
struct DecoderPolicy {
    accel: HwAccel,
    /// Mean µs per playback frame measured with hardware, when it fell behind.
    hw_cost: Option<f64>,
    /// Decision made; stop re-evaluating.
    settled: bool,
}

struct Worker {
    project: Arc<Project>,
    accel: HwAccel,
    decoders: HashMap<SourceId, OpenDecoder>,
    policy: HashMap<SourceId, DecoderPolicy>,
    cache: FrameCache,
    cmds: Receiver<VideoCmd>,
    out: Sender<TaggedFrame>,
    notify: Box<dyn Fn() + Send>,
    stats: Arc<DecodeStats>,
    generation: u64,
    playing: bool,
    /// Next timeline frame index to produce while playing.
    play_frame: i64,
    pending_seek: Option<Time>,
}

pub(crate) fn run(
    accel: HwAccel,
    cmds: Receiver<VideoCmd>,
    out: Sender<TaggedFrame>,
    stats: Arc<DecodeStats>,
    notify: impl Fn() + Send + 'static,
) {
    let mut w = Worker {
        project: Arc::new(Project::default()),
        accel,
        decoders: HashMap::new(),
        policy: HashMap::new(),
        cache: FrameCache::new(CACHE_BUDGET),
        cmds,
        out,
        notify: Box::new(notify),
        stats,
        generation: 0,
        playing: false,
        play_frame: 0,
        pending_seek: None,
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
                if let Err(e) = self.scrub_to(t) {
                    log::warn!("scrub to {t}: {e:#}");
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
            VideoCmd::Project(p) => {
                // Drop decoders for sources that no longer exist.
                self.decoders.retain(|id, _| p.source(*id).is_some());
                self.project = p;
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
                self.play_frame = time.to_frame(self.project.frame_rate);
            }
            VideoCmd::Pause => self.playing = false,
        }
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

    fn decoder(&mut self, source: &Source) -> Result<&mut OpenDecoder> {
        if !self.decoders.contains_key(&source.id) {
            if self.decoders.len() >= MAX_OPEN_DECODERS {
                let oldest = *self.decoders.iter().min_by_key(|(_, d)| d.last_used).unwrap().0;
                self.decoders.remove(&oldest);
            }
            let accel = self.policy.get(&source.id).map_or(self.accel, |p| p.accel);
            let dec = VideoDecoder::open(&source.path, accel)?;
            log::info!("opened {} ({:?})", source.name, dec.accel());
            self.decoders.insert(
                source.id,
                OpenDecoder {
                    dec,
                    last_used: Instant::now(),
                    last_frame: None,
                    perf: (0, 0, usize::MAX),
                    warmup: PERF_WINDOW,
                },
            );
        }
        let d = self.decoders.get_mut(&source.id).unwrap();
        d.last_used = Instant::now();
        Ok(d)
    }

    /// Produce the next playback frame.
    fn play_step(&mut self) -> Result<()> {
        let fps = self.project.frame_rate;
        let t = Time::from_frame(self.play_frame, fps);
        if t >= self.project.duration() {
            self.playing = false;
            return Ok(());
        }
        // Fallen behind the clock (decoder too slow for a stretch)? Showing every
        // frame late would make video drift ever further behind the audio, so
        // jump ahead and resync instead.
        let clock = Time(self.stats.clock.load(std::sync::atomic::Ordering::Relaxed));
        if clock - t > Time::from_frame(CATCHUP_FRAMES, fps) {
            self.play_frame = (clock + CATCHUP_LEAD).to_frame(fps);
            self.stats.catchups.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            log::warn!("playback {:.0} ms behind the clock; skipping ahead", (clock - t).as_seconds() * 1000.0);
            return Ok(());
        }
        let start = Instant::now();
        let frame = self.frame_at(t)?;
        let budget = Time::from_frame(1, fps).as_seconds() * 1e6;
        let us = start.elapsed().as_micros() as u64;
        self.stats.record_play(us, budget as u64);
        if let Some(hit) = self.project.clone().top_video_at(t) {
            self.adapt_decoder(hit.source, us, budget)?;
        }
        if self.send(TaggedFrame { generation: self.generation, time: t, frame }) {
            self.play_frame += 1;
        }
        Ok(())
    }

    /// Re-evaluate the decoder choice for `source` from playback cost.
    fn adapt_decoder(&mut self, source: &Source, us: u64, budget_us: f64) -> Result<()> {
        let policy =
            *self.policy.entry(source.id).or_insert(DecoderPolicy { accel: self.accel, hw_cost: None, settled: false });
        let Some(d) = self.decoders.get_mut(&source.id) else { return Ok(()) };
        // VOID_NO_ADAPT=1 pins the initial choice (diagnostics/benchmarks).
        if policy.settled || std::env::var_os("VOID_NO_ADAPT").is_some() {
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
        let next = match (d.dec.accel(), policy.hw_cost) {
            // Hardware falling behind: try software.
            (accel, _) if accel != HwAccel::Software && falling_behind && mean > PERF_THRESHOLD * budget_us => {
                log::warn!(
                    "{}: hardware decode {:.1} ms/frame exceeds {:.0}% of the {:.1} ms budget; trying software",
                    source.name,
                    mean / 1000.0,
                    PERF_THRESHOLD * 100.0,
                    budget_us / 1000.0
                );
                Some(DecoderPolicy { accel: HwAccel::Software, hw_cost: Some(mean), settled: false })
            }
            // Software trial finished: keep the faster one.
            (HwAccel::Software, Some(hw)) => {
                let keep_sw = mean < hw;
                log::warn!(
                    "{}: software {:.1} ms/frame vs hardware {:.1} ms/frame; using {}",
                    source.name,
                    mean / 1000.0,
                    hw / 1000.0,
                    if keep_sw { "software" } else { "hardware" }
                );
                self.stats.decoder_switches.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Some(DecoderPolicy {
                    accel: if keep_sw { HwAccel::Software } else { self.accel },
                    hw_cost: Some(hw),
                    settled: true,
                })
            }
            _ => None,
        };
        let Some(next) = next else { return Ok(()) };
        self.policy.insert(source.id, next);
        if next.accel != d.dec.accel() {
            // Reopen; the next frame request seeks the new decoder into place.
            let last_frame = d.last_frame.take();
            let dec = VideoDecoder::open(&source.path, next.accel)?;
            self.decoders.insert(
                source.id,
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
        let fps = hit.source.video.as_ref().map(|v| v.frame_rate).unwrap_or(project.frame_rate);
        let key = (hit.source.id, hit.source_time.to_frame(fps));
        if let Some(f) = self.cache.get(key) {
            return Ok(Some(f));
        }
        let st = hit.source_time;
        let d = self.decoder(hit.source)?;
        if d.dec.current_covers(st)
            && let Some(f) = &d.last_frame
        {
            return Ok(Some(f.clone()));
        }
        if !d.dec.can_decode_forward_to(st, FORWARD_WINDOW) {
            d.dec.seek_keyframe(st)?;
        }
        while let Some(f) = d.dec.next_frame()? {
            if d.dec.current_covers(st) || f.time > st {
                let frame = Arc::new(d.dec.take_frame(f)?);
                d.last_frame = Some(frame.clone());
                return Ok(Some(frame));
            }
        }
        Ok(d.last_frame.clone())
    }

    /// Paused seek / scrub: see the module docs.
    fn scrub_to(&mut self, mut t: Time) -> Result<()> {
        let project = self.project.clone();
        let Some(hit) = project.top_video_at(t) else {
            self.send(TaggedFrame { generation: self.generation, time: t, frame: None });
            return Ok(());
        };
        let source = hit.source.clone();
        let clip = hit.clip.clone();
        let fps = source.video.as_ref().map(|v| v.frame_rate).unwrap_or(project.frame_rate);
        let mut st = hit.source_time;

        if let Some(f) = self.cache.get((source.id, st.to_frame(fps))) {
            self.stats.cache_hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.send(TaggedFrame { generation: self.generation, time: t, frame: Some(f) });
            return Ok(());
        }

        // Nearest cached frame first (within half a second), refined below.
        let half_second = (fps.num / fps.den / 2).max(1);
        if let Some((n, f)) = self.cache.nearest((source.id, st.to_frame(fps)), half_second) {
            let time = clip.start + (Time::from_frame(n, fps) - clip.source_in);
            self.send(TaggedFrame { generation: self.generation, time, frame: Some(f) });
        }

        let d = self.decoder(&source)?;
        let forward = d.dec.can_decode_forward_to(st, FORWARD_WINDOW);
        if d.dec.current_covers(st)
            && let Some(f) = d.last_frame.clone()
        {
            self.send(TaggedFrame { generation: self.generation, time: t, frame: Some(f) });
            return Ok(());
        }
        // After a keyframe seek, the first decoded frame is shown immediately.
        let mut preview_due = !forward;
        if !forward {
            d.dec.seek_keyframe(st)?;
        }
        let mut last_preview = Instant::now();

        loop {
            let d = self.decoders.get_mut(&source.id).unwrap();
            let Some(f) = d.dec.next_frame()? else {
                // End of stream: show the last frame we have.
                if let Some(frame) = d.last_frame.clone() {
                    self.send(TaggedFrame { generation: self.generation, time: t, frame: Some(frame) });
                }
                return Ok(());
            };
            let exact = d.dec.current_covers(st) || f.time > st;
            if exact || preview_due || last_preview.elapsed() >= PREVIEW_INTERVAL {
                let frame = Arc::new(d.dec.take_frame(f)?);
                d.last_frame = Some(frame.clone());
                self.cache.put((source.id, f.time.to_frame(fps)), frame.clone());
                self.stats.cache_frames.store(self.cache.len() as u64, std::sync::atomic::Ordering::Relaxed);
                self.stats.cache_bytes.store(self.cache.bytes() as u64, std::sync::atomic::Ordering::Relaxed);
                let shown_at = clip.start + (f.time - clip.source_in);
                let generation = self.generation;
                let sent =
                    self.send(TaggedFrame { generation, time: if exact { t } else { shown_at }, frame: Some(frame) });
                if exact || !sent {
                    return Ok(());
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
                        let d = &self.decoders[&source.id].dec;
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
                                return Ok(());
                            }
                        }
                    }
                    Ok(cmd) => {
                        self.apply(cmd);
                        if self.playing || self.pending_seek.is_some() {
                            return Ok(());
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    }
}

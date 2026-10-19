//! Timeline player: owns the decode threads and decides which frame is on screen.
//!
//! Clock: while playing, the position is `base + seconds heard` from the audio
//! device (audio is always rendered, silence included), so video follows audio.
//! Without an audio device it falls back to wall time.

use crate::audio_thread::{self, AudioCmd};
use crate::stats::DecodeStats;
use crate::video_thread::{self, TaggedFrame, VideoCmd};
use anyhow::Result;
use crossbeam_channel::{Receiver, Sender};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;
use void_audio::AudioOutput;
use void_core::{Project, Rational, Time};
use void_media::{HwAccel, VideoFrame};

/// Minimum spacing of audio-scrub snippets (a new one replaces the old).
const SCRUB_INTERVAL: std::time::Duration = std::time::Duration::from_millis(40);

/// Frames buffered between the decode thread and the UI (~266 ms at 120 fps).
const FRAME_QUEUE: usize = 32;

/// Counters for the stats overlay and benchmarks.
#[derive(Clone, Debug, Default)]
pub struct PlayerStats {
    /// Frames shown on screen.
    pub presented: u64,
    /// Frames replaced before they could be shown (expected when the timeline
    /// fps exceeds the display refresh rate).
    pub skipped: u64,
    /// Frames shown more than two frame durations late. Must stay at zero.
    pub late: u64,
    /// Video lead (+) / lag (−) against the clock for the last frame shown, ms.
    pub last_offset_ms: f64,
    pub audio_underruns: u64,
    pub audio_latency_ms: f64,
    /// Playback frames that took longer than one frame interval to decode.
    pub decode_slow: u64,
    pub decode_max_ms: f64,
    /// Fewest frames queued ahead during playback (0 = decoder starved).
    pub queue_min: usize,
    pub cache_hits: u64,
    pub cache_frames: u64,
    pub cache_mb: f64,
    /// Ratio of clock advance to wall time while playing (should be 1.000).
    pub clock_rate: f64,
    /// Hardware ↔ software decoder decisions taken (see the video worker).
    pub decoder_switches: u64,
    /// Times playback fell behind and skipped ahead to stay in sync.
    pub catchups: u64,
    /// What playback decodes for the current clip and why ("original (hardware decode)", "proxy (heavy source)").
    pub playback_source: String,
    /// Mixer CPU use: share of one core spent rendering audio (%).
    pub mixer_cpu_pct: f64,
    /// Worst time to mix one ~21 ms audio chunk (ms). The output queue holds
    /// ~150 ms, so spikes near that cause underruns.
    pub mixer_max_ms: f64,
}

struct Audio {
    meter: Arc<parking_lot::Mutex<audio_thread::MeterHistory>>,
    output: Arc<AudioOutput>,
    cmds: Sender<AudioCmd>,
    acked_gen: Arc<AtomicU64>,
}

/// What's on screen.
struct Shown {
    time: Time,
    frame: Option<Arc<VideoFrame>>,
}

pub struct Player {
    project: Arc<Project>,
    video_cmds: Sender<VideoCmd>,
    frames: Receiver<TaggedFrame>,
    audio: Option<Audio>,
    decode_stats: Arc<DecodeStats>,
    generation: u64,
    playing: bool,
    /// Playing, but holding the clock until the first frame of the current
    /// generation is decoded and its audio is queued (so playback never starts
    /// with late frames or an audio underrun).
    waiting_for_video: bool,
    /// Timeline position at the last play/seek.
    base: Time,
    /// Wall time when the clock last started.
    wall_start: Instant,
    upcoming: VecDeque<TaggedFrame>,
    current: Option<Shown>,
    /// Generation of `current`. While paused, frames from this or any newer
    /// generation are shown (scrub previews included).
    current_generation: u64,
    fresh: bool,
    stats: PlayerStats,
    /// Clock start for measuring `clock_rate`.
    base_for_rate: Option<(Time, Instant)>,
    audio_scrub: bool,
    last_scrub: Option<(Time, Instant)>,
}

impl Player {
    /// Start the engine threads. `notify` is called from them whenever a new
    /// frame is ready (use it to request a UI repaint).
    pub fn new(accel: HwAccel, notify: impl Fn() + Send + 'static) -> Result<Self> {
        let decode_stats = Arc::new(DecodeStats::default());
        let (video_cmds, video_rx) = crossbeam_channel::unbounded();
        let (frames_tx, frames) = crossbeam_channel::bounded(FRAME_QUEUE);
        let stats = decode_stats.clone();
        std::thread::Builder::new()
            .name("video-decode".into())
            .spawn(move || video_thread::run(accel, video_rx, frames_tx, stats, notify))?;

        let audio = match AudioOutput::open() {
            Ok(output) => {
                let output = Arc::new(output);
                let (cmds, rx) = crossbeam_channel::unbounded();
                let acked_gen = Arc::new(AtomicU64::new(0));
                let meter = Arc::new(parking_lot::Mutex::new(audio_thread::MeterHistory::default()));
                let (out, ack, m, st) = (output.clone(), acked_gen.clone(), meter.clone(), decode_stats.clone());
                std::thread::Builder::new()
                    .name("audio-mix".into())
                    .spawn(move || audio_thread::run(out, rx, ack, m, st))?;
                Some(Audio { output, cmds, acked_gen, meter })
            }
            Err(e) => {
                log::warn!("no audio output, using wall clock: {e:#}");
                None
            }
        };

        Ok(Self {
            project: Arc::new(Project::default()),
            video_cmds,
            frames,
            audio,
            decode_stats,
            generation: 0,
            playing: false,
            waiting_for_video: false,
            base: Time::ZERO,
            wall_start: Instant::now(),
            upcoming: VecDeque::new(),
            current: None,
            current_generation: 0,
            fresh: false,
            stats: PlayerStats { queue_min: usize::MAX, ..Default::default() },
            base_for_rate: None,
            audio_scrub: true,
            last_scrub: None,
        })
    }

    /// Ready proxies (from the [`crate::ProxyManager`]) and whether to use them.
    /// Takes effect on the next frame request; refreshes the paused picture.
    pub fn set_proxies(
        &mut self,
        ready: std::collections::HashMap<void_core::SourceId, std::path::PathBuf>,
        enabled: bool,
    ) {
        let _ = self.video_cmds.send(VideoCmd::Proxies { ready, enabled });
        if !self.playing {
            let pos = self.position();
            self.seek(pos);
        }
    }

    /// Replace the project snapshot (after an import or edit) and refresh the picture.
    pub fn set_project(&mut self, project: Arc<Project>) {
        self.project = project.clone();
        let _ = self.video_cmds.send(VideoCmd::Project(project.clone()));
        if let Some(a) = &self.audio {
            let _ = a.cmds.send(AudioCmd::Project(project));
        }
        // While playing, keep playing: mixer changes are heard after the short
        // output queue, and video picks up the new project within its queue.
        // While paused, re-show the frame at the playhead.
        if !self.playing {
            let pos = self.position();
            self.seek(pos);
        }
    }

    /// Master levels being heard right now (zero while paused).
    pub fn levels(&self) -> crate::audio_render::MixLevels {
        match &self.audio {
            Some(a) if self.playing => a.meter.lock().at(self.position()),
            _ => Default::default(),
        }
    }

    /// Play short audio snippets while scrubbing / stepping (paused seeks).
    pub fn set_audio_scrub(&mut self, enabled: bool) {
        self.audio_scrub = enabled;
    }

    pub fn audio_scrub(&self) -> bool {
        self.audio_scrub
    }

    pub fn project(&self) -> &Arc<Project> {
        &self.project
    }

    pub fn duration(&self) -> Time {
        self.project.duration()
    }

    pub fn frame_rate(&self) -> Rational {
        self.project.frame_rate
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn stats(&self) -> PlayerStats {
        let mut s = self.stats.clone();
        if let Some(a) = &self.audio {
            s.audio_underruns = a.output.underruns();
            s.audio_latency_ms = a.output.latency_seconds() * 1000.0;
        }
        let d = &self.decode_stats;
        s.decode_slow = d.play_slow.load(Ordering::Relaxed);
        s.decode_max_ms = d.play_max_us.load(Ordering::Relaxed) as f64 / 1000.0;
        s.cache_hits = d.cache_hits.load(Ordering::Relaxed);
        s.decoder_switches = d.decoder_switches.load(Ordering::Relaxed);
        s.catchups = d.catchups.load(Ordering::Relaxed);
        s.playback_source = d.source.lock().clone();
        let (ns, frames) = (d.audio_render_ns.load(Ordering::Relaxed), d.audio_render_frames.load(Ordering::Relaxed));
        if let (Some(a), true) = (&self.audio, frames > 0) {
            let audio_secs = frames as f64 / a.output.sample_rate() as f64;
            s.mixer_cpu_pct = ns as f64 / 1e9 / audio_secs * 100.0;
        }
        s.mixer_max_ms = d.audio_render_max_us.load(Ordering::Relaxed) as f64 / 1000.0;
        s.cache_frames = d.cache_frames.load(Ordering::Relaxed);
        s.cache_mb = d.cache_bytes.load(Ordering::Relaxed) as f64 / (1 << 20) as f64;
        if s.queue_min == usize::MAX {
            s.queue_min = 0;
        }
        s
    }

    /// Frames queued ahead of the screen right now.
    pub fn queue_depth(&self) -> usize {
        self.frames.len() + self.upcoming.len()
    }

    /// Cumulative playback frames decoded, and the worst decode time (ms)
    /// since the last call (which resets it). For per-second logging.
    pub fn take_decode_window(&self) -> (u64, f64) {
        let d = &self.decode_stats;
        let max = d.play_max_us.swap(0, Ordering::Relaxed);
        (d.play_frames.load(Ordering::Relaxed), max as f64 / 1000.0)
    }

    pub fn reset_stats(&mut self) {
        self.stats = PlayerStats { queue_min: usize::MAX, ..Default::default() };
        self.decode_stats.reset();
        // Restart the clock-rate measurement from here (the clock itself is untouched).
        self.base_for_rate = self.base_for_rate.map(|_| (self.position(), Instant::now()));
    }

    /// Current playback position.
    pub fn position(&self) -> Time {
        if !self.playing || self.waiting_for_video {
            return self.base;
        }
        let elapsed = match &self.audio {
            // Until the audio thread has flushed for the latest seek, hold still.
            Some(a) if a.acked_gen.load(Ordering::Acquire) != self.generation => 0.0,
            Some(a) => a.output.heard_seconds(),
            None => self.wall_start.elapsed().as_secs_f64(),
        };
        (self.base + Time::from_seconds(elapsed)).min(self.duration())
    }

    pub fn play(&mut self) {
        if self.playing || self.duration() == Time::ZERO {
            return;
        }
        if self.base >= self.last_frame_time() {
            self.seek(Time::ZERO);
        }
        self.playing = true;
        self.waiting_for_video = true;
        self.decode_stats.clock.store(self.base.0, Ordering::Relaxed);
        self.generation += 1;
        self.upcoming.clear();
        let _ = self.video_cmds.send(VideoCmd::Play { time: self.base, generation: self.generation });
        if let Some(a) = &self.audio {
            a.output.set_playing(false);
            let _ = a.cmds.send(AudioCmd::Seek { time: self.base, generation: self.generation });
        }
    }

    pub fn pause(&mut self) {
        if !self.playing {
            return;
        }
        let pos = self.position();
        self.playing = false;
        self.waiting_for_video = false;
        let _ = self.video_cmds.send(VideoCmd::Pause);
        if let Some(a) = &self.audio {
            a.output.set_playing(false);
        }
        // Keep the frame on screen: it's the full-quality frame at the paused
        // position already. Re-seeking would flash a proxy frame before the
        // original came back. Frames still queued from playback are dropped
        // (older generation).
        let fps = self.frame_rate();
        self.base = match self.shown_time() {
            Some(t) if (pos - t).0.abs() <= Time::from_frame(2, fps).0 => t,
            _ => Time::from_frame(pos.to_frame(fps), fps),
        };
        self.generation += 1;
        self.current_generation = self.generation;
        self.upcoming.clear();
        // A proxy frame (heavy sources play from the proxy): seek, so the usual
        // at-rest swap to the original happens.
        if self.current.is_none() || self.current_frame().is_some_and(|f| f.proxy) {
            self.seek(self.base);
        }
    }

    pub fn toggle(&mut self) {
        if self.playing { self.pause() } else { self.play() }
    }

    /// Jump to `time`, snapped to a timeline frame. Cheap to call every UI frame while scrubbing.
    pub fn seek(&mut self, time: Time) {
        let fps = self.frame_rate();
        let time = Time::from_frame(time.to_frame(fps), fps).clamp(Time::ZERO, self.last_frame_time());
        if self.playing {
            // Seeking while playing restarts playback from the new spot.
            self.base = time;
            self.playing = false;
            self.play();
            return;
        }
        self.base = time;
        self.generation += 1;
        self.upcoming.clear();
        let _ = self.video_cmds.send(VideoCmd::Seek { time, generation: self.generation });
        if let Some(a) = &self.audio {
            let _ = a.cmds.send(AudioCmd::Seek { time, generation: self.generation });
            // Audio scrub: a snippet per new position, at most every SCRUB_INTERVAL.
            if self.audio_scrub && self.last_scrub.is_none_or(|(t, at)| t != time && at.elapsed() >= SCRUB_INTERVAL) {
                let _ = a.cmds.send(AudioCmd::Scrub { time });
                self.last_scrub = Some((time, Instant::now()));
            }
        }
    }

    /// Step by `frames` timeline frames (negative = backwards). Pauses playback.
    pub fn step(&mut self, frames: i64) {
        self.pause();
        let frame = self.base.to_frame(self.frame_rate()) + frames;
        self.seek(Time::from_frame(frame.max(0), self.frame_rate()));
    }

    fn last_frame_time(&self) -> Time {
        let fps = self.frame_rate();
        let last = (self.duration().to_frame(fps) - 1).max(0);
        Time::from_frame(last, fps)
    }

    /// Advance to the frame due now. Call once per UI frame; returns true if the
    /// picture changed.
    pub fn update(&mut self) -> bool {
        if self.playing && self.position() >= self.duration() {
            self.pause();
        }
        if !self.playing {
            return self.update_paused();
        }

        if self.waiting_for_video {
            while self.upcoming.is_empty() {
                match self.frames.try_recv() {
                    Ok(t) if t.generation == self.generation => self.upcoming.push_back(t),
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            // Start once the first frame is decoded and the audio for this
            // position is queued, so neither starts behind the other.
            let audio_ready =
                self.audio.as_ref().is_none_or(|a| a.acked_gen.load(Ordering::Acquire) == self.generation);
            if self.upcoming.is_empty() || !audio_ready {
                return std::mem::take(&mut self.fresh);
            }
            self.waiting_for_video = false;
            self.wall_start = Instant::now();
            self.base_for_rate = Some((self.base, Instant::now()));
            if let Some(a) = &self.audio {
                a.output.set_playing(true);
            }
        }

        let now = self.position();
        self.decode_stats.clock.store(now.0, Ordering::Relaxed);
        if let Some((b, at)) = self.base_for_rate {
            let wall = at.elapsed().as_secs_f64();
            if wall > 0.5 {
                self.stats.clock_rate = (now - b).as_seconds() / wall;
            }
        }
        self.stats.queue_min = self.stats.queue_min.min(self.frames.len() + self.upcoming.len());

        let frame_dur = Time::from_frame(1, self.frame_rate());
        let mut changed = None;
        loop {
            if self.upcoming.back().is_none_or(|f| f.time <= now) {
                match self.frames.try_recv() {
                    Ok(t) if t.generation == self.generation => self.upcoming.push_back(t),
                    Ok(_) => continue,
                    Err(_) => {}
                }
            }
            if !self.upcoming.front().is_some_and(|f| f.time <= now) {
                break;
            }
            if changed.is_some() {
                self.stats.skipped += 1;
            }
            changed = self.upcoming.pop_front();
        }
        if let Some(f) = changed {
            self.stats.presented += 1;
            self.stats.last_offset_ms = (f.time - now).as_seconds() * 1000.0;
            if now - f.time > frame_dur + frame_dur {
                self.stats.late += 1;
            }
            self.current = Some(Shown { time: f.time, frame: f.frame });
            self.current_generation = self.generation;
            self.fresh = true;
        }
        std::mem::take(&mut self.fresh)
    }

    /// Paused / scrubbing: show the newest frame from this or a newer generation.
    fn update_paused(&mut self) -> bool {
        self.upcoming.clear();
        let mut newest = None;
        while let Ok(t) = self.frames.try_recv() {
            if t.generation >= self.current_generation || self.current.is_none() {
                if newest.is_some() {
                    self.stats.skipped += 1;
                }
                self.current_generation = t.generation;
                newest = Some(t);
            }
        }
        if let Some(t) = newest {
            self.stats.presented += 1;
            self.current = Some(Shown { time: t.time, frame: t.frame });
            self.fresh = true;
        }
        std::mem::take(&mut self.fresh)
    }

    /// The frame on screen (`None` inside gaps = black).
    pub fn current_frame(&self) -> Option<&Arc<VideoFrame>> {
        self.current.as_ref().and_then(|s| s.frame.as_ref())
    }

    /// Timeline time of the frame on screen.
    pub fn shown_time(&self) -> Option<Time> {
        self.current.as_ref().map(|s| s.time)
    }

    /// True once anything has been shown.
    pub fn has_picture(&self) -> bool {
        self.current.is_some()
    }
}

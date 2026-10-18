//! Single-file player: owns the decode threads and decides which frame is on screen.
//!
//! Clock: while playing with audio, the position is `start + seconds heard`
//! from the audio device, so video follows audio. Without audio it's wall time.

use crate::audio_thread::{self, AudioCmd};
use crate::video_thread::{self, TaggedFrame, VideoCmd};
use anyhow::{Context as _, Result};
use crossbeam_channel::{Receiver, Sender};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use void_audio::AudioOutput;
use void_core::{Rational, Time};
use void_media::{HwAccel, MediaInfo, VideoFrame};

/// Counters for the on-screen stats overlay.
#[derive(Clone, Debug, Default)]
pub struct PlayerStats {
    /// Frames shown on screen.
    pub presented: u64,
    /// Frames decoded but replaced before they could be shown (expected when the
    /// source fps exceeds the display refresh rate).
    pub skipped: u64,
    /// Frames shown more than two frame durations after their due time (decode
    /// couldn't keep up). This is the number that must stay at zero.
    pub late: u64,
    /// Video lead (+) or lag (−) relative to the clock of the frame last shown, ms.
    pub last_offset_ms: f64,
    pub audio_underruns: u64,
    pub audio_latency_ms: f64,
    pub decoder: String,
}

struct Audio {
    output: Arc<AudioOutput>,
    cmds: Sender<AudioCmd>,
    acked_gen: Arc<AtomicU64>,
}

pub struct Player {
    info: MediaInfo,
    frame_rate: Rational,
    video_cmds: Sender<VideoCmd>,
    frames: Receiver<TaggedFrame>,
    audio: Option<Audio>,
    generation: u64,
    playing: bool,
    /// Playing, but holding the clock until the first frame of the current
    /// generation is decoded (so playback never starts with late frames).
    waiting_for_video: bool,
    /// Timeline position at the last play/seek.
    base: Time,
    /// Wall time at the last play (clock fallback without audio).
    wall_start: Instant,
    upcoming: VecDeque<VideoFrame>,
    current: Option<VideoFrame>,
    /// Generation of `current`. While paused (scrubbing), any frame from a newer
    /// generation is worth showing even if the playhead has already moved on.
    current_generation: u64,
    /// `current` changed since the last `take_new_frame`.
    fresh: bool,
    stats: PlayerStats,
}

impl Player {
    /// Open `path`. `notify` is called from decode threads whenever a new frame is
    /// ready (use it to request a UI repaint).
    pub fn open(path: &Path, accel: HwAccel, notify: impl Fn() + Send + 'static) -> Result<Self> {
        let info = void_media::probe(path)?;
        let video = info.video_streams().next().context("file has no video stream")?;
        let frame_rate = video.frame_rate;

        let (video_cmds, video_rx) = crossbeam_channel::unbounded();
        let (frames_tx, frames) = crossbeam_channel::bounded(6);
        let vpath = path.to_owned();
        std::thread::Builder::new()
            .name("video-decode".into())
            .spawn(move || video_thread::run(vpath, accel, video_rx, frames_tx, notify))?;

        let audio = if info.audio_streams().next().is_some() {
            match AudioOutput::open() {
                Ok(output) => {
                    let output = Arc::new(output);
                    let (cmds, rx) = crossbeam_channel::unbounded();
                    let acked_gen = Arc::new(AtomicU64::new(0));
                    let (apath, out, ack) = (path.to_owned(), output.clone(), acked_gen.clone());
                    std::thread::Builder::new()
                        .name("audio-decode".into())
                        .spawn(move || audio_thread::run(apath, out, rx, ack))?;
                    Some(Audio { output, cmds, acked_gen })
                }
                Err(e) => {
                    log::warn!("no audio output: {e:#}");
                    None
                }
            }
        } else {
            None
        };

        Ok(Self {
            info,
            frame_rate,
            video_cmds,
            frames,
            audio,
            generation: 0,
            playing: false,
            waiting_for_video: false,
            base: Time::ZERO,
            wall_start: Instant::now(),
            upcoming: VecDeque::new(),
            current: None,
            current_generation: 0,
            fresh: false,
            stats: PlayerStats { decoder: format!("{accel:?}"), ..Default::default() },
        })
    }

    pub fn info(&self) -> &MediaInfo {
        &self.info
    }

    pub fn duration(&self) -> Time {
        self.info.duration
    }

    pub fn frame_rate(&self) -> Rational {
        self.frame_rate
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
        s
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
        if self.playing {
            return;
        }
        if self.base >= self.last_frame_time() {
            self.seek(Time::ZERO);
        }
        self.playing = true;
        self.waiting_for_video = true;
        // The video decoder already sits right after the frame on screen (every
        // pause/seek leaves it there), so it just continues. Audio restarts its
        // clock from `base`.
        self.generation += 1;
        self.upcoming.clear();
        let _ = self.video_cmds.send(VideoCmd::Play { generation: self.generation });
        if let Some(a) = &self.audio {
            let _ = a.cmds.send(AudioCmd::Seek { time: self.base, generation: self.generation });
        }
    }

    pub fn pause(&mut self) {
        if !self.playing {
            return;
        }
        self.base = self.position();
        self.playing = false;
        self.waiting_for_video = false;
        let _ = self.video_cmds.send(VideoCmd::Pause);
        if let Some(a) = &self.audio {
            a.output.set_playing(false);
        }
        // Show exactly the paused frame.
        self.reseek(self.base);
    }

    pub fn toggle(&mut self) {
        if self.playing { self.pause() } else { self.play() }
    }

    /// Jump to `time` (frame-accurate). Cheap to call every UI frame while scrubbing.
    pub fn seek(&mut self, time: Time) {
        let time = time.clamp(Time::ZERO, self.last_frame_time());
        self.base = time;
        if self.playing {
            self.waiting_for_video = true;
            if let Some(a) = &self.audio {
                a.output.set_playing(false);
            }
        }
        self.reseek(time);
    }

    /// Step by `frames` (negative = backwards). Pauses playback.
    pub fn step(&mut self, frames: i64) {
        self.pause();
        let frame = self.base.to_frame(self.frame_rate) + frames;
        self.seek(Time::from_frame(frame.max(0), self.frame_rate));
    }

    fn last_frame_time(&self) -> Time {
        let last = (self.duration().to_frame(self.frame_rate) - 1).max(0);
        Time::from_frame(last, self.frame_rate)
    }

    fn reseek(&mut self, time: Time) {
        self.generation += 1;
        self.upcoming.clear();
        let _ = self.video_cmds.send(VideoCmd::Seek { time, generation: self.generation });
        if let Some(a) = &self.audio {
            let _ = a.cmds.send(AudioCmd::Seek { time, generation: self.generation });
        }
    }

    /// Advance to the frame due at the current position. Call once per UI frame.
    /// Returns the frame to display if it changed since the last call.
    pub fn update(&mut self) -> Option<&VideoFrame> {
        let now = self.position();
        if self.playing && now >= self.duration() {
            self.pause();
        }

        if self.waiting_for_video {
            while self.upcoming.is_empty() {
                match self.frames.try_recv() {
                    Ok(t) if t.generation == self.generation => self.upcoming.push_back(t.frame),
                    Ok(_) => {} // stale
                    Err(_) => break,
                }
            }
            if self.upcoming.is_empty() {
                return None;
            }
            // First frame is here: start the clock.
            self.waiting_for_video = false;
            self.wall_start = Instant::now();
            if let Some(a) = &self.audio {
                a.output.set_playing(true);
            }
        }
        let now = self.position();

        if !self.playing {
            return self.update_paused();
        }

        let frame_dur = Time::from_frame(1, self.frame_rate);
        let mut changed = None;
        loop {
            // Pull from the channel only when we need more frames (keeps backpressure).
            if self.upcoming.back().is_none_or(|f| f.time <= now) {
                match self.frames.try_recv() {
                    Ok(t) if t.generation == self.generation => self.upcoming.push_back(t.frame),
                    Ok(_) => continue, // stale (pre-seek) frame
                    Err(_) => {}
                }
            }
            let due = self.upcoming.front().is_some_and(|f| f.time <= now);
            if !due {
                break;
            }
            if changed.is_some() {
                self.stats.skipped += 1;
            }
            changed = self.upcoming.pop_front();
        }

        if let Some(f) = changed {
            let offset = f.time - now;
            self.stats.presented += 1;
            self.stats.last_offset_ms = offset.as_seconds() * 1000.0;
            if now - f.time > frame_dur + frame_dur {
                self.stats.late += 1;
            }
            self.current = Some(f);
            self.current_generation = self.generation;
            self.fresh = true;
        }
        if std::mem::take(&mut self.fresh) { self.current.as_ref() } else { None }
    }

    /// Paused / scrubbing: show the newest frame produced by any seek newer than
    /// the one on screen. The exact target follows as soon as it's decoded.
    fn update_paused(&mut self) -> Option<&VideoFrame> {
        self.upcoming.clear();
        let mut newest = None;
        while let Ok(t) = self.frames.try_recv() {
            if t.generation > self.current_generation || (self.current.is_none() && newest.is_none()) {
                if newest.is_some() {
                    self.stats.skipped += 1;
                }
                self.current_generation = t.generation;
                newest = Some(t.frame);
            }
        }
        if let Some(f) = newest {
            self.stats.presented += 1;
            self.current = Some(f);
            self.fresh = true;
        }
        if std::mem::take(&mut self.fresh) { self.current.as_ref() } else { None }
    }

    /// The frame currently on screen.
    pub fn current_frame(&self) -> Option<&VideoFrame> {
        self.current.as_ref()
    }

    pub fn reset_stats(&mut self) {
        self.stats = PlayerStats { decoder: self.stats.decoder.clone(), ..Default::default() };
    }
}

//! Timeline audio renderer: turns the project's audio tracks into a stereo
//! mix for any time range.
//!
//! Used by the realtime audio worker (playback and scrub snippets), and
//! designed so export (Phase 6) can drive it offline with the same results:
//! call [`TimelineAudio::render`] for consecutive ranges.
//!
//! Per chunk: each audible track (mute/solo rules) mixes its clips with clip
//! gain, fade-in/out (equal-power) and track volume; the sum is metered, then
//! clamped to [-1, 1].

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use void_audio::mix::{self, ClipEnvelope};
use void_core::time::TICKS_PER_SECOND;
use void_core::{ClipId, Project, StreamRef, Time, TrackKind};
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

struct ClipReader {
    dec: AudioDecoder,
    /// Source time of the first sample in `buf` (`None` until the first read).
    next: Option<Time>,
    buf: VecDeque<f32>,
    eof: bool,
}

pub struct TimelineAudio {
    project: Arc<Project>,
    rate: u32,
    /// Open decoders per clip. Kept across seeks; each re-seeks itself when
    /// asked for a position it isn't at.
    readers: HashMap<ClipId, ClipReader>,
    scratch: Vec<f32>,
}

impl TimelineAudio {
    pub fn new(project: Arc<Project>, rate: u32) -> Self {
        Self { project, rate, readers: HashMap::new(), scratch: Vec::new() }
    }

    pub fn set_project(&mut self, project: Arc<Project>) {
        self.project = project;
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
        out.fill(0.0);
        let frames = out.len() / CHANNELS;
        let end = start + self.frames_to_time(frames);
        let project = self.project.clone();
        let tracks: Vec<_> = project.tracks_of(TrackKind::Audio).collect();
        let audible = mix::audible(&tracks.iter().map(|t| (t.mute, t.solo)).collect::<Vec<_>>());

        for (track, _) in tracks.iter().zip(&audible).filter(|(_, a)| **a) {
            let track_gain = mix::db_to_gain(track.volume_db);
            if track_gain == 0.0 {
                continue;
            }
            for clip in track.clips.iter().filter(|c| c.start < end && c.end() > start) {
                let StreamRef::Audio(stream) = clip.stream else { continue };
                let Some(source) = project.source(clip.source) else { continue };
                let i0 = self.frames_between(start, clip.start.max(start));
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
                let src_time = clip.source_time(at);
                let rate = self.rate;
                let reader = match self.readers.entry(clip.id) {
                    std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::hash_map::Entry::Vacant(e) => {
                        match AudioDecoder::open(&source.path, Some(stream), rate, CHANNELS as u16) {
                            Ok(dec) => e.insert(ClipReader { dec, next: None, buf: VecDeque::new(), eof: false }),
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
                reader.read(src_time, i1 - i0, rate, &mut self.scratch);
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
        let window = Time(10 * TICKS_PER_SECOND);
        let keep: Vec<ClipId> = self
            .project
            .tracks_of(TrackKind::Audio)
            .flat_map(|t| t.clips.iter())
            .filter(|c| c.end() > around - window && c.start < around + window)
            .map(|c| c.id)
            .collect();
        self.readers.retain(|id, _| keep.contains(id));
    }
}

impl ClipReader {
    /// Write `frames` frames starting at source time `at` into `out` (zero-filled past the end).
    fn read(&mut self, at: Time, frames: usize, rate: u32, out: &mut [f32]) {
        let tolerance = Time(2 * TICKS_PER_SECOND / 1000);
        if self.next.is_none_or(|next| (at - next).0.abs() > tolerance.0) {
            if let Err(e) = self.dec.seek(at) {
                log::warn!("{e:#}");
            }
            self.buf.clear();
            self.eof = false;
        }
        while self.buf.len() < frames * CHANNELS && !self.eof {
            match self.dec.next_chunk() {
                Ok(Some(c)) => self.buf.extend(c.samples),
                Ok(None) | Err(_) => self.eof = true,
            }
        }
        let n = (frames * CHANNELS).min(self.buf.len());
        for (o, s) in out.iter_mut().zip(self.buf.drain(..n)) {
            *o = s;
        }
        self.next = Some(at + Time(frames as i64 * TICKS_PER_SECOND / rate as i64));
    }
}

//! Timeline audio worker: renders all audio tracks into the output queue.
//!
//! Each clip gets a reader (decoder positioned at the clip's source time);
//! tracks are summed at unity gain. Per-track/clip gain, mute/solo and fades
//! arrive with the mixer in Phase 5 and slot into `render`.

use crossbeam_channel::{Receiver, RecvTimeoutError};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use void_audio::{AudioOutput, CHANNELS};
use void_core::time::TICKS_PER_SECOND;
use void_core::{ClipId, Project, StreamRef, Time, TrackKind};
use void_media::AudioDecoder;

/// Keep this much audio queued ahead of the speaker.
const TARGET_QUEUE_SECONDS: f64 = 0.25;
/// Frames rendered per chunk.
const CHUNK: usize = 1024;

pub(crate) enum AudioCmd {
    Project(Arc<Project>),
    Seek { time: Time, generation: u64 },
}

struct ClipReader {
    dec: AudioDecoder,
    /// Source time of the first sample in `buf`.
    next: Time,
    buf: VecDeque<f32>,
    eof: bool,
}

struct Worker {
    project: Arc<Project>,
    output: Arc<AudioOutput>,
    rate: u32,
    readers: HashMap<ClipId, ClipReader>,
    /// Timeline time of the next sample to render.
    pos: Time,
    mix: Vec<f32>,
}

/// Runs until the command channel disconnects. `acked_gen` is set to a seek's
/// generation once the output queue has been flushed for it.
pub(crate) fn run(output: Arc<AudioOutput>, cmds: Receiver<AudioCmd>, acked_gen: Arc<AtomicU64>) {
    let rate = output.sample_rate();
    let mut w = Worker {
        project: Arc::new(Project::default()),
        output,
        rate,
        readers: HashMap::new(),
        pos: Time::ZERO,
        mix: vec![0.0; CHUNK * CHANNELS as usize],
    };
    loop {
        let wait =
            if w.output.queued_seconds() < TARGET_QUEUE_SECONDS { Duration::ZERO } else { Duration::from_millis(5) };
        match cmds.recv_timeout(wait) {
            Ok(cmd) => {
                // Coalesce: apply everything queued, seek only to the latest target.
                let mut seek = None;
                for cmd in std::iter::once(cmd).chain(cmds.try_iter()) {
                    match cmd {
                        AudioCmd::Project(p) => w.project = p,
                        AudioCmd::Seek { time, generation } => seek = Some((time, generation)),
                    }
                }
                if let Some((time, generation)) = seek {
                    w.output.clear();
                    w.pos = time;
                    w.readers.clear();
                    acked_gen.store(generation, Ordering::Release);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        while w.output.queued_seconds() < TARGET_QUEUE_SECONDS && cmds.is_empty() {
            w.render_chunk();
        }
    }
}

impl Worker {
    fn sample_time(&self, frames: usize) -> Time {
        Time(frames as i64 * TICKS_PER_SECOND / self.rate as i64)
    }

    fn render_chunk(&mut self) {
        let ch = CHANNELS as usize;
        self.mix.fill(0.0);
        let start = self.pos;
        let end = start + self.sample_time(CHUNK);
        let project = self.project.clone();

        for track in project.tracks_of(TrackKind::Audio) {
            for clip in track.clips.iter().filter(|c| c.start < end && c.end() > start) {
                let StreamRef::Audio(stream) = clip.stream else { continue };
                let Some(source) = project.source(clip.source) else { continue };
                // Sample range of this chunk the clip covers.
                let i0 = self.frames_between(start, clip.start.max(start));
                let i1 = self.frames_between(start, clip.end().min(end)).min(CHUNK);
                if i1 <= i0 {
                    continue;
                }
                let src_time = clip.source_time(start + self.sample_time(i0));
                let reader = match self.readers.entry(clip.id) {
                    std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::hash_map::Entry::Vacant(e) => {
                        match AudioDecoder::open(&source.path, Some(stream), self.rate, CHANNELS) {
                            Ok(dec) => {
                                e.insert(ClipReader { dec, next: Time(i64::MIN), buf: VecDeque::new(), eof: false })
                            }
                            Err(err) => {
                                log::warn!("audio {}: {err:#}", source.name);
                                continue;
                            }
                        }
                    }
                };
                reader.read_into(src_time, i1 - i0, self.rate, &mut self.mix[i0 * ch..i1 * ch]);
            }
        }
        for s in &mut self.mix {
            *s = s.clamp(-1.0, 1.0);
        }
        self.output.push(&self.mix);
        self.pos = end;

        // Forget readers for clips we've moved away from.
        if self.readers.len() > 16 {
            let keep: Vec<ClipId> = project
                .tracks_of(TrackKind::Audio)
                .flat_map(|t| t.clips.iter())
                .filter(|c| c.end() > start && c.start < end)
                .map(|c| c.id)
                .collect();
            self.readers.retain(|id, _| keep.contains(id));
        }
    }

    /// Whole frames between two timeline times (rounded).
    fn frames_between(&self, a: Time, b: Time) -> usize {
        (((b - a).0 as i128 * self.rate as i128 + TICKS_PER_SECOND as i128 / 2) / TICKS_PER_SECOND as i128).max(0)
            as usize
    }
}

impl ClipReader {
    /// Add `frames` frames starting at source time `at` into `out`.
    fn read_into(&mut self, at: Time, frames: usize, rate: u32, out: &mut [f32]) {
        let ch = CHANNELS as usize;
        let tolerance = Time(2 * TICKS_PER_SECOND / 1000);
        if (at - self.next).0.abs() > tolerance.0 {
            if let Err(e) = self.dec.seek(at) {
                log::warn!("{e:#}");
            }
            self.buf.clear();
            self.eof = false;
            self.next = at;
        }
        while self.buf.len() < frames * ch && !self.eof {
            match self.dec.next_chunk() {
                Ok(Some(c)) => self.buf.extend(c.samples),
                Ok(None) | Err(_) => self.eof = true,
            }
        }
        let n = (frames * ch).min(self.buf.len());
        for (o, s) in out.iter_mut().zip(self.buf.drain(..n)) {
            *o += s;
        }
        self.next = at + Time(frames as i64 * TICKS_PER_SECOND / rate as i64);
    }
}

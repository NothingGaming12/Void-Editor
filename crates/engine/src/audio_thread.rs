//! Realtime audio worker: renders the timeline mix into the output queue,
//! publishes meter levels, and plays scrub snippets.

use crate::audio_render::{CHANNELS, MixLevels, TimelineAudio};
use crate::stats::DecodeStats;
use crossbeam_channel::{Receiver, RecvTimeoutError};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use void_audio::AudioOutput;
use void_core::{Project, Time};

/// Keep this much audio queued ahead of the speaker. Mixer changes (volume,
/// mute, solo) are heard after at most this long.
const TARGET_QUEUE_SECONDS: f64 = 0.15;
/// Frames rendered per chunk (~21 ms at 48 kHz).
const CHUNK: usize = 1024;
/// Length of an audio-scrub snippet, and its fade in/out.
const SNIPPET: Duration = Duration::from_millis(80);
const SNIPPET_FADE: Duration = Duration::from_millis(5);
/// Meter history kept (seconds), enough to cover the output queue.
const METER_HISTORY: usize = 64;

pub(crate) enum AudioCmd {
    Project(Arc<Project>),
    Seek {
        time: Time,
        generation: u64,
    },
    /// Play a short snippet at `time` (audio scrubbing while paused).
    Scrub {
        time: Time,
    },
}

/// Levels of rendered chunks, by timeline time, so the meter can show what is
/// actually being heard (the queue runs ahead of the speaker).
#[derive(Default)]
pub(crate) struct MeterHistory {
    chunks: VecDeque<(Time, Time, MixLevels)>,
}

impl MeterHistory {
    fn push(&mut self, start: Time, end: Time, levels: MixLevels) {
        self.chunks.push_back((start, end, levels));
        while self.chunks.len() > METER_HISTORY {
            self.chunks.pop_front();
        }
    }

    fn clear(&mut self) {
        self.chunks.clear();
    }

    /// Levels of the chunk playing at `t`.
    pub fn at(&self, t: Time) -> MixLevels {
        self.chunks.iter().find(|(s, e, _)| *s <= t && t < *e).map(|c| c.2).unwrap_or_default()
    }
}

pub(crate) fn run(
    output: Arc<AudioOutput>,
    cmds: Receiver<AudioCmd>,
    acked_gen: Arc<AtomicU64>,
    meter: Arc<Mutex<MeterHistory>>,
    stats: Arc<DecodeStats>,
) {
    let rate = output.sample_rate();
    let mut audio = TimelineAudio::new(Arc::new(Project::default()), rate);
    audio.enable_prefetch();
    let mut pos = Time::ZERO;
    let mut buf = vec![0f32; CHUNK * CHANNELS];
    // Generation of the latest seek, acknowledged once its audio is queued.
    let mut pending_ack = None;
    loop {
        let wait =
            if output.queued_seconds() < TARGET_QUEUE_SECONDS { Duration::ZERO } else { Duration::from_millis(4) };
        match cmds.recv_timeout(wait) {
            Ok(cmd) => {
                // Coalesce: apply everything queued; only the latest seek/scrub matters.
                let (mut seek, mut scrub) = (None, None);
                for cmd in std::iter::once(cmd).chain(cmds.try_iter()) {
                    match cmd {
                        AudioCmd::Project(p) => audio.set_project(crate::without_offline(p)),
                        AudioCmd::Seek { time, generation } => {
                            seek = Some((time, generation));
                            scrub = None;
                        }
                        AudioCmd::Scrub { time } => scrub = Some(time),
                    }
                }
                if let Some((time, generation)) = seek {
                    output.clear();
                    meter.lock().clear();
                    pos = time;
                    pending_ack = Some(generation);
                }
                if let Some(time) = scrub {
                    play_snippet(&mut audio, &output, time);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        while output.queued_seconds() < TARGET_QUEUE_SECONDS && cmds.is_empty() {
            let started = Instant::now();
            let levels = audio.render(pos, &mut buf);
            let end = pos + audio.frames_to_time(CHUNK);
            let took = started.elapsed();
            stats.audio_render_ns.fetch_add(took.as_nanos() as u64, Ordering::Relaxed);
            stats.audio_render_max_us.fetch_max(took.as_micros() as u64, Ordering::Relaxed);
            stats.audio_render_frames.fetch_add(CHUNK as u64, Ordering::Relaxed);
            output.push(&buf);
            meter.lock().push(pos, end, levels);
            pos = end;
            audio.prune(pos);
        }
        // Acknowledge only once the queue is primed (or a newer command
        // supersedes the seek): the player starts the device on the ack, and
        // starting it on an empty queue would be an underrun.
        if let Some(generation) = pending_ack.take() {
            acked_gen.store(generation, Ordering::Release);
        }
        // Open upcoming clips' decoders off this thread before the playhead reaches them.
        audio.prefetch(pos);
    }
}

/// Render a short faded snippet at `time` and hand it to the output.
fn play_snippet(audio: &mut TimelineAudio, output: &AudioOutput, time: Time) {
    let rate = audio.rate() as f64;
    let frames = (SNIPPET.as_secs_f64() * rate) as usize;
    let fade = (SNIPPET_FADE.as_secs_f64() * rate) as usize;
    let mut buf = vec![0f32; frames * CHANNELS];
    audio.render(time, &mut buf);
    for f in 0..fade.min(frames) {
        let g = f as f32 / fade as f32;
        for c in 0..CHANNELS {
            buf[f * CHANNELS + c] *= g;
            buf[(frames - 1 - f) * CHANNELS + c] *= g;
        }
    }
    output.play_snippet(&buf);
}

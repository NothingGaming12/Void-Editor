//! Background audio decoding feeding the output device queue.

use crossbeam_channel::{Receiver, RecvTimeoutError};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use void_audio::{AudioOutput, CHANNELS};
use void_core::Time;
use void_media::AudioDecoder;

/// Keep this much audio queued ahead of the speaker.
const TARGET_QUEUE_SECONDS: f64 = 0.25;

pub(crate) enum AudioCmd {
    Seek { time: Time, generation: u64 },
}

/// Runs until the command channel disconnects. `acked_gen` is set to a seek's
/// generation once the output queue has been flushed for it.
pub(crate) fn run(path: PathBuf, output: Arc<AudioOutput>, cmds: Receiver<AudioCmd>, acked_gen: Arc<AtomicU64>) {
    let mut dec = match AudioDecoder::open(&path, None, output.sample_rate(), CHANNELS) {
        Ok(d) => d,
        Err(e) => {
            log::error!("audio decoder: {e:#}");
            return;
        }
    };
    let silence = vec![0.0f32; (output.sample_rate() / 50) as usize * CHANNELS as usize];

    loop {
        let wait = if output.queued_seconds() < TARGET_QUEUE_SECONDS { Duration::ZERO } else { Duration::from_millis(5) };
        match cmds.recv_timeout(wait) {
            Ok(AudioCmd::Seek { mut time, mut generation }) => {
                // Coalesce: only the latest seek matters.
                while let Ok(AudioCmd::Seek { time: t, generation: g }) = cmds.try_recv() {
                    (time, generation) = (t, g);
                }
                output.clear();
                if let Err(e) = dec.seek(time) {
                    log::warn!("{e:#}");
                }
                acked_gen.store(generation, Ordering::Release);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        while output.queued_seconds() < TARGET_QUEUE_SECONDS && cmds.is_empty() {
            match dec.next_chunk() {
                Ok(Some(chunk)) => output.push(&chunk.samples),
                // Past the end: pad with silence so the clock keeps running.
                Ok(None) => output.push(&silence),
                Err(e) => {
                    log::warn!("audio decode: {e:#}");
                    output.push(&silence);
                }
            }
        }
    }
}

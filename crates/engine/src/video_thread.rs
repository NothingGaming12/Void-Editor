//! Background video decoding with latest-wins seeking.

use crossbeam_channel::{Receiver, Sender, SendTimeoutError, TryRecvError};
use std::path::PathBuf;
use std::time::Duration;
use void_core::Time;
use void_media::{HwAccel, VideoDecoder, VideoFrame};

pub(crate) enum VideoCmd {
    /// Jump to `time`; frames sent afterwards carry `generation`.
    Seek { time: Time, generation: u64 },
    /// Continue decoding from the current position; frames carry `generation`.
    Play { generation: u64 },
    Pause,
}

pub(crate) struct TaggedFrame {
    pub generation: u64,
    pub frame: VideoFrame,
}

/// Runs until the command channel disconnects.
pub(crate) fn run(path: PathBuf, accel: HwAccel, cmds: Receiver<VideoCmd>, out: Sender<TaggedFrame>, notify: impl Fn()) {
    let mut dec = match VideoDecoder::open(&path, accel) {
        Ok(d) => d,
        Err(e) => {
            log::error!("video decoder: {e:#}");
            return;
        }
    };
    log::info!("video decoder: {:?}", dec.accel());

    let mut generation = 0;
    let mut playing = false;
    let mut eof = false;
    // A seek that still needs to be executed (only the latest one matters).
    let mut pending_seek: Option<Time> = Some(Time::ZERO);
    let mut pending_frame: Option<TaggedFrame> = None;

    loop {
        // Drain all commands; coalesce seeks so scrubbing never queues up.
        loop {
            match cmds.try_recv() {
                Ok(VideoCmd::Seek { time, generation: g }) => {
                    pending_seek = Some(time);
                    generation = g;
                    pending_frame = None;
                }
                Ok(VideoCmd::Play { generation: g }) => {
                    playing = true;
                    generation = g;
                    if let Some(f) = &mut pending_frame {
                        f.generation = g;
                    }
                }
                Ok(VideoCmd::Pause) => playing = false,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }

        if let Some(time) = pending_seek.take() {
            match dec.seek_exact(time).and_then(|f| f.map(|f| dec.take_frame(f)).transpose()) {
                Ok(Some(frame)) => {
                    eof = false;
                    pending_frame = Some(TaggedFrame { generation, frame });
                }
                Ok(None) => eof = true,
                Err(e) => log::warn!("seek to {time}: {e:#}"),
            }
        }

        if let Some(f) = pending_frame.take() {
            match out.send_timeout(f, Duration::from_millis(4)) {
                Ok(()) => notify(),
                Err(SendTimeoutError::Timeout(f)) => pending_frame = Some(f),
                Err(SendTimeoutError::Disconnected(_)) => return,
            }
            continue;
        }

        if playing && !eof {
            match dec.next_frame().and_then(|f| f.map(|f| dec.take_frame(f)).transpose()) {
                Ok(Some(frame)) => pending_frame = Some(TaggedFrame { generation, frame }),
                Ok(None) => eof = true,
                Err(e) => {
                    log::warn!("decode: {e:#}");
                    eof = true;
                }
            }
            continue;
        }

        // Idle: block until something happens.
        match cmds.recv() {
            Ok(VideoCmd::Seek { time, generation: g }) => {
                pending_seek = Some(time);
                generation = g;
            }
            Ok(VideoCmd::Play { generation: g }) => {
                playing = true;
                generation = g;
            }
            Ok(VideoCmd::Pause) => playing = false,
            Err(_) => return,
        }
    }
}

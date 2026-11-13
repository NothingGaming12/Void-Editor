//! Void Editor audio output and playback clock.
//!
//! [`AudioOutput`] wraps the platform device (cpal: ALSA/PipeWire on Linux,
//! WASAPI on Windows) behind a tiny API: push interleaved stereo f32 samples,
//! read back how much has actually been heard. That count is the master clock
//! for A/V sync. The multi-track mixer (Phase 5) will feed this same queue.

pub mod mix;
pub mod stretch;

use anyhow::{Context as _, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

/// Channels in the queue. Devices with more channels get stereo on the first two.
pub const CHANNELS: u16 = 2;

struct Shared {
    queue: Mutex<VecDeque<f32>>,
    playing: AtomicBool,
    /// Frames handed to the device since the last `clear`.
    frames_played: AtomicU64,
    /// Device output latency (callback → speaker), nanoseconds.
    latency_ns: AtomicU64,
    underruns: AtomicU64,
    /// When the last callback ran and how many frames it played, for
    /// interpolating the clock between callbacks.
    last_callback: Mutex<Option<(Instant, u64)>>,
    /// Audio-scrub snippet, played only while paused and never counted by the
    /// playback clock. A new snippet replaces the previous one.
    snippet: Mutex<VecDeque<f32>>,
}

pub struct AudioOutput {
    _stream: cpal::Stream,
    shared: Arc<Shared>,
    sample_rate: u32,
}

/// Output device chosen in the Preferences window (`None`: the system default).
static PREFERRED_DEVICE: Mutex<Option<String>> = Mutex::new(None);

/// Open `name` (an [`output_device_names`] entry) from now on instead of the
/// system default; `None` goes back to the default. Takes effect the next
/// time an output is opened (at start-up). A device that is gone falls back
/// to the default.
pub fn set_preferred_device(name: Option<String>) {
    *PREFERRED_DEVICE.lock() = name.filter(|n| !n.is_empty());
}

/// Names of the output devices of the default host (may take a moment: run
/// it off the UI thread).
pub fn output_device_names() -> Vec<String> {
    let host = cpal::default_host();
    let Ok(devices) = host.output_devices() else { return vec![] };
    let mut names: Vec<String> = devices.filter_map(|d| d.description().ok().map(|d| d.name().to_string())).collect();
    names.dedup();
    names
}

fn output_device(host: &cpal::Host) -> Option<cpal::Device> {
    let wanted = PREFERRED_DEVICE.lock().clone();
    if let Some(name) = wanted {
        let found = host
            .output_devices()
            .ok()
            .and_then(|mut ds| ds.find(|d| d.description().is_ok_and(|desc| desc.name() == name)));
        match found {
            Some(d) => return Some(d),
            None => log::warn!("audio output \"{name}\" not found; using the default device"),
        }
    }
    host.default_output_device()
}

impl AudioOutput {
    /// Open the output device: the preferred one ([`set_preferred_device`]), else the default.
    pub fn open() -> Result<Self> {
        let host = cpal::default_host();
        let device = output_device(&host).context("no audio output device")?;
        let config = device.default_output_config()?;
        log::info!("audio output: {:?} {config:?}", device.id().ok());
        let shared = Arc::new(Shared {
            queue: Mutex::new(VecDeque::with_capacity(48_000 * 2)),
            playing: AtomicBool::new(false),
            frames_played: AtomicU64::new(0),
            latency_ns: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            last_callback: Mutex::new(None),
            snippet: Mutex::new(VecDeque::new()),
        });
        let sample_rate = config.sample_rate();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(&device, config.into(), shared.clone()),
            cpal::SampleFormat::I16 => build::<i16>(&device, config.into(), shared.clone()),
            cpal::SampleFormat::I32 => build::<i32>(&device, config.into(), shared.clone()),
            cpal::SampleFormat::U16 => build::<u16>(&device, config.into(), shared.clone()),
            other => anyhow::bail!("unsupported output sample format {other}"),
        }?;
        stream.play()?;
        Ok(Self { _stream: stream, shared, sample_rate })
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Queue interleaved stereo samples.
    pub fn push(&self, samples: &[f32]) {
        self.shared.queue.lock().extend(samples.iter().copied());
    }

    /// Queued (not yet played) duration in seconds.
    pub fn queued_seconds(&self) -> f64 {
        self.shared.queue.lock().len() as f64 / (CHANNELS as f64 * self.sample_rate as f64)
    }

    /// Drop all queued audio and reset the played counter (on seek).
    pub fn clear(&self) {
        let mut q = self.shared.queue.lock();
        q.clear();
        self.shared.frames_played.store(0, Ordering::Release);
        *self.shared.last_callback.lock() = None;
    }

    /// Play a short stereo snippet now (audio scrubbing). Only audible while
    /// paused; replaces any snippet still playing.
    pub fn play_snippet(&self, samples: &[f32]) {
        let mut sn = self.shared.snippet.lock();
        sn.clear();
        sn.extend(samples.iter().copied());
    }

    /// Samples of the current snippet still waiting to be played.
    pub fn snippet_len(&self) -> usize {
        self.shared.snippet.lock().len()
    }

    pub fn set_playing(&self, playing: bool) {
        if playing {
            self.shared.snippet.lock().clear();
        }
        self.shared.playing.store(playing, Ordering::Release);
    }

    /// Seconds of audio actually heard since the last `clear` (latency-compensated).
    ///
    /// The device consumes audio in callback-sized chunks (often 10–20 ms), so
    /// the raw count advances in steps. We interpolate from the last callback
    /// with wall time, never past the end of the chunk it handed over.
    pub fn heard_seconds(&self) -> f64 {
        let rate = self.sample_rate as f64;
        let latency = self.shared.latency_ns.load(Ordering::Relaxed) as f64 * 1e-9;
        let last = *self.shared.last_callback.lock();
        let played = self.shared.frames_played.load(Ordering::Acquire) as f64 / rate;
        let Some((at, chunk)) = last else { return 0.0 };
        // `played` includes the last chunk; its start is `played - chunk`.
        let chunk = chunk as f64 / rate;
        let since = at.elapsed().as_secs_f64().min(chunk);
        (played - chunk + since - latency).max(0.0)
    }

    pub fn latency_seconds(&self) -> f64 {
        self.shared.latency_ns.load(Ordering::Relaxed) as f64 * 1e-9
    }

    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }
}

fn build<T>(device: &cpal::Device, config: cpal::StreamConfig, shared: Arc<Shared>) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let stream = device.build_output_stream(
        config,
        move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
            let ts = info.timestamp();
            if let Some(lat) = ts.playback.checked_duration_since(ts.callback) {
                shared.latency_ns.store(lat.as_nanos() as u64, Ordering::Relaxed);
            }
            let silence = T::from_sample(0.0f32);
            if !shared.playing.load(Ordering::Acquire) {
                // Paused: play the scrub snippet, if any (not part of the clock).
                match shared.snippet.try_lock() {
                    Some(mut sn) if !sn.is_empty() => {
                        for frame in out.chunks_mut(channels) {
                            let (l, r) = match (sn.pop_front(), sn.pop_front()) {
                                (Some(l), Some(r)) => (l, r),
                                _ => (0.0, 0.0),
                            };
                            for (i, s) in frame.iter_mut().enumerate() {
                                *s = T::from_sample(match i {
                                    0 => l,
                                    1 => r,
                                    _ => 0.0,
                                });
                            }
                        }
                    }
                    _ => out.fill(silence),
                }
                return;
            }
            // Never block the audio thread; a contended lock is a (rare) dropout.
            let Some(mut q) = shared.queue.try_lock() else {
                out.fill(silence);
                shared.underruns.fetch_add(1, Ordering::Relaxed);
                return;
            };
            let mut played = 0u64;
            for frame in out.chunks_mut(channels) {
                if q.len() < CHANNELS as usize {
                    frame.fill(silence);
                    continue;
                }
                let (l, r) = (q.pop_front().unwrap(), q.pop_front().unwrap());
                for (i, s) in frame.iter_mut().enumerate() {
                    *s = T::from_sample(match i {
                        0 => l,
                        1 => r,
                        _ => 0.0,
                    });
                }
                played += 1;
            }
            if played < (out.len() / channels) as u64 {
                shared.underruns.fetch_add(1, Ordering::Relaxed);
            }
            shared.frames_played.fetch_add(played, Ordering::AcqRel);
            if played > 0
                && let Some(mut last) = shared.last_callback.try_lock()
            {
                let now = Instant::now();
                // Diagnostic for clock stalls (device suspended / xrun storms).
                if let Some((prev, _)) = *last {
                    let gap = now - prev;
                    if gap.as_millis() > 100 {
                        log::warn!("audio callback gap of {} ms; playback clock stalled", gap.as_millis());
                    }
                }
                *last = Some((now, played));
            }
        },
        |err| log::warn!("audio stream: {err}"),
        None,
    )?;
    Ok(stream)
}

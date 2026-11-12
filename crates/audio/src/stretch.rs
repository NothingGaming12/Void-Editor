//! Pitch-preserving time-stretch (Rubber Band Library, GPL-2.0-or-later).
//!
//! [`Stretcher`] plays interleaved audio `speed` × as fast without changing
//! its pitch. It runs Rubber Band's real-time mode (fixed ratio, no study
//! pass), so the realtime audio worker and offline export drive the same
//! code with the same results: push source samples, pull output samples.
//!
//! The library is linked from the system (`librubberband`, a dependency of
//! FFmpeg's rubberband filter on Arch). Only the few C API functions used are
//! declared here.

use std::collections::VecDeque;
use std::os::raw::{c_double, c_float, c_int, c_uint};

#[allow(non_camel_case_types)]
type RubberBandState = *mut std::ffi::c_void;

const OPTION_PROCESS_REAL_TIME: c_int = 0x0000_0001;
const OPTION_THREADING_NEVER: c_int = 0x0001_0000;
const OPTION_CHANNELS_TOGETHER: c_int = 0x1000_0000;
/// R3 engine: much cleaner on speech and music than R2 ("faster"). Costs
/// 2–8.5% of a core per stereo stream in real time at 0.25×–10× (R2: 1.6–15%;
/// `cargo test -p void-audio --release bench_engines -- --ignored --nocapture`).
const OPTION_ENGINE_FINER: c_int = 0x2000_0000;
#[cfg(test)]
const OPTION_WINDOW_SHORT: c_int = 0x0010_0000;

#[link(name = "rubberband")]
unsafe extern "C" {
    fn rubberband_new(
        sample_rate: c_uint,
        channels: c_uint,
        options: c_int,
        time_ratio: c_double,
        pitch_scale: c_double,
    ) -> RubberBandState;
    fn rubberband_delete(state: RubberBandState);
    fn rubberband_reset(state: RubberBandState);
    fn rubberband_set_time_ratio(state: RubberBandState, ratio: c_double);
    fn rubberband_set_pitch_scale(state: RubberBandState, scale: c_double);
    fn rubberband_get_preferred_start_pad(state: RubberBandState) -> c_uint;
    fn rubberband_get_start_delay(state: RubberBandState) -> c_uint;
    fn rubberband_set_max_process_size(state: RubberBandState, samples: c_uint);
    fn rubberband_process(state: RubberBandState, input: *const *const c_float, samples: c_uint, last: c_int);
    fn rubberband_available(state: RubberBandState) -> c_int;
    fn rubberband_retrieve(state: RubberBandState, output: *const *mut c_float, samples: c_uint) -> c_uint;
}

/// Largest block handed to `rubberband_process` (real-time mode requires a bound).
const BLOCK: usize = 1024;

/// A pitch-preserving speed change of interleaved audio.
pub struct Stretcher {
    state: RubberBandState,
    channels: usize,
    speed: f64,
    /// Output frames still to drop after a reset (the library's start delay).
    discard: usize,
    /// Planar scratch buffers (the C API is planar).
    planar: Vec<Vec<f32>>,
    /// The final block was pushed; no more input until [`Self::reset`].
    finished: bool,
}

// SAFETY: the state is owned exclusively and used from one thread at a time.
unsafe impl Send for Stretcher {}

impl Stretcher {
    /// A stretcher for `channels`-channel audio at `rate` Hz played at `speed`
    /// (2 = twice as fast, same pitch). Ready for input (see [`Self::reset`]).
    pub fn new(rate: u32, channels: usize, speed: f64) -> Self {
        let options =
            OPTION_PROCESS_REAL_TIME | OPTION_THREADING_NEVER | OPTION_CHANNELS_TOGETHER | OPTION_ENGINE_FINER;
        Self::with_options(rate, channels, speed, options)
    }

    fn with_options(rate: u32, channels: usize, speed: f64, options: c_int) -> Self {
        // SAFETY: plain constructor; a null result means allocation failure.
        let state = unsafe { rubberband_new(rate, channels as c_uint, options, 1.0 / speed, 1.0) };
        assert!(!state.is_null(), "rubberband_new failed");
        unsafe { rubberband_set_max_process_size(state, BLOCK as c_uint) };
        let mut s = Self { state, channels, speed, discard: 0, planar: vec![Vec::new(); channels], finished: false };
        s.reset();
        s
    }

    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Play at `speed` from now on, with the pitch scaled by `pitch` (1 =
    /// kept; `speed` = follows the speed like a tape), and [`reset`](Self::reset).
    /// Reuses the library instance (a new one costs an allocation of its
    /// FFT tables); used at each piece of a speed ramp.
    pub fn retune(&mut self, speed: f64, pitch: f64) {
        self.speed = speed;
        // SAFETY: valid state; real-time mode allows changing both at any time.
        unsafe {
            rubberband_set_time_ratio(self.state, 1.0 / speed);
            rubberband_set_pitch_scale(self.state, pitch);
        }
        self.reset();
    }

    /// Forget all input (after a seek). The first output frame afterwards
    /// lines up with the first frame pushed: the library's preferred padding
    /// goes in first and its start delay is dropped from the output.
    pub fn reset(&mut self) {
        // SAFETY: valid state.
        let (pad, delay) = unsafe {
            rubberband_reset(self.state);
            (rubberband_get_preferred_start_pad(self.state) as usize, rubberband_get_start_delay(self.state) as usize)
        };
        self.finished = false;
        self.discard = delay;
        let zeros = vec![0f32; BLOCK * self.channels];
        let mut left = pad;
        while left > 0 {
            let n = left.min(BLOCK);
            self.process(&zeros[..n * self.channels], false);
            left -= n;
        }
    }

    /// Feed interleaved source samples. `last` marks the end of the input
    /// (flushes the tail).
    pub fn push(&mut self, interleaved: &[f32], last: bool) {
        if self.finished {
            return;
        }
        let blocks: Vec<&[f32]> = interleaved.chunks(BLOCK * self.channels).collect();
        if blocks.is_empty() && last {
            self.process(&[], true);
        }
        for (i, b) in blocks.iter().enumerate() {
            self.process(b, last && i + 1 == blocks.len());
        }
        self.finished = last;
    }

    fn process(&mut self, interleaved: &[f32], last: bool) {
        let frames = interleaved.len() / self.channels;
        for (c, p) in self.planar.iter_mut().enumerate() {
            p.clear();
            p.extend(interleaved.iter().skip(c).step_by(self.channels));
        }
        let ptrs: Vec<*const f32> = self.planar.iter().map(|p| p.as_ptr()).collect();
        // SAFETY: `channels` planar buffers of `frames` samples each, frames ≤ BLOCK.
        unsafe { rubberband_process(self.state, ptrs.as_ptr(), frames as c_uint, last as c_int) };
    }

    /// Whether everything pushed has been retrieved after the final block.
    pub fn drained(&self) -> bool {
        self.finished && unsafe { rubberband_available(self.state) } <= 0
    }

    /// Move up to `max_frames` output frames (interleaved) to `out`. Returns
    /// the frames moved; 0 means more input is needed (or it's drained).
    pub fn pull(&mut self, out: &mut VecDeque<f32>, max_frames: usize) -> usize {
        let mut moved = 0;
        while moved < max_frames {
            // SAFETY: valid state.
            let avail = unsafe { rubberband_available(self.state) };
            if avail <= 0 {
                break;
            }
            let n = (avail as usize).min(BLOCK);
            for p in &mut self.planar {
                p.clear();
                p.resize(n, 0.0);
            }
            let ptrs: Vec<*mut f32> = self.planar.iter_mut().map(|p| p.as_mut_ptr()).collect();
            // SAFETY: `channels` planar buffers with room for `n` samples.
            let got = unsafe { rubberband_retrieve(self.state, ptrs.as_ptr(), n as c_uint) } as usize;
            let skip = self.discard.min(got);
            self.discard -= skip;
            let take = (got - skip).min(max_frames - moved);
            for i in skip..skip + take {
                for p in &self.planar {
                    out.push_back(p[i]);
                }
            }
            moved += take;
            if skip + take < got {
                // Over `max_frames`: keep the rest for the next call.
                for i in skip + take..got {
                    for p in &self.planar {
                        out.push_back(p[i]);
                    }
                }
                moved += got - skip - take;
                break;
            }
        }
        moved
    }
}

impl Drop for Stretcher {
    fn drop(&mut self) {
        // SAFETY: created by rubberband_new, deleted once.
        unsafe { rubberband_delete(self.state) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stereo sine at `hz`, `secs` long, 48 kHz.
    fn sine(hz: f64, secs: f64) -> Vec<f32> {
        let n = (secs * 48_000.0) as usize;
        (0..n)
            .flat_map(|i| {
                let v = (0.5 * (2.0 * std::f64::consts::PI * hz * i as f64 / 48_000.0).sin()) as f32;
                [v, v]
            })
            .collect()
    }

    /// Positive-going zero crossings per second of the left channel.
    fn frequency(stereo: &[f32]) -> f64 {
        let left: Vec<f32> = stereo.iter().step_by(2).copied().collect();
        let crossings = left.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        crossings as f64 / (left.len() as f64 / 48_000.0)
    }

    fn stretch_all(input: &[f32], speed: f64, block: usize) -> Vec<f32> {
        let mut s = Stretcher::new(48_000, 2, speed);
        let mut out = VecDeque::new();
        let chunks: Vec<&[f32]> = input.chunks(block * 2).collect();
        for (i, c) in chunks.iter().enumerate() {
            s.push(c, i + 1 == chunks.len());
            s.pull(&mut out, usize::MAX);
        }
        while !s.drained() {
            if s.pull(&mut out, usize::MAX) == 0 {
                break;
            }
        }
        out.into()
    }

    #[test]
    fn keeps_pitch_and_changes_length() {
        let input = sine(440.0, 4.0);
        for speed in [0.5, 2.0, 1.5] {
            let out = stretch_all(&input, speed, 1024);
            // The whole input comes out; the flushed tail may run up to 0.5 s long (playback
            // reads by count from an aligned start, so it never sees it).
            let expected = input.len() as f64 / speed;
            let extra = out.len() as f64 - expected;
            assert!((-960.0..48_000.0).contains(&extra), "{speed}×: {} samples, expected {expected}", out.len());
            // Skip the edges (fades/transients) when measuring pitch.
            let mid = &out[(out.len() / 4) & !1..(out.len() * 3 / 4) & !1];
            let hz = frequency(mid);
            assert!((hz - 440.0).abs() < 5.0, "{speed}×: {hz:.1} Hz");
        }
    }

    #[test]
    fn output_is_aligned_with_input() {
        // A click at 1.0 s of input appears at 1.0 / speed s of output.
        let mut input = vec![0f32; 48_000 * 2 * 3];
        for i in 0..48 {
            input[(48_000 + i) * 2] = 0.9;
            input[(48_000 + i) * 2 + 1] = 0.9;
        }
        let out = stretch_all(&input, 2.0, 700);
        let peak = out.iter().step_by(2).enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
        let expected = 24_000.0;
        assert!((peak as f64 - expected).abs() < 480.0, "click at frame {peak}, expected ~{expected}");
    }

    /// CPU per engine and speed (not a correctness test).
    #[test]
    #[ignore]
    fn bench_engines() {
        let input = sine(330.0, 20.0);
        for (name, extra) in [
            ("R3", OPTION_ENGINE_FINER),
            ("R3 short", OPTION_ENGINE_FINER | OPTION_WINDOW_SHORT),
            ("R2", 0),
            ("R2 together", OPTION_CHANNELS_TOGETHER),
        ] {
            for speed in [0.25, 0.5, 2.0, 4.0, 10.0] {
                let opts = OPTION_PROCESS_REAL_TIME | OPTION_THREADING_NEVER | extra;
                let mut s = Stretcher::with_options(48_000, 2, speed, opts);
                let t = std::time::Instant::now();
                let mut out = VecDeque::new();
                for c in input.chunks(2048) {
                    s.push(c, false);
                    s.pull(&mut out, usize::MAX);
                    out.clear();
                }
                let el = t.elapsed().as_secs_f64();
                // Output seconds rendered = 20 / speed.
                println!("{name:12} {speed}x: {:.2}% of a core", el / (20.0 / speed) * 100.0);
            }
        }
    }

    #[test]
    fn chunking_does_not_change_the_output() {
        // The realtime worker and export pull in different block sizes.
        let input = sine(330.0, 2.0);
        let a = stretch_all(&input, 1.5, 1024);
        let b = stretch_all(&input, 1.5, 317);
        let n = a.len().min(b.len());
        let max = a[..n].iter().zip(&b[..n]).map(|(x, y)| (x - y).abs()).fold(0f32, f32::max);
        assert!(max < 1e-4, "max difference {max}");
    }
}

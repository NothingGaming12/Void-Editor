//! Lock-free counters shared between engine threads and the UI.

use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub(crate) struct DecodeStats {
    /// Frames produced for playback.
    pub play_frames: AtomicU64,
    /// Playback frames that took longer than one timeline frame to produce.
    pub play_slow: AtomicU64,
    /// Worst playback frame production time, microseconds.
    pub play_max_us: AtomicU64,
    /// Scrub requests answered from the cache.
    pub cache_hits: AtomicU64,
    pub cache_frames: AtomicU64,
    pub cache_bytes: AtomicU64,
    /// Hardware ↔ software decoder decisions taken.
    pub decoder_switches: AtomicU64,
    /// Times playback fell behind the clock and jumped ahead to resync.
    pub catchups: AtomicU64,
    /// Current playback clock (timeline ticks), published by the player so the
    /// decoder can tell when it has fallen behind.
    pub clock: std::sync::atomic::AtomicI64,
    /// Time spent mixing, and frames mixed (for the mixer CPU figure).
    pub audio_render_ns: AtomicU64,
    pub audio_render_frames: AtomicU64,
    /// Worst time to render one audio chunk, microseconds.
    pub audio_render_max_us: AtomicU64,
    /// What playback is decoding for the current clip, and why.
    pub source: parking_lot::Mutex<String>,
}

impl DecodeStats {
    pub fn record_play(&self, us: u64, budget_us: u64) {
        self.play_frames.fetch_add(1, Ordering::Relaxed);
        if us > budget_us {
            self.play_slow.fetch_add(1, Ordering::Relaxed);
        }
        self.play_max_us.fetch_max(us, Ordering::Relaxed);
    }

    pub fn reset(&self) {
        for c in [
            &self.play_frames,
            &self.play_slow,
            &self.play_max_us,
            &self.cache_hits,
            &self.catchups,
            &self.audio_render_ns,
            &self.audio_render_frames,
            &self.audio_render_max_us,
        ] {
            c.store(0, Ordering::Relaxed);
        }
    }
}

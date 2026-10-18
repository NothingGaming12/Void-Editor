//! Void Editor engine: playback scheduling, decode threads and A/V sync.
//!
//! Phase 1 plays a single file. The timeline-aware scheduler, frame cache and
//! proxy manager build on the same pieces in later phases.

mod audio_thread;
mod player;
mod video_thread;

pub use player::{Player, PlayerStats};

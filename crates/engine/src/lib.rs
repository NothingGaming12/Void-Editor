//! Void Editor engine: timeline playback, decode threads, frame cache, A/V sync
//! and background thumbnails.

mod audio_render;
mod audio_thread;
mod cache;
pub mod export;
mod player;
mod proxy;
mod stats;
mod thumbs;
mod video_thread;
mod waveform;

pub use audio_render::{MixLevels, TimelineAudio};
pub use player::{Player, PlayerStats};
pub use proxy::{ProxyManager, ProxyResolution, ProxyStatus, playback_risk, proxy_path};
pub use thumbs::{THUMB_HEIGHT, THUMB_WIDTH, Thumbnail, ThumbnailWorker};
pub use waveform::{Peaks, WaveformCache};

use anyhow::{Context, Result};
use std::path::Path;
use void_core::{Source, SourceAudio, SourceVideo};

/// Probe a file into a project [`Source`] (id assigned by the project).
pub fn probe_source(path: &Path) -> Result<Source> {
    let info = void_media::probe(path)?;
    let video = info.video_streams().next().map(|v| SourceVideo {
        width: v.width,
        height: v.height,
        frame_rate: v.frame_rate,
        codec: v.codec.clone(),
        bit_rate: v.bit_rate,
    });
    let audio = info
        .audio_streams()
        .map(|a| SourceAudio {
            stream: a.index,
            channels: a.channels,
            sample_rate: a.sample_rate,
            title: a.title.clone(),
        })
        .collect();
    let name = path.file_name().context("no file name")?.to_string_lossy().into_owned();
    Ok(Source { id: 0, path: path.to_owned(), name, duration: info.duration, video, audio })
}

//! Void Editor engine: timeline playback, decode threads, frame cache, A/V sync
//! and background thumbnails.

mod audio_render;
mod audio_thread;
mod cache;
pub mod export;
pub mod media_link;
mod player;
mod proxy;
mod stats;
mod thumbs;
mod video_thread;
mod waveform;

pub use audio_render::{MixLevels, TimelineAudio};
pub use player::{Player, PlayerStats};
pub use proxy::{ProxyManager, ProxyResolution, ProxyStatus, fingerprint, playback_risk, proxy_path};
pub use thumbs::{THUMB_HEIGHT, THUMB_WIDTH, Thumbnail, ThumbnailWorker};
pub use waveform::{Peaks, WaveformCache};

use anyhow::{Context, Result};
use std::path::Path;
use std::sync::Arc;
use void_core::{Project, Source, SourceAudio, SourceId, SourceVideo};

/// Sources whose file is missing (offline until relinked).
pub fn offline_sources(project: &Project) -> Vec<SourceId> {
    project.sources.iter().filter(|s| !s.path.exists()).map(|s| s.id).collect()
}

/// The project as the playback workers see it: clips of offline sources
/// removed, so they play as gaps (black / silence) instead of stopping
/// playback on a decode error. The editable project keeps every clip.
pub(crate) fn without_offline(project: Arc<Project>) -> Arc<Project> {
    let offline = offline_sources(&project);
    if offline.is_empty() {
        return project;
    }
    let mut p = (*project).clone();
    for t in &mut p.tracks {
        t.clips.retain(|c| !offline.contains(&c.source));
    }
    Arc::new(p)
}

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
    // Absolute, so the project can store it relative to its own file later.
    let path = path.canonicalize().with_context(|| format!("{}", path.display()))?;
    let fingerprint = Some(fingerprint(&path)?);
    Ok(Source { id: 0, path, name, duration: info.duration, video, audio, fingerprint })
}

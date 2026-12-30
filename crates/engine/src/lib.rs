//! Void Editor engine: timeline playback, decode threads, frame cache, A/V sync
//! and background thumbnails.

mod audio_render;
mod audio_thread;
mod cache;
pub mod disk_cache;
mod duck;
pub mod export;
pub mod lock;
pub mod media_link;
mod player;
mod proxy;
pub mod queue;
pub mod reverse;
pub mod silence;
pub mod size_fit;
mod sounds;
mod stats;
mod text_layers;
mod thumbs;
mod transitions;
mod video_thread;
mod waveform;

pub use audio_render::{MixLevels, TimelineAudio};
pub use player::{Player, PlayerStats, ShownLayer};
pub use proxy::{
    ProxyManager, ProxyResolution, ProxyStatus, fingerprint, low_space_message as proxy_low_space_message,
    playback_risk, proxy_path,
};
pub use reverse::{ReverseManager, ReverseStatus};
pub use sounds::{
    Snapshot as SoundSnapshot, SoundEntry, SoundLibrary, cache_path as sound_cache_path,
    decode_preview as decode_sound_preview, is_sound_file,
};
pub use text_layers::{PictureCache, TextPicture, TextPictures, render_picture, text_of};
pub use thumbs::{THUMB_HEIGHT, THUMB_WIDTH, Thumbnail, ThumbnailWorker};
pub use waveform::{Peaks, WaveformCache};

use anyhow::{Context, Result};
use std::path::Path;
use std::sync::Arc;
use void_core::{Project, Rational, Source, SourceAudio, SourceId, SourceVideo, Time, VideoKind};

/// Sources whose file is missing (offline until relinked).
pub fn offline_sources(project: &Project) -> Vec<SourceId> {
    project.sources.iter().filter(|s| !s.path.exists()).map(|s| s.id).collect()
}

/// The project as one video track's worker sees it: the other video tracks'
/// clips removed, so `top_video_at` resolves only this layer (cuts, pre-roll
/// and scrubbing all stay per layer).
///
/// A track with transitions plays as two sub-lanes
/// ([`void_core::Track::resolved_lanes`]): clips joined by a transition
/// alternate between them, each extended over its transitions, so both
/// pictures of a transition are decoded at once by two ordinary workers.
/// `sub` picks the sub-lane; a track without transitions is all in sub-lane 0.
pub(crate) fn only_track(project: Arc<Project>, track: void_core::TrackId, sub: usize) -> Arc<Project> {
    let has_text = project.tracks.iter().flat_map(|t| &t.clips).any(|c| c.is_synthetic());
    let others =
        project.tracks.iter().any(|t| t.kind == void_core::TrackKind::Video && t.id != track && !t.clips.is_empty());
    let transitions = project.track(track).is_some_and(|t| t.has_transitions());
    if !others && !has_text && !transitions && sub == 0 {
        return project;
    }
    let mut p = (*project).clone();
    for t in &mut p.tracks {
        if t.kind == void_core::TrackKind::Video {
            if t.id == track {
                // Text and shape clips have no frames to decode; the player and compositor draw them.
                if t.clips.iter().any(|c| c.is_synthetic()) {
                    t.clips.retain(|c| !c.is_synthetic());
                }
                if transitions || sub != 0 {
                    let [a, b] = t.resolved_lanes();
                    t.clips = (if sub == 0 { a } else { b }).into();
                }
            } else {
                // Not `clear()`: that would first copy the shared list.
                t.clips = Default::default();
            }
        }
    }
    Arc::new(p)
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
        // Only tracks that change get their own copy of the shared list.
        if t.clips.iter().any(|c| offline.contains(&c.source)) {
            t.clips.retain(|c| !offline.contains(&c.source));
        }
    }
    Arc::new(p)
}

/// Probe a file into a project [`Source`] (id assigned by the project).
pub fn probe_source(path: &Path) -> Result<Source> {
    probe_source_noted(path).map(|(source, _)| source)
}

/// [`probe_source`], plus a note for the user when the video's frame timing
/// is unusual (audit bug 10): a variable frame rate, a rate the container
/// misreports, or a raw stream without timestamps. The source's rate is
/// then the measured one ([`void_media::measure_timing`]); a constant-rate
/// file whose timestamps agree with its reported rate is unchanged.
pub fn probe_source_noted(path: &Path) -> Result<(Source, Option<String>)> {
    let info = void_media::probe(path)?;
    let mut video = info.video_streams().next().map(|v| SourceVideo {
        width: v.width,
        height: v.height,
        frame_rate: v.frame_rate,
        codec: v.codec.clone(),
        bit_rate: v.bit_rate,
        kind: video_kind(&v.codec, v.frame_count),
    });
    // A still has no length of its own: clips of it start at the default
    // image length (the app overrides it from its settings) and can be
    // trimmed to any length.
    let mut duration = match video.as_ref().map(|v| v.kind) {
        Some(VideoKind::Still) => Time::from_seconds(DEFAULT_STILL_SECONDS),
        // A picture that starts late is the clip's start, so what the sound
        // has before it is not part of the length.
        _ => match info.video_streams().next().map(|v| Time::from_seconds(v.start_offset)) {
            Some(late) if late > Time::from_seconds(0.1) && late < info.duration => info.duration - late,
            _ => info.duration,
        },
    };
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut note = None;
    if let Some(v) = video.as_mut().filter(|v| v.kind == VideoKind::Video)
        && let Ok(Some(timing)) = void_media::measure_timing(path)
    {
        let reported = v.frame_rate;
        v.frame_rate = timing.frame_rate;
        let fps = fps_label(timing.frame_rate);
        if let Some(d) = timing.duration.filter(|_| duration <= Time::ZERO) {
            duration = d;
        }
        note = if timing.duration.is_some() {
            Some(format!(
                "{file_name}: a raw video stream without timestamps, timed at {fps} fps. Remuxing it into MP4 or MKV makes seeking reliable."
            ))
        } else if timing.variable {
            Some(format!(
                "{file_name}: variable frame rate (about {fps} fps). Playback follows its timestamps; reverse renders and frame steps use {fps} fps."
            ))
        } else if timing.misreported {
            Some(format!(
                "{file_name}: the file says {} fps but its frames come at {fps} fps; using {fps}.",
                fps_label(reported)
            ))
        } else {
            None
        };
    }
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
    let path = void_core::file::canonical(path).with_context(|| format!("{}", path.display()))?;
    let fingerprint = Some(fingerprint(&path)?);
    Ok((Source { id: 0, path, name, duration, video, audio, fingerprint }, note))
}

/// A frame rate for people: "30", "29.97", "23.976".
pub fn fps_label(r: Rational) -> String {
    if r.is_whole() {
        return (r.num / r.den.max(1)).to_string();
    }
    let s = format!("{:.3}", r.as_f64());
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Decode the picture of a still image (PNG, JPEG, WebP, GIF frame): RGBA
/// when it has alpha or is RGB/palette, so transparency is kept.
pub fn decode_still(path: &Path) -> Result<void_media::VideoFrame> {
    let mut dec = void_media::VideoDecoder::open(path, void_media::HwAccel::Software)?;
    let f = dec.next_frame()?.with_context(|| format!("{}: no picture", path.display()))?;
    dec.take_frame(f)
}

/// Default length of a still image placed on the timeline.
pub const DEFAULT_STILL_SECONDS: f64 = 5.0;

/// Image codecs are stills (one frame) or animations (GIF/WebP/APNG with
/// several frames); everything else, including multi-frame MJPEG, is video.
pub fn video_kind(codec: &str, frame_count: i64) -> VideoKind {
    match codec {
        "gif" | "webp" | "apng" if frame_count > 1 => VideoKind::Animated,
        "png" | "mjpeg" | "webp" | "gif" | "apng" | "bmp" | "tiff" | "qoi" | "jpegxl" if frame_count <= 1 => {
            VideoKind::Still
        }
        _ => VideoKind::Video,
    }
}

/// A clip's colour grade for the compositor, with its LUT loaded (once; see
/// `void_core::lut::load_cached`). `None` when the clip has no correction.
/// A LUT whose file is missing or unreadable is left out, so the clip
/// still plays with its sliders. Preview and export both call this.
pub fn grade_of(luts: &[void_core::LutEntry], clip: &void_core::Clip) -> Option<void_render::Grade> {
    let params = clip.color.filter(|c| !c.off)?;
    let lut = params
        .lut
        .filter(|_| params.has_lut())
        .and_then(|u| luts.iter().find(|l| l.id == u.id))
        .and_then(|l| void_core::lut::load_cached(&l.path));
    let grade = void_render::Grade { params, lut };
    grade.is_active().then_some(grade)
}

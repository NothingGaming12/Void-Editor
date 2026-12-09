//! Inspect a media file: every video and audio stream, so multi-track OBS
//! recordings can be split into separate timeline tracks on import.

use anyhow::{Context as _, Result};
use ffmpeg_next::{codec, format, media};
use std::path::Path;
use void_core::{Rational, Time};

#[derive(Clone, Debug)]
pub struct MediaInfo {
    pub duration: Time,
    pub streams: Vec<StreamInfo>,
}

#[derive(Clone, Debug)]
pub enum StreamInfo {
    Video(VideoStreamInfo),
    Audio(AudioStreamInfo),
}

#[derive(Clone, Debug)]
pub struct VideoStreamInfo {
    pub index: usize,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub frame_rate: Rational,
    pub time_base: Rational,
    pub pixel_format: String,
    pub frame_count: i64,
    /// Average bitrate in bit/s: the stream's own, else the container's (0 if unknown).
    pub bit_rate: u64,
    /// Colour tags as FFmpeg names them ("bt709", "tv", "left", ...; "unknown" if untagged).
    pub color: ColorTags,
}

#[derive(Clone, Debug, Default)]
pub struct ColorTags {
    pub matrix: String,
    pub range: String,
    pub transfer: String,
    pub primaries: String,
    pub chroma_location: String,
}

#[derive(Clone, Debug)]
pub struct AudioStreamInfo {
    pub index: usize,
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u32,
    /// Stream title / handler name, e.g. "Mic" — helps name tracks on import.
    pub title: Option<String>,
}

impl MediaInfo {
    pub fn video_streams(&self) -> impl Iterator<Item = &VideoStreamInfo> {
        self.streams.iter().filter_map(|s| match s {
            StreamInfo::Video(v) => Some(v),
            _ => None,
        })
    }

    pub fn audio_streams(&self) -> impl Iterator<Item = &AudioStreamInfo> {
        self.streams.iter().filter_map(|s| match s {
            StreamInfo::Audio(a) => Some(a),
            _ => None,
        })
    }
}

pub fn probe(path: &Path) -> Result<MediaInfo> {
    crate::init();
    let input = format::input(path).with_context(|| format!("opening {}", path.display()))?;
    let duration = Time::from_pts(input.duration().max(0), Rational::new(1, ffmpeg_next::ffi::AV_TIME_BASE as i64));

    let mut streams = Vec::new();
    for stream in input.streams() {
        let params = stream.parameters();
        let raw = unsafe { &*params.as_ptr() };
        let codec = codec::Id::from(raw.codec_id).name().to_string();
        // Cover art in audio files (MP3, M4A, FLAC) is a one-picture "video"
        // stream; it isn't picture content for the timeline.
        let attached_pic =
            unsafe { (*stream.as_ptr()).disposition } & ffmpeg_next::ffi::AV_DISPOSITION_ATTACHED_PIC != 0;
        match params.medium() {
            media::Type::Video if attached_pic => {}
            media::Type::Video => {
                let frame_rate = crate::rational(stream.avg_frame_rate());
                let time_base = crate::rational(stream.time_base());
                let frame_count = match stream.frames() {
                    n if n > 0 => n,
                    _ => (duration.as_seconds() * frame_rate.as_f64()).round() as i64,
                };
                let pixel_format = format::Pixel::from(unsafe {
                    std::mem::transmute::<i32, ffmpeg_next::ffi::AVPixelFormat>(raw.format)
                });
                streams.push(StreamInfo::Video(VideoStreamInfo {
                    index: stream.index(),
                    codec,
                    width: raw.width as u32,
                    height: raw.height as u32,
                    frame_rate,
                    time_base,
                    pixel_format: format!("{pixel_format:?}").to_lowercase(),
                    frame_count,
                    bit_rate: if raw.bit_rate > 0 { raw.bit_rate as u64 } else { input.bit_rate().max(0) as u64 },
                    color: color_tags(raw),
                }));
            }
            media::Type::Audio => {
                let meta = stream.metadata();
                let title = meta.get("title").or_else(|| meta.get("handler_name")).map(str::to_string);
                streams.push(StreamInfo::Audio(AudioStreamInfo {
                    index: stream.index(),
                    codec,
                    sample_rate: raw.sample_rate as u32,
                    channels: raw.ch_layout.nb_channels as u32,
                    title,
                }));
            }
            _ => {}
        }
    }
    Ok(MediaInfo { duration, streams })
}

fn color_tags(p: &ffmpeg_next::ffi::AVCodecParameters) -> ColorTags {
    use ffmpeg_next::ffi as sys;
    fn name(ptr: *const std::os::raw::c_char) -> String {
        if ptr.is_null() {
            return "unknown".into();
        }
        unsafe { std::ffi::CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
    }
    unsafe {
        ColorTags {
            matrix: name(sys::av_color_space_name(p.color_space)),
            range: name(sys::av_color_range_name(p.color_range)),
            transfer: name(sys::av_color_transfer_name(p.color_trc)),
            primaries: name(sys::av_color_primaries_name(p.color_primaries)),
            chroma_location: name(sys::av_chroma_location_name(p.chroma_location)),
        }
    }
}

/// The exact number of frames in the first video stream of `path`: the
/// container's own count where it stores one (MP4, MOV), else the stream's
/// packets counted (Matroska and WebM store no count; [`probe`]'s estimate
/// from the container duration also counts the audio track's encoder
/// padding, one frame too many after an AAC soundtrack). Demuxes only, no
/// decoding. `None` when the file has no video stream.
pub fn count_video_frames(path: &Path) -> Result<Option<u64>> {
    crate::init();
    let mut input = format::input(path).with_context(|| format!("opening {}", path.display()))?;
    let Some(stream) = input.streams().best(media::Type::Video) else {
        return Ok(None);
    };
    if stream.frames() > 0 {
        return Ok(Some(stream.frames() as u64));
    }
    let index = stream.index();
    let mut count = 0u64;
    for (s, _) in input.packets() {
        if s.index() == index {
            count += 1;
        }
    }
    Ok(Some(count))
}

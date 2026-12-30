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
    /// Seconds from the container's start (its earliest stream) to this
    /// stream's first frame; 0 when they start together or it can't be told.
    /// The `ffmpeg` program seeks and times frames from the container's
    /// start, the editor from the stream's own.
    pub start_offset: f64,
    /// Seconds from this stream's first frame to its end (the stream's own
    /// duration, not the container's: an audio track often runs on a few
    /// milliseconds past the last picture). `None` when the file stores none.
    pub duration: Option<f64>,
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

    // SAFETY: a plain field of the open context.
    let input_start = unsafe { (*input.as_ptr()).start_time };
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
                let orientation = match crate::Orientation::of_parameters(raw) {
                    // Pictures carry it inside (EXIF): only decoding tells.
                    o if o.is_upright() && frame_count <= 1 => picture_orientation(path),
                    o => o,
                };
                let (width, height) = orientation.size(raw.width as u32, raw.height as u32);
                let pixel_format = format::Pixel::from(unsafe {
                    std::mem::transmute::<i32, ffmpeg_next::ffi::AVPixelFormat>(raw.format)
                });
                streams.push(StreamInfo::Video(VideoStreamInfo {
                    index: stream.index(),
                    codec,
                    width,
                    height,
                    frame_rate,
                    time_base,
                    pixel_format: format!("{pixel_format:?}").to_lowercase(),
                    frame_count,
                    bit_rate: if raw.bit_rate > 0 { raw.bit_rate as u64 } else { input.bit_rate().max(0) as u64 },
                    color: color_tags(raw),
                    start_offset: start_offset(stream.start_time(), stream.time_base(), input_start),
                    duration: stream_duration(stream.duration(), stream.time_base()),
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

/// The orientation stored inside a picture; upright if it doesn't decode.
fn picture_orientation(path: &Path) -> crate::Orientation {
    let open = || crate::VideoDecoder::open(path, crate::HwAccel::Software);
    match open().and_then(|mut d| Ok(d.next_frame()?.map(|_| d.shown_orientation()))) {
        Ok(Some(o)) => o,
        _ => crate::Orientation::default(),
    }
}

/// A stream's start relative to the container's (`AV_TIME_BASE` units), in
/// seconds; 0 when either is unknown.
fn start_offset(stream_start: i64, tb: ffmpeg_next::Rational, input_start: i64) -> f64 {
    let none = ffmpeg_next::ffi::AV_NOPTS_VALUE;
    if stream_start == none || input_start == none || tb.denominator() == 0 {
        return 0.0;
    }
    let s = stream_start as f64 * tb.numerator() as f64 / tb.denominator() as f64;
    (s - input_start as f64 / ffmpeg_next::ffi::AV_TIME_BASE as f64).max(0.0)
}

/// A stream's own duration in seconds, `None` when unknown.
fn stream_duration(duration: i64, tb: ffmpeg_next::Rational) -> Option<f64> {
    (duration > 0 && duration != ffmpeg_next::ffi::AV_NOPTS_VALUE && tb.denominator() != 0)
        .then(|| duration as f64 * tb.numerator() as f64 / tb.denominator() as f64)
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

/// How a video stream's frames are really timed, measured from its packets
/// ([`measure_timing`]).
#[derive(Clone, Debug, PartialEq)]
pub struct VideoTiming {
    /// The rate frame maths should use: the container's average where the
    /// timestamps agree with it (constant-rate files keep exactly what
    /// [`probe`] reports), else the measured one.
    pub frame_rate: Rational,
    /// Frames come at uneven intervals (phone and screen captures). Playback
    /// and seeking follow the timestamps; frame maths use `frame_rate`.
    pub variable: bool,
    /// The container's average rate disagrees with the frames' timing (for
    /// example a raw `.h264` stream reported at 25 or 60 fps holding 30 fps).
    pub misreported: bool,
    /// The stream's length where the container knows none (a raw elementary
    /// stream without timestamps): its frames counted.
    pub duration: Option<Time>,
}

/// Video packets whose timestamps [`measure_timing`] looks at (about 10 s
/// at 60 fps). Raw streams without timestamps are read to the end.
const TIMING_SAMPLE: usize = 600;

/// Measure the first video stream's real frame timing from its packets
/// (demuxing only, no decoding): the intervals between the presentation
/// timestamps of the first [`TIMING_SAMPLE`] frames, or the packet durations
/// of a stream without timestamps. `None` without a video stream or with
/// too few frames to tell (stills); the caller then keeps [`probe`]'s rate.
pub fn measure_timing(path: &Path) -> Result<Option<VideoTiming>> {
    crate::init();
    let mut input = format::input(path).with_context(|| format!("opening {}", path.display()))?;
    let Some(stream) = input.streams().best(media::Type::Video) else {
        return Ok(None);
    };
    let index = stream.index();
    let tb = crate::rational(stream.time_base());
    let reported = crate::rational(stream.avg_frame_rate());
    if !tb.is_valid() {
        return Ok(None);
    }
    let (mut pts, mut durations, mut no_pts) = (vec![], vec![], 0usize);
    for (s, packet) in input.packets() {
        if s.index() != index {
            continue;
        }
        match packet.pts() {
            Some(p) => pts.push(p),
            None => no_pts += 1,
        }
        if packet.duration() > 0 {
            durations.push(packet.duration());
        }
        // A stream with timestamps needs only a sample; one without is
        // counted to the end for its length.
        if pts.len() >= TIMING_SAMPLE {
            break;
        }
    }
    Ok(timing_of(tb, reported, &mut pts, &mut durations, no_pts))
}

/// [`measure_timing`]'s maths on the collected packet timestamps and
/// durations (in `tb` units).
fn timing_of(
    tb: Rational,
    reported: Rational,
    pts: &mut [i64],
    durations: &mut [i64],
    no_pts: usize,
) -> Option<VideoTiming> {
    let seconds = |ticks: f64| ticks * tb.num as f64 / tb.den as f64;
    let differs = |fps: f64| !reported.is_sane_fps() || (reported.as_f64() - fps).abs() / fps > 0.01;
    if pts.len() < 3 {
        // No timestamps (a raw elementary stream): the parser's packet
        // durations give the rate, and their count the length.
        if no_pts < 3 || durations.len() < 3 {
            return None;
        }
        durations.sort_unstable();
        let fps = 1.0 / seconds(durations[durations.len() / 2] as f64);
        let frame_rate = Rational::from_measured_fps(fps)?;
        let duration = Time::from_frame(no_pts as i64, frame_rate);
        return Some(VideoTiming { frame_rate, variable: false, misreported: differs(fps), duration: Some(duration) });
    }
    pts.sort_unstable();
    let deltas: Vec<i64> = pts.windows(2).map(|w| w[1] - w[0]).filter(|d| *d > 0).collect();
    if deltas.len() < 2 {
        return None;
    }
    let mut sorted = deltas.clone();
    sorted.sort_unstable();
    let median = sorted[sorted.len() / 2] as f64;
    // Uneven: more than 2 % of the intervals off the usual one by more than
    // a fifth of a frame (and more than the time base's rounding).
    let tolerance = (median * 0.2).max(1.5);
    let uneven = deltas.iter().filter(|&&d| (d as f64 - median).abs() > tolerance).count();
    let variable = uneven * 50 > deltas.len() && uneven >= 2;
    let span = seconds((pts[pts.len() - 1] - pts[0]) as f64);
    let mean = (pts.len() - 1) as f64 / span;
    if !variable {
        // The usual interval, averaged over the regular ones: a few dropped
        // frames (longer gaps) don't lower it, and a 1 ms time base's
        // 16/17 ms steps average to 59.94.
        let regular: Vec<i64> = deltas.iter().copied().filter(|&d| (d as f64 - median).abs() <= tolerance).collect();
        let fps = regular.len() as f64 / seconds(regular.iter().sum::<i64>() as f64);
        if !differs(fps) {
            return Some(VideoTiming { frame_rate: reported, variable, misreported: false, duration: None });
        }
        let frame_rate = Rational::from_measured_fps(fps)?;
        return Some(VideoTiming { frame_rate, variable, misreported: true, duration: None });
    }
    // Variable: the container's average covers the whole file, the sample
    // only its start; prefer it where it is plausible. A rate within 2 % of
    // a standard one (a phone's "30 fps" averaging 29.8) is taken as that.
    let average =
        if reported.is_sane_fps() && (reported.as_f64() - mean).abs() / mean < 0.25 { reported.as_f64() } else { mean };
    let frame_rate = Rational::nearest_standard(average, 0.02).or_else(|| Rational::from_measured_fps(average))?;
    Some(VideoTiming { frame_rate, variable, misreported: differs(mean) && differs(average), duration: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timing(tb: Rational, reported: Rational, pts: &[i64]) -> Option<VideoTiming> {
        timing_of(tb, reported, &mut pts.to_vec(), &mut [], 0)
    }

    #[test]
    fn constant_rate_files_keep_their_reported_rate() {
        // 60 fps in 1/15360 (256 ticks a frame), in B-frame order.
        let pts: Vec<i64> = (0..300).map(|n: i64| (n ^ 1) * 256).collect();
        let t = timing(Rational::new(1, 15360), Rational::new(60, 1), &pts).unwrap();
        assert_eq!(
            t,
            VideoTiming { frame_rate: Rational::new(60, 1), variable: false, misreported: false, duration: None }
        );
        // 59.94 in Matroska's 1 ms time base: 16/17 ms steps are still even.
        let pts: Vec<i64> = (0..300).map(|n| (n as f64 * 1001.0 / 60.0).round() as i64).collect();
        let t = timing(Rational::new(1, 1000), Rational::new(60000, 1001), &pts).unwrap();
        assert_eq!((t.frame_rate, t.variable, t.misreported), (Rational::new(60000, 1001), false, false));
    }

    #[test]
    fn a_few_dropped_frames_keep_a_constant_rate() {
        // 60 fps in 1/90000 with a dropped frame every 60 (OBS under load).
        let pts: Vec<i64> = (0..330).filter(|n| n % 60 != 59).map(|n| n * 1500).collect();
        let t = timing(Rational::new(1, 90000), Rational::new(60, 1), &pts).unwrap();
        assert_eq!((t.frame_rate, t.variable, t.misreported), (Rational::new(60, 1), false, false));
    }

    #[test]
    fn a_misreported_rate_is_replaced_by_the_measured_one() {
        let pts: Vec<i64> = (0..300).map(|n| n * 3000).collect(); // 30 fps in 1/90000
        let t = timing(Rational::new(1, 90000), Rational::new(60, 1), &pts).unwrap();
        assert_eq!((t.frame_rate, t.variable, t.misreported), (Rational::new(30, 1), false, true));
    }

    #[test]
    fn uneven_intervals_are_variable() {
        // A phone: mostly 30 fps with a slow stretch (20 fps), averaging ~28.
        let mut pts = vec![];
        let mut t = 0;
        for n in 0..300 {
            pts.push(t);
            t += if (100..140).contains(&n) { 4500 } else { 3000 };
        }
        let mean = 299.0 / (pts[299] as f64 / 90000.0);
        let t = timing(Rational::new(1, 90000), Rational::new(0, 0), &pts).unwrap();
        assert!(t.variable);
        assert!((t.frame_rate.as_f64() - mean).abs() < 0.01, "{} vs {mean}", t.frame_rate);
        // The container's average (over the whole file) wins where it is plausible.
        let t = timing(Rational::new(1, 90000), Rational::new(2999, 100), &pts).unwrap();
        assert_eq!((t.frame_rate, t.variable), (Rational::new(30, 1), true));
    }

    #[test]
    fn raw_streams_are_timed_by_their_packet_durations() {
        let t = timing_of(Rational::new(1, 1_200_000), Rational::new(25, 1), &mut [], &mut [40_000; 120], 120).unwrap();
        assert_eq!(t.frame_rate, Rational::new(30, 1));
        assert!(t.misreported && !t.variable);
        assert_eq!(t.duration, Some(Time::from_seconds(4.0)));
    }

    #[test]
    fn too_few_frames_say_nothing() {
        assert_eq!(timing(Rational::new(1, 25), Rational::new(25, 1), &[0, 1]), None);
    }
}

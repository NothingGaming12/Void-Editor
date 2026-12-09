//! Export settings: codecs, containers, audio formats, quality tiers, size
//! presets, framing and [`ExportSettings`] itself.

use std::path::PathBuf;
use void_core::{Rational, Time};

/// Audio sample rate of exports.
pub const AUDIO_RATE: u32 = 48_000;

/// Video codec of an export (H.264, HEVC, AV1); which encoder writes it is
/// the hardware backend layer's choice ([`void_media::backend`]).
pub use void_media::backend::VideoCodec as Codec;

/// How the video bitrate is spent.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum RateMode {
    /// Average bitrate with a 1.25× peak cap (the default).
    #[default]
    Vbr,
    /// Constant bitrate (min = max = target).
    Cbr,
}

/// Video file container, chosen by the output file's extension.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Container {
    #[default]
    Mp4,
    Mkv,
    Mov,
}

impl Container {
    pub const ALL: [Container; 3] = [Container::Mp4, Container::Mkv, Container::Mov];

    pub fn label(self) -> &'static str {
        match self {
            Container::Mp4 => "MP4",
            Container::Mkv => "MKV",
            Container::Mov => "MOV",
        }
    }

    pub fn parse(s: &str) -> Option<Container> {
        Container::ALL.into_iter().find(|c| c.ext() == s)
    }

    pub fn ext(self) -> &'static str {
        match self {
            Container::Mp4 => "mp4",
            Container::Mkv => "mkv",
            Container::Mov => "mov",
        }
    }

    /// Audio codecs this container can hold (the ones we offer).
    pub fn supports(self, audio: AudioFormat) -> bool {
        match self {
            Container::Mp4 | Container::Mov => matches!(audio, AudioFormat::Aac | AudioFormat::Mp3),
            Container::Mkv => !matches!(audio, AudioFormat::Wav),
        }
    }
}

/// Audio codec, for the soundtrack of a video or an audio-only file.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum AudioFormat {
    #[default]
    Aac,
    Mp3,
    Opus,
    Flac,
    Wav,
}

impl AudioFormat {
    pub const ALL: [AudioFormat; 5] =
        [AudioFormat::Mp3, AudioFormat::Opus, AudioFormat::Wav, AudioFormat::Flac, AudioFormat::Aac];

    pub fn label(self) -> &'static str {
        match self {
            AudioFormat::Aac => "AAC",
            AudioFormat::Mp3 => "MP3",
            AudioFormat::Opus => "Opus",
            AudioFormat::Flac => "FLAC",
            AudioFormat::Wav => "WAV",
        }
    }

    /// Settings key.
    pub fn key(self) -> &'static str {
        match self {
            AudioFormat::Aac => "aac",
            AudioFormat::Mp3 => "mp3",
            AudioFormat::Opus => "opus",
            AudioFormat::Flac => "flac",
            AudioFormat::Wav => "wav",
        }
    }

    pub fn parse(s: &str) -> Option<AudioFormat> {
        AudioFormat::ALL.into_iter().find(|f| f.key() == s)
    }

    /// File extension of a stand-alone file (AAC goes in an `.m4a`).
    pub fn ext(self) -> &'static str {
        match self {
            AudioFormat::Aac => "m4a",
            AudioFormat::Mp3 => "mp3",
            AudioFormat::Opus => "opus",
            AudioFormat::Flac => "flac",
            AudioFormat::Wav => "wav",
        }
    }

    pub fn lossless(self) -> bool {
        matches!(self, AudioFormat::Flac | AudioFormat::Wav)
    }

    /// Default bitrate (kbit/s per stereo stream) of a lossy codec.
    pub fn default_kbps(self, streams: usize) -> u32 {
        match self {
            AudioFormat::Aac if streams > 1 => 256,
            AudioFormat::Aac | AudioFormat::Mp3 => 320,
            AudioFormat::Opus => 160,
            AudioFormat::Flac | AudioFormat::Wav => 0,
        }
    }

    /// Bitrate for a simple-mode quality tier (0 for lossless codecs).
    pub fn tier_kbps(self, q: Quality) -> u32 {
        let (small, balanced, high) = match self {
            AudioFormat::Aac | AudioFormat::Mp3 => (128, 192, 320),
            AudioFormat::Opus => (64, 112, 192),
            AudioFormat::Flac | AudioFormat::Wav => return 0,
        };
        match q {
            Quality::Small => small,
            Quality::Balanced => balanced,
            Quality::High => high,
        }
    }

    /// Bitrate range the encoder accepts, kbit/s (`None` for lossless).
    pub fn kbps_range(self) -> Option<(u32, u32)> {
        match self {
            AudioFormat::Aac | AudioFormat::Mp3 => Some((64, 320)),
            AudioFormat::Opus => Some((32, 256)),
            AudioFormat::Flac | AudioFormat::Wav => None,
        }
    }

    /// ffmpeg encoder arguments (without the bitrate).
    pub(super) fn encoder_args(self) -> &'static [&'static str] {
        match self {
            AudioFormat::Aac => &["-c:a", "aac"],
            AudioFormat::Mp3 => &["-c:a", "libmp3lame"],
            AudioFormat::Opus => &["-c:a", "libopus"],
            AudioFormat::Flac => &["-c:a", "flac", "-sample_fmt", "s32", "-bits_per_raw_sample", "24"],
            AudioFormat::Wav => &["-c:a", "pcm_s24le"],
        }
    }
}

/// Simple-mode quality, named by what it does to the file size.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Quality {
    Small,
    #[default]
    Balanced,
    High,
}

impl Quality {
    pub const ALL: [Quality; 3] = [Quality::Small, Quality::Balanced, Quality::High];

    pub fn label(self) -> &'static str {
        match self {
            Quality::Small => "Small file",
            Quality::Balanced => "Balanced",
            Quality::High => "High quality",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Quality::Small => "Smallest file; fine for sharing and quick uploads",
            Quality::Balanced => "Good for YouTube: it re-encodes, so this is a clean source",
            Quality::High => "Largest file; for masters and fast game motion",
        }
    }

    /// Video bitrate relative to the size-based default (24 Mbit/s H.264 at 1080p60).
    pub fn video_scale(self) -> f64 {
        match self {
            Quality::Small => 0.5,
            Quality::Balanced => 1.0,
            Quality::High => 2.0,
        }
    }

    /// Settings key.
    pub fn key(self) -> &'static str {
        match self {
            Quality::Small => "small",
            Quality::Balanced => "balanced",
            Quality::High => "high",
        }
    }

    pub fn parse(s: &str) -> Option<Quality> {
        Quality::ALL.into_iter().find(|q| q.key() == s)
    }
}

/// An output width or height the encoders accept: clamped to 16..=16384 and
/// rounded down to even (NV12 and H.264/HEVC chroma need even sizes). Every
/// export size goes through this, so a hand-edited or odd size can never
/// reach the NV12 converter or `ffmpeg`.
pub fn even_dim(v: u32) -> u32 {
    v.clamp(16, 16384) & !1
}

/// Output size and frame rate.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Preset {
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
    /// Frames per second, whole (60), or the nominal rate of an NTSC one
    /// (`ntsc`: 60 = 59.94).
    pub fps: i64,
    /// The rate is `fps` × 1000/1001: 23.976, 29.97, 59.94, 119.88 ([`Preset::rate`]).
    pub ntsc: bool,
    /// Default video bitrate / cap (kbit/s) per codec: (H.264, HEVC).
    pub bitrate_kbps: (u32, u32),
}

impl Preset {
    /// YouTube 1080p60: 2× YouTube's 12 Mbit/s upload recommendation, so the
    /// upload isn't the quality bottleneck before YouTube re-encodes.
    pub const YOUTUBE_1080P60: Preset = Preset {
        name: "YouTube 1080p60",
        width: 1920,
        height: 1080,
        fps: 60,
        ntsc: false,
        bitrate_kbps: (24_000, 16_000),
    };
    /// Shorts / TikTok: 1080×1920 vertical, same pixel rate as 1080p60.
    pub const SHORTS_1080X1920: Preset = Preset {
        name: "YouTube Shorts 1080×1920 60 fps",
        width: 1080,
        height: 1920,
        fps: 60,
        ntsc: false,
        bitrate_kbps: (24_000, 16_000),
    };
    /// 1080p120: twice the frames, ~1.7× the bitrate (inter-frame redundancy rises with fps).
    pub const P1080_120: Preset =
        Preset { name: "1080p120", width: 1920, height: 1080, fps: 120, ntsc: false, bitrate_kbps: (40_000, 28_000) };

    pub const ALL: [Preset; 3] = [Preset::YOUTUBE_1080P60, Preset::SHORTS_1080X1920, Preset::P1080_120];
    pub const MATCH_PROJECT: &'static str = "Match project";

    /// The project's own size and frame rate. Bitrate scales from the 1080p60
    /// default by pixel count and by (fps/60)^0.77 (120 fps → 1.7×, as above).
    pub fn matching(width: u32, height: u32, fps: i64) -> Preset {
        let (width, height) = (even_dim(width), even_dim(height));
        let scale = (width as f64 * height as f64) / (1920.0 * 1080.0) * (fps.max(1) as f64 / 60.0).powf(0.77);
        let kbps = |base: f64| ((base * scale).round() as u32).clamp(2_000, 200_000);
        Preset {
            name: Self::MATCH_PROJECT,
            width,
            height,
            fps: fps.max(1),
            ntsc: false,
            bitrate_kbps: (kbps(24_000.0), kbps(16_000.0)),
        }
    }

    /// [`Preset::matching`] at a rational rate: an NTSC rate (x000/1001)
    /// exactly, any other one rounded to whole frames per second.
    pub fn matching_rate(width: u32, height: u32, rate: Rational) -> Preset {
        let (fps, ntsc) = split_rate(rate);
        Preset { ntsc, ..Preset::matching(width, height, fps) }
    }

    /// This rate at another size (the bitrate follows the size).
    pub fn resized(&self, width: u32, height: u32) -> Preset {
        Preset { ntsc: self.ntsc, ..Preset::matching(width, height, self.fps) }
    }

    /// The exact frame rate.
    pub fn rate(&self) -> Rational {
        rate_of(self.fps, self.ntsc)
    }

    /// The rate for people and settings files: "60", "29.97", "23.976".
    pub fn rate_label(&self) -> String {
        rate_label(self.fps, self.ntsc)
    }

    pub fn default_kbps(&self, codec: Codec) -> u32 {
        match codec {
            Codec::H264 => self.bitrate_kbps.0,
            // AV1 gets HEVC's bitrate: a little more efficient in theory,
            // but hardware AV1 encoders don't reach that at speed.
            Codec::Hevc | Codec::Av1 => self.bitrate_kbps.1,
        }
    }
}

/// The frame rate `fps`, × 1000/1001 when `ntsc`.
pub fn rate_of(fps: i64, ntsc: bool) -> Rational {
    if ntsc { Rational::new(fps * 1000, 1001) } else { Rational::new(fps, 1) }
}

/// A rate as (nominal whole rate, NTSC): 30000/1001 is (30, true), 60/1 is
/// (60, false); any other fraction is rounded to whole frames per second.
pub fn split_rate(rate: Rational) -> (i64, bool) {
    let r = rate.reduced();
    if r.den == 1001 && r.num % 1000 == 0 && r.num > 0 {
        (r.num / 1000, true)
    } else {
        ((r.as_f64().round() as i64).clamp(1, 1000), false)
    }
}

/// "60", "29.97", "23.976", "119.88".
pub fn rate_label(fps: i64, ntsc: bool) -> String {
    if !ntsc {
        return fps.to_string();
    }
    let s = format!("{:.3}", rate_of(fps, true).as_f64());
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Read a rate as written by [`rate_label`] or as a fraction: "60",
/// "29.97", "30000/1001", "23.976". `None` for anything else (0, text).
pub fn parse_rate(s: &str) -> Option<(i64, bool)> {
    let s = s.trim();
    if let Ok(n) = s.parse::<i64>() {
        return (1..=1000).contains(&n).then_some((n, false));
    }
    let rate = match s.split_once('/') {
        Some((n, d)) => Rational::new(n.trim().parse().ok()?, d.trim().parse().ok()?),
        None => {
            let f: f64 = s.parse().ok()?;
            Rational::nearest_standard(f, 0.0005)?
        }
    };
    rate.is_sane_fps().then(|| split_rate(rate)).filter(|(n, ntsc)| *ntsc || rate.reduced().den == 1 && *n > 0)
}

/// How the timeline frame is placed in an output of a different aspect ratio.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Framing {
    /// Fill the output, cutting off the sides (or top/bottom). `offset` moves
    /// the window: −1 = left/top edge, 0 = centre, 1 = right/bottom edge.
    Crop { offset: f32 },
    /// Show the whole frame with black bars.
    Fit,
}

#[derive(Clone, Debug)]
pub struct ExportSettings {
    pub path: PathBuf,
    pub preset: Preset,
    pub codec: Codec,
    /// Average video bitrate (kbit/s); the peak is capped at 1.25×.
    pub bitrate_kbps: u32,
    /// Timeline range; `None` = the whole timeline.
    pub range: Option<(Time, Time)>,
    /// One AAC stream per audible audio track instead of a stereo mixdown.
    pub separate_audio: bool,
    pub framing: Framing,
    /// With [`Framing::Fit`]: fill the bars with a blurred, scaled-to-fill
    /// copy of the picture (these settings) instead of black.
    pub fit_blur: Option<void_core::BlurFill>,
    /// Use the software encoder (x264 / x265 / SVT-AV1) if no hardware
    /// encoder works, or if the hardware encoder fails mid-export.
    pub software_fallback: bool,
    /// Force the software encoder (testing / user choice).
    pub force_software: bool,
    pub rate_mode: RateMode,
    /// Soundtrack codec of a video (the container must support it).
    pub audio_format: AudioFormat,
    /// Soundtrack bitrate (kbit/s per stream); `None` = the codec's default.
    pub audio_kbps: Option<u32>,
    /// Write only the mixed audio (`path`'s extension picks the format, which
    /// is `audio_format`); no video is rendered.
    pub audio_only: bool,
    /// Fit under this many bytes ([`crate::size_fit`]): the export chooses
    /// its own size, frame rate and bitrates at the start, checks the real
    /// file and re-encodes smaller if it came out over. Video exports only.
    pub size_limit: Option<u64>,
    /// YouTube chapters text to write next to the file once it is finished
    /// ([`write_chapters_beside`](super::write_chapters_beside)); never written for a failed or cancelled
    /// export (audit bug 15). Not stored with queued jobs: the queue fills
    /// it in when a job starts.
    pub chapters: Option<String>,
}

impl Default for ExportSettings {
    /// YouTube 1080p60 H.264 MP4, whole timeline, mixdown, AAC.
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            preset: Preset::YOUTUBE_1080P60,
            codec: Codec::H264,
            bitrate_kbps: Preset::YOUTUBE_1080P60.bitrate_kbps.0,
            range: None,
            separate_audio: false,
            framing: Framing::Crop { offset: 0.0 },
            fit_blur: None,
            software_fallback: true,
            force_software: false,
            rate_mode: RateMode::Vbr,
            audio_format: AudioFormat::Aac,
            audio_kbps: None,
            audio_only: false,
            size_limit: None,
            chapters: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ntsc_rates_are_exact_and_whole_ones_unchanged() {
        assert_eq!(Preset::YOUTUBE_1080P60.rate(), Rational::new(60, 1));
        let p = Preset::matching_rate(1920, 1080, Rational::new(30000, 1001));
        assert_eq!((p.fps, p.ntsc, p.rate(), p.rate_label()), (30, true, Rational::new(30000, 1001), "29.97".into()));
        // The same bitrate as the whole rate it is nominally.
        assert_eq!(p.bitrate_kbps, Preset::matching(1920, 1080, 30).bitrate_kbps);
        assert_eq!(Preset::matching_rate(1920, 1080, Rational::new(60, 1)), Preset::matching(1920, 1080, 60));
        // A fraction that isn't NTSC rounds, as before.
        assert_eq!(Preset::matching_rate(1920, 1080, Rational::new(25, 2)).rate(), Rational::new(13, 1));
        assert_eq!(p.resized(1080, 1920).rate(), Rational::new(30000, 1001));
        for (fps, label) in [(24, "23.976"), (30, "29.97"), (60, "59.94"), (120, "119.88")] {
            assert_eq!(rate_label(fps, true), label);
            assert_eq!(parse_rate(label), Some((fps, true)));
            assert_eq!(parse_rate(&format!("{}/1001", fps * 1000)), Some((fps, true)));
            assert_eq!(split_rate(rate_of(fps, true)), (fps, true));
        }
        assert_eq!(parse_rate("60"), Some((60, false)));
        assert_eq!(parse_rate("60/1"), Some((60, false)));
        for bad in ["0", "match", "", "-30", "29.5", "1/0"] {
            assert_eq!(parse_rate(bad), None, "{bad}");
        }
    }

    #[test]
    fn output_sizes_are_made_even() {
        assert_eq!(even_dim(1921), 1920);
        assert_eq!(even_dim(0), 16);
        assert_eq!(even_dim(u32::MAX), 16384);
        let p = Preset::matching(1081, 1919, 60);
        assert_eq!((p.width, p.height), (1080, 1918));
    }

    #[test]
    fn matching_preset_scales_bitrate() {
        let p = Preset::matching(1920, 1080, 60);
        assert_eq!(p.bitrate_kbps, Preset::YOUTUBE_1080P60.bitrate_kbps);
        assert_eq!(Preset::matching(1080, 1920, 60).bitrate_kbps, p.bitrate_kbps, "same pixel rate");
        let p120 = Preset::matching(1920, 1080, 120);
        assert!((p120.bitrate_kbps.0 as f64 / 24_000.0 - 1.7).abs() < 0.02);
        assert_eq!(Preset::matching(1280, 720, 30).fps, 30);
    }

    #[test]
    fn quality_tiers() {
        assert_eq!(Quality::parse("small"), Some(Quality::Small));
        assert_eq!(Quality::parse("nope"), None);
        assert!(Quality::Small.video_scale() < Quality::Balanced.video_scale());
        assert!(Quality::Balanced.video_scale() < Quality::High.video_scale());
        for f in AudioFormat::ALL {
            let (s, b, h) = (f.tier_kbps(Quality::Small), f.tier_kbps(Quality::Balanced), f.tier_kbps(Quality::High));
            assert!(f.lossless() && (s, b, h) == (0, 0, 0) || s < b && b < h, "{f:?}");
            if let Some((lo, hi)) = f.kbps_range() {
                assert!((lo..=hi).contains(&s) && (lo..=hi).contains(&h), "{f:?} tiers inside the encoder's range");
            }
            assert_eq!(AudioFormat::parse(f.key()), Some(f));
        }
    }
}

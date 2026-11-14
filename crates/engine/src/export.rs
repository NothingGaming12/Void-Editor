//! Export: render the timeline from the **original** media to an MP4/MKV file.
//!
//! Pipeline (background thread, its own GPU device and decoders):
//! 1. **Audio** is mixed offline with [`TimelineAudio`] (the same code as live
//!    playback) to raw f32 files: one stereo mixdown, or one per audible
//!    audio track with *separate tracks*.
//! 2. **Video**: for each output frame, the source frame at that timeline time
//!    (same mapping as the preview) is decoded from the original (one decode
//!    thread per video track, a few frames ahead), the layers are composited by
//!    the preview's [`Compositor`] (with crop/fit for other aspect ratios), and
//!    converted to NV12 BT.709 limited range on the GPU ([`Nv12Converter`]).
//! 3. Frames are piped to an `ffmpeg` child that encodes (VAAPI H.264/HEVC,
//!    or x264/x265), adds the audio as AAC 48 kHz and muxes with
//!    `+faststart`. The output is tagged BT.709 / limited range.
//!
//! The file is written as `<name>.partial.<ext>` and renamed only on success;
//! cancel or failure deletes it. Partial files are listed in a registry so a
//! crash or kill is cleaned up on the next start ([`cleanup_stale`]).

use crate::audio_render::{CHANNELS, TimelineAudio};
use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{Duration, Instant};
use void_core::{Project, Rational, SourceId, Time, TrackKind};
use void_media::backend::{self as hw, Backend, EncodeParams};
use void_media::process::{die_with_parent, process_alive};
use void_media::{HwAccel, VideoDecoder, VideoFrame, guard};
use void_render::{Compositor, Layer, Nv12Converter, YuvImage};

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
    fn encoder_args(self) -> &'static [&'static str] {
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
    pub fps: i64,
    /// Default video bitrate / cap (kbit/s) per codec: (H.264, HEVC).
    pub bitrate_kbps: (u32, u32),
}

impl Preset {
    /// YouTube 1080p60: 2× YouTube's 12 Mbit/s upload recommendation, so the
    /// upload isn't the quality bottleneck before YouTube re-encodes.
    pub const YOUTUBE_1080P60: Preset =
        Preset { name: "YouTube 1080p60", width: 1920, height: 1080, fps: 60, bitrate_kbps: (24_000, 16_000) };
    /// Shorts / TikTok: 1080×1920 vertical, same pixel rate as 1080p60.
    pub const SHORTS_1080X1920: Preset = Preset {
        name: "YouTube Shorts 1080×1920 60 fps",
        width: 1080,
        height: 1920,
        fps: 60,
        bitrate_kbps: (24_000, 16_000),
    };
    /// 1080p120: twice the frames, ~1.7× the bitrate (inter-frame redundancy rises with fps).
    pub const P1080_120: Preset =
        Preset { name: "1080p120", width: 1920, height: 1080, fps: 120, bitrate_kbps: (40_000, 28_000) };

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
            bitrate_kbps: (kbps(24_000.0), kbps(16_000.0)),
        }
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
    /// ([`write_chapters_beside`]); never written for a failed or cancelled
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

/// Write `text` as the chapters file of the finished export `output`:
/// `<name>.txt`, or when a different file of that name already exists (the
/// user's notes, an older export's chapters), the first free `<name>
/// chapters.txt`, `<name> chapters 2.txt`, ... An existing file with the same
/// text is reused. Never overwrites anything (audit bug 15). Returns the
/// file used.
pub fn write_chapters_beside(output: &Path, text: &str) -> std::io::Result<PathBuf> {
    let stem = output.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "chapters".into());
    let dir = output.parent().unwrap_or(Path::new(""));
    for n in 0.. {
        let name = match n {
            0 => format!("{stem}.txt"),
            1 => format!("{stem} chapters.txt"),
            n => format!("{stem} chapters {n}.txt"),
        };
        let path = dir.join(name);
        if std::fs::read_to_string(&path).is_ok_and(|t| t == text) {
            return Ok(path);
        }
        // `create_new` fails if the file appeared meanwhile: never a replace.
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(text.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!("an unbounded range always finds a free name")
}

/// Estimated size of the finished file in bytes, for the dialog. Video is the
/// bitrate × duration (VBR usually lands a little under it); audio is its
/// bitrate × duration × streams, or the PCM rate for WAV (24-bit) and about
/// 60 % of that for FLAC. `audio_streams` is the number of audio streams
/// written (1 for a mixdown).
pub fn estimate_size(s: &ExportSettings, seconds: f64, audio_streams: usize) -> u64 {
    let seconds = seconds.max(0.0);
    let streams = if s.audio_only { 1 } else { audio_streams } as f64;
    let audio_bps = match s.audio_format {
        AudioFormat::Wav => AUDIO_RATE as f64 * 2.0 * 3.0 * 8.0,
        AudioFormat::Flac => AUDIO_RATE as f64 * 2.0 * 3.0 * 8.0 * 0.6,
        f => s.audio_kbps.unwrap_or_else(|| f.default_kbps(audio_streams)) as f64 * 1000.0,
    };
    let audio = audio_bps / 8.0 * seconds * streams;
    if s.audio_only {
        return audio as u64;
    }
    let video = s.bitrate_kbps as f64 * 1000.0 / 8.0 * seconds;
    // Container overhead (index, interleaving): about 1 %.
    ((video + audio) * 1.01) as u64
}

/// Where an export is.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Preparing,
    Audio,
    Video,
    Finishing,
    Done,
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct ExportProgress {
    pub phase: Phase,
    pub frames_done: u64,
    pub frames_total: u64,
    /// "VAAPI H.264" / "x264 (VAAPI unavailable: …)".
    pub encoder: String,
    pub started: Instant,
    /// When the video phase started (for speed / ETA).
    pub video_started: Option<Instant>,
    /// Audio-only export: no video phase, so the audio mix is the progress.
    pub audio_only: bool,
    /// Fraction of the audio mix rendered, 0..1.
    pub audio_done: f32,
    /// While reversed clips are being rendered (see [`crate::reverse`]): how
    /// far along that is, 0..1.
    pub reversing: Option<f32>,
    /// With a size limit: the settings chosen to fit it ("To fit 10 MB:
    /// 720p30, …"), and a retry when the file came out over.
    pub fit: Option<String>,
}

impl ExportProgress {
    /// Overall fraction 0..1 (audio counts as the first 5%).
    pub fn fraction(&self) -> f32 {
        match self.phase {
            Phase::Preparing => 0.0,
            Phase::Audio if self.audio_only => 0.95 * self.audio_done,
            Phase::Audio => 0.02,
            Phase::Video => 0.05 + 0.93 * self.frames_done as f32 / self.frames_total.max(1) as f32,
            Phase::Finishing => 0.99,
            Phase::Done => 1.0,
            _ => self.frames_done as f32 / self.frames_total.max(1) as f32,
        }
    }

    /// Frames per second of the video phase so far.
    pub fn fps(&self) -> f64 {
        self.video_started.map_or(0.0, |t| self.frames_done as f64 / t.elapsed().as_secs_f64().max(1e-3))
    }

    pub fn eta(&self) -> Option<Duration> {
        let fps = self.fps();
        (fps > 0.0 && self.phase == Phase::Video)
            .then(|| Duration::from_secs_f64((self.frames_total - self.frames_done) as f64 / fps))
    }
}

/// A running export.
pub struct ExportJob {
    pub progress: Arc<Mutex<ExportProgress>>,
    cancel: Arc<AtomicBool>,
    pub settings: ExportSettings,
}

impl ExportJob {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn finished(&self) -> bool {
        matches!(self.progress.lock().phase, Phase::Done | Phase::Cancelled | Phase::Failed(_))
    }

    /// Cancel and wait until the worker has stopped the encoder and removed
    /// the partial file (at most `timeout`). Used on quit. Returns whether it finished.
    pub fn cancel_and_wait(&self, timeout: Duration) -> bool {
        self.cancel();
        let until = Instant::now() + timeout;
        while !self.finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.finished()
    }
}

/// Start exporting `project` in the background. `notify` is called on progress.
pub fn start_export(
    project: Arc<Project>,
    mut settings: ExportSettings,
    notify: impl Fn() + Send + 'static,
) -> ExportJob {
    // Odd or absurd sizes never reach the NV12 converter or ffmpeg.
    settings.preset.width = even_dim(settings.preset.width);
    settings.preset.height = even_dim(settings.preset.height);
    settings.preset.fps = settings.preset.fps.clamp(1, 1000);
    let progress = Arc::new(Mutex::new(ExportProgress {
        phase: Phase::Preparing,
        frames_done: 0,
        frames_total: 0,
        encoder: String::new(),
        started: Instant::now(),
        video_started: None,
        audio_only: settings.audio_only,
        audio_done: 0.0,
        reversing: None,
        fit: None,
    }));
    let cancel = Arc::new(AtomicBool::new(false));
    let s = settings.clone();
    spawn_job(progress.clone(), cancel.clone(), notify, move |p, c, n| run(&project, &s, p, c, n));
    ExportJob { progress, cancel, settings }
}

/// Run `job` on the export thread and turn its outcome into the final
/// [`Phase`]. A panic anywhere in it (audit bug 3) ends as
/// `Phase::Failed("internal error in the export: ...")` instead of a job
/// stuck in its last phase; `run` has already removed the partial file and
/// the temp folder by then.
fn spawn_job(
    progress: Arc<Mutex<ExportProgress>>,
    cancel: Arc<AtomicBool>,
    notify: impl Fn() + Send + 'static,
    job: impl FnOnce(&Mutex<ExportProgress>, &AtomicBool, &dyn Fn()) -> Result<()> + Send + 'static,
) {
    // Shared with the reset below; a Mutex so `notify` needn't be `Sync`.
    let notify = Arc::new(Mutex::new(notify));
    let (p, c, nn) = (progress.clone(), cancel, notify.clone());
    let on_panic = move |e: guard::Panicked| {
        progress.lock().phase = Phase::Failed(e.to_string());
        (notify.lock())();
    };
    let spawned = guard::spawn_with(
        "export",
        "the export",
        move || {
            let n = || (nn.lock())();
            let result = guard::catch("the export", || job(&p, &c, &n)).unwrap_or_else(|e| Err(e.into()));
            let mut pr = p.lock();
            pr.phase = match result {
                Ok(()) => Phase::Done,
                Err(e) if c.load(Ordering::Relaxed) && !e.is::<guard::Panicked>() => Phase::Cancelled,
                Err(e) => {
                    log::error!("export failed: {e:#}");
                    Phase::Failed(format!("{e:#}"))
                }
            };
            drop(pr);
            n();
        },
        on_panic.clone(),
    );
    if let Err(e) = spawned {
        on_panic(guard::Panicked { what: "the export".into(), message: format!("couldn't start a thread: {e}") });
    }
}

/// Timeline range to export: `range` clamped to the timeline, snapped to frames.
pub fn export_range(project: &Project, settings: &ExportSettings) -> (Time, Time) {
    let fps = Rational::new(settings.preset.fps, 1);
    let end = project.duration();
    let (a, b) = settings.range.unwrap_or((Time::ZERO, end));
    let snap = |t: Time| Time::from_frame(t.to_frame(fps), fps);
    (snap(a.max(Time::ZERO)), snap(b.min(end)))
}

/// Number of audio streams an export writes: one per audible audio track
/// with separate tracks, else one mixdown.
pub fn audio_stream_count(project: &Project, s: &ExportSettings) -> usize {
    if !s.separate_audio || s.audio_only {
        return 1;
    }
    let tracks: Vec<_> = project.tracks_of(TrackKind::Audio).collect();
    let audible = void_audio::mix::audible(&tracks.iter().map(|t| (t.mute, t.solo)).collect::<Vec<_>>());
    audible.iter().filter(|a| **a).count().max(1)
}

/// What the size fit of `s` is computed from, if `s` has a size limit (and
/// is a video export): the length of the export range in timeline time
/// (cuts, speed changes and transitions are already in it), the size, rate,
/// codec and quality asked for, and the soundtrack.
pub fn fit_input(project: &Project, s: &ExportSettings) -> Option<crate::size_fit::FitInput> {
    let limit = s.size_limit.filter(|_| !s.audio_only)?;
    let (a, b) = export_range(project, s);
    let streams = audio_stream_count(project, s);
    let default = s.preset.default_kbps(s.codec).max(1) as f64;
    let audio_format = if s.audio_format.lossless() { AudioFormat::Aac } else { s.audio_format };
    Some(crate::size_fit::FitInput {
        limit_bytes: limit,
        seconds: (b - a).as_seconds(),
        width: s.preset.width,
        height: s.preset.height,
        fps: s.preset.fps,
        codec: s.codec,
        quality_scale: s.bitrate_kbps as f64 / default,
        audio_format,
        audio_kbps: s.audio_kbps.unwrap_or_else(|| audio_format.default_kbps(streams)),
        audio_streams: streams,
    })
}

/// The size fit's plan for `s`, if it has a size limit.
pub fn fit_plan(
    project: &Project,
    s: &ExportSettings,
) -> Option<Result<crate::size_fit::FitPlan, crate::size_fit::FitError>> {
    fit_input(project, s).map(|i| crate::size_fit::plan(&i, 1.0))
}

/// `s` with the size, frame rate and bitrates of `plan` (the framing,
/// range, codec and the rest stay; a lossless soundtrack becomes AAC).
pub fn apply_fit(s: &ExportSettings, plan: &crate::size_fit::FitPlan) -> ExportSettings {
    let mut out = s.clone();
    out.preset = Preset { name: s.preset.name, ..Preset::matching(plan.width, plan.height, plan.fps) };
    out.bitrate_kbps = plan.video_kbps;
    if out.audio_format.lossless() {
        out.audio_format = AudioFormat::Aac;
    }
    out.audio_kbps = Some(plan.audio_kbps);
    out
}

/// Normalised source rectangle for the framing (see [`Framing`]).
pub fn framing_rect(src_w: u32, src_h: u32, out_w: u32, out_h: u32, framing: Framing) -> [f32; 4] {
    let src_ar = src_w as f32 / src_h as f32;
    let out_ar = out_w as f32 / out_h as f32;
    if (src_ar - out_ar).abs() < 1e-3 {
        return void_render::FULL_FRAME;
    }
    match framing {
        Framing::Crop { offset } => {
            let offset = offset.clamp(-1.0, 1.0);
            if src_ar > out_ar {
                let w = out_ar / src_ar;
                [(1.0 - w) / 2.0 * (1.0 + offset), 0.0, w, 1.0]
            } else {
                let h = src_ar / out_ar;
                [0.0, (1.0 - h) / 2.0 * (1.0 + offset), 1.0, h]
            }
        }
        Framing::Fit => {
            if src_ar > out_ar {
                let h = src_ar / out_ar;
                [0.0, (1.0 - h) / 2.0, 1.0, h]
            } else {
                let w = out_ar / src_ar;
                [(1.0 - w) / 2.0, 0.0, w, 1.0]
            }
        }
    }
}

// ---- Cleanup registry -----------------------------------------------------

fn work_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("void-editor").join("export")
}

fn registry() -> PathBuf {
    work_dir().join("in-progress.txt")
}

/// Registry lines are `<pid>\t<partial path>`, so a second running instance's
/// export is never mistaken for a stale one.
/// Serializes the registry's read-modify-write between running windows
/// (audit bug 9): without it two exports starting together lose an entry.
fn registry_lock() -> Option<crate::lock::FileLock> {
    crate::lock::lock(&work_dir().join("in-progress.lock")).ok()
}

/// Write the in-progress registry; a failure is logged, not fatal (a stale
/// partial would only be cleaned up later).
fn write_registry(contents: impl AsRef<[u8]>) {
    if let Err(e) = std::fs::write(registry(), contents) {
        log::warn!("couldn't write {}: {e}", registry().display());
    }
}

fn register(path: &Path) {
    let _lock = registry_lock();
    let _ = std::fs::create_dir_all(work_dir());
    let mut list = std::fs::read_to_string(registry()).unwrap_or_default();
    list.push_str(&format!("{}\t{}\n", std::process::id(), path.display()));
    write_registry(list);
}

fn unregister(path: &Path) {
    let _lock = registry_lock();
    let Ok(list) = std::fs::read_to_string(registry()) else { return };
    let rest: String = list
        .lines()
        .filter(|l| l.split_once('\t').is_none_or(|(_, p)| Path::new(p) != path))
        .map(|l| format!("{l}\n"))
        .collect();
    write_registry(rest);
}

fn pid_alive(pid: &str) -> bool {
    pid.parse::<u32>().is_ok_and(process_alive)
}

/// Delete partial outputs and temp audio left by an export whose process
/// died (killed, crashed). Exports of other running instances are kept.
/// Call at startup.
pub fn cleanup_stale() {
    let _lock = registry_lock();
    if let Ok(list) = std::fs::read_to_string(registry()) {
        let mut keep = String::new();
        for line in list.lines().filter(|l| !l.is_empty()) {
            match line.split_once('\t') {
                Some((pid, _)) if pid_alive(pid) => keep.push_str(&format!("{line}\n")),
                Some((_, path)) if std::fs::remove_file(path).is_ok() => {
                    log::info!("removed partial export {path}");
                }
                _ => {}
            }
        }
        write_registry(keep);
    }
    // Temp dirs are named `<pid>-<n>`.
    for entry in std::fs::read_dir(work_dir()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() && name.split_once('-').is_some_and(|(pid, _)| !pid_alive(pid)) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Partial path next to the final output: `clip.partial.mp4`.
pub fn partial_path(path: &Path) -> PathBuf {
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "mp4".into());
    path.with_extension(format!("partial.{ext}"))
}

// ---- Worker -----------------------------------------------------------------

fn run(
    project: &Project,
    s: &ExportSettings,
    progress: &Mutex<ExportProgress>,
    cancel: &AtomicBool,
    notify: &dyn Fn(),
) -> Result<()> {
    #[cfg(test)]
    test_hooks::maybe_panic(s);
    // Reversed clips export from their renders (the very files the preview
    // plays), so any that are missing are made first.
    let rewritten;
    let _holds: Vec<crate::disk_cache::InUse>;
    let project: &Project = if project.tracks.iter().any(|t| t.clips.iter().any(|c| c.reverse)) {
        progress.lock().reversing = Some(0.0);
        notify();
        // The renders stay held (safe from Clear and eviction) until the
        // export ends.
        let (ready, holds) = crate::reverse::render_all_held(project, &|| cancel.load(Ordering::Relaxed), &|f| {
            progress.lock().reversing = Some(f);
            notify();
        })
        .context("rendering the reversed clips")?;
        _holds = holds;
        rewritten = crate::reverse::rewrite(Arc::new(project.clone()), &ready);
        if rewritten.tracks.iter().any(|t| t.clips.iter().any(|c| c.reverse)) {
            bail!("a reversed clip has no render");
        }
        progress.lock().reversing = None;
        &rewritten
    } else {
        project
    };
    let (start, end) = export_range(project, s);
    if end <= start {
        bail!("nothing to export (empty range)");
    }
    let fps = Rational::new(s.preset.fps, 1);
    let total = if s.audio_only { 0 } else { (end - start).to_frame(fps) as u64 };
    {
        let mut p = progress.lock();
        p.frames_total = total;
    }
    std::fs::create_dir_all(work_dir())?;
    let partial = partial_path(&s.path);
    register(&partial);
    static JOBS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let job = JOBS.fetch_add(1, Ordering::Relaxed);
    let tmp = work_dir().join(format!("{}-{job}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;
    let result = with_cleanup(&partial, &tmp, || {
        // 1. Audio.
        progress.lock().phase = Phase::Audio;
        notify();
        let Some(input) = fit_input(project, s) else {
            let audio = render_audio(project, s, start, end, &tmp, cancel, Some(progress))?;
            if s.audio_only {
                return encode_audio_only(s, &audio[0].0, &partial, (end - start).as_seconds(), progress, notify);
            }
            // 2. + 3. Encoder and video.
            let mut backend = None;
            encode_video_file(project, s, &audio, &partial, start, end, total, &mut backend, progress, cancel, notify)?;
            std::fs::rename(&partial, &s.path)?;
            return Ok(());
        };

        // Size limit: plan, encode, check the real size, re-encode smaller
        // while it is over (see `crate::size_fit`).
        let mut audio: Option<RenderedAudio> = None;
        let mut backend = None;
        crate::size_fit::fit_with_retries(
            &input,
            |plan, attempt| {
                let fs = apply_fit(s, plan);
                {
                    let mut p = progress.lock();
                    p.fit = Some(if attempt > 1 {
                        format!("Attempt {attempt}: {}", plan.summary())
                    } else {
                        plan.summary()
                    });
                }
                let range = export_range(project, &fs);
                if audio.as_ref().is_none_or(|(r, _)| *r != range) {
                    progress.lock().phase = Phase::Audio;
                    notify();
                    let files = render_audio(project, &fs, range.0, range.1, &tmp, cancel, Some(progress))?;
                    audio = Some((range, files));
                }
                let files = &audio.as_ref().expect("rendered above").1;
                let total = (range.1 - range.0).to_frame(Rational::new(fs.preset.fps, 1)) as u64;
                progress.lock().frames_total = total;
                encode_video_file(
                    project,
                    &fs,
                    files,
                    &partial,
                    range.0,
                    range.1,
                    total,
                    &mut backend,
                    progress,
                    cancel,
                    notify,
                )?;
                let bytes = std::fs::metadata(&partial).context("checking the exported file's size")?.len();
                log::info!("size fit attempt {attempt}: {} → {bytes} bytes", plan.summary());
                Ok(bytes)
            },
            |line| {
                hw::push_notice(line.to_string());
                progress.lock().fit = Some(line.trim_start_matches("Export: ").to_string());
                notify();
            },
        )?;
        std::fs::rename(&partial, &s.path)?;
        Ok(())
    });
    unregister(&partial);
    // Chapters only for a finished file, beside it, never over another file.
    if result.is_ok()
        && let Some(text) = &s.chapters
    {
        match write_chapters_beside(&s.path, text) {
            Ok(p) if p.with_extension("") != s.path.with_extension("") => {
                hw::push_notice(format!("Chapters written to {} (a different .txt was already there)", p.display()));
            }
            Ok(_) => {}
            Err(e) => hw::push_notice(format!("Export done, but the chapters couldn't be written: {e}")),
        }
    }
    result
}

/// Run the file-writing part of an export. Whatever happens (success, error,
/// or a panic, which becomes a [`guard::Panicked`] error), the temp folder is
/// removed afterwards, and so is the partial output unless it succeeded.
fn with_cleanup(partial: &Path, tmp: &Path, body: impl FnOnce() -> Result<()>) -> Result<()> {
    let result = guard::catch("the export", body).unwrap_or_else(|e| Err(e.into()));
    if result.is_err() {
        let _ = std::fs::remove_file(partial);
    }
    let _ = std::fs::remove_dir_all(tmp);
    result
}

/// Test-only fault injection: an export whose file name contains
/// `panic-for-test` panics as it starts.
#[cfg(test)]
pub(crate) mod test_hooks {
    pub fn maybe_panic(s: &super::ExportSettings) {
        if s.path.to_string_lossy().contains("panic-for-test") {
            panic!("injected export panic");
        }
    }
}

/// Mixed audio files of an export (path, stream title) and the range they cover.
type RenderedAudio = ((Time, Time), Vec<(PathBuf, String)>);

/// Encode the video into `partial` with the chosen encoder: the user's
/// choice, another working hardware encoder, then software (see
/// `void_media::backend`). `backend` remembers the choice across the
/// attempts of a size fit (`None` = not chosen yet). A hardware encoder
/// that fails part way is replaced by software (when allowed) and the video
/// starts over.
#[allow(clippy::too_many_arguments)]
fn encode_video_file(
    project: &Project,
    s: &ExportSettings,
    audio: &[(PathBuf, String)],
    partial: &Path,
    start: Time,
    end: Time,
    total: u64,
    backend: &mut Option<Backend>,
    progress: &Mutex<ExportProgress>,
    cancel: &AtomicBool,
    notify: &dyn Fn(),
) -> Result<()> {
    let software = s.software_fallback || s.force_software;
    let mut chosen = match *backend {
        Some(b) => b,
        None if s.force_software => Backend::Software,
        None => match hw::choose_encoder(s.codec, s.preset.width, s.preset.height, software) {
            Ok(r) => {
                if let Some(msg) = &r.fallback {
                    hw::push_notice(format!("Export: {msg}"));
                }
                r.backend
            }
            Err(why) => bail!("no {} encoder works here ({why}) and software fallback is off", s.codec.label()),
        },
    };
    loop {
        *backend = Some(chosen);
        match encode_with(project, s, audio, partial, start, end, total, chosen, progress, cancel, notify) {
            // An internal error is not the encoder's fault: no retry.
            Err(e)
                if chosen != Backend::Software
                    && software
                    && !cancel.load(Ordering::Relaxed)
                    && !e.is::<guard::Panicked>() =>
            {
                hw::push_notice(format!(
                    "Export: the {} encoder failed ({}); exporting again with {}",
                    encoder_label(chosen, s.codec),
                    e.to_string().lines().next().unwrap_or(""),
                    software_name(s.codec)
                ));
                log::warn!("hardware encode failed: {e:#}");
                let _ = std::fs::remove_file(partial);
                chosen = Backend::Software;
            }
            r => return r,
        }
    }
}

/// Encode the video (and mux the rendered audio) with `backend`, then
/// check the file: ffmpeg's exit status, the frame count and a decode at
/// the start, middle and end.
#[allow(clippy::too_many_arguments)]
fn encode_with(
    project: &Project,
    s: &ExportSettings,
    audio: &[(PathBuf, String)],
    partial: &Path,
    start: Time,
    end: Time,
    total: u64,
    backend: Backend,
    progress: &Mutex<ExportProgress>,
    cancel: &AtomicBool,
    notify: &dyn Fn(),
) -> Result<()> {
    {
        let mut p = progress.lock();
        p.encoder = encoder_label(backend, s.codec);
        p.phase = Phase::Video;
        p.frames_done = 0;
        p.video_started = Some(Instant::now());
    }
    notify();
    let mut child = spawn_ffmpeg(s, audio, partial, backend)?;
    let stderr = collect_stderr(&mut child);
    // A panic in the compositor or a layer decoder must still kill ffmpeg
    // (below) rather than leave it finishing a truncated file.
    let video =
        guard::catch("the export", || encode_video(project, s, start, total, &mut child, progress, cancel, notify))
            .unwrap_or_else(|e| Err(e.into()));
    // Close the pipe: ffmpeg sees end of input and finishes the file.
    drop(child.stdin.take());
    if let Err(e) = video {
        let _ = child.kill();
        let status = child.wait();
        if e.is::<guard::Panicked>() {
            return Err(e);
        }
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let encoder = progress.lock().encoder.clone();
        let status = status.map_or_else(|e| e.to_string(), |s| s.to_string());
        let mut msg = format!("{e:#}\nThe {encoder} encoder quit ({status}); nothing was written.");
        for line in stderr.lock().iter() {
            msg.push('\n');
            msg.push_str(line);
        }
        bail!(msg);
    }
    progress.lock().phase = Phase::Finishing;
    notify();
    let status = child.wait()?;
    if !status.success() {
        bail!("the encoder failed ({status}):\n{}", stderr.lock().join("\n"));
    }
    // Sanity check before accepting the file.
    let info = void_media::probe(partial).context("checking the exported file")?;
    let frames = info.video_streams().next().map_or(0, |v| v.frame_count) as u64;
    if frames != total {
        bail!("exported file has {frames} frames, expected {total}");
    }
    decode_check(partial, (end - start).as_seconds()).context("checking the exported file")?;
    Ok(())
}

/// "VAAPI H.264", "x264 (software)", "NVIDIA NVENC HEVC (experimental)".
pub fn encoder_label(backend: Backend, codec: Codec) -> String {
    match backend {
        Backend::Vaapi => format!("VAAPI {}", codec.label()),
        Backend::Nvidia => format!("NVIDIA NVENC {} (experimental)", codec.label()),
        Backend::Software => software_name(codec).to_string(),
    }
}

/// Mix the range to raw f32 stereo files. Mixdown: one file; separate tracks:
/// one per audible audio track (the track soloed alone, its volume applied).
fn render_audio(
    project: &Project,
    s: &ExportSettings,
    start: Time,
    end: Time,
    dir: &Path,
    cancel: &AtomicBool,
    progress: Option<&Mutex<ExportProgress>>,
) -> Result<Vec<(PathBuf, String)>> {
    let tracks: Vec<_> = project.tracks_of(TrackKind::Audio).collect();
    let audible = void_audio::mix::audible(&tracks.iter().map(|t| (t.mute, t.solo)).collect::<Vec<_>>());
    let mut jobs: Vec<(Project, String)> = vec![];
    if s.separate_audio && !s.audio_only {
        for (t, _) in tracks.iter().zip(&audible).filter(|(_, a)| **a) {
            let mut p = project.clone();
            for other in p.tracks.iter_mut().filter(|o| o.kind == TrackKind::Audio) {
                other.solo = other.id == t.id;
            }
            jobs.push((p, t.name.clone()));
        }
    }
    if jobs.is_empty() {
        jobs.push((project.clone(), "Mix".into()));
    }
    let frames_total = ((end - start).as_seconds() * AUDIO_RATE as f64).round() as usize;
    let mut out = vec![];
    for (i, (p, name)) in jobs.into_iter().enumerate() {
        let path = dir.join(format!("audio{i}.f32"));
        let mut file = std::io::BufWriter::new(std::fs::File::create(&path)?);
        let mut audio = TimelineAudio::new(Arc::new(p), AUDIO_RATE);
        let mut buf = vec![0f32; 4096 * CHANNELS];
        let (mut done, mut t) = (0usize, start);
        while done < frames_total {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let n = (frames_total - done).min(4096);
            let chunk = &mut buf[..n * CHANNELS];
            audio.render(t, chunk);
            file.write_all(bytemuck_f32(chunk))?;
            done += n;
            if let Some(p) = progress {
                p.lock().audio_done = done as f32 / frames_total.max(1) as f32;
            }
            // Exact sample positions (no accumulated rounding).
            t = start + audio.frames_to_time(done);
            // Close decoders of clips already passed (long timelines).
            audio.prune(t);
        }
        file.flush()?;
        out.push((path, name));
    }
    Ok(out)
}

fn bytemuck_f32(s: &[f32]) -> &[u8] {
    // SAFETY: f32 has no invalid bit patterns; we only reinterpret as bytes.
    unsafe { std::slice::from_raw_parts(s.as_ptr() as *const u8, std::mem::size_of_val(s)) }
}

fn software_name(codec: Codec) -> &'static str {
    match codec {
        Codec::H264 => "x264 (software)",
        Codec::Hevc => "x265 (software)",
        Codec::Av1 => "SVT-AV1 (software)",
    }
}

/// Can this machine VAAPI-encode `codec` at `width`×`height`? Encodes a few
/// frames at the real export size: hardware encoders have size limits (RDNA4
/// HEVC: width ≥ 384), so a tiny probe frame would give the wrong answer.
pub fn vaapi_works(codec: Codec, width: u32, height: u32) -> bool {
    hw::detect::probe_encode(Backend::Vaapi, codec, width, height, hw::detect::ENCODE_TIMEOUT).is_ok()
}

fn spawn_ffmpeg(s: &ExportSettings, audio: &[(PathBuf, String)], out: &Path, backend: Backend) -> Result<Child> {
    let mut cmd = ffmpeg_command(s, audio, out, backend);
    cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    die_with_parent(&mut cmd);
    cmd.spawn().context("starting ffmpeg (is it installed?)")
}

fn ffmpeg_command(s: &ExportSettings, audio: &[(PathBuf, String)], out: &Path, backend: Backend) -> Command {
    let be = hw::backend(backend);
    let (w, h, fps) = (s.preset.width, s.preset.height, s.preset.fps);
    let kbps = s.bitrate_kbps;
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"]);
    cmd.args(be.device_args());
    // Video from our pipe: NV12 already BT.709 limited range.
    cmd.args(["-f", "rawvideo", "-pix_fmt", "nv12", "-s", &format!("{w}x{h}"), "-r", &fps.to_string()]);
    cmd.args(["-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709"]);
    cmd.args(["-i", "pipe:0"]);
    for (path, _) in audio {
        cmd.args(["-f", "f32le", "-ar", &AUDIO_RATE.to_string(), "-ac", "2", "-i"]).arg(path);
    }
    cmd.args(["-map", "0:v:0"]);
    for i in 0..audio.len() {
        cmd.args(["-map", &format!("{}:a:0", i + 1)]);
    }
    let gop = (fps * 2).to_string();
    // Encoder, profile and rate-control mode (VAAPI keeps HEVC's `hev1`
    // tag: see `void_media::backend::args`).
    let params = EncodeParams { codec: s.codec, cbr: s.rate_mode == RateMode::Cbr };
    if s.size_limit.is_some() {
        // Under a size limit: the backend's most predictable rate control
        // (VAAPI CBR, else VBR with the peak at the average).
        let params = be.fit_params(&params);
        cmd.args(be.export_args(&params));
        cmd.args(be.fit_rate_args(&params, kbps));
    } else {
        cmd.args(be.export_args(&params));
        cmd.args(be.rate_args(&params, kbps));
    }
    cmd.args(["-g", &gop]);
    cmd.args(["-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709"]);
    if !audio.is_empty() {
        cmd.args(s.audio_format.encoder_args());
        if !s.audio_format.lossless() {
            let kbps = s.audio_kbps.unwrap_or_else(|| s.audio_format.default_kbps(audio.len()));
            cmd.args(["-b:a", &format!("{kbps}k")]);
        }
        cmd.args(["-ar", &AUDIO_RATE.to_string()]);
        for (i, (_, name)) in audio.iter().enumerate() {
            cmd.arg(format!("-metadata:s:a:{i}")).arg(format!("title={name}"));
        }
    }
    let is_mp4 = out.extension().is_none_or(|e| {
        let e = e.to_string_lossy().to_ascii_lowercase();
        e == "mp4" || e == "mov" || e == "m4v"
    });
    if is_mp4 {
        cmd.args(["-movflags", "+faststart"]);
    }
    cmd.arg(out);
    cmd
}

/// Encode the mixed audio (raw f32 stereo) to the output file and check it:
/// it must decode without errors and last as long as the range.
fn encode_audio_only(
    s: &ExportSettings,
    mix: &Path,
    partial: &Path,
    seconds: f64,
    progress: &Mutex<ExportProgress>,
    notify: &dyn Fn(),
) -> Result<()> {
    {
        let mut p = progress.lock();
        p.phase = Phase::Finishing;
        p.encoder = s.audio_format.label().to_string();
    }
    notify();
    let out = audio_only_command(s, mix, partial).stdin(Stdio::null()).stderr(Stdio::piped()).output();
    let out = out.context("starting ffmpeg (is it installed?)")?;
    if !out.status.success() {
        bail!("the audio encoder failed ({}):\n{}", out.status, String::from_utf8_lossy(&out.stderr));
    }
    let info = void_media::probe(partial).context("checking the exported file")?;
    let got = info.duration.as_seconds();
    // Lossy codecs pad a few ms (MP3 about 50 ms of priming).
    if (got - seconds).abs() > 0.1 {
        bail!("exported file lasts {got:.3} s, expected {seconds:.3} s");
    }
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"]).arg(partial).args(["-f", "null", "-"]);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    die_with_parent(&mut cmd);
    let check = cmd.output().context("running ffmpeg")?;
    let errors = String::from_utf8_lossy(&check.stderr);
    if !check.status.success() || !errors.trim().is_empty() {
        bail!("the encoded audio doesn't decode cleanly:\n{}", errors.lines().take(3).collect::<Vec<_>>().join("\n"));
    }
    std::fs::rename(partial, &s.path)?;
    Ok(())
}

/// `ffmpeg` command that encodes the raw f32 stereo mix to a stand-alone audio file.
fn audio_only_command(s: &ExportSettings, mix: &Path, out: &Path) -> Command {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"]);
    cmd.args(["-f", "f32le", "-ar", &AUDIO_RATE.to_string(), "-ac", "2", "-i"]).arg(mix);
    cmd.args(s.audio_format.encoder_args());
    if !s.audio_format.lossless() {
        let kbps = s.audio_kbps.unwrap_or_else(|| s.audio_format.default_kbps(1));
        cmd.args(["-b:a", &format!("{kbps}k")]);
    }
    cmd.args(["-ar", &AUDIO_RATE.to_string(), "-vn"]);
    cmd.arg(out);
    cmd
}

/// Decode a few seconds at the start, middle and end of the file and fail on
/// any decoder error. Catches broken bitstreams that still have the right
/// frame count (e.g. hevc_vaapi under the `hvc1` tag, whose in-band parameter
/// sets the muxer drops).
fn decode_check(path: &Path, seconds: f64) -> Result<()> {
    let span = 2.0f64.min(seconds);
    for at in [0.0, (seconds - span) / 2.0, seconds - span] {
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-ss", &format!("{:.3}", at.max(0.0))]);
        cmd.arg("-i").arg(path).args(["-t", &format!("{span:.3}"), "-an", "-f", "null", "-"]);
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        die_with_parent(&mut cmd);
        let out = cmd.output().context("running ffmpeg")?;
        let errors = String::from_utf8_lossy(&out.stderr);
        if !out.status.success() || !errors.trim().is_empty() {
            let first: Vec<&str> = errors.lines().take(3).collect();
            bail!("the encoded video doesn't decode cleanly at {at:.1}s:\n{}", first.join("\n"));
        }
    }
    Ok(())
}

/// Keep the last lines of the encoder's stderr for error messages.
fn collect_stderr(child: &mut Child) -> Arc<Mutex<Vec<String>>> {
    let lines = Arc::new(Mutex::new(Vec::new()));
    if let Some(err) = child.stderr.take() {
        let l = lines.clone();
        let _ = guard::spawn("export-log", "an ffmpeg log reader", move || {
            let mut reader = BufReader::new(err);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                let mut v = l.lock();
                v.push(line.trim_end().to_string());
                let excess = v.len().saturating_sub(12);
                v.drain(..excess);
                line.clear();
            }
            let mut rest = String::new();
            let _ = reader.read_to_string(&mut rest);
        });
    }
    lines
}

/// Output frames each layer worker may decode ahead of the compositor.
const LAYER_QUEUE: usize = 8;

/// What a layer worker sends per output frame: the track's frame at that time,
/// `None` in a gap.
type LayerFrame = Result<Option<Arc<VideoFrame>>>;

/// Decodes one video track's original source frames in timeline order, one
/// decoder per source (so layers showing the same recording at different times
/// don't fight over one decoder: every track has its own).
#[derive(Default)]
struct LayerFrames {
    decoders: HashMap<SourceId, (VideoDecoder, Option<Arc<VideoFrame>>)>,
    /// Still images, decoded once.
    stills: HashMap<SourceId, Arc<VideoFrame>>,
}

impl LayerFrames {
    /// The frame shown at `source_time`, decoding forward (or seeking) to it.
    fn frame(&mut self, source: &void_core::Source, source_time: Time) -> Result<Option<Arc<VideoFrame>>> {
        if is_still(source) {
            if let std::collections::hash_map::Entry::Vacant(e) = self.stills.entry(source.id) {
                e.insert(Arc::new(crate::decode_still(&source.path)?));
            }
            return Ok(self.stills.get(&source.id).cloned());
        }
        let (dec, last) = match self.decoders.entry(source.id) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                // Software decode for H.264 (faster than VAAPI on this hardware at
                // any bitrate); the chosen hardware backend for HEVC/AV1.
                let accel = match source.video.as_ref().map(|v| v.codec.as_str()) {
                    Some("h264") => HwAccel::Software,
                    _ => hw::decode_accel(),
                };
                e.insert((VideoDecoder::open(&source.path, accel)?, None))
            }
        };
        if dec.current_covers(source_time) && last.is_some() {
            return Ok(last.clone());
        }
        // A reversed render is all-intra: decode forward over a few frames
        // rather than flush the decoder's threads with a seek for each.
        let intra_step = crate::reverse::is_synthetic(source.id) && dec.is_just_ahead(source_time, 6);
        if !intra_step && !dec.can_decode_forward_to(source_time, Time::from_seconds(3.0)) {
            dec.seek_keyframe(source_time)?;
        }
        while let Some(f) = dec.next_frame()? {
            if dec.current_covers(source_time) || f.time > source_time {
                *last = Some(Arc::new(dec.take_frame(f)?));
                break;
            }
        }
        Ok(last.clone())
    }
}

fn is_still(source: &void_core::Source) -> bool {
    source.video.as_ref().is_some_and(|v| v.kind == void_core::VideoKind::Still)
}

/// The frame of `clips` at `t`: what a layer worker sends per output frame.
/// `held`: a clip extended over a transition holds its edge frame where its
/// file has no more media (as the preview does).
fn layer_item(project: &Project, clips: &[void_core::Clip], frames: &mut LayerFrames, t: Time) -> LayerFrame {
    match crate::transitions::clip_at(clips, t).and_then(|c| Some((c, project.source(c.source)?))) {
        Some((clip, src)) => frames.frame(src, src.held(clip.source_time(t))),
        None => Ok(None),
    }
}

/// Layer worker: sends the frame of `clips` (a track, or one sub-lane of a
/// track with transitions) for each of the `total` output frames, in order,
/// into a bounded queue. Stops after an error, on cancel, or when the
/// compositor hangs up.
fn decode_layer(
    project: &Project,
    clips: &[void_core::Clip],
    start: Time,
    total: u64,
    fps: Rational,
    tx: SyncSender<LayerFrame>,
    cancel: &AtomicBool,
) {
    let mut frames = LayerFrames::default();
    for i in 0..total {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let t = start + Time::from_frame(i as i64, fps);
        let item = layer_item(project, clips, &mut frames, t);
        let failed = item.is_err();
        if tx.send(item).is_err() || failed {
            return;
        }
    }
}

/// What stays the same for every frame composited at one output size: the
/// tracks (bottom to top, empty ones left out) with their resolved lanes, and
/// how the canvas sits in the output.
struct FrameSetup<'a> {
    project: &'a Project,
    tracks: Vec<&'a void_core::Track>,
    /// Per track, the two sub-lanes of `Track::resolved_lanes`.
    lanes: Vec<[Vec<void_core::Clip>; 2]>,
    canvas: [u32; 2],
    size: [u32; 2],
    /// The canvas framed into the output, before any zoom.
    window: [f32; 4],
    /// Blurred picture in the bars of a fitted frame (`ExportSettings::fit_blur`).
    bars: Option<void_core::BlurFill>,
    /// Output pixels per canvas pixel: text is drawn at this scale, so it's as
    /// sharp as the output allows (not an upscaled preview-size bitmap).
    text_scale: f32,
}

impl<'a> FrameSetup<'a> {
    fn new(project: &'a Project, w: u32, h: u32, framing: Framing, bars: Option<void_core::BlurFill>) -> Self {
        let window = framing_rect(project.width, project.height, w, h, framing);
        let tracks: Vec<&void_core::Track> =
            project.tracks_of(TrackKind::Video).filter(|tr| !tr.clips.is_empty()).collect();
        let lanes = tracks.iter().map(|tr| tr.resolved_lanes()).collect();
        Self {
            project,
            tracks,
            lanes,
            canvas: [project.width, project.height],
            size: [w, h],
            window,
            bars: bars.filter(|_| framing == Framing::Fit),
            text_scale: w as f32 / (window[2] * project.width as f32),
        }
    }

    /// Sub-lanes a track needs frames for (two with transitions).
    fn subs(&self, track: usize) -> usize {
        1 + self.tracks[track].has_transitions() as usize
    }
}

/// Composite the frame at timeline time `t` into `renderer`'s output: every
/// layer bottom to top, the zoom window, the blur lane and text, exactly as
/// the preview orders them. `frame_of(track, sub)` supplies each sub-lane's
/// source frame at `t`; it is called for every track and sub-lane, in order,
/// every time (the export's decoder queues rely on that).
fn composite_frame(
    setup: &FrameSetup,
    t: Time,
    texts: &mut crate::PictureCache,
    renderer: &mut Compositor,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    frame_of: &mut dyn FnMut(usize, usize) -> LayerFrame,
) -> Result<()> {
    let FrameSetup { project, canvas, size: [w, h], .. } = *setup;
    // The zoom lane: the composited picture is seen through a smaller
    // window of the canvas (same function as the preview). Text is drawn
    // at the nearest whole multiple of the zoom so it stays sharp.
    let view = project.zoom_view_at(t);
    let window = void_render::zoom_window(setup.window, view);
    let text_scale = setup.text_scale * view.map_or(1.0, |v| (1.0 / v[2]).round().max(1.0));
    // (slot, clip, transform, picture, size of a text picture in canvas pixels, opacity, transition share)
    let mut shown = Vec::with_capacity(setup.tracks.len());
    for (ti, (track, lanes)) in setup.tracks.iter().zip(&setup.lanes).enumerate() {
        let mut frames = [None, None];
        for (sub, frame) in frames.iter_mut().enumerate().take(setup.subs(ti)) {
            *frame = frame_of(ti, sub)?;
        }
        if let Some(clip) = track.clip_at(t)
            && let Some(text) = crate::text_of(clip)
        {
            // The animation presets and the word highlight at this frame
            // (the same `text_at` as the preview).
            let (text, transform) = clip.text_at(t).unwrap_or((std::borrow::Cow::Borrowed(text), clip.transform));
            if let Some(p) = texts.get(&text, canvas, text_scale) {
                let opacity = transform.opacity * clip.fade_opacity(t);
                shown.push((
                    crate::text_layers::TEXT_SLOT_BASE + track.id as u64,
                    clip,
                    transform,
                    p.frame.clone(),
                    Some(p.size),
                    opacity,
                    None,
                ));
            }
            continue;
        }
        // One clip, or the two sides of a transition with their weights.
        for part in crate::transitions::parts(track, lanes, t, canvas) {
            if let Some(frame) = frames[part.sub].clone() {
                let slot = crate::transitions::slot(track.id, part.sub);
                shown.push((
                    slot,
                    part.clip,
                    part.clip.transform,
                    frame,
                    None,
                    part.clip.transform.opacity * part.clip.fade_opacity(t),
                    part.mix,
                ));
            }
        }
    }
    let layers: Vec<Layer> = shown
        .iter()
        .map(|(slot, clip, transform, vf, native, opacity, mix)| Layer {
            slot: *slot,
            frame_id: vf.id,
            image: YuvImage {
                width: vf.width,
                height: vf.height,
                layout: vf.layout,
                planes: vf.plane_refs(),
                color: vf.color,
            },
            // Fitted into the project canvas (text: drawn at its own
            // size), transformed, then the canvas framed into the
            // output (same as the preview).
            rect: match native {
                Some(size) => void_render::native_layer_rect(*size, canvas, window, [w, h], transform),
                None => void_render::layer_rect([vf.width, vf.height], canvas, window, transform),
            },
            opacity: *opacity,
            key: if native.is_some() { None } else { clip.chroma_key },
            crop: if native.is_some() { void_core::Crop::NONE } else { clip.crop },
            text: native.is_some(),
            mix: *mix,
            vignette: if native.is_some() { None } else { clip.vignette },
            glow: if native.is_some() { None } else { clip.glow },
            fill: if native.is_some() {
                None
            } else {
                void_render::layer_fill(clip.blur_fill.as_ref(), [vf.width, vf.height], canvas, window, &clip.crop)
            },
            grade: if native.is_some() { None } else { crate::grade_of(&project.luts, clip) },
        })
        .collect();
    // The blur lane: every block under this frame, in lane order,
    // through the same window as the layers (regions follow the
    // content under a zoom). `compose` orders layers, blur and text
    // exactly as the preview does.
    let blurs = void_render::BlurPass::of_blocks(project.blurs_at(t));
    // The shake lane moves the picture under the text on top (same
    // function and frame time as the preview).
    let shake = project.shake_view_at(t, w as f32 / h.max(1) as f32);
    // Shapes and callouts: after the shake, under the text on top (same
    // function and frame time as the preview).
    let shapes = project.shapes_at(t);
    renderer.compose_all(device, queue, &layers, &blurs, window, canvas, w, h, shake, setup.bars, &shapes);
    Ok(())
}

/// One composited frame, read back: tightly packed opaque RGBA, `width` ×
/// `height`.
pub struct FrameImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl FrameImage {
    /// Write as an 8-bit RGB PNG (the picture is opaque, so no alpha channel).
    pub fn write_png(&self, path: &Path) -> Result<()> {
        let file = std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), self.width, self.height);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let rgb: Vec<u8> = self.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        let mut w = enc.write_header().context("writing the PNG header")?;
        w.write_image_data(&rgb).context("writing the PNG")?;
        w.finish().context("finishing the PNG")?;
        Ok(())
    }
}

/// Render the frame at timeline time `t` exactly as export would (same
/// compositor, framing, transitions, zoom, blur and text; originals, never
/// proxies) at `width` × `height`, and read it back. Used by Frame to PNG and
/// Freeze frame; runs on the calling thread, decoding the few frames it needs.
pub fn render_frame(project: &Project, t: Time, width: u32, height: u32, framing: Framing) -> Result<FrameImage> {
    render_frame_with(project, t, width, height, framing, None)
}

/// [`render_frame`] with `bars`: the blurred background of a fitted frame
/// (see [`ExportSettings::fit_blur`]).
pub fn render_frame_with(
    project: &Project,
    t: Time,
    width: u32,
    height: u32,
    framing: Framing,
    bars: Option<void_core::BlurFill>,
) -> Result<FrameImage> {
    let (device, queue) = void_render::headless_device().context("no GPU adapter")?;
    let setup = FrameSetup::new(project, width, height, framing, bars);
    let mut renderer = Compositor::new();
    let mut texts = crate::PictureCache::default();
    // One decoder set per (track, sub-lane), as the export's layer workers have.
    let mut decoders: Vec<[LayerFrames; 2]> = setup.tracks.iter().map(|_| Default::default()).collect();
    composite_frame(&setup, t, &mut texts, &mut renderer, &device, &queue, &mut |ti, sub| {
        layer_item(project, &setup.lanes[ti][sub], &mut decoders[ti][sub], t)
    })?;
    let rgba = renderer.read_output(&device, &queue).context("reading the frame back")?;
    Ok(FrameImage { width, height, rgba })
}

/// Renders the video frames and pipes them to the encoder. Each video track
/// decodes on its own worker thread ([`decode_layer`]) a few frames ahead; this
/// thread composites the layers bottom to top (same as the preview), converts
/// to NV12 and writes. Decoding is per track in timeline order either way, so
/// the output is identical to decoding the layers one after another.
#[allow(clippy::too_many_arguments)]
fn encode_video(
    project: &Project,
    s: &ExportSettings,
    start: Time,
    total: u64,
    child: &mut Child,
    progress: &Mutex<ExportProgress>,
    cancel: &AtomicBool,
    notify: &dyn Fn(),
) -> Result<()> {
    let (device, queue) = void_render::headless_device().context("no GPU adapter for export")?;
    let mut renderer = Compositor::new();
    let mut conv = Nv12Converter::new(&device);
    let mut nv12 = Vec::new();
    let stdin = child.stdin.as_mut().context("encoder stdin")?;
    let fps = Rational::new(s.preset.fps, 1);
    let setup = FrameSetup::new(project, s.preset.width, s.preset.height, s.framing, s.fit_blur);
    let mut texts = crate::PictureCache::default();
    let mut last_notify = Instant::now();
    std::thread::scope(|scope| {
        // One worker per track; a track with transitions has two sub-lanes
        // (`Track::resolved_lanes`, the same split the preview's workers
        // use), so both pictures of a transition are decoded.
        let mut workers = Vec::new();
        for (ti, (&track, lanes)) in setup.tracks.iter().zip(&setup.lanes).enumerate() {
            let mut subs = Vec::new();
            for (sub, clips) in lanes.iter().enumerate().take(setup.subs(ti)) {
                let (tx, rx) = sync_channel(LAYER_QUEUE);
                std::thread::Builder::new()
                    .name(format!("export-layer-{}-{sub}", track.id))
                    .spawn_scoped(scope, move || decode_layer(project, clips, start, total, fps, tx, &*cancel))
                    .context("starting a layer decoder")?;
                subs.push(rx);
            }
            workers.push(subs);
        }
        // Returning (error or done) drops the receivers, which stops the workers
        // at their next send; the scope then joins them.
        for i in 0..total {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let t = start + Time::from_frame(i as i64, fps);
            composite_frame(&setup, t, &mut texts, &mut renderer, &device, &queue, &mut |ti, sub| {
                workers[ti][sub].recv().map_err(|_| anyhow::anyhow!("a layer decoder stopped"))?
            })?;
            conv.convert(&device, &queue, renderer.output_texture().context("render output")?, &mut nv12);
            stdin.write_all(&nv12).context("the encoder stopped accepting frames")?;
            progress.lock().frames_done = i + 1;
            if last_notify.elapsed() >= Duration::from_millis(100) {
                notify();
                last_notify = Instant::now();
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_rects() {
        // 16:9 into 9:16, centre crop: a centred vertical strip.
        let r = framing_rect(1920, 1080, 1080, 1920, Framing::Crop { offset: 0.0 });
        assert!((r[2] - (1080.0 / 1920.0) / (1920.0 / 1080.0)).abs() < 1e-4);
        assert!((r[0] - (1.0 - r[2]) / 2.0).abs() < 1e-4);
        // Offset −1 / +1 reach the edges.
        assert!(framing_rect(1920, 1080, 1080, 1920, Framing::Crop { offset: -1.0 })[0].abs() < 1e-6);
        let right = framing_rect(1920, 1080, 1080, 1920, Framing::Crop { offset: 1.0 });
        assert!((right[0] + right[2] - 1.0).abs() < 1e-4);
        // Fit: full width, taller-than-source window (black bars above/below).
        let fit = framing_rect(1920, 1080, 1080, 1920, Framing::Fit);
        assert_eq!(fit[2], 1.0);
        assert!(fit[3] > 1.0 && fit[1] < 0.0);
        // Same aspect: full frame.
        assert_eq!(framing_rect(1920, 1080, 1280, 720, Framing::Fit), void_render::FULL_FRAME);
    }

    #[test]
    fn range_is_clamped_and_snapped() {
        let p = Project::default();
        let s = ExportSettings {
            path: "x.mp4".into(),
            preset: Preset::YOUTUBE_1080P60,
            codec: Codec::H264,
            bitrate_kbps: 1000,
            range: Some((Time::from_seconds(-1.0), Time::from_seconds(5.0))),
            separate_audio: false,
            framing: Framing::Fit,
            software_fallback: true,
            force_software: false,
            ..Default::default()
        };
        assert_eq!(export_range(&p, &s), (Time::ZERO, Time::ZERO), "empty project");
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
    fn encoder_arguments() {
        let mut s = ExportSettings {
            path: "x.mp4".into(),
            preset: Preset::YOUTUBE_1080P60,
            codec: Codec::Hevc,
            bitrate_kbps: 16000,
            range: None,
            separate_audio: false,
            framing: Framing::Fit,
            software_fallback: true,
            force_software: false,
            ..Default::default()
        };
        let audio = [(PathBuf::from("mix.f32"), "Mix".to_string())];
        let args = |s: &ExportSettings, vaapi: bool| -> Vec<String> {
            let backend = if vaapi { Backend::Vaapi } else { Backend::Software };
            ffmpeg_command(s, &audio, Path::new("x.partial.mp4"), backend)
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let has = |a: &[String], pair: [&str; 2]| a.windows(2).any(|w| w[0] == pair[0] && w[1] == pair[1]);
        let hevc = args(&s, true);
        assert!(has(&hevc, ["-c:v", "hevc_vaapi"]));
        // hvc1 makes the muxer drop hevc_vaapi's changing in-band PPS (broken stream).
        assert!(!hevc.iter().any(|a| a == "hvc1"), "{hevc:?}");
        for pair in [["-color_range", "tv"], ["-colorspace", "bt709"], ["-movflags", "+faststart"], ["-b:v", "16000k"]]
        {
            assert!(has(&hevc, pair), "missing {pair:?}");
        }
        // libx265's parameter sets are constant, so hvc1 (Apple-friendly) is safe.
        assert!(args(&s, false).iter().any(|a| a == "hvc1"));
        s.codec = Codec::H264;
        assert!(has(&args(&s, true), ["-c:v", "h264_vaapi"]));
        assert!(has(&args(&s, false), ["-c:v", "libx264"]));
    }

    /// The VAAPI and software command lines are exactly what the engine ran
    /// before the backend layer (`main` at 5af8877 printed the fixture).
    #[test]
    fn command_lines_are_unchanged_by_the_backend_layer() {
        let audio = [(PathBuf::from("mix.f32"), "Mix".to_string()), (PathBuf::from("a2.f32"), "Mic".to_string())];
        let want: Vec<String> = include_str!("../tests/fixtures/export-args-before-backends.txt")
            .lines()
            .map(|l| l.replace("/dev/dri/renderD128", &void_media::backend::render_node()))
            .collect();
        let cases = [
            (Codec::H264, false, Backend::Vaapi),
            (Codec::H264, true, Backend::Vaapi),
            (Codec::Hevc, false, Backend::Vaapi),
            (Codec::Hevc, true, Backend::Software),
            (Codec::H264, false, Backend::Software),
        ];
        for ((codec, cbr, backend), want) in cases.into_iter().zip(want) {
            let s = ExportSettings {
                path: "x.mp4".into(),
                codec,
                bitrate_kbps: 24000,
                rate_mode: if cbr { RateMode::Cbr } else { RateMode::Vbr },
                ..Default::default()
            };
            let got = args_of(&ffmpeg_command(&s, &audio, Path::new("/o/x.partial.mp4"), backend)).join(" ");
            assert_eq!(got, want);
        }
    }

    #[test]
    fn nvenc_and_av1_command_lines() {
        let audio = [(PathBuf::from("mix.f32"), "Mix".to_string())];
        let mut s =
            ExportSettings { path: "x.mp4".into(), codec: Codec::Hevc, bitrate_kbps: 16000, ..Default::default() };
        let a = args_of(&ffmpeg_command(&s, &audio, Path::new("x.partial.mp4"), Backend::Nvidia));
        assert!(has(&a, ["-c:v", "hevc_nvenc"]) && has(&a, ["-rc", "vbr"]) && has(&a, ["-b:v", "16000k"]), "{a:?}");
        assert!(!a.iter().any(|x| x == "hvc1" || x == "-init_hw_device" || x.contains("hwupload")), "{a:?}");
        s.rate_mode = RateMode::Cbr;
        s.codec = Codec::Av1;
        let a = args_of(&ffmpeg_command(&s, &audio, Path::new("x.partial.mp4"), Backend::Nvidia));
        assert!(has(&a, ["-c:v", "av1_nvenc"]) && has(&a, ["-rc", "cbr"]), "{a:?}");
        let a = args_of(&ffmpeg_command(&s, &audio, Path::new("x.partial.mp4"), Backend::Vaapi));
        assert!(has(&a, ["-c:v", "av1_vaapi"]) && has(&a, ["-rc_mode", "CBR"]) && !a.iter().any(|x| x == "-profile:v"));
        let a = args_of(&ffmpeg_command(&s, &audio, Path::new("x.partial.mp4"), Backend::Software));
        assert!(has(&a, ["-c:v", "libsvtav1"]), "{a:?}");
        assert_eq!(encoder_label(Backend::Nvidia, Codec::H264), "NVIDIA NVENC H.264 (experimental)");
        assert_eq!(encoder_label(Backend::Vaapi, Codec::Hevc), "VAAPI HEVC");
        assert_eq!(Preset::YOUTUBE_1080P60.default_kbps(Codec::Av1), Preset::YOUTUBE_1080P60.default_kbps(Codec::Hevc));
    }

    fn args_of(cmd: &Command) -> Vec<String> {
        cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    fn has(a: &[String], pair: [&str; 2]) -> bool {
        a.windows(2).any(|w| w[0] == pair[0] && w[1] == pair[1])
    }

    #[test]
    fn rate_modes() {
        let mut s = ExportSettings { bitrate_kbps: 10_000, ..Default::default() };
        let audio = [(PathBuf::from("mix.f32"), "Mix".to_string())];
        let vbr = args_of(&ffmpeg_command(&s, &audio, Path::new("x.partial.mp4"), Backend::Vaapi));
        assert!(has(&vbr, ["-rc_mode", "VBR"]) && has(&vbr, ["-maxrate", "12500k"]));
        s.rate_mode = RateMode::Cbr;
        let cbr = args_of(&ffmpeg_command(&s, &audio, Path::new("x.partial.mp4"), Backend::Vaapi));
        assert!(has(&cbr, ["-rc_mode", "CBR"]));
        assert!(has(&cbr, ["-minrate", "10000k"]) && has(&cbr, ["-maxrate", "10000k"]));
        let sw = args_of(&ffmpeg_command(&s, &audio, Path::new("x.partial.mp4"), Backend::Software));
        assert!(has(&sw, ["-minrate", "10000k"]) && !sw.contains(&"-rc_mode".to_string()));
    }

    /// A size limit makes every encoder's VBR constrained (peak = average,
    /// buffer 2×); CBR and SVT-AV1 keep their own rate control.
    #[test]
    fn size_limited_exports_use_constrained_vbr() {
        let audio = [(PathBuf::from("mix.f32"), "Mix".to_string())];
        let out = Path::new("x.partial.mp4");
        for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
            for backend in [Backend::Vaapi, Backend::Nvidia, Backend::Software] {
                let s = ExportSettings { codec, bitrate_kbps: 900, size_limit: Some(10_000_000), ..Default::default() };
                let a = args_of(&ffmpeg_command(&s, &audio, out, backend));
                assert!(has(&a, ["-b:v", "900k"]), "{codec:?} {backend:?}: {a:?}");
                if backend == Backend::Software && codec == Codec::Av1 {
                    assert!(!a.iter().any(|x| x == "-maxrate"), "SVT-AV1 takes no peak in VBR: {a:?}");
                } else if backend == Backend::Vaapi {
                    assert!(has(&a, ["-rc_mode", "CBR"]) && has(&a, ["-minrate", "900k"]), "{codec:?}: {a:?}");
                } else {
                    assert!(
                        has(&a, ["-maxrate", "900k"]) && has(&a, ["-bufsize", "1800k"]),
                        "{codec:?} {backend:?}: {a:?}"
                    );
                }
                assert!(has(&a, ["-movflags", "+faststart"]));
                let plain = ExportSettings { size_limit: None, ..s.clone() };
                assert!(!has(&args_of(&ffmpeg_command(&plain, &audio, out, backend)), ["-maxrate", "900k"]));
            }
        }
        // NVENC keeps its two-pass (quarter resolution) in both.
        let s = ExportSettings { bitrate_kbps: 900, size_limit: Some(1), ..Default::default() };
        assert!(has(&args_of(&ffmpeg_command(&s, &audio, out, Backend::Nvidia)), ["-multipass", "qres"]));
        let cbr = ExportSettings { rate_mode: RateMode::Cbr, ..s };
        assert!(has(&args_of(&ffmpeg_command(&cbr, &audio, out, Backend::Vaapi)), ["-minrate", "900k"]));
    }

    #[test]
    fn the_fit_reads_the_export_and_writes_its_choice_back() {
        let mut p = Project::default();
        p.add_text(void_core::TextClip::default(), Time::ZERO, Time::from_seconds(60.0), 0);
        let s = ExportSettings { size_limit: Some(10_000_000), bitrate_kbps: 12_000, ..Default::default() };
        let input = fit_input(&p, &s).unwrap();
        assert_eq!(input.seconds, 60.0);
        assert_eq!(input.quality_scale, 0.5);
        assert_eq!((input.audio_kbps, input.audio_streams), (320, 1));
        let plan = fit_plan(&p, &s).unwrap().unwrap();
        let fitted = apply_fit(&s, &plan);
        assert_eq!((fitted.preset.width, fitted.preset.height, fitted.preset.fps), (plan.width, plan.height, plan.fps));
        assert_eq!((fitted.bitrate_kbps, fitted.audio_kbps), (plan.video_kbps, Some(plan.audio_kbps)));
        assert_eq!(fitted.size_limit, s.size_limit);
        // The in/out range is what is measured.
        let ranged = ExportSettings { range: Some((Time::from_seconds(10.0), Time::from_seconds(25.0))), ..s.clone() };
        assert_eq!(fit_input(&p, &ranged).unwrap().seconds, 15.0);
        // No limit, or audio only: no fit.
        assert!(fit_input(&p, &ExportSettings { size_limit: None, ..s.clone() }).is_none());
        assert!(fit_input(&p, &ExportSettings { audio_only: true, ..s }).is_none());
    }

    #[test]
    fn soundtrack_codecs_in_videos() {
        let audio = [(PathBuf::from("mix.f32"), "Mix".to_string())];
        let mut s = ExportSettings::default();
        // Default: AAC at 320k for a mixdown (unchanged from before the redesign).
        let a = args_of(&ffmpeg_command(&s, &audio, Path::new("x.partial.mp4"), Backend::Vaapi));
        assert!(has(&a, ["-c:a", "aac"]) && has(&a, ["-b:a", "320k"]));
        s.audio_format = AudioFormat::Opus;
        s.audio_kbps = Some(128);
        let a = args_of(&ffmpeg_command(&s, &audio, Path::new("x.partial.mkv"), Backend::Vaapi));
        assert!(has(&a, ["-c:a", "libopus"]) && has(&a, ["-b:a", "128k"]));
        assert!(!has(&a, ["-movflags", "+faststart"]), "faststart is MP4-only");
        s.audio_format = AudioFormat::Flac;
        let a = args_of(&ffmpeg_command(&s, &audio, Path::new("x.partial.mkv"), Backend::Vaapi));
        assert!(has(&a, ["-c:a", "flac"]) && !a.iter().any(|x| x == "-b:a"), "lossless has no bitrate");
        // What the containers hold.
        assert!(Container::Mp4.supports(AudioFormat::Aac) && !Container::Mp4.supports(AudioFormat::Opus));
        assert!(Container::Mkv.supports(AudioFormat::Opus) && !Container::Mkv.supports(AudioFormat::Wav));
    }

    #[test]
    fn audio_only_encoders() {
        let cmd = |f: AudioFormat, kbps| {
            let s = ExportSettings { audio_only: true, audio_format: f, audio_kbps: kbps, ..Default::default() };
            args_of(&audio_only_command(&s, Path::new("mix.f32"), Path::new("o.partial.x")))
        };
        let mp3 = cmd(AudioFormat::Mp3, Some(192));
        assert!(has(&mp3, ["-c:a", "libmp3lame"]) && has(&mp3, ["-b:a", "192k"]) && mp3.contains(&"-vn".into()));
        assert!(has(&mp3, ["-f", "f32le"]) && has(&mp3, ["-ar", "48000"]));
        assert!(has(&cmd(AudioFormat::Opus, None), ["-b:a", "160k"]));
        assert!(has(&cmd(AudioFormat::Aac, None), ["-c:a", "aac"]));
        let wav = cmd(AudioFormat::Wav, Some(999));
        assert!(has(&wav, ["-c:a", "pcm_s24le"]) && !wav.contains(&"-b:a".into()));
        let flac = cmd(AudioFormat::Flac, None);
        assert!(has(&flac, ["-c:a", "flac"]) && !flac.contains(&"-b:a".into()));
        assert_eq!(
            AudioFormat::ALL.map(|f| f.ext()),
            ["mp3", "opus", "wav", "flac", "m4a"],
            "the five formats offered"
        );
    }

    #[test]
    fn size_estimates() {
        let video = ExportSettings { bitrate_kbps: 24_000, ..Default::default() };
        // 60 s of 24 Mbit/s video + 320 kbit/s AAC, +1 %.
        let mb = estimate_size(&video, 60.0, 1) as f64 / 1e6;
        assert!((mb - (24_000.0 + 320.0) / 8.0 * 60.0 * 1.01 / 1000.0).abs() < 0.5, "{mb}");
        // Separate tracks add one audio stream each.
        assert!(estimate_size(&video, 60.0, 3) > estimate_size(&video, 60.0, 1));
        let audio =
            |f, kbps| ExportSettings { audio_only: true, audio_format: f, audio_kbps: kbps, ..Default::default() };
        assert_eq!(estimate_size(&audio(AudioFormat::Mp3, Some(192)), 100.0, 5), 2_400_000, "one stream, no video");
        assert_eq!(estimate_size(&audio(AudioFormat::Wav, None), 10.0, 1), 48_000 * 2 * 3 * 10);
        let flac = estimate_size(&audio(AudioFormat::Flac, None), 10.0, 1);
        assert!(flac < 48_000 * 2 * 3 * 10 && flac > 48_000 * 2 * 3 * 4);
        assert_eq!(estimate_size(&video, -5.0, 1), 0);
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

    #[test]
    fn partial_names() {
        assert_eq!(partial_path(Path::new("/a/b.mp4")), PathBuf::from("/a/b.partial.mp4"));
        assert_eq!(partial_path(Path::new("/a/b.mkv")), PathBuf::from("/a/b.partial.mkv"));
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("void-export-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Audit bug 3: a panicking export ends as Failed (not stuck in its last
    /// phase) and the UI is woken.
    #[test]
    fn a_panicking_export_job_ends_failed_and_notifies() {
        let progress = Arc::new(Mutex::new(ExportProgress {
            phase: Phase::Preparing,
            frames_done: 0,
            frames_total: 0,
            encoder: String::new(),
            started: Instant::now(),
            video_started: None,
            audio_only: false,
            audio_done: 0.0,
            reversing: None,
            fit: None,
        }));
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let w = woken.clone();
        spawn_job(
            progress.clone(),
            Arc::new(AtomicBool::new(false)),
            move || {
                w.fetch_add(1, Ordering::SeqCst);
            },
            |p, _, _| {
                p.lock().phase = Phase::Video;
                panic!("fake encoder bug");
            },
        );
        let job = ExportJob { progress, cancel: Arc::new(AtomicBool::new(false)), settings: Default::default() };
        assert!(job.cancel_and_wait(Duration::from_secs(5)), "the job finished");
        match &job.progress.lock().phase {
            Phase::Failed(e) => assert!(e.contains("internal error in the export: fake encoder bug"), "{e}"),
            other => panic!("expected Failed, got {other:?}"),
        }
        assert!(woken.load(Ordering::SeqCst) >= 1);
    }

    /// A panic while the files are being written removes the partial output
    /// and the temp folder, like an ordinary error does.
    #[test]
    fn a_panic_while_writing_removes_the_partial_and_temp_files() {
        let d = scratch("cleanup");
        let (partial, tmp) = (d.join("out.partial.mp4"), d.join("tmp"));
        let r = with_cleanup(&partial, &tmp, || {
            std::fs::write(&partial, b"half a file").unwrap();
            std::fs::create_dir_all(&tmp).unwrap();
            std::fs::write(tmp.join("mix.f32"), b"x").unwrap();
            panic!("fake panic mid-write");
        });
        let e = r.unwrap_err();
        assert!(e.is::<guard::Panicked>(), "{e:#}");
        assert!(!partial.exists() && !tmp.exists());
        // Success keeps the output (here the "partial", as nothing renamed it).
        assert!(with_cleanup(&partial, &tmp, || Ok(std::fs::write(&partial, b"ok")?)).is_ok());
        assert!(partial.exists() && !tmp.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The real `start_export` path with an injected panic.
    #[test]
    fn start_export_reports_an_injected_panic() {
        let s = ExportSettings { path: "/nonexistent/panic-for-test.mp4".into(), ..Default::default() };
        let job = start_export(Arc::new(Project::default()), s, || {});
        assert!(job.cancel_and_wait(Duration::from_secs(5)));
        assert!(matches!(&job.progress.lock().phase, Phase::Failed(e) if e.contains("injected export panic")));
    }

    /// Audit bug 15: the chapters file never replaces another file.
    #[test]
    fn chapters_never_overwrite_an_existing_file() {
        let d = scratch("chapters");
        let video = d.join("video.final.mp4");
        // Free name: `<stem>.txt`.
        assert_eq!(write_chapters_beside(&video, "0:00 Intro\n").unwrap(), d.join("video.final.txt"));
        // Same text again: reused, not duplicated.
        assert_eq!(write_chapters_beside(&video, "0:00 Intro\n").unwrap(), d.join("video.final.txt"));
        // The user's own notes under that name are left alone.
        let notes = d.join("clip.txt");
        std::fs::write(&notes, "my notes").unwrap();
        let clip = d.join("clip.mp4");
        assert_eq!(write_chapters_beside(&clip, "0:00 A\n").unwrap(), d.join("clip chapters.txt"));
        assert_eq!(write_chapters_beside(&clip, "0:00 B\n").unwrap(), d.join("clip chapters 2.txt"));
        assert_eq!(std::fs::read_to_string(&notes).unwrap(), "my notes");
        assert_eq!(std::fs::read_to_string(d.join("clip chapters 2.txt")).unwrap(), "0:00 B\n");
        let _ = std::fs::remove_dir_all(&d);
    }
}

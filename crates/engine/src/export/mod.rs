//! Export: render the timeline from the **original** media to an MP4/MKV file.
//!
//! Pipeline (background thread, its own GPU device and decoders):
//! 1. **Audio** is mixed offline with [`TimelineAudio`](crate::TimelineAudio) (the same code as live
//!    playback) to raw f32 files: one stereo mixdown, or one per audible
//!    audio track with *separate tracks*.
//! 2. **Video**: for each output frame, the source frame at that timeline time
//!    (same mapping as the preview) is decoded from the original (one decode
//!    thread per video track, a few frames ahead), the layers are composited by
//!    the preview's [`Compositor`](void_render::Compositor) (with crop/fit for other aspect ratios), and
//!    converted to NV12 BT.709 limited range on the GPU ([`Nv12Converter`](void_render::Nv12Converter)).
//! 3. Frames are piped to an `ffmpeg` child that encodes (VAAPI or AMF,
//!    or x264/x265/SVT-AV1), adds the audio as AAC 48 kHz and muxes with
//!    `+faststart`. The output is tagged BT.709 / limited range.
//!
//! The file is written as `<name>.partial.<ext>` and renamed only on success;
//! cancel or failure deletes it. Partial files are listed in a registry so a
//! crash or kill is cleaned up on the next start ([`cleanup_stale`]).
//!
//! Module layout (refactor R8, move only): `settings` (export settings,
//! presets, codecs and containers), `plan` (range, size estimate, framing
//! and the size-limit fit hooks), `audio` (offline mix and audio-only
//! files), `video` (layer decoding, compositing, frame readback and the
//! frame pipe), `process` (the export thread, `ffmpeg` command lines and
//! children, the partial-file registry and cleanup) and `verify` (encoder
//! choice and retry, and the checks of the finished file). This file holds
//! the job (progress, start, the worker) and the chapters file.

mod audio;
mod plan;
mod process;
mod settings;
mod verify;
mod video;

pub use plan::{apply_fit, audio_stream_count, estimate_size, export_range, fit_input, fit_plan, framing_rect};
pub use process::{cleanup_stale, encoder_label, hardware_encoder_here, partial_path, vaapi_works};
pub use settings::{
    AUDIO_RATE, AudioFormat, Codec, Container, ExportSettings, Framing, Preset, Quality, RateMode, even_dim,
    parse_rate, rate_label, rate_of, split_rate,
};
pub use video::{FrameImage, render_frame, render_frame_with};

use audio::{encode_audio_only, render_audio};
use process::{begin_job, spawn_job, unregister, with_cleanup, work_dir};
use verify::encode_video_file;

use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use void_core::{Project, Time};
use void_media::backend as hw;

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
    let fps = s.preset.rate();
    let total = if s.audio_only { 0 } else { (end - start).to_frame(fps) as u64 };
    {
        let mut p = progress.lock();
        p.frames_total = total;
    }
    std::fs::create_dir_all(work_dir())?;
    let partial = partial_path(&s.path);
    static JOBS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let job = JOBS.fetch_add(1, Ordering::Relaxed);
    let tmp = work_dir().join(format!("{}-{job}", std::process::id()));
    begin_job(&partial, &tmp)?;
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
                let total = (range.1 - range.0).to_frame(fs.preset.rate()) as u64;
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

#[cfg(test)]
pub(super) mod test_util {
    use std::path::PathBuf;
    use std::process::Command;

    pub fn args_of(cmd: &Command) -> Vec<String> {
        cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    pub fn has(a: &[String], pair: [&str; 2]) -> bool {
        a.windows(2).any(|w| w[0] == pair[0] && w[1] == pair[1])
    }

    pub fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("void-export-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}

#[cfg(test)]
mod tests {
    use super::test_util::scratch;
    use super::*;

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

//! Encoding attempts and their checks: the encoder choice with the software
//! retry when a hardware encoder fails, and the checks a finished file must
//! pass (exit status, frame count, a clean decode at the start, middle and end).

use super::process::{collect_stderr, software_name, spawn_ffmpeg};
use super::video::encode_video;
use super::{ExportProgress, ExportSettings, Phase, encoder_label};
use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use void_core::{Project, Time};
use void_media::backend::{self as hw, Backend};
use void_media::guard;
use void_media::process::spawn_tied;

/// Encode the video into `partial` with the chosen encoder: the user's
/// choice, another working hardware encoder, then software (see
/// `void_media::backend`). `backend` remembers the choice across the
/// attempts of a size fit (`None` = not chosen yet). A hardware encoder
/// that fails part way is replaced by software (when allowed) and the video
/// starts over.
#[allow(clippy::too_many_arguments)]
pub(super) fn encode_video_file(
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
    // Counted exactly (packets where the container stores no count), so a
    // single dropped or extra frame still fails.
    let frames = void_media::count_video_frames(partial).context("checking the exported file")?.unwrap_or(0);
    if frames != total {
        bail!("exported file has {frames} frames, expected {total}");
    }
    decode_check(partial, (end - start).as_seconds()).context("checking the exported file")?;
    Ok(())
}

/// Decode a few seconds at the start, middle and end of the file and fail on
/// any decoder error. Catches broken bitstreams that still have the right
/// frame count (e.g. hevc_vaapi under the `hvc1` tag, whose in-band parameter
/// sets the muxer drops).
fn decode_check(path: &Path, seconds: f64) -> Result<()> {
    let span = 2.0f64.min(seconds);
    for at in [0.0, (seconds - span) / 2.0, seconds - span] {
        let mut cmd = void_media::process::command(void_media::tools::ffmpeg());
        cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-ss", &format!("{:.3}", at.max(0.0))]);
        cmd.arg("-i").arg(path).args(["-t", &format!("{span:.3}"), "-an", "-f", "null", "-"]);
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        let out = spawn_tied(&mut cmd).and_then(|c| c.wait_with_output()).context("running ffmpeg")?;
        let errors = String::from_utf8_lossy(&out.stderr);
        if !out.status.success() || !errors.trim().is_empty() {
            let first: Vec<&str> = errors.lines().take(3).collect();
            bail!("the encoded video doesn't decode cleanly at {at:.1}s:\n{}", first.join("\n"));
        }
    }
    Ok(())
}

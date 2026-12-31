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
    // A size fit's next attempt can be smaller: AMF refuses some sizes, so a
    // remembered AMF is only kept where it can write this one.
    let remembered = backend.filter(|b| {
        *b != Backend::Amf || hw::backend(*b).size_note(s.codec, s.preset.width, s.preset.height).is_none()
    });
    let chosen = match remembered {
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
    with_software_retry(s, partial, software, chosen, cancel, |b| {
        *backend = Some(b);
        encode_with(project, s, audio, partial, start, end, total, b, progress, cancel, notify)
    })
}

/// Run `attempt` with the `chosen` encoder; when a hardware encoder fails
/// and `software` is allowed, say so, delete what it wrote and run it again
/// with the software encoder. Cancelling and internal errors don't retry.
fn with_software_retry(
    s: &ExportSettings,
    partial: &Path,
    software: bool,
    mut chosen: Backend,
    cancel: &AtomicBool,
    mut attempt: impl FnMut(Backend) -> Result<()>,
) -> Result<()> {
    loop {
        match attempt(chosen) {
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
    // `av1_amf` pads widths it can't write without an error (the widths known
    // here are refused before the encode; other AMD GPUs may have more).
    if backend == Backend::Amf {
        let info = void_media::probe(partial).context("checking the exported file")?;
        let got = info.video_streams().next().map_or((0, 0), |v| (v.width, v.height));
        check_size(got, (s.preset.width, s.preset.height))?;
    }
    decode_check(partial, (end - start).as_seconds()).context("checking the exported file")?;
    Ok(())
}

/// Fail when the file's picture isn't the size that was asked for.
fn check_size(got: (u32, u32), want: (u32, u32)) -> Result<()> {
    if got != want {
        bail!("exported file is {}x{}, expected {}x{}", got.0, got.1, want.0, want.1);
    }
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
        cmd.arg("-i").arg(path).args(["-t", &format!("{span:.3}"), "-an"]);
        // The file's own clock for the null output. Counted in frames, the
        // whole milliseconds of an MKV can round two frames to one number,
        // depending on where the seek lands: an "error" in a good file, which
        // threw the finished export away.
        cmd.args(["-enc_time_base", "demux", "-f", "null", "-"]);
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

#[cfg(test)]
mod tests {
    use super::super::Codec;
    use super::super::test_util::scratch;
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn run(
        chosen: Backend,
        software: bool,
        cancelled: bool,
        mut result: impl FnMut(Backend) -> Result<()>,
    ) -> (Result<()>, Vec<Backend>, bool) {
        // A folder of its own per call: tests run at the same time, some with
        // the same arguments.
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let d = scratch(&format!("retry-{}", CALLS.fetch_add(1, Ordering::Relaxed)));
        let partial = d.join("x.partial.mp4");
        let s = ExportSettings { codec: Codec::Hevc, ..Default::default() };
        let mut tried = vec![];
        let r = with_software_retry(&s, &partial, software, chosen, &AtomicBool::new(cancelled), |b| {
            assert!(!partial.exists(), "each attempt starts without the last one's file");
            tried.push(b);
            std::fs::write(&partial, b"half a file").unwrap();
            result(b)
        });
        let left = partial.exists();
        let _ = std::fs::remove_dir_all(&d);
        (r, tried, left)
    }

    #[test]
    fn a_good_mkv_passes_the_check_wherever_it_looks() {
        let d = scratch("mkv-check");
        for (rate, middles) in [(60, [5.025, 5.042]), (120, [5.004, 5.021])] {
            let file = d.join(format!("{rate}.mkv"));
            let made = std::process::Command::new("ffmpeg")
                .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!("testsrc2=s=160x90:r={rate}:d=13"))
                .args(["-c:v", "libx264", "-preset", "ultrafast"])
                .arg(&file)
                .status();
            if !made.is_ok_and(|s| s.success()) {
                eprintln!("SKIPPED: no ffmpeg");
                return;
            }
            for middle in middles {
                // The second look starts at `middle`.
                decode_check(&file, middle * 2.0 + 2.0).unwrap();
            }
        }
        // And still sees damage.
        let file = d.join("60.mkv");
        let mut bytes = std::fs::read(&file).unwrap();
        let n = bytes.len();
        bytes[n / 3..n / 3 * 2].iter_mut().step_by(97).for_each(|b| *b ^= 0x55);
        std::fs::write(&file, bytes).unwrap();
        assert!(decode_check(&file, 13.0).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The only test that looks at the notices of this module's retries.
    #[test]
    fn a_failing_amf_export_starts_over_in_software_with_a_notice() {
        let _ = hw::take_notices();
        let (r, tried, left) = run(Backend::Amf, true, false, |b| {
            if b == Backend::Amf { Err(anyhow::anyhow!("driver reset\nmore")) } else { Ok(()) }
        });
        assert!(r.is_ok() && left, "{r:?}");
        assert_eq!(tried, [Backend::Amf, Backend::Software]);
        let notes = hw::take_notices();
        assert!(
            notes
                .iter()
                .any(|n| n
                    == "Export: the AMD AMF HEVC encoder failed (driver reset); exporting again with x265 (software)"),
            "{notes:?}"
        );
    }

    #[test]
    fn the_software_retry_needs_permission_and_an_encoder_to_blame() {
        let fail = |_| Err(anyhow::anyhow!("broken"));
        // Software fallback off: the error is the export's.
        assert_eq!(run(Backend::Amf, false, false, fail).1, [Backend::Amf]);
        // Cancelled, or an internal error: no second run.
        assert_eq!(run(Backend::Amf, true, true, fail).1, [Backend::Amf]);
        let panicked = |_| Err(guard::Panicked { what: "x".into(), message: "y".into() }.into());
        assert_eq!(run(Backend::Amf, true, false, panicked).1, [Backend::Amf]);
        // Software itself failing ends it.
        let (r, tried, _) = run(Backend::Software, true, false, fail);
        assert!(r.is_err() && tried == [Backend::Software]);
    }

    #[test]
    fn a_padded_picture_is_not_accepted() {
        assert!(check_size((1920, 1080), (1920, 1080)).is_ok());
        let e = check_size((1920, 1078), (1918, 1078)).unwrap_err().to_string();
        assert_eq!(e, "exported file is 1920x1078, expected 1918x1078");
    }
}

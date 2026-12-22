//! Export audio: the offline mix to raw f32 files, and audio-only files.

use super::{AUDIO_RATE, ExportProgress, ExportSettings, Phase};
use crate::audio_render::{CHANNELS, TimelineAudio};
use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use void_core::{Project, Time, TrackKind};
use void_media::process::spawn_tied;

/// Mix the range to raw f32 stereo files. Mixdown: one file; separate tracks:
/// one per audible audio track (the track soloed alone, its volume applied).
pub(super) fn render_audio(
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
    // From the whole project, also for separate tracks: together they sound
    // like the mix.
    let duck = match project.ducks() {
        true => match crate::duck::DuckPlan::build(project, &|| cancel.load(Ordering::Relaxed)) {
            Some(plan) => plan,
            None => bail!("cancelled"),
        },
        false => Default::default(),
    };
    let mut out = vec![];
    for (i, (p, name)) in jobs.into_iter().enumerate() {
        let path = dir.join(format!("audio{i}.f32"));
        let mut file = std::io::BufWriter::new(std::fs::File::create(&path)?);
        let mut audio = TimelineAudio::new(Arc::new(p), AUDIO_RATE);
        audio.set_duck_plan(duck.clone());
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

/// Encode the mixed audio (raw f32 stereo) to the output file and check it:
/// it must decode without errors and last as long as the range.
pub(super) fn encode_audio_only(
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
    let mut cmd = audio_only_command(s, mix, partial);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let out = spawn_tied(&mut cmd).and_then(|c| c.wait_with_output());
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
    let mut cmd = void_media::process::command(void_media::tools::ffmpeg());
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"]).arg(partial).args(["-f", "null", "-"]);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let check = spawn_tied(&mut cmd).and_then(|c| c.wait_with_output()).context("running ffmpeg")?;
    let errors = String::from_utf8_lossy(&check.stderr);
    if !check.status.success() || !errors.trim().is_empty() {
        bail!("the encoded audio doesn't decode cleanly:\n{}", errors.lines().take(3).collect::<Vec<_>>().join("\n"));
    }
    std::fs::rename(partial, &s.path)?;
    Ok(())
}

/// `ffmpeg` command that encodes the raw f32 stereo mix to a stand-alone audio file.
fn audio_only_command(s: &ExportSettings, mix: &Path, out: &Path) -> Command {
    let mut cmd = void_media::process::command(void_media::tools::ffmpeg());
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

#[cfg(test)]
mod tests {
    use super::super::AudioFormat;
    use super::super::test_util::{args_of, has};
    use super::*;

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
}

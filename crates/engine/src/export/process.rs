//! Export processes: the export thread and its panic handling, the `ffmpeg`
//! encoder command line and child, encoder names, and the registry of
//! partial files with the cleanup of temp files and stale partials.

use super::{AUDIO_RATE, Codec, ExportProgress, ExportSettings, Phase, RateMode};
use anyhow::{Context, Result};
use parking_lot::Mutex;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use void_media::backend::{self as hw, Backend, EncodeParams};
use void_media::guard;
use void_media::process::{spawn_tied, token_alive};

/// Run `job` on the export thread and turn its outcome into the final
/// [`Phase`]. A panic anywhere in it (audit bug 3) ends as
/// `Phase::Failed("internal error in the export: ...")` instead of a job
/// stuck in its last phase; `run` has already removed the partial file and
/// the temp folder by then.
pub(super) fn spawn_job(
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

// ---- Cleanup registry -----------------------------------------------------

pub(super) fn work_dir() -> PathBuf {
    void_media::paths::cache().unwrap_or_else(|| std::env::temp_dir().join("void-editor")).join("export")
}

fn registry() -> PathBuf {
    work_dir().join("in-progress.txt")
}

/// Registry lines are `<process token>\t<partial path>` (the pid; on Windows
/// with its start time, see `void_media::process::own_token`), so a second
/// running instance's export is never mistaken for a stale one.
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

pub(super) fn register(path: &Path) {
    let _lock = registry_lock();
    let _ = std::fs::create_dir_all(work_dir());
    let mut list = std::fs::read_to_string(registry()).unwrap_or_default();
    list.push_str(&format!("{}\t{}\n", void_media::process::own_token(), path.display()));
    write_registry(list);
}

/// Start a job's files: create its temp folder `tmp`, then register its
/// `partial`. A folder that can't be created fails the export before
/// anything is registered, so no stale entry is left (audit bug 24).
pub(super) fn begin_job(partial: &Path, tmp: &Path) -> Result<()> {
    std::fs::create_dir_all(tmp).with_context(|| format!("creating {}", tmp.display()))?;
    register(partial);
    Ok(())
}

pub(super) fn unregister(path: &Path) {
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
    token_alive(pid)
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

/// Run the file-writing part of an export. Whatever happens (success, error,
/// or a panic, which becomes a [`guard::Panicked`] error), the temp folder is
/// removed afterwards, and so is the partial output unless it succeeded.
pub(super) fn with_cleanup(partial: &Path, tmp: &Path, body: impl FnOnce() -> Result<()>) -> Result<()> {
    let result = guard::catch("the export", body).unwrap_or_else(|e| Err(e.into()));
    if result.is_err() {
        let _ = std::fs::remove_file(partial);
    }
    let _ = std::fs::remove_dir_all(tmp);
    result
}

/// "VAAPI H.264", "AMD AMF H.264", "x264 (software)", "NVIDIA NVENC HEVC (experimental)".
pub fn encoder_label(backend: Backend, codec: Codec) -> String {
    match backend {
        Backend::Vaapi => format!("VAAPI {}", codec.label()),
        Backend::Amf => format!("AMD AMF {}", codec.label()),
        Backend::Nvidia => format!("NVIDIA NVENC {} (experimental)", codec.label()),
        // D3D11VA has no encoder (never chosen for one); software encodes.
        Backend::Software | Backend::D3d11va => software_name(codec).to_string(),
    }
}

pub(super) fn software_name(codec: Codec) -> &'static str {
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

/// The hardware encoder exports of `codec` at `width`×`height` use on this
/// platform by default (VAAPI on Linux, AMF on Windows), or `None` where it
/// doesn't work. For tests and benches.
pub fn hardware_encoder_here(codec: Codec, width: u32, height: u32) -> Option<Backend> {
    let b = if cfg!(windows) { Backend::Amf } else { Backend::Vaapi };
    if b == Backend::Amf && hw::backend(b).size_note(codec, width, height).is_some() {
        return None;
    }
    hw::detect::probe_encode(b, codec, width, height, hw::detect::ENCODE_TIMEOUT).is_ok().then_some(b)
}

pub(super) fn spawn_ffmpeg(
    s: &ExportSettings,
    audio: &[(PathBuf, String)],
    out: &Path,
    backend: Backend,
) -> Result<Child> {
    let mut cmd = ffmpeg_command(s, audio, out, backend);
    cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    spawn_tied(&mut cmd).context("starting ffmpeg (is it installed?)")
}

fn ffmpeg_command(s: &ExportSettings, audio: &[(PathBuf, String)], out: &Path, backend: Backend) -> Command {
    let be = hw::backend(backend);
    let (w, h, fps) = (s.preset.width, s.preset.height, s.preset.fps);
    let kbps = s.bitrate_kbps;
    let mut cmd = void_media::process::command(void_media::tools::ffmpeg());
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"]);
    cmd.args(be.device_args());
    // Video from our pipe: NV12 already BT.709 limited range.
    // An NTSC rate as its exact fraction (30000/1001); a whole one as before.
    let rate = s.preset.rate();
    let rate = if s.preset.ntsc { format!("{}/{}", rate.num, rate.den) } else { fps.to_string() };
    cmd.args(["-f", "rawvideo", "-pix_fmt", "nv12", "-s", &format!("{w}x{h}"), "-r", &rate]);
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
        // (VAAPI and AMF CBR, else VBR with the peak at the average).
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

/// Keep the last lines of the encoder's stderr for error messages.
pub(super) fn collect_stderr(child: &mut Child) -> Arc<Mutex<Vec<String>>> {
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

#[cfg(test)]
mod tests {
    use super::super::test_util::{args_of, has, scratch};
    use super::super::{AudioFormat, Container, ExportJob, Framing, Preset};
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_temp_folder_that_cannot_be_made_registers_nothing() {
        let dir = scratch("begin-job");
        // A file where the folder should go: creating it fails.
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, b"").unwrap();
        let partial = dir.join(format!("x-{}.partial.mp4", std::process::id()));
        let listed = || {
            std::fs::read_to_string(registry())
                .unwrap_or_default()
                .lines()
                .any(|l| l.ends_with(&*partial.to_string_lossy()))
        };
        assert!(begin_job(&partial, &blocker.join("tmp")).is_err());
        assert!(!listed(), "no registry entry for a job that never started");
        // A folder that can be made: registered until unregistered.
        assert!(begin_job(&partial, &dir.join("tmp")).is_ok());
        assert!(listed());
        unregister(&partial);
        assert!(!listed());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_ntsc_rate_reaches_the_encoder_as_a_fraction() {
        let audio = [(PathBuf::from("mix.f32"), "Mix".to_string())];
        let s = ExportSettings {
            path: "x.mp4".into(),
            preset: Preset::matching_rate(1920, 1080, void_core::Rational::new(30000, 1001)),
            ..Default::default()
        };
        let args = args_of(&ffmpeg_command(&s, &audio, Path::new("x.partial.mp4"), Backend::Software));
        assert!(has(&args, ["-r", "30000/1001"]), "{args:?}");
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
        let want: Vec<String> = include_str!("../../tests/fixtures/export-args-before-backends.txt")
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

    /// The dialog's settings (size, rate, bitrate, rate mode, 2 s keyframe
    /// interval) reach AMF unchanged.
    #[test]
    fn amf_command_lines() {
        let audio = [(PathBuf::from("mix.f32"), "Mix".to_string())];
        let out = Path::new("x.partial.mp4");
        let mut s = ExportSettings { preset: Preset::P1080_120, bitrate_kbps: 40_000, ..Default::default() };
        let a = args_of(&ffmpeg_command(&s, &audio, out, Backend::Amf));
        for pair in [
            ["-c:v", "h264_amf"],
            ["-rc", "vbr_peak"],
            ["-b:v", "40000k"],
            ["-maxrate", "50000k"],
            ["-bufsize", "40000k"],
            ["-g", "240"],
            ["-r", "120"],
            ["-s", "1920x1080"],
            ["-pix_fmt", "nv12"],
            ["-colorspace", "bt709"],
            ["-movflags", "+faststart"],
        ] {
            assert!(has(&a, pair), "missing {pair:?}: {a:?}");
        }
        assert!(!a.iter().any(|x| x == "-init_hw_device" || x == "-vf"), "{a:?}");
        s.rate_mode = RateMode::Cbr;
        s.codec = Codec::Av1;
        let a = args_of(&ffmpeg_command(&s, &audio, out, Backend::Amf));
        assert!(has(&a, ["-c:v", "av1_amf"]) && has(&a, ["-rc", "cbr"]) && has(&a, ["-maxrate", "40000k"]), "{a:?}");
        // A size limit uses CBR.
        let s = ExportSettings { bitrate_kbps: 900, size_limit: Some(10_000_000), codec: Codec::Hevc, ..s };
        let a = args_of(&ffmpeg_command(&s, &audio, out, Backend::Amf));
        assert!(has(&a, ["-rc", "cbr"]) && has(&a, ["-maxrate", "900k"]) && has(&a, ["-tag:v", "hvc1"]), "{a:?}");
        assert_eq!(encoder_label(Backend::Amf, Codec::Av1), "AMD AMF AV1");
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
    fn partial_names() {
        assert_eq!(partial_path(Path::new("/a/b.mp4")), PathBuf::from("/a/b.partial.mp4"));
        assert_eq!(partial_path(Path::new("/a/b.mkv")), PathBuf::from("/a/b.partial.mkv"));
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
}

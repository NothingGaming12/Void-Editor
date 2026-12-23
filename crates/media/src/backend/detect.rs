//! Runtime detection of the hardware backends, and its on-disk cache.
//!
//! Every probe really opens the hardware: a decoder probe creates the device
//! and decodes one embedded 256×144 H.264 frame on it, downloading it to
//! system memory as playback does (D3D11VA also decodes one embedded HEVC,
//! AV1 and VP9 frame, to report which codecs the GPU decodes); an encoder probe runs the `ffmpeg`
//! program on 0.1 s of black. Each probe has a timeout, FFmpeg's own logging
//! is silenced while a decoder probe runs (a missing driver is an expected
//! answer, not an error to print), and every failure becomes an
//! "unavailable" with the reason, never a panic.

use super::{Backend, DecodeCodec, VideoCodec, args::backend};
use crate::HwAccel;
use crate::hwaccel::HwDevice;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// Longest a decoder probe may take before its backend counts as unavailable.
pub const DECODE_TIMEOUT: Duration = Duration::from_secs(2);
/// Longest an encoder probe (one `ffmpeg` run) may take.
pub const ENCODE_TIMEOUT: Duration = Duration::from_secs(8);
/// Bump when the probes change meaning, so old caches are ignored. (Windows
/// is at 3: 2 added D3D11VA, 3 added AMF, so older caches lack an entry.
/// Linux stays at 1, so its caches stay valid.)
#[cfg(not(windows))]
const DETECT_VERSION: u32 = 1;
#[cfg(windows)]
const DETECT_VERSION: u32 = 3;
/// Size of the detection's encoder probes (hardware encoders have minimum
/// sizes; HEVC VAAPI on RDNA4 needs a width of at least 384).
const PROBE_SIZE: (u32, u32) = (1280, 720);
/// One 256×144 H.264 High intra frame (Annex B), for the decoder probe.
const PROBE_H264: &[u8] = include_bytes!("../../assets/probe.h264");
/// One frame of each other codec the D3D11VA probe checks: HEVC Main
/// 512×288 (Annex B), AV1 Main 256×144 (low-overhead OBUs), VP9 profile 0
/// 256×144 (one raw frame). Sizes are checked after the download.
#[cfg_attr(not(windows), allow(dead_code))]
const PROBE_OTHERS: [(DecodeCodec, &[u8], (u32, u32)); 3] = [
    (DecodeCodec::Hevc, include_bytes!("../../assets/probe.hevc"), (512, 288)),
    (DecodeCodec::Av1, include_bytes!("../../assets/probe.av1"), (256, 144)),
    (DecodeCodec::Vp9, include_bytes!("../../assets/probe.vp9"), (256, 144)),
];

/// Whether one backend decodes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub backend: Backend,
    pub ok: bool,
    /// Why not (or a note when it works).
    pub detail: String,
    /// The codecs it decodes, for backends probed codec by codec (D3D11VA);
    /// empty for the others (their probe is H.264 only, and they are tried
    /// on every codec).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codecs: Vec<DecodeCodec>,
}

/// Whether one backend encodes one codec.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncodeStatus {
    pub backend: Backend,
    pub codec: VideoCodec,
    pub ok: bool,
    pub detail: String,
}

/// What a detection found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detection {
    /// The machine state it was made for ([`Prober::fingerprint`]).
    pub fingerprint: String,
    /// One entry per hardware backend of the platform that decodes.
    pub decode: Vec<Status>,
    /// One entry per backend (software included) and codec, once
    /// `encode_done`.
    pub encode: Vec<EncodeStatus>,
    pub encode_done: bool,
}

impl Detection {
    /// Ok if `b` decodes (software always does).
    pub fn decode_result(&self, b: Backend) -> Result<(), String> {
        if b == Backend::Software {
            return Ok(());
        }
        match self.decode.iter().find(|s| s.backend == b) {
            Some(s) if s.ok => Ok(()),
            Some(s) => Err(s.detail.clone()),
            None => Err("not detected".into()),
        }
    }

    /// Whether `b` decodes `codec`: it decodes at all, and its probe found the
    /// codec (backends without a per-codec probe are tried on every codec).
    pub fn decodes_codec(&self, b: Backend, codec: DecodeCodec) -> bool {
        if b == Backend::Software {
            return true;
        }
        self.decode
            .iter()
            .find(|s| s.backend == b)
            .is_some_and(|s| s.ok && (s.codecs.is_empty() || s.codecs.contains(&codec)))
    }

    /// The probe's answer for `b` encoding `codec`, `None` if not probed yet.
    pub fn encode_result(&self, b: Backend, codec: VideoCodec) -> Option<Result<(), String>> {
        let s = self.encode.iter().find(|s| s.backend == b && s.codec == codec)?;
        Some(if s.ok { Ok(()) } else { Err(s.detail.clone()) })
    }

    /// One line for the log: "VAAPI decode yes, encode H.264 HEVC AV1; NVIDIA no (…)";
    /// on Windows "D3D11VA decode yes (H.264 HEVC AV1 VP9); AMD AMF encode
    /// H.264 HEVC AV1; NVIDIA …".
    pub fn summary(&self) -> String {
        let mut parts = vec![];
        for b in Backend::hardware().iter().copied().chain([Backend::Software]) {
            let codecs = self.decode.iter().find(|s| s.backend == b).map_or(&[][..], |s| &s.codecs[..]);
            let dec = match self.decode_result(b) {
                Ok(()) if codecs.is_empty() => "decode yes".to_string(),
                Ok(()) => format!("decode yes ({})", codecs.iter().map(|c| c.label()).collect::<Vec<_>>().join(" ")),
                Err(why) => format!("decode no ({why})"),
            };
            if !b.encodes() {
                parts.push(format!("{} {dec}", b.label()));
                continue;
            }
            let enc: Vec<&str> =
                self.encode.iter().filter(|e| e.backend == b && e.ok).map(|e| e.codec.label()).collect();
            let enc = if !self.encode_done {
                "encode not probed yet".to_string()
            } else if enc.is_empty() {
                "encode none".to_string()
            } else {
                format!("encode {}", enc.join(" "))
            };
            if !b.decodes() {
                parts.push(format!("{} {enc}", b.label()));
                continue;
            }
            parts.push(format!("{} {dec}, {enc}", b.label()));
        }
        parts.join("; ")
    }
}

/// Runs the probes. The real one is [`SystemProber`]; tests use fakes.
pub trait Prober: Send + Sync + 'static {
    /// Open the backend's decoder and decode a frame.
    fn decode(&self, b: Backend) -> Result<(), String>;
    /// Like [`Self::decode`], also naming the codecs that decode, for
    /// backends probed codec by codec (empty: not probed per codec).
    fn decode_codecs(&self, b: Backend) -> Result<Vec<DecodeCodec>, String> {
        self.decode(b).map(|()| vec![])
    }
    /// Encode a moment of video with the backend's encoder for `codec`.
    fn encode(&self, b: Backend, codec: VideoCodec) -> Result<(), String>;
    /// Identifies the machine state (FFmpeg build, drivers): a cached
    /// detection is used only while this is unchanged.
    fn fingerprint(&self) -> String;
}

/// The real probes.
pub struct SystemProber;

impl Prober for SystemProber {
    fn decode(&self, b: Backend) -> Result<(), String> {
        probe_decode(b.decode_accel())
    }

    fn decode_codecs(&self, b: Backend) -> Result<Vec<DecodeCodec>, String> {
        #[cfg(windows)]
        if b == Backend::D3d11va {
            return probe_decode_codecs(b.decode_accel());
        }
        self.decode(b).map(|()| vec![])
    }

    fn encode(&self, b: Backend, codec: VideoCodec) -> Result<(), String> {
        probe_encode(b, codec, PROBE_SIZE.0, PROBE_SIZE.1, ENCODE_TIMEOUT)
    }

    fn fingerprint(&self) -> String {
        system_fingerprint()
    }
}

/// Probe every hardware backend's decoder in parallel. A probe that doesn't
/// answer within `timeout` counts as unavailable (its thread is left to
/// finish on its own).
pub fn detect_decode(prober: &Arc<dyn Prober>, timeout: Duration) -> Vec<Status> {
    let mut deadline = None;
    detect_decode_until(prober, timeout, |rx| {
        // The clock starts once every probe thread has been spawned.
        let deadline = *deadline.get_or_insert_with(|| Instant::now() + timeout);
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok()
    })
}

/// One decoder probe's answer.
pub(super) type DecodeAnswer = (Backend, Result<Vec<DecodeCodec>, String>);

/// [`detect_decode`] with the waiting left to the caller: `next` returns the
/// next answer, or `None` once the time is up (`timeout` is then only named
/// in the message). Tests decide when that is, without a clock.
pub(super) fn detect_decode_until(
    prober: &Arc<dyn Prober>,
    timeout: Duration,
    mut next: impl FnMut(&Receiver<DecodeAnswer>) -> Option<DecodeAnswer>,
) -> Vec<Status> {
    let backends = Backend::decoders();
    let (tx, rx) = channel();
    for &b in &backends {
        let (thread_tx, prober) = (tx.clone(), prober.clone());
        let spawned = std::thread::Builder::new().name(format!("probe-{}", b.id())).spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prober.decode_codecs(b)))
                .unwrap_or_else(|_| Err("the probe crashed".into()));
            let _ = thread_tx.send((b, r));
        });
        if spawned.is_err() {
            let _ = tx.send((b, Err("couldn't start the probe".into())));
        }
    }
    drop(tx);
    let mut got = vec![];
    while got.len() < backends.len() {
        match next(&rx) {
            Some(r) => got.push(r),
            None => break,
        }
    }
    if got.len() < backends.len() {
        // The probes still running are the abandoned ones.
        QuietLog::abandon();
    }
    backends
        .iter()
        .map(|&b| match got.iter().find(|(g, _)| *g == b) {
            Some((_, Ok(codecs))) => Status { backend: b, ok: true, detail: String::new(), codecs: codecs.clone() },
            Some((_, Err(why))) => Status { backend: b, ok: false, detail: why.clone(), codecs: vec![] },
            None => Status {
                backend: b,
                ok: false,
                detail: format!("timed out after {:.0} s", timeout.as_secs_f32()),
                codecs: vec![],
            },
        })
        .collect()
}

/// Probe every backend's encoders (hardware and software), one thread per
/// backend, codecs one after another. `timeout` bounds each probe. Backends
/// without encoders (D3D11VA) aren't probed.
pub fn detect_encode(prober: &Arc<dyn Prober>, timeout: Duration) -> Vec<EncodeStatus> {
    let backends: Vec<Backend> = Backend::encoders().into_iter().chain([Backend::Software]).collect();
    let (tx, rx) = channel();
    for &b in &backends {
        let (tx, prober) = (tx.clone(), prober.clone());
        let _ = std::thread::Builder::new().name(format!("probe-enc-{}", b.id())).spawn(move || {
            for codec in VideoCodec::ALL {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prober.encode(b, codec)))
                    .unwrap_or_else(|_| Err("the probe crashed".into()));
                let _ = tx.send((b, codec, r));
            }
        });
    }
    drop(tx);
    // Each thread runs at most three probes, each bounded by `timeout`.
    let deadline = Instant::now() + timeout * 3 + Duration::from_secs(1);
    let mut got = vec![];
    while got.len() < backends.len() * VideoCodec::ALL.len() {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(r) => got.push(r),
            Err(_) => break,
        }
    }
    let mut out = vec![];
    for &b in &backends {
        for codec in VideoCodec::ALL {
            let r = got.iter().find(|(gb, gc, _)| *gb == b && *gc == codec).map(|(_, _, r)| r.clone());
            out.push(match r {
                Some(Ok(())) => EncodeStatus { backend: b, codec, ok: true, detail: String::new() },
                Some(Err(why)) => EncodeStatus { backend: b, codec, ok: false, detail: why },
                None => EncodeStatus { backend: b, codec, ok: false, detail: "timed out".into() },
            });
        }
    }
    out
}

/// Silences FFmpeg's log while held (nested holders share one saved level).
pub(super) struct QuietLog {
    /// The [`QuietState::generation`] it was made in: a holder from before
    /// [`QuietLog::abandon`] no longer counts.
    generation: u64,
}

pub(super) struct QuietState {
    /// Live holders.
    pub(super) holders: u32,
    /// The level to restore when the last one goes.
    saved: i32,
    /// Bumped by [`QuietLog::abandon`].
    pub(super) generation: u64,
}

pub(super) static QUIET: std::sync::Mutex<QuietState> =
    std::sync::Mutex::new(QuietState { holders: 0, saved: 0, generation: 0 });

impl QuietLog {
    pub(super) fn new() -> Self {
        let mut q = QUIET.lock().unwrap_or_else(|e| e.into_inner());
        if q.holders == 0 {
            // SAFETY: plain global getters/setters.
            q.saved = unsafe { ffmpeg_sys_next::av_log_get_level() };
            unsafe { ffmpeg_sys_next::av_log_set_level(ffmpeg_sys_next::AV_LOG_QUIET) };
        }
        q.holders += 1;
        QuietLog { generation: q.generation }
    }

    /// Restore the log level now, whoever still holds it: called when a
    /// probe is abandoned after its timeout, so a hung probe thread doesn't
    /// keep FFmpeg's errors muted for the rest of the session (audit bug
    /// 16). The abandoned holders no longer count when they finish.
    pub(super) fn abandon() {
        let mut q = QUIET.lock().unwrap_or_else(|e| e.into_inner());
        if q.holders > 0 {
            unsafe { ffmpeg_sys_next::av_log_set_level(q.saved) };
            q.holders = 0;
        }
        q.generation += 1;
    }
}

impl Drop for QuietLog {
    fn drop(&mut self) {
        let mut q = QUIET.lock().unwrap_or_else(|e| e.into_inner());
        if q.generation != self.generation || q.holders == 0 {
            return;
        }
        q.holders -= 1;
        if q.holders == 0 {
            unsafe { ffmpeg_sys_next::av_log_set_level(q.saved) };
        }
    }
}

/// Open `accel`'s device, decode one H.264 frame on it and download it to
/// system memory, the way playback uses it.
pub fn probe_decode(accel: HwAccel) -> Result<(), String> {
    crate::init();
    let _quiet = QuietLog::new();
    if accel.pixel_format().is_none() {
        return Ok(());
    }
    let device = open_probe_device(accel)?;
    probe_one(&device, accel, ffmpeg_next::codec::Id::H264, PROBE_H264, (256, 144))
}

/// [`probe_decode`] for every codec in [`DecodeCodec::ALL`] on one device:
/// the codecs that decode, or why none does (H.264's error first).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn probe_decode_codecs(accel: HwAccel) -> Result<Vec<DecodeCodec>, String> {
    use ffmpeg_next::codec::Id;
    crate::init();
    let _quiet = QuietLog::new();
    if accel.pixel_format().is_none() {
        return Ok(vec![]);
    }
    let device = open_probe_device(accel)?;
    let mut ok = vec![];
    let mut first_err = None;
    let samples = std::iter::once((DecodeCodec::H264, PROBE_H264, (256, 144)))
        .chain(PROBE_OTHERS.iter().map(|&(c, d, s)| (c, d, s)));
    for (codec, data, size) in samples {
        let id = match codec {
            DecodeCodec::H264 => Id::H264,
            DecodeCodec::Hevc => Id::HEVC,
            DecodeCodec::Av1 => Id::AV1,
            DecodeCodec::Vp9 => Id::VP9,
        };
        match probe_one(&device, accel, id, data, size) {
            Ok(()) => ok.push(codec),
            Err(e) => {
                log::debug!("{accel:?} {} probe: {e}", codec.label());
                first_err.get_or_insert(format!("{}: {e}", codec.label()));
            }
        }
    }
    if ok.is_empty() {
        return Err(first_err.unwrap_or_else(|| "no codec decodes".into()));
    }
    Ok(ok)
}

fn open_probe_device(accel: HwAccel) -> Result<HwDevice, String> {
    HwDevice::create(accel).map_err(|e| {
        let e = format!("{e:#}");
        match accel {
            HwAccel::Nvdec => {
                log::debug!("NVDEC probe: {e}");
                "no NVIDIA driver or GPU".to_string()
            }
            _ => e,
        }
    })
}

/// Decode one frame (`data`, a whole packet of codec `id`) on `device` and
/// download it; it must come out `size`.
fn probe_one(
    device: &HwDevice,
    accel: HwAccel,
    id: ffmpeg_next::codec::Id,
    data: &[u8],
    size: (u32, u32),
) -> Result<(), String> {
    use ffmpeg_next::{Packet, codec, decoder, frame};
    use ffmpeg_sys_next as sys;
    let Some(fmt) = accel.pixel_format() else { return Ok(()) };
    // AV1: FFmpeg's own decoder is the one with hardware acceleration.
    let dec = match id {
        codec::Id::AV1 => decoder::find_by_name("av1"),
        _ => decoder::find(id),
    };
    let dec = dec.ok_or_else(|| format!("FFmpeg has no {id:?} decoder"))?;
    let mut ctx = codec::context::Context::new_with_codec(dec);
    // SAFETY: the context is fresh and owned here; the device outlives it.
    unsafe {
        let raw = ctx.as_mut_ptr();
        (*raw).hw_device_ctx = sys::av_buffer_ref(device.ctx);
        (*raw).opaque = fmt as i32 as isize as *mut _;
        (*raw).get_format = Some(crate::decode::get_hw_format);
    }
    let mut dec = ctx.decoder().video().map_err(|e| format!("opening the decoder: {e}"))?;
    let packet = Packet::copy(data);
    dec.send_packet(&packet).map_err(|e| format!("decoding: {e}"))?;
    dec.send_eof().map_err(|e| format!("decoding: {e}"))?;
    let mut f = frame::Video::empty();
    dec.receive_frame(&mut f).map_err(|e| format!("decoding: {e}"))?;
    if !crate::hwaccel::is_hw_format(f.format()) {
        return Err("the hardware decoder wasn't used (FFmpeg fell back to software)".into());
    }
    let mut sw = frame::Video::empty();
    // SAFETY: both frames are valid; the transfer allocates `sw`.
    let ret = unsafe { sys::av_hwframe_transfer_data(sw.as_mut_ptr(), f.as_ptr(), 0) };
    if ret < 0 {
        return Err(format!("downloading the frame: {}", ffmpeg_next::Error::from(ret)));
    }
    if (sw.width(), sw.height()) != size {
        return Err(format!("decoded frame is {}x{}, expected {}x{}", sw.width(), sw.height(), size.0, size.1));
    }
    Ok(())
}

/// Encode 0.1 s of black at `width`×`height` with `b`'s encoder for `codec`
/// through the `ffmpeg` program, the way exports run it.
pub fn probe_encode(b: Backend, codec: VideoCodec, width: u32, height: u32, timeout: Duration) -> Result<(), String> {
    let be = backend(b);
    let mut cmd = crate::process::command(crate::tools::ffmpeg());
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
    cmd.args(be.device_args());
    cmd.args(["-f", "lavfi", "-i"]).arg(format!("color=black:s={width}x{height}:d=0.1"));
    cmd.arg("-vf").args([be.upload_filter(), "-c:v", be.encoder(codec), "-f", "null", "-"]);
    run_with_timeout(cmd, timeout)
}

/// How long a killed probe gets to disappear, and a finished one's messages to arrive.
const KILL_GRACE: Duration = Duration::from_secs(1);

/// Run `cmd` (stdout discarded); Ok on exit status 0, else the first line of
/// its error output. Killed after `timeout`, and with the editor (a driver
/// can hang an encoder for good: seen with AMF's AV1 encoder on Windows). This
/// returns soon after `timeout` even when the kill has no effect yet, as with
/// a process stuck inside its driver.
pub(crate) fn run_with_timeout(mut cmd: Command, timeout: Duration) -> Result<(), String> {
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = crate::process::spawn_tied(&mut cmd).map_err(|e| format!("couldn't run ffmpeg: {e}"))?;
    let stderr = child.stderr.take();
    let (tx, reader) = channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = stderr {
            use std::io::Read;
            let _ = e.read_to_string(&mut s);
        }
        let _ = tx.send(s);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let gone = Instant::now() + KILL_GRACE;
                while Instant::now() < gone && matches!(child.try_wait(), Ok(None)) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                return Err(format!("timed out after {:.0} s", timeout.as_secs_f32()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => {
                let _ = child.kill();
                return Err(format!("waiting for ffmpeg: {e}"));
            }
        }
    };
    if status.success() {
        return Ok(());
    }
    // Something else may still hold the pipe open: don't wait for that.
    let err = reader.recv_timeout(KILL_GRACE).unwrap_or_default();
    let first = err.lines().map(strip_log_prefix).find(|l| !l.is_empty()).unwrap_or("").to_string();
    Err(if first.is_empty() { format!("ffmpeg failed ({status})") } else { first })
}

/// "[h264_nvenc @ 0x5600] Cannot load libcuda.so.1" → "Cannot load libcuda.so.1".
fn strip_log_prefix(line: &str) -> &str {
    let mut l = line.trim();
    while l.starts_with('[') {
        match l.find("] ") {
            Some(i) => l = l[i + 2..].trim_start(),
            None => break,
        }
    }
    l
}

/// Fingerprint of what decides the probes' answers: the FFmpeg libraries
/// and program, the kernel, the GPU device nodes and the user-space drivers
/// (VA-API drivers, libcuda, the NVIDIA kernel module's version). A cached
/// detection is reused only while it is unchanged; Re-detect ignores it.
pub fn system_fingerprint() -> String {
    let mut parts = vec![format!("v{DETECT_VERSION}"), crate::ffmpeg_version()];
    let read = |p: &str| std::fs::read_to_string(p).map(|s| s.lines().next().unwrap_or("").to_string());
    parts.push(read("/proc/sys/kernel/osrelease").unwrap_or_default());
    parts.push(read("/proc/driver/nvidia/version").unwrap_or_default());
    let mtime = |p: &Path| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs())
    };
    let mut nodes: Vec<String> = std::fs::read_dir("/dev/dri")
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    nodes.sort();
    parts.push(nodes.join(","));
    parts.push(Path::new("/dev/nvidiactl").exists().to_string());
    for dir in ["/usr/lib/dri", "/usr/lib64/dri", "/usr/lib/x86_64-linux-gnu/dri"] {
        let mut drivers: Vec<String> = std::fs::read_dir(dir)
            .map(|d| {
                d.flatten()
                    .filter(|e| e.file_name().to_string_lossy().ends_with("_drv_video.so"))
                    .map(|e| format!("{}@{}", e.file_name().to_string_lossy(), mtime(&e.path())))
                    .collect()
            })
            .unwrap_or_default();
        drivers.sort();
        parts.push(drivers.join(","));
    }
    for lib in ["/usr/lib/libcuda.so.1", "/usr/lib64/libcuda.so.1", "/usr/lib/x86_64-linux-gnu/libcuda.so.1"] {
        parts.push(mtime(Path::new(lib)).to_string());
    }
    let ffmpeg = std::env::var_os("PATH")
        .and_then(|paths| std::env::split_paths(&paths).map(|d| d.join("ffmpeg")).find(|p| p.is_file()));
    parts.push(ffmpeg.map_or(0, |p| mtime(&p)).to_string());
    #[cfg(windows)]
    parts.push(windows_fingerprint(&mtime));
    parts.join("|")
}

/// Windows half of [`system_fingerprint`]: the `ffmpeg.exe` that runs, the
/// FFmpeg DLLs next to it, AMD's AMF runtime, the OS build and every display adapter's driver
/// (description and version from the registry: a driver update changes it).
#[cfg(windows)]
fn windows_fingerprint(mtime: &dyn Fn(&Path) -> u64) -> String {
    let mut parts = vec![];
    let ffmpeg = std::path::PathBuf::from(crate::tools::ffmpeg());
    let ffmpeg = if ffmpeg.is_file() {
        Some(ffmpeg)
    } else {
        std::env::var_os("PATH")
            .and_then(|paths| std::env::split_paths(&paths).map(|d| d.join("ffmpeg.exe")).find(|p| p.is_file()))
    };
    parts.push(ffmpeg.as_deref().map_or(0, mtime).to_string());
    if let Some(dir) = ffmpeg.as_deref().and_then(Path::parent) {
        let mut dlls: Vec<String> = std::fs::read_dir(dir)
            .map(|d| {
                d.flatten()
                    .filter(|e| e.file_name().to_string_lossy().starts_with("avcodec"))
                    .map(|e| format!("{}@{}", e.file_name().to_string_lossy(), mtime(&e.path())))
                    .collect()
            })
            .unwrap_or_default();
        dlls.sort();
        parts.push(dlls.join(","));
    }
    // The AMF runtime comes with the AMD driver (and goes with it).
    let system = std::env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), std::path::PathBuf::from);
    parts.push(mtime(&system.join(r"System32\amfrt64.dll")).to_string());
    let os = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    parts.push(registry_text(os, "CurrentBuildNumber").unwrap_or_default());
    parts.push(registry_number(os, "UBR").map_or(String::new(), |n| n.to_string()));
    // Display adapters: {4d36e968-...} is the display device class.
    let class = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    for i in 0..16 {
        let key = format!(r"{class}\{i:04}");
        let Some(desc) = registry_text(&key, "DriverDesc") else { continue };
        let version = registry_text(&key, "DriverVersion").unwrap_or_default();
        parts.push(format!("{desc}@{version}"));
    }
    parts.join("|")
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A string value under HKEY_LOCAL_MACHINE.
#[cfg(windows)]
fn registry_text(key: &str, name: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let mut buf = [0u16; 512];
    let mut len = std::mem::size_of_val(&buf) as u32;
    // SAFETY: the buffer and its size in bytes are passed together.
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    let n = (len as usize / 2).saturating_sub(1).min(buf.len());
    (r == 0).then(|| String::from_utf16_lossy(&buf[..n])).filter(|s| !s.is_empty())
}

/// A DWORD value under HKEY_LOCAL_MACHINE.
#[cfg(windows)]
fn registry_number(key: &str, name: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
    let (mut v, mut len) = (0u32, 4u32);
    // SAFETY: a DWORD out-value and its size.
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut v as *mut u32).cast(),
            &mut len,
        )
    };
    (r == 0).then_some(v)
}

/// A cached detection for `fingerprint`, if the file holds a complete one.
pub fn load_cache(path: &Path, fingerprint: &str) -> Option<Detection> {
    let text = std::fs::read_to_string(path).ok()?;
    let d: Detection = ron::from_str(&text).ok()?;
    (d.fingerprint == fingerprint && d.encode_done).then_some(d)
}

/// Write `d` to `path` (atomically: a temporary file, then a rename).
pub fn save_cache(path: &Path, d: &Detection) {
    let Ok(text) = ron::ser::to_string_pretty(d, ron::ser::PrettyConfig::default().new_line("\n")) else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

//! Hardware backends for decoding and encoding, behind one interface.
//!
//! A [`Backend`] is a family of hardware (or the CPU) that can decode in
//! process (through [`HwAccel`]) and encode through the `ffmpeg` program
//! ([`HwBackend`], [`backend`]). The engine never names VAAPI or NVIDIA: it
//! asks this module for the decoder to open ([`decode_accel`]), the encoder
//! for an export ([`choose_encoder`]) or for background renders
//! ([`intra_encoder`]), and builds `ffmpeg` arguments through [`HwBackend`].
//!
//! * **Detection** ([`detect`]): at start-up every hardware backend this
//!   platform can have is probed for real (a tiny in-process decode, a tiny
//!   `ffmpeg` encode), each with a short timeout, and the result is cached on
//!   disk, keyed by a fingerprint of the FFmpeg build and the GPU drivers.
//!   Nothing is assumed: a backend that isn't detected isn't used.
//! * **Choice**: the user picks [`Choice::Auto`] (the default), a backend, or
//!   software, separately for decoding and encoding ([`configure`]).
//! * **Resolution** ([`resolve`], pure): the chosen backend, then another
//!   working hardware backend in the platform's order, then software. Auto
//!   follows the platform order ([`Backend::hardware`]), which lists VAAPI
//!   before NVIDIA, so Auto never picks NVIDIA over a working VAAPI.
//! * **Fallback notices** ([`push_notice`], [`take_notices`]): when a choice
//!   can't be honoured, or a hardware decode fails mid-file, a one-line
//!   message is queued for the status bar and logged.
//!
//! Windows decodes through [`Backend::D3d11va`] (vendor-neutral, decode
//! only) and encodes through [`Backend::Amf`] (AMD, encode only): each side
//! lists only the backends that can do its job ([`Backend::decoders`],
//! [`Backend::encoders`]). On Windows the experimental NVENC encoder is used
//! only when the user picks it ([`encoder_candidates`]). Adding a backend
//! means a variant of [`Backend`] (and of [`HwAccel`] if it decodes),
//! an [`HwBackend`] implementation, its probes and its place in
//! [`Backend::hardware`]; nothing in the engine changes.

mod args;
pub mod detect;

pub use args::{EncodeParams, HwBackend, backend, cli_devices, render_node};
pub use detect::{Detection, EncodeStatus, Prober, Status, SystemProber};

use crate::HwAccel;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

/// A family of decode/encode hardware, or the CPU.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Backend {
    /// VA-API (Linux, AMD and Intel): in-process decode, `*_vaapi` encoders.
    Vaapi,
    /// NVIDIA: NVDEC decode through FFmpeg's CUDA hwaccel, `*_nvenc`
    /// encoders. **Experimental and untested on real NVIDIA hardware.**
    Nvidia,
    /// The CPU: FFmpeg's software decoders, x264 / x265 / SVT-AV1.
    Software,
    /// Direct3D 11 video decoding (Windows, any GPU vendor). Decode only:
    /// encoding on Windows is a separate backend ([`Backend::Amf`]).
    D3d11va,
    /// AMD's Advanced Media Framework (Windows): `*_amf` encoders for
    /// exports. Encode only: AMD GPUs decode through D3D11VA.
    Amf,
}

impl Backend {
    /// Hardware backends this platform can have, in Auto's order of
    /// preference. VAAPI comes first: Auto never picks NVIDIA over a working
    /// VAAPI. Windows: D3D11VA (decode, vendor-neutral) and AMF (encode)
    /// before NVIDIA.
    pub fn hardware() -> &'static [Backend] {
        #[cfg(target_os = "linux")]
        return &[Backend::Vaapi, Backend::Nvidia];
        #[cfg(target_os = "windows")]
        return &[Backend::D3d11va, Backend::Amf, Backend::Nvidia];
        #[allow(unreachable_code)]
        &[]
    }

    /// The hardware backends that can decode, in Auto's order.
    pub fn decoders() -> Vec<Backend> {
        Self::hardware().iter().copied().filter(|b| b.decodes()).collect()
    }

    /// The hardware backends that can encode, in Auto's order.
    pub fn encoders() -> Vec<Backend> {
        Self::hardware().iter().copied().filter(|b| b.encodes()).collect()
    }

    /// Whether this backend decodes (AMF encodes only).
    pub fn decodes(self) -> bool {
        self != Backend::Amf
    }

    /// Whether this backend has encoders (D3D11VA decodes only).
    pub fn encodes(self) -> bool {
        self != Backend::D3d11va
    }

    /// Settings / cache identifier.
    pub fn id(self) -> &'static str {
        match self {
            Backend::Vaapi => "vaapi",
            Backend::Nvidia => "nvidia",
            Backend::Software => "software",
            Backend::D3d11va => "d3d11va",
            Backend::Amf => "amf",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Backend::Vaapi => "VAAPI",
            Backend::Nvidia => "NVIDIA",
            Backend::Software => "Software",
            Backend::D3d11va => "D3D11VA",
            Backend::Amf => "AMD AMF",
        }
    }

    /// Experimental backends carry a visible warning in the UI.
    pub fn experimental(self) -> bool {
        self == Backend::Nvidia
    }

    /// The in-process decoder of this backend.
    pub fn decode_accel(self) -> HwAccel {
        match self {
            #[cfg(target_os = "linux")]
            Backend::Vaapi => HwAccel::Vaapi,
            #[cfg(not(target_os = "linux"))]
            Backend::Vaapi => HwAccel::Software,
            Backend::Nvidia => HwAccel::Nvdec,
            Backend::Software => HwAccel::Software,
            #[cfg(windows)]
            Backend::D3d11va => HwAccel::D3d11va,
            #[cfg(not(windows))]
            Backend::D3d11va => HwAccel::Software,
            // Encode only.
            Backend::Amf => HwAccel::Software,
        }
    }

    /// The backend an in-process decoder belongs to.
    pub fn of_accel(accel: HwAccel) -> Backend {
        match accel {
            HwAccel::Software => Backend::Software,
            #[cfg(target_os = "linux")]
            HwAccel::Vaapi => Backend::Vaapi,
            HwAccel::Nvdec => Backend::Nvidia,
            #[cfg(windows)]
            HwAccel::D3d11va => Backend::D3d11va,
        }
    }
}

/// A codec the decoder probes check one by one (D3D11VA reports which of
/// these the GPU decodes; a file in any other codec decodes in software).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DecodeCodec {
    H264,
    Hevc,
    Av1,
    Vp9,
}

impl DecodeCodec {
    pub const ALL: [DecodeCodec; 4] = [DecodeCodec::H264, DecodeCodec::Hevc, DecodeCodec::Av1, DecodeCodec::Vp9];

    pub fn label(self) -> &'static str {
        match self {
            DecodeCodec::H264 => "H.264",
            DecodeCodec::Hevc => "HEVC",
            DecodeCodec::Av1 => "AV1",
            DecodeCodec::Vp9 => "VP9",
        }
    }

    /// The probe codec for an FFmpeg codec id, if it is one.
    pub fn of(id: ffmpeg_next::codec::Id) -> Option<DecodeCodec> {
        use ffmpeg_next::codec::Id;
        match id {
            Id::H264 => Some(DecodeCodec::H264),
            Id::HEVC => Some(DecodeCodec::Hevc),
            Id::AV1 => Some(DecodeCodec::Av1),
            Id::VP9 => Some(DecodeCodec::Vp9),
            _ => None,
        }
    }
}

/// Text shown next to experimental backends.
pub const EXPERIMENTAL_NOTE: &str = "Experimental, untested, please report bugs";

/// Where bugs are reported (the app opens it with its link opener).
pub const BUG_REPORT_URL: &str = "https://github.com/NothingGaming12/Void-Editor/issues/new";

/// The user's choice for decoding or encoding.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Choice {
    /// The first working hardware backend in the platform's order, else
    /// software.
    #[default]
    Auto,
    /// This backend first, then the others as for Auto.
    Prefer(Backend),
}

impl Choice {
    /// Every choice on any platform.
    pub const ALL: [Choice; 6] = [
        Choice::Auto,
        Choice::Prefer(Backend::Vaapi),
        Choice::Prefer(Backend::Nvidia),
        Choice::Prefer(Backend::D3d11va),
        Choice::Prefer(Backend::Amf),
        Choice::Prefer(Backend::Software),
    ];

    /// The choices for decoding (`decode`) or encoding offered on a platform
    /// with `hardware` backends, in menu order: Auto, the backends that can
    /// do it, Software. (Linux: Auto, VAAPI, NVIDIA, Software for both.)
    pub fn options_for(hardware: &[Backend], decode: bool) -> Vec<Choice> {
        std::iter::once(Choice::Auto)
            .chain(
                hardware.iter().copied().filter(|b| if decode { b.decodes() } else { b.encodes() }).map(Choice::Prefer),
            )
            .chain([Choice::Prefer(Backend::Software)])
            .collect()
    }

    /// [`Self::options_for`] this platform.
    pub fn options(decode: bool) -> Vec<Choice> {
        Self::options_for(Backend::hardware(), decode)
    }

    /// The settings value ("auto", "vaapi", "nvidia", "d3d11va", "amf",
    /// "software").
    pub fn id(self) -> &'static str {
        match self {
            Choice::Auto => "auto",
            Choice::Prefer(b) => b.id(),
        }
    }

    /// Reads a settings value; anything unknown is Auto.
    pub fn parse(s: &str) -> Choice {
        match s.trim().to_ascii_lowercase().as_str() {
            "vaapi" => Choice::Prefer(Backend::Vaapi),
            "nvidia" | "nvdec" | "nvenc" | "cuda" => Choice::Prefer(Backend::Nvidia),
            "software" | "cpu" => Choice::Prefer(Backend::Software),
            "d3d11va" | "d3d11" | "dxva" => Choice::Prefer(Backend::D3d11va),
            "amf" | "amd" => Choice::Prefer(Backend::Amf),
            _ => Choice::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Choice::Auto => "Auto",
            Choice::Prefer(Backend::Vaapi) => "VAAPI",
            Choice::Prefer(Backend::Nvidia) => "NVIDIA (experimental)",
            Choice::Prefer(Backend::Software) => "Software",
            Choice::Prefer(Backend::D3d11va) => "D3D11VA",
            Choice::Prefer(Backend::Amf) => "AMD AMF",
        }
    }
}

/// A video codec we can encode.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
}

impl VideoCodec {
    pub const ALL: [VideoCodec; 3] = [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1];

    pub fn label(self) -> &'static str {
        match self {
            VideoCodec::H264 => "H.264",
            VideoCodec::Hevc => "HEVC",
            VideoCodec::Av1 => "AV1",
        }
    }

    /// Settings identifier ("h264", "hevc", "av1").
    pub fn id(self) -> &'static str {
        match self {
            VideoCodec::H264 => "h264",
            VideoCodec::Hevc => "hevc",
            VideoCodec::Av1 => "av1",
        }
    }

    /// Reads an identifier; anything unknown is H.264 (as older files expect).
    pub fn parse(s: &str) -> VideoCodec {
        match s {
            "hevc" => VideoCodec::Hevc,
            "av1" => VideoCodec::Av1,
            _ => VideoCodec::H264,
        }
    }
}

/// What [`resolve`] picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub backend: Backend,
    /// Set when the user's explicit choice couldn't be used: the status-bar
    /// message saying what is used instead and why.
    pub fallback: Option<String>,
    /// Backends tried before this one, with the reason each was skipped.
    pub skipped: Vec<(Backend, String)>,
}

/// The order backends are tried in for `choice`: the chosen one, then the
/// other hardware backends in the platform's order, then software (when
/// `software` is allowed). Software as the choice is software alone.
pub fn order(choice: Choice, hardware: &[Backend], software: bool) -> Vec<Backend> {
    let mut out = vec![];
    match choice {
        Choice::Prefer(Backend::Software) => return vec![Backend::Software],
        Choice::Prefer(b) => out.push(b),
        Choice::Auto => {}
    }
    for &b in hardware {
        if !out.contains(&b) {
            out.push(b);
        }
    }
    if software {
        out.push(Backend::Software);
    }
    out
}

/// Pick a backend: the first in [`order`] that `works` (which says why not
/// otherwise). `what` is "decoding" or "encoding", for the messages. Pure:
/// the probes are in `works`. A chosen backend that isn't one of this
/// platform's (`hardware`) is skipped with "not available on this platform".
pub fn resolve(
    choice: Choice,
    hardware: &[Backend],
    software: bool,
    what: &str,
    mut works: impl FnMut(Backend) -> Result<(), String>,
) -> Result<Resolved, String> {
    let mut skipped = vec![];
    for b in order(choice, hardware, software) {
        let result = if b != Backend::Software && !hardware.contains(&b) {
            Err("not available on this platform".to_string())
        } else {
            works(b)
        };
        match result {
            Ok(()) => {
                let fallback = match (choice, skipped.first()) {
                    (Choice::Prefer(want), Some((first, why))) if *first == want => Some(format!(
                        "{} {what} unavailable ({why}); using {}",
                        want.label(),
                        if b == Backend::Software { "software".to_string() } else { b.label().to_string() }
                    )),
                    _ => None,
                };
                return Ok(Resolved { backend: b, fallback, skipped });
            }
            Err(why) => skipped.push((b, why)),
        }
    }
    Err(if skipped.is_empty() {
        format!("no backend for {what}")
    } else {
        skipped.iter().map(|(b, why)| format!("{}: {why}", b.label())).collect::<Vec<_>>().join("; ")
    })
}

// ---------------------------------------------------------------------------
// Process-wide state: the user's choices and the detection result.

struct State {
    decode: Choice,
    encode: Choice,
    detection: Option<Detection>,
    /// Bumped by every detection start; a stale background run doesn't
    /// overwrite a newer one.
    generation: u64,
    detecting: bool,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| {
    Mutex::new(State { decode: Choice::Auto, encode: Choice::Auto, detection: None, generation: 0, detecting: false })
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Set the user's decode and encode choices (from the settings).
pub fn configure(decode: Choice, encode: Choice) {
    let mut s = state();
    s.decode = decode;
    s.encode = encode;
}

/// The current (decode, encode) choices.
pub fn choices() -> (Choice, Choice) {
    let s = state();
    (s.decode, s.encode)
}

/// The latest detection result (`None` before [`start_detection`]: tests and
/// benches, which then behave as before the backend layer: VAAPI on Linux).
pub fn detection() -> Option<Detection> {
    state().detection.clone()
}

/// True while a detection is running (encoders are probed in the background).
pub fn detecting() -> bool {
    state().detecting
}

/// Install a detection result directly (tests).
pub fn set_detection(d: Option<Detection>) {
    state().detection = d;
}

/// Detect the backends. Decoders are probed now (in parallel, each with a
/// [`detect::DECODE_TIMEOUT`]; a few tens of milliseconds when hardware is
/// there, nothing to wait for when a driver is missing); encoders on a
/// background thread. With `cache` set, a cached result for this machine's
/// fingerprint is used instead (unless `force`), and new results are saved
/// there. Safe on machines without any GPU driver: every failure is just
/// "unavailable".
pub fn start_detection(prober: Arc<dyn Prober>, cache: Option<PathBuf>, force: bool) {
    let fingerprint = prober.fingerprint();
    if !force
        && let Some(path) = &cache
        && let Some(d) = detect::load_cache(path, &fingerprint)
    {
        log::info!("hardware backends (cached): {}", d.summary());
        let mut s = state();
        s.generation += 1;
        s.detection = Some(d);
        return;
    }
    let started = std::time::Instant::now();
    let decode = detect::detect_decode(&prober, detect::DECODE_TIMEOUT);
    log::info!("hardware decoders probed in {:.0} ms", started.elapsed().as_secs_f64() * 1000.0);
    let generation = {
        let mut s = state();
        s.generation += 1;
        s.detecting = true;
        s.detection = Some(Detection { fingerprint: fingerprint.clone(), decode, encode: vec![], encode_done: false });
        s.generation
    };
    // A panic ends detection with no encoders found (software is used)
    // instead of "detecting" forever (audit bug 3).
    let reset = move |_| {
        let mut s = state();
        if s.generation == generation {
            s.detecting = false;
            if let Some(d) = &mut s.detection {
                d.encode_done = true;
            }
        }
    };
    crate::guard::spawn_with(
        "hw-detect",
        "hardware encoder detection",
        move || {
            let encode = detect::detect_encode(&prober, detect::ENCODE_TIMEOUT);
            log::info!("hardware encoders probed in {:.0} ms", started.elapsed().as_secs_f64() * 1000.0);
            let mut s = state();
            if s.generation != generation {
                return;
            }
            s.detecting = false;
            if let Some(d) = &mut s.detection {
                d.encode = encode;
                d.encode_done = true;
                log::info!("hardware backends: {}", d.summary());
                if let Some(path) = &cache {
                    detect::save_cache(path, d);
                }
            }
        },
        reset,
    )
    .ok();
}

/// Default location of the detection cache inside the app's cache folder.
pub fn cache_file(cache_dir: &std::path::Path) -> PathBuf {
    cache_dir.join("hw-detect.ron")
}

/// Whether `b` can decode, by the detection (no detection: only the
/// platform's default hardware is assumed, as before the backend layer; it
/// still falls back to software if its device can't be opened).
fn decode_works(det: Option<&Detection>, b: Backend) -> Result<(), String> {
    match det {
        Some(d) => d.decode_result(b),
        None if b == Backend::Software || b.decode_accel() == HwAccel::platform_default() => Ok(()),
        None => Err("not detected".into()),
    }
}

/// The decode backend to use, resolved from the user's choice and the
/// detection.
pub fn decode_backend() -> Resolved {
    let (choice, det) = {
        let s = state();
        (s.decode, s.detection.clone())
    };
    resolve(choice, &Backend::decoders(), true, "decoding", |b| decode_works(det.as_ref(), b)).unwrap_or(Resolved {
        backend: Backend::Software,
        fallback: None,
        skipped: vec![],
    })
}

/// The backend the `ffmpeg` program decodes with in proxy and reverse
/// renders: [`decode_backend`]'s, except for backends that decode in
/// process only (D3D11VA), which the `ffmpeg` program leaves to the CPU.
pub fn cli_decode_backend() -> Backend {
    match decode_backend().backend {
        Backend::D3d11va => Backend::Software,
        b => b,
    }
}

/// The in-process decoder to open by default ([`decode_backend`]'s).
pub fn decode_accel() -> HwAccel {
    decode_backend().backend.decode_accel()
}

/// The encoders to try for `choice` out of `encoders` (Auto's order).
/// `experimental_on_request` (Windows): experimental backends (NVENC) are
/// left out unless `choice` names them, so neither Auto nor the fallback
/// from another backend ends up on an encoder nobody has tested. Linux
/// passes false and keeps every backend.
pub fn encoder_candidates(choice: Choice, encoders: &[Backend], experimental_on_request: bool) -> Vec<Backend> {
    encoders
        .iter()
        .copied()
        .filter(|b| !experimental_on_request || !b.experimental() || choice == Choice::Prefer(*b))
        .collect()
}

/// [`encoder_candidates`] on this platform.
fn platform_encoders(choice: Choice) -> Vec<Backend> {
    encoder_candidates(choice, &Backend::encoders(), cfg!(windows))
}

/// The hardware encoder assumed (and probed) when no detection has run:
/// VAAPI on Linux, AMF on Windows.
fn default_encoder() -> Backend {
    if cfg!(windows) { Backend::Amf } else { Backend::Vaapi }
}

/// The encoder backend for an export of `codec` at `width`×`height`.
/// Hardware candidates are probed at the real size (hardware encoders have
/// size limits) unless the detection already says they can't encode
/// `codec`; software is tried last when `software` is allowed. Without a
/// detection only the platform default (VAAPI, AMF) is tried.
pub fn choose_encoder(codec: VideoCodec, width: u32, height: u32, software: bool) -> Result<Resolved, String> {
    let (choice, det) = {
        let s = state();
        (s.encode, s.detection.clone())
    };
    let r = resolve(choice, &platform_encoders(choice), software, "encoding", |b| {
        encode_works(det.as_ref(), b, codec, || {
            // Sizes AMF is known to refuse, or to get wrong without an error.
            if b == Backend::Amf
                && let Some(why) = backend(b).size_note(codec, width, height)
            {
                return Err(why);
            }
            detect::probe_encode(b, codec, width, height, detect::ENCODE_TIMEOUT)
                .map_err(|why| rejection(b, codec, width, height, why))
        })
    })?;
    Ok(note_rejected_export(r, det.as_ref(), codec))
}

/// Why `b`'s probe failed, for people: AMF only answers "Init() failed with
/// error 5", so the size it was asked for is named. Other backends' messages
/// are unchanged.
fn rejection(b: Backend, codec: VideoCodec, width: u32, height: u32, why: String) -> String {
    if b != Backend::Amf {
        return why;
    }
    format!("{} at {width}x{height} was rejected: {why}", codec.label())
}

/// With AMF working here but refusing this very export (its size), Auto's
/// software export gets a notice too: the detection and the preferences say
/// AMF, so a silent switch would look like a fault. A machine without AMF
/// stays quiet, as Auto always has.
fn note_rejected_export(mut r: Resolved, det: Option<&Detection>, codec: VideoCodec) -> Resolved {
    if r.fallback.is_none()
        && det.and_then(|d| d.encode_result(Backend::Amf, codec)) == Some(Ok(()))
        && let Some((_, why)) = r.skipped.iter().find(|(b, _)| *b == Backend::Amf)
    {
        r.fallback = Some(format!("AMD AMF can't encode this export ({why}); using software"));
    }
    r
}

/// The detection's answer, else `probe` (hardware), else assumed (software).
fn encode_works(
    det: Option<&Detection>,
    b: Backend,
    codec: VideoCodec,
    probe: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let known = det.and_then(|d| d.encode_result(b, codec));
    match (b, known) {
        (_, Some(Err(why))) => Err(why),
        (Backend::Software, _) => Ok(()),
        (_, _) if det.is_none() && b != default_encoder() => Err("not detected".into()),
        _ => probe(),
    }
}

/// What [`choose_encoder`] is expected to pick, from the detection alone
/// (no probe at the export size): for the export dialog. `None` while
/// nothing would work (no hardware and no software allowed).
pub fn expected_encoder(codec: VideoCodec, software: bool) -> Option<Resolved> {
    let (choice, det) = {
        let s = state();
        (s.encode, s.detection.clone())
    };
    resolve(choice, &platform_encoders(choice), software, "encoding", |b| {
        // Not probed yet: assume yes; the export probes at its size anyway.
        encode_works(det.as_ref(), b, codec, || Ok(()))
    })
    .ok()
}

/// The hardware backend for all-intra H.264 background renders (proxies,
/// reversed clips), or `None` for software (x264). No probe at size: these
/// renders retry in software when the hardware encode fails, as they always
/// have. Without a detection: VAAPI on Linux, as before. AMF has no
/// all-intra mode here ([`HwBackend::intra_args`]), so on Windows these
/// renders stay on x264 unless NVENC is chosen.
pub fn intra_encoder() -> Option<Backend> {
    let (choice, det) = {
        let s = state();
        (s.encode, s.detection.clone())
    };
    let encoders: Vec<Backend> =
        platform_encoders(choice).into_iter().filter(|b| backend(*b).intra_args(0).is_some()).collect();
    resolve(choice, &encoders, true, "encoding", |b| {
        encode_works(det.as_ref(), b, VideoCodec::H264, || match &det {
            Some(d) => d.encode_result(b, VideoCodec::H264).unwrap_or(Ok(())),
            None => Ok(()),
        })
    })
    .ok()
    .map(|r| r.backend)
    .filter(|b| *b != Backend::Software)
}

// ---------------------------------------------------------------------------
// Fallback notices for the status bar.

static NOTICES: LazyLock<Mutex<Vec<String>>> = LazyLock::new(|| Mutex::new(vec![]));
static HAS_NOTICES: AtomicBool = AtomicBool::new(false);

/// Queue a fallback message for the status bar (also logged).
pub fn push_notice(msg: impl Into<String>) {
    let msg = msg.into();
    log::warn!("{msg}");
    let mut n = NOTICES.lock().unwrap_or_else(|e| e.into_inner());
    if !n.contains(&msg) {
        n.push(msg);
    }
    HAS_NOTICES.store(true, Ordering::Release);
}

/// Messages queued since the last call (cheap when there are none: one
/// atomic load, so it can run every frame).
pub fn take_notices() -> Vec<String> {
    if !HAS_NOTICES.swap(false, Ordering::AcqRel) {
        return vec![];
    }
    std::mem::take(&mut *NOTICES.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
mod tests;

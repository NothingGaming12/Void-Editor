//! What each backend means to the `ffmpeg` program: devices, decode flags,
//! upload filters, encoders and their rate-control options.
//!
//! The VAAPI and software arguments are exactly what the engine passed
//! before the backend layer (tests in `backend::tests` pin them), so AMD
//! exports, proxies and reversed renders are unchanged. The NVIDIA ones are
//! written from FFmpeg's documentation of `h264_nvenc` / `hevc_nvenc` /
//! `av1_nvenc` and `-hwaccel cuda`, and are **untested on NVIDIA hardware**:
//! frames always go through system memory (no CUDA filters, no interop).

use super::{Backend, VideoCodec};
use std::path::Path;

/// The rate-control side of an export's video encode (bitrates themselves
/// are added by the caller for every backend alike).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct EncodeParams {
    pub codec: VideoCodec,
    /// Constant bitrate instead of capped VBR.
    pub cbr: bool,
}

/// One backend, as seen by code that builds `ffmpeg` command lines.
pub trait HwBackend: Send + Sync {
    fn id(&self) -> Backend;
    /// FFmpeg encoder name for `codec`.
    fn encoder(&self, codec: VideoCodec) -> &'static str;
    /// Arguments before the inputs: hardware devices the encoder or the
    /// upload filter need (empty if none).
    fn device_args(&self) -> Vec<String>;
    /// Filter turning system-memory frames into what the encoder takes.
    fn upload_filter(&self) -> &'static str;
    /// Arguments of an export's video encode after the stream mapping:
    /// filter, encoder, profile and rate-control mode.
    fn export_args(&self, p: &EncodeParams) -> Vec<String>;
    /// Bitrate arguments of an export at `kbps`: VBR averages it with a
    /// 1.25× peak cap and a 2.5× buffer; CBR holds it (min = max).
    fn rate_args(&self, p: &EncodeParams, kbps: u32) -> Vec<String> {
        standard_rate_args(p, kbps)
    }
    /// Bitrate arguments of an export that must stay under a file size:
    /// constrained VBR (the peak is the average itself, the buffer 2×), so
    /// the encoder can't spend more than `kbps` over any stretch. CBR is
    /// already constrained and keeps [`Self::rate_args`].
    fn fit_rate_args(&self, p: &EncodeParams, kbps: u32) -> Vec<String> {
        if p.cbr { self.rate_args(p, kbps) } else { constrained_rate_args(kbps) }
    }
    /// The rate control an export under a size limit uses, from the one
    /// asked for. VAAPI switches to CBR: measured on the owner's footage at
    /// 2 Mbit/s, its VBR came out 4-7 % over the target (HEVC, AV1), its
    /// CBR 0.3-3 %; on noise VBR was 60-120 % over and CBR 8-22 %.
    fn fit_params(&self, p: &EncodeParams) -> EncodeParams {
        *p
    }
    /// All-intra H.264 at a constant QP (proxies, reversed renders). `None`
    /// for software, where each caller picks its own x264 settings.
    fn intra_args(&self, qp: u32) -> Option<Vec<String>>;
    /// Input options to decode with this backend through the `ffmpeg`
    /// program. `keep_on_gpu`: leave frames in GPU memory for GPU filters
    /// (VAAPI only; other backends always deliver system-memory frames).
    /// Needs [`cli_devices`] for the device.
    fn cli_decode_args(&self, keep_on_gpu: bool) -> Vec<String>;
    /// With frames kept on the GPU (`cli_decode_args(true)`): the filter
    /// scaling them there for this backend's own encoder (VAAPI's
    /// `scale_vaapi`). `None`: frames come to system memory.
    fn gpu_scale_filter(&self, _width: u32, _height: u32, _range: &str) -> Option<String> {
        None
    }
    /// Why this encoder can't do `codec` at `width`×`height`, if it can't
    /// (known hardware limits; the size probe has the last word).
    fn size_note(&self, _codec: VideoCodec, _width: u32, _height: u32) -> Option<String> {
        None
    }
}

/// The implementation of `b`.
pub fn backend(b: Backend) -> &'static dyn HwBackend {
    match b {
        Backend::Vaapi => &Vaapi,
        Backend::Nvidia => &Nvidia,
        Backend::Software => &Software,
        // Decodes in process only: no encoder, and the `ffmpeg` program
        // decodes on the CPU for it ([`super::cli_decode_backend`]).
        Backend::D3d11va => &Software,
    }
}

/// Device arguments for decoding with `decode` and encoding with `encode`
/// through one `ffmpeg` run (each device once).
pub fn cli_devices(decode: Backend, encode: Backend) -> Vec<String> {
    if decode == Backend::Vaapi && encode != Backend::Vaapi {
        return backend(Backend::Vaapi).device_args();
    }
    backend(encode).device_args()
}

/// First VAAPI render node.
pub fn render_node() -> String {
    (128..136)
        .map(|n| format!("/dev/dri/renderD{n}"))
        .find(|p| Path::new(p).exists())
        .unwrap_or_else(|| "/dev/dri/renderD128".into())
}

fn strings(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

struct Vaapi;

impl HwBackend for Vaapi {
    fn id(&self) -> Backend {
        Backend::Vaapi
    }

    fn encoder(&self, codec: VideoCodec) -> &'static str {
        match codec {
            VideoCodec::H264 => "h264_vaapi",
            VideoCodec::Hevc => "hevc_vaapi",
            VideoCodec::Av1 => "av1_vaapi",
        }
    }

    fn device_args(&self) -> Vec<String> {
        vec!["-init_hw_device".into(), format!("vaapi=va:{}", render_node()), "-filter_hw_device".into(), "va".into()]
    }

    fn upload_filter(&self) -> &'static str {
        "format=nv12,hwupload"
    }

    fn export_args(&self, p: &EncodeParams) -> Vec<String> {
        let mut a = strings(&["-vf", self.upload_filter(), "-c:v", self.encoder(p.codec)]);
        match p.codec {
            VideoCodec::H264 => a.extend(strings(&["-profile:v", "high"])),
            VideoCodec::Hevc => a.extend(strings(&["-profile:v", "main"])),
            VideoCodec::Av1 => {}
        }
        a.extend(strings(&["-rc_mode", if p.cbr { "CBR" } else { "VBR" }]));
        // HEVC keeps the default `hev1` tag: hevc_vaapi changes its PPS
        // between GOPs, and under `hvc1` the muxer drops those in-band
        // parameter sets, leaving an undecodable stream.
        a
    }

    fn fit_params(&self, p: &EncodeParams) -> EncodeParams {
        EncodeParams { cbr: true, ..*p }
    }

    fn intra_args(&self, qp: u32) -> Option<Vec<String>> {
        Some(strings(&["-c:v", "h264_vaapi", "-rc_mode", "CQP", "-qp", &qp.to_string(), "-g", "1", "-bf", "0"]))
    }

    fn cli_decode_args(&self, keep_on_gpu: bool) -> Vec<String> {
        let mut a = strings(&["-hwaccel", "vaapi", "-hwaccel_device", "va"]);
        if keep_on_gpu {
            a.extend(strings(&["-hwaccel_output_format", "vaapi"]));
        }
        a
    }

    fn gpu_scale_filter(&self, width: u32, height: u32, range: &str) -> Option<String> {
        Some(format!("scale_vaapi=w={width}:h={height}:format=nv12:out_range={range}"))
    }
}

/// NVIDIA: NVENC encoders fed with system-memory NV12 (NVENC uploads it
/// itself), NVDEC decode through `-hwaccel cuda` with frames copied back.
/// **Untested on real NVIDIA hardware.**
struct Nvidia;

impl HwBackend for Nvidia {
    fn id(&self) -> Backend {
        Backend::Nvidia
    }

    fn encoder(&self, codec: VideoCodec) -> &'static str {
        match codec {
            VideoCodec::H264 => "h264_nvenc",
            VideoCodec::Hevc => "hevc_nvenc",
            VideoCodec::Av1 => "av1_nvenc",
        }
    }

    fn device_args(&self) -> Vec<String> {
        // NVENC opens its own CUDA context for system-memory input.
        vec![]
    }

    fn upload_filter(&self) -> &'static str {
        "format=nv12"
    }

    fn export_args(&self, p: &EncodeParams) -> Vec<String> {
        // p5 ("slow") + high-quality tuning, quarter-resolution two-pass
        // and spatial AQ: quality per bit close to x264 medium on game
        // footage, well within real time on any NVENC generation.
        let mut a = strings(&["-c:v", self.encoder(p.codec), "-preset", "p5", "-tune", "hq"]);
        match p.codec {
            VideoCodec::H264 => a.extend(strings(&["-profile:v", "high"])),
            VideoCodec::Hevc => a.extend(strings(&["-profile:v", "main"])),
            VideoCodec::Av1 => {}
        }
        a.extend(strings(&["-rc", if p.cbr { "cbr" } else { "vbr" }, "-multipass", "qres", "-spatial-aq", "1"]));
        // HEVC keeps the default `hev1` tag (parameter sets in band), as
        // VAAPI does: the safe choice for an encoder we can't test here.
        a
    }

    fn intra_args(&self, qp: u32) -> Option<Vec<String>> {
        Some(strings(&[
            "-c:v",
            "h264_nvenc",
            "-preset",
            "p4",
            "-rc",
            "constqp",
            "-qp",
            &qp.to_string(),
            "-g",
            "1",
            "-bf",
            "0",
        ]))
    }

    fn cli_decode_args(&self, _keep_on_gpu: bool) -> Vec<String> {
        // No -hwaccel_output_format: frames come back to system memory, so
        // the CPU filters and any encoder take them as they are.
        strings(&["-hwaccel", "cuda"])
    }

    fn size_note(&self, codec: VideoCodec, width: u32, height: u32) -> Option<String> {
        let max = if codec == VideoCodec::H264 { 4096 } else { 8192 };
        (width > max || height > max).then(|| {
            format!("NVENC {} is limited to {max} px per side; choose a smaller size or another codec", codec.label())
        })
    }
}

/// The CPU: libx264 / libx265 / SVT-AV1 for exports.
struct Software;

impl HwBackend for Software {
    fn id(&self) -> Backend {
        Backend::Software
    }

    fn encoder(&self, codec: VideoCodec) -> &'static str {
        match codec {
            VideoCodec::H264 => "libx264",
            VideoCodec::Hevc => "libx265",
            VideoCodec::Av1 => "libsvtav1",
        }
    }

    fn device_args(&self) -> Vec<String> {
        vec![]
    }

    fn upload_filter(&self) -> &'static str {
        "format=yuv420p"
    }

    fn export_args(&self, p: &EncodeParams) -> Vec<String> {
        match p.codec {
            VideoCodec::H264 => {
                strings(&["-c:v", "libx264", "-preset", "medium", "-pix_fmt", "yuv420p", "-profile:v", "high"])
            }
            VideoCodec::Hevc => {
                strings(&["-c:v", "libx265", "-preset", "medium", "-pix_fmt", "yuv420p", "-tag:v", "hvc1"])
            }
            VideoCodec::Av1 => strings(&["-c:v", "libsvtav1", "-preset", "8", "-pix_fmt", "yuv420p"]),
        }
    }

    fn rate_args(&self, p: &EncodeParams, kbps: u32) -> Vec<String> {
        if p.codec != VideoCodec::Av1 {
            return standard_rate_args(p, kbps);
        }
        // SVT-AV1 refuses a peak rate in VBR (it means capped CRF there), and
        // its CBR needs the low-delay prediction structure.
        let mut a = vec!["-b:v".into(), format!("{kbps}k"), "-bufsize".into(), format!("{}k", kbps * 5 / 2)];
        if p.cbr {
            a.extend(strings(&["-svtav1-params", "rc=2:pred-struct=1"]));
        }
        a
    }

    fn fit_rate_args(&self, p: &EncodeParams, kbps: u32) -> Vec<String> {
        if p.codec == VideoCodec::Av1 || p.cbr {
            // SVT-AV1 takes no peak rate in VBR; its average with the 2.5×
            // buffer is what it has (the size check after the export covers it).
            return self.rate_args(p, kbps);
        }
        constrained_rate_args(kbps)
    }

    fn intra_args(&self, _qp: u32) -> Option<Vec<String>> {
        None
    }

    fn cli_decode_args(&self, _keep_on_gpu: bool) -> Vec<String> {
        vec![]
    }
}

/// Constrained VBR at `kbps`: average = peak = `kbps`, buffer 2× (see
/// [`HwBackend::fit_rate_args`]).
pub fn constrained_rate_args(kbps: u32) -> Vec<String> {
    let k = format!("{kbps}k");
    vec!["-b:v".into(), k.clone(), "-maxrate".into(), k, "-bufsize".into(), format!("{}k", kbps * 2)]
}

/// [`HwBackend::rate_args`]'s default: VBR averages `kbps` with a 1.25× peak
/// cap and a 2.5× buffer; CBR holds it (min = max).
pub fn standard_rate_args(p: &EncodeParams, kbps: u32) -> Vec<String> {
    let max = kbps + kbps / 4;
    let k = |v: u32| format!("{v}k");
    if p.cbr {
        vec![
            "-b:v".into(),
            k(kbps),
            "-minrate".into(),
            k(kbps),
            "-maxrate".into(),
            k(kbps),
            "-bufsize".into(),
            k(kbps * 2),
        ]
    } else {
        vec!["-b:v".into(), k(kbps), "-maxrate".into(), k(max), "-bufsize".into(), k(max * 2)]
    }
}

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
    /// All-intra H.264 at a constant QP (proxies, reversed renders). `None`
    /// for software, where each caller picks its own x264 settings.
    fn intra_args(&self, qp: u32) -> Option<Vec<String>>;
    /// Input options to decode with this backend through the `ffmpeg`
    /// program. `keep_on_gpu`: leave frames in GPU memory for GPU filters
    /// (VAAPI only; other backends always deliver system-memory frames).
    /// Needs [`cli_devices`] for the device.
    fn cli_decode_args(&self, keep_on_gpu: bool) -> Vec<String>;
    /// True if decoded frames can stay on the GPU for this backend's own
    /// scaler and encoder (VAAPI's `scale_vaapi`).
    fn gpu_scale(&self) -> bool {
        false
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

    fn gpu_scale(&self) -> bool {
        true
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

    fn intra_args(&self, _qp: u32) -> Option<Vec<String>> {
        None
    }

    fn cli_decode_args(&self, _keep_on_gpu: bool) -> Vec<String> {
        vec![]
    }
}

//! Hardware decode devices.
//!
//! Each in-process decode backend maps to an FFmpeg `AVHWDeviceType`. Which
//! one is used is decided by [`crate::backend`] (detection, the user's choice
//! and fallbacks); this module only knows how to open the device. Windows
//! decodes through D3D11VA (any GPU vendor); Linux through VAAPI. NVDEC
//! exists on both.

use anyhow::{Result, bail};
use ffmpeg_sys_next as sys;
use std::ptr;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum HwAccel {
    /// CPU decoding (frame-threaded).
    Software,
    /// VA-API (Linux, AMD/Intel).
    #[cfg(target_os = "linux")]
    Vaapi,
    /// NVIDIA NVDEC through FFmpeg's CUDA hwaccel. Experimental: frames are
    /// copied to system memory like VAAPI's. Not tested on real hardware.
    Nvdec,
    /// Direct3D 11 Video Acceleration (Windows, any GPU vendor). Frames are
    /// textures; they are downloaded to system memory (NV12, P010) like
    /// VAAPI's.
    #[cfg(windows)]
    D3d11va,
}

impl HwAccel {
    /// Preferred accelerator for this platform when nothing was detected
    /// (tests, benches): VAAPI on Linux, as before the backend layer;
    /// D3D11VA on Windows. Either falls back to software per file when the
    /// device or the codec isn't there.
    pub fn platform_default() -> Self {
        #[cfg(target_os = "linux")]
        return HwAccel::Vaapi;
        #[cfg(windows)]
        return HwAccel::D3d11va;
        #[allow(unreachable_code)]
        HwAccel::Software
    }

    pub(crate) fn device_type(self) -> Option<sys::AVHWDeviceType> {
        match self {
            HwAccel::Software => None,
            #[cfg(target_os = "linux")]
            HwAccel::Vaapi => Some(sys::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI),
            HwAccel::Nvdec => Some(sys::AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA),
            #[cfg(windows)]
            HwAccel::D3d11va => Some(sys::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA),
        }
    }

    pub(crate) fn pixel_format(self) -> Option<sys::AVPixelFormat> {
        match self {
            HwAccel::Software => None,
            #[cfg(target_os = "linux")]
            HwAccel::Vaapi => Some(sys::AVPixelFormat::AV_PIX_FMT_VAAPI),
            HwAccel::Nvdec => Some(sys::AVPixelFormat::AV_PIX_FMT_CUDA),
            #[cfg(windows)]
            HwAccel::D3d11va => Some(sys::AVPixelFormat::AV_PIX_FMT_D3D11),
        }
    }

    /// Whether this decoder follows the stricter rules that make its frames
    /// match software decoding exactly (D3D11VA only; VAAPI and NVDEC keep
    /// their behaviour):
    /// * a file it can't decode (codec, profile, bit depth, size) is
    ///   reopened in software with every thread, instead of being left to
    ///   FFmpeg's single-threaded software fallback inside the hardware
    ///   decoder;
    /// * a seek after the end of the stream opens a fresh decoder (FFmpeg's
    ///   HEVC hwaccel can return a stale frame after a flush that follows a
    ///   drain);
    /// * 10-bit frames (P010) are unpacked exactly to planar 10-bit before
    ///   the 8-bit conversion software frames go through.
    pub(crate) fn strict(self) -> bool {
        #[cfg(windows)]
        return self == HwAccel::D3d11va;
        #[allow(unreachable_code)]
        {
            let _ = self;
            false
        }
    }
}

/// Whether FFmpeg's `codec` can decode with `accel`'s device at all (it has a
/// hardware configuration for the device type). Images, ProRes and most
/// other codecs have none.
pub(crate) fn codec_supports(codec: *const sys::AVCodec, accel: HwAccel) -> bool {
    let Some(kind) = accel.device_type() else { return false };
    let mut i = 0;
    loop {
        // SAFETY: `codec` is a valid decoder from FFmpeg's registry; the
        // returned configs are static and the list ends with null.
        let config = unsafe { sys::avcodec_get_hw_config(codec, i) };
        if config.is_null() {
            return false;
        }
        let c = unsafe { &*config };
        if c.device_type == kind && c.methods & sys::AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as i32 != 0 {
            return true;
        }
        i += 1;
    }
}

/// Owned reference to an FFmpeg hardware device context.
pub(crate) struct HwDevice {
    pub(crate) ctx: *mut sys::AVBufferRef,
}

// The device context is reference counted and thread-safe in FFmpeg.
unsafe impl Send for HwDevice {}

impl HwDevice {
    pub(crate) fn create(accel: HwAccel) -> Result<Self> {
        let Some(kind) = accel.device_type() else {
            bail!("{accel:?} has no hardware device");
        };
        let mut ctx = ptr::null_mut();
        let ret = unsafe { sys::av_hwdevice_ctx_create(&mut ctx, kind, ptr::null(), ptr::null_mut(), 0) };
        if ret < 0 {
            bail!("failed to create {accel:?} device: {}", ffmpeg_next::Error::from(ret));
        }
        Ok(Self { ctx })
    }
}

impl Drop for HwDevice {
    fn drop(&mut self) {
        unsafe { sys::av_buffer_unref(&mut self.ctx) };
    }
}

/// True if `fmt` is a hardware surface format (VAAPI, CUDA, …): the frame
/// lives on the GPU and needs a download for CPU access.
pub(crate) fn is_hw_format(fmt: ffmpeg_next::format::Pixel) -> bool {
    let Some(desc) = fmt.descriptor() else { return false };
    // SAFETY: the descriptor pointer comes from av_pix_fmt_desc_get and is static.
    let flags = unsafe { (*desc.as_ptr()).flags };
    flags & sys::AV_PIX_FMT_FLAG_HWACCEL as u64 != 0
}

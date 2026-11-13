//! Hardware decode devices.
//!
//! Each in-process decode backend maps to an FFmpeg `AVHWDeviceType`. Which
//! one is used is decided by [`crate::backend`] (detection, the user's choice
//! and fallbacks); this module only knows how to open the device. Adding
//! Windows later means adding a `D3d11va` variant here and a backend in
//! [`crate::backend`]; the engine doesn't change.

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
}

impl HwAccel {
    /// Preferred accelerator for this platform when nothing was detected
    /// (tests, benches): VAAPI on Linux, as before the backend layer.
    pub fn platform_default() -> Self {
        #[cfg(target_os = "linux")]
        return HwAccel::Vaapi;
        #[allow(unreachable_code)]
        HwAccel::Software
    }

    pub(crate) fn device_type(self) -> Option<sys::AVHWDeviceType> {
        match self {
            HwAccel::Software => None,
            #[cfg(target_os = "linux")]
            HwAccel::Vaapi => Some(sys::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI),
            HwAccel::Nvdec => Some(sys::AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA),
        }
    }

    pub(crate) fn pixel_format(self) -> Option<sys::AVPixelFormat> {
        match self {
            HwAccel::Software => None,
            #[cfg(target_os = "linux")]
            HwAccel::Vaapi => Some(sys::AVPixelFormat::AV_PIX_FMT_VAAPI),
            HwAccel::Nvdec => Some(sys::AVPixelFormat::AV_PIX_FMT_CUDA),
        }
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

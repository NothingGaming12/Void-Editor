//! Hardware decode device selection.
//!
//! Each platform backend maps to an FFmpeg `AVHWDeviceType`. Adding Windows later
//! means adding a `D3d11va` variant here; callers don't change.

use anyhow::{Result, bail};
use ffmpeg_sys_next as sys;
use std::ptr;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum HwAccel {
    /// CPU decoding (frame-threaded).
    Software,
    /// VA-API (Linux, AMD/Intel).
    #[cfg(target_os = "linux")]
    Vaapi,
}

impl HwAccel {
    /// Preferred accelerator for this platform.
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
        }
    }

    pub(crate) fn pixel_format(self) -> Option<sys::AVPixelFormat> {
        match self {
            HwAccel::Software => None,
            #[cfg(target_os = "linux")]
            HwAccel::Vaapi => Some(sys::AVPixelFormat::AV_PIX_FMT_VAAPI),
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

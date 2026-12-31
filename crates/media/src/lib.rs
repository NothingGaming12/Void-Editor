//! Void Editor media layer: probing, decoding and (later) encoding via FFmpeg.
//!
//! Platform-specific hardware acceleration lives behind [`backend`] (which
//! backend decodes and encodes, detection, fallbacks) and [`HwAccel`] (the
//! in-process decode device), so the rest of the editor never touches VAAPI,
//! NVDEC/NVENC or (later) D3D11VA directly.

pub mod audio;
pub mod backend;
pub mod decode;
pub mod frame;
pub mod guard;
pub mod hwaccel;
pub mod localtime;
pub mod orientation;
pub mod paths;
pub mod probe;
pub mod process;
pub mod tools;

pub use audio::{AudioChunk, AudioDecoder};
pub use decode::{DecodedFrame, VideoDecoder};
pub use frame::VideoFrame;
pub use hwaccel::HwAccel;
pub use orientation::{Orientation, orientation_of};
pub use probe::{
    AudioStreamInfo, ColorTags, MediaInfo, StreamInfo, VideoStreamInfo, VideoTiming, count_video_frames,
    measure_timing, probe,
};

use std::sync::Once;

/// Initialise FFmpeg once per process. Safe to call repeatedly.
pub fn init() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        ffmpeg_next::init().expect("FFmpeg failed to initialise");
        ffmpeg_next::log::set_level(ffmpeg_next::log::Level::Error);
    });
}

/// The FFmpeg libraries this build runs against (`av_version_info`, e.g. "n8.0").
pub fn ffmpeg_version() -> String {
    // SAFETY: returns a pointer to a static, NUL-terminated string.
    unsafe {
        let p = ffmpeg_sys_next::av_version_info();
        if p.is_null() { String::new() } else { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() }
    }
}

/// Whether the platform's default hardware decoder (VAAPI on Linux) decodes:
/// a real probe ([`backend::detect::probe_decode`]). Call it off the UI thread.
pub fn hw_decode_available() -> bool {
    let accel = HwAccel::platform_default();
    accel != HwAccel::Software && backend::detect::probe_decode(accel).is_ok()
}

pub(crate) fn rational(r: ffmpeg_next::Rational) -> void_core::Rational {
    void_core::Rational::new(r.numerator() as i64, r.denominator() as i64)
}

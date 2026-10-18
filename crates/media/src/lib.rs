//! Void Editor media layer: probing, decoding and (later) encoding via FFmpeg.
//!
//! Platform-specific hardware acceleration lives behind [`HwAccel`] so the rest
//! of the editor never touches VAAPI / D3D11VA directly.

pub mod audio;
pub mod decode;
pub mod frame;
pub mod hwaccel;
pub mod probe;

pub use audio::{AudioChunk, AudioDecoder};
pub use decode::{DecodedFrame, VideoDecoder};
pub use frame::{FrameLayout, Matrix, VideoFrame};
pub use hwaccel::HwAccel;
pub use probe::{probe, AudioStreamInfo, MediaInfo, StreamInfo, VideoStreamInfo};

use std::sync::Once;

/// Initialise FFmpeg once per process. Safe to call repeatedly.
pub fn init() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        ffmpeg_next::init().expect("FFmpeg failed to initialise");
        ffmpeg_next::log::set_level(ffmpeg_next::log::Level::Error);
    });
}

pub(crate) fn rational(r: ffmpeg_next::Rational) -> void_core::Rational {
    void_core::Rational::new(r.numerator() as i64, r.denominator() as i64)
}

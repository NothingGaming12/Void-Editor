//! Owned decoded video frames in CPU memory, independent of FFmpeg types.

use ffmpeg_next::{format::Pixel, frame, util::color};
use void_core::Time;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FrameLayout {
    /// Y plane + interleaved UV (VAAPI download).
    Nv12,
    /// Planar Y, U, V (software decode).
    Yuv420p,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

/// A decoded 8-bit 4:2:0 frame.
#[derive(Clone)]
pub struct VideoFrame {
    pub time: Time,
    pub width: u32,
    pub height: u32,
    pub layout: FrameLayout,
    /// `(data, stride)` per plane; 2 planes for NV12, 3 for YUV420P.
    pub planes: Vec<(Vec<u8>, usize)>,
    pub matrix: Matrix,
    pub full_range: bool,
}

impl VideoFrame {
    /// Copy an NV12 / YUV420P FFmpeg frame. Returns `None` for other formats.
    pub(crate) fn from_ffmpeg(f: &frame::Video, time: Time) -> Option<Self> {
        let (layout, full_range_fmt, n) = match f.format() {
            Pixel::NV12 => (FrameLayout::Nv12, false, 2),
            Pixel::YUV420P => (FrameLayout::Yuv420p, false, 3),
            Pixel::YUVJ420P => (FrameLayout::Yuv420p, true, 3),
            _ => return None,
        };
        let h = f.height() as usize;
        let planes = (0..n)
            .map(|i| {
                let rows = if i == 0 { h } else { h.div_ceil(2) };
                let stride = f.stride(i);
                (f.data(i)[..stride * rows].to_vec(), stride)
            })
            .collect();
        let matrix = match f.color_space() {
            color::Space::BT709 => Matrix::Bt709,
            color::Space::BT470BG | color::Space::SMPTE170M => Matrix::Bt601,
            color::Space::BT2020NCL | color::Space::BT2020CL => Matrix::Bt2020,
            _ if f.height() >= 720 => Matrix::Bt709,
            _ => Matrix::Bt601,
        };
        Some(Self {
            time,
            width: f.width(),
            height: f.height(),
            layout,
            planes,
            matrix,
            full_range: full_range_fmt || f.color_range() == color::Range::JPEG,
        })
    }

    /// Size in bytes of the pixel data.
    pub fn byte_size(&self) -> usize {
        self.planes.iter().map(|(d, _)| d.len()).sum()
    }
}

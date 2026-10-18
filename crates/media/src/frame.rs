//! Owned decoded video frames in CPU memory, independent of FFmpeg types.

use ffmpeg_next::{format::Pixel, frame, util::{chroma, color}};
use void_core::{ChromaLocation, ColorMatrix, ColorSpace, PixelLayout, Time};

/// Stream-level colour tags (from codec parameters), the fallback for frames
/// that carry no tags of their own.
#[derive(Copy, Clone, Debug)]
pub(crate) struct StreamColor {
    space: color::Space,
    range: color::Range,
    chroma: chroma::Location,
}

impl StreamColor {
    pub(crate) fn from_parameters(p: &ffmpeg_next::ffi::AVCodecParameters) -> Self {
        Self { space: p.color_space.into(), range: p.color_range.into(), chroma: p.chroma_location.into() }
    }
}

/// A decoded 8-bit 4:2:0 frame.
#[derive(Clone)]
pub struct VideoFrame {
    pub time: Time,
    pub width: u32,
    pub height: u32,
    pub layout: PixelLayout,
    /// `(data, stride)` per plane; 2 planes for NV12, 3 for YUV420P.
    pub planes: Vec<(Vec<u8>, usize)>,
    pub color: ColorSpace,
}

impl VideoFrame {
    /// Copy an NV12 / YUV420P FFmpeg frame. Returns `None` for other formats.
    /// Tag resolution order: frame tags → stream tags → defaults (BT.709 for HD,
    /// BT.601 for SD; limited range; left chroma for MPEG codecs).
    pub(crate) fn from_ffmpeg(f: &frame::Video, time: Time, stream: StreamColor) -> Option<Self> {
        let (layout, full_range_fmt, n) = match f.format() {
            Pixel::NV12 => (PixelLayout::Nv12, false, 2),
            Pixel::YUV420P => (PixelLayout::Yuv420p, false, 3),
            Pixel::YUVJ420P => (PixelLayout::Yuv420p, true, 3),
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
        let space = match f.color_space() {
            color::Space::Unspecified => stream.space,
            s => s,
        };
        let range = match f.color_range() {
            color::Range::Unspecified => stream.range,
            r => r,
        };
        let chroma_loc = match f.chroma_location() {
            chroma::Location::Unspecified => stream.chroma,
            c => c,
        };
        let matrix = match space {
            color::Space::BT709 => ColorMatrix::Bt709,
            color::Space::BT470BG | color::Space::SMPTE170M => ColorMatrix::Bt601,
            color::Space::BT2020NCL | color::Space::BT2020CL => ColorMatrix::Bt2020,
            _ if f.height() >= 720 => ColorMatrix::Bt709,
            _ => ColorMatrix::Bt601,
        };
        let chroma = match chroma_loc {
            chroma::Location::Center => ChromaLocation::Center,
            chroma::Location::TopLeft => ChromaLocation::TopLeft,
            // Unspecified: MPEG-2/H.264/HEVC default is left (JPEG formats use centre).
            chroma::Location::Unspecified if full_range_fmt => ChromaLocation::Center,
            _ => ChromaLocation::Left,
        };
        Some(Self {
            time,
            width: f.width(),
            height: f.height(),
            layout,
            planes,
            color: ColorSpace {
                matrix,
                full_range: full_range_fmt || range == color::Range::JPEG,
                chroma,
            },
        })
    }

    /// Borrowed `(data, stride)` for up to three planes (unused ones are empty).
    pub fn plane_refs(&self) -> [(&[u8], usize); 3] {
        std::array::from_fn(|i| self.planes.get(i).map(|(d, s)| (d.as_slice(), *s)).unwrap_or((&[][..], 0)))
    }

    /// Size in bytes of the pixel data.
    pub fn byte_size(&self) -> usize {
        self.planes.iter().map(|(d, _)| d.len()).sum()
    }
}

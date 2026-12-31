//! Owned decoded video frames in CPU memory, independent of FFmpeg types.

use crate::orientation::Orientation;
use ffmpeg_next::{
    format::Pixel,
    frame,
    util::{chroma, color},
};
use std::sync::Mutex;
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
    /// Matrix from stream tags, defaulting by resolution.
    pub(crate) fn matrix_for(&self, height: u32) -> ColorMatrix {
        match self.space {
            color::Space::BT709 => ColorMatrix::Bt709,
            color::Space::BT470BG | color::Space::SMPTE170M => ColorMatrix::Bt601,
            color::Space::BT2020NCL | color::Space::BT2020CL => ColorMatrix::Bt2020,
            _ if height >= 720 => ColorMatrix::Bt709,
            _ => ColorMatrix::Bt601,
        }
    }

    pub(crate) fn from_parameters(p: &ffmpeg_next::ffi::AVCodecParameters) -> Self {
        Self { space: p.color_space.into(), range: p.color_range.into(), chroma: p.chroma_location.into() }
    }
}

/// Recycled plane buffers. A 1080p plane is ~2 MB, above the allocator's mmap
/// threshold, so allocating per frame means mmap/munmap and page faults on
/// every frame (hundreds of MB/s at 120 fps). Frames return their buffers here
/// on drop.
static POOL: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());
const POOL_MAX: usize = 96;

/// A recycled buffer with room for `len` bytes, still holding an old plane; an empty one if there is none.
fn recycled(len: usize) -> Vec<u8> {
    let take = |mut p: std::sync::MutexGuard<Vec<Vec<u8>>>| {
        // The smallest that will do: a chroma plane leaves the large ones to the luma planes.
        let fits = p.iter().enumerate().filter(|(_, b)| b.capacity() >= len);
        let i = fits.min_by_key(|(_, b)| b.capacity())?.0;
        Some(p.swap_remove(i))
    };
    POOL.lock().ok().and_then(take).unwrap_or_default()
}

fn pooled_copy(src: &[u8]) -> Vec<u8> {
    let mut buf = recycled(src.len());
    buf.clear();
    buf.extend_from_slice(src);
    buf
}

/// A buffer of `len` bytes to be overwritten completely (what is in it is
/// arbitrary), and whether its memory is new.
pub(crate) fn pooled(len: usize) -> (Vec<u8>, bool) {
    let mut buf = recycled(len);
    let new = buf.capacity() == 0;
    if new {
        return (vec![0; len], true);
    }
    // Only what the last picture didn't reach is filled in.
    buf.resize(len, 0);
    (buf, false)
}

/// A decoded 8-bit 4:2:0 frame.
pub struct VideoFrame {
    pub time: Time,
    pub width: u32,
    pub height: u32,
    pub layout: PixelLayout,
    /// `(data, stride)` per plane; 2 planes for NV12, 3 for YUV420P.
    pub planes: Vec<(Vec<u8>, usize)>,
    pub color: ColorSpace,
    /// Decoded from a proxy (reduced quality) rather than the original.
    pub proxy: bool,
    /// Unique per decoded picture: lets the renderer skip re-uploading a
    /// frame that's already on the GPU (a still overlay, a paused layer).
    pub id: u64,
}

static NEXT_FRAME_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl VideoFrame {
    /// Copy an NV12 / YUV420P FFmpeg frame, turned by `turn` on the way (a 4K60
    /// video has no time for a copy of its own). Returns `None` for other formats.
    /// Tag resolution order: frame tags → stream tags → defaults (BT.709 for HD,
    /// BT.601 for SD; limited range; left chroma for MPEG codecs).
    pub(crate) fn from_ffmpeg(f: &frame::Video, time: Time, stream: StreamColor, turn: Orientation) -> Option<Self> {
        let (layout, full_range_fmt, n) = match f.format() {
            Pixel::NV12 => (PixelLayout::Nv12, false, 2),
            Pixel::YUV420P => (PixelLayout::Yuv420p, false, 3),
            Pixel::YUVJ420P => (PixelLayout::Yuv420p, true, 3),
            Pixel::RGBA => (PixelLayout::Rgba, true, 1),
            _ => return None,
        };
        let (w, h) = (f.width() as usize, f.height() as usize);
        let (width, height) = turn.size(f.width(), f.height());
        let mut planes: Vec<(Vec<u8>, usize)> = (0..n)
            .map(|i| {
                let rows = if i == 0 { h } else { h.div_ceil(2) };
                // (RGBA has a single plane of `h` rows.)
                let stride = f.stride(i);
                let data = &f.data(i)[..stride * rows];
                if turn.is_upright() {
                    return (pooled_copy(data), stride);
                }
                match (layout, i) {
                    (PixelLayout::Rgba, _) => turn.turn::<4>(data, stride, w, h),
                    (_, 0) => turn.turn::<1>(data, stride, w, h),
                    (PixelLayout::Nv12, _) => turn.turn::<2>(data, stride, w.div_ceil(2), rows),
                    (PixelLayout::Yuv420p, _) => turn.turn::<1>(data, stride, w.div_ceil(2), rows),
                }
            })
            .collect();
        if layout == PixelLayout::Rgba {
            let (data, stride) = &mut planes[0];
            premultiply(data, width as usize, height as usize, *stride);
        }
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
            width,
            height,
            layout,
            planes,
            color: ColorSpace { matrix, full_range: full_range_fmt || range == color::Range::JPEG, chroma },
            proxy: false,
            id: NEXT_FRAME_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        })
    }

    /// A frame of already-premultiplied RGBA8 pixels made by us (text), not
    /// decoded: tightly packed, `width * height * 4` bytes.
    pub fn from_premultiplied_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        debug_assert_eq!(rgba.len(), width as usize * height as usize * 4);
        Self {
            time: Time::ZERO,
            width,
            height,
            layout: PixelLayout::Rgba,
            planes: vec![(rgba, width as usize * 4)],
            color: ColorSpace { matrix: ColorMatrix::Bt709, full_range: true, chroma: ChromaLocation::Center },
            proxy: false,
            id: NEXT_FRAME_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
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

impl Drop for VideoFrame {
    fn drop(&mut self) {
        recycle(self.planes.drain(..).map(|(buf, _)| buf));
    }
}

/// Keep buffers for the next pictures.
pub(crate) fn recycle(bufs: impl Iterator<Item = Vec<u8>>) {
    if let Ok(mut pool) = POOL.lock() {
        for buf in bufs {
            if pool.len() < POOL_MAX {
                pool.push(buf);
            }
        }
    }
}

/// Straight → premultiplied alpha, in place (rows of `width` RGBA pixels).
fn premultiply(data: &mut [u8], width: usize, height: usize, stride: usize) {
    for row in data.chunks_mut(stride).take(height) {
        for px in row[..width * 4].as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            if a != 255 {
                for c in &mut px[..3] {
                    *c = ((*c as u32 * a + 127) / 255) as u8;
                }
            }
        }
    }
}

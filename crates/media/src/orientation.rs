//! Which way up a picture is shown.
//!
//! Phones record with the sensor's own orientation and note how to turn the
//! picture: MP4 and MOV in the track's display matrix, JPEG in its EXIF
//! orientation. Decoders hand out the picture as it was recorded, while the
//! `ffmpeg` command turns it by itself, so without this a portrait video came
//! in sideways and its proxy came out upright and squashed. Every frame that
//! leaves [`crate::VideoDecoder`] is upright, and [`crate::probe`] reports
//! the upright size.

use crate::frame::VideoFrame;
use ffmpeg_sys_next as sys;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use void_core::PixelLayout;

/// Quarter turns and mirrorings, as `ffmpeg` applies them.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Orientation {
    /// Rows and columns change places (a quarter turn either way).
    pub swap: bool,
    /// The result is mirrored left to right.
    pub flip_x: bool,
    /// The result is mirrored top to bottom.
    pub flip_y: bool,
}

impl Orientation {
    /// From an FFmpeg display matrix: `(p, q)` is shown at
    /// `(a p + c q, b p + d q)`. An angle in between stays as recorded
    /// (`ffmpeg` would turn the picture inside its frame; no camera writes that).
    pub fn from_matrix(m: &[i32; 9]) -> Self {
        let (a, b, c, d) = (m[0] as i64, m[1] as i64, m[3] as i64, m[4] as i64);
        let (straight, turned) = (a.abs().min(d.abs()), b.abs().min(c.abs()));
        let (off_straight, off_turned) = (b.abs().max(c.abs()), a.abs().max(d.abs()));
        if straight > 0 && off_straight * 50 < straight {
            Self { swap: false, flip_x: a < 0, flip_y: d < 0 }
        } else if turned > 0 && off_turned * 50 < turned {
            Self { swap: true, flip_x: c < 0, flip_y: b < 0 }
        } else {
            Self::default()
        }
    }

    /// Shown as recorded.
    pub fn is_upright(self) -> bool {
        self == Self::default()
    }

    /// The size a `w`×`h` picture is shown at.
    pub fn size(self, w: u32, h: u32) -> (u32, u32) {
        if self.swap { (h, w) } else { (w, h) }
    }

    /// The display matrix of a stream, if it has one.
    pub(crate) fn of_parameters(p: &sys::AVCodecParameters) -> Self {
        // SAFETY: the array belongs to the parameters, which outlive the call.
        unsafe {
            let sd = sys::av_packet_side_data_get(
                p.coded_side_data,
                p.nb_coded_side_data,
                sys::AVPacketSideDataType::AV_PKT_DATA_DISPLAYMATRIX,
            );
            if sd.is_null() { Self::default() } else { Self::read((*sd).data, (*sd).size as usize) }
        }
    }

    /// The display matrix of a decoded frame (JPEG's EXIF orientation), if it has one.
    pub(crate) fn of_frame(f: &ffmpeg_next::frame::Video) -> Self {
        // SAFETY: the side data belongs to the frame.
        unsafe {
            let sd = sys::av_frame_get_side_data(f.as_ptr(), sys::AVFrameSideDataType::AV_FRAME_DATA_DISPLAYMATRIX);
            if sd.is_null() { Self::default() } else { Self::read((*sd).data, (*sd).size as usize) }
        }
    }

    /// # Safety
    /// `data` points at `size` readable bytes.
    unsafe fn read(data: *const u8, size: usize) -> Self {
        if data.is_null() || size < 36 {
            return Self::default();
        }
        // SAFETY: checked above; the bytes may be unaligned.
        Self::from_matrix(&unsafe { data.cast::<[i32; 9]>().read_unaligned() })
    }

    /// `f` the way it is shown.
    pub(crate) fn apply(self, mut f: VideoFrame) -> VideoFrame {
        if self.is_upright() {
            return f;
        }
        let (w, h) = (f.width as usize, f.height as usize);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let planes: &[(usize, usize, usize)] = match f.layout {
            PixelLayout::Nv12 => &[(w, h, 1), (cw, ch, 2)],
            PixelLayout::Yuv420p => &[(w, h, 1), (cw, ch, 1), (cw, ch, 1)],
            PixelLayout::Rgba => &[(w, h, 4)],
        };
        for ((data, stride), &(w, h, size)) in f.planes.iter_mut().zip(planes) {
            (*data, *stride) = match size {
                1 => self.turn::<1>(data, *stride, w, h),
                2 => self.turn::<2>(data, *stride, w, h),
                _ => self.turn::<4>(data, *stride, w, h),
            };
        }
        (f.width, f.height) = self.size(f.width, f.height);
        f
    }

    /// An RGBA picture the way it is shown: `(data, stride)`.
    pub(crate) fn turned_rgba(self, rgba: &[u8], stride: usize, w: u32, h: u32) -> (std::borrow::Cow<'_, [u8]>, usize) {
        if self.is_upright() {
            return (rgba.into(), stride);
        }
        let (data, stride) = self.turn::<4>(rgba, stride, w as usize, h as usize);
        (data.into(), stride)
    }

    /// One plane of `w`×`h` pixels of `N` bytes, turned: `(data, stride)`.
    fn turn<const N: usize>(self, src: &[u8], stride: usize, w: usize, h: usize) -> (Vec<u8>, usize) {
        /// Pixels are copied in squares of this size, which stay in the cache.
        const BLOCK: usize = 32;
        let (ow, oh) = if self.swap { (h, w) } else { (w, h) };
        let out_stride = ow * N;
        let mut out = vec![0u8; out_stride * oh];
        for y0 in (0..oh).step_by(BLOCK) {
            for x0 in (0..ow).step_by(BLOCK) {
                for y in y0..(y0 + BLOCK).min(oh) {
                    let row = &mut out[y * out_stride..][..out_stride];
                    let v = if self.flip_y { oh - 1 - y } else { y };
                    for x in x0..(x0 + BLOCK).min(ow) {
                        let u = if self.flip_x { ow - 1 - x } else { x };
                        let (p, q) = if self.swap { (v, u) } else { (u, v) };
                        let at = q * stride + p * N;
                        row[x * N..][..N].copy_from_slice(&src[at..at + N]);
                    }
                }
            }
        }
        (out, out_stride)
    }
}

/// The orientation the video of the file at `path` asks for; upright when it
/// can't be read. Remembered per path, and only containers that store one
/// are opened at all.
pub fn orientation_of(path: &Path) -> Orientation {
    static KNOWN: Mutex<Vec<(PathBuf, Orientation)>> = Mutex::new(vec![]);
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if !["mp4", "mov", "m4v", "3gp", "3g2", "qt", "mkv", "webm", "heic", "avif"].contains(&ext.as_str()) {
        return Orientation::default();
    }
    let lock = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, o)) = lock().iter().find(|(p, _)| p == path) {
        return *o;
    }
    crate::init();
    let Ok(input) = ffmpeg_next::format::input(path) else { return Orientation::default() };
    let o = input.streams().best(ffmpeg_next::media::Type::Video).map_or_else(Orientation::default, |s| {
        // SAFETY: the parameters live as long as the open file.
        Orientation::of_parameters(unsafe { &*s.parameters().as_ptr() })
    });
    lock().push((path.to_path_buf(), o));
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: i32 = 1 << 16;

    /// A 3×2 picture `abc / def`, turned.
    fn shown(m: [i32; 4]) -> (usize, String) {
        let o = Orientation::from_matrix(&[m[0], m[1], 0, m[2], m[3], 0, 0, 0, 1 << 30]);
        // Two bytes of padding at the end of each row.
        let (data, stride) = o.turn::<1>(b"abc..def..", 5, 3, 2);
        (stride, String::from_utf8(data).unwrap())
    }

    #[test]
    fn every_camera_orientation_ends_up_upright() {
        assert_eq!(shown([ONE, 0, 0, ONE]), (3, "abcdef".into()));
        // A quarter turn clockwise: the left column becomes the top row.
        assert_eq!(shown([0, ONE, -ONE, 0]), (2, "daebfc".into()));
        assert_eq!(shown([-ONE, 0, 0, -ONE]), (3, "fedcba".into()));
        assert_eq!(shown([0, -ONE, ONE, 0]), (2, "cfbead".into()));
        // Mirrored (front cameras, scanners).
        assert_eq!(shown([-ONE, 0, 0, ONE]), (3, "cbafed".into()));
        assert_eq!(shown([0, ONE, ONE, 0]), (2, "adbecf".into()));
        // An angle in between, and a matrix of zeros, leave the picture alone.
        assert_eq!(shown([46341, 46341, -46341, 46341]), (3, "abcdef".into()));
        assert_eq!(shown([0, 0, 0, 0]), (3, "abcdef".into()));
    }
}

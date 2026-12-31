//! Which way up a picture is shown.
//!
//! Phones record with the sensor's own orientation and note how to turn the
//! picture: MP4 and MOV in the track's display matrix, JPEG in its EXIF
//! orientation. Decoders hand out the picture as it was recorded, while the
//! `ffmpeg` command turns it by itself, so without this a portrait video came
//! in sideways and its proxy came out upright and squashed. Every frame that
//! leaves [`crate::VideoDecoder`] is upright, and [`crate::probe`] reports
//! the upright size.

use ffmpeg_sys_next as sys;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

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

    /// An RGBA picture the way it is shown: `(data, stride)`.
    pub(crate) fn turned_rgba(self, rgba: &[u8], stride: usize, w: u32, h: u32) -> (std::borrow::Cow<'_, [u8]>, usize) {
        if self.is_upright() {
            return (rgba.into(), stride);
        }
        let (data, stride) = self.turn::<4>(rgba, stride, w as usize, h as usize);
        (data.into(), stride)
    }

    /// One plane of `w`×`h` pixels of `N` bytes, turned: `(data, stride)`.
    ///
    /// A 4K60 video leaves 17 ms for a picture, most of it for decoding, so
    /// the plane is turned in bands on a few threads, in squares of [`TILE`]
    /// pixels that go through the processor's vector registers.
    pub(crate) fn turn<const N: usize>(self, src: &[u8], stride: usize, w: usize, h: usize) -> (Vec<u8>, usize) {
        /// Bytes that are worth a thread of their own.
        const SHARE: usize = 1 << 20;
        let (ow, oh) = if self.swap { (h, w) } else { (w, h) };
        let out_stride = ow * N;
        let (mut out, new) = crate::frame::pooled(out_stride * oh);
        if out.is_empty() {
            return (out, out_stride);
        }
        assert!(stride >= w * N && src.len() >= stride * (h - 1) + w * N, "a plane smaller than its picture");
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let threads = (out.len() / SHARE).clamp(1, (cores / 2).clamp(1, 6));
        let rows = oh.div_ceil(threads).next_multiple_of(TILE);
        let plane = Plane::<N> { src, stride, w, h, turn: self };
        let fill = move |i: usize, band: &mut [u8]| {
            if new {
                // The system hands out new memory page by page at the first
                // write, which takes several times longer in the turn's order.
                band.fill(0);
            }
            plane.band(i * rows, band);
        };
        let mut bands = out.chunks_mut(rows * out_stride).enumerate();
        let first = bands.next();
        std::thread::scope(|scope| {
            for (i, band) in bands {
                scope.spawn(move || fill(i, band));
            }
            if let Some((_, band)) = first {
                fill(0, band);
            }
        });
        (out, out_stride)
    }
}

/// Pixels along the side of the squares a quarter turn is done in.
const TILE: usize = 16;

/// A plane being turned: `w`×`h` pixels of `N` bytes, as recorded.
#[derive(Clone, Copy)]
struct Plane<'a, const N: usize> {
    src: &'a [u8],
    stride: usize,
    w: usize,
    h: usize,
    turn: Orientation,
}

impl<const N: usize> Plane<'_, N> {
    /// Fill `out`, the rows from `y0` on of the turned plane.
    fn band(self, y0: usize, out: &mut [u8]) {
        let Orientation { swap, flip_x, flip_y } = self.turn;
        let (ow, oh) = if swap { (self.h, self.w) } else { (self.w, self.h) };
        let row_len = ow * N;
        let rows = out.len() / row_len;
        if !swap {
            for (i, row) in out.chunks_exact_mut(row_len).enumerate() {
                let y = y0 + i;
                let from = &self.src[(if flip_y { oh - 1 - y } else { y }) * self.stride..][..row_len];
                if flip_x {
                    for (to, from) in row.as_chunks_mut::<N>().0.iter_mut().zip(from.as_chunks::<N>().0.iter().rev()) {
                        *to = *from;
                    }
                } else {
                    row.copy_from_slice(from);
                }
            }
            return;
        }
        // Output (x, y) is recorded pixel (p, q): p from y, q from x.
        let p_of = |y: usize| if flip_y { oh - 1 - y } else { y };
        let q_of = |x: usize| if flip_x { ow - 1 - x } else { x };
        for top in (0..rows).step_by(TILE) {
            for left in (0..ow).step_by(TILE) {
                if top + TILE <= rows && left + TILE <= ow {
                    // The square's recorded pixels: columns `p..p + TILE` of the rows `q_of(..)`.
                    let p = p_of(y0 + top).min(p_of(y0 + top + TILE - 1));
                    let from: [&[u8]; TILE] =
                        std::array::from_fn(|i| &self.src[q_of(left + i) * self.stride + p * N..][..TILE * N]);
                    // Its column `p + j` becomes a row, the last one first if flipped.
                    let row_of = |j: usize| (top + if flip_y { TILE - 1 - j } else { j }) * row_len + left * N;
                    if transpose::<N>(&from, out, row_of) {
                        continue;
                    }
                }
                for y in top..(top + TILE).min(rows) {
                    let p = p_of(y0 + y);
                    for x in left..(left + TILE).min(ow) {
                        let at = q_of(x) * self.stride + p * N;
                        out[y * row_len + x * N..][..N].copy_from_slice(&self.src[at..at + N]);
                    }
                }
            }
        }
    }
}

/// Swap rows and columns of a square: pixel `j` of row `i` of `from` goes to
/// pixel `i` of the row of `out` that starts at `row_of(j)`. False (nothing
/// done) where there is no vector code for it.
#[cfg(target_arch = "x86_64")]
fn transpose<const N: usize>(from: &[&[u8]; TILE], out: &mut [u8], row_of: impl Fn(usize) -> usize) -> bool {
    use std::arch::x86_64::*;
    let load = |s: &[u8]| {
        let s: &[u8; 16] = s[..16].try_into().unwrap();
        // SAFETY: 16 readable bytes, any alignment; SSE2 is part of x86-64.
        unsafe { _mm_loadu_si128(s.as_ptr().cast()) }
    };
    let mut store = |at: usize, v: __m128i| {
        let d: &mut [u8; 16] = (&mut out[at..at + 16]).try_into().unwrap();
        // SAFETY: 16 writable bytes, any alignment.
        unsafe { _mm_storeu_si128(d.as_mut_ptr().cast(), v) }
    };
    match N {
        1 => {
            // Interleaving row i with row i + 8, four times over, is a transpose.
            let mut r: [__m128i; 16] = std::array::from_fn(|i| load(from[i]));
            for _ in 0..4 {
                // SAFETY: SSE2 is part of x86-64.
                r = std::array::from_fn(|i| unsafe {
                    let (a, b) = (r[i / 2], r[i / 2 + 8]);
                    if i % 2 == 0 { _mm_unpacklo_epi8(a, b) } else { _mm_unpackhi_epi8(a, b) }
                });
            }
            for (j, v) in r.into_iter().enumerate() {
                store(row_of(j), v);
            }
        }
        2 => {
            // Four squares of eight pixels, each the same way in three steps.
            for (rows, cols) in [(0, 0), (0, 8), (8, 0), (8, 8)] {
                let mut r: [__m128i; 8] = std::array::from_fn(|i| load(&from[rows + i][cols * 2..]));
                for _ in 0..3 {
                    // SAFETY: SSE2 is part of x86-64.
                    r = std::array::from_fn(|i| unsafe {
                        let (a, b) = (r[i / 2], r[i / 2 + 4]);
                        if i % 2 == 0 { _mm_unpacklo_epi16(a, b) } else { _mm_unpackhi_epi16(a, b) }
                    });
                }
                for (j, v) in r.into_iter().enumerate() {
                    store(row_of(cols + j) + rows * 2, v);
                }
            }
        }
        _ => return false,
    }
    true
}

#[cfg(not(target_arch = "x86_64"))]
fn transpose<const N: usize>(_: &[&[u8]; TILE], _: &mut [u8], _: impl Fn(usize) -> usize) -> bool {
    false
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

    /// Every size, in every orientation, against the plain definition.
    #[test]
    fn large_and_odd_planes_turn_pixel_by_pixel() {
        fn check<const N: usize>(w: usize, h: usize) {
            let stride = w * N + 7;
            let src: Vec<u8> =
                (0..stride * h).map(|i| (i as u32).wrapping_mul(2_654_435_761).to_le_bytes()[3]).collect();
            for bits in 0..8 {
                let o = Orientation { swap: bits & 1 != 0, flip_x: bits & 2 != 0, flip_y: bits & 4 != 0 };
                let (out, out_stride) = o.turn::<N>(&src, stride, w, h);
                let (ow, oh) = if o.swap { (h, w) } else { (w, h) };
                assert_eq!((out_stride, out.len()), (ow * N, ow * N * oh));
                for y in 0..oh {
                    for x in 0..ow {
                        let (u, v) = (if o.flip_x { ow - 1 - x } else { x }, if o.flip_y { oh - 1 - y } else { y });
                        let (p, q) = if o.swap { (v, u) } else { (u, v) };
                        let (to, from) = (y * out_stride + x * N, q * stride + p * N);
                        assert!(out[to..to + N] == src[from..from + N], "{w}x{h}x{N} {o:?} at {x},{y}");
                    }
                }
            }
        }
        for (w, h) in [(1, 1), (16, 16), (17, 31), (15, 40), (64, 48), (333, 130)] {
            check::<1>(w, h);
            check::<2>(w, h);
            check::<4>(w, h);
        }
        // Large enough for several threads.
        check::<1>(2100, 1701);
        check::<2>(1050, 1301);
    }

    /// `cargo test --release -p void-media turn_speed -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn turn_speed_of_a_4k_picture() {
        let (luma, chroma) = (vec![90u8; 3840 * 2160], vec![90u8; 3840 * 1080]);
        let o = Orientation { swap: true, flip_x: true, flip_y: false };
        for (kept, name) in [(true, "recycled"), (false, "new")] {
            let mut ms: Vec<f64> = (0..60)
                .map(|_| {
                    let t = std::time::Instant::now();
                    let planes = [o.turn::<1>(&luma, 3840, 3840, 2160), o.turn::<2>(&chroma, 3840, 1920, 1080)];
                    let ms = t.elapsed().as_secs_f64() * 1000.0;
                    if kept {
                        crate::frame::recycle(planes.into_iter().map(|(p, _)| p));
                    }
                    ms
                })
                .collect();
            ms.sort_by(f64::total_cmp);
            println!("4K NV12, a quarter turn into {name} memory: median {:.2} ms, slowest {:.2} ms", ms[30], ms[59]);
        }
    }
}

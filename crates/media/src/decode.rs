//! Video decoding with optional hardware acceleration and frame-accurate seeking.

use crate::frame::{StreamColor, VideoFrame};
use crate::hwaccel::{HwAccel, HwDevice};
use anyhow::{Context as _, Result, bail};
use ffmpeg_next::{Packet, codec, decoder, format, frame, media, software::scaling};
use ffmpeg_sys_next as sys;
use std::path::Path;
use void_core::{Rational, Time};

/// Metadata of the frame most recently produced by [`VideoDecoder::next_frame`].
#[derive(Copy, Clone, Debug)]
pub struct DecodedFrame {
    /// Presentation timestamp in stream time base units.
    pub pts: i64,
    /// Presentation time relative to the start of the stream.
    pub time: Time,
    /// Frame lives in GPU memory and needs [`VideoDecoder::download`] for CPU access.
    pub is_hw: bool,
}

pub struct VideoDecoder {
    input: format::context::Input,
    stream_index: usize,
    decoder: decoder::Video,
    time_base: Rational,
    frame_rate: Rational,
    start_pts: i64,
    accel: HwAccel,
    // Keeps the device alive for the decoder's lifetime.
    _device: Option<HwDevice>,
    frame: frame::Video,
    sw_frame: frame::Video,
    sent_eof: bool,
    /// Time of the last frame returned by `next_frame` (None right after open/seek).
    position: Option<Time>,
    scaler: Option<scaling::Context>,
    thumb_scaler: Option<scaling::Context>,
    /// Container/bitstream-level colour tags, used when a frame is untagged.
    stream_color: StreamColor,
}

// Raw FFmpeg pointers are owned exclusively by this struct.
unsafe impl Send for VideoDecoder {}

impl VideoDecoder {
    /// Open the best video stream of `path`. Falls back to software decoding if
    /// the requested hardware device can't be created.
    pub fn open(path: &Path, accel: HwAccel) -> Result<Self> {
        Self::open_with_threads(path, accel, 0)
    }

    /// Like [`Self::open`], with a cap on software decode threads (0 = one per
    /// core). Background work (thumbnails) uses a small cap so it never
    /// competes with playback for CPU.
    pub fn open_with_threads(path: &Path, accel: HwAccel, threads: i32) -> Result<Self> {
        crate::init();
        let input = format::input(path).with_context(|| format!("opening {}", path.display()))?;
        let stream = input.streams().best(media::Type::Video).context("no video stream")?;
        let stream_index = stream.index();
        let time_base = crate::rational(stream.time_base());
        let frame_rate = match crate::rational(stream.avg_frame_rate()) {
            r if r.is_valid() => r,
            _ => Rational::new(60, 1),
        };
        let start_pts = match stream.start_time() {
            sys::AV_NOPTS_VALUE => 0,
            t => t,
        };

        let stream_color = StreamColor::from_parameters(unsafe { &*stream.parameters().as_ptr() });
        let mut ctx = codec::context::Context::from_parameters(stream.parameters())?;
        let (device, accel) = match accel {
            HwAccel::Software => (None, HwAccel::Software),
            hw => match HwDevice::create(hw) {
                Ok(dev) => (Some(dev), hw),
                Err(e) => {
                    log::warn!("{e:#}; falling back to software decoding");
                    (None, HwAccel::Software)
                }
            },
        };

        unsafe {
            let raw = ctx.as_mut_ptr();
            match (&device, accel.pixel_format()) {
                (Some(dev), Some(fmt)) => {
                    (*raw).hw_device_ctx = sys::av_buffer_ref(dev.ctx);
                    (*raw).opaque = fmt as i32 as isize as *mut _;
                    (*raw).get_format = Some(get_hw_format);
                }
                _ => {
                    // Frame + slice threading for CPU decode.
                    (*raw).thread_count = threads;
                    (*raw).thread_type = sys::FF_THREAD_FRAME | sys::FF_THREAD_SLICE;
                }
            }
        }

        let decoder = ctx.decoder().video()?;
        Ok(Self {
            input,
            stream_index,
            decoder,
            time_base,
            frame_rate,
            start_pts,
            accel,
            _device: device,
            frame: frame::Video::empty(),
            sw_frame: frame::Video::empty(),
            sent_eof: false,
            position: None,
            scaler: None,
            thumb_scaler: None,
            stream_color,
        })
    }

    pub fn accel(&self) -> HwAccel {
        self.accel
    }

    pub fn time_base(&self) -> Rational {
        self.time_base
    }

    pub fn frame_rate(&self) -> Rational {
        self.frame_rate
    }

    pub fn width(&self) -> u32 {
        self.decoder.width()
    }

    pub fn height(&self) -> u32 {
        self.decoder.height()
    }

    /// Decode the next frame in presentation order. `Ok(None)` at end of stream.
    pub fn next_frame(&mut self) -> Result<Option<DecodedFrame>> {
        loop {
            match self.decoder.receive_frame(&mut self.frame) {
                Ok(()) => {
                    let pts = self.frame.timestamp().or(self.frame.pts()).unwrap_or(0);
                    let time = Time::from_pts(pts - self.start_pts, self.time_base);
                    self.position = Some(time);
                    return Ok(Some(DecodedFrame { pts, time, is_hw: self.frame.format() == format::Pixel::VAAPI }));
                }
                Err(ffmpeg_next::Error::Eof) => return Ok(None),
                Err(ffmpeg_next::Error::Other { errno }) if errno == ffmpeg_next::error::EAGAIN => {}
                Err(e) => return Err(e.into()),
            }
            if self.sent_eof {
                return Ok(None);
            }
            let mut packet = Packet::empty();
            match packet.read(&mut self.input) {
                Ok(()) if packet.stream() == self.stream_index => self.decoder.send_packet(&packet)?,
                Ok(()) => {}
                Err(ffmpeg_next::Error::Eof) => {
                    self.decoder.send_eof()?;
                    self.sent_eof = true;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Seek to the keyframe at or before `time`. The next decoded frame will be
    /// that keyframe.
    pub fn seek_keyframe(&mut self, time: Time) -> Result<()> {
        let ts = time.to_pts(self.time_base) + self.start_pts;
        let ret = unsafe {
            sys::av_seek_frame(self.input.as_mut_ptr(), self.stream_index as i32, ts, sys::AVSEEK_FLAG_BACKWARD)
        };
        if ret < 0 {
            bail!("seek to {time} failed: {}", ffmpeg_next::Error::from(ret));
        }
        self.decoder.flush();
        self.sent_eof = false;
        self.position = None;
        Ok(())
    }

    /// Time of the last keyframe at or before `time`, from the container index
    /// (no decoding). `None` if the format has no index.
    pub fn keyframe_at_or_before(&self, time: Time) -> Option<Time> {
        let stream = self.input.stream(self.stream_index)?;
        let ts = time.to_pts(self.time_base) + self.start_pts;
        let entry = unsafe {
            sys::avformat_index_get_entry_from_timestamp(stream.as_ptr() as *mut _, ts, sys::AVSEEK_FLAG_BACKWARD)
        };
        if entry.is_null() {
            return None;
        }
        // Index timestamps are DTS; close enough to PTS to compare GOPs.
        Some(Time::from_pts(unsafe { (*entry).timestamp } - self.start_pts, self.time_base))
    }

    /// Time of the first keyframe at or after `time`, from the container index.
    pub fn keyframe_at_or_after(&self, time: Time) -> Option<Time> {
        let stream = self.input.stream(self.stream_index)?;
        let ts = time.to_pts(self.time_base) + self.start_pts;
        let entry = unsafe { sys::avformat_index_get_entry_from_timestamp(stream.as_ptr() as *mut _, ts, 0) };
        if entry.is_null() {
            return None;
        }
        Some(Time::from_pts(unsafe { (*entry).timestamp } - self.start_pts, self.time_base))
    }

    /// Mean compressed bitrate (bit/s) of the video in `[from, from + span)`,
    /// summed from the container index (no file reads). `None` if the format
    /// has no per-packet index. Hardware decoders have a fixed bitstream
    /// throughput, so this predicts whether they can keep up there.
    pub fn bitrate_between(&self, from: Time, span: Time) -> Option<f64> {
        if span <= Time::ZERO {
            return None;
        }
        let stream = self.input.stream(self.stream_index)?;
        // SAFETY: the stream pointer is valid while `self.input` is.
        let st = unsafe { stream.as_ptr() } as *mut sys::AVStream;
        let ts0 = from.to_pts(self.time_base) + self.start_pts;
        let ts1 = (from + span).to_pts(self.time_base) + self.start_pts;
        // SAFETY: `st` belongs to `self.input`, which outlives this call; the
        // index is not modified while we read it.
        unsafe {
            let count = sys::avformat_index_get_entries_count(st);
            let mut idx = sys::av_index_search_timestamp(st, ts0, sys::AVSEEK_FLAG_ANY);
            if idx < 0 {
                return None;
            }
            let (mut bytes, mut packets) = (0u64, 0u32);
            while idx < count {
                let e = sys::avformat_index_get_entry(st, idx);
                if e.is_null() || (*e).timestamp >= ts1 {
                    break;
                }
                bytes += (*e).size().max(0) as u64;
                packets += 1;
                idx += 1;
            }
            // A keyframe-only index would underestimate badly; need real coverage.
            (packets >= 2).then(|| bytes as f64 * 8.0 / span.as_seconds())
        }
    }

    /// True if reaching `target` from the current position means decoding
    /// forward through no keyframe (so seeking wouldn't skip any work).
    pub fn can_decode_forward_to(&self, target: Time, window: Time) -> bool {
        let Some(pos) = self.position else { return false };
        if target < pos || target - pos >= window {
            return false;
        }
        match self.keyframe_at_or_before(target) {
            Some(k) => k <= pos,
            None => true,
        }
    }

    /// True if `target` is at or just ahead of the last decoded frame, within
    /// `frames` frames: reaching it by decoding forward costs at most that
    /// many frames. For all-intra files (every frame a keyframe, so
    /// [`Self::can_decode_forward_to`] never says yes), where decoding a few
    /// frames beats a seek and keeps a multi-threaded decoder's pipeline full.
    pub fn is_just_ahead(&self, target: Time, frames: i64) -> bool {
        self.position.is_some_and(|pos| pos <= target && target - pos < Time(self.frame_duration().0 * frames))
    }

    /// Time of the most recently decoded frame, if any since the last seek.
    pub fn position(&self) -> Option<Time> {
        self.position
    }

    /// Duration of one source frame.
    pub fn frame_duration(&self) -> Time {
        Time::from_frame(1, self.frame_rate)
    }

    /// True if the current frame is the one displayed at `time`.
    pub fn current_covers(&self, time: Time) -> bool {
        self.position.is_some_and(|p| p <= time && time < p + self.frame_duration())
    }

    /// Small RGBA thumbnail (`width`×`height`) of the current frame.
    pub fn thumbnail(&mut self, width: u32, height: u32) -> Result<Vec<u8>> {
        let full_range = {
            let f = self.download()?;
            f.color_range() == ffmpeg_next::util::color::Range::JPEG
        };
        let matrix = self.stream_color.matrix_for(self.height());
        let src = if self.frame.format() == format::Pixel::VAAPI { &self.sw_frame } else { &self.frame };
        let (fmt, w, h) = (src.format(), src.width(), src.height());
        // Fit (letterbox) into width×height: a square image or a vertical clip
        // isn't stretched; the bars stay transparent.
        let (fw, fh) = fit_size(w, h, width, height);
        let scaler = match &mut self.thumb_scaler {
            Some(s)
                if s.input().format == fmt
                    && s.input().width == w
                    && s.input().height == h
                    && s.output().width == fw
                    && s.output().height == fh =>
            {
                s
            }
            _ => self.thumb_scaler.insert(scaling::Context::get(
                fmt,
                w,
                h,
                format::Pixel::RGBA,
                fw,
                fh,
                scaling::Flags::AREA,
            )?),
        };
        unsafe {
            // Correct YUV matrix/range for the conversion (swscale defaults to BT.601).
            let coeffs = sys::sws_getCoefficients(match matrix {
                void_core::ColorMatrix::Bt709 => sys::SWS_CS_ITU709,
                void_core::ColorMatrix::Bt2020 => sys::SWS_CS_BT2020,
                void_core::ColorMatrix::Bt601 => sys::SWS_CS_ITU601,
            });
            sys::sws_setColorspaceDetails(
                scaler.as_mut_ptr(),
                coeffs,
                full_range as i32,
                coeffs,
                1,
                0,
                1 << 16,
                1 << 16,
            );
        }
        let mut out = frame::Video::empty();
        scaler.run(src, &mut out)?;
        let stride = out.stride(0);
        let (x0, y0) = (((width - fw) / 2) as usize, ((height - fh) / 2) as usize);
        let mut rgba = vec![0u8; (width * height * 4) as usize];
        for y in 0..fh as usize {
            let dst = ((y0 + y) * width as usize + x0) * 4;
            rgba[dst..dst + fw as usize * 4].copy_from_slice(&out.data(0)[y * stride..][..fw as usize * 4]);
        }
        Ok(rgba)
    }

    /// Seek and decode forward to the frame displayed at `time` (frame-accurate).
    pub fn seek_exact(&mut self, time: Time) -> Result<Option<DecodedFrame>> {
        self.seek_keyframe(time)?;
        let target = time.to_pts(self.time_base) + self.start_pts;
        while let Some(f) = self.next_frame()? {
            // Frames arrive in presentation order; the first one whose display
            // interval reaches past `target` is the one on screen at `time`.
            if f.pts + self.current_frame_duration() > target {
                return Ok(Some(f));
            }
        }
        Ok(None)
    }

    /// Duration of the current frame in stream time base units.
    fn current_frame_duration(&self) -> i64 {
        let dur = unsafe { (*self.frame.as_ptr()).duration };
        if dur > 0 {
            return dur;
        }
        let fps = self.frame_rate;
        (self.time_base.den * fps.den / (self.time_base.num * fps.num)).max(1)
    }

    /// Copy the most recent frame into an owned [`VideoFrame`], downloading it
    /// from the GPU and converting unusual pixel formats (e.g. 10-bit) if needed.
    pub fn take_frame(&mut self, decoded: DecodedFrame) -> Result<VideoFrame> {
        let time = decoded.time;
        let stream_tags = self.stream_color;
        let f = self.download()?;
        if let Some(vf) = VideoFrame::from_ffmpeg(f, time, stream_tags) {
            return Ok(vf);
        }
        // Fallback: convert anything else on the CPU: RGB, palette and alpha
        // formats (images) to RGBA, which keeps transparency; other YUV
        // (P010, 4:2:2, ...) to YUV420P.
        let (fmt, w, h) = (f.format(), f.width(), f.height());
        let target = if needs_rgba(fmt) { format::Pixel::RGBA } else { format::Pixel::YUV420P };
        let scaler = match &mut self.scaler {
            Some(s)
                if s.input().format == fmt
                    && s.input().width == w
                    && s.input().height == h
                    && s.output().format == target =>
            {
                s
            }
            _ => self.scaler.insert(scaling::Context::get(fmt, w, h, target, w, h, scaling::Flags::POINT)?),
        };
        let mut out = frame::Video::empty();
        let src = if self.frame.format() == format::Pixel::VAAPI { &self.sw_frame } else { &self.frame };
        scaler.run(src, &mut out)?;
        out.set_color_space(src.color_space());
        out.set_color_range(src.color_range());
        VideoFrame::from_ffmpeg(&out, time, stream_tags).context("pixel format conversion failed")
    }

    /// The most recently decoded frame (may be a GPU surface, see [`DecodedFrame::is_hw`]).
    pub fn frame(&self) -> &frame::Video {
        &self.frame
    }

    /// Copy the most recent frame to system memory (NV12 for 8-bit VAAPI) and
    /// return it. For software frames this is a no-op.
    pub fn download(&mut self) -> Result<&frame::Video> {
        if self.frame.format() != format::Pixel::VAAPI {
            return Ok(&self.frame);
        }
        unsafe {
            sys::av_frame_unref(self.sw_frame.as_mut_ptr());
            let ret = sys::av_hwframe_transfer_data(self.sw_frame.as_mut_ptr(), self.frame.as_ptr(), 0);
            if ret < 0 {
                bail!("GPU frame download failed: {}", ffmpeg_next::Error::from(ret));
            }
            // The transfer copies pixels only; colour tags, pts etc. must be copied
            // separately or every hardware-decoded frame looks untagged.
            sys::av_frame_copy_props(self.sw_frame.as_mut_ptr(), self.frame.as_ptr());
        }
        Ok(&self.sw_frame)
    }
}

/// FFmpeg `get_format` callback: pick the hardware pixel format stored in
/// `opaque`, or fall back to the first (software) format offered.
unsafe extern "C" fn get_hw_format(
    ctx: *mut sys::AVCodecContext,
    formats: *const sys::AVPixelFormat,
) -> sys::AVPixelFormat {
    unsafe {
        let wanted = (*ctx).opaque as isize as i32;
        let mut p = formats;
        while *p != sys::AVPixelFormat::AV_PIX_FMT_NONE {
            if *p as i32 == wanted {
                return *p;
            }
            p = p.add(1);
        }
        log::warn!("hardware pixel format not offered; decoding in software");
        *formats
    }
}

/// Pixel formats converted to RGBA rather than YUV: anything with alpha, RGB
/// or a palette (PNG, WebP, GIF, …).
fn needs_rgba(fmt: format::Pixel) -> bool {
    let Some(desc) = fmt.descriptor() else { return false };
    // SAFETY: the descriptor pointer comes from av_pix_fmt_desc_get and is static.
    let flags = unsafe { (*desc.as_ptr()).flags };
    flags & (sys::AV_PIX_FMT_FLAG_ALPHA | sys::AV_PIX_FMT_FLAG_RGB | sys::AV_PIX_FMT_FLAG_PAL) as u64 != 0
}

/// The largest even-ish size with `w`×`h`'s aspect ratio inside `max_w`×`max_h`.
fn fit_size(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let scale = (max_w as f64 / w.max(1) as f64).min(max_h as f64 / h.max(1) as f64);
    let fw = ((w as f64 * scale).round() as u32).clamp(1, max_w);
    let fh = ((h as f64 * scale).round() as u32).clamp(1, max_h);
    (fw, fh)
}

#[cfg(test)]
mod tests {
    #[test]
    fn thumbnails_fit() {
        use super::fit_size;
        assert_eq!(fit_size(1920, 1080, 128, 72), (128, 72));
        assert_eq!(fit_size(1000, 1000, 128, 72), (72, 72));
        assert_eq!(fit_size(1080, 1920, 128, 72), (41, 72));
        assert_eq!(fit_size(3000, 100, 128, 72), (128, 4));
    }
}

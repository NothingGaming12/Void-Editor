//! Video decoding with optional hardware acceleration and frame-accurate seeking.

use crate::frame::{StreamColor, VideoFrame};
use crate::hwaccel::{HwAccel, HwDevice, is_hw_format};
use crate::orientation::Orientation;
use anyhow::{Context as _, Result, bail};
use ffmpeg_next::{Packet, codec, decoder, format, frame, media, software::scaling};
use ffmpeg_sys_next as sys;
use std::path::{Path, PathBuf};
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

/// Reaching a frame less than this many frames ahead never takes a seek.
const STEP_FRAMES: i64 = 5;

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
    /// The specific decoder the hardware path opened (AV1's `av1`), for a
    /// reopen on the same device.
    hw_codec: Option<ffmpeg_next::Codec>,
    frame: frame::Video,
    sw_frame: frame::Video,
    sent_eof: bool,
    /// Time of the last frame returned by `next_frame` (None right after open/seek).
    position: Option<Time>,
    /// End of the frame before the current one, or where the last seek went:
    /// where the current frame starts to be shown if the file has a gap there.
    shown_from: Option<Time>,
    scaler: Option<scaling::Context>,
    thumb_scaler: Option<scaling::Context>,
    /// Container/bitstream-level colour tags, used when a frame is untagged.
    stream_color: StreamColor,
    /// How the stream asks to be turned; every picture handed out is upright.
    orientation: Orientation,
    /// For messages and a software re-open after a hardware failure.
    path: PathBuf,
    /// Software decode threads (0 = one per core), kept for a re-open.
    threads: i32,
    /// PTS of the last frame returned by `next_frame` since the last seek.
    last_pts: Option<i64>,
    /// Where the last seek went, to resume there after a hardware failure.
    seek_target: Option<Time>,
    /// After a switch to software: drop frames before this PTS (they were
    /// already returned by the hardware decoder).
    skip_before: Option<i64>,
    /// Frames the hardware decoder has returned (0: it never produced one).
    hw_frames: u64,
    /// Tests: fail like a broken hardware decoder after this many frames.
    #[cfg(test)]
    pub(crate) fail_after: Option<u32>,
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
        let orientation = Orientation::of_parameters(unsafe { &*stream.parameters().as_ptr() });
        let mut ctx = codec::context::Context::from_parameters(stream.parameters())?;
        // D3D11VA: only codecs it can decode here get a device; the rest
        // open in software straight away (logged, no notice: expected).
        let (accel, hw_codec) = match hw_decoder_for(accel, stream.parameters().id()) {
            Ok(c) => (accel, c),
            Err(why) => {
                log::info!("{}: {why}; decoding in software", path.display());
                (HwAccel::Software, None)
            }
        };
        let (mut device, mut accel) = match accel {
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

        let decoder = match hw_codec {
            Some(c) if device.is_some() => match ctx.decoder().open_as(c).and_then(|d| d.video()) {
                Ok(d) => d,
                // The hardware decoder refused to open (driver, profile):
                // decode in software from the start, like a missing device.
                Err(e) => {
                    log::info!("{}: {} decoder didn't open ({e}); decoding in software", path.display(), c.name());
                    (device, accel) = (None, HwAccel::Software);
                    software_decoder(&stream, threads)?
                }
            },
            _ => ctx.decoder().video()?,
        };
        Ok(Self {
            input,
            stream_index,
            decoder,
            time_base,
            frame_rate,
            start_pts,
            accel,
            _device: device,
            hw_codec,
            frame: frame::Video::empty(),
            sw_frame: frame::Video::empty(),
            sent_eof: false,
            position: None,
            shown_from: None,
            scaler: None,
            thumb_scaler: None,
            stream_color,
            orientation,
            path: path.to_path_buf(),
            threads,
            last_pts: None,
            seek_target: None,
            skip_before: None,
            hw_frames: 0,
            #[cfg(test)]
            fail_after: None,
        })
    }

    pub fn accel(&self) -> HwAccel {
        self.accel
    }

    /// The FFmpeg decoder that really runs, with how: "VAAPI av1",
    /// "software h264", "software libdav1d". Shown as the playback source and
    /// in `void-bench decode-compare`.
    pub fn decoder_label(&self) -> String {
        // SAFETY: the decoder context is open; `codec` points into FFmpeg's
        // static registry (or is null).
        let codec = unsafe { (*self.decoder.as_ptr()).codec };
        let name = if codec.is_null() {
            "?".to_string()
        } else {
            unsafe { std::ffi::CStr::from_ptr((*codec).name) }.to_string_lossy().into_owned()
        };
        let how = match self.accel {
            HwAccel::Software => "software",
            hw => crate::backend::Backend::of_accel(hw).label(),
        };
        format!("{how} {name}")
    }

    /// Whether the stricter hardware rules of [`HwAccel::strict`] apply:
    /// D3D11VA, and FFmpeg's own AV1 decoder on any hardware device (it has
    /// no software path of its own, so its frames must match libdav1d's the
    /// same way). VAAPI and NVDEC H.264 / HEVC keep their behaviour.
    fn strict(&self) -> bool {
        self.accel != HwAccel::Software && (self.accel.strict() || self.hw_codec.is_some())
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
    ///
    /// If the hardware decoder fails mid-file, the decoder re-opens in
    /// software, seeks back and carries on from the frame after the last one
    /// returned (a status-bar notice says so); software errors are returned.
    pub fn next_frame(&mut self) -> Result<Option<DecodedFrame>> {
        match self.next_frame_inner() {
            Err(e) if self.accel != HwAccel::Software || self.pretends_hw() => {
                let resume = self.last_pts.map(|p| p + 1);
                // Failing before its first frame means the hardware can't
                // decode this stream (D3D11VA rejects a profile when the
                // decoder starts): expected, so logged without a notice.
                let quiet = self.strict() && self.hw_frames == 0;
                self.fail_over_inner(&e, resume, !quiet)?;
                self.next_frame_inner()
            }
            // The hardware decoder handed back a CPU frame: FFmpeg found the
            // stream unsupported (profile, bit depth, size) and decodes it in
            // software inside the hardware decoder, on one thread. Reopen in
            // software with every thread, from this frame on.
            Ok(Some(f)) if !f.is_hw && self.strict() => {
                let err = anyhow::anyhow!("the GPU can't decode this stream (FFmpeg fell back to software)");
                // Resume at this very frame: frames before it were returned.
                self.fail_over_inner(&err, Some(f.pts), false)?;
                self.next_frame_inner()
            }
            Ok(Some(f)) => {
                self.hw_frames += u64::from(f.is_hw);
                Ok(Some(f))
            }
            r => r,
        }
    }

    #[cfg(test)]
    fn pretends_hw(&self) -> bool {
        self.fail_after.is_some()
    }

    #[cfg(not(test))]
    fn pretends_hw(&self) -> bool {
        false
    }

    fn next_frame_inner(&mut self) -> Result<Option<DecodedFrame>> {
        #[cfg(test)]
        if let Some(n) = self.fail_after {
            if n == 0 {
                bail!("simulated hardware failure");
            }
            self.fail_after = Some(n - 1);
        }
        loop {
            match self.decoder.receive_frame(&mut self.frame) {
                Ok(()) => {
                    let pts = match self.frame.timestamp().or(self.frame.pts()) {
                        Some(pts) => pts,
                        // No timestamps (a raw elementary stream, audit bug
                        // 10): each frame follows the one before.
                        None => match self.last_pts {
                            Some(last) => last + self.current_frame_duration(),
                            None => self.seek_target.map_or(0, |t| t.to_pts(self.time_base)) + self.start_pts,
                        },
                    };
                    if let Some(first) = self.skip_before {
                        if pts < first {
                            continue;
                        }
                        self.skip_before = None;
                    }
                    let time = Time::from_pts(pts - self.start_pts, self.time_base);
                    if let Some(before) = self.position {
                        self.shown_from = Some(before + self.frame_duration());
                    }
                    self.position = Some(time);
                    self.last_pts = Some(pts);
                    return Ok(Some(DecodedFrame { pts, time, is_hw: is_hw_format(self.frame.format()) }));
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
        if self.sent_eof && self.strict() {
            // A drained hardware decoder isn't reliably reset by a flush.
            self.decoder = self.reopen_hw()?;
        } else {
            self.decoder.flush();
        }
        self.sent_eof = false;
        self.position = None;
        self.shown_from = Some(time);
        self.last_pts = None;
        self.seek_target = Some(time);
        self.skip_before = None;
        Ok(())
    }

    /// Switch to software after the hardware decoder failed with `err`:
    /// re-open the codec on the CPU, seek back to where decoding was and
    /// drop frames before `resume` (a PTS; `None`: the last seek's target,
    /// or the start of the file).
    fn fail_over(&mut self, err: &anyhow::Error, resume: Option<i64>) -> Result<()> {
        self.fail_over_inner(err, resume, true)
    }

    /// [`Self::fail_over`]; `notice`: also tell the user (a failure), else
    /// only log it (a stream the hardware can't decode, which is expected).
    fn fail_over_inner(&mut self, err: &anyhow::Error, resume: Option<i64>, notice: bool) -> Result<()> {
        let name =
            self.path.file_name().map_or_else(|| self.path.display().to_string(), |n| n.to_string_lossy().into());
        let label = crate::backend::Backend::of_accel(self.accel).label();
        if notice {
            crate::backend::push_notice(format!(
                "{label} hardware decoding failed in {name} ({err:#}); continuing in software"
            ));
        } else {
            log::info!("{label} can't decode {name} ({err:#}); decoding in software");
        }
        let stream = self.input.stream(self.stream_index).context("no video stream")?;
        self.decoder = software_decoder(&stream, self.threads)?;
        #[cfg(test)]
        {
            self.fail_after = None;
        }
        self.accel = HwAccel::Software;
        self._device = None;
        let target = self.seek_target;
        let at = match resume {
            Some(pts) => Time::from_pts(pts - 1 - self.start_pts, self.time_base),
            None => target.unwrap_or(Time::ZERO),
        };
        self.seek_keyframe(at)?;
        self.skip_before = resume;
        Ok(())
    }

    /// A fresh hardware decoder for the stream on the same device.
    fn reopen_hw(&self) -> Result<decoder::Video> {
        let stream = self.input.stream(self.stream_index).context("no video stream")?;
        let mut ctx = codec::context::Context::from_parameters(stream.parameters())?;
        let (Some(dev), Some(fmt)) = (&self._device, self.accel.pixel_format()) else {
            bail!("no hardware device to reopen on");
        };
        // SAFETY: fresh context owned here; the device outlives the decoder.
        unsafe {
            let raw = ctx.as_mut_ptr();
            (*raw).hw_device_ctx = sys::av_buffer_ref(dev.ctx);
            (*raw).opaque = fmt as i32 as isize as *mut _;
            (*raw).get_format = Some(get_hw_format);
        }
        Ok(match self.hw_codec {
            Some(c) => ctx.decoder().open_as(c)?.video()?,
            None => ctx.decoder().video()?,
        })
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

    /// True if the keyframes around `time` are one frame apart: the file is
    /// all-intra there. From the container index, no decoding.
    ///
    /// The neighbours are looked up one tick away, not half a frame: OBS
    /// writes files whose tick is a whole frame (1/120 s at 120 fps), where
    /// half a frame rounds to no tick at all, the "next" keyframe is the same
    /// one, and any file would pass for all-intra.
    fn only_keyframes_at(&self, time: Time) -> bool {
        const AT_OR_AFTER: i32 = 0;
        let ts = time.to_pts(self.time_base) + self.start_pts;
        let Some(key) = self.keyframe_ts(ts, sys::AVSEEK_FLAG_BACKWARD) else { return false };
        // The last frame has no keyframe after it: look at the one before.
        let Some(ticks) = self
            .keyframe_ts(key + 1, AT_OR_AFTER)
            .map(|next| next - key)
            .or_else(|| self.keyframe_ts(key - 1, sys::AVSEEK_FLAG_BACKWARD).map(|before| key - before))
        else {
            return false;
        };
        ticks > 0 && Time::from_pts(ticks, self.time_base).0 * 2 < self.frame_duration().0 * 3
    }

    /// Timestamp of the index's keyframe next to `ts`: at or before it with
    /// `AVSEEK_FLAG_BACKWARD`, else at or after it.
    fn keyframe_ts(&self, ts: i64, flags: i32) -> Option<i64> {
        let stream = self.input.stream(self.stream_index)?;
        // SAFETY: the stream belongs to `self.input`; the entry is read before anything can change the index.
        unsafe {
            let entry = sys::avformat_index_get_entry_from_timestamp(stream.as_ptr() as *mut _, ts, flags);
            (!entry.is_null()).then(|| (*entry).timestamp)
        }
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
    /// forward through no keyframe (so seeking wouldn't skip any work), or
    /// through at most [`STEP_FRAMES`] frames.
    ///
    /// The second rule matters at every keyframe during playback: index
    /// timestamps are DTS, which with B-frames lie before the PTS, so the
    /// keyframe looks reached a frame or two early, and a seek to that time
    /// lands on the keyframe *before* it: a whole GOP decoded again. Where
    /// every frame is a keyframe (proxies) there is no such trap, and a seek
    /// skips the frames in between: only the very next frame goes forward, or
    /// a scrub would decode each frame it passes and fall behind.
    pub fn can_decode_forward_to(&self, target: Time, window: Time) -> bool {
        if self.is_just_ahead(target, STEP_FRAMES) {
            return self.is_just_ahead(target, 2) || !self.only_keyframes_at(target);
        }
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
    ///
    /// A file with a variable frame rate can leave a gap between two frames,
    /// and the frame after a gap is shown for all of it. Without that, each
    /// step of the timeline inside a gap looked like a step backwards: a seek
    /// to the last keyframe, and everything since decoded again, to arrive at
    /// the same frame.
    pub fn current_covers(&self, time: Time) -> bool {
        self.position.is_some_and(|p| {
            if p <= time { time < p + self.frame_duration() } else { self.shown_from.is_some_and(|from| from <= time) }
        })
    }

    /// Small RGBA thumbnail (`width`×`height`) of the current frame.
    pub fn thumbnail(&mut self, width: u32, height: u32) -> Result<Vec<u8>> {
        let full_range = {
            let f = self.download()?;
            f.color_range() == ffmpeg_next::util::color::Range::JPEG
        };
        let matrix = self.stream_color.matrix_for(self.height());
        let src = if is_hw_format(self.frame.format()) { &self.sw_frame } else { &self.frame };
        let (fmt, w, h) = (src.format(), src.width(), src.height());
        // Fit (letterbox) into width×height: a square image or a vertical clip
        // isn't stretched; the bars stay transparent.
        let turn = self.shown_orientation();
        let (tw, th) = turn.size(w, h);
        let (tw, th) = fit_size(tw, th, width, height);
        let (fw, fh) = turn.size(tw, th);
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
        let (out, stride) = turn.turned_rgba(out.data(0), out.stride(0), fw, fh);
        let (fw, fh) = (tw, th);
        let (x0, y0) = (((width - fw) / 2) as usize, ((height - fh) / 2) as usize);
        let mut rgba = vec![0u8; (width * height * 4) as usize];
        for y in 0..fh as usize {
            let dst = ((y0 + y) * width as usize + x0) * 4;
            rgba[dst..dst + fw as usize * 4].copy_from_slice(&out[y * stride..][..fw as usize * 4]);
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
    /// Turned upright if the file asks for it.
    pub fn take_frame(&mut self, decoded: DecodedFrame) -> Result<VideoFrame> {
        let time = decoded.time;
        let stream_tags = self.stream_color;
        self.download()?;
        let turn = self.shown_orientation();
        let f = if is_hw_format(self.frame.format()) { &self.sw_frame } else { &self.frame };
        if let Some(vf) = VideoFrame::from_ffmpeg(f, time, stream_tags, turn) {
            return Ok(vf);
        }
        // D3D11VA's 10-bit frames: unpacked exactly to the planar layout the
        // software decoder gives, so both take the same conversion below.
        let unpacked = (self.strict() && f.format() == format::Pixel::P010LE).then(|| p010_to_planar(f));
        // Fallback: convert anything else on the CPU: RGB, palette and alpha
        // formats (images) to RGBA, which keeps transparency; other YUV
        // (P010, 4:2:2, ...) to YUV420P.
        let f = match &unpacked {
            Some(u) => u,
            None if is_hw_format(self.frame.format()) => &self.sw_frame,
            None => &self.frame,
        };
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
        let src = match &unpacked {
            Some(u) => u,
            None if is_hw_format(self.frame.format()) => &self.sw_frame,
            None => &self.frame,
        };
        scaler.run(src, &mut out)?;
        out.set_color_space(src.color_space());
        out.set_color_range(src.color_range());
        VideoFrame::from_ffmpeg(&out, time, stream_tags, turn).context("pixel format conversion failed")
    }

    /// The stream's orientation, or the picture's own (a JPEG's EXIF tag).
    pub(crate) fn shown_orientation(&self) -> Orientation {
        if self.orientation.is_upright() { Orientation::of_frame(&self.frame) } else { self.orientation }
    }

    /// The most recently decoded frame (may be a GPU surface, see [`DecodedFrame::is_hw`]).
    pub fn frame(&self) -> &frame::Video {
        &self.frame
    }

    /// Clear `sw_frame` for the next download. A turned video keeps its memory:
    /// mapping 12 MB anew for every 4K picture takes time that turning needs.
    /// (Upright video has that time, and stays as it was tuned.)
    fn ready_download(&mut self) {
        // SAFETY: both frames are ours; a kept buffer is written only if nothing else refers to it.
        unsafe {
            let (to, from) = (self.sw_frame.as_mut_ptr(), self.frame.as_ptr());
            let ctx = (*from).hw_frames_ctx;
            let format =
                if ctx.is_null() { None } else { Some((*(*ctx).data.cast::<sys::AVHWFramesContext>()).sw_format) };
            let fits = !self.orientation.is_upright()
                && !(*to).buf[0].is_null()
                && ((*to).width, (*to).height) == ((*from).width, (*from).height)
                && format.is_some_and(|f| (*to).format == f as i32)
                && sys::av_frame_is_writable(to) > 0;
            if fits {
                // Properties are copied after the download; side data would pile up.
                sys::av_frame_side_data_free(&mut (*to).side_data, &mut (*to).nb_side_data);
            } else {
                sys::av_frame_unref(to);
            }
        }
    }

    /// Copy the most recent frame to system memory (NV12 for 8-bit VAAPI and
    /// NVDEC, P010 for 10-bit) and return it. For software frames this is a
    /// no-op. If the download fails, the decoder switches to software and
    /// decodes the same frame again.
    pub fn download(&mut self) -> Result<&frame::Video> {
        if !is_hw_format(self.frame.format()) {
            return Ok(&self.frame);
        }
        unsafe {
            self.ready_download();
            let ret = sys::av_hwframe_transfer_data(self.sw_frame.as_mut_ptr(), self.frame.as_ptr(), 0);
            if ret < 0 {
                let err = anyhow::anyhow!("GPU frame download failed: {}", ffmpeg_next::Error::from(ret));
                let Some(pts) = self.last_pts else { return Err(err) };
                self.fail_over(&err, Some(pts))?;
                match self.next_frame_inner()? {
                    Some(f) if f.pts == pts => return Ok(&self.frame),
                    _ => bail!("{err:#}; the software decoder couldn't find the frame again"),
                }
            }
            // The transfer copies pixels only; colour tags, pts etc. must be copied
            // separately or every hardware-decoded frame looks untagged.
            sys::av_frame_copy_props(self.sw_frame.as_mut_ptr(), self.frame.as_ptr());
        }
        Ok(&self.sw_frame)
    }
}

/// The decoder to open for a `codec` stream with `accel`: `Ok(None)` for
/// FFmpeg's default decoder, `Ok(Some(..))` for a specific one, `Err(why)`
/// when `accel` can't decode it here (then the file opens in software).
///
/// Checked on D3D11VA for every codec, and on VAAPI for AV1 only (VAAPI
/// H.264 / HEVC and NVDEC keep their behaviour): the codec must be one the
/// detection found working on this GPU, and FFmpeg's decoder must support
/// the device. AV1 uses FFmpeg's own `av1` decoder, which is the one with
/// hardware acceleration (the default, libdav1d, is CPU-only, and FFmpeg
/// picks it even with a hardware device).
fn hw_decoder_for(accel: HwAccel, codec: codec::Id) -> std::result::Result<Option<ffmpeg_next::Codec>, String> {
    if !checks_hw_decoder(accel, codec) {
        return Ok(None);
    }
    let backend = crate::backend::Backend::of_accel(accel);
    let name = crate::backend::DecodeCodec::of(codec);
    if let Some(det) = crate::backend::detection() {
        let ok = name.is_some_and(|c| det.decodes_codec(backend, c));
        if !ok {
            let what = name.map_or_else(|| format!("{codec:?}"), |c| c.label().to_string());
            return Err(format!("{} doesn't decode {what} on this GPU", backend.label()));
        }
    }
    let dec = match codec {
        codec::Id::AV1 => decoder::find_by_name("av1"),
        _ => decoder::find(codec),
    };
    let Some(dec) = dec else { return Err(format!("FFmpeg has no {codec:?} decoder")) };
    // SAFETY: the pointer comes from FFmpeg's static decoder registry.
    if !crate::hwaccel::codec_supports(unsafe { dec.as_ptr() }, accel) {
        return Err(format!("FFmpeg can't decode {codec:?} with {}", backend.label()));
    }
    Ok((codec == codec::Id::AV1).then_some(dec))
}

/// Whether [`hw_decoder_for`] decides the decoder for `codec` on `accel`.
fn checks_hw_decoder(accel: HwAccel, codec: codec::Id) -> bool {
    accel.strict()
        || (codec == codec::Id::AV1 && crate::backend::Backend::of_accel(accel) == crate::backend::Backend::Vaapi)
}

/// FFmpeg's default (software) decoder for `stream`, frame and slice
/// threaded with `threads` (0 = one per core).
fn software_decoder(stream: &ffmpeg_next::format::stream::Stream, threads: i32) -> Result<decoder::Video> {
    let mut ctx = codec::context::Context::from_parameters(stream.parameters())?;
    // SAFETY: fresh context owned here.
    unsafe {
        let raw = ctx.as_mut_ptr();
        (*raw).thread_count = threads;
        (*raw).thread_type = sys::FF_THREAD_FRAME | sys::FF_THREAD_SLICE;
    }
    Ok(ctx.decoder().video()?)
}

/// P010 (10 bits in the high bits of 16, chroma interleaved) to planar
/// 10-bit 4:2:0 (`YUV420P10LE`), losslessly, with the frame's properties.
fn p010_to_planar(f: &frame::Video) -> frame::Video {
    let (w, h) = (f.width() as usize, f.height() as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = frame::Video::new(format::Pixel::YUV420P10LE, w as u32, h as u32);
    let shift = |v: [u8; 2]| (u16::from_le_bytes(v) >> 6).to_le_bytes();
    let (ys, uvs) = (f.stride(0), f.stride(1));
    let ds = out.stride(0);
    for y in 0..h {
        let src = &f.data(0)[y * ys..][..w * 2];
        let dst = &mut out.data_mut(0)[y * ds..][..w * 2];
        for (d, s) in dst.as_chunks_mut::<2>().0.iter_mut().zip(src.as_chunks::<2>().0) {
            *d = shift(*s);
        }
    }
    let (us, vs) = (out.stride(1), out.stride(2));
    for y in 0..ch {
        let src = &f.data(1)[y * uvs..][..cw * 4];
        let mut u = vec![0u8; cw * 2];
        let mut v = vec![0u8; cw * 2];
        let (u2, v2) = (u.as_chunks_mut::<2>().0, v.as_chunks_mut::<2>().0);
        for ((s, du), dv) in src.as_chunks::<4>().0.iter().zip(u2.iter_mut()).zip(v2.iter_mut()) {
            *du = shift([s[0], s[1]]);
            *dv = shift([s[2], s[3]]);
        }
        out.data_mut(1)[y * us..][..cw * 2].copy_from_slice(&u);
        out.data_mut(2)[y * vs..][..cw * 2].copy_from_slice(&v);
    }
    // SAFETY: both frames are valid; this copies tags, timestamps and the like.
    unsafe { sys::av_frame_copy_props(out.as_mut_ptr(), f.as_ptr()) };
    out
}

/// FFmpeg `get_format` callback: pick the hardware pixel format stored in
/// `opaque`, or fall back to the first (software) format offered.
pub(crate) unsafe extern "C" fn get_hw_format(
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
        // D3D11VA: the first software format. (The list can start with other
        // hardware formats, Vulkan or CUDA, which FFmpeg would then try and
        // reject one by one, logging an error each time.)
        #[cfg(windows)]
        if wanted == sys::AVPixelFormat::AV_PIX_FMT_D3D11 as i32 {
            let mut p = formats;
            while *p != sys::AVPixelFormat::AV_PIX_FMT_NONE {
                if !crate::hwaccel::is_hw_format((*p).into()) {
                    return *p;
                }
                p = p.add(1);
            }
        }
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

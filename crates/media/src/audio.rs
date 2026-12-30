//! Audio decoding to interleaved f32 at a fixed output rate/channel count.

use anyhow::{Context as _, Result, bail};
use ffmpeg_next::{ChannelLayout, Packet, codec, decoder, format, frame, media, software::resampling};
use ffmpeg_sys_next as sys;
use std::path::Path;
use void_core::{Rational, Time};

/// A chunk of decoded, resampled audio.
pub struct AudioChunk {
    /// Time of the first sample, relative to the start of the stream.
    pub time: Time,
    /// Interleaved samples (`frames * channels`).
    pub samples: Vec<f32>,
}

pub struct AudioDecoder {
    input: format::context::Input,
    stream_index: usize,
    decoder: decoder::Audio,
    resampler: Option<resampling::Context>,
    time_base: Rational,
    start_pts: i64,
    out_rate: u32,
    out_channels: u16,
    frame: frame::Audio,
    sent_eof: bool,
    /// Drop decoded audio before this time (set by `seek`).
    skip_until: Option<Time>,
    /// Playback speed (source seconds per output second). Not 1: the
    /// resampler plays the source faster/slower, shifting its pitch.
    speed: Rational,
    /// The sound starts this long after the picture (`None`: together, or before it).
    late: Option<Time>,
    /// Silence owed before the sound starts: samples per channel, and when they start.
    silence: Option<(usize, Time)>,
    /// The first sound, held back until [`Self::silence`] is handed out.
    after_silence: Option<AudioChunk>,
}

unsafe impl Send for AudioDecoder {}

/// The longest gap between a seek target and the first decoded frame that is
/// filled with silence so the next chunk still starts at the target.
///
/// FFmpeg 9.0 drops the first AAC frame decoded after a seek, so the first
/// frame can start up to 1024 samples (21.3 ms at 48 kHz) after the target.
/// Readers such as `void_engine::audio_render` take the samples after a seek
/// as starting at the target, which put audio up to 21.3 ms early after every
/// seek and cut on 9.0 (FFmpeg 9.1 returns that frame). A longer gap is not a
/// decoder quirk (a stream that starts late, a seek past the end): that chunk
/// keeps its own time.
const MAX_SEEK_GAP_SECONDS: f64 = 0.1;

/// Sound and picture of one file that start further apart than this keep
/// their distance (a cut or remuxed recording, a capture whose camera started
/// late). Both used to be moved to the start of the clip, which put the whole
/// file out of sync. Less is an encoder's priming or the first video frame's
/// delay, and stays as it always was.
const MIN_STREAM_OFFSET_SECONDS: f64 = 0.1;

/// How much later than the picture the sound of `stream` starts, in seconds;
/// 0 for a file without a picture or with an unknown start.
fn stream_offset(input: &format::context::Input, stream: &ffmpeg_next::format::stream::Stream) -> f64 {
    let start = |s: &ffmpeg_next::format::stream::Stream| {
        let tb = crate::rational(s.time_base());
        (s.start_time() != sys::AV_NOPTS_VALUE && tb.is_valid()).then(|| s.start_time() as f64 * tb.as_f64())
    };
    let video = input.streams().best(media::Type::Video).filter(|v| {
        // SAFETY: a plain field of the open stream. Cover art has no time.
        unsafe { (*v.as_ptr()).disposition & sys::AV_DISPOSITION_ATTACHED_PIC == 0 }
    });
    match (video.as_ref().and_then(start), start(stream)) {
        (Some(v), Some(a)) if (a - v).abs() > MIN_STREAM_OFFSET_SECONDS => a - v,
        _ => 0.0,
    }
}

/// For `ffmpeg` commands: where the clip's time 0 sits on the clock of the
/// file (what `-ss` counts from), when sound and picture start so far apart
/// that they keep their distance. `None` for ordinary files.
pub fn late_start(path: &Path, stream: usize) -> Option<f64> {
    crate::init();
    let input = format::input(path).ok()?;
    let s = input.stream(stream)?;
    let offset = stream_offset(&input, &s);
    if offset == 0.0 {
        return None;
    }
    let sound = s.start_time() as f64 * crate::rational(s.time_base()).as_f64();
    // SAFETY: a plain field of the open file, in microseconds.
    let file = unsafe { (*input.as_ptr()).start_time } as f64 / sys::AV_TIME_BASE as f64;
    Some((sound - offset - file).max(0.0))
}

impl AudioDecoder {
    /// Open audio stream `stream` (or the best one if `None`), resampling to
    /// `out_rate` Hz with `out_channels` channels.
    pub fn open(path: &Path, stream: Option<usize>, out_rate: u32, out_channels: u16) -> Result<Self> {
        crate::init();
        let input = format::input(path).with_context(|| format!("opening {}", path.display()))?;
        let stream = match stream {
            Some(i) => input.stream(i).context("no such stream")?,
            None => input.streams().best(media::Type::Audio).context("no audio stream")?,
        };
        if stream.parameters().medium() != media::Type::Audio {
            bail!("stream {} is not audio", stream.index());
        }
        let stream_index = stream.index();
        let time_base = crate::rational(stream.time_base());
        let start_pts = match stream.start_time() {
            sys::AV_NOPTS_VALUE => 0,
            t => t,
        };
        let offset = Time::from_seconds(stream_offset(&input, &stream));
        let start_pts = start_pts - offset.to_pts(time_base);
        let decoder = codec::context::Context::from_parameters(stream.parameters())?.decoder().audio()?;
        Ok(Self {
            input,
            stream_index,
            decoder,
            resampler: None,
            time_base,
            start_pts,
            out_rate,
            out_channels,
            frame: frame::Audio::empty(),
            sent_eof: false,
            // Read from the start: sound from before the first picture is
            // cut off, sound after it is preceded by silence.
            skip_until: (offset != Time::ZERO).then_some(Time::ZERO),
            speed: Rational::new(1, 1),
            late: (offset > Time::ZERO).then_some(offset),
            silence: None,
            after_silence: None,
        })
    }

    /// Play the source `speed` × as fast by resampling (pitch changes with
    /// speed, like a tape). Output stays at `out_rate`. Takes effect from the
    /// next [`Self::seek`]; returns whether it changed.
    pub fn set_speed(&mut self, speed: Rational) -> bool {
        if speed == self.speed || !speed.is_valid() {
            return false;
        }
        self.speed = speed;
        self.resampler = None;
        true
    }

    pub fn speed(&self) -> Rational {
        self.speed
    }

    pub fn out_rate(&self) -> u32 {
        self.out_rate
    }

    pub fn out_channels(&self) -> u16 {
        self.out_channels
    }

    /// Seek so the next chunk starts at `time` (sample-accurate). A first
    /// frame that starts just after `time` is preceded by silence up to it
    /// (at most 0.1 s; see `MAX_SEEK_GAP_SECONDS`).
    ///
    /// Where the sound starts later than the picture, silence fills the time
    /// until then.
    pub fn seek(&mut self, time: Time) -> Result<()> {
        let ts = self.late.map_or(time, |l| l.max(time)).to_pts(self.time_base) + self.start_pts;
        let ret = unsafe {
            sys::av_seek_frame(self.input.as_mut_ptr(), self.stream_index as i32, ts, sys::AVSEEK_FLAG_BACKWARD)
        };
        if ret < 0 {
            bail!("audio seek to {time} failed: {}", ffmpeg_next::Error::from(ret));
        }
        self.decoder.flush();
        // Resampler holds buffered samples from before the seek.
        self.resampler = None;
        self.sent_eof = false;
        self.skip_until = Some(time);
        self.silence = None;
        self.after_silence = None;
        Ok(())
    }

    /// Decode the next chunk. `Ok(None)` at end of stream.
    pub fn next_chunk(&mut self) -> Result<Option<AudioChunk>> {
        if let Some((left, at)) = self.silence.take() {
            // A second at a time: the sound can start hours into a file.
            let n = left.min(self.out_rate.max(1) as usize);
            if left > n {
                let step = Time::from_seconds(n as f64 / self.out_rate as f64 * self.speed.as_f64());
                self.silence = Some((left - n, at + step));
            }
            return Ok(Some(AudioChunk { time: at, samples: vec![0.0; n * self.out_channels as usize] }));
        }
        if let Some(chunk) = self.after_silence.take() {
            return Ok(Some(chunk));
        }
        loop {
            match self.decoder.receive_frame(&mut self.frame) {
                Ok(()) => {
                    if let Some(chunk) = self.convert()? {
                        if self.silence.is_some() {
                            self.after_silence = Some(chunk);
                            return self.next_chunk();
                        }
                        return Ok(Some(chunk));
                    }
                    continue;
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

    /// Resample the current frame. Returns `None` if it lies entirely before the seek target.
    fn convert(&mut self) -> Result<Option<AudioChunk>> {
        let pts = self.frame.timestamp().or(self.frame.pts()).unwrap_or(0);
        let mut time = Time::from_pts(pts - self.start_pts, self.time_base);

        // PCM sources (WAV etc.) decode frames with an *unspecified* channel
        // order, which the resampler rejects ("Input changed") against a
        // configured layout. Give them the default layout for their count.
        unsafe {
            let raw = self.frame.as_mut_ptr();
            if (*raw).ch_layout.order == sys::AVChannelOrder::AV_CHANNEL_ORDER_UNSPEC {
                let n = (*raw).ch_layout.nb_channels;
                sys::av_channel_layout_uninit(&mut (*raw).ch_layout);
                sys::av_channel_layout_default(&mut (*raw).ch_layout, n);
            }
        }
        let out_layout = ChannelLayout::default(self.out_channels as i32);
        // At speed s, the source's rate R is resampled as if it were R × s.
        let (in_rate, out_rate) = speed_rates(self.frame.rate(), self.out_rate, self.speed);
        if self.resampler.is_none() {
            let mut in_layout = self.frame.channel_layout();
            if in_layout.is_empty() {
                in_layout = ChannelLayout::default(self.frame.channels() as i32);
            }
            self.resampler = Some(resampling::Context::get(
                self.frame.format(),
                in_layout,
                in_rate,
                format::Sample::F32(format::sample::Type::Packed),
                out_layout,
                out_rate,
            )?);
        }
        // The resampler only reads the frame's rate as a check; label it with
        // the rate it was configured for.
        unsafe { (*self.frame.as_mut_ptr()).sample_rate = in_rate as i32 };
        let capacity = (self.frame.samples() as u64 * out_rate as u64 / in_rate.max(1) as u64) as usize + 64;
        let mut out = frame::Audio::new(format::Sample::F32(format::sample::Type::Packed), capacity, out_layout);
        self.resampler.as_mut().unwrap().run(&self.frame, &mut out)?;

        let ch = self.out_channels as usize;
        let n = out.samples() * ch;
        let data: &[f32] = bytemuck_cast(&out.data(0)[..n * 4]);
        let mut samples = data.to_vec();

        if let Some(target) = self.skip_until {
            let offset = ((target - time).as_seconds() * self.out_rate as f64 / self.speed.as_f64()).round();
            if offset >= 0.0 {
                let skip_frames = offset as usize;
                if skip_frames >= samples.len() / ch {
                    return Ok(None);
                }
                samples.drain(..skip_frames * ch);
                time = target;
            } else {
                let gap = (-offset) as usize;
                if gap <= (MAX_SEEK_GAP_SECONDS * self.out_rate as f64) as usize {
                    samples.splice(0..0, std::iter::repeat_n(0.0, gap * ch));
                    time = target;
                } else if self.late.is_some_and(|l| target < l) {
                    self.silence = Some((gap, target));
                }
            }
            self.skip_until = None;
        }
        Ok(Some(AudioChunk { time, samples }))
    }
}

/// Resampler rates that play a `source_rate` stream `speed` × as fast at
/// `out_rate`: the exact ratio `out_rate / (source_rate × speed)`, reduced so
/// both fit the resampler's `int` rates.
fn speed_rates(source_rate: u32, out_rate: u32, speed: Rational) -> (u32, u32) {
    if speed.num == speed.den {
        return (source_rate, out_rate);
    }
    let (mut a, mut b) = (source_rate as u64 * speed.num as u64, out_rate as u64 * speed.den as u64);
    let g = gcd(a, b);
    (a, b) = (a / g, b / g);
    // Still too large (odd rates and fine ratios): approximate, keeping the ratio.
    while a > i32::MAX as u64 || b > i32::MAX as u64 {
        (a, b) = (a.div_ceil(2), b.div_ceil(2));
    }
    // swresample needs a sensible minimum rate to build its filter.
    let scale = (8000u64).div_ceil(a.min(b)).max(1);
    ((a * scale).min(i32::MAX as u64) as u32, (b * scale).min(i32::MAX as u64) as u32)
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a.max(1) } else { gcd(b, a % b) }
}

fn bytemuck_cast(bytes: &[u8]) -> &[f32] {
    assert_eq!(bytes.as_ptr() as usize % std::mem::align_of::<f32>(), 0);
    // SAFETY: FFmpeg buffers are suitably aligned; length is a multiple of 4.
    unsafe { std::slice::from_raw_parts(bytes.as_ptr() as *const f32, bytes.len() / 4) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_rates_keep_the_ratio() {
        assert_eq!(speed_rates(48_000, 48_000, Rational::new(1, 1)), (48_000, 48_000));
        let ratio = |(a, b): (u32, u32)| b as f64 / a as f64;
        for (src, num, den) in [(48_000, 2, 1), (44_100, 1, 2), (48_000, 333, 1000), (96_000, 10, 1), (44_100, 1, 10)] {
            let r = speed_rates(src, 48_000, Rational::new(num, den));
            let exact = 48_000.0 / (src as f64 * num as f64 / den as f64);
            assert!((ratio(r) / exact - 1.0).abs() < 1e-9, "{src} × {num}/{den}: {r:?}");
            assert!(r.0 >= 8000 && r.1 >= 8000 && r.0 <= i32::MAX as u32 && r.1 <= i32::MAX as u32);
        }
    }
}

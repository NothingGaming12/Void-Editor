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
}

unsafe impl Send for AudioDecoder {}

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
            skip_until: None,
        })
    }

    pub fn out_rate(&self) -> u32 {
        self.out_rate
    }

    pub fn out_channels(&self) -> u16 {
        self.out_channels
    }

    /// Seek so the next chunk starts at `time` (sample-accurate).
    pub fn seek(&mut self, time: Time) -> Result<()> {
        let ts = time.to_pts(self.time_base) + self.start_pts;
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
        Ok(())
    }

    /// Decode the next chunk. `Ok(None)` at end of stream.
    pub fn next_chunk(&mut self) -> Result<Option<AudioChunk>> {
        loop {
            match self.decoder.receive_frame(&mut self.frame) {
                Ok(()) => {
                    if let Some(chunk) = self.convert()? {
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
        if self.resampler.is_none() {
            let mut in_layout = self.frame.channel_layout();
            if in_layout.is_empty() {
                in_layout = ChannelLayout::default(self.frame.channels() as i32);
            }
            self.resampler = Some(resampling::Context::get(
                self.frame.format(),
                in_layout,
                self.frame.rate(),
                format::Sample::F32(format::sample::Type::Packed),
                out_layout,
                self.out_rate,
            )?);
        }
        let capacity = self.frame.samples() * self.out_rate as usize / self.frame.rate().max(1) as usize + 64;
        let mut out = frame::Audio::new(format::Sample::F32(format::sample::Type::Packed), capacity, out_layout);
        self.resampler.as_mut().unwrap().run(&self.frame, &mut out)?;

        let ch = self.out_channels as usize;
        let n = out.samples() * ch;
        let data: &[f32] = bytemuck_cast(&out.data(0)[..n * 4]);
        let mut samples = data.to_vec();

        if let Some(target) = self.skip_until {
            let skip_frames = ((target - time).as_seconds() * self.out_rate as f64).round().max(0.0) as usize;
            if skip_frames >= samples.len() / ch {
                return Ok(None);
            }
            samples.drain(..skip_frames * ch);
            time = target.max(time);
            self.skip_until = None;
        }
        Ok(Some(AudioChunk { time, samples }))
    }
}

fn bytemuck_cast(bytes: &[u8]) -> &[f32] {
    assert_eq!(bytes.as_ptr() as usize % std::mem::align_of::<f32>(), 0);
    // SAFETY: FFmpeg buffers are suitably aligned; length is a multiple of 4.
    unsafe { std::slice::from_raw_parts(bytes.as_ptr() as *const f32, bytes.len() / 4) }
}

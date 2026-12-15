//! `void-bench decode-compare <files...> [--seconds N] [--count N]`: the
//! platform's hardware decoder against the software one on the same file,
//! frame by frame.
//!
//! Checks what playback relies on: the same frames in the same order with
//! the same timestamps (sequential decode over `--seconds`, 0 = the whole
//! file, where both must also end on the same frame), frame-accurate seeks to
//! `--count` spread-out times in shuffled order, a backwards walk one frame
//! at a time (reverse playback and the scrub path), and the same colour tags.
//! Pixels are compared as 8-bit Y'CbCr values (NV12 and planar layouts alike)
//! and reported as the maximum and mean absolute error per plane.

use anyhow::{Result, bail};
use std::path::Path;
use std::time::{Duration, Instant};
use void_core::{PixelLayout, Time};
use void_media::{HwAccel, VideoDecoder, VideoFrame};

/// Per-plane error totals.
#[derive(Default)]
struct Error {
    max: [u8; 3],
    sum: [u64; 3],
    samples: [u64; 3],
    frames: u64,
    /// Frames that differ in any sample.
    differing: u64,
}

impl Error {
    fn add(&mut self, a: &VideoFrame, b: &VideoFrame) -> Result<()> {
        if (a.width, a.height) != (b.width, b.height) {
            bail!("frame sizes differ: {}x{} vs {}x{}", a.width, a.height, b.width, b.height);
        }
        let (pa, pb) = (planes(a)?, planes(b)?);
        let mut differs = false;
        for i in 0..3 {
            for (x, y) in pa[i].iter().zip(&pb[i]) {
                let d = x.abs_diff(*y);
                self.max[i] = self.max[i].max(d);
                self.sum[i] += d as u64;
                differs |= d != 0;
            }
            self.samples[i] += pa[i].len() as u64;
        }
        self.frames += 1;
        self.differing += differs as u64;
        Ok(())
    }

    fn report(&self, what: &str) {
        let mean = |i: usize| self.sum[i] as f64 / self.samples[i].max(1) as f64;
        println!(
            "  {what}: {} frames, {} differ; max error Y {} U {} V {}, mean Y {:.4} U {:.4} V {:.4}",
            self.frames,
            self.differing,
            self.max[0],
            self.max[1],
            self.max[2],
            mean(0),
            mean(1),
            mean(2)
        );
    }
}

/// Tightly packed Y, U and V planes (4:2:0) of an NV12 or planar frame.
fn planes(f: &VideoFrame) -> Result<[Vec<u8>; 3]> {
    let (w, h) = (f.width as usize, f.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let rows = |(data, stride): &(Vec<u8>, usize), width: usize, height: usize| -> Vec<u8> {
        (0..height).flat_map(|y| data[y * stride..y * stride + width].iter().copied()).collect()
    };
    Ok(match f.layout {
        PixelLayout::Yuv420p => [rows(&f.planes[0], w, h), rows(&f.planes[1], cw, ch), rows(&f.planes[2], cw, ch)],
        PixelLayout::Nv12 => {
            let uv = rows(&f.planes[1], cw * 2, ch);
            let u = uv.iter().step_by(2).copied().collect();
            let v = uv.iter().skip(1).step_by(2).copied().collect();
            [rows(&f.planes[0], w, h), u, v]
        }
        PixelLayout::Rgba => bail!("RGBA frame: not a video decode"),
    })
}

pub fn run(file: &Path, seconds: f64, count: usize) -> Result<()> {
    let hw_accel = HwAccel::platform_default();
    let mut hw = VideoDecoder::open(file, hw_accel)?;
    let mut sw = VideoDecoder::open(file, HwAccel::Software)?;
    println!(
        "  {}x{} @ {} fps; hardware side: {} (asked for {hw_accel:?}); software side: {}",
        sw.width(),
        sw.height(),
        sw.frame_rate(),
        hw.decoder_label(),
        sw.decoder_label()
    );
    if hw.accel() == HwAccel::Software {
        println!("  (the hardware decoder isn't used for this file: both sides decode in software)");
    }
    let duration = void_media::probe(file)?.duration;
    let limit = if seconds > 0.0 { Time::from_seconds(seconds).min(duration) } else { duration };

    // Sequential decode.
    let mut err = Error::default();
    let (mut t_hw, mut t_sw) = (Duration::ZERO, Duration::ZERO);
    let mut colour_mismatch = 0;
    let mut first_hw_accel_change = None;
    loop {
        let t = Instant::now();
        let a = hw.next_frame()?.map(|f| hw.take_frame(f)).transpose()?;
        t_hw += t.elapsed();
        let t = Instant::now();
        let b = sw.next_frame()?.map(|f| sw.take_frame(f)).transpose()?;
        t_sw += t.elapsed();
        if first_hw_accel_change.is_none() && hw.accel() == HwAccel::Software && hw_accel != HwAccel::Software {
            first_hw_accel_change = Some(err.frames);
        }
        match (a, b) {
            (None, None) => break,
            (Some(a), Some(b)) => {
                if a.time != b.time {
                    bail!("frame {}: hardware time {} vs software {}", err.frames, a.time, b.time);
                }
                if a.color != b.color {
                    colour_mismatch += 1;
                    if colour_mismatch == 1 {
                        println!("  colour tags differ: hardware {:?}, software {:?}", a.color, b.color);
                    }
                }
                err.add(&a, &b)?;
                if a.time >= limit && seconds > 0.0 {
                    break;
                }
            }
            (a, _) => bail!(
                "frame {}: the {} decoder ended first",
                err.frames,
                if a.is_none() { "hardware" } else { "software" }
            ),
        }
    }
    let fps = |t: Duration| err.frames as f64 / t.as_secs_f64().max(1e-9);
    err.report(&format!("sequential ({:.1} s)", limit.as_seconds()));
    println!(
        "  decode+download speed: hardware {:.0} fps, software {:.0} fps; timestamps equal; colour tags differ on {colour_mismatch} frames",
        fps(t_hw),
        fps(t_sw)
    );
    if let Some(n) = first_hw_accel_change {
        println!("  the hardware decoder switched to software after {n} frames");
    }

    // Frame-accurate seeks in shuffled order.
    let mut err = Error::default();
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let span = duration.0.max(1);
    for _ in 0..count {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let at = Time((state % span as u64) as i64);
        compare_seek(&mut hw, &mut sw, at, &mut err)?;
    }
    err.report(&format!("{count} seeks (seek_exact)"));

    // Backwards, one frame at a time (reverse playback / scrubbing back).
    let mut err = Error::default();
    let step = sw.frame_duration();
    let mut at = Time((duration.0 / 2).max(0));
    for _ in 0..30 {
        compare_seek(&mut hw, &mut sw, at, &mut err)?;
        at = Time((at.0 - step.0).max(0));
    }
    err.report("30 frames backwards (seek_exact)");
    Ok(())
}

fn compare_seek(hw: &mut VideoDecoder, sw: &mut VideoDecoder, at: Time, err: &mut Error) -> Result<()> {
    let a = hw.seek_exact(at)?.map(|f| hw.take_frame(f)).transpose()?;
    let b = sw.seek_exact(at)?.map(|f| sw.take_frame(f)).transpose()?;
    match (a, b) {
        (None, None) => Ok(()),
        (Some(a), Some(b)) if a.time == b.time => err.add(&a, &b),
        (Some(a), Some(b)) => bail!("seek to {at}: hardware frame at {} vs software {}", a.time, b.time),
        _ => bail!("seek to {at}: one decoder found no frame"),
    }
}

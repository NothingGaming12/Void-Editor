//! Mixing math: gains, fades, mute/solo, level metering.
//!
//! Pure functions on interleaved f32 buffers, with no device or decoder, so the
//! realtime mixer and offline export (Phase 6) share exactly the same code and
//! it's unit-testable.

/// Volumes at or below this are treated as silence (matches the UI's range).
pub const SILENCE_DB: f32 = -60.0;

/// dB → linear amplitude (`SILENCE_DB` and below → 0).
pub fn db_to_gain(db: f32) -> f32 {
    if db <= SILENCE_DB { 0.0 } else { 10f32.powf(db / 20.0) }
}

/// Linear amplitude → dBFS (0 → `-inf`).
pub fn gain_to_db(g: f32) -> f32 {
    if g <= 0.0 { f32::NEG_INFINITY } else { 20.0 * g.log10() }
}

/// Per-clip gain over time: constant gain with fade-in/out, in frames.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ClipEnvelope {
    pub gain: f32,
    pub fade_in: u64,
    pub fade_out: u64,
    /// Clip length in frames.
    pub len: u64,
}

impl ClipEnvelope {
    /// Fades use a sine (equal-power) curve: smooth at both ends, and two
    /// overlapping fades keep constant loudness.
    pub fn at(&self, frame: u64) -> f32 {
        let mut g = self.gain;
        if frame < self.fade_in {
            g *= fade_curve(frame as f32 / self.fade_in as f32);
        }
        let from_end = self.len.saturating_sub(frame);
        if from_end < self.fade_out {
            g *= fade_curve(from_end as f32 / self.fade_out as f32);
        }
        g
    }

    /// True if frames `[first, first + n)` all have the plain clip gain.
    fn flat(&self, first: u64, n: u64) -> bool {
        first >= self.fade_in && first + n + self.fade_out <= self.len
    }
}

fn fade_curve(t: f32) -> f32 {
    (t.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2).sin()
}

/// Add `src` × envelope × `track_gain` into `out`. `first_frame` is the clip
/// frame `src[0]` corresponds to.
pub fn mix_clip(out: &mut [f32], src: &[f32], channels: usize, env: &ClipEnvelope, first_frame: u64, track_gain: f32) {
    let frames = (src.len() / channels).min(out.len() / channels);
    if env.flat(first_frame, frames as u64) {
        let g = env.gain * track_gain;
        if g == 0.0 {
            return;
        }
        for (o, s) in out[..frames * channels].iter_mut().zip(&src[..frames * channels]) {
            *o += s * g;
        }
        return;
    }
    for f in 0..frames {
        let g = env.at(first_frame + f as u64) * track_gain;
        for c in 0..channels {
            out[f * channels + c] += src[f * channels + c] * g;
        }
    }
}

/// Which tracks are heard: not muted, and soloed if any track is soloed.
pub fn audible(tracks: &[(bool, bool)]) -> Vec<bool> {
    let any_solo = tracks.iter().any(|&(_, solo)| solo);
    tracks.iter().map(|&(mute, solo)| !mute && (!any_solo || solo)).collect()
}

/// Peak level per channel (linear) of an interleaved stereo buffer.
pub fn peaks(buf: &[f32]) -> [f32; 2] {
    let mut p = [0f32; 2];
    for [l, r] in buf.as_chunks::<2>().0 {
        p[0] = p[0].max(l.abs());
        p[1] = p[1].max(r.abs());
    }
    p
}

/// Clamp to [-1, 1]. Returns true if anything clipped (shown as the meter's clip light).
pub fn clip_to_unit(buf: &mut [f32]) -> bool {
    let mut clipped = false;
    for s in buf {
        if s.abs() > 1.0 {
            clipped = true;
            *s = s.clamp(-1.0, 1.0);
        }
    }
    clipped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_conversions() {
        assert!((db_to_gain(0.0) - 1.0).abs() < 1e-6);
        assert!((db_to_gain(-6.0) - 0.501).abs() < 1e-3);
        assert_eq!(db_to_gain(-60.0), 0.0);
        assert!((gain_to_db(0.5) + 6.02).abs() < 0.01);
    }

    #[test]
    fn envelope_fades() {
        let env = ClipEnvelope { gain: 1.0, fade_in: 100, fade_out: 100, len: 1000 };
        assert_eq!(env.at(0), 0.0);
        assert!((env.at(50) - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3, "equal-power midpoint");
        assert_eq!(env.at(500), 1.0);
        assert!(env.at(999) < 0.02);
        // Fade-out mirrors fade-in.
        assert!((env.at(950) - env.at(50)).abs() < 1e-3);
    }

    #[test]
    fn mix_applies_clip_and_track_gain() {
        let src = vec![0.5f32; 20]; // 10 stereo frames
        let mut out = vec![0.1f32; 20];
        let env = ClipEnvelope { gain: db_to_gain(-6.0), fade_in: 0, fade_out: 0, len: 10 };
        mix_clip(&mut out, &src, 2, &env, 0, 0.5);
        assert!((out[0] - (0.1 + 0.5 * 0.501 * 0.5)).abs() < 1e-3);
        // With a fade, the first frame is silent and later frames ramp up.
        let mut out = vec![0f32; 20];
        let env = ClipEnvelope { gain: 1.0, fade_in: 10, fade_out: 0, len: 10 };
        mix_clip(&mut out, &src, 2, &env, 0, 1.0);
        assert_eq!(out[0], 0.0);
        assert!(out[18] > out[2]);
    }

    #[test]
    fn solo_and_mute() {
        assert_eq!(audible(&[(false, false), (true, false)]), vec![true, false]);
        assert_eq!(audible(&[(false, true), (false, false)]), vec![true, false], "solo silences others");
        assert_eq!(audible(&[(true, true), (false, false)]), vec![false, false], "mute wins on the soloed track");
    }

    #[test]
    fn metering_and_clipping() {
        let mut buf = vec![0.2, -0.9, 1.5, 0.1];
        assert_eq!(peaks(&buf), [1.5, 0.9]);
        assert!(clip_to_unit(&mut buf));
        assert_eq!(buf[2], 1.0);
        assert!(!clip_to_unit(&mut buf));
    }
}

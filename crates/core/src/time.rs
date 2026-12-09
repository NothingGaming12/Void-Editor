//! Exact timeline time.
//!
//! All timeline positions are integer *flicks* (1/705_600_000 s). A flick divides
//! evenly into every common frame rate (24, 25, 30, 48, 50, 60, 90, 120, 144...)
//! and audio rate (44.1/48/96 kHz), so positions never drift over long timelines.

use std::fmt;
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

/// Ticks per second (flicks).
pub const TICKS_PER_SECOND: i64 = 705_600_000;

/// A rational number, used for frame rates (e.g. 60/1) and stream time bases (e.g. 1/90000).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Rational {
    pub num: i64,
    pub den: i64,
}

impl Rational {
    pub const fn new(num: i64, den: i64) -> Self {
        Self { num, den }
    }

    pub fn as_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    pub fn is_valid(self) -> bool {
        self.num > 0 && self.den > 0
    }

    /// Valid and a plausible frame rate (1 to 1000 fps).
    pub fn is_sane_fps(self) -> bool {
        self.is_valid() && self.num <= 1_000_000_000 && self.den <= 1_000_000 && {
            let f = self.as_f64();
            (1.0..=1000.0).contains(&f)
        }
    }
}

/// Common video frame rates, NTSC (x000/1001) ones included. Every one of
/// them divides a second into a whole number of flicks.
pub const STANDARD_FRAME_RATES: [Rational; 18] = [
    Rational::new(24000, 1001),
    Rational::new(24, 1),
    Rational::new(25, 1),
    Rational::new(30000, 1001),
    Rational::new(30, 1),
    Rational::new(48, 1),
    Rational::new(50, 1),
    Rational::new(60000, 1001),
    Rational::new(60, 1),
    Rational::new(72, 1),
    Rational::new(90, 1),
    Rational::new(100, 1),
    Rational::new(120000, 1001),
    Rational::new(120, 1),
    Rational::new(144, 1),
    Rational::new(165, 1),
    Rational::new(180, 1),
    Rational::new(240, 1),
];

impl Rational {
    /// The standard frame rate ([`STANDARD_FRAME_RATES`]) closest to `fps`,
    /// if one is within `tolerance` (relative: 0.01 = 1 %).
    pub fn nearest_standard(fps: f64, tolerance: f64) -> Option<Rational> {
        STANDARD_FRAME_RATES
            .into_iter()
            .map(|r| (r, (r.as_f64() - fps).abs() / fps))
            .filter(|(_, d)| d.is_finite() && *d <= tolerance)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(r, _)| r)
    }

    /// A frame rate for a measured `fps`: the standard one within 0.5 %,
    /// else `fps` to a thousandth (`None` unless it is a sane rate).
    pub fn from_measured_fps(fps: f64) -> Option<Rational> {
        let r = Rational::nearest_standard(fps, 0.005)
            .unwrap_or_else(|| Rational::new((fps * 1000.0).round() as i64, 1000).reduced());
        r.is_sane_fps().then_some(r)
    }

    /// In lowest terms.
    pub fn reduced(self) -> Rational {
        fn gcd(a: i64, b: i64) -> i64 {
            if b == 0 { a.abs() } else { gcd(b, a % b) }
        }
        match gcd(self.num, self.den) {
            0 => self,
            g => Rational::new(self.num / g, self.den / g),
        }
    }

    /// Whole frames per second (no 1001 denominator).
    pub fn is_whole(self) -> bool {
        self.den != 0 && self.num % self.den == 0
    }
}

impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == 1 { write!(f, "{}", self.num) } else { write!(f, "{}/{}", self.num, self.den) }
    }
}

/// A point or duration on the timeline, in flicks.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Time(pub i64);

impl Time {
    pub const ZERO: Time = Time(0);

    /// Largest time a loaded file may hold (1000 hours). Loading clamps every
    /// time to ±`MAX`, so sums of a few of them can't overflow an `i64`.
    pub const MAX: Time = Time(1000 * 3600 * TICKS_PER_SECOND);

    /// Seconds to time. Saturates at the `i64` range; NaN is 0.
    pub fn from_seconds(s: f64) -> Self {
        Time((s * TICKS_PER_SECOND as f64).round() as i64)
    }

    /// Clamp into ±[`Time::MAX`] (a value from a file).
    pub fn bounded(self) -> Time {
        Time(self.0.clamp(-Self::MAX.0, Self::MAX.0))
    }

    pub fn as_seconds(self) -> f64 {
        self.0 as f64 / TICKS_PER_SECOND as f64
    }

    /// Start time of frame `frame` at frame rate `fps`.
    pub fn from_frame(frame: i64, fps: Rational) -> Self {
        Time(mul_div(frame, fps.den as i128 * TICKS_PER_SECOND as i128, fps.num as i128))
    }

    /// Index of the frame displayed at this time (floor).
    pub fn to_frame(self, fps: Rational) -> i64 {
        mul_div(self.0, fps.num as i128, fps.den as i128 * TICKS_PER_SECOND as i128)
    }

    /// Convert a stream timestamp in `time_base` units to timeline time.
    pub fn from_pts(pts: i64, time_base: Rational) -> Self {
        Time(mul_div(pts, time_base.num as i128 * TICKS_PER_SECOND as i128, time_base.den as i128))
    }

    /// Convert to a stream timestamp in `time_base` units (floor).
    pub fn to_pts(self, time_base: Rational) -> i64 {
        mul_div(self.0, time_base.den as i128, time_base.num as i128 * TICKS_PER_SECOND as i128)
    }
}

/// `a * b / c` with a 128-bit intermediate, rounding toward negative
/// infinity. Saturates at the `i64` range; a zero `c` (a bad frame rate or
/// time base from a file) gives 0 instead of panicking.
pub(crate) fn mul_div(a: i64, b: i128, c: i128) -> i64 {
    if c == 0 {
        return 0;
    }
    saturate((a as i128).saturating_mul(b).div_euclid(c))
}

/// An `i128` as an `i64`, saturating.
pub(crate) fn saturate(x: i128) -> i64 {
    x.clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

impl Add for Time {
    type Output = Time;
    fn add(self, rhs: Time) -> Time {
        Time(self.0.saturating_add(rhs.0))
    }
}

impl Sub for Time {
    type Output = Time;
    fn sub(self, rhs: Time) -> Time {
        Time(self.0.saturating_sub(rhs.0))
    }
}

impl AddAssign for Time {
    fn add_assign(&mut self, rhs: Time) {
        self.0 = self.0.saturating_add(rhs.0);
    }
}

impl SubAssign for Time {
    fn sub_assign(&mut self, rhs: Time) {
        self.0 = self.0.saturating_sub(rhs.0);
    }
}

impl Neg for Time {
    type Output = Time;
    fn neg(self) -> Time {
        Time(self.0.saturating_neg())
    }
}

impl fmt::Display for Time {
    /// Formats as `h:mm:ss.mmm`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let ms = (self.0.unsigned_abs() as u128 * 1000 / TICKS_PER_SECOND as u128) as u64;
        let (h, m, s, ms) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
        write!(f, "{sign}{h}:{m:02}:{s:02}.{ms:03}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FPS60: Rational = Rational::new(60, 1);
    const NTSC: Rational = Rational::new(30000, 1001);

    #[test]
    fn frames_round_trip_exactly() {
        for fps in [FPS60, Rational::new(120, 1), Rational::new(24, 1), Rational::new(25, 1)] {
            for frame in [0, 1, 59, 60, 431_999, 863_999] {
                assert_eq!(Time::from_frame(frame, fps).to_frame(fps), frame);
            }
        }
    }

    #[test]
    fn ntsc_round_trips() {
        for frame in [0, 1, 29, 30, 107_892] {
            assert_eq!(Time::from_frame(frame, NTSC).to_frame(NTSC), frame);
        }
    }

    #[test]
    fn two_hours_at_60fps_is_exact() {
        let t = Time::from_frame(2 * 3600 * 60, FPS60);
        assert_eq!(t, Time(2 * 3600 * TICKS_PER_SECOND));
    }

    #[test]
    fn pts_conversion() {
        let tb = Rational::new(1, 90_000);
        assert_eq!(Time::from_pts(90_000, tb), Time(TICKS_PER_SECOND));
        assert_eq!(Time::from_pts(1500, tb).to_frame(FPS60), 1);
        assert_eq!(Time::from_frame(1, FPS60).to_pts(tb), 1500);
    }

    #[test]
    fn negative_floors() {
        assert_eq!(Time(-1).to_frame(FPS60), -1);
    }

    #[test]
    fn display() {
        assert_eq!(Time::from_seconds(3723.5).to_string(), "1:02:03.500");
    }

    #[test]
    fn extreme_values_saturate_instead_of_overflowing() {
        let max = Time(i64::MAX);
        assert_eq!(max + Time(1), max);
        assert_eq!(Time(i64::MIN) - Time(1), Time(i64::MIN));
        assert_eq!(-Time(i64::MIN), max);
        let mut t = max;
        t += max;
        assert_eq!(t, max);
        t = Time(i64::MIN);
        t -= max;
        assert_eq!(t, Time(i64::MIN));
        assert_eq!(Time::from_seconds(f64::INFINITY), max);
        assert_eq!(Time::from_seconds(f64::NAN), Time::ZERO);
        assert_eq!(Time::from_frame(i64::MAX, FPS60), max);
        assert_eq!(Time(i64::MIN).to_string().chars().next(), Some('-'));
    }

    #[test]
    fn bad_rates_do_not_divide_by_zero() {
        let zero = Rational::new(0, 0);
        assert_eq!(Time(TICKS_PER_SECOND).to_frame(Rational::new(60, 0)), 0);
        assert_eq!(Time::from_frame(5, zero), Time::ZERO);
        assert_eq!(Time::from_pts(5, Rational::new(1, 0)), Time::ZERO);
        assert_eq!(Time(5).to_pts(zero), 0);
        let huge = Rational::new(i64::MAX, i64::MAX);
        let _ = Time::from_frame(i64::MAX, huge);
        let _ = Time(i64::MAX).to_frame(huge);
    }

    #[test]
    fn sane_fps() {
        assert!(FPS60.is_sane_fps() && NTSC.is_sane_fps());
        for bad in [Rational::new(0, 1), Rational::new(60, 0), Rational::new(-60, 1), Rational::new(60, -1)] {
            assert!(!bad.is_sane_fps(), "{bad:?}");
        }
        assert!(!Rational::new(1, 2).is_sane_fps(), "under 1 fps");
        assert!(!Rational::new(100_000, 1).is_sane_fps(), "over 1000 fps");
        assert!(!Rational::new(i64::MAX, 1).is_sane_fps());
    }
}

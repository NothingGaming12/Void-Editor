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

    pub fn from_seconds(s: f64) -> Self {
        Time((s * TICKS_PER_SECOND as f64).round() as i64)
    }

    pub fn as_seconds(self) -> f64 {
        self.0 as f64 / TICKS_PER_SECOND as f64
    }

    /// Start time of frame `frame` at frame rate `fps`.
    pub fn from_frame(frame: i64, fps: Rational) -> Self {
        Time(mul_div(frame, fps.den * TICKS_PER_SECOND, fps.num))
    }

    /// Index of the frame displayed at this time (floor).
    pub fn to_frame(self, fps: Rational) -> i64 {
        mul_div(self.0, fps.num, fps.den * TICKS_PER_SECOND)
    }

    /// Convert a stream timestamp in `time_base` units to timeline time.
    pub fn from_pts(pts: i64, time_base: Rational) -> Self {
        Time(mul_div(pts, time_base.num * TICKS_PER_SECOND, time_base.den))
    }

    /// Convert to a stream timestamp in `time_base` units (floor).
    pub fn to_pts(self, time_base: Rational) -> i64 {
        mul_div(self.0, time_base.den, time_base.num * TICKS_PER_SECOND)
    }
}

/// `a * b / c` with a 128-bit intermediate, rounding toward negative infinity.
fn mul_div(a: i64, b: i64, c: i64) -> i64 {
    (a as i128 * b as i128).div_euclid(c as i128) as i64
}

impl Add for Time {
    type Output = Time;
    fn add(self, rhs: Time) -> Time {
        Time(self.0 + rhs.0)
    }
}

impl Sub for Time {
    type Output = Time;
    fn sub(self, rhs: Time) -> Time {
        Time(self.0 - rhs.0)
    }
}

impl AddAssign for Time {
    fn add_assign(&mut self, rhs: Time) {
        self.0 += rhs.0;
    }
}

impl SubAssign for Time {
    fn sub_assign(&mut self, rhs: Time) {
        self.0 -= rhs.0;
    }
}

impl Neg for Time {
    type Output = Time;
    fn neg(self) -> Time {
        Time(-self.0)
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
}

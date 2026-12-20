//! What the export progress view shows: a percentage that only ever goes
//! up, and a smoothed estimate of the time left.
//!
//! The engine reports where an export is ([`ExportProgress`]); this turns
//! that into one overall fraction, keeps the shown value monotonic, and
//! measures throughput (fraction per second) with an exponential moving
//! average, so the estimate does not jump with every slow or fast frame.
//! Pure logic on a caller-supplied clock (seconds, e.g. `egui::InputState::time`),
//! so it is unit-tested without an export or a window. No frame counts are
//! ever shown.

use void_engine::export::{ExportProgress, Phase};

/// Seconds of measurement before an estimate is shown ("Calculating…" until then).
pub const CALCULATING_SECS: f64 = 2.0;
/// Shortest gap between two throughput samples, in seconds (shorter gaps
/// only measure how frames happen to land in UI frames).
const SAMPLE_SECS: f64 = 0.25;
/// Time constant of the throughput average, in seconds: an older sample's
/// weight falls to 1/e after this long.
const SMOOTH_SECS: f64 = 4.0;

/// The overall fraction (0..=1) of an export from the engine's progress:
/// preparing 0, the audio mix the first 5 % (all of it for an audio-only
/// export), the video frames the rest, the end of the file 100 %.
///
/// Unlike [`ExportProgress::fraction`] (which stops the video phase at
/// 98 % and finishing at 99 %), the video phase runs to 100 %, so the
/// percentage shown while the file is being finished is 100.
pub fn overall_fraction(p: &ExportProgress) -> f32 {
    let f = match p.phase {
        Phase::Preparing => 0.0,
        Phase::Audio if p.audio_only => p.audio_done,
        Phase::Audio => 0.02,
        Phase::Video => 0.05 + 0.95 * (p.frames_done as f64 / p.frames_total.max(1) as f64) as f32,
        Phase::Finishing | Phase::Done => 1.0,
        Phase::Cancelled | Phase::Failed(_) => 0.0,
    };
    if f.is_finite() { f.clamp(0.0, 1.0) } else { 0.0 }
}

/// The line under the bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Remaining {
    /// Not enough data yet for a sensible number.
    Calculating,
    /// About this many seconds left.
    Seconds(f64),
    /// At 100 %: the file is being finished.
    Finishing,
}

impl Remaining {
    /// "Calculating…", "About 3 min left", "Finishing…".
    pub fn label(self) -> String {
        match self {
            Remaining::Calculating => "Calculating…".to_string(),
            Remaining::Seconds(s) => format_left(s),
            Remaining::Finishing => "Finishing…".to_string(),
        }
    }
}

/// "About 45 s left", "About 3 min left", "About 1 h 20 min left".
///
/// Seconds round up to the next 5 (an estimate never claims more precision
/// than it has, and never says 0 while work is left); minutes and hours
/// round to the nearest minute.
pub fn format_left(seconds: f64) -> String {
    let s = if seconds.is_finite() { seconds.max(0.0) } else { 0.0 };
    if s < 59.5 {
        let five = ((s / 5.0).ceil() as u64 * 5).max(5);
        if five < 60 {
            return format!("About {five} s left");
        }
    }
    let minutes = (s / 60.0).round().max(1.0) as u64;
    if minutes < 60 {
        format!("About {minutes} min left")
    } else if minutes.is_multiple_of(60) {
        format!("About {} h left", minutes / 60)
    } else {
        format!("About {} h {} min left", minutes / 60, minutes % 60)
    }
}

/// The shown state of one export: monotonic fraction and smoothed throughput.
#[derive(Clone, Debug, Default)]
pub struct ProgressView {
    /// The highest fraction seen so far (what is shown).
    shown: f32,
    /// When measuring began: the first update with work under way.
    measure_start: Option<(f64, f32)>,
    /// The last throughput sample: time and fraction.
    last: Option<(f64, f32)>,
    /// Smoothed throughput, fraction per second.
    rate: Option<f64>,
    /// The fraction has reached 1: only the end of the file is left.
    finishing: bool,
}

impl ProgressView {
    /// Feed the fraction (from [`overall_fraction`]) at `now` seconds.
    pub fn update(&mut self, now: f64, fraction: f32) {
        let f = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { 0.0 };
        if f > self.shown {
            self.shown = f;
        }
        if self.shown >= 1.0 {
            self.finishing = true;
            return;
        }
        // Throughput is measured on the shown (monotonic) value, from the
        // first moment work is under way (preparing is not counted).
        let f = self.shown;
        if f <= 0.0 {
            return;
        }
        let Some((t0, f0)) = self.measure_start else {
            self.measure_start = Some((now, f));
            self.last = Some((now, f));
            return;
        };
        let Some((lt, lf)) = self.last else { return };
        let dt = now - lt;
        if dt < SAMPLE_SECS {
            return;
        }
        let sample = (f - lf) as f64 / dt;
        self.rate = Some(match self.rate {
            // The first estimate: the average since measuring began.
            None => (f - f0) as f64 / (now - t0).max(1e-6),
            Some(r) => r + (1.0 - (-dt / SMOOTH_SECS).exp()) * (sample - r),
        });
        self.last = Some((now, f));
    }

    /// The fraction to show, 0..=1, never lower than an earlier one.
    pub fn fraction(&self) -> f32 {
        self.shown
    }

    /// The whole percentage to show, 0..=100 (100 only once all the work but
    /// the end of the file is done).
    pub fn percent(&self) -> u32 {
        if self.finishing { 100 } else { ((self.shown * 100.0).floor() as u32).min(99) }
    }

    /// The line under the bar at `now` seconds.
    pub fn remaining(&self, now: f64) -> Remaining {
        if self.finishing {
            return Remaining::Finishing;
        }
        let measured = self.measure_start.map_or(0.0, |(t0, _)| now - t0);
        match self.rate {
            Some(r) if r > 1e-9 && measured >= CALCULATING_SECS => Remaining::Seconds((1.0 - self.shown as f64) / r),
            _ => Remaining::Calculating,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn progress(phase: Phase, done: u64, total: u64) -> ExportProgress {
        ExportProgress {
            phase,
            frames_done: done,
            frames_total: total,
            encoder: String::new(),
            started: Instant::now(),
            video_started: None,
            audio_only: false,
            audio_done: 0.0,
            reversing: None,
            fit: None,
        }
    }

    #[test]
    fn the_overall_fraction_runs_from_preparing_to_a_full_bar_while_finishing() {
        assert_eq!(overall_fraction(&progress(Phase::Preparing, 0, 100)), 0.0);
        assert_eq!(overall_fraction(&progress(Phase::Audio, 0, 100)), 0.02);
        assert_eq!(overall_fraction(&progress(Phase::Video, 0, 100)), 0.05);
        assert!((overall_fraction(&progress(Phase::Video, 50, 100)) - 0.525).abs() < 1e-6);
        assert_eq!(overall_fraction(&progress(Phase::Video, 100, 100)), 1.0);
        assert_eq!(overall_fraction(&progress(Phase::Finishing, 100, 100)), 1.0);
        let mut audio = progress(Phase::Audio, 0, 0);
        audio.audio_only = true;
        audio.audio_done = 0.4;
        assert!((overall_fraction(&audio) - 0.4).abs() < 1e-6);
    }

    #[test]
    fn a_zero_length_export_never_divides_by_zero_or_overflows() {
        assert_eq!(overall_fraction(&progress(Phase::Video, 0, 0)), 0.05);
        // More frames than expected (a rounding at the end) still stops at 100 %.
        assert_eq!(overall_fraction(&progress(Phase::Video, 10, 0)), 1.0);
        let mut v = ProgressView::default();
        v.update(0.0, 0.0);
        v.update(0.0, 0.0);
        assert_eq!(v.percent(), 0);
        assert_eq!(v.remaining(10.0), Remaining::Calculating);
        v.update(0.0, 1.0); // done at once, no time passed
        assert_eq!(v.percent(), 100);
        assert_eq!(v.remaining(0.0), Remaining::Finishing);
        let mut bad = ProgressView::default();
        bad.update(1.0, f32::NAN);
        bad.update(2.0, f32::INFINITY);
        assert_eq!(bad.percent(), 0);
    }

    #[test]
    fn the_percentage_never_goes_backwards_or_past_100() {
        let mut v = ProgressView::default();
        let mut last = 0;
        for (i, f) in [0.0, 0.1, 0.3, 0.2, 0.05, 0.31, 0.6, 0.0, 0.99, 0.5, 1.4, 0.2].into_iter().enumerate() {
            v.update(i as f64, f);
            assert!(v.percent() >= last, "went back at sample {i}");
            assert!(v.percent() <= 100);
            assert!(v.fraction() <= 1.0);
            last = v.percent();
        }
        assert_eq!(v.percent(), 100);
        // 99.9 % shows 99: 100 means only the end of the file is left.
        let mut almost = ProgressView::default();
        almost.update(0.0, 0.999);
        assert_eq!(almost.percent(), 99);
    }

    #[test]
    fn calculating_until_there_is_enough_data() {
        let mut v = ProgressView::default();
        v.update(0.0, 0.0);
        v.update(5.0, 0.0); // preparing does not count
        assert_eq!(v.remaining(5.0), Remaining::Calculating);
        // 1 % per second from t = 5.
        for i in 0..=8 {
            let t = 5.0 + i as f64 * 0.25;
            v.update(t, 0.01 * (t - 5.0) as f32 + 0.05);
            if t - 5.0 < CALCULATING_SECS {
                assert_eq!(v.remaining(t), Remaining::Calculating, "at {t}");
            }
        }
        let Remaining::Seconds(s) = v.remaining(7.0) else { panic!("no estimate after 2 s") };
        // 0.07 done at 1 %/s: 93 s left.
        assert!((s - 93.0).abs() < 1.0, "{s}");
    }

    #[test]
    fn the_estimate_is_smoothed_against_a_burst() {
        let mut v = ProgressView::default();
        let mut t = 0.0;
        let mut f = 0.0f32;
        // Steady 1 %/s for 20 s.
        while t < 20.0 {
            v.update(t, f);
            t += 0.5;
            f += 0.005;
        }
        let Remaining::Seconds(before) = v.remaining(t) else { panic!() };
        // One half-second burst at three times the speed.
        f += 0.015;
        v.update(t, f);
        let Remaining::Seconds(after) = v.remaining(t) else { panic!() };
        // The raw rate would cut the estimate by about two thirds; the average moves it far less.
        let drop = (before - after) / before;
        assert!(drop > 0.0 && drop < 0.35, "estimate moved {:.0} %", drop * 100.0);
        // And it settles back towards the steady rate.
        for _ in 0..40 {
            t += 0.5;
            f += 0.005;
            v.update(t, f);
        }
        let Remaining::Seconds(settled) = v.remaining(t) else { panic!() };
        let steady = (1.0 - f as f64) / 0.01;
        assert!((settled - steady).abs() / steady < 0.1, "{settled} vs {steady}");
    }

    #[test]
    fn samples_closer_than_the_sample_gap_are_ignored() {
        let mut v = ProgressView::default();
        v.update(0.0, 0.1);
        v.update(0.01, 0.5); // a jump 10 ms later moves the bar but not the rate
        assert_eq!(v.percent(), 50);
        assert!(v.rate.is_none());
    }

    #[test]
    fn finishing_at_100() {
        let mut v = ProgressView::default();
        v.update(0.0, 0.5);
        v.update(3.0, 1.0);
        assert_eq!(v.percent(), 100);
        assert_eq!(v.remaining(3.0), Remaining::Finishing);
        assert_eq!(v.remaining(3.0).label(), "Finishing…");
        v.update(4.0, 0.3); // a size-limit retry starts over: still finishing, still 100
        assert_eq!(v.percent(), 100);
    }

    #[test]
    fn seconds_minutes_and_hours_read_clearly() {
        assert_eq!(format_left(0.0), "About 5 s left");
        assert_eq!(format_left(0.4), "About 5 s left");
        assert_eq!(format_left(12.0), "About 15 s left");
        assert_eq!(format_left(45.0), "About 45 s left");
        assert_eq!(format_left(56.0), "About 1 min left");
        assert_eq!(format_left(89.0), "About 1 min left");
        assert_eq!(format_left(91.0), "About 2 min left");
        assert_eq!(format_left(59.0 * 60.0), "About 59 min left");
        assert_eq!(format_left(3600.0), "About 1 h left");
        assert_eq!(format_left(3600.0 + 20.0 * 60.0), "About 1 h 20 min left");
        assert_eq!(format_left(10.0 * 3600.0 + 61.0), "About 10 h 1 min left");
        assert_eq!(format_left(f64::NAN), "About 5 s left");
        assert_eq!(format_left(-3.0), "About 5 s left");
        assert_eq!(Remaining::Calculating.label(), "Calculating…");
    }
}

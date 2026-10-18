//! In-app benchmarks that exercise the real window pipeline (decode → upload →
//! vsync'd present), printing a report and exiting.
//!
//! `void-editor <file> --bench-play 20`   play from 10% in, count late frames
//! `void-editor <file> --bench-scrub 10`  simulate a mouse drag, measure lag

use std::time::{Duration, Instant};
use void_core::Time;
use void_engine::Player;

#[derive(Copy, Clone, Debug)]
pub enum Kind {
    Play(f64),
    Scrub(f64),
}

pub struct Bench {
    kind: Kind,
    started: Option<Instant>,
    /// Latest scrub target and when it was requested.
    target: Option<(i64, Instant)>,
    /// Request → on-screen latency for targets that were shown exactly.
    hit_latency: Vec<Duration>,
    /// Frames between the requested target and what was on screen, sampled per UI frame.
    frame_lag: Vec<i64>,
    shown_frame: i64,
    scrub_frame: i64,
    last_tick: Option<Instant>,
    ui_dt: Vec<Duration>,
    work: Vec<Duration>,
    done: bool,
}

impl Bench {
    pub fn new(kind: Kind) -> Self {
        Self { kind, started: None, target: None, hit_latency: vec![], frame_lag: vec![], shown_frame: -1, scrub_frame: 0, last_tick: None, ui_dt: vec![], work: vec![], done: false }
    }

    /// Time spent inside one `ui()` call (decode hand-off, upload, layout).
    pub fn record_work(&mut self, d: Duration) {
        if self.started.is_some() && !self.done {
            self.work.push(d);
        }
    }

    /// Drive the player for this UI frame. Returns true when done.
    pub fn before_update(&mut self, p: &mut Player) -> bool {
        if self.done {
            return true;
        }
        let now = Instant::now();
        if let (Some(last), Some(_)) = (self.last_tick.replace(now), self.started) {
            self.ui_dt.push(now - last);
        }
        let fps = p.frame_rate();
        let Some(start) = self.started else {
            // Wait for the first frame so open/probe time isn't measured.
            if p.current_frame().is_some() {
                self.started = Some(Instant::now());
                self.scrub_frame = p.duration().to_frame(fps) / 10;
                self.shown_frame = -1;
                p.seek(Time::from_frame(self.scrub_frame, fps));
                if let Kind::Play(_) = self.kind {
                    p.play();
                }
                p.reset_stats();
            }
            return false;
        };
        let elapsed = start.elapsed().as_secs_f64();
        match self.kind {
            Kind::Play(secs) => {
                if elapsed >= secs {
                    self.report_play(p, elapsed);
                    self.report_ui();
                    self.done = true;
                    return true;
                }
            }
            Kind::Scrub(secs) => {
                if elapsed >= secs {
                    self.report_scrub();
                    self.report_ui();
                    self.done = true;
                    return true;
                }
                // Skip samples until the first scrub frame has been shown.
                if self.target.is_some() && self.shown_frame >= 0 {
                    self.frame_lag.push(self.scrub_frame - self.shown_frame);
                }
                // ~4 source frames per UI frame, with some jitter, like a hand drag.
                let jitter = (elapsed * 7.3).sin() * 3.0;
                self.scrub_frame += (4.0 + jitter).round().max(1.0) as i64;
                self.scrub_frame = self.scrub_frame.min(p.duration().to_frame(fps) - 2);
                p.seek(Time::from_frame(self.scrub_frame, fps));
                self.target = Some((self.scrub_frame, Instant::now()));
            }
        }
        false
    }

    pub fn on_presented(&mut self, p: &Player, time: Time) {
        if self.started.is_none() {
            return;
        }
        self.shown_frame = time.to_frame(p.frame_rate());
        if let Some((f, at)) = self.target
            && f == self.shown_frame {
                self.hit_latency.push(at.elapsed());
            }
    }

    fn report_play(&self, p: &Player, elapsed: f64) {
        let s = p.stats();
        let expected = elapsed * p.frame_rate().as_f64();
        println!("bench-play {:.1}s  decoder {}", elapsed, s.decoder);
        println!("  source frames due ~{expected:.0}, presented {}, skipped {} (display-rate limited), LATE {}", s.presented, s.skipped, s.late);
        println!("  last A/V offset {:+.1} ms, audio latency {:.1} ms, audio underruns {}", s.last_offset_ms, s.audio_latency_ms, s.audio_underruns);
    }

    fn report_ui(&mut self) {
        let n = self.ui_dt.len();
        if n == 0 {
            return;
        }
        self.ui_dt.sort();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let avg = self.ui_dt.iter().map(|d| ms(*d)).sum::<f64>() / n as f64;
        let over = |limit: f64| self.ui_dt.iter().filter(|d| ms(**d) > limit).count();
        println!(
            "  UI frames {n}: avg {avg:.2} ms ({:.0} Hz)  p95 {:.2} ms  max {:.2} ms  >20ms: {}  >33ms: {}",
            1000.0 / avg,
            ms(self.ui_dt[(n - 1) * 95 / 100]),
            ms(self.ui_dt[n - 1]),
            over(20.0),
            over(33.0)
        );
        self.work.sort();
        if let Some(max) = self.work.last() {
            let n = self.work.len();
            println!(
                "  UI work per frame: p50 {:.2} ms  p95 {:.2} ms  max {:.2} ms",
                ms(self.work[n / 2]),
                ms(self.work[(n - 1) * 95 / 100]),
                ms(*max)
            );
        }
    }

    fn report_scrub(&mut self) {
        let n = self.hit_latency.len();
        self.hit_latency.sort();
        self.frame_lag.sort();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let pct = |p: f64, len: usize| ((len.max(1) - 1) as f64 * p).round() as usize;
        println!("bench-scrub: {} UI frames", self.frame_lag.len());
        if n > 0 {
            println!(
                "  exact-target latency: p50 {:.1} ms  p95 {:.1} ms  max {:.1} ms  ({} of {} targets shown exactly)",
                ms(self.hit_latency[pct(0.5, n)]),
                ms(self.hit_latency[pct(0.95, n)]),
                ms(self.hit_latency[n - 1]),
                n,
                self.frame_lag.len()
            );
        }
        let m = self.frame_lag.len();
        if m > 0 {
            println!(
                "  frames behind playhead (drag moves ~4 frames per UI frame): p50 {}  p95 {}  max {}",
                self.frame_lag[pct(0.5, m)],
                self.frame_lag[pct(0.95, m)],
                self.frame_lag[m - 1]
            );
        }
    }
}

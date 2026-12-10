//! In-app benchmarks that exercise the real window pipeline (timeline → decode
//! → upload → vsync'd present), printing a report and exiting.
//!
//! `void-editor <files> --bench-play 15`   play from 10% in, count late frames
//! `void-editor <files> --bench-scrub 10`  simulated mouse drag: forward for the
//!                                          first half, then back over the same
//!                                          stretch (exercises the frame cache)

use std::time::{Duration, Instant};
use void_core::Time;
use void_engine::Player;

/// Timeline frames the simulated drag moves per UI frame (≈ a brisk hand drag).
const DRAG_FRAMES_PER_UI_FRAME: f64 = 4.0;

#[derive(Copy, Clone, Debug)]
pub enum Kind {
    Play(f64),
    Scrub(f64),
}

/// Bench options from the command line.
#[derive(Copy, Clone, Debug, Default)]
pub struct Options {
    /// Start position in seconds (default: 10% into the timeline).
    pub start: Option<f64>,
    /// Print one line of stats per second.
    pub log: bool,
    /// Play twice from the same start in one process (`--bench-twice`):
    /// the first play in a fresh process, then, after a pause, the same
    /// stretch again. Both are counted from the moment play is pressed
    /// (start-up included), to compare a cold first play with a warm one.
    pub twice: bool,
}

/// Previous per-second snapshot.
#[derive(Default)]
struct Window {
    at: Option<Instant>,
    presented: u64,
    late: u64,
    skipped: u64,
    decoded: u64,
    queue_min: usize,
    work_max: Duration,
}

#[derive(Default)]
struct Lag {
    /// Requested-minus-shown timeline time per UI frame, ms.
    samples: Vec<f64>,
    /// Request → on-screen latency for targets shown exactly.
    exact: Vec<Duration>,
}

pub struct Bench {
    kind: Kind,
    opts: Options,
    window: Window,
    started: Option<Instant>,
    target: Option<(Time, Instant)>,
    forward: Lag,
    backward: Lag,
    shown: Option<Time>,
    scrub_pos: f64,
    last_tick: Option<Instant>,
    ui_dt: Vec<Duration>,
    work: Vec<Duration>,
    /// Stats were reset once playback settled (excludes start-up).
    settled: bool,
    /// Scrub: when the drag stopped, and when an original-resolution frame appeared.
    rest: Option<(Instant, Option<Duration>)>,
    /// Play: when play was pressed, and how long until the first frame showed.
    play_pressed: Option<Instant>,
    start_latency: Option<Duration>,
    /// Play: after pausing at the end, when, and whether a proxy frame ever appeared.
    paused: Option<(Instant, bool)>,
    played_stats: Option<(f64, String)>,
    /// `--bench-twice`: the first play's report, and when the pause between
    /// the plays began.
    first_play: Option<String>,
    between: Option<Instant>,
    done: bool,
    /// The effects in force (design system), printed with the UI numbers.
    pub effects: crate::design::Effects,
    /// The icon cache's counters, updated every frame; the first reading
    /// after measurement starts is kept to show what the run rasterized.
    pub icons: Option<crate::icons::cache::Stats>,
    icons_at_start: Option<crate::icons::cache::Stats>,
    gpu: GpuBusy,
}

/// GPU utilisation sampled from the kernel while the bench runs (amdgpu's
/// `gpu_busy_percent`; other drivers: not reported). Busy % times the
/// frame interval is the GPU time per UI frame, all work included (UI and
/// preview compositing), without needing timestamp queries on the
/// window's device.
#[derive(Default)]
struct GpuBusy {
    path: Option<Option<std::path::PathBuf>>,
    last: Option<Instant>,
    samples: Vec<f64>,
}

impl GpuBusy {
    fn sample(&mut self) {
        let path = self.path.get_or_insert_with(|| {
            let dir = std::fs::read_dir("/sys/class/drm").ok()?;
            let mut found: Vec<_> =
                dir.flatten().map(|e| e.path().join("device/gpu_busy_percent")).filter(|p| p.exists()).collect();
            found.sort();
            found.into_iter().next()
        });
        let Some(path) = path.as_ref() else { return };
        if self.last.is_some_and(|t| t.elapsed() < Duration::from_millis(50)) {
            return;
        }
        self.last = Some(Instant::now());
        if let Some(v) = std::fs::read_to_string(path).ok().and_then(|s| s.trim().parse::<f64>().ok()) {
            self.samples.push(v);
        }
    }

    fn average(&self) -> Option<f64> {
        (!self.samples.is_empty()).then(|| self.samples.iter().sum::<f64>() / self.samples.len() as f64)
    }
}

impl Bench {
    pub fn new(kind: Kind, opts: Options) -> Self {
        Self {
            kind,
            opts,
            window: Window::default(),
            started: None,
            target: None,
            forward: Lag::default(),
            backward: Lag::default(),
            shown: None,
            scrub_pos: 0.0,
            last_tick: None,
            ui_dt: vec![],
            work: vec![],
            settled: false,
            rest: None,
            play_pressed: None,
            start_latency: None,
            paused: None,
            played_stats: None,
            first_play: None,
            between: None,
            done: false,
            effects: Default::default(),
            icons: None,
            icons_at_start: None,
            gpu: GpuBusy::default(),
        }
    }

    /// Measurement has begun (the first picture is up).
    pub fn is_started(&self) -> bool {
        self.started.is_some()
    }

    /// Time spent inside one `ui()` call.
    pub fn record_work(&mut self, d: Duration) {
        if self.started.is_some() && !self.done {
            if self.icons_at_start.is_none() {
                self.icons_at_start = self.icons;
            }
            self.work.push(d);
            self.window.work_max = self.window.work_max.max(d);
            self.gpu.sample();
        }
    }

    /// Drive the player for this UI frame. Returns true when done.
    pub fn before_update(&mut self, p: &mut Player) -> bool {
        if self.done {
            return true;
        }
        let now = Instant::now();
        if let (Some(last), Some(start)) = (self.last_tick.replace(now), self.started) {
            self.ui_dt.push(now - last);
            if std::env::var_os("VOID_BENCH_HITCHES").is_some() && now - last > Duration::from_millis(25) {
                eprintln!(
                    "hitch {:.0} ms at {:.2}s (rest: {:?})",
                    (now - last).as_secs_f64() * 1000.0,
                    (now - start).as_secs_f64(),
                    self.rest.map(|r| r.0.elapsed())
                );
            }
        }
        let fps = p.frame_rate();
        let Some(start) = self.started else {
            // Wait for the first picture so import/open time isn't measured.
            if p.has_picture() && p.duration() > Time::ZERO {
                self.started = Some(Instant::now());
                self.scrub_pos = self.opts.start.unwrap_or(p.duration().as_seconds() / 10.0);
                p.seek(Time::from_seconds(self.scrub_pos));
                if let Kind::Play(_) = self.kind {
                    p.play();
                    self.play_pressed = Some(Instant::now());
                }
                p.reset_stats();
                self.shown = None;
            }
            return false;
        };
        let elapsed = start.elapsed().as_secs_f64();
        if let (Kind::Play(secs), true, None) = (self.kind, self.opts.twice, &self.first_play) {
            // `--bench-twice`: end of the first play: keep its report, pause
            // for a second (like a person would), then play the same stretch.
            if elapsed >= secs {
                let at = *self.between.get_or_insert_with(Instant::now);
                if at.elapsed() < Duration::from_millis(5) {
                    self.played_stats = Some((elapsed, self.play_report(p, elapsed)));
                    p.pause();
                    p.seek(Time::from_seconds(self.scrub_pos));
                }
                if at.elapsed() >= Duration::from_secs(1) {
                    self.first_play = self.played_stats.take().map(|(_, r)| r);
                    self.started = Some(Instant::now());
                    self.play_pressed = Some(Instant::now());
                    self.start_latency = None;
                    p.play();
                    p.reset_stats();
                    self.ui_dt.clear();
                    self.work.clear();
                }
                return false;
            }
        }
        match self.kind {
            // After playing, pause and watch 0.5 s: the frame on screen must stay
            // full quality (no flash back to the proxy).
            Kind::Play(secs) if elapsed >= secs => {
                let (at, saw_proxy) = *self.paused.get_or_insert_with(|| {
                    self.played_stats = Some((elapsed, String::new()));
                    (Instant::now(), false)
                });
                if at.elapsed() < Duration::from_millis(5) {
                    // First frame of the pause phase: freeze the playback report now.
                    let report = self.play_report(p, elapsed);
                    self.played_stats = Some((elapsed, report));
                    p.pause();
                }
                let proxy_now = p.current_frame().is_some_and(|f| f.proxy);
                self.paused = Some((at, saw_proxy || proxy_now));
                // Proxy-played sources: wait (up to 4 s) for the original to replace it.
                let proxy_played =
                    self.played_stats.as_ref().is_some_and(|(_, r)| r.contains("playback source: proxy"));
                if proxy_played && !proxy_now && self.rest.is_none() {
                    self.rest = Some((at, Some(at.elapsed())));
                }
                let wait = if proxy_played && self.rest.is_none() {
                    Duration::from_secs(4)
                } else {
                    Duration::from_millis(500)
                };
                if at.elapsed() >= wait {
                    return self.finish(|b| {
                        if let Some(first) = &b.first_play {
                            println!("first play (fresh process):");
                            print!("{first}");
                            println!("second play (same process, same stretch):");
                        }
                        if let Some((_, report)) = &b.played_stats {
                            print!("{report}");
                        }
                        let proxy_played =
                            b.played_stats.as_ref().is_some_and(|(_, r)| r.contains("playback source: proxy"));
                        match (proxy_played, b.rest) {
                            (true, Some((_, Some(d)))) => println!(
                                "  after pause: original replaced the proxy frame after {:.0} ms",
                                d.as_secs_f64() * 1000.0
                            ),
                            (true, _) => println!("  after pause: still the proxy after 4 s"),
                            (false, _) if b.paused.is_some_and(|p| p.1) => {
                                println!("  after pause: a PROXY frame was shown")
                            }
                            (false, _) => println!("  after pause: full-quality frame kept (no proxy flash)"),
                        }
                    });
                }
            }
            // After the drag, rest (up to 5 s): the original should replace the proxy frame.
            Kind::Scrub(secs) if elapsed >= secs => {
                let (stopped, original_after) = *self.rest.get_or_insert((Instant::now(), None));
                if original_after.is_none() && p.current_frame().is_some_and(|f| !f.proxy) {
                    self.rest = Some((stopped, Some(stopped.elapsed())));
                }
                if self.rest.is_some_and(|r| r.1.is_some()) || stopped.elapsed() >= Duration::from_secs(5) {
                    return self.finish(|b| b.report_scrub(p));
                }
            }
            Kind::Play(_) => {
                if self.opts.log {
                    self.log_window(p);
                }
                // Measure steady-state playback: drop the first second (start-up
                // seek, queue filling). `--bench-twice` keeps it: start-up is
                // what it compares.
                if !self.settled && elapsed >= 1.0 && !self.opts.twice {
                    p.reset_stats();
                    self.ui_dt.clear();
                    self.work.clear();
                    self.settled = true;
                }
            }
            Kind::Scrub(secs) => {
                let forward = elapsed < secs / 2.0;
                if let (Some((target, _)), Some(shown)) = (self.target, self.shown) {
                    let lag = (target - shown).as_seconds().abs() * 1000.0;
                    if forward { &mut self.forward } else { &mut self.backward }.samples.push(lag);
                }
                // Brisk drag with some jitter, like a hand.
                let step = DRAG_FRAMES_PER_UI_FRAME / fps.as_f64() * (1.0 + 0.6 * (elapsed * 7.3).sin());
                self.scrub_pos += if forward { step } else { -step };
                self.scrub_pos = self.scrub_pos.clamp(0.0, p.duration().as_seconds() - 0.1);
                let t = Time::from_seconds(self.scrub_pos);
                p.seek(t);
                let t = Time::from_frame(t.to_frame(fps), fps);
                if self.target.is_none_or(|(old, _)| old != t) {
                    self.target = Some((t, Instant::now()));
                }
            }
        }
        false
    }

    /// One line per second: what degrades first.
    fn log_window(&mut self, p: &mut Player) {
        let w = &mut self.window;
        w.queue_min = w.queue_min.min(p.queue_depth());
        let now = Instant::now();
        let Some(at) = w.at else {
            w.at = Some(now);
            w.queue_min = usize::MAX;
            return;
        };
        if now - at < Duration::from_secs(1) {
            return;
        }
        let s = p.stats();
        let (decoded, decode_max) = p.take_decode_window();
        let secs = (now - at).as_secs_f64();
        if w.presented == 0 && w.decoded == 0 {
            println!("  pos(s) shown/s late skip decode/s dec_max_ms queue_min work_max_ms");
        }
        println!(
            "  {:>6.1} {:>7.0} {:>4} {:>4} {:>8.0} {:>10.1} {:>9} {:>11.2}",
            p.position().as_seconds(),
            s.presented.saturating_sub(w.presented) as f64 / secs,
            s.late.saturating_sub(w.late),
            s.skipped.saturating_sub(w.skipped),
            decoded.saturating_sub(w.decoded) as f64 / secs,
            decode_max,
            w.queue_min,
            w.work_max.as_secs_f64() * 1000.0,
        );
        *w = Window {
            at: Some(now),
            presented: s.presented,
            late: s.late,
            skipped: s.skipped,
            decoded,
            queue_min: usize::MAX,
            work_max: Duration::ZERO,
        };
    }

    fn finish(&mut self, report: impl FnOnce(&mut Self)) -> bool {
        report(self);
        self.report_ui();
        self.done = true;
        true
    }

    pub fn on_presented(&mut self, p: &Player, time: Time) {
        if self.started.is_none() {
            return;
        }
        let _ = p;
        self.shown = Some(time);
        if let (Some(pressed), None) = (self.play_pressed, self.start_latency) {
            self.start_latency = Some(pressed.elapsed());
        }
        if let Some((target, at)) = self.target
            && target == time
        {
            let elapsed = self.started.unwrap().elapsed().as_secs_f64();
            let forward = matches!(self.kind, Kind::Scrub(s) if elapsed < s / 2.0);
            if forward { &mut self.forward } else { &mut self.backward }.exact.push(at.elapsed());
        }
    }

    fn play_report(&self, p: &Player, elapsed: f64) -> String {
        use std::fmt::Write;
        let s = p.stats();
        let mut out = String::new();
        macro_rules! println {
            ($($t:tt)*) => {{ let _ = writeln!(out, $($t)*); }};
        }
        // Stats cover the whole play with `--bench-twice`, else all but the first second.
        let counted = if self.opts.twice { elapsed } else { elapsed - 1.0 };
        let expected = counted * p.frame_rate().as_f64();
        println!("bench-play {:.1}s (stats over the last {:.1}s)  timeline {} fps", elapsed, counted, p.frame_rate());
        println!("  frames due ~{expected:.0}, presented {}, skipped {}, LATE {}", s.presented, s.skipped, s.late);
        if !s.late_frames.is_empty() {
            let list: Vec<String> = s
                .late_frames
                .iter()
                .map(|l| format!("{:.0} ms ({:.1} ms behind, {} queued)", l.after_start_ms, l.behind_ms, l.queued))
                .collect();
            println!("  late frames after start: {}", list.join(", "));
        }
        println!(
            "  decode: slow {} (over one frame interval), max {:.1} ms, queue min {} frames, decoder switches {}, catch-ups {}",
            s.decode_slow, s.decode_max_ms, s.queue_min, s.decoder_switches, s.catchups
        );
        println!("  playback source: {}", if s.playback_source.is_empty() { "-" } else { &s.playback_source });
        println!("  mixer CPU: {:.2}% of one core, worst chunk {:.1} ms", s.mixer_cpu_pct, s.mixer_max_ms);
        if let Some(d) = self.start_latency {
            println!(
                "  play pressed → first frame: {:.0} ms (clock held meanwhile, so no A/V drift)",
                d.as_secs_f64() * 1000.0
            );
        }
        println!(
            "  last A/V offset {:+.1} ms, audio latency {:.1} ms, underruns {}, clock rate ×{:.4}",
            s.last_offset_ms, s.audio_latency_ms, s.audio_underruns, s.clock_rate
        );
        out
    }

    fn report_scrub(&mut self, p: &Player) {
        let s = p.stats();
        let ui_frame_ms = 1000.0 / 144.0;
        let video_ms_per_ui_frame = DRAG_FRAMES_PER_UI_FRAME / p.frame_rate().as_f64() * 1000.0;
        println!(
            "bench-scrub: drag ≈ {:.0} ms of video per UI frame ({:.1}× realtime)",
            video_ms_per_ui_frame,
            video_ms_per_ui_frame / ui_frame_ms
        );
        for (name, lag) in [("forward", &mut self.forward), ("backward", &mut self.backward)] {
            lag.samples.sort_by(f64::total_cmp);
            lag.exact.sort();
            let n = lag.samples.len();
            if n == 0 {
                continue;
            }
            let pct = |p: f64| lag.samples[((n - 1) as f64 * p).round() as usize];
            print!(
                "  {name:<8} picture behind playhead: p50 {:>6.0} ms  p95 {:>6.0} ms  (= p50 {:.1} / p95 {:.1} UI frames of drag)",
                pct(0.5),
                pct(0.95),
                pct(0.5) / video_ms_per_ui_frame,
                pct(0.95) / video_ms_per_ui_frame
            );
            if let Some(&med) = lag.exact.get(lag.exact.len() / 2) {
                print!("; exact hits {} p50 {:.1} ms", lag.exact.len(), med.as_secs_f64() * 1000.0);
            }
            println!();
        }
        println!("  cache: {} frames / {:.0} MB, hits {}", s.cache_frames, s.cache_mb, s.cache_hits);
        match self.rest {
            Some((_, Some(d))) => {
                println!("  at rest: original frame shown {:.0} ms after the drag stopped", d.as_secs_f64() * 1000.0)
            }
            _ => println!(
                "  at rest: frame on screen {}",
                p.current_frame().map(|f| format!("{}x{} (still the proxy)", f.width, f.height)).unwrap_or_default()
            ),
        }
    }

    fn report_ui(&mut self) {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let n = self.ui_dt.len();
        if n > 0 {
            self.ui_dt.sort();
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
        }
        let e = self.effects;
        println!("  effects: quality {}{}", e.quality.label(), if e.reduce_motion { ", reduced motion" } else { "" });
        if let (Some(a), Some(b)) = (self.icons_at_start, self.icons) {
            // Icons are rasterized once per (icon, size); a playing run should add none.
            println!(
                "  icons: {} rasterized during the run, {} cache hits, {} cached in {} atlas page(s)",
                b.rasterized - a.rasterized,
                b.hits - a.hits,
                b.cached,
                b.pages
            );
        }
        if let Some(busy) = self.gpu.average() {
            let interval = if n > 0 { self.ui_dt.iter().map(|d| ms(*d)).sum::<f64>() / n as f64 } else { 0.0 };
            println!(
                "  GPU busy avg {busy:.1}% ({} samples) = about {:.2} ms of GPU time per UI frame",
                self.gpu.samples.len(),
                busy / 100.0 * interval
            );
        }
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
}

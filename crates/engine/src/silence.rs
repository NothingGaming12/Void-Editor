//! Remove silence: find the quiet stretches of some audio and map them onto
//! the timeline.
//!
//! The work is split so that changing a setting never re-decodes anything:
//!
//! 1. [`pieces`] says which stretch of which **source file** each chosen audio
//!    clip plays (trim, split position, speed, direction and the in/out range
//!    are all in that range), exactly like the caption planner. The audio is
//!    read straight from the file, so clip gain, fades and track mute/volume
//!    never change what counts as silent.
//! 2. [`SilenceJob`] decodes it once, on a background thread with progress and
//!    cancel, into a loudness [`Envelope`] (RMS in dB per 10 ms) per piece.
//! 3. [`Analysis::cuts`] is pure and fast: it turns the envelopes and the
//!    [`Settings`] (threshold, minimum length, padding) into timeline ranges,
//!    mapped through each clip's speed and direction, snapped inward to whole
//!    frames. The app calls it on every slider change and draws the result as
//!    ghost regions.
//!
//! Applying the cuts is `Project::ripple_cut`.

use anyhow::{Context as _, Result, anyhow};
use parking_lot::Mutex;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use void_core::{Clip, ClipId, Project, Rational, SourceId, StreamRef, Time};
use void_media::AudioDecoder;

/// Sample rate the audio is analysed at.
pub const RATE: u32 = 16_000;
/// Length of one loudness window, seconds.
pub const WINDOW: f64 = 0.01;
/// Loudness floor stored for digital silence, dBFS.
pub const FLOOR_DB: f32 = -120.0;
/// Pieces of one file closer than this in the source are decoded in one run.
const MERGE_GAP: f64 = 2.0;

/// What counts as silence.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Settings {
    /// Windows quieter than this are silent, dBFS.
    pub threshold_db: f32,
    /// A silence must last at least this long, seconds.
    pub min_seconds: f64,
    /// Kept on each side of a cut so words aren't clipped, seconds.
    pub padding_seconds: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { threshold_db: -40.0, min_seconds: 0.4, padding_seconds: 0.1 }
    }
}

impl Settings {
    pub const THRESHOLD_RANGE: std::ops::RangeInclusive<f32> = -80.0..=-10.0;
    pub const MIN_RANGE: std::ops::RangeInclusive<f64> = 0.1..=5.0;
    pub const PADDING_RANGE: std::ops::RangeInclusive<f64> = 0.0..=1.0;

    /// The same settings with every value inside its range.
    pub fn clamped(self) -> Settings {
        let finite = |v: f64, d: f64| if v.is_finite() { v } else { d };
        let d = Settings::default();
        Settings {
            threshold_db: finite(self.threshold_db as f64, d.threshold_db as f64)
                .clamp(*Self::THRESHOLD_RANGE.start() as f64, *Self::THRESHOLD_RANGE.end() as f64)
                as f32,
            min_seconds: finite(self.min_seconds, d.min_seconds)
                .clamp(*Self::MIN_RANGE.start(), *Self::MIN_RANGE.end()),
            padding_seconds: finite(self.padding_seconds, d.padding_seconds)
                .clamp(*Self::PADDING_RANGE.start(), *Self::PADDING_RANGE.end()),
        }
    }
}

/// Which audio to analyse.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scope {
    /// The audio clips (any tracks).
    pub clips: BTreeSet<ClipId>,
    /// Only this timeline range (`None` = whole clips).
    pub range: Option<(Time, Time)>,
}

/// One audio clip's contribution: the stretch of its source it plays.
#[derive(Clone, Debug)]
pub struct Piece {
    pub clip: Clip,
    pub source: SourceId,
    pub path: PathBuf,
    /// The ffmpeg stream index inside the file.
    pub stream: usize,
    /// The part of the clip's timeline span that is covered.
    pub timeline: (Time, Time),
    /// The source range played over `timeline`, seconds (`lo < hi`).
    pub source_range: (f64, f64),
}

/// The pieces a scope covers, in timeline order. Errors name what is wrong.
pub fn pieces(project: &Project, scope: &Scope) -> Result<Vec<Piece>> {
    let mut out = vec![];
    for track in &project.tracks {
        for clip in &track.clips {
            let StreamRef::Audio(stream) = clip.stream else { continue };
            if !scope.clips.contains(&clip.id) {
                continue;
            }
            let (a, b) = match scope.range {
                Some((lo, hi)) => (clip.start.max(lo), clip.end().min(hi)),
                None => (clip.start, clip.end()),
            };
            if b <= a {
                continue;
            }
            let source = project.source(clip.source).ok_or_else(|| anyhow!("Clip {} has no source file", clip.id))?;
            let (sa, sb) = (clip.source_time(a).as_seconds(), clip.source_time(b).as_seconds());
            let (lo, hi) = if sa <= sb { (sa, sb) } else { (sb, sa) };
            let lo = lo.max(0.0);
            out.push(Piece {
                clip: clip.clone(),
                source: clip.source,
                path: source.path.clone(),
                stream,
                timeline: (a, b),
                source_range: (lo, hi.max(lo + 1e-3)),
            });
        }
    }
    out.sort_by_key(|p| p.timeline.0);
    if out.is_empty() {
        Err(anyhow!("There is no audio to analyse there (select audio clips or set an in/out range)"))
    } else {
        Ok(out)
    }
}

/// Loudness over time: window `i` covers `base + i * WINDOW` seconds of the
/// source, its value is the RMS level in dBFS.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Envelope {
    pub base: f64,
    pub db: Vec<f32>,
}

impl Envelope {
    /// The part of the envelope covering `[lo, hi)` source seconds.
    fn slice(&self, lo: f64, hi: f64) -> Envelope {
        let n = self.db.len();
        let i0 = (((lo - self.base) / WINDOW).floor().max(0.0) as usize).min(n);
        let i1 = (((hi - self.base) / WINDOW).ceil().max(0.0) as usize).clamp(i0, n);
        Envelope { base: self.base + i0 as f64 * WINDOW, db: self.db[i0..i1].to_vec() }
    }

    /// Build from mono samples starting at `base`.
    pub fn from_samples(base: f64, samples: &[f32]) -> Envelope {
        let n = (RATE as f64 * WINDOW) as usize;
        let db = samples.chunks(n).filter(|c| c.len() == n).map(window_db).collect();
        Envelope { base, db }
    }
}

fn window_db(w: &[f32]) -> f32 {
    let mean = w.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / w.len().max(1) as f64;
    if mean <= 1e-12 { FLOOR_DB } else { (10.0 * mean.log10()) as f32 }
}

/// Silent stretches of one piece, as padded source-second intervals.
///
/// A run of windows below the threshold that lasts at least `min_seconds` is a
/// silence; `padding_seconds` is kept at each end, except where the run
/// reaches the edge of the piece (nothing of this clip lies beyond it).
pub fn silent_runs(env: &Envelope, range: (f64, f64), s: &Settings) -> Vec<(f64, f64)> {
    let (lo, hi) = range;
    // Windows lying inside the range.
    let at = |i: usize| env.base + i as f64 * WINDOW;
    let first = (((lo - env.base) / WINDOW).ceil().max(0.0)) as usize;
    let last = (((hi - env.base) / WINDOW).floor().max(0.0) as usize).min(env.db.len());
    let mut out = vec![];
    let mut i = first;
    while i < last {
        if env.db[i] >= s.threshold_db {
            i += 1;
            continue;
        }
        let run_start = i;
        while i < last && env.db[i] < s.threshold_db {
            i += 1;
        }
        let (a, b) = (at(run_start).max(lo), at(i).min(hi));
        if b - a + 1e-9 < s.min_seconds {
            continue;
        }
        let pad_a = if run_start == first { 0.0 } else { s.padding_seconds };
        let pad_b = if i == last { 0.0 } else { s.padding_seconds };
        if b - pad_b > a + pad_a {
            out.push((a + pad_a, b - pad_b));
        }
    }
    out
}

/// The decoded envelopes of a set of pieces.
#[derive(Clone, Debug)]
pub struct Analysis {
    pub pieces: Vec<Piece>,
    pub envelopes: Vec<Envelope>,
}

fn snap_in(a: Time, b: Time, fps: Rational) -> Option<(Time, Time)> {
    let mut s = a.to_frame(fps);
    if Time::from_frame(s, fps) < a {
        s += 1;
    }
    let e = b.to_frame(fps);
    (e > s).then(|| (Time::from_frame(s, fps), Time::from_frame(e, fps)))
}

impl Analysis {
    /// One piece's silences on the timeline, whole frames, inside the piece.
    fn piece_cuts(&self, i: usize, s: &Settings, fps: Rational) -> Vec<(Time, Time)> {
        let p = &self.pieces[i];
        let c = &p.clip;
        let mut out = vec![];
        for (x, y) in silent_runs(&self.envelopes[i], p.source_range, s) {
            let (x, y) = (Time::from_seconds(x), Time::from_seconds(y));
            let (a, b) = if c.reverse {
                (
                    c.start + c.speed.timeline_span(c.source_end() - y),
                    c.start + c.speed.timeline_span(c.source_end() - x),
                )
            } else {
                (c.start + c.speed.timeline_span(x - c.source_in), c.start + c.speed.timeline_span(y - c.source_in))
            };
            let (a, b) = (a.max(p.timeline.0), b.min(p.timeline.1));
            if let Some(r) = snap_in(a, b, fps) {
                out.push(r);
            }
        }
        // A reversed clip meets its source silences last to first.
        out.sort();
        out
    }

    /// The timeline ranges to cut, sorted and disjoint, for these settings.
    ///
    /// With several pieces covering the same moment (a mic and a game track,
    /// say) a moment is cut only if **every** analysed clip there is silent;
    /// a moment no analysed clip covers is never cut.
    pub fn cuts(&self, settings: &Settings, fps: Rational) -> Vec<(Time, Time)> {
        let s = settings.clamped();
        let per: Vec<Vec<(Time, Time)>> = (0..self.pieces.len()).map(|i| self.piece_cuts(i, &s, fps)).collect();
        if self.pieces.len() == 1 {
            return per.into_iter().next().unwrap_or_default();
        }
        let mut marks: Vec<Time> = self
            .pieces
            .iter()
            .flat_map(|p| [p.timeline.0, p.timeline.1])
            .chain(per.iter().flatten().flat_map(|r| [r.0, r.1]))
            .collect();
        marks.sort();
        marks.dedup();
        let silent = |list: &[(Time, Time)], m: Time| {
            let k = list.partition_point(|r| r.1 <= m);
            list.get(k).is_some_and(|r| r.0 <= m)
        };
        let mut out: Vec<(Time, Time)> = vec![];
        for w in marks.windows(2) {
            let mid = Time((w[0].0 + w[1].0) / 2);
            let covering: Vec<usize> = (0..self.pieces.len())
                .filter(|&i| self.pieces[i].timeline.0 <= mid && mid < self.pieces[i].timeline.1)
                .collect();
            if covering.is_empty() || !covering.iter().all(|&i| silent(&per[i], mid)) {
                continue;
            }
            match out.last_mut() {
                Some(last) if last.1 == w[0] => last.1 = w[1],
                _ => out.push((w[0], w[1])),
            }
        }
        out
    }

    /// Whether every analysed clip is still in the project exactly as analysed.
    pub fn matches(&self, project: &Project) -> bool {
        self.pieces.iter().all(|p| project.clip(p.clip.id).is_some_and(|(_, c)| *c == p.clip))
    }
}

/// Total length of some ranges.
pub fn total(cuts: &[(Time, Time)]) -> Time {
    cuts.iter().fold(Time::ZERO, |acc, (a, b)| acc + (*b - *a))
}

/// Progress of a running job.
#[derive(Clone, Debug)]
pub struct Progress {
    /// 0 to 1 of the audio decoded.
    pub fraction: f32,
    pub state: State,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Running,
    Done,
    Cancelled,
    Failed(String),
}

/// A background analysis.
pub struct SilenceJob {
    pub progress: Arc<Mutex<Progress>>,
    cancel: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Analysis>>>,
}

impl SilenceJob {
    pub fn start(pieces: Vec<Piece>) -> SilenceJob {
        let progress = Arc::new(Mutex::new(Progress { fraction: 0.0, state: State::Running }));
        let cancel = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        let (p, c, r) = (progress.clone(), cancel.clone(), result.clone());
        let p2 = progress.clone();
        void_media::guard::spawn_with(
            "silence",
            "the silence analysis",
            move || {
                log::info!("silence analysis: {} piece(s)", pieces.len());
                let t0 = std::time::Instant::now();
                let outcome = run(pieces, &p, &c);
                let mut g = p.lock();
                match outcome {
                    Ok(a) => {
                        log::info!("silence analysis done in {:.2} s", t0.elapsed().as_secs_f64());
                        g.fraction = 1.0;
                        g.state = State::Done;
                        *r.lock() = Some(a);
                    }
                    Err(e) if e.is::<CancelledError>() => {
                        log::info!("silence analysis cancelled");
                        g.state = State::Cancelled;
                    }
                    Err(e) => {
                        log::warn!("silence analysis failed: {e:#}");
                        g.state = State::Failed(format!("{e:#}"));
                    }
                }
            },
            move |e| {
                log::error!("silence analysis panicked: {e}");
                p2.lock().state = State::Failed(e.to_string());
            },
        )
        .expect("spawn silence thread");
        SilenceJob { progress, cancel, result }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn state(&self) -> State {
        self.progress.lock().state.clone()
    }

    pub fn finished(&self) -> bool {
        self.state() != State::Running
    }

    pub fn fraction(&self) -> f32 {
        self.progress.lock().fraction
    }

    /// The analysis, once, when the job is done.
    pub fn take_result(&self) -> Option<Analysis> {
        self.result.lock().take()
    }
}

impl Drop for SilenceJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[derive(Debug)]
struct CancelledError;
impl std::fmt::Display for CancelledError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cancelled")
    }
}
impl std::error::Error for CancelledError {}

/// A run of one file's audio decoded in one go.
struct Span {
    path: PathBuf,
    stream: usize,
    lo: f64,
    hi: f64,
    pieces: Vec<usize>,
}

fn spans(pieces: &[Piece]) -> Vec<Span> {
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    order.sort_by(|&a, &b| {
        let (pa, pb) = (&pieces[a], &pieces[b]);
        (&pa.path, pa.stream).cmp(&(&pb.path, pb.stream)).then(pa.source_range.0.total_cmp(&pb.source_range.0))
    });
    let mut out: Vec<Span> = vec![];
    for i in order {
        let p = &pieces[i];
        match out.last_mut() {
            Some(s) if s.path == p.path && s.stream == p.stream && p.source_range.0 - s.hi <= MERGE_GAP => {
                s.hi = s.hi.max(p.source_range.1);
                s.pieces.push(i);
            }
            _ => out.push(Span {
                path: p.path.clone(),
                stream: p.stream,
                lo: p.source_range.0,
                hi: p.source_range.1,
                pieces: vec![i],
            }),
        }
    }
    out
}

fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::SeqCst) { Err(CancelledError.into()) } else { Ok(()) }
}

/// The first window boundary at or after `t` source seconds, and how many
/// samples at [`RATE`] lie before it.
///
/// Windows sit on a fixed grid of [`WINDOW`] from 0 s, not on the first decoded
/// timestamp: decoders disagree on where a stream's first audio frame starts
/// (FFmpeg 9.0 put the first AAC frame after an MP4 edit list at 21.3 ms,
/// 9.1 at 0), and an envelope anchored there moved every window, which the
/// whole-frame snapping of the cuts turned into a frame's difference at each
/// edge.
fn grid_start(t: f64) -> (f64, usize) {
    let b = ((t / WINDOW) - 1e-6).ceil() * WINDOW;
    let skip = ((b - t) * RATE as f64).round().max(0.0) as usize;
    (b, skip)
}

/// Decode `[lo, hi)` of a stream and return its loudness envelope. Memory
/// stays small however long the range is: samples are folded into windows as
/// they arrive.
fn decode_envelope(
    path: &std::path::Path,
    stream: usize,
    lo: f64,
    hi: f64,
    cancel: &AtomicBool,
    mut report: impl FnMut(f64),
) -> Result<Envelope> {
    let mut dec = AudioDecoder::open(path, Some(stream), RATE, 1)?;
    dec.seek(Time::from_seconds(lo))?;
    let n = (RATE as f64 * WINDOW) as usize;
    let mut base = None;
    // Samples still to drop before the first whole window of the grid.
    let mut skip = 0usize;
    let mut db: Vec<f32> = vec![];
    let mut pending: Vec<f32> = Vec::with_capacity(n * 2);
    while let Some(chunk) = dec.next_chunk()? {
        check(cancel)?;
        let b = *base.get_or_insert_with(|| {
            let (b, s) = grid_start(chunk.time.as_seconds());
            skip = s;
            b
        });
        let drop = skip.min(chunk.samples.len());
        skip -= drop;
        pending.extend_from_slice(&chunk.samples[drop..]);
        let whole = pending.len() / n * n;
        db.extend(pending[..whole].chunks(n).map(window_db));
        pending.drain(..whole);
        let now = b + db.len() as f64 * WINDOW;
        report(now.min(hi));
        if now >= hi {
            break;
        }
    }
    let base = base.ok_or_else(|| anyhow!("no audio in {} (stream {stream})", path.display()))?;
    Ok(Envelope { base, db })
}

fn run(pieces: Vec<Piece>, progress: &Arc<Mutex<Progress>>, cancel: &Arc<AtomicBool>) -> Result<Analysis> {
    let spans = spans(&pieces);
    let total: f64 = spans.iter().map(|s| s.hi - s.lo).sum::<f64>().max(1e-3);
    let mut envelopes = vec![Envelope::default(); pieces.len()];
    let mut done = 0.0;
    for span in &spans {
        check(cancel)?;
        let (p, offset) = (progress.clone(), done);
        let env = decode_envelope(&span.path, span.stream, span.lo, span.hi, cancel, |at| {
            p.lock().fraction = (((offset + (at - span.lo).max(0.0)) / total) as f32).clamp(0.0, 0.999);
        })
        .with_context(|| format!("{} (audio stream {})", span.path.display(), span.stream))?;
        for &i in &span.pieces {
            envelopes[i] = env.slice(pieces[i].source_range.0, pieces[i].source_range.1);
        }
        done += span.hi - span.lo;
    }
    Ok(Analysis { pieces, envelopes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{Source, SourceAudio, Speed};

    const FPS: Rational = Rational::new(60, 1);

    fn t(s: f64) -> Time {
        Time::from_seconds(s)
    }

    /// An envelope: `loud` seconds of speech-level audio with silent gaps given
    /// as (start, end) seconds.
    fn env(total: f64, gaps: &[(f64, f64)]) -> Envelope {
        let n = (total / WINDOW).round() as usize;
        let db = (0..n)
            .map(|i| {
                let c = (i as f64 + 0.5) * WINDOW;
                if gaps.iter().any(|g| c >= g.0 && c < g.1) { -70.0 } else { -20.0 }
            })
            .collect();
        Envelope { base: 0.0, db }
    }

    fn piece(c: Clip) -> Piece {
        let range = (c.source_in.as_seconds(), c.source_end().as_seconds());
        Piece {
            timeline: (c.start, c.end()),
            clip: c,
            source: 1,
            path: "/x.wav".into(),
            stream: 0,
            source_range: range,
        }
    }

    fn clip(start: f64, source_in: f64, duration: f64) -> Clip {
        let mut p = Project::new(FPS, 1920, 1080);
        let src = p.add_source(Source {
            id: 0,
            path: "/x.wav".into(),
            name: "x.wav".into(),
            duration: t(100.0),
            video: None,
            audio: vec![SourceAudio { stream: 0, channels: 1, sample_rate: 48_000, title: None }],
            fingerprint: None,
        });
        let id = p.place_source_at(src, Time::ZERO, 0)[0];
        let mut c = p.clip(id).unwrap().1.clone();
        c.id = 1;
        c.start = t(start);
        c.source_in = t(source_in);
        c.duration = t(duration);
        c
    }

    fn close(a: Time, b: f64) -> bool {
        (a.as_seconds() - b).abs() < 1.0 / 60.0 + 1e-9
    }

    #[test]
    fn runs_respect_threshold_min_length_and_padding() {
        let e = env(10.0, &[(2.0, 3.0), (5.0, 5.3), (7.0, 7.4)]);
        let s = Settings::default();
        let runs = silent_runs(&e, (0.0, 10.0), &s);
        // 1.0 s gap -> padded 0.1 each side; 0.3 s gap is under 0.4; 0.4 s gap
        // passes the minimum but 0.2 s of padding leaves nothing... 0.4-0.2 = 0.2 kept.
        assert_eq!(runs.len(), 2, "{runs:?}");
        assert!((runs[0].0 - 2.1).abs() < 1e-6 && (runs[0].1 - 2.9).abs() < 1e-6, "{runs:?}");
        assert!((runs[1].0 - 7.1).abs() < 1e-6 && (runs[1].1 - 7.3).abs() < 1e-6, "{runs:?}");
        // A louder threshold still sees the gaps; a quieter one sees nothing.
        let quiet = Settings { threshold_db: -80.0, ..s };
        assert!(silent_runs(&e, (0.0, 10.0), &quiet).is_empty());
        // No padding: the whole gap.
        let bare = Settings { padding_seconds: 0.0, ..s };
        let r = silent_runs(&e, (0.0, 10.0), &bare);
        assert!((r[0].0 - 2.0).abs() < 1e-6 && (r[0].1 - 3.0).abs() < 1e-6);
    }

    #[test]
    fn silence_at_the_edge_of_a_piece_keeps_no_padding_there() {
        let e = env(10.0, &[(0.0, 1.0), (9.0, 10.0)]);
        let r = silent_runs(&e, (0.0, 10.0), &Settings::default());
        assert!((r[0].0 - 0.0).abs() < 1e-6 && (r[0].1 - 0.9).abs() < 1e-6, "{r:?}");
        assert!((r[1].0 - 9.1).abs() < 1e-6 && (r[1].1 - 10.0).abs() < 1e-6, "{r:?}");
        // The same gap in the middle of a longer envelope but a range ending
        // there is also an edge.
        let r = silent_runs(&e, (0.5, 9.5), &Settings::default());
        assert!((r[0].0 - 0.5).abs() < 1e-6, "{r:?}");
    }

    #[test]
    fn cuts_map_through_trim_speed_and_position() {
        // Source gap 4.0-5.0 s. The clip plays source 2..8 at timeline 10..
        let e = env(10.0, &[(4.0, 5.0)]);
        let c = clip(10.0, 2.0, 6.0);
        let a = Analysis { envelopes: vec![e.slice(2.0, 8.0)], pieces: vec![piece(c.clone())] };
        let cuts = a.cuts(&Settings::default(), FPS);
        assert_eq!(cuts.len(), 1);
        // Padded source 4.1..4.9 -> timeline 12.1..12.9 (frame snapped inward).
        assert!(close(cuts[0].0, 12.1) && close(cuts[0].1, 12.9), "{cuts:?}");
        assert!(cuts[0].0.as_seconds() >= 12.1 - 1e-9 && cuts[0].1.as_seconds() <= 12.9 + 1e-9);

        // At double speed the same source gap takes half the timeline time.
        let mut fast = c.clone();
        fast.speed = Speed::from_f64(2.0);
        fast.duration = t(3.0);
        let a = Analysis { envelopes: vec![e.slice(2.0, 8.0)], pieces: vec![piece(fast)] };
        let cuts = a.cuts(&Settings::default(), FPS);
        assert!(close(cuts[0].0, 11.05) && close(cuts[0].1, 11.45), "{cuts:?}");
    }

    #[test]
    fn reversed_clips_map_mirrored() {
        // Gap at source 4.0-5.0; the clip plays source 2..8 backwards from 10 s.
        let e = env(10.0, &[(4.0, 5.0)]);
        let mut c = clip(10.0, 2.0, 6.0);
        c.reverse = true;
        let a = Analysis { envelopes: vec![e.slice(2.0, 8.0)], pieces: vec![piece(c)] };
        let cuts = a.cuts(&Settings::default(), FPS);
        // Source 4.1..4.9 plays at (8 - 4.9)..(8 - 4.1) after the start.
        assert!(close(cuts[0].0, 13.1) && close(cuts[0].1, 13.9), "{cuts:?}");
    }

    #[test]
    fn cuts_stay_inside_the_piece_and_on_whole_frames() {
        let e = env(10.0, &[(0.0, 10.0)]);
        let mut c = clip(3.0, 2.0, 4.0);
        c.id = 5;
        let mut p = piece(c);
        p.timeline = (t(4.0), t(5.0)); // a ranged piece
        p.source_range = (3.0, 4.0);
        let a = Analysis { envelopes: vec![e.slice(3.0, 4.0)], pieces: vec![p] };
        let cuts = a.cuts(&Settings { padding_seconds: 0.05, ..Settings::default() }, FPS);
        assert_eq!(cuts.len(), 1);
        let (s, en) = cuts[0];
        assert!(s >= t(4.0) && en <= t(5.0));
        assert_eq!(Time::from_frame(s.to_frame(FPS), FPS), s);
        assert_eq!(Time::from_frame(en.to_frame(FPS), FPS), en);
    }

    #[test]
    fn several_clips_are_cut_only_where_all_are_silent() {
        // Mic silent 2-4, game silent 3-5: only 3-4 is silent in both.
        let mic = clip(0.0, 0.0, 10.0);
        let mut game = clip(0.0, 0.0, 10.0);
        game.id = 2;
        let s = Settings { padding_seconds: 0.0, ..Settings::default() };
        let a = Analysis {
            envelopes: vec![env(10.0, &[(2.0, 4.0)]), env(10.0, &[(3.0, 5.0)])],
            pieces: vec![piece(mic), piece(game)],
        };
        let cuts = a.cuts(&s, FPS);
        assert_eq!(cuts.len(), 1, "{cuts:?}");
        assert!(close(cuts[0].0, 3.0) && close(cuts[0].1, 4.0));
        // Back-to-back clips on one track: a silence over the join is one cut.
        let first = clip(0.0, 0.0, 5.0);
        let mut second = clip(5.0, 0.0, 5.0);
        second.id = 3;
        let a = Analysis {
            envelopes: vec![env(5.0, &[(4.0, 5.0)]), env(5.0, &[(0.0, 1.0)])],
            pieces: vec![piece(first), piece(second)],
        };
        let cuts = a.cuts(&s, FPS);
        assert_eq!(cuts.len(), 1, "{cuts:?}");
        assert!(close(cuts[0].0, 4.0) && close(cuts[0].1, 6.0), "{cuts:?}");
    }

    #[test]
    fn settings_are_clamped() {
        let s = Settings { threshold_db: f32::NAN, min_seconds: -1.0, padding_seconds: 99.0 }.clamped();
        assert_eq!(s.threshold_db, -40.0);
        assert_eq!(s.min_seconds, 0.1);
        assert_eq!(s.padding_seconds, 1.0);
    }

    #[test]
    fn pieces_follow_the_scope() {
        let mut p = Project::new(FPS, 1920, 1080);
        let src = p.add_source(Source {
            id: 0,
            path: "/a.wav".into(),
            name: "a.wav".into(),
            duration: t(20.0),
            video: None,
            audio: vec![SourceAudio { stream: 0, channels: 1, sample_rate: 48_000, title: None }],
            fingerprint: None,
        });
        let ids = p.place_source_at(src, Time::ZERO, 0);
        let scope = Scope { clips: ids.iter().copied().collect(), range: Some((t(5.0), t(8.0))) };
        let ps = pieces(&p, &scope).unwrap();
        assert_eq!(ps.len(), 1);
        assert!((ps[0].source_range.0 - 5.0).abs() < 1e-6 && (ps[0].source_range.1 - 8.0).abs() < 1e-6);
        assert!(pieces(&p, &Scope { clips: BTreeSet::new(), range: None }).is_err());
        let outside = Scope { clips: scope.clips.clone(), range: Some((t(30.0), t(40.0))) };
        assert!(pieces(&p, &outside).is_err());
    }

    #[test]
    fn windows_sit_on_a_fixed_grid_whatever_the_first_timestamp() {
        // On the grid already: nothing dropped.
        assert_eq!(grid_start(0.0), (0.0, 0));
        assert_eq!(grid_start(3.0).1, 0);
        // FFmpeg 9.0's first AAC frame after an edit list: 1024 samples at 48 kHz.
        let (b, skip) = grid_start(1024.0 / 48_000.0);
        assert!((b - 0.03).abs() < 1e-9, "{b}");
        assert_eq!(skip, 139); // 8.67 ms at 16 kHz
        // Float noise just past a boundary does not skip a whole window.
        assert_eq!(grid_start(2.0 + 1e-12).1, 0);
        // Before zero (a priming frame): the grid goes on below 0.
        let (b, skip) = grid_start(-0.0213);
        assert!((b + 0.02).abs() < 1e-9 && skip == 21, "{b} {skip}");
    }

    #[test]
    fn envelope_levels_are_rms_dbfs() {
        let n = RATE as usize; // 1 s
        let loud: Vec<f32> = (0..n).map(|i| (i as f32 * 0.3).sin() * 0.5).collect();
        let e = Envelope::from_samples(0.0, &loud);
        assert_eq!(e.db.len(), 100);
        // A 0.5 amplitude sine is 0.125 mean square = -9 dBFS.
        assert!((e.db[10] + 9.03).abs() < 0.5, "{}", e.db[10]);
        let silent = Envelope::from_samples(0.0, &vec![0.0; n]);
        assert!(silent.db.iter().all(|v| *v == FLOOR_DB));
    }
}

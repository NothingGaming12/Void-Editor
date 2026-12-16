//! The caption job: decode → transcribe → lay out → map to the timeline, on a
//! background thread with progress and cancel.

use crate::layout::{Layout, Word};
use crate::plan::{self, Scope};
use crate::speech::{SpeechMap, fit_words};
use crate::transcribe::{Cancelled, Event, SAMPLE_RATE, Transcriber};
use anyhow::{Result, anyhow};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use void_core::{CaptionItem, Project, Time};
use void_media::AudioDecoder;

/// Longest stretch given to whisper at once, seconds (memory stays at about
/// 40 MB however long the recording is).
pub const CHUNK_SECONDS: f64 = 600.0;
/// A long run is cut where it is quietest within this much of a chunk's end.
pub const SEARCH_SECONDS: f64 = 30.0;

/// Silence added after the last chunk, seconds (see `run`).
pub const TAIL_PAD_SECONDS: f64 = 1.5;

/// What to do.
#[derive(Clone)]
pub struct Request {
    pub project: Arc<Project>,
    pub scope: Scope,
    pub model: PathBuf,
    /// A language code or `auto`.
    pub language: String,
    pub prefer_gpu: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum JobState {
    #[default]
    Loading,
    Transcribing,
    Done,
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub state: JobState,
    /// 0–1 of the audio transcribed.
    pub fraction: f32,
    /// Seconds of audio to transcribe in all.
    pub total_seconds: f64,
    /// Seconds of audio transcribed so far (live, never goes back).
    pub done_seconds: f64,
    /// Words transcribed so far (live).
    pub words: usize,
    /// Whether the model runs on the GPU (known once loaded).
    pub gpu: Option<bool>,
    /// Captions laid out so far. Captions are laid out once all the audio of
    /// a stretch of the timeline is transcribed, so for a single recording
    /// this stays 0 until the end: show [`Progress::words`] while it runs.
    pub captions: usize,
}

impl Progress {
    /// Apply a transcriber event for the chunk that starts `offset` seconds
    /// into the job's audio and is `chunk_seconds` long (whisper's times can
    /// run past it into the padding).
    pub fn apply(&mut self, offset: f64, chunk_seconds: f64, event: Event) {
        let at = match event {
            Event::Window(at) => at,
            Event::Words { count, end } => {
                self.words += count;
                end
            }
        };
        self.reached(offset + at.clamp(0.0, chunk_seconds));
    }

    /// `seconds` of audio are transcribed (never moves back).
    pub fn reached(&mut self, seconds: f64) {
        let total = self.total_seconds.max(1e-3);
        self.done_seconds = seconds.clamp(self.done_seconds, total);
        self.fraction = (self.done_seconds / total).clamp(0.0, 1.0) as f32;
    }
}

/// A running (or finished) job.
pub struct CaptionJob {
    pub progress: Arc<Mutex<Progress>>,
    cancel: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Vec<CaptionItem>>>>,
}

impl CaptionJob {
    pub fn start(request: Request) -> CaptionJob {
        let progress = Arc::new(Mutex::new(Progress::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        let (p, c, r) = (progress.clone(), cancel.clone(), result.clone());
        let p2 = progress.clone();
        void_media::guard::spawn_with(
            "captions",
            "auto captions",
            move || {
                log::info!(
                    "captions: model {}, language {}, {}",
                    request.model.display(),
                    request.language,
                    if request.prefer_gpu { "GPU preferred" } else { "processor only" }
                );
                let t0 = std::time::Instant::now();
                let outcome = run(&request, &p, &c);
                let mut g = p.lock();
                match outcome {
                    Ok(items) => {
                        log::info!("captions: {} in {:.1} s", items.len(), t0.elapsed().as_secs_f64());
                        g.captions = items.len();
                        let total = g.total_seconds;
                        g.reached(total);
                        g.fraction = 1.0;
                        g.state = JobState::Done;
                        *r.lock() = Some(items);
                    }
                    Err(e) if e.is::<Cancelled>() => {
                        log::info!("captions: cancelled");
                        g.state = JobState::Cancelled;
                    }
                    Err(e) => {
                        log::warn!("captions failed: {e:#}");
                        g.state = JobState::Failed(format!("{e:#}"));
                    }
                }
            },
            // Audit bug 3: a panic ends the job as failed, not "Transcribing" forever.
            move |e| {
                log::error!("captions panicked: {e}");
                p2.lock().state = JobState::Failed(e.to_string());
            },
        )
        .expect("spawn captions thread");
        CaptionJob { progress, cancel, result }
    }

    pub fn cancel(&self) {
        if !self.finished() && !self.cancel.swap(true, Ordering::SeqCst) {
            // whisper.cpp reports a cancel mid-run as "failed to encode":
            // this line says it was asked for.
            log::info!("captions: cancel requested");
        }
    }

    pub fn state(&self) -> JobState {
        self.progress.lock().state.clone()
    }

    pub fn finished(&self) -> bool {
        !matches!(self.state(), JobState::Loading | JobState::Transcribing)
    }

    /// The captions, once, when the job is done.
    pub fn take_result(&self) -> Option<Vec<CaptionItem>> {
        self.result.lock().take()
    }
}

impl Drop for CaptionJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// `w` moved `by` seconds (a chunk's words into the span's source time).
fn shifted(w: Word, by: f64) -> Word {
    Word { start: w.start + by, end: w.end + by, at: w.at.map(|t| t + by), ..w }
}

fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::SeqCst) { Err(Cancelled.into()) } else { Ok(()) }
}

/// Where to cut `samples` (a chunk that ends mid-speech) so as to split the
/// recording in its quietest moment: the centre of the lowest-energy 0.5 s
/// window within the last `search` samples (sample index into `samples`).
pub fn quietest_cut(samples: &[f32], search: usize) -> usize {
    let window = (SAMPLE_RATE / 2) as usize;
    let hop = (SAMPLE_RATE / 10) as usize;
    if samples.len() <= window {
        return samples.len();
    }
    let from = samples.len().saturating_sub(search.max(window));
    let mut best = (f64::MAX, samples.len());
    let mut at = from;
    while at + window <= samples.len() {
        let e: f64 = samples[at..at + window].iter().map(|v| (*v as f64) * (*v as f64)).sum();
        if e < best.0 {
            best = (e, at + window / 2);
        }
        at += hop;
    }
    best.1
}

/// Decode `[lo, hi)` seconds of a file's stream as 16 kHz mono. Returns the
/// time of the first sample actually decoded and the samples.
fn decode(path: &std::path::Path, stream: usize, lo: f64, hi: f64, cancel: &AtomicBool) -> Result<(f64, Vec<f32>)> {
    let mut dec = AudioDecoder::open(path, Some(stream), SAMPLE_RATE, 1)?;
    dec.seek(Time::from_seconds(lo))?;
    let mut base = None;
    let mut out: Vec<f32> = Vec::new();
    while let Some(chunk) = dec.next_chunk()? {
        check(cancel)?;
        let t = chunk.time.as_seconds();
        let b = *base.get_or_insert(t.max(lo).min(t));
        // The first chunk may begin a little before the seek target: the
        // samples are contiguous from there, so just keep them.
        out.extend_from_slice(&chunk.samples);
        if b + out.len() as f64 / SAMPLE_RATE as f64 >= hi {
            break;
        }
    }
    let base = base.ok_or_else(|| anyhow!("no audio in {} (stream {stream})", path.display()))?;
    let max = ((hi - base).max(0.0) * SAMPLE_RATE as f64) as usize;
    out.truncate(max.max(1).min(out.len()));
    Ok((base, out))
}

fn run(req: &Request, progress: &Arc<Mutex<Progress>>, cancel: &Arc<AtomicBool>) -> Result<Vec<CaptionItem>> {
    let project = &*req.project;
    let pieces = plan::pieces(project, &req.scope)?;
    let spans = plan::spans(&pieces);
    let total: f64 = spans.iter().map(|s| s.hi - s.lo).sum();
    progress.lock().total_seconds = total;
    let layout = Layout::for_canvas(project.width, project.height);

    // A job cancelled before it got here never loads the model (a load can't
    // be interrupted, and it would hold up the next job's).
    check(cancel)?;
    let transcriber = Transcriber::load(&req.model, req.prefer_gpu)?;
    check(cancel)?;
    {
        let mut g = progress.lock();
        g.gpu = Some(transcriber.gpu);
        g.state = JobState::Transcribing;
    }
    let mut state = transcriber.state()?;
    let dump = crate::dump::Dump::from_env();
    let mut chunk_no = 0usize;
    let mut items: Vec<CaptionItem> = vec![];
    let mut done_seconds = 0.0;
    for span in &spans {
        check(cancel)?;
        let mut words: Vec<Word> = vec![];
        let mut start = span.lo;
        while start < span.hi - 0.05 {
            check(cancel)?;
            let end = (start + CHUNK_SECONDS).min(span.hi);
            let (base, mut pcm) = decode(&span.path, span.stream, start, end, cancel)?;
            let last = end >= span.hi - 0.05;
            if !last {
                pcm.truncate(quietest_cut(&pcm, (SEARCH_SECONDS * SAMPLE_RATE as f64) as usize));
            }
            let chunk_seconds = pcm.len() as f64 / SAMPLE_RATE as f64;
            if chunk_seconds < 0.2 {
                break;
            }
            if let Some(d) = &dump {
                d.audio(chunk_no, &span.path, span.stream, start, end, base, &pcm);
            }
            let (p, offset) = (progress.clone(), done_seconds);
            let on_event = move |e: Event| p.lock().apply(offset, chunk_seconds, e);
            // whisper.cpp stops decoding when less than a second is left past
            // its last timestamp, so speech in the final second of the audio
            // is never transcribed: give it silence to run into.
            let padded: Vec<f32>;
            let audio = if last {
                padded = pcm
                    .iter()
                    .copied()
                    .chain(std::iter::repeat_n(0.0, (TAIL_PAD_SECONDS * SAMPLE_RATE as f64) as usize))
                    .collect();
                &padded[..]
            } else {
                &pcm[..]
            };
            let mut found = transcriber.run(&mut state, audio, &req.language, on_event, cancel.clone())?;
            if let Some(d) = &dump {
                d.whisper(chunk_no, &crate::transcribe::raw_segments(&state));
            }
            // whisper's times can run past the audio it was given.
            for w in &mut found {
                w.start = w.start.clamp(0.0, chunk_seconds);
                w.end = w.end.clamp(w.start, chunk_seconds);
                w.at = w.at.map(|t| t.clamp(0.0, chunk_seconds));
            }
            // Its word spans cover the pauses around them: move each word onto
            // the sound it is (see `speech`).
            let map = SpeechMap::from_pcm(&pcm, SAMPLE_RATE);
            if let Some(d) = &dump {
                d.words(chunk_no, "words", &found);
                d.speech(chunk_no, &map);
            }
            fit_words(&mut found, &map);
            if let Some(d) = &dump {
                d.words(chunk_no, "fitted", &found);
            }
            chunk_no += 1;
            for (a, b) in map.uncovered(&found) {
                log::info!("captions: speech without words at {:.2}..{:.2} s", a + base, b + base);
            }
            words.extend(found.into_iter().map(|w| shifted(w, base)));
            done_seconds += chunk_seconds;
            progress.lock().reached(done_seconds);
            start = base + chunk_seconds;
        }
        for &i in &span.pieces {
            if let Some(d) = &dump {
                let own: Vec<Word> = plan::words_in(&pieces[i], &words).into_iter().cloned().collect();
                d.phrases(i, &crate::layout::phrases(&own, &layout));
            }
            items.extend(plan::captions_for_piece(&pieces[i], &words, &layout, project.frame_rate));
        }
        progress.lock().captions = items.len();
    }
    // One track: no caption may overlap the next, across pieces too.
    plan::tidy(&mut items);
    if let Some(d) = &dump {
        d.captions(&items);
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_moves_with_windows_and_words_and_never_back() {
        let mut p = Progress { total_seconds: 400.0, ..Default::default() };
        assert_eq!((p.fraction, p.words, p.captions), (0.0, 0, 0));
        // First chunk: 0..300 s.
        p.apply(0.0, 300.0, Event::Window(0.0));
        p.apply(0.0, 300.0, Event::Words { count: 1, end: 1.2 });
        p.apply(0.0, 300.0, Event::Words { count: 2, end: 2.0 });
        assert_eq!(p.words, 3);
        assert!((p.done_seconds - 2.0).abs() < 1e-9);
        assert!((p.fraction - 0.005).abs() < 1e-6, "{}", p.fraction);
        // The next window starts a little before the last word ended: no step back.
        p.apply(0.0, 300.0, Event::Window(1.5));
        assert!((p.done_seconds - 2.0).abs() < 1e-9);
        p.apply(0.0, 300.0, Event::Window(30.0));
        assert!((p.done_seconds - 30.0).abs() < 1e-9);
        // A word timestamp in the tail padding stays inside the chunk.
        p.apply(0.0, 300.0, Event::Words { count: 1, end: 301.0 });
        assert!((p.done_seconds - 300.0).abs() < 1e-9);
        // Second chunk, offset 300 s: positions add up across chunks.
        p.apply(300.0, 100.0, Event::Window(50.0));
        assert!((p.fraction - 350.0 / 400.0).abs() < 1e-6);
        p.reached(400.0);
        assert_eq!(p.fraction, 1.0);
        // Never past the end.
        p.reached(500.0);
        assert_eq!(p.done_seconds, 400.0);
        assert_eq!(p.words, 4);
    }

    #[test]
    fn long_runs_are_cut_in_the_quietest_moment() {
        let rate = SAMPLE_RATE as usize;
        // 60 s of a steady tone with a gap of near-silence at 52 s.
        let mut s: Vec<f32> = (0..60 * rate).map(|i| ((i as f32) * 0.05).sin() * 0.5).collect();
        for v in &mut s[52 * rate..53 * rate] {
            *v *= 0.001;
        }
        let cut = quietest_cut(&s, 30 * rate) as f64 / rate as f64;
        assert!((52.2..52.8).contains(&cut), "{cut}");
        // Nothing quiet in the search window: it still returns a valid index.
        let flat: Vec<f32> = vec![0.3; 20 * rate];
        assert!(quietest_cut(&flat, 5 * rate) <= flat.len());
        // Shorter than a window: the whole thing.
        assert_eq!(quietest_cut(&flat[..100], 5 * rate), 100);
    }
}

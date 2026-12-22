//! The caption job: decode → transcribe → lay out → map to the timeline, on a
//! background thread with progress and cancel.

use crate::gate::{Gate, Voice};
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
/// The same when whisper has a prompt (the user's words): it is read at the
/// start of a stretch and fades as text accumulates, so it is given again
/// this often.
pub const PROMPTED_CHUNK_SECONDS: f64 = 120.0;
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
    /// The user's names, terms and corrections.
    pub vocabulary: crate::Vocabulary,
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

/// whisper's words for the packed audio of one chunk (see [`Gate`]) at their
/// times in the chunk, kept inside it (whisper's times can run past the audio
/// it was given, into the padding).
pub fn to_recording(found: Vec<Word>, gate: &Gate, chunk_seconds: f64) -> Vec<Word> {
    found
        .into_iter()
        .map(|w| {
            let mut w = gate.word_to_real(w);
            w.start = w.start.clamp(0.0, chunk_seconds);
            w.end = w.end.clamp(w.start, chunk_seconds);
            w.at = w.at.map(|t| t.clamp(0.0, chunk_seconds));
            w
        })
        .collect()
}

/// Drop the words whisper made up (see [`crate::clean`]): first those heard
/// in silence, then loops and bursts. Returns how many of each kind.
pub fn drop_made_up(words: &mut Vec<Word>, voice: &Voice) -> (usize, usize) {
    let silent = crate::clean::drop_unvoiced(words, voice);
    let loops = crate::clean::drop_loops(words) + crate::clean::drop_bursts(words);
    (silent, loops)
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

/// Chunks that end this close to the span's end are its last, seconds.
pub const END_SLACK_SECONDS: f64 = 0.05;

/// The audio one read of `[lo, hi)` returned.
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded {
    /// The source time of its first sample, seconds.
    pub base: f64,
    /// 16 kHz mono samples, at most up to `hi`.
    pub pcm: Vec<f32>,
    /// The stream ended before `hi`: there is no audio after these samples.
    pub ended: bool,
}

impl Decoded {
    /// Seconds of audio held.
    pub fn seconds(&self) -> f64 {
        self.pcm.len() as f64 / SAMPLE_RATE as f64
    }
}

/// Decode `[lo, hi)` seconds of a file's stream as 16 kHz mono. `None` when
/// the stream has no audio at or after `lo` (it ended before, or it holds
/// none); a stream that ends inside the range returns what there is, marked
/// [`Decoded::ended`].
fn decode(path: &std::path::Path, stream: usize, lo: f64, hi: f64, cancel: &AtomicBool) -> Result<Option<Decoded>> {
    let mut dec = AudioDecoder::open(path, Some(stream), SAMPLE_RATE, 1)?;
    dec.seek(Time::from_seconds(lo))?;
    let mut base = None;
    let mut out: Vec<f32> = Vec::new();
    let mut ended = true;
    while let Some(chunk) = dec.next_chunk()? {
        check(cancel)?;
        let t = chunk.time.as_seconds();
        let b = *base.get_or_insert(t.max(lo).min(t));
        // The first chunk may begin a little before the seek target: the
        // samples are contiguous from there, so just keep them.
        out.extend_from_slice(&chunk.samples);
        if b + out.len() as f64 / SAMPLE_RATE as f64 >= hi {
            ended = false;
            break;
        }
    }
    let Some(base) = base else { return Ok(None) };
    let max = ((hi - base).max(0.0) * SAMPLE_RATE as f64) as usize;
    out.truncate(max.max(1).min(out.len()));
    Ok(Some(Decoded { base, pcm: out, ended }))
}

/// How a span's audio was walked by [`walk_span`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Walked {
    /// Where the stream's audio ends, source seconds, when that is before the
    /// span's end (`None`: the audio covers the span). Nothing is heard past
    /// it, so no caption may reach past it either.
    pub audio_end: Option<f64>,
    /// Any audio at all was found in the span.
    pub found: bool,
    /// Chunks handed on.
    pub chunks: usize,
}

/// Walk `[lo, hi)` of a stream in chunks of at most `longest` seconds:
/// `read(start, end)` decodes a range (see [`decode`]), `each(chunk, last)`
/// gets each chunk's audio. A chunk that does not end the span is cut where
/// it is quietest, and the next one starts there.
///
/// The end of the stream ends the walk: audio that stops before the clip's
/// video does is the end of what can be heard, never an error. Requests stay
/// inside the span; a read that comes back short (or empty, past the end of
/// the stream) is taken as the end of the audio and recorded in
/// [`Walked::audio_end`].
pub fn walk_span(
    lo: f64,
    hi: f64,
    longest: f64,
    mut read: impl FnMut(f64, f64) -> Result<Option<Decoded>>,
    mut each: impl FnMut(Decoded, bool) -> Result<()>,
) -> Result<Walked> {
    let mut walked = Walked::default();
    let mut start = lo;
    while start < hi - END_SLACK_SECONDS {
        let end = (start + longest).min(hi);
        let Some(mut chunk) = read(start, end)? else {
            // Nothing from `start` on: the stream ended exactly there.
            walked.audio_end = Some(start);
            break;
        };
        walked.found = true;
        let last = chunk.ended || end >= hi - END_SLACK_SECONDS;
        if !last {
            chunk.pcm.truncate(quietest_cut(&chunk.pcm, (SEARCH_SECONDS * SAMPLE_RATE as f64) as usize));
        }
        let (base, seconds) = (chunk.base, chunk.seconds());
        if chunk.ended && base + seconds < hi {
            walked.audio_end = Some((base + seconds).max(lo));
        }
        if seconds < 0.2 {
            break;
        }
        each(chunk, last)?;
        walked.chunks += 1;
        if last {
            break;
        }
        start = base + seconds;
    }
    Ok(walked)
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
    let prompt = req.vocabulary.prompt();
    let longest = if prompt.is_some() { PROMPTED_CHUNK_SECONDS } else { CHUNK_SECONDS };
    let dump = crate::dump::Dump::from_env();
    let mut chunk_no = 0usize;
    let mut items: Vec<CaptionItem> = vec![];
    let mut done_seconds = 0.0;
    // The first span with no audio at all (for the message).
    let mut no_audio: Option<&plan::Span> = None;
    let mut heard_any = false;
    for span in &spans {
        check(cancel)?;
        let mut words: Vec<Word> = vec![];
        // The range last asked for (the dump records it with each chunk).
        let requested = std::cell::Cell::new((span.lo, span.lo));
        let read = |start: f64, end: f64| {
            check(cancel)?;
            requested.set((start, end));
            decode(&span.path, span.stream, start, end, cancel)
        };
        let walked = walk_span(span.lo, span.hi, longest, read, |chunk, _last| {
            check(cancel)?;
            let (start, end) = requested.get();
            let Decoded { base, pcm, .. } = chunk;
            let chunk_seconds = pcm.len() as f64 / SAMPLE_RATE as f64;
            if let Some(d) = &dump {
                d.audio(chunk_no, &span.path, span.stream, start, end, base, &pcm);
            }
            // whisper hears only the voiced regions (see `gate`).
            let voice = Voice::find(&pcm, SAMPLE_RATE);
            let gate = if std::env::var_os("VOID_CAPTIONS_NO_GATE").is_some() {
                Gate::new(&Voice::everywhere(chunk_seconds), pcm.len(), SAMPLE_RATE)
            } else {
                Gate::new(&voice, pcm.len(), SAMPLE_RATE)
            };
            let mut audio = gate.pack(&pcm);
            if let Some(d) = &dump {
                d.gate(chunk_no, &voice, &gate);
            }
            let raw = if audio.is_empty() {
                // Nothing voiced at all: nothing was said.
                log::info!("captions: no voice in {:.1}..{:.1} s", base, base + chunk_seconds);
                vec![]
            } else {
                let (p, offset, map) = (progress.clone(), done_seconds, gate.clone());
                // whisper's times are in the packed audio; progress is in the recording's.
                let on_event = move |e: Event| {
                    let e = match e {
                        Event::Window(at) => Event::Window(map.to_real(at)),
                        Event::Words { count, end } => Event::Words { count, end: map.to_real(end) },
                    };
                    p.lock().apply(offset, chunk_seconds, e)
                };
                // whisper.cpp stops decoding when less than a second is left
                // past its last timestamp, so speech in the final second of the
                // audio is never transcribed: give it silence to run into. Every
                // chunk needs it once gated (its audio ends right after a word).
                audio.extend(std::iter::repeat_n(0.0, (TAIL_PAD_SECONDS * SAMPLE_RATE as f64) as usize));
                let found =
                    transcriber.run(&mut state, &audio, &req.language, prompt.as_deref(), on_event, cancel.clone())?;
                if let Some(d) = &dump {
                    d.whisper(chunk_no, &crate::transcribe::raw_segments(&state));
                }
                found
            };
            drop(audio);
            let mut found = to_recording(raw, &gate, chunk_seconds);
            if let Some(d) = &dump {
                d.words(chunk_no, "words", &found);
            }
            if std::env::var_os("VOID_CAPTIONS_NO_CLEAN").is_none() {
                let (silent, loops) = drop_made_up(&mut found, &voice);
                if silent + loops > 0 {
                    log::info!("captions: dropped {silent} words heard in silence and {loops} repeated in a loop");
                }
            }
            // Its word spans cover the pauses around them: move each word onto
            // the sound it is (see `speech`).
            let map = SpeechMap::from_pcm(&pcm, SAMPLE_RATE);
            if let Some(d) = &dump {
                d.words(chunk_no, "kept", &found);
                d.speech(chunk_no, &map);
            }
            fit_words(&mut found, &map);
            // Last, so nothing above mistakes a correction for something heard.
            let fixed = req.vocabulary.apply(&mut found);
            if fixed > 0 {
                log::info!("captions: the user's words changed {fixed} places");
            }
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
            Ok(())
        })?;
        if !walked.found {
            log::info!("captions: no audio in {} (stream {}) at {:.2} s", span.path.display(), span.stream, span.lo);
            no_audio.get_or_insert(span);
            continue;
        }
        heard_any = true;
        if let Some(end) = walked.audio_end {
            log::info!(
                "captions: the audio of {} (stream {}) ends at {end:.2} s, before {:.2} s: nothing after it is captioned",
                span.path.display(),
                span.stream,
                span.hi
            );
            // Progress counts the audio there is.
            let mut g = progress.lock();
            g.total_seconds = (g.total_seconds - (span.hi - end)).max(done_seconds);
            g.reached(done_seconds);
        }
        for &i in &span.pieces {
            // A clip whose audio ends early: its captions end with the audio.
            let piece = match walked.audio_end {
                Some(end) => match plan::clamp_to_audio(&pieces[i], end) {
                    Some(p) => std::borrow::Cow::Owned(p),
                    None => continue,
                },
                None => std::borrow::Cow::Borrowed(&pieces[i]),
            };
            if let Some(d) = &dump {
                let own: Vec<Word> = plan::words_in(&piece, &words).into_iter().cloned().collect();
                d.phrases(i, &crate::layout::phrases(&own, &layout));
            }
            items.extend(plan::captions_for_piece(&piece, &words, &layout, project.frame_rate));
        }
        progress.lock().captions = items.len();
    }
    // No audio anywhere in what was asked for: the same message as ever.
    if let (false, Some(span)) = (heard_any, no_audio) {
        return Err(anyhow!("no audio in {} (stream {})", span.path.display(), span.stream));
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

    const RATE: f64 = SAMPLE_RATE as f64;

    /// A gated mic: digital silence with a loud tone for each `(from, to)`.
    fn mic(seconds: f64, loud: &[(f64, f64)]) -> Vec<f32> {
        (0..(seconds * RATE) as usize)
            .map(|i| {
                let t = i as f64 / RATE;
                let on = loud.iter().any(|&(a, b)| t >= a && t < b);
                if on { (0.3 * (t * 2.0 * std::f64::consts::PI * 220.0).sin()) as f32 } else { 0.0 }
            })
            .collect()
    }

    /// The test's inverse of [`Gate::to_real`]: where a recording time is in
    /// the packed audio.
    fn to_packed(g: &Gate, t: f64) -> f64 {
        let s = (t * RATE) as usize;
        let p = g.pieces.iter().find(|p| s >= p.real && s <= p.real + p.len).expect("a voiced time");
        (p.packed + (s - p.real)) as f64 / RATE
    }

    /// What whisper returns for `said` (text, onset, end in the recording):
    /// contiguous token spans in the packed audio (each word starts where the
    /// last ended) and an alignment time just after each onset.
    fn fake_whisper(g: &Gate, said: &[(&str, f64, f64)]) -> Vec<Word> {
        let mut last = 0.0;
        said.iter()
            .map(|&(t, a, b)| {
                let (pa, pb) = (to_packed(g, a), to_packed(g, b));
                let w = Word::heard(t, last, pb, (pa + 0.08).min(pb));
                last = pb;
                w
            })
            .collect()
    }

    /// The job's steps after whisper, for one chunk: back to the recording,
    /// drop what was made up, fit onto the speech, lay out.
    fn settle(pcm: &[f32], voice: &Voice, gate: &Gate, found: Vec<Word>) -> (Vec<Word>, Vec<crate::Phrase>) {
        let seconds = pcm.len() as f64 / RATE;
        let mut words = to_recording(found, gate, seconds);
        drop_made_up(&mut words, voice);
        fit_words(&mut words, &SpeechMap::from_pcm(pcm, SAMPLE_RATE));
        let phrases = crate::layout::phrases(&words, &Layout::landscape());
        (words, phrases)
    }

    fn phrase_words(phrases: &[crate::Phrase]) -> Vec<String> {
        phrases.iter().flat_map(|p| p.words.iter().map(|w| p.text[w.from..w.to].to_string())).collect()
    }

    fn check_order(words: &[Word], phrases: &[crate::Phrase]) {
        assert!(words.windows(2).all(|p| p[0].end <= p[1].start + 1e-9), "{words:?}");
        assert!(phrases.windows(2).all(|p| p[0].end <= p[1].start + 1e-9));
    }

    /// The bug report: a 40 s silence on a gated mic between two sentences.
    /// Given the whole chunk, whisper fills the silence with "you you you ..."
    /// and shows it with the next sentence. Gated, whisper never hears the
    /// silence, and word times are the recording's.
    #[test]
    fn a_long_silence_is_never_heard_and_times_map_back() {
        let said = [("Okay", 1.0, 1.3), ("let's", 1.4, 1.7), ("go.", 1.8, 2.2), ("The", 42.0, 42.2)];
        let said = [said.as_slice(), &[("heck", 42.3, 42.6), ("is", 42.7, 42.8), ("that?", 42.9, 43.3)]].concat();
        let pcm = mic(45.0, &said.iter().map(|w| (w.1, w.2)).collect::<Vec<_>>());
        let voice = Voice::find(&pcm, SAMPLE_RATE);
        let gate = Gate::new(&voice, pcm.len(), SAMPLE_RATE);
        assert_eq!(gate.pieces.len(), 2);
        assert!(gate.packed_len() < pcm.len() / 8, "whisper hears about 4 s of 45");
        let (words, phrases) = settle(&pcm, &voice, &gate, fake_whisper(&gate, &said));
        assert_eq!(phrase_words(&phrases), said.iter().map(|w| w.0).collect::<Vec<_>>());
        // Every word sits on its own sound in the recording.
        for (w, s) in words.iter().zip(&said) {
            assert!(w.start >= s.1 - 0.03 && w.end <= s.2 + 0.03, "{w:?} {s:?}");
        }
        assert_eq!(phrases.len(), 2, "the silence still splits the captions");
        check_order(&words, &phrases);
    }

    /// whisper loops on a word anyway (at the edge of a voiced region, where
    /// the gate leaves a little quiet): one copy stays, and it stays out of
    /// the sentence after it.
    #[test]
    fn a_word_looping_at_a_region_edge_is_cut_to_one_copy() {
        let said = [("Okay", 1.0, 1.3), ("let's", 1.4, 1.7), ("go.", 1.8, 2.2), ("The", 42.0, 42.2)];
        let said = [said.as_slice(), &[("heck", 42.3, 42.6), ("is", 42.7, 42.8), ("that?", 42.9, 43.3)]].concat();
        let pcm = mic(45.0, &said.iter().map(|w| (w.1, w.2)).collect::<Vec<_>>());
        let voice = Voice::find(&pcm, SAMPLE_RATE);
        let gate = Gate::new(&voice, pcm.len(), SAMPLE_RATE);
        let mut found = fake_whisper(&gate, &said);
        let edge = gate.pieces[1].packed as f64 / RATE;
        let looped = (0..15).map(|i| Word::heard("you", edge + i as f64 * 0.01, edge + 0.1, edge + 0.05));
        found.splice(3..3, looped);
        let (words, phrases) = settle(&pcm, &voice, &gate, found);
        assert_eq!(phrase_words(&phrases), ["Okay", "let's", "go.", "you", "The", "heck", "is", "that?"]);
        for (w, s) in words.iter().filter(|w| w.text != "you").zip(&said) {
            assert!(w.start >= s.1 - 0.03 && w.end <= s.2 + 0.03, "{w:?} {s:?}");
        }
        check_order(&words, &phrases);
    }

    /// whisper copies an earlier sentence again and again over sound with no
    /// silence to cut (game audio under the voice): one copy stays.
    #[test]
    fn a_repeated_earlier_sentence_keeps_one_copy() {
        let pcm: Vec<f32> = (0..(20.0 * RATE) as usize).map(|i| ((i as f32) * 0.07).sin() * 0.2).collect();
        let voice = Voice::find(&pcm, SAMPLE_RATE);
        let gate = Gate::new(&voice, pcm.len(), SAMPLE_RATE);
        assert!(voice.everywhere && gate.is_whole(pcm.len()));
        let sentence = ["I'm", "so", "bad", "at", "this."];
        let mut found = vec![];
        for copy in 0..8 {
            for (k, t) in sentence.iter().enumerate() {
                let s = 2.0 + copy as f64 * 1.5 + k as f64 * 0.3;
                found.push(Word::heard(t, s, s + 0.3, s + 0.1));
            }
        }
        found.push(Word::heard("Next.", 15.0, 15.4, 15.1));
        let (words, phrases) = settle(&pcm, &voice, &gate, found);
        assert_eq!(phrase_words(&phrases), ["I'm", "so", "bad", "at", "this.", "Next."]);
        check_order(&words, &phrases);
    }

    /// Real repeats survive the whole pipeline.
    #[test]
    fn real_repeats_survive() {
        let said: Vec<(&str, f64, f64)> = ["No,", "no,", "no,", "no,", "no.", "Wait", "wait", "wait."]
            .iter()
            .enumerate()
            .map(|(i, t)| (*t, 3.0 + i as f64 * 0.35, 3.0 + i as f64 * 0.35 + 0.25))
            .collect();
        let pcm = mic(30.0, &said.iter().map(|w| (w.1, w.2)).chain([(25.0, 26.0)]).collect::<Vec<_>>());
        let voice = Voice::find(&pcm, SAMPLE_RATE);
        let gate = Gate::new(&voice, pcm.len(), SAMPLE_RATE);
        let mut all = said.clone();
        all.push(("End.", 25.0, 26.0));
        let (words, phrases) = settle(&pcm, &voice, &gate, fake_whisper(&gate, &all));
        assert_eq!(phrase_words(&phrases), all.iter().map(|w| w.0).collect::<Vec<_>>());
        check_order(&words, &phrases);
    }

    /// Words at the very edges of the voiced regions (and of the recording)
    /// map back exactly, the last word included.
    #[test]
    fn words_at_region_edges_map_back() {
        let said = [("Start", 0.0, 0.4), ("middle", 10.0, 10.5), ("end", 19.6, 20.0)];
        let pcm = mic(20.0, &said.iter().map(|w| (w.1, w.2)).collect::<Vec<_>>());
        let voice = Voice::find(&pcm, SAMPLE_RATE);
        let gate = Gate::new(&voice, pcm.len(), SAMPLE_RATE);
        assert_eq!(gate.pieces.len(), 3);
        for &(_, a, b) in &said {
            assert!((gate.to_real(to_packed(&gate, a)) - a).abs() < 1e-3);
            assert!((gate.to_real(to_packed(&gate, b)) - b).abs() < 1e-3);
        }
        // whisper's last timestamp runs into the padding after the audio.
        let mut found = fake_whisper(&gate, &said);
        found[2].end += 1.0;
        let (words, phrases) = settle(&pcm, &voice, &gate, found);
        assert_eq!(phrase_words(&phrases), ["Start", "middle", "end"]);
        assert!(words[2].end <= 20.0 + 1e-9 && words[2].start >= 19.6 - 0.03, "{words:?}");
        assert!((words[1].start - 10.0).abs() < 0.03, "{words:?}");
    }

    /// Randomized: talking with pauses short and long, on a gated mic. Every
    /// word said reaches exactly one caption, in order, without overlaps, and
    /// sits on its own sound.
    #[test]
    fn every_word_said_reaches_one_caption_through_the_gate() {
        let vocab = ["no", "yes", "okay", "that", "is", "wild", "go", "what", "so", "the", "game", "bro"];
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rand = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for _ in 0..40 {
            let mut said: Vec<(String, f64, f64)> = vec![];
            let mut t = 0.2 + rand(30) as f64 / 10.0;
            for _ in 0..1 + rand(8) {
                // An utterance: a few words, then a pause of 0.4 to 20 s.
                let mut prev = "";
                let count = 1 + rand(7);
                for k in 0..count {
                    let mut word = vocab[rand(vocab.len() as u64) as usize];
                    if word == prev {
                        word = "and";
                    }
                    prev = word;
                    let len = 0.15 + rand(30) as f64 / 100.0;
                    let end = k + 1 == count;
                    said.push((if end { format!("{word}.") } else { word.to_string() }, t, t + len));
                    t += len + 0.05 + rand(10) as f64 / 100.0;
                }
                t += 0.4 + if rand(2) == 0 { rand(20) as f64 / 10.0 } else { rand(200) as f64 / 10.0 };
            }
            let seconds = t + rand(30) as f64 / 10.0;
            let pcm = mic(seconds, &said.iter().map(|w| (w.1, w.2)).collect::<Vec<_>>());
            let voice = Voice::find(&pcm, SAMPLE_RATE);
            let gate = Gate::new(&voice, pcm.len(), SAMPLE_RATE);
            let script: Vec<(&str, f64, f64)> = said.iter().map(|w| (w.0.as_str(), w.1, w.2)).collect();
            let packed = gate.pack(&pcm);
            assert_eq!(packed.len(), gate.packed_len());
            let (words, phrases) = settle(&pcm, &voice, &gate, fake_whisper(&gate, &script));
            let want: Vec<&str> = said.iter().map(|w| w.0.as_str()).collect();
            assert_eq!(phrase_words(&phrases), want, "{said:?}");
            check_order(&words, &phrases);
            for (w, s) in words.iter().zip(&said) {
                assert!(w.start >= s.1 - 0.05 && w.end <= s.2 + 0.05, "{w:?} {s:?}");
            }
        }
    }

    /// A stand-in for [`decode`] on a stream holding `audio` seconds of sound:
    /// what is there of `[start, end)`, `None` from the end of the stream on.
    /// `short_by` seconds are left off each read that does not end the
    /// stream, like a decoder that returns fewer samples than asked.
    fn stream(audio: f64, short_by: f64) -> impl FnMut(f64, f64) -> Result<Option<Decoded>> {
        move |start, end| {
            if start >= audio {
                return Ok(None);
            }
            let ended = audio < end;
            let stop = if ended { audio } else { end - short_by };
            let n = ((stop - start) * RATE).round() as usize;
            Ok(Some(Decoded { base: start, pcm: vec![0.1; n], ended }))
        }
    }

    /// Walk `[lo, hi)` over a stream of `audio` seconds: what was walked
    /// and each chunk's (start, seconds, last).
    fn walk(lo: f64, hi: f64, audio: f64, short_by: f64) -> (Walked, Vec<(f64, f64, bool)>) {
        let mut got = vec![];
        let w = walk_span(lo, hi, CHUNK_SECONDS, stream(audio, short_by), |c, last| {
            got.push((c.base, c.seconds(), last));
            Ok(())
        })
        .unwrap();
        (w, got)
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-3
    }

    /// The bug report: the audio ends before the video by any amount. The walk
    /// stops at the end of the audio, hands on all of it once, and says where
    /// it ended; it never reads past it or fails.
    #[test]
    fn audio_shorter_than_the_video_ends_the_walk() {
        for short in [0.01, 0.06, 1.0, 10.0] {
            let (w, got) = walk(0.0, 22.0, 22.0 - short, 0.0);
            assert_eq!(got.len(), 1, "{short}: {got:?}");
            assert!(got[0].2, "the chunk that ends the audio is the last");
            assert!(near(got[0].1, 22.0 - short), "{short}: {got:?}");
            assert!(w.found);
            assert!(near(w.audio_end.unwrap(), 22.0 - short), "{short}: {w:?}");
        }
    }

    /// A recording longer than a chunk whose audio ends early, in the second
    /// chunk or exactly where the first one was cut: the walk ends there too.
    #[test]
    fn a_long_recording_whose_audio_ends_early() {
        let (w, got) = walk(0.0, 1300.0, 1250.0, 0.0);
        assert_eq!(got.len(), 3, "{got:?}");
        assert!(got.iter().take(2).all(|c| !c.2) && got[2].2);
        // Contiguous, and all the audio once.
        assert!(got.windows(2).all(|p| near(p[0].0 + p[0].1, p[1].0)), "{got:?}");
        assert!(near(got[2].0 + got[2].1, 1250.0));
        assert!(near(w.audio_end.unwrap(), 1250.0));
        // The audio ends inside the second chunk's range.
        let mut asked = vec![];
        let mut inner = stream(600.0, 0.0);
        let read = |a: f64, b: f64| {
            asked.push((a, b));
            inner(a, b)
        };
        let w = walk_span(0.0, 700.0, CHUNK_SECONDS, read, |_, _| Ok(())).unwrap();
        assert_eq!((w.found, w.chunks), (true, 2));
        assert!(near(w.audio_end.unwrap(), 600.0), "{w:?}");
        assert!(asked.iter().all(|&(a, b)| a < b && b <= 700.0), "never past the span: {asked:?}");
        // The stream ends exactly where the first chunk was cut: the next read
        // is empty, which ends the walk there.
        let mut first = true;
        let read = |a: f64, b: f64| {
            if !std::mem::take(&mut first) {
                return Ok(None);
            }
            Ok(Some(Decoded { base: a, pcm: vec![0.1; ((b - a) * RATE) as usize], ended: false }))
        };
        let w = walk_span(0.0, 700.0, CHUNK_SECONDS, read, |_, _| Ok(())).unwrap();
        assert_eq!((w.found, w.chunks), (true, 1));
        let end = w.audio_end.unwrap();
        assert!(end > 560.0 && end < 600.0, "at the cut: {w:?}");
    }

    /// Audio that covers the video (or runs on past it) gives the very same
    /// chunks as before: nothing is cut, no end is recorded.
    #[test]
    fn audio_covering_the_span_changes_nothing() {
        for audio in [22.0, 22.04, 25.0, 100.0] {
            let (w, got) = walk(0.0, 22.0, audio, 0.0);
            assert_eq!(w.audio_end, None, "{audio}");
            assert_eq!(got.len(), 1);
            assert!(near(got[0].1, 22.0) || (audio < 22.0 && near(got[0].1, audio)), "{audio}: {got:?}");
        }
        // Longer than a chunk: cut in the quietest moment as ever.
        let (w, got) = walk(0.0, 700.0, 800.0, 0.0);
        assert_eq!((w.audio_end, got.len()), (None, 2));
        assert!(near(got[1].0 + got[1].1, 700.0));
    }

    /// A trimmed clip: only its part of the audio is read, and the end of the
    /// audio inside it (or before it) is found.
    #[test]
    fn trimmed_clips_read_only_their_part() {
        let (w, got) = walk(5.0, 15.0, 30.0, 0.0);
        assert_eq!((w.audio_end, got.len()), (None, 1));
        assert!(near(got[0].0, 5.0) && near(got[0].1, 10.0));
        let (w, got) = walk(5.0, 15.0, 10.0, 0.0);
        assert!(near(w.audio_end.unwrap(), 10.0) && near(got[0].1, 5.0));
        // Wholly past the end of the audio: nothing found, no error.
        let (w, got) = walk(12.0, 20.0, 10.0, 0.0);
        assert!(!w.found && got.is_empty());
    }

    /// No audio at all: nothing is found (the job then gives its "no audio"
    /// message), and nothing fails along the way.
    #[test]
    fn empty_audio_finds_nothing() {
        let (w, got) = walk(0.0, 10.0, 0.0, 0.0);
        assert_eq!(w, Walked { audio_end: Some(0.0), found: false, chunks: 0 });
        assert!(got.is_empty());
    }

    /// A decoder that returns fewer samples than asked (without saying the
    /// stream ended) is read on from where it stopped, and the walk still
    /// ends: at the end of the audio, or at the span's end.
    #[test]
    fn short_reads_are_tolerated() {
        let (w, got) = walk(0.0, 1300.0, 1250.0, 3.0);
        assert!(near(w.audio_end.unwrap(), 1250.0), "{w:?}");
        assert!(got.windows(2).all(|p| near(p[0].0 + p[0].1, p[1].0)));
        assert!(got.last().unwrap().2);
        let (w, _) = walk(0.0, 1300.0, 2000.0, 0.01);
        assert!(w.audio_end.is_none());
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

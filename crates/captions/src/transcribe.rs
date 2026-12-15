//! whisper.cpp through `whisper-rs`: PCM in, timed words out.

use crate::layout::Word;
use anyhow::{Context as _, Result, anyhow};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState};

/// The sample rate whisper expects.
pub const SAMPLE_RATE: u32 = 16_000;

/// Returned when the cancel flag stopped the run.
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// Live progress from inside one [`Transcriber::run`], on the calling thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// whisper started its next 30 s window at this many seconds into the audio.
    Window(f64),
    /// whisper finished `count` words; the last ends this many seconds in.
    Words { count: usize, end: f64 },
}

/// Held while whisper.cpp creates a context. ggml's Vulkan backend is not
/// safe to initialise from two threads: `ggml_vk_get_device` publishes the
/// device in a global before it is built (pipelines first, its buffer type
/// last), so a second model loading on the GPU meanwhile gets the half-built
/// device and calls a null function (`ggml_backend_buft_get_alignment` from
/// `ggml_backend_alloc_ctx_tensors_from_buft`, a segfault right after
/// `whisper_model_load`). Two loads overlap when a cancelled job is still
/// loading its model (a load can't be interrupted) as the next job starts,
/// e.g. after opening another project, and in the tests. Creating contexts
/// one at a time costs nothing: jobs run one at a time anyway.
static CREATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A loaded model.
pub struct Transcriber {
    ctx: WhisperContext,
    /// Whether the model runs on the GPU (Vulkan) rather than the CPU.
    pub gpu: bool,
}

impl Transcriber {
    /// Load `model`. With `prefer_gpu` (and a build with Vulkan) the GPU is
    /// tried first and the CPU is the fallback if that fails.
    pub fn load(model: &Path, prefer_gpu: bool) -> Result<Self> {
        let path = model.to_str().context("the model path isn't valid UTF-8")?;
        // whisper.cpp opens the file with a narrow (`char`) path, which the
        // C runtime reads in the ANSI code page on Windows: a model under
        // `C:\Users\Jöhn\...` fails to open. Such paths are read here and
        // handed over as a buffer instead (more memory for a moment, so only
        // when needed). Linux opens by path as before.
        let buffer = if cfg!(windows) && !path.is_ascii() {
            Some(std::fs::read(model).with_context(|| format!("reading the model {}", model.display()))?)
        } else {
            None
        };
        let open = |params: WhisperContextParameters| {
            // A panic elsewhere while holding it leaves nothing half-done here.
            let _one_at_a_time = CREATE.lock().unwrap_or_else(|e| e.into_inner());
            match &buffer {
                Some(b) => WhisperContext::new_from_buffer_with_params(b, params),
                None => WhisperContext::new_with_params(path, params),
            }
        };
        if prefer_gpu && crate::gpu_available() {
            let mut params = WhisperContextParameters::default();
            params.use_gpu(true);
            match open(params) {
                Ok(ctx) => return Ok(Self { ctx, gpu: true }),
                Err(e) => log::warn!("whisper on the GPU failed ({e}); using the CPU"),
            }
        }
        let mut params = WhisperContextParameters::default();
        params.use_gpu(false);
        let ctx = open(params).map_err(|e| anyhow!("couldn't load the model {}: {e}", model.display()))?;
        Ok(Self { ctx, gpu: false })
    }

    pub fn state(&self) -> Result<WhisperState> {
        self.ctx.create_state().map_err(|e| anyhow!("whisper: {e}"))
    }

    /// Transcribe 16 kHz mono `pcm`; word times are seconds from its start.
    /// `language` is a code (`en`) or `auto`. `progress` gets [`Event`]s as
    /// whisper moves through the audio and finds words.
    pub fn run(
        &self,
        state: &mut WhisperState,
        pcm: &[f32],
        language: &str,
        progress: impl Fn(Event) + Clone + 'static,
        cancel: Arc<AtomicBool>,
    ) -> Result<Vec<Word>> {
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        let lang = (!language.is_empty() && language != "auto").then_some(language);
        params.set_language(lang);
        params.set_translate(false);
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
        params.set_n_threads(threads as i32);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        // One segment per word, with its own timestamps.
        params.set_token_timestamps(true);
        params.set_split_on_word(true);
        params.set_max_len(1);
        // Silence and music must not turn into invented sentences.
        params.set_suppress_blank(true);
        params.set_suppress_nst(true);
        params.set_no_speech_thold(0.6);
        // whisper's percentage moves once per 30 s window; each word segment
        // in between moves the position and the word count (both are called
        // on this thread, from inside `full`).
        let seconds = pcm.len() as f64 / SAMPLE_RATE as f64;
        let on_window = progress.clone();
        params.set_progress_callback_safe(move |pct: i32| on_window(Event::Window(seconds * pct as f64 / 100.0)));
        params.set_segment_callback_safe_lossy(move |seg: whisper_rs::SegmentCallbackData| {
            let count = seg.text.split_whitespace().count();
            // Timestamps are in 10 ms units.
            progress(Event::Words { count, end: seg.end_timestamp as f64 / 100.0 });
        });
        // whisper-rs 0.16 boxes the abort closure twice but reads it back as the
        // closure type itself, which is only sound when that type is already a
        // `Box<dyn FnMut>`: hand it exactly that.
        let flag = cancel.clone();
        let abort: Box<dyn FnMut() -> bool> = Box::new(move || flag.load(Ordering::SeqCst));
        params.set_abort_callback_safe(abort);
        let result = state.full(params, pcm);
        if cancel.load(Ordering::SeqCst) {
            return Err(Cancelled.into());
        }
        result.map_err(|e| anyhow!("{}", failure(&e)))?;
        let mut words = vec![];
        for seg in state.as_iter() {
            let text = seg.to_str_lossy().map_err(|e| anyhow!("whisper: {e}"))?;
            log::debug!("whisper segment {}..{} cs: {text:?}", seg.start_timestamp(), seg.end_timestamp());
            // Timestamps are in 10 ms units.
            words.extend(split_segment(
                &text,
                seg.start_timestamp() as f64 / 100.0,
                seg.end_timestamp() as f64 / 100.0,
            ));
        }
        Ok(words)
    }
}

/// What to tell the user when `whisper_full` fails (its codes are bare numbers).
fn failure(e: &whisper_rs::WhisperError) -> String {
    use whisper_rs::WhisperError::{FailedToDecode, FailedToEncode, GenericError};
    match e {
        GenericError(-6) | FailedToEncode => "whisper's encoder failed on this audio (whisper error -6). Try again, \
                             or try the processor or another model"
            .into(),
        GenericError(-7) | GenericError(-8) | FailedToDecode => {
            format!("whisper's decoder failed on this audio ({e}). Try again, or try another model")
        }
        e => format!("whisper failed: {e}"),
    }
}

/// A segment normally is one word; if whisper returned several, share the
/// time between them by length.
pub fn split_segment(text: &str, start: f64, end: f64) -> Vec<Word> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    let end = end.max(start);
    match parts.len() {
        0 => vec![],
        1 => vec![Word { text: parts[0].to_string(), start, end }],
        _ => {
            let total: usize = parts.iter().map(|p| p.chars().count()).sum::<usize>().max(1);
            let mut at = start;
            parts
                .iter()
                .map(|p| {
                    let len = (end - start) * p.chars().count() as f64 / total as f64;
                    let w = Word { text: p.to_string(), start: at, end: at + len };
                    at += len;
                    w
                })
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_read_as_sentences() {
        let t = failure(&whisper_rs::WhisperError::GenericError(-6));
        assert!(t.contains("encoder failed") && t.contains("-6"), "{t}");
        assert!(failure(&whisper_rs::WhisperError::FailedToEncode).contains("encoder failed"));
        assert!(failure(&whisper_rs::WhisperError::NoSamples).starts_with("whisper failed"));
    }

    #[test]
    fn segments_become_words() {
        let w = split_segment(" Hello", 1.0, 1.4);
        assert_eq!(w, vec![Word { text: "Hello".into(), start: 1.0, end: 1.4 }]);
        let w = split_segment(" ab cdef", 2.0, 3.0);
        assert_eq!(w.len(), 2);
        assert!((w[0].end - 2.0 - 1.0 / 3.0).abs() < 1e-9 && (w[1].end - 3.0).abs() < 1e-9);
        assert_eq!(w[0].end, w[1].start);
        assert!(split_segment("  ", 0.0, 1.0).is_empty());
        // A backwards timestamp doesn't produce a negative word.
        assert_eq!(split_segment("x", 5.0, 4.0)[0].end, 5.0);
    }
}

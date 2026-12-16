//! Debug dumps of every stage of a caption job, for tracking down where a
//! word went wrong.
//!
//! Off unless the environment variable `VOID_CAPTIONS_DUMP` names a folder
//! (`void-bench captions-run --dump DIR` sets it). Then each chunk of audio
//! writes, into that folder only:
//!
//! - `chunk-N-audio.txt`: the file, stream, range, downmix and levels of the
//!   chunk's audio, and `chunk-N.wav` with those exact samples (16 kHz mono
//!   float), so another program can transcribe the same input;
//! - `chunk-N-gate.tsv`: the voiced regions ([`crate::gate`]) and the pieces of
//!   the chunk whisper was given, back to back;
//! - `chunk-N-whisper.tsv`: whisper's raw segments and their tokens (times in
//!   the packed audio);
//! - `chunk-N-words.tsv`: the words read from the segments, at their times in
//!   the chunk (after the clamp to it), `chunk-N-kept.tsv` those left after
//!   [`crate::clean`], `chunk-N-speech.tsv` the voiced stretches, and
//!   `chunk-N-fitted.tsv` the words after [`crate::speech::fit_words`];
//!
//! and each piece `piece-N-phrases.tsv` (the groups from [`crate::layout`]),
//! then `captions.tsv` (the final items). Nothing is sent anywhere.
//!
//! `VOID_CAPTIONS_NO_DTW` (any value) loads the model without alignment
//! heads, to compare word times with and without them. `VOID_CAPTIONS_NO_GATE`
//! gives whisper the whole chunk (no [`crate::gate`]), and
//! `VOID_CAPTIONS_NO_CLEAN` keeps every word whisper wrote (no [`crate::clean`]).

use crate::layout::{Phrase, Word};
use crate::speech::SpeechMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Where to write, when dumping is on.
#[derive(Clone, Debug)]
pub struct Dump {
    pub dir: PathBuf,
}

impl Dump {
    /// `Some` when `VOID_CAPTIONS_DUMP` is set (the folder is created).
    pub fn from_env() -> Option<Dump> {
        let dir = PathBuf::from(std::env::var_os("VOID_CAPTIONS_DUMP")?);
        std::fs::create_dir_all(&dir).ok()?;
        log::info!("captions: dumping every stage to {}", dir.display());
        Some(Dump { dir })
    }

    fn write(&self, name: &str, text: &str) {
        if let Err(e) = std::fs::write(self.dir.join(name), text) {
            log::warn!("captions dump {name}: {e}");
        }
    }

    /// The audio of one chunk: what was decoded and how loud it is.
    #[allow(clippy::too_many_arguments)]
    pub fn audio(&self, chunk: usize, path: &Path, stream: usize, lo: f64, hi: f64, base: f64, pcm: &[f32]) {
        let rms = (pcm.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / pcm.len().max(1) as f64).sqrt();
        let peak = pcm.iter().fold(0.0f32, |m, v| m.max(v.abs())) as f64;
        let db = |x: f64| 20.0 * (x + 1e-12).log10();
        let text = format!(
            "file\t{}\nstream (ffmpeg index)\t{stream}\nrequested\t{lo:.3}..{hi:.3} s\nfirst sample at\t{base:.3} s\n\
             samples\t{} ({:.3} s)\nrate\t{} Hz\nchannels\t1 (the stream's channels downmixed by libswresample, \
             nothing from any other stream)\nrms\t{:.1} dBFS\npeak\t{:.1} dBFS\n",
            path.display(),
            pcm.len(),
            pcm.len() as f64 / crate::transcribe::SAMPLE_RATE as f64,
            crate::transcribe::SAMPLE_RATE,
            db(rms),
            db(peak),
        );
        self.write(&format!("chunk-{chunk}-audio.txt"), &text);
        let mut wav = Vec::with_capacity(58 + pcm.len() * 4);
        let data = (pcm.len() * 4) as u32;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&crate::transcribe::SAMPLE_RATE.to_le_bytes());
        wav.extend_from_slice(&(crate::transcribe::SAMPLE_RATE * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&32u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data.to_le_bytes());
        for v in pcm {
            wav.extend_from_slice(&v.to_le_bytes());
        }
        if let Err(e) = std::fs::write(self.dir.join(format!("chunk-{chunk}.wav")), wav) {
            log::warn!("captions dump wav: {e}");
        }
    }

    /// The voiced regions of a chunk and the pieces whisper was given.
    pub fn gate(&self, chunk: usize, voice: &crate::gate::Voice, gate: &crate::gate::Gate) {
        let rate = gate.rate as f64;
        let mut s = format!("everywhere\t{}\nregion start\tregion end\n", voice.everywhere);
        for (a, b) in &voice.regions {
            let _ = writeln!(s, "{a:.3}\t{b:.3}");
        }
        s.push_str("piece real start\treal end\tpacked start\n");
        for p in &gate.pieces {
            let _ = writeln!(
                s,
                "{:.3}\t{:.3}\t{:.3}",
                p.real as f64 / rate,
                (p.real + p.len) as f64 / rate,
                p.packed as f64 / rate
            );
        }
        self.write(&format!("chunk-{chunk}-gate.tsv"), &s);
    }

    /// whisper's raw segments with their tokens (seconds from the start of
    /// the packed audio it was given, see `chunk-N-gate.tsv`).
    pub fn whisper(&self, chunk: usize, segments: &[crate::transcribe::RawSegment]) {
        let mut s = String::from("seg\tstart\tend\ttext\t| token\tt0\tt1\tp\tdtw\n");
        for (i, seg) in segments.iter().enumerate() {
            let _ = writeln!(s, "{i}\t{:.2}\t{:.2}\t{:?}", seg.start, seg.end, seg.text);
            for t in &seg.tokens {
                let _ = writeln!(s, "\t\t\t\t| {:?}\t{:.2}\t{:.2}\t{:.3}\t{:.2}", t.text, t.t0, t.t1, t.p, t.dtw);
            }
        }
        self.write(&format!("chunk-{chunk}-whisper.tsv"), &s);
    }

    /// Words with times (`stage`: `words` or `fitted`), seconds from the chunk start.
    pub fn words(&self, chunk: usize, stage: &str, words: &[Word]) {
        let mut s = String::from("i\tstart\tend\ttext\tat\n");
        for (i, w) in words.iter().enumerate() {
            let at = w.at.map_or("-".to_string(), |t| format!("{t:.2}"));
            let _ = writeln!(s, "{i}\t{:.3}\t{:.3}\t{}\t{at}", w.start, w.end, w.text);
        }
        self.write(&format!("chunk-{chunk}-{stage}.tsv"), &s);
    }

    /// The voiced stretches the fit used.
    pub fn speech(&self, chunk: usize, map: &SpeechMap) {
        let mut s = String::from("start\tend\n");
        for (a, b) in &map.runs {
            let _ = writeln!(s, "{a:.3}\t{b:.3}");
        }
        self.write(&format!("chunk-{chunk}-speech.tsv"), &s);
    }

    /// The phrases one piece was laid out into (source seconds), each with its words.
    pub fn phrases(&self, piece: usize, phrases: &[Phrase]) {
        let mut s = String::from("phrase\tstart\tend\tword start\tword end\tword\n");
        for (i, p) in phrases.iter().enumerate() {
            for w in &p.words {
                let _ = writeln!(
                    s,
                    "{i}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{}",
                    p.start,
                    p.end,
                    w.start,
                    w.end,
                    &p.text[w.from..w.to]
                );
            }
        }
        self.write(&format!("piece-{piece}-phrases.tsv"), &s);
    }

    /// The final caption items (timeline seconds).
    pub fn captions(&self, items: &[void_core::CaptionItem]) {
        let mut s = String::from("i\tstart\tend\ttext\n");
        for (i, c) in items.iter().enumerate() {
            let _ = writeln!(
                s,
                "{i}\t{:.3}\t{:.3}\t{}",
                c.start.as_seconds(),
                (c.start + c.duration).as_seconds(),
                c.text.replace('\n', " / ")
            );
        }
        self.write("captions.tsv", &s);
    }
}

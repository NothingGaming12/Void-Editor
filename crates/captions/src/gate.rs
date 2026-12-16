//! Voice-activity gating: whisper hears only the parts of the audio where
//! something is said.
//!
//! Over a long stretch with no voice at all (a mic gated to digital silence
//! between phrases, a pause in a recording) whisper does not stay quiet: it
//! repeats a short word dozens of times ("you you you"), or an earlier
//! sentence, and its alignment puts those words in the silence. Its own
//! no-speech check doesn't catch them (it judges a whole 30 s window, and a
//! window with any speech in it passes).
//!
//! [`Voice::find`] marks the voiced regions of a chunk by energy, relative to
//! the recording's own loud and quiet levels (the same test as
//! [`crate::speech::SpeechMap`], with hysteresis so soft word tails stay in),
//! padded by [`PAD_SECONDS`] on each side and merged across gaps shorter than
//! [`MERGE_SECONDS`]. [`Gate`] packs those regions back to back into the
//! audio whisper gets, and maps every time whisper reports back to the
//! recording's own time, so word times (token spans and alignment times)
//! are exact on the recording and [`crate::speech::fit_words`] works as before.
//!
//! Audio with no long silence (game sound or music under the voice) has one
//! region covering everything: the gate is then the identity and changes
//! nothing. Audio that is silent all the way through has no region, and
//! whisper isn't run on it at all.

use crate::layout::Word;
use crate::speech::{ABOVE_QUIET_DB, FRAME_SECONDS, Levels, frame_db};

/// Silence kept before and after each voiced stretch, seconds (soft onsets
/// and word tails below the threshold; whisper also needs a little quiet to
/// tell one phrase from the next).
pub const PAD_SECONDS: f64 = 0.4;
/// Padded regions closer than this are kept as one (the silence between them
/// stays in), seconds. With the padding, a silence is cut only when it is at
/// least `2 * PAD_SECONDS + MERGE_SECONDS` long, and then shortened to
/// `2 * PAD_SECONDS`.
pub const MERGE_SECONDS: f64 = 0.8;
/// Once a region is open it stays open down to this far below the
/// threshold, dB (hysteresis: a word's soft end doesn't close it).
pub const HYSTERESIS_DB: f64 = 6.0;
/// Voiced stretches shorter than this (clicks) open no region, seconds.
pub const MIN_VOICE_SECONDS: f64 = 0.06;
/// A recording with no frame louder than this is silent, dBFS.
pub const SILENT_DB: f64 = -80.0;
/// The gate is used only when it cuts at least this much, seconds.
pub const MIN_CUT_SECONDS: f64 = 2.0;

/// Where in a chunk of audio something may be said, seconds from its start.
#[derive(Clone, Debug, PartialEq)]
pub struct Voice {
    /// Padded, merged, in order, apart.
    pub regions: Vec<(f64, f64)>,
    /// No silence to go by (constant sound, or levels too even to tell):
    /// everything counts as voiced and nothing is ever dropped for silence.
    pub everywhere: bool,
}

impl Voice {
    /// Analyse mono `pcm` at `rate` Hz.
    pub fn find(pcm: &[f32], rate: u32) -> Voice {
        let seconds = pcm.len() as f64 / rate as f64;
        let db = frame_db(pcm, rate);
        let Some(levels) = Levels::of(&db) else {
            return Voice { regions: vec![], everywhere: false };
        };
        // The loudest frame, not the loud level: a few words in a long
        // silence are under 5 % of the frames.
        let top = db.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if top < SILENT_DB {
            return Voice { regions: vec![], everywhere: false };
        }
        if top - levels.quiet < ABOVE_QUIET_DB {
            return Voice::everywhere(seconds);
        }
        let on = levels.threshold();
        let off = on - HYSTERESIS_DB;
        let min_frames = (MIN_VOICE_SECONDS / FRAME_SECONDS).round() as usize;
        let mut runs: Vec<(usize, usize)> = vec![];
        let mut open: Option<usize> = None;
        for (i, &d) in db.iter().enumerate() {
            match open {
                None if d >= on => open = Some(i),
                Some(s) if d < off => {
                    runs.push((s, i));
                    open = None;
                }
                _ => {}
            }
        }
        if let Some(s) = open {
            runs.push((s, db.len()));
        }
        Voice {
            regions: pad_and_merge(runs.into_iter().filter(|r| r.1 - r.0 >= min_frames), seconds),
            everywhere: false,
        }
    }

    /// Everything is voiced.
    pub fn everywhere(seconds: f64) -> Voice {
        Voice { regions: vec![(0.0, seconds)], everywhere: true }
    }

    /// Whether `t` lies in a region.
    pub fn contains(&self, t: f64) -> bool {
        self.everywhere || self.regions.iter().any(|&(a, b)| t >= a - 1e-9 && t <= b + 1e-9)
    }

    /// Whether `[a, b]` touches a region.
    pub fn overlaps(&self, a: f64, b: f64) -> bool {
        self.everywhere || self.regions.iter().any(|&(s, e)| s <= b + 1e-9 && e >= a - 1e-9)
    }

    /// Seconds of audio in the regions.
    pub fn seconds(&self) -> f64 {
        self.regions.iter().map(|(a, b)| b - a).sum()
    }
}

/// Voiced frame runs `[start, end)` to padded regions in seconds, merged
/// across short gaps and kept inside `[0, seconds]`.
fn pad_and_merge(runs: impl Iterator<Item = (usize, usize)>, seconds: f64) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = vec![];
    for (s, e) in runs {
        let a = (s as f64 * FRAME_SECONDS - PAD_SECONDS).max(0.0);
        let b = (e as f64 * FRAME_SECONDS + PAD_SECONDS).min(seconds);
        match out.last_mut() {
            Some(last) if a - last.1 < MERGE_SECONDS => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// One region of the recording inside the packed audio, in samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    /// Its first sample in the recording.
    pub real: usize,
    /// Its first sample in the packed audio.
    pub packed: usize,
    pub len: usize,
}

/// The audio whisper is given (the voiced regions back to back) and the map
/// from its times back to the recording's.
#[derive(Clone, Debug, PartialEq)]
pub struct Gate {
    pub pieces: Vec<Piece>,
    pub rate: u32,
}

impl Gate {
    /// The gate for `samples` of audio with `voice` in it: its regions, or the
    /// whole audio when there is no silence worth cutting (less than
    /// [`MIN_CUT_SECONDS`]). No pieces when nothing is voiced.
    pub fn new(voice: &Voice, samples: usize, rate: u32) -> Gate {
        let whole = Gate { pieces: vec![Piece { real: 0, packed: 0, len: samples }], rate };
        if voice.everywhere {
            return whole;
        }
        let at = |t: f64| ((t * rate as f64).round() as usize).min(samples);
        let mut pieces = vec![];
        let mut packed = 0;
        for &(a, b) in &voice.regions {
            let (real, end) = (at(a), at(b));
            if end > real {
                pieces.push(Piece { real, packed, len: end - real });
                packed += end - real;
            }
        }
        if !pieces.is_empty() && samples.saturating_sub(packed) < (MIN_CUT_SECONDS * rate as f64) as usize {
            return whole;
        }
        Gate { pieces, rate }
    }

    /// Whether this gate leaves the audio as it is.
    pub fn is_whole(&self, samples: usize) -> bool {
        matches!(self.pieces[..], [Piece { real: 0, packed: 0, len }] if len == samples)
    }

    /// Samples in the packed audio.
    pub fn packed_len(&self) -> usize {
        self.pieces.last().map_or(0, |p| p.packed + p.len)
    }

    /// The packed audio: the pieces of `pcm` back to back.
    pub fn pack(&self, pcm: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.packed_len());
        for p in &self.pieces {
            out.extend_from_slice(&pcm[p.real.min(pcm.len())..(p.real + p.len).min(pcm.len())]);
        }
        out
    }

    /// A time in the packed audio (seconds) as a time in the recording. A
    /// time past the end (whisper's times can run into padding added after
    /// it) carries on from the last piece's end.
    pub fn to_real(&self, t: f64) -> f64 {
        let rate = self.rate as f64;
        let Some(first) = self.pieces.first() else {
            return t;
        };
        let s = t * rate;
        let i = self.pieces.partition_point(|p| (p.packed as f64) <= s).max(1) - 1;
        let p = if s < first.packed as f64 { first } else { &self.pieces[i] };
        let last = i + 1 == self.pieces.len();
        let into = s - p.packed as f64;
        let into = if last { into.max(0.0) } else { into.clamp(0.0, p.len as f64) };
        (p.real as f64 + into) / rate
    }

    /// `w` with its times (span and alignment time) in the recording.
    pub fn word_to_real(&self, w: Word) -> Word {
        let (start, end) = (self.to_real(w.start), self.to_real(w.end));
        Word { start, end: end.max(start), at: w.at.map(|t| self.to_real(t)), ..w }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 16_000;

    /// `seconds` of digital silence with a loud tone at each `(from, to)`.
    fn audio(seconds: f64, loud: &[(f64, f64)], floor: f32) -> Vec<f32> {
        let n = (seconds * RATE as f64) as usize;
        (0..n)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                let on = loud.iter().any(|&(a, b)| t >= a && t < b);
                let amp = if on { 0.3 } else { floor };
                amp * ((t * 2.0 * std::f64::consts::PI * 220.0).sin() as f32)
            })
            .collect()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.03
    }

    #[test]
    fn voiced_regions_are_padded_and_merged() {
        // Two words 0.5 s apart (one region), a 10 s silence, then one word.
        let pcm = audio(20.0, &[(1.0, 1.5), (2.0, 2.6), (12.0, 12.5)], 0.0);
        let v = Voice::find(&pcm, RATE);
        assert!(!v.everywhere);
        assert_eq!(v.regions.len(), 2, "{v:?}");
        assert!(near(v.regions[0].0, 0.6) && near(v.regions[0].1, 3.0), "{v:?}");
        assert!(near(v.regions[1].0, 11.6) && near(v.regions[1].1, 12.9), "{v:?}");
        assert!(v.contains(2.8) && !v.contains(6.0) && v.overlaps(5.0, 11.7) && !v.overlaps(4.0, 10.0));
        // A click opens nothing.
        let v = Voice::find(&audio(10.0, &[(1.0, 2.0), (6.0, 6.02)], 0.0), RATE);
        assert_eq!(v.regions.len(), 1, "{v:?}");
    }

    #[test]
    fn a_few_words_in_a_long_silence_are_found() {
        // 2 s of speech in 120 s: under 5 % of the frames.
        let v = Voice::find(&audio(120.0, &[(10.0, 11.0), (100.0, 101.0)], 0.0), RATE);
        assert_eq!(v.regions.len(), 2, "{v:?}");
        assert!(!v.everywhere);
    }

    #[test]
    fn a_region_at_the_edges_stays_inside_the_audio() {
        let v = Voice::find(&audio(6.0, &[(0.0, 1.0), (5.5, 6.0)], 0.0), RATE);
        assert_eq!(v.regions.first().unwrap().0, 0.0);
        assert!(near(v.regions.last().unwrap().1, 6.0) && v.regions.last().unwrap().1 <= 6.0, "{v:?}");
    }

    #[test]
    fn silence_and_constant_sound() {
        // Nothing at all: no regions, whisper is not run.
        let v = Voice::find(&vec![0.0; RATE as usize * 5], RATE);
        assert!(v.regions.is_empty() && !v.everywhere);
        assert_eq!(Gate::new(&v, RATE as usize * 5, RATE).packed_len(), 0);
        // Steady sound (music, game): voiced everywhere, the gate is the identity.
        let pcm = audio(5.0, &[(0.0, 5.0)], 0.0);
        let v = Voice::find(&pcm, RATE);
        assert!(v.everywhere && v.contains(123.0));
        assert!(Gate::new(&v, pcm.len(), RATE).is_whole(pcm.len()));
        assert!(Voice::find(&[], RATE).regions.is_empty());
    }

    #[test]
    fn soft_tails_stay_in_by_hysteresis() {
        // A word, then 0.6 s at 4 dB under the threshold: it stays in the region.
        let mut pcm = audio(10.0, &[(1.0, 2.0), (8.0, 8.5)], 0.0);
        let v0 = Voice::find(&pcm, RATE);
        let levels = Levels::of(&frame_db(&pcm, RATE)).unwrap();
        let amp = 10f64.powf((levels.threshold() - 4.0) / 20.0) * std::f64::consts::SQRT_2;
        for (i, x) in pcm.iter_mut().enumerate().skip(2 * RATE as usize).take(RATE as usize * 6 / 10) {
            *x = (amp * (i as f64 * 0.1).sin()) as f32;
        }
        let v = Voice::find(&pcm, RATE);
        assert!(v.regions[0].1 > v0.regions[0].1 + 0.5, "{v0:?} {v:?}");
    }

    #[test]
    fn noise_under_everything_with_quiet_gaps_is_still_gated() {
        // Room noise at -60 dBFS between the words, not digital silence.
        let pcm = audio(20.0, &[(1.0, 2.0), (15.0, 16.0)], 0.001);
        let v = Voice::find(&pcm, RATE);
        assert_eq!(v.regions.len(), 2, "{v:?}");
    }

    #[test]
    fn packing_and_the_time_map_round_trip() {
        let pcm = audio(30.0, &[(2.0, 3.0), (20.0, 21.0)], 0.0);
        let v = Voice::find(&pcm, RATE);
        let g = Gate::new(&v, pcm.len(), RATE);
        assert_eq!(g.pieces.len(), 2);
        let packed = g.pack(&pcm);
        assert_eq!(packed.len(), g.packed_len());
        assert!(packed.len() < pcm.len() / 5);
        // Every packed sample is the recording's sample at the mapped time.
        for p in &g.pieces {
            for k in [0, p.len / 2, p.len - 1] {
                let t = (p.packed + k) as f64 / RATE as f64;
                let real = (g.to_real(t) * RATE as f64).round() as usize;
                assert_eq!(real, p.real + k);
                assert_eq!(packed[p.packed + k], pcm[real]);
            }
        }
        // The second word, said at 20 s, is at 20 s after mapping.
        let at = g.pieces[1].packed as f64 / RATE as f64 + 0.4 + 0.25;
        assert!((g.to_real(at) - 20.25).abs() < 1e-3, "{}", g.to_real(at));
        // Past the end (whisper's padding) carries on; before the start clamps.
        let end = g.packed_len() as f64 / RATE as f64;
        assert!((g.to_real(end + 1.0) - (21.4 + 1.0)).abs() < 0.03);
        assert!((g.to_real(-1.0) - g.pieces[0].real as f64 / RATE as f64).abs() < 1e-9);
        // A word whisper put across the cut keeps its order; times only grow.
        let w = g.word_to_real(Word::heard("x", at - 0.5, at + 0.1, at));
        assert!(w.start <= w.at.unwrap() && w.at.unwrap() <= w.end, "{w:?}");
        let mut last = f64::MIN;
        for i in 0..(end * 100.0) as usize {
            let r = g.to_real(i as f64 / 100.0);
            assert!(r >= last - 1e-9);
            last = r;
        }
    }

    #[test]
    fn little_to_cut_keeps_the_whole_audio() {
        // Talking all the way through with one 1.8 s pause: nothing worth cutting.
        let pcm = audio(20.0, &[(0.0, 9.0), (10.8, 20.0)], 0.0);
        let v = Voice::find(&pcm, RATE);
        let g = Gate::new(&v, pcm.len(), RATE);
        assert!(g.is_whole(pcm.len()), "{v:?} {g:?}");
        assert!((g.to_real(12.3) - 12.3).abs() < 1e-9);
    }
}

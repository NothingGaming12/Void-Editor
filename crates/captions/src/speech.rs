//! Where in the audio someone is actually talking, and moving whisper's word
//! times onto it.
//!
//! whisper.cpp with one segment per word (`max_len = 1`) returns contiguous
//! segments: every word starts exactly where the previous one ended. A word
//! said after a pause therefore gets a span that covers the whole pause ("The"
//! from 2.14 s to 5.99 s when it is said at 5.5 s), and the last word before a
//! long silence runs to the end of the audio. Taken at face value the caption
//! shows up seconds before the word is heard.
//!
//! [`SpeechMap`] marks the voiced 20 ms frames of the audio by energy, relative
//! to the recording's own loud and quiet levels, and [`fit_words`] moves each
//! word onto the voiced stretch inside its span. Words in continuous speech
//! (the usual case) are left as they are; under constant music or noise every
//! frame is voiced and nothing changes either.

use crate::layout::Word;

/// Length of one analysis frame, seconds.
pub const FRAME_SECONDS: f64 = 0.02;
/// A frame is voiced when it is no more than this far below the recording's
/// loud level (its 95th percentile), dB...
pub const BELOW_LOUD_DB: f64 = 30.0;
/// ...and at least this far above its quiet level (10th percentile), dB.
pub const ABOVE_QUIET_DB: f64 = 12.0;
/// Voiced stretches shorter than this are clicks and breaths, seconds.
pub const MIN_RUN_SECONDS: f64 = 0.04;
/// Voiced stretches closer than this are one word (a stop consonant), seconds.
pub const JOIN_SECONDS: f64 = 0.3;

/// The voiced stretches of a recording, seconds from its start.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SpeechMap {
    pub runs: Vec<(f64, f64)>,
}

impl SpeechMap {
    /// Analyse mono `pcm` at `rate` Hz.
    pub fn from_pcm(pcm: &[f32], rate: u32) -> SpeechMap {
        let n = ((rate as f64 * FRAME_SECONDS) as usize).max(1);
        let db: Vec<f64> = pcm
            .chunks(n)
            .map(|c| {
                let e = c.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / c.len() as f64;
                10.0 * (e + 1e-12).log10()
            })
            .collect();
        if db.is_empty() {
            return SpeechMap::default();
        }
        let mut sorted = db.clone();
        sorted.sort_by(f64::total_cmp);
        let at = |q: f64| sorted[((sorted.len() - 1) as f64 * q) as usize];
        let threshold = (at(0.95) - BELOW_LOUD_DB).max(at(0.10) + ABOVE_QUIET_DB);
        let mut runs = vec![];
        let mut open: Option<usize> = None;
        for (i, d) in db.iter().chain([f64::NEG_INFINITY].iter()).enumerate() {
            match (open, *d >= threshold) {
                (None, true) => open = Some(i),
                (Some(s), false) => {
                    let (a, b) =
                        (s as f64 * FRAME_SECONDS, (i as f64 * FRAME_SECONDS).min(pcm.len() as f64 / rate as f64));
                    if b - a >= MIN_RUN_SECONDS - 1e-9 {
                        runs.push((a, b));
                    }
                    open = None;
                }
                _ => {}
            }
        }
        SpeechMap { runs }
    }

    /// Whether any voiced stretch overlaps `[a, b)`.
    pub fn voiced(&self, a: f64, b: f64) -> bool {
        self.runs.iter().any(|&(s, e)| s < b && e > a)
    }

    /// The voiced stretches (merged where closer than [`JOIN_SECONDS`]) that no
    /// word in `words` overlaps: speech with no caption.
    pub fn uncovered(&self, words: &[Word]) -> Vec<(f64, f64)> {
        let mut joined: Vec<(f64, f64)> = vec![];
        for &(s, e) in &self.runs {
            match joined.last_mut() {
                Some(last) if s - last.1 < JOIN_SECONDS => last.1 = e,
                _ => joined.push((s, e)),
            }
        }
        joined.into_iter().filter(|&(s, e)| !words.iter().any(|w| w.start < e && w.end > s)).collect()
    }
}

/// Move whisper's words onto the speech (see the module notes), in two passes.
///
/// 1. Each word with speech inside its span moves onto it. The voiced
///    stretches inside the span are scored by how much of them lies inside
///    it; a stretch that carries on past the span's edge (the end of the
///    previous word, or the start of the next) counts half, so the word itself
///    wins over its neighbours' tails. The best one, plus any others within
///    [`JOIN_SECONDS`] of it, becomes the word's time, so a word is only ever
///    shortened inside its span.
/// 2. Words with no speech in their span at all (whisper sometimes places a
///    whole line in the pause before it) join the nearest word that has some:
///    the next one, except that the words up to a sentence end stay with the
///    previous one ("...was | wrong. What are | you" puts "wrong." with "was"
///    and "What are" with "you"). Each such group shares its anchor's speech,
///    by length.
///
/// Words keep their order and never overlap. Under constant noise or music
/// every frame is voiced and nothing changes.
pub fn fit_words(words: &mut [Word], map: &SpeechMap) {
    let mut voiced = vec![false; words.len()];
    for (i, w) in words.iter_mut().enumerate() {
        if let Some((a, b)) = speech_in(map, w.start, w.end) {
            w.start = a;
            w.end = b;
            voiced[i] = true;
        }
    }
    let anchors: Vec<usize> = (0..words.len()).filter(|&i| voiced[i]).collect();
    if anchors.is_empty() || anchors.len() == words.len() {
        return;
    }
    // Which anchor each word belongs to.
    let mut owner: Vec<usize> = vec![0; words.len()];
    let mut i = 0;
    while i < words.len() {
        if voiced[i] {
            owner[i] = i;
            i += 1;
            continue;
        }
        let from = i;
        while i < words.len() && !voiced[i] {
            i += 1;
        }
        let prev = anchors.iter().rev().find(|&&a| a < from).copied();
        let next = (i < words.len()).then_some(i);
        // Up to the last sentence end in the run: the previous anchor's.
        let split = match (prev, next) {
            (Some(_), Some(_)) => {
                (from..i).rev().find(|&k| crate::layout::ends_sentence(&words[k].text)).map_or(from, |k| k + 1)
            }
            (Some(_), None) => i,
            _ => from,
        };
        // There is always one anchor or the other (`anchors` isn't empty).
        let (before, after) = (prev.or(next).unwrap_or(0), next.or(prev).unwrap_or(0));
        for (k, o) in owner.iter_mut().enumerate().take(i).skip(from) {
            *o = if k < split { before } else { after };
        }
    }
    // Spread each anchor's group over its speech, by length.
    for &a in &anchors {
        let group: Vec<usize> = (0..words.len()).filter(|&k| owner[k] == a).collect();
        if group.len() < 2 {
            continue;
        }
        let (mut lo, mut hi) = (words[a].start, words[a].end);
        // Words joining from before reach back to the start of the anchor's
        // voiced stretch, words from after on to its end; never past the
        // neighbouring anchors' own speech.
        let run = map.runs.iter().find(|&&(s, e)| s <= lo + 1e-9 && e >= lo - 1e-9).copied().unwrap_or((lo, hi));
        let prev_end = anchors.iter().rev().find(|&&k| k < a).map_or(f64::NEG_INFINITY, |&k| words[k].end);
        let next_start = anchors.iter().find(|&&k| k > a).map_or(f64::INFINITY, |&k| words[k].start);
        if group[0] < a {
            lo = run.0.max(prev_end).min(lo);
        }
        if group[group.len() - 1] > a {
            let end_run = map.runs.iter().rev().find(|&&(s, e)| s <= hi + 1e-9 && e >= hi - 1e-9).copied();
            hi = end_run.map_or(hi, |r| r.1).min(next_start).max(hi);
        }
        let weights: Vec<f64> = group.iter().map(|&k| words[k].text.chars().count() as f64 + 1.0).collect();
        let total: f64 = weights.iter().sum();
        let mut at = lo;
        for (&k, weight) in group.iter().zip(&weights) {
            let len = (hi - lo) * weight / total;
            words[k].start = at;
            words[k].end = at + len;
            at += len;
        }
    }
}

/// The voiced part of `[start, end)` that most likely is the word said there
/// (pass 1 of [`fit_words`]); `None` when nothing in it is voiced.
fn speech_in(map: &SpeechMap, start: f64, end: f64) -> Option<(f64, f64)> {
    if end <= start {
        return None;
    }
    let parts: Vec<(f64, f64, f64)> = map
        .runs
        .iter()
        .filter(|&&(s, e)| s < end && e > start)
        .map(|&(s, e)| {
            let (a, b) = (s.max(start), e.min(end));
            let inside = s >= start && e <= end;
            (a, b, if inside { b - a } else { (b - a) * 0.5 })
        })
        .collect();
    let best = parts.iter().copied().max_by(|x, y| x.2.total_cmp(&y.2))?;
    let (mut a, mut b) = (best.0, best.1);
    // Grow over the neighbouring stretches close enough to be the same word.
    let mut grown = true;
    while grown {
        grown = false;
        for &(s, e, _) in &parts {
            if e < a && a - e < JOIN_SECONDS {
                a = s;
                grown = true;
            } else if s > b && s - b < JOIN_SECONDS {
                b = e;
                grown = true;
            }
        }
    }
    Some((a, b.max(a)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 16_000;

    /// `seconds` of near-silence with loud tone at each `(from, to)`.
    fn audio(seconds: f64, loud: &[(f64, f64)]) -> Vec<f32> {
        let n = (seconds * RATE as f64) as usize;
        (0..n)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                let on = loud.iter().any(|&(a, b)| t >= a && t < b);
                let amp = if on { 0.3 } else { 0.0005 };
                (amp * (t * 2.0 * std::f64::consts::PI * 220.0).sin()) as f32
            })
            .collect()
    }

    #[test]
    fn voiced_stretches_are_found_and_clicks_ignored() {
        let pcm = audio(6.0, &[(1.0, 2.0), (3.0, 3.01), (4.0, 4.5)]);
        let m = SpeechMap::from_pcm(&pcm, RATE);
        assert_eq!(m.runs.len(), 2, "{m:?}");
        assert!((m.runs[0].0 - 1.0).abs() < 0.03 && (m.runs[0].1 - 2.0).abs() < 0.03, "{m:?}");
        assert!((m.runs[1].0 - 4.0).abs() < 0.03 && (m.runs[1].1 - 4.5).abs() < 0.03, "{m:?}");
        assert!(m.voiced(1.5, 1.6) && !m.voiced(2.5, 3.5));
        assert!(SpeechMap::from_pcm(&[], RATE).runs.is_empty());
    }

    #[test]
    fn constant_sound_leaves_words_alone() {
        // Music under everything: every frame is "voiced", nothing moves.
        let pcm = audio(4.0, &[(0.0, 4.0)]);
        let m = SpeechMap::from_pcm(&pcm, RATE);
        let mut w = vec![Word::new("hello", 0.5, 2.5)];
        fit_words(&mut w, &m);
        assert_eq!((w[0].start, w[0].end), (0.5, 2.5));
    }

    /// The real recording of the bug report, in miniature: whisper's spans are
    /// contiguous, so a word after a pause starts where the last one ended.
    #[test]
    fn a_word_after_a_pause_moves_to_where_it_is_said() {
        let pcm = audio(8.0, &[(1.0, 2.2), (5.5, 6.6), (7.0, 7.3)]);
        let m = SpeechMap::from_pcm(&pcm, RATE);
        let mut w = vec![
            Word::new("I", 0.02, 1.05),
            Word::new("said", 1.05, 2.14),
            Word::new("The", 2.14, 5.99),
            Word::new("legend", 5.99, 6.6),
            Word::new("What?", 6.6, 8.0),
        ];
        fit_words(&mut w, &m);
        let at: Vec<(f64, f64)> = w.iter().map(|w| (w.start, w.end)).collect();
        // "I" is said at 1.0, not at 0.02 over the leading silence.
        assert!((at[0].0 - 1.0).abs() < 0.03, "{at:?}");
        // "The" is said at 5.5, not at 2.14 (the tail of "said" doesn't win).
        assert!((at[2].0 - 5.5).abs() < 0.03 && (at[2].1 - 5.99).abs() < 1e-9, "{at:?}");
        // The last word sits on its own sound, not the silence after it.
        assert!((at[4].0 - 7.0).abs() < 0.03 && (at[4].1 - 7.3).abs() < 0.03, "{at:?}");
        // Words in continuous speech keep whisper's times.
        assert_eq!(at[1], (1.05, 2.14));
        assert!(w.windows(2).all(|p| p[0].start <= p[1].start));
    }

    /// whisper (small model, two espeak voices) put a whole line in the
    /// pause before it: "The" and "legend" have no speech in their spans.
    #[test]
    fn words_placed_in_a_pause_join_the_speech_they_belong_to() {
        let pcm = audio(9.5, &[(0.0, 1.5), (4.88, 6.04), (8.42, 9.38)]);
        let m = SpeechMap::from_pcm(&pcm, RATE);
        let mut w = vec![
            Word::new("down.", 1.36, 2.0),
            Word::new("The", 2.0, 2.86),
            Word::new("legend", 2.86, 4.58),
            Word::new("was", 4.58, 6.88),
            Word::new("wrong.", 6.88, 6.88),
            Word::new("What", 6.88, 7.68),
            Word::new("are", 7.68, 8.26),
            Word::new("you", 8.26, 8.85),
            Word::new("doing?", 8.85, 9.38),
        ];
        fit_words(&mut w, &m);
        let at = |t: &str| w.iter().find(|w| w.text == t).map(|w| (w.start, w.end)).unwrap();
        // "The legend was wrong." shares the 4.88..6.04 stretch, in order.
        assert!((at("The").0 - 4.88).abs() < 0.03, "{w:?}");
        assert!((at("wrong.").1 - 6.04).abs() < 0.03, "{w:?}");
        // "What are" goes with the line it starts, not the one before.
        assert!((at("What").0 - 8.42).abs() < 0.03, "{w:?}");
        assert!(w.windows(2).all(|p| p[0].end <= p[1].start + 1e-9 && p[0].start <= p[0].end), "{w:?}");
    }

    #[test]
    fn speech_no_word_covers_is_reported() {
        let pcm = audio(6.0, &[(1.0, 2.0), (4.0, 4.5)]);
        let m = SpeechMap::from_pcm(&pcm, RATE);
        let left = m.uncovered(&[Word::new("one", 1.0, 2.0)]);
        assert_eq!(left.len(), 1);
        assert!((left[0].0 - 4.0).abs() < 0.03);
    }
}

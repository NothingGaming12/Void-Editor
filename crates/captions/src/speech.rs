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
/// A silence at least this long ends an utterance: no word moves across it,
/// and captions break at it ([`crate::layout::Layout::gap_break`]), seconds.
pub const PAUSE_SECONDS: f64 = 0.3;

/// The level of each [`FRAME_SECONDS`] frame of mono `pcm`, dBFS (energy).
pub fn frame_db(pcm: &[f32], rate: u32) -> Vec<f64> {
    let n = ((rate as f64 * FRAME_SECONDS) as usize).max(1);
    pcm.chunks(n)
        .map(|c| {
            let e = c.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / c.len() as f64;
            10.0 * (e + 1e-12).log10()
        })
        .collect()
}

/// A recording's own loud and quiet levels (dBFS), from its frame levels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    /// The 95th percentile.
    pub loud: f64,
    /// The 10th percentile.
    pub quiet: f64,
}

impl Levels {
    /// `None` for no frames.
    pub fn of(db: &[f64]) -> Option<Levels> {
        if db.is_empty() {
            return None;
        }
        let mut sorted = db.to_vec();
        sorted.sort_by(f64::total_cmp);
        let at = |q: f64| sorted[((sorted.len() - 1) as f64 * q) as usize];
        Some(Levels { loud: at(0.95), quiet: at(0.10) })
    }

    /// The level from which a frame counts as voiced (see [`BELOW_LOUD_DB`]
    /// and [`ABOVE_QUIET_DB`]).
    pub fn threshold(&self) -> f64 {
        (self.loud - BELOW_LOUD_DB).max(self.quiet + ABOVE_QUIET_DB)
    }
}

/// The voiced stretches of a recording, seconds from its start.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SpeechMap {
    pub runs: Vec<(f64, f64)>,
}

impl SpeechMap {
    /// Analyse mono `pcm` at `rate` Hz.
    pub fn from_pcm(pcm: &[f32], rate: u32) -> SpeechMap {
        let db = frame_db(pcm, rate);
        let Some(levels) = Levels::of(&db) else {
            return SpeechMap::default();
        };
        let threshold = levels.threshold();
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

    /// The utterances: voiced stretches joined across silences shorter than
    /// [`PAUSE_SECONDS`].
    pub fn utterances(&self) -> Vec<(f64, f64)> {
        let mut out: Vec<(f64, f64)> = vec![];
        for &(s, e) in &self.runs {
            match out.last_mut() {
                Some(last) if s - last.1 < PAUSE_SECONDS - 1e-9 => last.1 = e,
                _ => out.push((s, e)),
            }
        }
        out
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

/// Move whisper's words onto the speech (see the module notes).
///
/// 1. **Which stretch of speech.** The voiced stretches are grouped into
///    utterances wherever a pause of [`PAUSE_SECONDS`] or more separates them
///    ([`SpeechMap::utterances`]). Each word is given to one utterance: the
///    one its alignment time ([`Word::at`]) falls in (or, in a pause, the
///    nearer one, the one before counting double since that time lags the
///    onset a little; a time more than a second from any speech counts for
///    nothing). Without alignment times, the utterance its span covers
///    most counts; a sliver of a neighbour's sound at the span's edge doesn't.
///    Only the heaviest run of guesses in time order is trusted (a stray
///    guess is dropped; an alignment time near the word's token span weighs
///    double), and the words left between two trusted ones go to
///    the earlier utterance up to the last sentence end among them, else to
///    the later one: a word said after a pause starts what follows.
/// 2. **Where inside it.** Each word's span is cut to its utterance. A word
///    with speech in what is left moves onto it (the stretches inside the span
///    are scored by how much of them lies inside it; one that carries on past
///    the span's edge counts half, so the word itself wins over its
///    neighbours' tails, and a sliver shorter than [`MIN_RUN_SECONDS`] of
///    one doesn't count at all; the best one, plus any others within
///    [`JOIN_SECONDS`], becomes the word's time). Words with nothing left
///    join the nearest such word of the same utterance (by the same sentence
///    rule) and share its speech by length; an utterance with no such word
///    shares all of its time among its words.
///
/// Words keep their order and never overlap, and never leave the utterance
/// they belong to, so a pause between two words always is a pause between
/// utterances. Under constant noise or music every frame is voiced, there is
/// one utterance, and nothing changes.
pub fn fit_words(words: &mut [Word], map: &SpeechMap) {
    let blocks = map.utterances();
    if words.is_empty() || blocks.is_empty() {
        return;
    }
    let owner = assign(words, &blocks, map);
    let mut i = 0;
    while i < words.len() {
        let b = owner[i];
        let j = (i..words.len()).find(|&k| owner[k] != b).unwrap_or(words.len());
        place(&mut words[i..j], blocks[b], map);
        i = j;
    }
    // In order and apart, whatever whisper's spans were like.
    for i in 1..words.len() {
        let prev_start = words[i - 1].start;
        let w = &mut words[i];
        w.start = w.start.max(prev_start);
        w.end = w.end.max(w.start);
        let start = w.start;
        words[i - 1].end = words[i - 1].end.min(start).max(words[i - 1].start);
    }
}

/// Which utterance each word belongs to (pass 1 of [`fit_words`]):
/// non-decreasing indices into `blocks`.
fn assign(words: &[Word], blocks: &[(f64, f64)], map: &SpeechMap) -> Vec<usize> {
    let aligned = words.iter().any(|w| w.at.is_some());
    let guess: Vec<Option<usize>> = words
        .iter()
        .map(|w| match w.at {
            // A time deep in a silence says nothing (whisper's words for
            // a stretch with no voice at all, such as "you you you" over a
            // gated mic): such a word is placed by its neighbours.
            Some(t) if distance(blocks, t) <= ALIGN_NEAR_SECONDS => Some(nearest(blocks, t)),
            Some(_) => None,
            // With alignment times, a word without one is placed by its
            // neighbours; without any, the token timestamps have to do.
            None if aligned => None,
            None => most_voiced(blocks, map, w.start, w.end),
        })
        .collect();
    let keep = trusted(words, &guess, blocks.len());
    let kept: Vec<usize> = (0..words.len()).filter(|&i| keep[i]).collect();
    if kept.is_empty() {
        // Nothing to go by: the utterance nearest each span, in order.
        let mut last = 0;
        return words
            .iter()
            .map(|w| {
                last = nearest(blocks, w.mid()).max(last);
                last
            })
            .collect();
    }
    let mut owner = vec![0; words.len()];
    for &k in &kept {
        owner[k] = guess[k].unwrap_or(0);
    }
    // The words before the first trusted one, between two, and after the last.
    let mut from = 0;
    for next in kept.iter().copied().map(Some).chain([None]) {
        let to = next.unwrap_or(words.len());
        if from < to {
            let prev = from.checked_sub(1).map(|p| owner[p]);
            let after = next.map(|n| owner[n]);
            let split = match (prev, after) {
                (Some(p), Some(n)) if p != n => {
                    (from..to).rev().find(|&k| crate::layout::ends_sentence(&words[k].text)).map_or(from, |k| k + 1)
                }
                (Some(_), _) => to,
                _ => from,
            };
            for (k, o) in owner.iter_mut().enumerate().take(to).skip(from) {
                *o = if k < split { prev.or(after).unwrap_or(0) } else { after.or(prev).unwrap_or(0) };
            }
        }
        from = to + 1;
    }
    owner
}

/// How far outside the speech an alignment time may be and still say which
/// utterance its word belongs to, seconds (it lags a word's onset by up to
/// about half a second).
const ALIGN_NEAR_SECONDS: f64 = 1.0;

/// How far `t` is from the nearest utterance (0 inside one).
fn distance(blocks: &[(f64, f64)], t: f64) -> f64 {
    blocks
        .iter()
        .map(|&(s, e)| {
            if t < s {
                s - t
            } else if t > e {
                t - e
            } else {
                0.0
            }
        })
        .fold(f64::INFINITY, f64::min)
}

/// The utterance `t` falls in or, in a pause, the nearer one; the one before
/// at half its distance (alignment times lag the onset a little).
fn nearest(blocks: &[(f64, f64)], t: f64) -> usize {
    let after = blocks.partition_point(|&(s, _)| s <= t);
    match after {
        0 => 0,
        n if n == blocks.len() => n - 1,
        n => {
            let (prev, next) = (blocks[n - 1], blocks[n]);
            if t <= prev.1 || (t - prev.1) * 0.5 <= next.0 - t { n - 1 } else { n }
        }
    }
}

/// The utterance with the most speech inside `[start, end)` (slivers of
/// stretches crossing an edge don't count), if any has some.
fn most_voiced(blocks: &[(f64, f64)], map: &SpeechMap, start: f64, end: f64) -> Option<usize> {
    blocks
        .iter()
        .enumerate()
        .map(|(i, &(bs, be))| (i, speech_parts(&runs_in(map, bs, be), start.max(bs), end.min(be)).map(|p| p.2).sum()))
        .filter(|&(_, v): &(usize, f64)| v > 1e-9)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// How far from its token span an alignment time may be and still count
/// as confirmed by it, seconds (token timestamps are off by up to about that
/// around pauses and window starts).
const NEAR_SPAN_SECONDS: f64 = 2.0;

/// Which guesses to trust: the run of them that never goes back in time with
/// the most weight (`None`s are never kept). An alignment time near the
/// word's token span weighs double, so a stray one loses a tie.
fn trusted(words: &[Word], guess: &[Option<usize>], blocks: usize) -> Vec<bool> {
    let weight = |w: &Word| match w.at {
        Some(t) if t >= w.start - NEAR_SPAN_SECONDS && t <= w.end + NEAR_SPAN_SECONDS => 2u32,
        _ => 1,
    };
    // best[b]: the heaviest run ending in utterance b (weight, its last word).
    let mut best: Vec<Option<(u32, usize)>> = vec![None; blocks];
    let mut back: Vec<Option<usize>> = vec![None; guess.len()];
    for (i, g) in guess.iter().enumerate() {
        let Some(g) = *g else { continue };
        let prev = best[..=g].iter().flatten().copied().max_by_key(|&(w, _)| w);
        let score = prev.map_or(0, |p| p.0) + weight(&words[i]);
        back[i] = prev.map(|p| p.1);
        if best[g].is_none_or(|(w, _)| score >= w) {
            best[g] = Some((score, i));
        }
    }
    let mut keep = vec![false; guess.len()];
    let mut at = best.iter().flatten().copied().max_by_key(|&(w, _)| w).map(|p| p.1);
    while let Some(i) = at {
        keep[i] = true;
        at = back[i];
    }
    keep
}

/// The voiced stretches inside `[bs, be]`.
fn runs_in(map: &SpeechMap, bs: f64, be: f64) -> Vec<(f64, f64)> {
    map.runs.iter().copied().filter(|&(s, e)| s >= bs - 1e-9 && e <= be + 1e-9).collect()
}

/// Put one utterance's words onto its speech (pass 2 of [`fit_words`]).
fn place(words: &mut [Word], (bs, be): (f64, f64), map: &SpeechMap) {
    let runs = runs_in(map, bs, be);
    let mut voiced = vec![false; words.len()];
    for (i, w) in words.iter_mut().enumerate() {
        if let Some((a, b)) = speech_in(&runs, w.start.max(bs), w.end.min(be)) {
            w.start = a;
            w.end = b;
            voiced[i] = true;
        }
    }
    let anchors: Vec<usize> = (0..words.len()).filter(|&i| voiced[i]).collect();
    if anchors.is_empty() {
        spread(words, bs, be);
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
    for (n, &a) in anchors.iter().enumerate() {
        let group: Vec<usize> = (0..words.len()).filter(|&k| owner[k] == a).collect();
        if group.len() < 2 {
            continue;
        }
        let (mut lo, mut hi) = (words[a].start, words[a].end);
        // Words joining from before reach back to the start of the anchor's
        // voiced stretch (the utterance's start for its first anchor), words
        // from after on to its end; never past the neighbouring anchors.
        if group[0] < a {
            lo = match n.checked_sub(1).map(|p| anchors[p]) {
                None => bs,
                Some(p) => {
                    let run = runs.iter().find(|&&(s, e)| s <= lo + 1e-9 && e >= lo - 1e-9).map_or(lo, |r| r.0);
                    run.max(words[p].end)
                }
            }
            .min(lo);
        }
        if group[group.len() - 1] > a {
            hi = match anchors.get(n + 1) {
                None => be,
                Some(&q) => {
                    let run = runs.iter().rev().find(|&&(s, e)| s <= hi + 1e-9 && e >= hi - 1e-9).map_or(hi, |r| r.1);
                    run.min(words[q].start)
                }
            }
            .max(hi);
        }
        let idx: Vec<usize> = group;
        spread_some(words, &idx, lo, hi);
    }
}

/// Share `[lo, hi]` among `words` in order, by length.
fn spread(words: &mut [Word], lo: f64, hi: f64) {
    let idx: Vec<usize> = (0..words.len()).collect();
    spread_some(words, &idx, lo, hi);
}

fn spread_some(words: &mut [Word], idx: &[usize], lo: f64, hi: f64) {
    let weights: Vec<f64> = idx.iter().map(|&k| words[k].text.chars().count() as f64 + 1.0).collect();
    let total: f64 = weights.iter().sum();
    let mut at = lo;
    for (&k, weight) in idx.iter().zip(&weights) {
        let len = (hi - lo).max(0.0) * weight / total;
        words[k].start = at;
        words[k].end = at + len;
        at += len;
    }
}

/// The voiced stretches overlapping `[start, end)`: each one's part inside,
/// and its score (the part's length, half for a stretch carrying on past an
/// edge). A sliver of a stretch that crosses one edge, shorter than
/// [`MIN_RUN_SECONDS`], is left out: it is the end of the word before (or
/// the start of the word after), not this one.
fn speech_parts(runs: &[(f64, f64)], start: f64, end: f64) -> impl Iterator<Item = (f64, f64, f64)> + '_ {
    runs.iter().filter(move |&&(s, e)| s < end && e > start && end > start).filter_map(move |&(s, e)| {
        let (a, b) = (s.max(start), e.min(end));
        let (before, after) = (s < start, e > end);
        match (before, after) {
            (false, false) => Some((a, b, b - a)),
            (true, true) => Some((a, b, (b - a) * 0.5)),
            _ if b - a < MIN_RUN_SECONDS - 1e-9 => None,
            _ => Some((a, b, (b - a) * 0.5)),
        }
    })
}

/// The voiced part of `[start, end)` that most likely is the word said there
/// (pass 2 of [`fit_words`]); `None` when nothing in it is voiced.
fn speech_in(runs: &[(f64, f64)], start: f64, end: f64) -> Option<(f64, f64)> {
    if end <= start {
        return None;
    }
    let parts: Vec<(f64, f64, f64)> = speech_parts(runs, start, end).collect();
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

    fn texts(phrases: &[crate::layout::Phrase]) -> Vec<String> {
        phrases.iter().map(|p| p.text.replace('\n', " ")).collect()
    }

    /// The bug report (captions-fix-2), with invented words and the real
    /// recording's timing: a short sentence, a 1.9 s pause (the mic is gated
    /// to digital silence), then the next sentence. whisper's token
    /// timestamps put its first word, "hold", at 10.30..11.04 s: in the
    /// silence, touching the last 20 ms of "ready". It used to be fitted onto
    /// that 20 ms sliver and shown as "okay I'm ready hold", with the next
    /// caption missing it. The alignment time (12.42 s) says where it is said.
    fn pause_then_one_word() -> (SpeechMap, Vec<Word>) {
        let map = SpeechMap { runs: vec![(9.34, 9.56), (9.80, 10.06), (10.14, 10.32), (12.26, 12.86), (12.88, 13.24)] };
        let words = vec![
            Word::heard("okay", 9.81, 9.82, 9.90),
            Word::heard("I'm", 9.82, 10.02, 10.02),
            Word::heard("ready", 10.02, 10.30, 10.26),
            Word::heard("hold", 10.30, 11.04, 12.42),
            Word::heard("I", 11.04, 11.12, 12.52),
            Word::heard("forgot", 11.12, 12.15, 12.66),
            Word::heard("my", 12.15, 12.77, 12.86),
            Word::heard("notes", 12.77, 13.14, 13.12),
        ];
        (map, words)
    }

    #[test]
    fn the_first_word_after_a_pause_starts_the_next_caption() {
        let (map, mut w) = pause_then_one_word();
        fit_words(&mut w, &map);
        let hold = &w[3];
        assert!(hold.start >= 12.26 - 1e-9, "{w:?}");
        assert!(w[2].end <= 10.32 + 1e-9, "{w:?}");
        for l in [crate::Layout::landscape(), crate::Layout::vertical()] {
            let p = crate::layout::phrases(&w, &l);
            assert_eq!(texts(&p), ["okay I'm ready", "hold I forgot my notes"], "{w:?}");
        }
    }

    /// The same without alignment times (a model with no preset): the sliver
    /// of "ready" doesn't count as "hold"'s sound, so the words with no
    /// speech in their spans start the next utterance.
    #[test]
    fn without_alignment_a_sliver_of_the_word_before_is_not_claimed() {
        let (map, mut w) = pause_then_one_word();
        for x in &mut w {
            x.at = None;
        }
        fit_words(&mut w, &map);
        assert!(w[3].start >= 12.26 - 1e-9, "{w:?}");
        let p = crate::layout::phrases(&w, &crate::Layout::landscape());
        assert_eq!(texts(&p), ["okay I'm ready", "hold I forgot my notes"]);
    }

    /// At the start of a 30 s window whisper's token timestamps restart near
    /// the window edge (59.96 s) although the speech is at 61.1 s, and one
    /// alignment time is a stray far back (43.2 s, inside an earlier
    /// utterance). The words still land on their own speech, in order.
    #[test]
    fn a_window_boundary_and_a_stray_alignment_time_do_not_move_words() {
        let map = SpeechMap { runs: vec![(41.0, 44.0), (58.5, 59.5), (61.1, 62.66)] };
        let mut w = vec![
            Word::heard("before", 58.5, 59.5, 58.8),
            Word::heard("so", 59.96, 59.98, 43.24),
            Word::heard("this", 60.07, 60.73, 61.40),
            Word::heard("is", 60.73, 61.0, 61.70),
            Word::heard("after", 61.0, 62.0, 62.10),
        ];
        fit_words(&mut w, &map);
        assert!(w[0].start >= 58.5 - 1e-9 && w[0].end <= 59.5 + 1e-9, "{w:?}");
        for x in &w[1..] {
            assert!(x.start >= 61.1 - 1e-9 && x.end <= 62.66 + 1e-9, "{w:?}");
        }
        assert!(w.windows(2).all(|p| p[0].end <= p[1].start + 1e-9));
        let p = crate::layout::phrases(&w, &crate::Layout::landscape());
        assert_eq!(texts(&p), ["before", "so this is after"]);
    }

    /// A word after the last pause of a recording is kept, on its own sound.
    #[test]
    fn the_last_word_after_a_pause_is_kept() {
        let map = SpeechMap { runs: vec![(1.0, 2.0), (5.0, 5.3)] };
        let mut w = vec![
            Word::heard("one", 1.0, 1.5, 1.1),
            Word::heard("two", 1.5, 2.0, 1.6),
            Word::heard("bye", 2.0, 6.5, 5.1),
        ];
        fit_words(&mut w, &map);
        assert!((w[2].start - 5.0).abs() < 1e-9 && (w[2].end - 5.3).abs() < 1e-9, "{w:?}");
        let p = crate::layout::phrases(&w, &crate::Layout::landscape());
        assert_eq!(texts(&p), ["one two", "bye"]);
    }

    /// whisper writes words for a long stretch with no voice at all ("you
    /// you you" over a gated mic); their alignment times are scattered over
    /// the silence. They stay together, with the speech after the silence (as
    /// they always were), instead of being split between both sides.
    #[test]
    fn words_with_no_voice_stay_together_after_the_silence() {
        let map = SpeechMap { runs: vec![(14.78, 15.80), (61.1, 62.66)] };
        let mut w = vec![Word::heard("setup", 15.46, 15.72, 15.70)];
        for (i, at) in [37.24, 43.24, 43.84, 48.66, 51.02, 55.36].into_iter().enumerate() {
            let t = 35.04 + i as f64 * 4.0;
            w.push(Word::heard("you", t, t + 0.02, at));
        }
        w.push(Word::heard("real", 61.0, 61.8, 61.3));
        fit_words(&mut w, &map);
        assert!(w[1..].iter().all(|x| x.start >= 61.1 - 1e-9), "{w:?}");
        let p = crate::layout::phrases(&w, &crate::Layout::landscape());
        assert_eq!(texts(&p), ["setup", "you you you you you you real"]);
    }
}

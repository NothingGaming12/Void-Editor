//! Grouping timed words into caption phrases: short, one or two lines,
//! broken at pauses and sentence ends.

/// One recognised word, in seconds of the **source file's** audio.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub start: f64,
    pub end: f64,
    /// When whisper's cross-attention alignment (DTW) heard the word, seconds
    /// (`None` when the model has no alignment preset, or for the later words
    /// of a segment that held several). Usually a little after the word's
    /// onset; [`crate::speech::fit_words`] uses it to tell which stretch of
    /// speech the word belongs to, since `start`/`end` (whisper's token
    /// timestamps) can sit seconds away in the pause before it.
    pub at: Option<f64>,
}

impl Word {
    pub fn new(text: &str, start: f64, end: f64) -> Self {
        Word { text: text.trim().to_string(), start, end, at: None }
    }

    /// [`Word::new`] with the alignment time `at`.
    pub fn heard(text: &str, start: f64, end: f64, at: f64) -> Self {
        Word { at: Some(at), ..Word::new(text, start, end) }
    }

    pub fn mid(&self) -> f64 {
        (self.start + self.end) / 2.0
    }
}

/// How phrases are cut.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// Most characters on a line.
    pub max_line_chars: usize,
    /// Most lines in a caption (the character budget is `max_line_chars × max_lines`).
    pub max_lines: usize,
    /// Longest a caption stays on screen, seconds.
    pub max_seconds: f64,
    /// A silence this long or longer starts a new caption, and no caption is
    /// ever joined across one (a word said after it belongs with the speech
    /// that follows), seconds.
    pub gap_break: f64,
    /// Shortest a caption is held, when the next one leaves room.
    pub min_seconds: f64,
    /// Held this long after the last word (when the next caption leaves room).
    pub hold: f64,
    /// A caption that can't stay on screen this long (the next one starts too
    /// soon) is merged into its nearest neighbour, seconds.
    pub min_fragment: f64,
    /// A gap shorter than this between two captions is closed (the first one
    /// stays up until the next appears), so they don't flicker, seconds.
    pub close_gap: f64,
}

impl Layout {
    /// 16:9: wide lines, up to 5 s on screen.
    pub fn landscape() -> Self {
        Layout {
            max_line_chars: 42,
            max_lines: 2,
            max_seconds: 5.0,
            gap_break: crate::speech::PAUSE_SECONDS,
            min_seconds: 0.6,
            hold: 0.15,
            min_fragment: 0.4,
            close_gap: 0.5,
        }
    }

    /// 9:16 (Shorts): narrow lines, quicker captions.
    pub fn vertical() -> Self {
        Layout {
            max_line_chars: 20,
            max_lines: 2,
            max_seconds: 3.0,
            gap_break: crate::speech::PAUSE_SECONDS,
            min_seconds: 0.5,
            hold: 0.1,
            min_fragment: 0.3,
            close_gap: 0.4,
        }
    }

    /// The layout that suits a project frame.
    pub fn for_canvas(width: u32, height: u32) -> Self {
        if height > width { Self::vertical() } else { Self::landscape() }
    }
}

/// A caption's words laid out, in source seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Phrase {
    /// The text, with a line break where it wraps.
    pub text: String,
    pub start: f64,
    pub end: f64,
    /// Each word: its byte range in `text` and when it is said (source seconds).
    pub words: Vec<PhraseWord>,
}

/// One word of a [`Phrase`].
#[derive(Clone, Debug, PartialEq)]
pub struct PhraseWord {
    pub from: usize,
    pub to: usize,
    pub start: f64,
    pub end: f64,
}

/// Whisper's non-speech markers: `[BLANK_AUDIO]`, `(music)`, `♪`.
pub fn is_non_speech(text: &str) -> bool {
    let t = text.trim();
    t.is_empty()
        || (t.starts_with('[') && t.ends_with(']'))
        || (t.starts_with('(') && t.ends_with(')'))
        || t.chars().all(|c| !c.is_alphanumeric())
            && t.chars().any(|c| matches!(c, '♪' | '♫' | '♬' | '*' | '_' | '-' | '–' | '—'))
}

pub(crate) fn ends_sentence(w: &str) -> bool {
    w.trim_end_matches(['"', '\'', ')', '”']).ends_with(['.', '?', '!', '…'])
}

fn ends_clause(w: &str) -> bool {
    w.trim_end_matches(['"', '\'', ')', '”']).ends_with([',', ';', ':', '—'])
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

/// The best way to show `words` on at most two lines: the longest line's
/// length and the index where the second line starts (`words.len()` = one
/// line). Two lines split where the longest is shortest; ties go to the
/// shorter first line (a pyramid reads better).
fn best_split(words: &[&str], max_line_chars: usize) -> (usize, usize) {
    let total: usize = words.iter().map(|w| chars(w)).sum::<usize>() + words.len().saturating_sub(1);
    if total <= max_line_chars || words.len() < 2 {
        return (total, words.len());
    }
    let mut best = (usize::MAX, 1);
    for i in 1..words.len() {
        let a: usize = words[..i].iter().map(|w| chars(w)).sum::<usize>() + i - 1;
        let b: usize = words[i..].iter().map(|w| chars(w)).sum::<usize>() + words.len() - i - 1;
        let longest = a.max(b);
        if longest < best.0 {
            best = (longest, i);
        }
    }
    best
}

/// Break `words` into at most two lines (see [`best_split`]), joined with
/// `\n`; one line when it fits in `max_line_chars`.
pub fn break_lines(words: &[&str], max_line_chars: usize) -> String {
    match best_split(words, max_line_chars) {
        (_, i) if i >= words.len() => words.join(" "),
        (_, i) => format!("{}\n{}", words[..i].join(" "), words[i..].join(" ")),
    }
}

/// The longest a word is plausibly held: whisper's end is unreliable around
/// pauses and music (see [`phrases`]).
fn said_by(w: &Word) -> f64 {
    w.end.min(w.start + (0.4f64).max(0.12 * chars(&w.text) as f64))
}

/// When each group of words is on screen: from its first word to its last
/// (held for the layout's hold and minimum), never into the next group.
fn spans(groups: &[Vec<&Word>], layout: &Layout) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = groups
        .iter()
        .map(|g| {
            let start = g[0].start;
            let end = said_by(g[g.len() - 1]).max(start);
            (start, (end + layout.hold).max(start + layout.min_seconds))
        })
        .collect();
    for i in 0..out.len() {
        let room = out.get(i + 1).map_or(f64::INFINITY, |n| n.0);
        let s = &mut out[i];
        s.1 = s.1.min(room).max(s.0);
        // A short gap before the next caption is closed.
        if room - s.1 < layout.close_gap {
            s.1 = room;
        }
    }
    out
}

/// Group `words` (in time order) into phrases. A new phrase starts at a
/// pause, after a sentence end, after a comma once the phrase is a line
/// long, and whenever the next word would overflow the character or time
/// budget. Non-speech markers are dropped. Ends are stretched to the layout's
/// hold and minimum, never past the next phrase; a short gap to the next
/// phrase is closed, and a phrase that would be on screen for less than the
/// layout's `min_fragment` joins its nearest neighbour when the two fit
/// together.
pub fn phrases(words: &[Word], layout: &Layout) -> Vec<Phrase> {
    let mut out: Vec<Vec<&Word>> = vec![];
    let mut cur: Vec<&Word> = vec![];
    let mut cur_chars = 0usize;
    // Whether `texts` no longer fits the lines allowed.
    let overflows = |texts: &[&str]| {
        let longest = if layout.max_lines < 2 {
            texts.iter().map(|t| chars(t)).sum::<usize>() + texts.len() - 1
        } else {
            best_split(texts, layout.max_line_chars).0
        };
        longest > layout.max_line_chars
    };
    let texts = |ws: &[&Word]| -> Vec<String> { ws.iter().map(|w| w.text.clone()).collect() };
    for w in words.iter().filter(|w| !is_non_speech(&w.text)) {
        if let Some(last) = cur.last() {
            let mut t = texts(&cur);
            t.push(w.text.clone());
            let too_long = overflows(&t.iter().map(String::as_str).collect::<Vec<_>>());
            // A pause is measured from where whisper (after `speech::fit_words`)
            // says the last word ends, not from the capped end shown on
            // screen: capping first would invent pauses in the middle of
            // continuous speech and strand single words.
            let paused = w.start - last.end >= layout.gap_break - 1e-9;
            let too_slow = said_by(w) - cur[0].start > layout.max_seconds;
            let sentence = ends_sentence(&last.text);
            let clause = ends_clause(&last.text) && cur_chars >= layout.max_line_chars;
            if too_long || paused || too_slow || sentence || clause {
                out.push(std::mem::take(&mut cur));
                cur_chars = 0;
            }
        }
        cur_chars += chars(&w.text) + usize::from(!cur.is_empty());
        cur.push(w);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    // Fragments: a group squeezed below `min_fragment` by the next one joins
    // the nearer neighbour, if the joined words still fit the lines and the
    // time budget and no pause lies between them (a word after a pause never
    // joins the caption before it, nor one before a pause the caption after).
    // One merge at a time, until none is left.
    loop {
        let sp = spans(&out, layout);
        let fits = |a: &[&Word], b: &[&Word]| {
            let joined: Vec<&str> = a.iter().chain(b).map(|w| w.text.as_str()).collect();
            !overflows(&joined) && said_by(b[b.len() - 1]) - a[0].start <= layout.max_seconds + layout.min_fragment
        };
        let merge = (0..out.len()).find_map(|i| {
            if sp[i].1 - sp[i].0 >= layout.min_fragment - 1e-9 {
                return None;
            }
            // Gaps between the spoken words, to the previous and next group.
            let gap = |a: &[&Word], b: &[&Word]| b[0].start - a[a.len() - 1].end;
            let joinable = |a: &[&Word], b: &[&Word]| fits(a, b) && gap(a, b) < layout.gap_break - 1e-9;
            let before = (i > 0 && joinable(&out[i - 1], &out[i])).then(|| gap(&out[i - 1], &out[i]));
            let after = (i + 1 < out.len() && joinable(&out[i], &out[i + 1])).then(|| gap(&out[i], &out[i + 1]));
            match (before, after) {
                (Some(b), Some(a)) => Some(if a < b { i } else { i - 1 }),
                (Some(_), None) => Some(i - 1),
                (None, Some(_)) => Some(i),
                (None, None) => None,
            }
        });
        let Some(i) = merge else { break };
        let next = out.remove(i + 1);
        out[i].extend(next);
    }
    let sp = spans(&out, layout);
    out.iter()
        .zip(sp)
        .map(|(ws, (start, end))| {
            let texts: Vec<&str> = ws.iter().map(|w| w.text.as_str()).collect();
            let text = break_lines(&texts, layout.max_line_chars);
            // The text is the words joined by a space or a line break, in order.
            let mut at = 0;
            let timed = ws
                .iter()
                .filter_map(|w| {
                    let from = at + text[at..].find(w.text.as_str())?;
                    at = from + w.text.len();
                    Some(PhraseWord { from, to: at, start: w.start, end: said_by(w).max(w.start) })
                })
                .collect();
            Phrase { text, start, end, words: timed }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words spoken one per `step` seconds from `start`.
    fn say(text: &str, start: f64, step: f64) -> Vec<Word> {
        text.split_whitespace()
            .enumerate()
            .map(|(i, w)| Word::new(w, start + i as f64 * step, start + i as f64 * step + step * 0.8))
            .collect()
    }

    #[test]
    fn every_word_knows_its_place_in_the_text_and_its_time() {
        let mut w = say("so today we are going to look at how to edit a video fast without losing quality", 2.0, 0.25);
        w.extend(say("Done.", 30.0, 0.3));
        for l in [Layout::landscape(), Layout::vertical()] {
            let ph = phrases(&w, &l);
            let mut seen = 0;
            for p in &ph {
                assert!(!p.words.is_empty());
                for pw in &p.words {
                    let said: Vec<&Word> = w.iter().filter(|x| x.start == pw.start).collect();
                    assert_eq!(said.len(), 1);
                    assert_eq!(&p.text[pw.from..pw.to], said[0].text, "range holds exactly the word");
                    assert!(pw.end >= pw.start && pw.end <= said[0].end + 1e-9, "never longer than whisper's");
                    seen += 1;
                }
                assert!(p.words.windows(2).all(|x| x[0].to <= x[1].from && x[0].start <= x[1].start));
            }
            assert_eq!(seen, w.len());
        }
    }

    #[test]
    fn short_speech_is_one_caption() {
        let p = phrases(&say("Hello there my friend", 1.0, 0.3), &Layout::landscape());
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].text, "Hello there my friend");
        assert_eq!(p[0].start, 1.0);
        assert!(p[0].end > 1.9, "held a moment after the last word");
    }

    #[test]
    fn pauses_and_sentence_ends_start_new_captions() {
        let mut w = say("First thing.", 0.0, 0.3);
        w.extend(say("Second thing", 1.0, 0.3)); // sentence end
        w.extend(say("after a pause", 4.0, 0.3)); // pause
        let p = phrases(&w, &Layout::landscape());
        let texts: Vec<_> = p.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, ["First thing.", "Second thing", "after a pause"]);
        assert!(p.windows(2).all(|x| x[0].end <= x[1].start), "no overlap");
    }

    #[test]
    fn long_speech_wraps_to_two_balanced_lines_within_budget() {
        let text = "so today we are going to look at how to edit a video fast without losing quality and keep the picture sharp";
        let l = Layout::landscape();
        let p = phrases(&say(text, 0.0, 0.25), &l);
        assert!(p.len() >= 2);
        for ph in &p {
            let lines: Vec<_> = ph.text.lines().collect();
            assert!(lines.len() <= l.max_lines, "{ph:?}");
            assert!(lines.iter().all(|x| x.chars().count() <= l.max_line_chars), "{ph:?}");
            assert!(ph.end - ph.start <= l.max_seconds + l.hold + 1e-9);
        }
        let joined: Vec<_> = p.iter().flat_map(|p| p.text.split_whitespace()).collect();
        assert_eq!(joined.join(" "), text, "every word, in order");
        // Balanced: the two lines of a long caption differ by only a few characters.
        let two = p.iter().find(|p| p.text.contains('\n')).expect("a two-line caption");
        let (a, b) = two.text.split_once('\n').unwrap();
        assert!(a.chars().count().abs_diff(b.chars().count()) <= 10, "{two:?}");
    }

    #[test]
    fn vertical_video_gets_narrower_and_quicker_captions() {
        let text = "this is a sentence that keeps going and going without any pause at all";
        let w = say(text, 0.0, 0.25);
        let wide = phrases(&w, &Layout::for_canvas(1920, 1080));
        let tall = phrases(&w, &Layout::for_canvas(1080, 1920));
        assert!(tall.len() > wide.len());
        for ph in &tall {
            assert!(ph.text.lines().all(|l| l.chars().count() <= 20), "{ph:?}");
            assert!(ph.end - ph.start <= 3.1);
        }
    }

    #[test]
    fn a_word_whisper_stretches_over_silence_is_not_held_for_it() {
        let p = phrases(&[Word::new("units.", 72.0, 80.0)], &Layout::landscape());
        assert!(p[0].end - p[0].start < 1.5, "{p:?}");
    }

    #[test]
    fn non_speech_markers_are_dropped() {
        let mut w =
            vec![Word::new("[BLANK_AUDIO]", 0.0, 2.0), Word::new("(music)", 2.0, 3.0), Word::new("♪", 3.0, 4.0)];
        w.extend(say("hello", 4.5, 0.4));
        let p = phrases(&w, &Layout::landscape());
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].text, "hello");
        assert!(phrases(&[], &Layout::landscape()).is_empty());
    }

    #[test]
    fn a_single_word_is_held_for_the_minimum_when_there_is_room() {
        let l = Layout::landscape();
        let p = phrases(&[Word::new("Yes.", 5.0, 5.1)], &l);
        assert!((p[0].end - p[0].start - l.min_seconds).abs() < 1e-9);
        // ...but never into the next caption.
        let mut w = vec![Word::new("Yes.", 5.0, 5.1)];
        w.extend(say("and then", 5.45, 0.2));
        let p = phrases(&w, &l);
        assert_eq!(p.len(), 2);
        assert!(p[0].end <= p[1].start + 1e-9);
    }

    /// The bug report's recording: whisper's word ends are capped for display,
    /// but the cap must not invent pauses in continuous speech ("I've" | "been"
    /// | "following a false prophet." came out as three captions).
    #[test]
    fn capped_word_ends_do_not_split_continuous_speech() {
        let w = vec![
            Word::new("I've", 13.02, 14.53),
            Word::new("been", 14.53, 15.93),
            Word::new("following", 15.93, 16.48),
            Word::new("a", 16.48, 16.84),
            Word::new("false", 16.84, 17.24),
            Word::new("prophet.", 17.24, 17.84),
        ];
        let p = phrases(&w, &Layout::landscape());
        let texts: Vec<_> = p.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, ["I've been following a false prophet."]);
        assert!((p[0].start - 13.02).abs() < 1e-9);
    }

    #[test]
    fn a_fragment_squeezed_by_the_next_caption_joins_its_nearest_neighbour() {
        let l = Layout::landscape();
        // "So." can only be shown for 0.25 s before "what now" starts.
        let mut w = say("Okay then.", 1.0, 0.3);
        w.push(Word::new("So.", 3.0, 3.1));
        w.extend(say("what now", 3.25, 0.3));
        let p = phrases(&w, &l);
        let texts: Vec<_> = p.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, ["Okay then.", "So. what now"]);
        // Nothing left on screen for less than the minimum, nothing overlaps.
        assert!(p.iter().all(|p| p.end - p.start >= l.min_fragment - 1e-9), "{p:?}");
        assert!(p.windows(2).all(|x| x[0].end <= x[1].start + 1e-9));
        // A fragment that doesn't fit either neighbour stays as it is.
        let tight = Layout { max_line_chars: 6, max_lines: 1, ..l.clone() };
        let p = phrases(&[Word::new("abcde.", 0.0, 0.1), Word::new("fghij", 0.2, 0.5)], &tight);
        assert_eq!(p.len(), 2);
    }

    #[test]
    fn short_gaps_between_captions_close() {
        let l = Layout::landscape();
        let mut w = say("First sentence here.", 0.0, 0.3);
        // Shown until about 0.94 s; the next starts 0.3 s later.
        w.extend(say("Second one", 1.25, 0.3));
        w.extend(say("Far away", 6.0, 0.3));
        let p = phrases(&w, &l);
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].end, p[1].start, "a short gap is closed");
        assert!(p[2].start - p[1].end > l.close_gap, "a real pause stays");
    }

    #[test]
    fn lines_break_where_the_longest_is_shortest() {
        assert_eq!(break_lines(&["a", "bb", "ccc"], 20), "a bb ccc");
        assert_eq!(break_lines(&["aaaa", "bbbb", "cccc", "dddd"], 9), "aaaa bbbb\ncccc dddd");
        assert_eq!(break_lines(&["supercalifragilistic"], 5), "supercalifragilistic");
    }
}

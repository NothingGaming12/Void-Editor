//! Dropping words whisper made up: loops of one word or one phrase, and words
//! heard where nobody speaks.
//!
//! [`crate::gate`] keeps long silences away from whisper, which prevents most
//! of them. What it can't prevent:
//!
//! - **Loops.** whisper's decoder can get stuck repeating a word ("you you you
//!   ...") or a phrase, also over sound (game audio or music under the voice,
//!   where nothing is ever silent). [`drop_loops`] keeps one copy of a word
//!   repeated more than [`MAX_SAME_WORD`] times in a row, or of a phrase
//!   repeated more than [`MAX_SAME_PHRASE`] times. Real repeats ("no no no",
//!   "go go go go") are within the limits and stay.
//! - **Bursts.** A loop that changes a little each time ("I'm gonna have to
//!   block up my gun. I'm gonna have to try to kill them. I'm gonna have
//!   to ...") isn't a repeat word for word, but whisper's alignment shows it:
//!   it stacks all of those words on one instant, since none of them is in the
//!   audio. Real speech is at most about 8 words a second (9 at the very
//!   fastest on the test recordings). [`drop_bursts`] finds more than
//!   [`MAX_WORDS_PER_SECOND`] words in a row aligned within one second and
//!   keeps only their first pass: up to where the burst's first word comes
//!   round again.
//! - **Words in silence.** A word whose alignment time lies in a silence (no
//!   voiced region, see [`crate::gate::Voice`]) and whose whole span does too
//!   was not said: [`drop_unvoiced`]. With the gate on this rarely triggers
//!   (whisper only hears voiced regions); it guards a chunk with too little
//!   silence to gate.

use crate::gate::Voice;
use crate::layout::Word;

/// A word may be said this many times in a row ("no, no, no, no, no").
pub const MAX_SAME_WORD: usize = 6;
/// A phrase of two or more words may be said this many times in a row.
pub const MAX_SAME_PHRASE: usize = 3;
/// The longest phrase looked for, words.
pub const MAX_PHRASE_WORDS: usize = 12;
/// More words than this in a row, aligned within one second, are a burst.
pub const MAX_WORDS_PER_SECOND: usize = 12;

/// A word as compared for repeats: lowercase letters, digits and apostrophes
/// ("You," and "you." are the same word).
pub fn key(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric() || *c == '\'').flat_map(char::to_lowercase).collect()
}

/// Drop loops (see the module notes): wherever a word or phrase repeats more
/// often in a row than its limit, keep its first copy and drop the others,
/// with any partial copy that follows them. Returns how many were dropped.
pub fn drop_loops(words: &mut Vec<Word>) -> usize {
    let keys: Vec<String> = words.iter().map(|w| key(&w.text)).collect();
    let n = keys.len();
    let mut keep = vec![true; n];
    let mut i = 0;
    'next: while i < n {
        if keys[i].is_empty() {
            i += 1;
            continue;
        }
        for k in 1..=MAX_PHRASE_WORDS.min((n - i) / 2) {
            let same = |a: usize, b: usize| keys[a] == keys[b];
            let mut copies = 1;
            while i + (copies + 1) * k <= n && (0..k).all(|j| same(i + copies * k + j, i + j)) {
                copies += 1;
            }
            let limit = if k == 1 { MAX_SAME_WORD } else { MAX_SAME_PHRASE };
            if copies > limit {
                let mut end = i + copies * k;
                // A copy cut short at the end of the loop goes too.
                let mut j = 0;
                while j < k && end < n && same(end, i + j) {
                    end += 1;
                    j += 1;
                }
                for x in &mut keep[i + k..end] {
                    *x = false;
                }
                i = end;
                continue 'next;
            }
        }
        i += 1;
    }
    retain_marked(words, &keep)
}

/// Drop bursts (see the module notes). A word without an alignment time ends
/// a burst. Returns how many were dropped.
pub fn drop_bursts(words: &mut Vec<Word>) -> usize {
    let n = words.len();
    let mut keep = vec![true; n];
    let mut i = 0;
    while i < n {
        let Some(t0) = words[i].at else {
            i += 1;
            continue;
        };
        // The words in a row from here aligned within a second of this one.
        let end = (i..n).find(|&j| words[j].at.is_none_or(|t| t < t0 - 0.05 || t > t0 + 1.0)).unwrap_or(n);
        if end - i <= MAX_WORDS_PER_SECOND {
            i += 1;
            continue;
        }
        let first = key(&words[i].text);
        let pass = (i + 1..end).find(|&j| key(&words[j].text) == first).unwrap_or(end).min(i + MAX_WORDS_PER_SECOND);
        for x in &mut keep[pass..end] {
            *x = false;
        }
        i = end;
    }
    retain_marked(words, &keep)
}

/// Drop words heard in silence (see the module notes): an alignment time
/// outside every voiced region and a span that touches none. Words without
/// an alignment time are kept. Returns how many were dropped.
pub fn drop_unvoiced(words: &mut Vec<Word>, voice: &Voice) -> usize {
    if voice.everywhere {
        return 0;
    }
    let keep: Vec<bool> = words
        .iter()
        .map(|w| match w.at {
            Some(t) => voice.contains(t) || voice.overlaps(w.start, w.end),
            None => true,
        })
        .collect();
    retain_marked(words, &keep)
}

fn retain_marked(words: &mut Vec<Word>, keep: &[bool]) -> usize {
    let before = words.len();
    let mut i = 0;
    words.retain(|_| {
        i += 1;
        keep[i - 1]
    });
    before - words.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words one after the other, 0.3 s each from `from`, aligned at their middle.
    fn said(text: &str, from: f64) -> Vec<Word> {
        text.split_whitespace()
            .enumerate()
            .map(|(i, t)| {
                let s = from + i as f64 * 0.3;
                Word::heard(t, s, s + 0.3, s + 0.15)
            })
            .collect()
    }

    fn text(words: &[Word]) -> String {
        words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn keys_ignore_case_and_punctuation() {
        assert_eq!(key("You,"), "you");
        assert_eq!(key("I'm"), "i'm");
        assert_eq!(key("..."), "");
    }

    #[test]
    fn a_looping_word_keeps_one_copy() {
        let mut w = said(&format!("{}The heck is that?", "you ".repeat(15)), 0.0);
        assert_eq!(drop_loops(&mut w), 14);
        assert_eq!(text(&w), "you The heck is that?");
        // Case and punctuation don't hide a loop.
        let mut w = said("Yo yo, yo. YO yo! yo yo okay", 0.0);
        drop_loops(&mut w);
        assert_eq!(text(&w), "Yo okay");
    }

    #[test]
    fn real_repeats_stay() {
        for s in [
            "no no no",
            "no no no no wait",
            "No, no, no, no, no.",
            "go go go go go go",
            "let's go let's go let's go",
            "that that is",
        ] {
            let mut w = said(s, 0.0);
            assert_eq!(drop_loops(&mut w), 0, "{s}");
            assert_eq!(text(&w), s);
        }
    }

    #[test]
    fn a_looping_phrase_keeps_one_copy() {
        let mut w = said(&format!("ok {}and then", "oh my god ".repeat(13)), 0.0);
        drop_loops(&mut w);
        assert_eq!(text(&w), "ok oh my god and then");
        // A sentence repeated many times, the last copy cut short.
        let mut w = said(&format!("{}I'm so bad", "I'm so bad at this game. ".repeat(6)), 0.0);
        drop_loops(&mut w);
        assert_eq!(text(&w), "I'm so bad at this game.");
    }

    #[test]
    fn a_burst_on_one_instant_keeps_its_first_pass() {
        let mut w = said("so then", 120.0);
        // A loop that changes as it goes, every word stacked on 122.54 s.
        let looped = "I'm gonna have to block up my gun. I'm gonna have to try to kill them. ".repeat(3);
        for t in looped.split_whitespace() {
            w.push(Word::heard(t, 122.0, 122.1, 122.54));
        }
        w.extend(said("after that", 125.0));
        assert!(drop_bursts(&mut w) > 0);
        assert_eq!(text(&w), "so then I'm gonna have to block up my gun. after that");
        // A burst whose first word never comes round keeps at most a second's worth.
        let mut w: Vec<Word> =
            (0..40).map(|i| Word::heard(&format!("w{i}"), 1.0, 1.1, 1.0 + i as f64 * 0.01)).collect();
        drop_bursts(&mut w);
        assert_eq!(w.len(), MAX_WORDS_PER_SECOND);
    }

    #[test]
    fn fast_real_speech_is_not_a_burst() {
        // Nine words in a second (the fastest on the test recordings), and
        // twelve: no burst.
        for (n, step) in [(9, 0.11), (12, 0.08)] {
            let mut w: Vec<Word> =
                (0..n).map(|i| Word::heard(&format!("w{i}"), 0.0, 0.1, 5.0 + i as f64 * step)).collect();
            assert_eq!(drop_bursts(&mut w), 0);
        }
        // Words without alignment times are never a burst.
        let mut w: Vec<Word> = (0..30).map(|i| Word::new(&format!("w{i}"), 1.0, 1.1)).collect();
        assert_eq!(drop_bursts(&mut w), 0);
    }

    #[test]
    fn words_in_silence_go_and_words_near_speech_stay() {
        let voice = Voice { regions: vec![(0.6, 3.0), (20.0, 22.0)], everywhere: false };
        let mut w = said("hello there", 1.0);
        // A loop over the silence (alignment times and spans in it).
        for i in 0..6 {
            let t = 5.0 + i as f64 * 2.0;
            w.push(Word::heard("you", t, t + 0.05, t + 0.5));
        }
        // A word whose span reaches into speech is kept, whatever its alignment.
        w.push(Word::heard("so", 17.0, 20.2, 18.0));
        // No alignment time: kept.
        w.push(Word::new("um", 15.0, 15.2));
        w.extend(said("real words", 20.5));
        assert_eq!(drop_unvoiced(&mut w, &voice), 6);
        assert_eq!(text(&w), "hello there so um real words");
        // No silence to go by: nothing is dropped.
        let mut w = said("you you", 40.0);
        assert_eq!(drop_unvoiced(&mut w, &Voice::everywhere(10.0)), 0);
    }

    /// Randomized: real speech (no word more than four times in a row, no
    /// phrase more than three times, every word on a voiced region) loses
    /// nothing, and the order is kept.
    #[test]
    fn real_speech_is_conserved() {
        let vocab = ["no", "go", "yes", "I", "think", "so", "that", "is", "it", "the", "game", "what"];
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for _ in 0..500 {
            let len = 1 + rand(80);
            let mut text: Vec<&str> = vec![];
            while text.len() < len {
                let word = vocab[rand(vocab.len())];
                if text.last() == Some(&word) {
                    continue;
                }
                // Real repeats: up to the limit.
                for _ in 0..1 + rand(MAX_SAME_WORD) {
                    text.push(word);
                }
            }
            if repeats_beyond_limit(&text) {
                continue;
            }
            let w = said(&text.join(" "), 1.0);
            let mut got = w.clone();
            let voice = Voice { regions: vec![(0.5, 1.5 + text.len() as f64 * 0.3)], everywhere: false };
            assert_eq!(drop_unvoiced(&mut got, &voice), 0);
            assert_eq!(drop_loops(&mut got), 0, "{}", text.join(" "));
            assert_eq!(drop_bursts(&mut got), 0);
            assert_eq!(got, w);
        }
    }

    /// A plain check, independent of [`drop_loops`]: does any phrase of up to
    /// [`MAX_PHRASE_WORDS`] words repeat in a row beyond its limit?
    fn repeats_beyond_limit(t: &[&str]) -> bool {
        (1..=MAX_PHRASE_WORDS).any(|k| {
            let limit = if k == 1 { MAX_SAME_WORD } else { MAX_SAME_PHRASE };
            (0..t.len()).any(|i| {
                let copies =
                    (0..).take_while(|c| i + (c + 1) * k <= t.len() && t[i + c * k..][..k] == t[i..][..k]).count();
                copies > limit
            })
        })
    }
}

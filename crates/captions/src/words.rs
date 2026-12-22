//! The user's own words: names and game terms whisper should expect, and
//! fixes for what it keeps getting wrong.
//!
//! - **Words** go into whisper's prompt ([`Vocabulary::prompt`]), which makes
//!   it more likely to hear and spell them that way. Afterwards a word that
//!   came out with another case, or split or joined ("void editor",
//!   "Voideditor"), gets the user's spelling.
//! - **Replacements** ("heard" to "write") are applied to the finished words.
//!
//! Neither moves anything in time: a changed word keeps the span of the words
//! it was heard as, so the captions' word highlight stays in step.

use crate::clean::key;
use crate::layout::Word;

/// Longest prompt, characters. whisper reads at most about 220 tokens of it
/// and keeps the end, so what doesn't fit is left out here, from the end of
/// the list.
const MAX_PROMPT_CHARS: usize = 600;
/// Joined or split spellings only count for words this long, letters: "a way"
/// and "away" are different words.
const MIN_JOINED_CHARS: usize = 6;

/// See the module notes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vocabulary {
    words: Vec<String>,
    rules: Vec<Rule>,
}

#[derive(Clone, Debug, PartialEq)]
struct Rule {
    /// The [`key`]s of the words to find.
    find: Vec<String>,
    write: Vec<String>,
    /// Also find it written as one word or split differently.
    joined: bool,
}

fn keys(text: &str) -> Vec<String> {
    text.split_whitespace().map(key).filter(|k| !k.is_empty()).collect()
}

impl Vocabulary {
    /// From the user's lists. Blank and unfinished entries are ignored.
    pub fn new(words: &[String], replacements: &[[String; 2]]) -> Self {
        let clean = |s: &str| {
            let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
            s.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let words: Vec<String> = words.iter().map(|w| clean(w)).filter(|w| !keys(w).is_empty()).collect();
        let rule = |find: &str, write: &str, joined| {
            let (find, write) = (keys(find), clean(write));
            (!find.is_empty() && !write.is_empty()).then(|| Rule {
                find,
                write: write.split(' ').map(str::to_string).collect(),
                joined,
            })
        };
        // Replacements first: they are the more exact wish.
        let mut rules: Vec<Rule> = replacements.iter().filter_map(|[a, b]| rule(a, b, false)).collect();
        // "New York" before "New", whatever their order in the list.
        rules.sort_by_key(|r| std::cmp::Reverse(r.find.len()));
        let mut own: Vec<Rule> = words.iter().filter_map(|w| rule(w, w, true)).collect();
        own.sort_by_key(|r| std::cmp::Reverse(r.find.len()));
        rules.extend(own);
        Self { words, rules }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// What to tell whisper to expect (`None`: nothing).
    pub fn prompt(&self) -> Option<String> {
        let mut text = String::new();
        for w in &self.words {
            if text.chars().count() + w.chars().count() > MAX_PROMPT_CHARS {
                break;
            }
            text += if text.is_empty() { "Glossary: " } else { ", " };
            text += w;
        }
        (!text.is_empty()).then(|| text + ".")
    }

    /// Correct `words` in place; returns how many places changed.
    pub fn apply(&self, words: &mut Vec<Word>) -> usize {
        if self.is_empty() {
            return 0;
        }
        let mut out = Vec::with_capacity(words.len());
        let (mut i, mut changed) = (0, 0);
        while i < words.len() {
            let hit = self.rules.iter().find_map(|r| r.matches(&words[i..]).map(|(n, own)| (r, n, own)));
            match hit {
                Some((r, n, own)) => {
                    let new = r.rewrite(&words[i..i + n], own);
                    changed += usize::from(new != words[i..i + n]);
                    out.extend(new);
                    i += n;
                }
                None => {
                    out.push(words[i].clone());
                    i += 1;
                }
            }
        }
        *words = out;
        changed
    }
}

impl Rule {
    /// How many words at the start of `words` this rule matches, and whether
    /// the last one carries a possessive `'s` to keep.
    fn matches(&self, words: &[Word]) -> Option<(usize, bool)> {
        let same = |heard: &str, want: &str| match heard.strip_prefix(want) {
            Some("") => Some(false),
            Some("'s") => Some(true),
            _ => None,
        };
        let n = self.find.len();
        if words.len() >= n && self.find[..n - 1].iter().zip(words).all(|(f, w)| *f == key(&w.text)) {
            let own = same(&key(&words[n - 1].text), &self.find[n - 1]);
            if let Some(own) = own {
                return Some((n, own));
            }
        }
        let want = self.find.concat();
        if !self.joined || want.chars().count() < MIN_JOINED_CHARS {
            return None;
        }
        let mut heard = String::new();
        for (i, w) in words.iter().enumerate() {
            let k = key(&w.text);
            if k.is_empty() {
                return None;
            }
            heard += &k;
            if let Some(own) = same(&heard, &want) {
                return Some((i + 1, own));
            }
            if !want.starts_with(&heard) {
                return None;
            }
        }
        None
    }

    /// The new words over the time of `old`, with its punctuation.
    fn rewrite(&self, old: &[Word], own: bool) -> Vec<Word> {
        let (first, last) = (&old[0], &old[old.len() - 1]);
        let before: String = first.text.chars().take_while(|c| !c.is_alphanumeric()).collect();
        let after: String = {
            let tail: Vec<char> = last.text.chars().rev().take_while(|c| !c.is_alphanumeric()).collect();
            tail.into_iter().rev().collect()
        };
        let mut text = self.write.clone();
        let end = text.len() - 1;
        if own {
            text[end] += "'s";
        }
        // "Mr." heard at the end of a sentence stays "Mr.", not "Mr..".
        if !text[end].ends_with(|c: char| c.is_ascii_punctuation()) || own {
            text[end] += &after;
        }
        if !text[0].starts_with(|c: char| c.is_ascii_punctuation()) {
            text[0] = before + &text[0];
        }
        if text.len() == old.len() {
            return text.into_iter().zip(old).map(|(text, w)| Word { text, ..w.clone() }).collect();
        }
        // Shared out by length, as for a segment of several words.
        let joined = text.join(" ");
        let mut new = crate::transcribe::split_segment(&joined, first.start, last.end, first.at);
        if let Some(w) = new.last_mut() {
            w.end = last.end; // exactly, not within a rounding error
        }
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(text: &str) -> Vec<Word> {
        text.split(' ').enumerate().map(|(i, t)| Word::heard(t, i as f64, i as f64 + 0.8, i as f64 + 0.1)).collect()
    }

    fn said(words: &[Word]) -> String {
        words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    }

    fn vocabulary(words: &[&str], pairs: &[[&str; 2]]) -> Vocabulary {
        let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        let pairs: Vec<[String; 2]> = pairs.iter().map(|p| p.map(str::to_string)).collect();
        Vocabulary::new(&words, &pairs)
    }

    fn fixed(v: &Vocabulary, text: &str) -> String {
        let mut w = heard(text);
        v.apply(&mut w);
        said(&w)
    }

    #[test]
    fn words_get_their_spelling() {
        let v = vocabulary(&["Herobrine", "Void Editor", "OBS", "Al"], &[]);
        assert_eq!(fixed(&v, "so herobrine, uses void editor's obs."), "so Herobrine, uses Void Editor's OBS.");
        assert_eq!(fixed(&v, "Hero brine opened Voideditor!"), "Herobrine opened Void Editor!");
        assert_eq!(
            fixed(&v, "a l obstacle hero"),
            "a l obstacle hero",
            "short words are never joined, parts never match"
        );
    }

    #[test]
    fn replacements_keep_time_and_punctuation() {
        let v = vocabulary(&["Mara"], &[["mirror", "Mara"], ["night city", "Nite-City"], ["gg", "good game"]]);
        let mut w = heard("(Mirror, in Night City. GG");
        assert_eq!(v.apply(&mut w), 3);
        assert_eq!(said(&w), "(Mara, in Nite-City. good game");
        // The same count: every word as it was. Fewer: the whole span. More: shared.
        assert_eq!((w[0].start, w[0].end, w[0].at), (0.0, 0.8, Some(0.1)));
        assert_eq!((w[2].start, w[2].end, w[2].at), (2.0, 3.8, Some(2.1)));
        assert_eq!((w[3].start, w[4].end), (4.0, 4.8));
        assert!(w[3].end == w[4].start && w[3].end > 4.0 && w[4].at.is_none());
        assert!(w.windows(2).all(|p| p[0].end <= p[1].start));
    }

    #[test]
    fn longer_phrases_win_and_output_is_not_changed_again() {
        let v = vocabulary(&[], &[["new", "old"], ["new york", "NYC"], ["old", "new"]]);
        assert_eq!(fixed(&v, "new york new old"), "NYC old new");
    }

    #[test]
    fn unfinished_and_odd_entries_do_nothing() {
        let v = vocabulary(&["", "  ", "...", "\0"], &[["", "x"], ["y", ""], ["!", "z"]]);
        assert!(v.is_empty() && v.prompt().is_none());
        assert_eq!(fixed(&v, "x y z ..."), "x y z ...");
        assert_eq!(vocabulary(&["a\0b\n c"], &[]).prompt().unwrap(), "Glossary: a b c.");
        let v = vocabulary(&["x"], &[]);
        assert_eq!(v.apply(&mut vec![]), 0);
    }

    #[test]
    fn the_prompt_is_bounded() {
        assert_eq!(vocabulary(&["Mara", "Void Editor"], &[]).prompt().unwrap(), "Glossary: Mara, Void Editor.");
        let many: Vec<String> = (0..500).map(|i| format!("Name{i}")).collect();
        let p = Vocabulary::new(&many, &[]).prompt().unwrap();
        assert!(p.len() < 640 && p.starts_with("Glossary: Name0, "), "{}", p.len());
    }
}

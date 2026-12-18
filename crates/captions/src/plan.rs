//! What to transcribe, and how words map back onto the timeline.
//!
//! Everything here is pure (no audio, no model), so it is unit-tested with
//! invented words. The pieces:
//!
//! 1. [`pieces`]: the audio clips of one track that the request covers, each
//!    as the stretch of its **source file** it plays (trim, split position,
//!    the in/out range and reverse are all in that range).
//! 2. [`spans`]: pieces from the same file and stream, close together in the
//!    source (a jump-cut recording), merged into runs that are transcribed in
//!    one go, so a word cut in two by a split isn't lost and whisper keeps its
//!    context across cuts.
//! 3. [`captions_for_piece`]: the words of a run that fall inside a piece,
//!    grouped into phrases ([`crate::layout`]) *in source order*, then mapped
//!    to the timeline through the clip: speed, position, and mirrored for a
//!    reversed clip (its speech plays backwards, so each phrase's caption is
//!    on screen over the stretch where that phrase is heard).

use crate::layout::{Layout, Phrase, Word, phrases};
use std::collections::BTreeSet;
use std::path::PathBuf;
use void_core::{
    CaptionItem, CaptionWord, Clip, ClipId, Project, Rational, SourceId, StreamRef, Time, TrackId, TrackKind,
};

/// Runs whose source gap is at most this are transcribed together, seconds.
pub const MERGE_GAP: f64 = 8.0;

/// Which audio to transcribe: one track, optionally only some of its clips,
/// optionally only inside a timeline range.
#[derive(Clone, Debug, PartialEq)]
pub struct Scope {
    pub track: TrackId,
    /// Only these clips of the track (`None` = every clip).
    pub clips: Option<BTreeSet<ClipId>>,
    /// Only this timeline range (`None` = whole clips).
    pub range: Option<(Time, Time)>,
}

/// Why there is nothing to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanError {
    NoTrack,
    NoClips,
    /// A clip's source file is missing from the project.
    NoSource(ClipId),
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlanError::NoTrack => write!(f, "That audio track no longer exists"),
            PlanError::NoClips => write!(f, "No audio to transcribe there (check the clips or the in/out range)"),
            PlanError::NoSource(id) => write!(f, "Clip {id} has no source file"),
        }
    }
}

impl std::error::Error for PlanError {}

/// One audio clip's contribution: the stretch of its source it plays.
#[derive(Clone, Debug)]
pub struct Piece {
    /// The clip (its speed, position and direction map words to the timeline).
    pub clip: Clip,
    pub source: SourceId,
    pub path: PathBuf,
    /// The ffmpeg stream index inside the file.
    pub stream: usize,
    /// The part of the clip's timeline span that is covered.
    pub timeline: (Time, Time),
    /// The source range played over `timeline`, seconds (`lo < hi`).
    pub source_range: (f64, f64),
}

/// The pieces a request covers, in timeline order.
pub fn pieces(project: &Project, scope: &Scope) -> Result<Vec<Piece>, PlanError> {
    let track = project.track(scope.track).filter(|t| t.kind == TrackKind::Audio).ok_or(PlanError::NoTrack)?;
    let mut out = vec![];
    for clip in &track.clips {
        let StreamRef::Audio(stream) = clip.stream else { continue };
        if scope.clips.as_ref().is_some_and(|set| !set.contains(&clip.id)) {
            continue;
        }
        let (a, b) = match scope.range {
            Some((lo, hi)) => (clip.start.max(lo), clip.end().min(hi)),
            None => (clip.start, clip.end()),
        };
        if b <= a {
            continue;
        }
        let source = project.source(clip.source).ok_or(PlanError::NoSource(clip.id))?;
        let (sa, sb) = (clip.source_time(a).as_seconds(), clip.source_time(b).as_seconds());
        let (lo, hi) = if sa <= sb { (sa, sb) } else { (sb, sa) };
        out.push(Piece {
            clip: clip.clone(),
            source: clip.source,
            path: source.path.clone(),
            stream,
            timeline: (a, b),
            source_range: (lo.max(0.0), hi.max(lo.max(0.0) + 1e-3)),
        });
    }
    if out.is_empty() { Err(PlanError::NoClips) } else { Ok(out) }
}

/// A run of one file's audio to transcribe in one go.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub path: PathBuf,
    pub stream: usize,
    pub source: SourceId,
    /// Source seconds.
    pub lo: f64,
    pub hi: f64,
    /// Indices into the piece list.
    pub pieces: Vec<usize>,
}

/// Merge pieces of the same file and stream whose source ranges are within
/// [`MERGE_GAP`] of each other into runs.
pub fn spans(pieces: &[Piece]) -> Vec<Span> {
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    order.sort_by(|&a, &b| {
        let (pa, pb) = (&pieces[a], &pieces[b]);
        (pa.source, pa.stream).cmp(&(pb.source, pb.stream)).then(pa.source_range.0.total_cmp(&pb.source_range.0))
    });
    let mut out: Vec<Span> = vec![];
    for i in order {
        let p = &pieces[i];
        match out.last_mut() {
            Some(s) if s.source == p.source && s.stream == p.stream && p.source_range.0 - s.hi <= MERGE_GAP => {
                s.hi = s.hi.max(p.source_range.1);
                s.pieces.push(i);
            }
            _ => out.push(Span {
                path: p.path.clone(),
                stream: p.stream,
                source: p.source,
                lo: p.source_range.0,
                hi: p.source_range.1,
                pieces: vec![i],
            }),
        }
    }
    out
}

/// `piece` for a stream whose audio ends at `audio_end` source seconds,
/// before the clip does (its video runs on): the captions it can get end where
/// the audio does. Its timeline stretch is cut to where its source plays up to
/// `audio_end` (the start of a reversed clip's stretch); its source range is
/// kept, so a word that ends right at `audio_end` still belongs to it. `None`
/// when the piece lies wholly past the end of the audio. A piece whose source
/// ends by `audio_end` is returned as it is.
pub fn clamp_to_audio(piece: &Piece, audio_end: f64) -> Option<Piece> {
    let (lo, hi) = piece.source_range;
    if hi <= audio_end {
        return Some(piece.clone());
    }
    if lo >= audio_end {
        return None;
    }
    let a = piece.clip.timeline_time(Time::from_seconds(lo));
    let b = piece.clip.timeline_time(Time::from_seconds(audio_end));
    let (a, b) = if a <= b { (a, b) } else { (b, a) };
    let (t0, t1) = piece.timeline;
    let timeline = (a.max(t0), b.min(t1));
    (timeline.1 > timeline.0).then(|| Piece { timeline, ..piece.clone() })
}

/// The words (source seconds) whose middle falls inside the piece's range.
pub fn words_in<'a>(piece: &Piece, words: &'a [Word]) -> Vec<&'a Word> {
    words.iter().filter(|w| w.mid() >= piece.source_range.0 && w.mid() < piece.source_range.1).collect()
}

/// Snap a timeline interval to whole frames (start down, end up), at least
/// one frame long.
fn snap(start: Time, end: Time, fps: Rational) -> (Time, Time) {
    let s = start.to_frame(fps);
    let mut e = end.to_frame(fps);
    if Time::from_frame(e, fps) < end {
        e += 1;
    }
    (Time::from_frame(s, fps), Time::from_frame(e.max(s + 1), fps))
}

/// The words of a phrase placed in time relative to the caption's start
/// (`start..end` on the timeline): mapped through the clip like the phrase
/// itself, clamped to the caption, never going back in time.
fn word_times(piece: &Piece, ph: &Phrase, start: Time, end: Time) -> Vec<CaptionWord> {
    let rel = |s: f64| piece.clip.timeline_time(Time::from_seconds(s)).clamp(start, end) - start;
    let mut last = Time::ZERO;
    ph.words
        .iter()
        .map(|w| {
            let a = rel(w.start).max(last);
            let b = rel(w.end).max(a);
            last = a;
            CaptionWord { from: w.from as u32, to: w.to as u32, start: a, end: b }
        })
        .collect()
}

/// The captions for one piece. `words` are the span's words in source
/// seconds. Phrases are laid out in source order (so a reversed clip's
/// sentences stay whole), then each is placed over the timeline stretch where
/// its words are heard, clamped to the piece and snapped to frames. The result
/// is in timeline order and never overlaps itself.
pub fn captions_for_piece(piece: &Piece, words: &[Word], layout: &Layout, fps: Rational) -> Vec<CaptionItem> {
    let own: Vec<Word> = words_in(piece, words).into_iter().cloned().collect();
    let (t0, t1) = piece.timeline;
    let mut items: Vec<CaptionItem> = phrases(&own, layout)
        .into_iter()
        .filter_map(|ph| {
            let a = piece.clip.timeline_time(Time::from_seconds(ph.start));
            let b = piece.clip.timeline_time(Time::from_seconds(ph.end));
            let (start, end) = if a <= b { (a, b) } else { (b, a) };
            let (start, end) = (start.max(t0), end.min(t1));
            (end > start).then(|| {
                let (start, end) = snap(start, end, fps);
                // A reversed clip plays its speech backwards: the words would
                // light up in the wrong order, so it keeps phrase-level timing.
                let words = if piece.clip.reverse { vec![] } else { word_times(piece, &ph, start, end) };
                CaptionItem { start, duration: end - start, text: ph.text, words }
            })
        })
        .collect();
    tidy(&mut items);
    items
}

/// Put one track's captions in order and make sure none overlaps the next:
/// each end is clamped to the next start (word times with it). A caption
/// left with no time (two that start on the same frame) is not dropped but
/// joins the next one, so none of its words is lost. The job runs this over
/// all pieces together, since two pieces' captions, each snapped to whole
/// frames, can overlap by a frame where the clips meet off a frame boundary.
pub fn tidy(items: &mut Vec<CaptionItem>) {
    items.sort_by_key(|i| i.start);
    let mut out: Vec<CaptionItem> = Vec::with_capacity(items.len());
    for item in std::mem::take(items) {
        match out.last_mut() {
            // Same start: the one before would have no time left.
            Some(prev) if item.start <= prev.start => {
                let prev = out.pop().expect("checked");
                out.push(join(prev, item));
            }
            Some(prev) => {
                if prev.start + prev.duration > item.start {
                    clamp_end(prev, item.start);
                }
                out.push(item);
            }
            None => out.push(item),
        }
    }
    *items = out;
}

/// End `c` at `end` (not before its start), its words with it.
fn clamp_end(c: &mut CaptionItem, end: Time) {
    c.duration = end.max(c.start) - c.start;
    let d = c.duration;
    for w in &mut c.words {
        w.start = w.start.min(d);
        w.end = w.end.clamp(w.start, d);
    }
}

/// `a`'s words followed by `b`'s, shown from `a`'s start to `b`'s end.
fn join(a: CaptionItem, b: CaptionItem) -> CaptionItem {
    let start = a.start.min(b.start);
    let end = (b.start + b.duration).max(a.start + a.duration);
    let shift = |t: Time, from: Time| from + t - start;
    let offset = (a.text.len() + 1) as u32;
    let timed = !a.words.is_empty() && !b.words.is_empty();
    let mut words: Vec<CaptionWord> = vec![];
    if timed {
        words.extend(a.words.iter().map(|w| CaptionWord {
            start: shift(w.start, a.start),
            end: shift(w.end, a.start),
            ..*w
        }));
        let last = words.last().map_or(Time::ZERO, |w| w.start);
        words.extend(b.words.iter().map(|w| {
            let s = shift(w.start, b.start).max(last);
            CaptionWord { from: w.from + offset, to: w.to + offset, start: s, end: shift(w.end, b.start).max(s) }
        }));
    }
    CaptionItem { start, duration: end - start, text: format!("{} {}", a.text, b.text), words }
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{Edge, Source, SourceAudio, SourceVideo, Speed};

    const FPS: Rational = Rational::new(60, 1);

    fn t(s: f64) -> Time {
        Time::from_seconds(s)
    }

    /// A 60 s recording with two audio streams (game on 1, mic on 2), a
    /// video and an unrelated music file; returns the project and the ids.
    fn project() -> (Project, TrackIds) {
        let mut p = Project::new(FPS, 1920, 1080);
        let rec = p.add_source(Source {
            id: 0,
            path: "/rec.mkv".into(),
            name: "rec.mkv".into(),
            duration: t(60.0),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: FPS,
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: vec![
                SourceAudio { stream: 1, channels: 2, sample_rate: 48_000, title: Some("Game".into()) },
                SourceAudio { stream: 2, channels: 1, sample_rate: 48_000, title: Some("Mic".into()) },
            ],
            fingerprint: None,
        });
        let music = p.add_source(Source {
            id: 0,
            path: "/music.mp3".into(),
            name: "music.mp3".into(),
            duration: t(30.0),
            video: None,
            audio: vec![SourceAudio { stream: 0, channels: 2, sample_rate: 44_100, title: None }],
            fingerprint: None,
        });
        let ids = p.place_source_at(rec, Time::ZERO, 0); // V1, A1 (game), A2 (mic)
        let m = p.place_source_at(music, Time::ZERO, 0);
        let track = |p: &Project, id| p.clip(id).unwrap().0.id;
        let ids =
            TrackIds { game: track(&p, ids[1]), mic: track(&p, ids[2]), music: track(&p, m[0]), mic_clip: ids[2] };
        (p, ids)
    }

    struct TrackIds {
        game: TrackId,
        mic: TrackId,
        music: TrackId,
        mic_clip: ClipId,
    }

    fn scope(track: TrackId) -> Scope {
        Scope { track, clips: None, range: None }
    }

    #[test]
    fn only_the_chosen_track_is_ever_used() {
        let (p, ids) = project();
        let mic = pieces(&p, &scope(ids.mic)).unwrap();
        assert_eq!(mic.len(), 1);
        assert_eq!((mic[0].stream, mic[0].path.to_str()), (2, Some("/rec.mkv")));
        assert_eq!(mic[0].source_range, (0.0, 60.0));
        // Neither the game stream of the same file nor the music appear.
        let game = pieces(&p, &scope(ids.game)).unwrap();
        assert_eq!(game[0].stream, 1);
        let music = pieces(&p, &scope(ids.music)).unwrap();
        assert_eq!(music[0].path.to_str(), Some("/music.mp3"));
        // A video track is no audio track.
        let video = p.tracks_of(TrackKind::Video).next().unwrap().id;
        assert_eq!(pieces(&p, &scope(video)).unwrap_err(), PlanError::NoTrack);
        assert_eq!(pieces(&p, &scope(9999)).unwrap_err(), PlanError::NoTrack);
    }

    #[test]
    fn gain_mute_fades_and_track_volume_do_not_change_the_plan() {
        let (mut p, ids) = project();
        let before = pieces(&p, &scope(ids.mic)).unwrap();
        p.set_clip_gain(&[ids.mic_clip], void_core::edit::MIN_GAIN_DB);
        p.set_track_mute(ids.mic, true);
        p.set_track_volume(ids.mic, -60.0);
        p.set_fade(ids.mic_clip, Edge::Start, t(2.0));
        let after = pieces(&p, &scope(ids.mic)).unwrap();
        assert_eq!(before.len(), after.len());
        assert_eq!((before[0].source_range, before[0].stream), (after[0].source_range, after[0].stream));
    }

    #[test]
    fn selection_and_range_narrow_the_pieces() {
        let (mut p, ids) = project();
        let right = p.split(&[ids.mic_clip], t(20.0)); // linked: video + 2 audio halves
        let mic_right = right.iter().copied().find(|id| p.clip(*id).unwrap().0.id == ids.mic).unwrap();
        let all = pieces(&p, &scope(ids.mic)).unwrap();
        assert_eq!(all.len(), 2);
        let sel = Scope { clips: Some([mic_right].into()), ..scope(ids.mic) };
        let one = pieces(&p, &sel).unwrap();
        assert_eq!((one.len(), one[0].source_range), (1, (20.0, 60.0)));
        let ranged = Scope { range: Some((t(15.0), t(25.0))), ..scope(ids.mic) };
        let r = pieces(&p, &ranged).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].source_range, r[1].source_range), ((15.0, 20.0), (20.0, 25.0)));
        assert_eq!(r[0].timeline, (t(15.0), t(20.0)));
        let outside = Scope { range: Some((t(70.0), t(80.0))), ..scope(ids.mic) };
        assert_eq!(pieces(&p, &outside).unwrap_err(), PlanError::NoClips);
    }

    #[test]
    fn trims_and_speed_choose_the_source_range() {
        let (mut p, ids) = project();
        // Trim 10 s off the head, then play at 2×: 50 s of source in 25 s.
        p.trim(ids.mic_clip, Edge::Start, t(10.0), false);
        let sp = Speed::from_f64(2.0);
        p.set_speed(&[ids.mic_clip], sp);
        let pc = pieces(&p, &scope(ids.mic)).unwrap();
        assert_eq!(pc[0].source_range, (10.0, 60.0));
        assert_eq!((pc[0].timeline.0, pc[0].timeline.1), (t(10.0), t(35.0)));
    }

    #[test]
    fn close_runs_merge_and_distant_ones_do_not() {
        let (mut p, ids) = project();
        // Cut the middle out: 0-10 | 14-60 (4 s of source gap) and 0-10 | 30-60 after a longer cut.
        let right = p.split(&[ids.mic_clip], t(10.0));
        let r_mic = right.iter().copied().find(|id| p.clip(*id).unwrap().0.id == ids.mic).unwrap();
        p.trim(r_mic, Edge::Start, t(14.0), false);
        let sp = spans(&pieces(&p, &scope(ids.mic)).unwrap());
        assert_eq!(sp.len(), 1, "a 4 s gap keeps the context");
        assert_eq!((sp[0].lo, sp[0].hi, sp[0].pieces.len()), (0.0, 60.0, 2));
        p.trim(r_mic, Edge::Start, t(30.0), false);
        let sp = spans(&pieces(&p, &scope(ids.mic)).unwrap());
        assert_eq!(sp.len(), 2, "a 20 s gap is not transcribed");
        assert_eq!((sp[0].hi, sp[1].lo), (10.0, 30.0));
        // Another stream of the same file is never merged in.
        let both: Vec<Piece> = [ids.mic, ids.game].iter().flat_map(|t| pieces(&p, &scope(*t)).unwrap()).collect();
        assert!(spans(&both).iter().all(|s| s.pieces.iter().all(|&i| both[i].stream == s.stream)));
    }

    fn speech(from: f64, n: usize) -> Vec<Word> {
        (0..n).map(|i| Word::new(&format!("w{}", from as usize + i), from + i as f64, from + i as f64 + 0.8)).collect()
    }

    #[test]
    fn captions_land_where_the_words_are_heard() {
        let (mut p, ids) = project();
        // The clip starts 5 s into the timeline after a trim of its head.
        p.trim(ids.mic_clip, Edge::Start, t(10.0), false); // source 10.. at timeline 10
        let piece = pieces(&p, &scope(ids.mic)).unwrap().remove(0);
        let words = speech(8.0, 12); // 8 .. 19.8: the first two are before the clip's range
        let layout =
            Layout { max_line_chars: 100, max_lines: 1, max_seconds: 100.0, gap_break: 5.0, ..Layout::landscape() };
        let caps = captions_for_piece(&piece, &words, &layout, FPS);
        assert_eq!(caps.len(), 1);
        let text = &caps[0].text;
        assert!(!text.contains("w8") && text.starts_with("w10") && text.ends_with("w19"), "{text}");
        // First kept word w10 starts at source 10 s = timeline 10 s (an 8 s pause is cut by the break too).
        assert_eq!(caps[0].start, t(10.0));
    }

    #[test]
    fn speed_scales_caption_times_and_a_moved_clip_shifts_them() {
        let (mut p, ids) = project();
        let sp = Speed::from_f64(2.0);
        p.set_speed(&[ids.mic_clip], sp); // 60 s of source in 30 s
        let piece = pieces(&p, &scope(ids.mic)).unwrap().remove(0);
        let words = vec![Word::new("hello", 10.0, 10.8), Word::new("world", 11.0, 11.8)];
        let layout = Layout { hold: 0.0, min_seconds: 0.0, ..Layout::landscape() };
        let caps = captions_for_piece(&piece, &words, &layout, FPS);
        assert_eq!(caps.len(), 1);
        // Source 10 s -> timeline 5 s; 11.8 s -> 5.9 s.
        assert_eq!(caps[0].start, t(5.0));
        let end = (caps[0].start + caps[0].duration).as_seconds();
        // "world" ends at 11.6 s after the word-length cap: 5.8 s on the timeline.
        assert!((5.75..6.0).contains(&end), "{end}");
        // Moving the clip later moves the caption with it.
        let mut moved = piece.clone();
        moved.clip.start = t(100.0);
        moved.timeline = (t(100.0), t(130.0));
        let caps = captions_for_piece(&moved, &words, &layout, FPS);
        assert_eq!(caps[0].start, t(105.0));
    }

    #[test]
    fn words_are_timed_inside_their_caption_and_follow_speed() {
        let (mut p, ids) = project();
        p.set_speed(&[ids.mic_clip], Speed::from_f64(2.0));
        let piece = pieces(&p, &scope(ids.mic)).unwrap().remove(0);
        // Continuous speech (gaps under a pause), so one caption.
        let words = vec![Word::new("alpha", 10.0, 10.8), Word::new("beta", 11.0, 11.8), Word::new("gamma", 12.0, 12.8)];
        let layout = Layout { hold: 0.0, min_seconds: 0.0, ..Layout::landscape() };
        let caps = captions_for_piece(&piece, &words, &layout, FPS);
        assert_eq!(caps.len(), 1);
        let c = &caps[0];
        assert_eq!(c.text, "alpha beta gamma");
        assert_eq!(c.words.len(), 3);
        // Each range holds its word; times are relative to the caption and run at 2×.
        let said: Vec<_> = c.words.iter().map(|w| &c.text[w.from as usize..w.to as usize]).collect();
        assert_eq!(said, ["alpha", "beta", "gamma"]);
        let rel: Vec<f64> = c.words.iter().map(|w| w.start.as_seconds()).collect();
        assert!(rel[0] < 0.05, "{rel:?}");
        assert!((rel[1] - 0.5).abs() < 0.05 && (rel[2] - 1.0).abs() < 0.05, "{rel:?}");
        assert!(c.words.iter().all(|w| w.end >= w.start && w.end <= c.duration));
        // They survive going into the project, where the highlight finds them.
        let mut proj = Project::new(FPS, 1920, 1080);
        let style = void_core::TextStyle { highlight: void_core::Highlight::Word, ..Default::default() };
        let (_, clips) = proj.add_caption_set(&caps, &style, void_core::Transform::IDENTITY).unwrap();
        let clip = proj.clip(clips[0]).unwrap().1;
        assert!(clip.text.as_ref().unwrap().has_word_timing());
        let lit = clip.text_at(clip.start + t(0.55)).unwrap().0.fx.highlight;
        assert_eq!(lit, Some((c.words[1].from, c.words[1].to)));
    }

    #[test]
    fn a_reversed_clip_has_no_word_timing_but_keeps_phrases_whole() {
        let (mut p, ids) = project();
        p.trim(ids.mic_clip, Edge::End, t(30.0), false);
        p.set_reverse(&[ids.mic_clip], true);
        let piece = pieces(&p, &scope(ids.mic)).unwrap().remove(0);
        let words = vec![Word::new("First", 2.0, 2.4), Word::new("one.", 2.5, 3.0)];
        let caps = captions_for_piece(&piece, &words, &Layout::landscape(), FPS);
        assert_eq!(caps.len(), 1);
        assert!(caps[0].words.is_empty(), "heard backwards: phrase level only");
    }

    #[test]
    fn a_reversed_clip_keeps_phrases_whole_and_mirrors_their_time() {
        let (mut p, ids) = project();
        p.trim(ids.mic_clip, Edge::End, t(30.0), false); // source 0..30
        p.set_reverse(&[ids.mic_clip], true);
        let piece = pieces(&p, &scope(ids.mic)).unwrap().remove(0);
        // Two sentences: heard in reverse order, each as a whole.
        let words = vec![
            Word::new("First", 2.0, 2.4),
            Word::new("sentence.", 2.5, 3.0),
            Word::new("Second", 20.0, 20.4),
            Word::new("one.", 20.5, 21.0),
        ];
        let layout = Layout { hold: 0.0, min_seconds: 0.0, ..Layout::landscape() };
        let caps = captions_for_piece(&piece, &words, &layout, FPS);
        assert_eq!(caps.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["Second one.", "First sentence."]);
        // The later source sentence plays first: timeline = 30 - source.
        let (a, b) = (&caps[0], &caps[1]);
        assert!((a.start.as_seconds() - 9.0).abs() < 0.05, "{:?}", a.start);
        assert!((b.start.as_seconds() - 27.0).abs() < 0.05, "{:?}", b.start);
        assert!(a.start + a.duration <= b.start);
    }

    #[test]
    fn captions_stay_inside_a_ranged_piece_and_on_whole_frames() {
        let (p, ids) = project();
        let ranged = Scope { range: Some((t(10.0), t(12.0))), ..scope(ids.mic) };
        let piece = pieces(&p, &ranged).unwrap().remove(0);
        // One sentence running 11 s..15 s: it is cut at the range end.
        let words = vec![Word::new("long", 11.0, 12.0), Word::new("sentence", 12.1, 15.0)];
        let layout = Layout { hold: 0.0, min_seconds: 0.0, ..Layout::landscape() };
        let caps = captions_for_piece(&piece, &words, &layout, FPS);
        // Only "long" has its middle inside 10..12.
        assert_eq!(caps.len(), 1);
        assert_eq!(caps[0].text, "long");
        assert!(caps[0].start + caps[0].duration <= t(12.0));
        for c in &caps {
            assert_eq!(c.start.to_frame(FPS) as f64, (c.start.as_seconds() * 60.0).round());
        }
    }

    #[test]
    fn pieces_meeting_off_a_frame_boundary_never_overlap() {
        let (mut p, ids) = project();
        // Split a third of a frame past 10 s: both halves' captions snap
        // outward to whole frames and would share a frame.
        let cut = t(10.0) + Time(Time::from_frame(1, FPS).0 / 3);
        p.split(&[ids.mic_clip], cut);
        let pc = pieces(&p, &scope(ids.mic)).unwrap();
        assert_eq!(pc.len(), 2);
        let words = vec![
            Word::new("left", 9.0, 9.4),
            Word::new("side.", 9.5, 10.0),
            Word::new("right", 10.006, 10.5),
            Word::new("side", 10.5, 11.0),
        ];
        let mut all: Vec<_> =
            pc.iter().flat_map(|piece| captions_for_piece(piece, &words, &Layout::landscape(), FPS)).collect();
        all.sort_by_key(|c| c.start);
        assert_eq!(all.len(), 2, "{all:?}");
        assert!(all[0].start + all[0].duration > all[1].start, "the bug: one frame shared");
        tidy(&mut all);
        assert!(all.windows(2).all(|x| x[0].start + x[0].duration <= x[1].start), "{all:?}");
        assert!(all.iter().all(|c| c.words.iter().all(|w| w.start <= w.end && w.end <= c.duration)));
    }

    #[test]
    fn split_pieces_share_a_span_so_a_word_on_the_cut_is_heard_once() {
        let (mut p, ids) = project();
        p.split(&[ids.mic_clip], t(10.0));
        let pc = pieces(&p, &scope(ids.mic)).unwrap();
        assert_eq!(pc.len(), 2);
        let sp = spans(&pc);
        assert_eq!(sp.len(), 1);
        let words = vec![Word::new("straddling", 9.7, 10.4), Word::new("next", 12.0, 12.4)];
        let layout = Layout::landscape();
        let all: Vec<_> = pc.iter().flat_map(|piece| captions_for_piece(piece, &words, &layout, FPS)).collect();
        let n = all.iter().filter(|c| c.text.contains("straddling")).count();
        assert_eq!(n, 1, "{all:?}");
    }

    /// Audio that ends 1 s before the 60 s recording's video: the last words
    /// are captioned, and no caption reaches past the end of the audio.
    #[test]
    fn captions_end_with_audio_that_ends_before_the_video() {
        let (p, ids) = project();
        let piece = pieces(&p, &scope(ids.mic)).unwrap().remove(0);
        // Audio covering the clip (or running on past it): the piece as it is.
        for end in [60.0, 60.5, 100.0] {
            let same = clamp_to_audio(&piece, end).unwrap();
            assert_eq!((same.source_range, same.timeline), (piece.source_range, piece.timeline));
        }
        for audio in [59.99, 59.94, 59.0, 50.0] {
            let cut = clamp_to_audio(&piece, audio).unwrap();
            assert_eq!(cut.source_range, piece.source_range, "words at the very end still belong to it");
            assert_eq!(cut.timeline, (t(0.0), t(audio)));
            // The last word ends right at the end of the audio (its hold would run past it).
            let words = vec![Word::new("almost", audio - 1.2, audio - 0.7), Word::new("done.", audio - 0.6, audio)];
            let caps = captions_for_piece(&cut, &words, &Layout::landscape(), FPS);
            assert_eq!(caps.len(), 1, "{audio}");
            assert_eq!(caps[0].text, "almost done.");
            let end = caps[0].start + caps[0].duration;
            // At most up to the frame the audio ends on.
            assert!(end <= t(audio) + Time::from_frame(1, FPS), "{audio}: {end:?}");
            assert!(end <= t(60.0));
            assert!(caps[0].words.iter().all(|w| w.end <= caps[0].duration));
        }
        // Without the clamp the hold runs past the end of the audio (what the fix prevents).
        let words = vec![Word::new("done.", 58.4, 59.0)];
        let caps = captions_for_piece(&piece, &words, &Layout::landscape(), FPS);
        assert!(caps[0].start + caps[0].duration > t(59.0) + Time::from_frame(1, FPS));
    }

    #[test]
    fn audio_end_cuts_trimmed_sped_up_and_reversed_clips_where_their_audio_plays() {
        let (mut p, ids) = project();
        // Head trimmed: source 10..60 at timeline 10..60; audio ends at 30.
        p.trim(ids.mic_clip, Edge::Start, t(10.0), false);
        let piece = pieces(&p, &scope(ids.mic)).unwrap().remove(0);
        assert_eq!(clamp_to_audio(&piece, 30.0).unwrap().timeline, (t(10.0), t(30.0)));
        // Wholly past the end of the audio: nothing to caption.
        assert!(clamp_to_audio(&piece, 10.0).is_none());
        assert!(clamp_to_audio(&piece, 5.0).is_none());
        // 2x: source 10..60 in 25 s at timeline 10; audio to 40 plays until 25.
        p.set_speed(&[ids.mic_clip], Speed::from_f64(2.0));
        let piece = pieces(&p, &scope(ids.mic)).unwrap().remove(0);
        assert_eq!(clamp_to_audio(&piece, 40.0).unwrap().timeline, (t(10.0), t(25.0)));
        // Reversed: source 0..30 plays backwards over timeline 0..30, so the
        // silent source 20..30 is the start of the clip.
        let (mut p, ids) = project();
        p.trim(ids.mic_clip, Edge::End, t(30.0), false);
        p.set_reverse(&[ids.mic_clip], true);
        let piece = pieces(&p, &scope(ids.mic)).unwrap().remove(0);
        let cut = clamp_to_audio(&piece, 20.0).unwrap();
        assert!((cut.timeline.0.as_seconds() - 10.0).abs() < 1e-6 && cut.timeline.1 == t(30.0), "{cut:?}");
        let caps = captions_for_piece(&cut, &[Word::new("late", 19.0, 20.0)], &Layout::landscape(), FPS);
        assert!(caps[0].start >= t(10.0) - Time::from_frame(1, FPS), "{caps:?}");
    }

    /// Audio longer than the video: captions stay inside the clip's visible
    /// range (a clip cut to the picture's 18 s of a recording with 25 s of
    /// sound shows none of the words said after it).
    #[test]
    fn audio_longer_than_the_clip_stays_inside_the_clip() {
        let (mut p, ids) = project();
        p.trim(ids.mic_clip, Edge::End, t(18.0), false);
        let piece = pieces(&p, &scope(ids.mic)).unwrap().remove(0);
        assert_eq!(piece.source_range, (0.0, 18.0));
        let words = vec![Word::new("before", 16.5, 17.2), Word::new("end", 17.4, 17.9), Word::new("after", 19.0, 19.5)];
        let caps = captions_for_piece(&piece, &words, &Layout::landscape(), FPS);
        assert!(caps.iter().all(|c| c.start + c.duration <= t(18.0)), "{caps:?}");
        assert!(caps.iter().all(|c| !c.text.contains("after")));
        // The audio running on past the clip changes nothing.
        let same = clamp_to_audio(&piece, 25.0).unwrap();
        assert_eq!(captions_for_piece(&same, &words, &Layout::landscape(), FPS), caps);
    }

    #[test]
    fn a_caption_left_with_no_time_joins_the_next_one() {
        let w = |from, to, s: f64, e: f64| CaptionWord { from, to, start: t(s), end: t(e) };
        let mut items = vec![
            CaptionItem { start: t(1.0), duration: t(0.5), text: "end.".into(), words: vec![w(0, 4, 0.0, 0.1)] },
            CaptionItem {
                start: t(1.0),
                duration: t(1.0),
                text: "Next one".into(),
                words: vec![w(0, 4, 0.0, 0.3), w(5, 8, 0.4, 0.8)],
            },
            CaptionItem { start: t(3.0), duration: t(1.0), text: "later".into(), words: vec![w(0, 5, 0.0, 0.5)] },
        ];
        tidy(&mut items);
        assert_eq!(items.len(), 2, "{items:?}");
        assert_eq!(items[0].text, "end. Next one");
        assert_eq!((items[0].start, items[0].duration), (t(1.0), t(1.0)));
        let said: Vec<_> = items[0].words.iter().map(|x| &items[0].text[x.from as usize..x.to as usize]).collect();
        assert_eq!(said, ["end.", "Next", "one"]);
        assert!(items[0].words.windows(2).all(|p| p[0].start <= p[1].start));
    }

    /// A small deterministic generator (no dependency for the tests).
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// Whatever whisper and the speech map say, every recognised word ends up
    /// in exactly one caption, in order; no caption holds a word said after a
    /// pause together with the speech before it; captions never overlap.
    #[test]
    fn every_word_lands_in_exactly_one_caption_on_random_input() {
        use crate::speech::{PAUSE_SECONDS, SpeechMap, fit_words};
        let (p, ids) = project();
        let piece = pieces(&p, &scope(ids.mic)).unwrap().remove(0); // source 0..60 s at timeline 0
        let vocab = ["a", "word", "said.", "and", "then,", "something", "longer", "Okay.", "x", "supercalifragilistic"];
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for round in 0..300 {
            // Voiced stretches with gaps of all sizes, inside 0..58 s.
            let mut runs = vec![];
            let mut at = rng.next() * 2.0;
            while at < 56.0 {
                let len = 0.04 + rng.next() * 2.0;
                runs.push((at, (at + len).min(58.0)));
                at += len + [0.02, 0.1, 0.25, 0.31, 0.6, 2.0, 8.0][(rng.next() * 7.0) as usize];
            }
            let map = SpeechMap { runs };
            // whisper-like words: contiguous spans with jumps, sometimes
            // zero-length, alignment times near (or far from) the span.
            let n = 1 + (rng.next() * 80.0) as usize;
            let mut words = vec![];
            let mut t0 = rng.next() * 3.0;
            for _ in 0..n {
                let len = if rng.next() < 0.1 { 0.0 } else { rng.next() * 1.5 };
                let text = vocab[(rng.next() * vocab.len() as f64) as usize];
                let at = match rng.next() {
                    x if x < 0.2 => None,
                    x if x < 0.3 => Some(rng.next() * 58.0),
                    _ => Some(t0 + rng.next() * 2.5),
                };
                words.push(Word { at, ..Word::new(text, t0, (t0 + len).min(58.0)) });
                t0 = (t0 + len + if rng.next() < 0.1 { rng.next() * 4.0 } else { 0.0 }).min(58.0);
            }
            let before: Vec<String> = words.iter().map(|w| w.text.clone()).collect();
            fit_words(&mut words, &map);
            assert_eq!(words.iter().map(|w| w.text.clone()).collect::<Vec<_>>(), before, "round {round}");
            assert!(words.iter().all(|w| w.start <= w.end && w.start.is_finite()), "round {round}: {words:?}");
            assert!(words.windows(2).all(|p| p[0].end <= p[1].start + 1e-9), "round {round}: {words:?}");
            for layout in [Layout::landscape(), Layout::vertical()] {
                let ph = crate::layout::phrases(&words, &layout);
                // Each word once, in order.
                let laid: Vec<&str> = ph.iter().flat_map(|p| p.words.iter().map(|w| &p.text[w.from..w.to])).collect();
                assert_eq!(laid, before, "round {round}");
                // No phrase spans a pause (between the fitted words).
                let mut k = 0;
                for p in &ph {
                    let ws = &words[k..k + p.words.len()];
                    assert!(ws.windows(2).all(|x| x[1].start - x[0].end < PAUSE_SECONDS), "round {round}: {ws:?}");
                    k += p.words.len();
                }
                // On the timeline: every word in one caption, none overlapping.
                let mut caps = captions_for_piece(&piece, &words, &layout, FPS);
                tidy(&mut caps);
                let shown: Vec<&str> = caps.iter().flat_map(|c| c.text.split_whitespace()).collect();
                assert_eq!(shown, before, "round {round}");
                let counted: usize = caps.iter().map(|c| c.words.len()).sum();
                assert_eq!(counted, before.len(), "round {round}");
                assert!(caps.windows(2).all(|x| x[0].start + x[0].duration <= x[1].start), "round {round}");
                assert!(caps.iter().all(|c| c.duration > Time::ZERO));
            }
        }
    }
}

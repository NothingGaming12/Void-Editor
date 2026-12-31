//! Random editing sessions on the model: whatever is done to a project, in
//! whatever order, it stays one the engine can play and a file can hold, and
//! undo brings every earlier state back exactly.
//!
//! The sessions are repeatable: each is a seed. A failure names the seed, the
//! step and the last edits; `VOID_EDIT_SEED=N` replays one session and
//! `VOID_EDIT_SESSIONS=N` runs more of them; `VOID_EDIT_SAVE=DIR` saves each
//! session's last project there.

use std::collections::HashSet;
use void_core::file::{self, ProjectFile};
use void_core::*;

/// A small repeatable generator (SplitMix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<T: Copy>(&mut self, list: &[T]) -> Option<T> {
        (!list.is_empty()).then(|| list[self.below(list.len())])
    }

    /// A time in `[a, b)` seconds; mostly on a frame, as the snapping timeline gives them.
    fn time(&mut self, a: f64, b: f64, fps: Rational) -> Time {
        let s = a + (b - a) * (self.next() % 1_000_000) as f64 / 1e6;
        let t = Time::from_seconds(s);
        if self.chance(75) { Time::from_frame(t.to_frame(fps), fps) } else { t }
    }
}

fn source(name: &str, secs: f64, fps: Rational, audio: usize, kind: VideoKind) -> Source {
    let video = SourceVideo { width: 1920, height: 1080, frame_rate: fps, codec: "h264".into(), bit_rate: 0, kind };
    let track = |i: usize| SourceAudio { stream: i + 1, channels: 2, sample_rate: 48_000, title: None };
    Source {
        id: 0,
        path: format!("/clips/{name}").into(),
        name: name.into(),
        duration: Time::from_seconds(secs),
        video: Some(video),
        audio: (0..audio).map(track).collect(),
        fingerprint: None,
    }
}

fn start(rng: &mut Rng) -> Project {
    let rates = [Rational::new(60, 1), Rational::new(30, 1), Rational::new(30_000, 1001), Rational::new(24_000, 1001)];
    let mut p = Project::new(rng.pick(&rates).unwrap(), 1920, 1080);
    p.add_source(source("game.mp4", 40.0, Rational::new(60, 1), 2, VideoKind::Video));
    p.add_source(source("cam.mp4", 7.3, Rational::new(30_000, 1001), 1, VideoKind::Video));
    p.add_source(source("logo.png", 5.0, Rational::new(60, 1), 0, VideoKind::Still));
    let mut music = source("music.wav", 25.01, Rational::new(60, 1), 1, VideoKind::Video);
    music.video = None;
    p.add_source(music);
    for s in 1..=3 {
        let id = p.sources[s % 3].id;
        p.append_source(id);
    }
    p
}

fn speed(rng: &mut Rng) -> Speed {
    rng.pick(&[(1, 1), (2, 1), (1, 2), (1, 4), (4, 1), (3, 2), (110, 100), (73, 100)])
        .map(|(n, d)| Speed(Rational::new(n, d)))
        .unwrap()
}

/// One random edit; returns what it was.
fn edit(p: &mut Project, rng: &mut Rng) -> String {
    let fps = p.frame_rate;
    let clips: Vec<ClipId> = p.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.id)).collect();
    let end = p.duration().as_seconds().max(1.0);
    let id = rng.pick(&clips).unwrap_or(0);
    let mut some: Vec<ClipId> = (0..1 + rng.below(3)).filter_map(|_| rng.pick(&clips)).collect();
    if rng.chance(70) {
        some = p.with_links(&some);
    }
    let edge = if rng.chance(50) { Edge::Start } else { Edge::End };
    let at = rng.time(0.0, end, fps);
    let (from, to) = p.clip(id).map_or((0.0, 1.0), |(_, c)| (c.start.as_seconds(), c.end().as_seconds()));
    let near = rng.time((from - 2.0).max(0.0), to + 2.0, fps);
    let inside = rng.time(from, to, fps);
    let delta = rng.time(0.0, 6.0, fps) - Time::from_seconds(if rng.chance(50) { 3.0 } else { 0.0 });
    let blocks: Vec<ClipId> = p.block_spans().map(|b| b.id).collect();
    match rng.below(54) {
        0..=2 => format!("split {some:?} at {inside:?}: {:?}", p.split(&some, inside)),
        3 => format!("split all at {at:?}: {:?}", p.split_all_at(at)),
        4 => {
            p.delete(&some);
            format!("delete {some:?}")
        }
        5 | 6 => {
            p.ripple_delete(&some);
            format!("ripple delete {some:?}")
        }
        7 => {
            let b = at + rng.time(0.0, 2.0, fps);
            format!("ripple cut {at:?}..{b:?}: {:?}", p.ripple_cut(&[(at, b), (b, b + Time::from_seconds(0.1))]))
        }
        8..=10 => format!("trim {id} {edge:?} to {near:?}: {:?}", p.trim(id, edge, near, false)),
        11..=13 => format!("ripple trim {id} {edge:?} to {near:?}: {:?}", p.trim(id, edge, near, true)),
        14..=16 => {
            let (v, a) = (rng.below(3) as i32 - 1, rng.below(3) as i32 - 1);
            let d = p.clip_move_clamp(&some, delta, v, a).unwrap_or(delta);
            format!("move {some:?} by {d:?} tracks {v} {a}: {}", p.move_clips(&some, d, v, a))
        }
        17 | 18 => {
            let s = speed(rng);
            format!("speed {some:?} {s:?}: {}", p.set_speed(&some, s))
        }
        19 => {
            let r = rng.chance(60);
            format!("reverse {some:?} {r}: {}", p.set_reverse(&some, r))
        }
        20 => format!("fade {id} {edge:?}: {}", p.set_fade(id, edge, delta)),
        21 => format!("edge fade {id} {edge:?}: {}", p.set_edge_fade(id, edge, delta, true)),
        22 | 23 => {
            let presets = [RampPreset::SlowDip, RampPreset::SpeedUp, RampPreset::EaseIn, RampPreset::EaseOut];
            let mut params = RampParams::preset(rng.pick(&presets).unwrap());
            params.target = speed(rng);
            let Some((_, c)) = p.clip(id) else { return "nothing to ramp".into() };
            let (a, b) = (c.start, c.end());
            format!("ramp {id} at {inside:?}: {:?}", p.add_ramp(id, params, inside, a, b))
        }
        24 => {
            let ramps: Vec<RampId> = p.ramps.iter().map(|r| r.id).collect();
            let Some(r) = rng.pick(&ramps) else { return "no ramp".into() };
            match rng.below(4) {
                0 => format!("remove ramp {r}: {}", p.remove_ramp(r)),
                1 => format!("reverse ramp {r}: {:?}", p.set_ramp_reverse(r, true)),
                2 => {
                    let s = speed(rng);
                    format!("ramp {r} base {s:?}: {:?}", p.set_ramp_base(r, s))
                }
                _ => {
                    let params = RampParams { target: speed(rng), ..RampParams::preset(RampPreset::SpeedUp) };
                    format!("ramp {r} set: {:?}", p.set_ramp(r, params))
                }
            }
        }
        25..=27 => {
            let kind = TransitionKind::ALL[rng.below(TransitionKind::ALL.len())];
            let len = rng.time(0.0, 3.0, fps);
            format!("transition into {id} {kind:?} {len:?}: {:?}", p.add_transition(id, kind, len, rng.chance(70)))
        }
        28 => {
            let ids: Vec<_> = p.transitions().iter().map(|t| t.transition.id).collect();
            let Some(t) = rng.pick(&ids) else { return "no transition".into() };
            if rng.chance(50) {
                let len = rng.time(0.0, 4.0, fps);
                return format!("transition {t} {len:?}: {}", p.set_transition(&[t], TransitionKind::WipeUp, len));
            }
            format!("remove transition {t}: {}", p.remove_transitions(&[t]))
        }
        29 | 30 => {
            let s = p.sources[rng.below(p.sources.len())].id;
            format!("place {s} at {at:?}: {:?}", p.place_source_at(s, at, rng.below(3)))
        }
        31 => {
            let text = TextClip::new("Hello there");
            format!("text at {at:?}: {:?}", p.add_text(text, at, Time::from_seconds(1.7), 1))
        }
        32 => {
            let items: Vec<CaptionItem> = (0..4)
                .map(|i| CaptionItem {
                    start: at + Time::from_seconds(i as f64 * 1.1),
                    duration: rng.time(0.1, 1.5, fps),
                    text: format!("line {i}"),
                    words: vec![],
                })
                .collect();
            let set = p.add_caption_set(&items, &TextStyle::default(), Transform::IDENTITY);
            format!("captions at {at:?}: {set:?}")
        }
        33 | 34 => {
            let len = rng.time(0.2, 4.0, fps);
            match rng.below(3) {
                0 => format!("zoom at {at:?}: {:?}", p.add_zoom(at, len)),
                1 => format!("blur at {at:?}: {:?}", p.add_blur(at, len)),
                _ => format!("shake at {at:?}: {:?}", p.add_shake(at, len)),
            }
        }
        35 | 36 => {
            let Some(b) = rng.pick(&blocks) else { return "no block".into() };
            match rng.below(4) {
                0 => format!("delete block {b}: {}", p.delete_blocks(&[b])),
                1 => format!("trim block {b} {edge:?} {at:?}: {}", p.trim_block(b, edge, at)),
                2 => format!("trim blocks {edge:?} {delta:?}: {}", p.trim_blocks(&blocks, edge, delta)),
                _ => format!("move block {b} {delta:?}: {}", p.move_block(b, delta, 0)),
            }
        }
        37 => format!("move blocks {delta:?}: {}", p.move_blocks(&blocks, delta)),
        38 => format!("marker at {at:?}: {:?}", p.add_marker(at, "here")),
        39 => {
            let marks: Vec<_> = p.markers.iter().map(|m| m.id).collect();
            let Some(m) = rng.pick(&marks) else { return "no marker".into() };
            format!("move marker {m} to {at:?}: {}", p.move_marker(m, at))
        }
        40 => {
            let copied: Vec<(usize, Clip)> =
                some.iter().filter_map(|&i| p.clip(i)).map(|(_, c)| (rng.below(3), c.clone())).collect();
            format!("paste at {at:?}: {:?}", p.paste_synthetic(&copied, at))
        }
        41 => {
            let still = p.sources[2].id;
            format!("freeze {id} at {inside:?}: {:?}", p.freeze_frame(id, inside, Time::from_seconds(1.0), still))
        }
        42 if rng.chance(20) && p.tracks.len() > 1 => {
            let t = p.tracks[rng.below(p.tracks.len())].id;
            format!("remove track {t}: {:?}", p.remove_track(t))
        }
        43 => {
            let s = p.sources[rng.below(p.sources.len())].id;
            format!("place source {s} at {at:?}: {:?}", p.place_source_on(s, at, rng.below(3), rng.below(3)))
        }
        // Few enough that most sessions keep their media.
        44 if rng.chance(12) && p.sources.len() > 3 => {
            let s = p.sources.last().unwrap().id;
            format!("remove source {s}: {:?}", p.remove_source(s))
        }
        45 => {
            let step = Time::from_seconds(0.8);
            let words = |i: i64| CaptionItem {
                start: at + Time(step.0 * i),
                duration: step,
                text: format!("words {i}"),
                words: vec![],
            };
            let items: Vec<_> = (0..4).map(words).collect();
            format!("captions at {at:?}: {:?}", p.add_caption_set(&items, &TextStyle::default(), Transform::default()))
        }
        46 => {
            let Some(set) = rng.pick(&p.caption_sets()) else { return "no captions".into() };
            format!("remove captions {set}: {}", rng.chance(40) && p.remove_caption_set(set))
        }
        47 => {
            let kind = if rng.chance(50) { TrackKind::Video } else { TrackKind::Audio };
            format!("add track {kind:?}: {}", p.add_track(kind))
        }
        // A J or L cut: one of the linked clips trimmed alone, still in sync.
        50..=53 => {
            let Some(link) = p.clip(id).and_then(|(_, c)| c.link).filter(|_| p.ramp_of(id).is_none()) else {
                return "nothing to trim alone".into();
            };
            relink(p, id, None);
            let by = p.trim(id, edge, near, false);
            relink(p, id, Some(link));
            format!("trim {id} alone {edge:?} to {near:?}: {by:?}")
        }
        _ => {
            let fx = Vignette::default();
            format!("vignette {some:?}: {}", p.set_vignette(&some, Some(fx)))
        }
    }
}

fn relink(p: &mut Project, id: ClipId, link: Option<u64>) {
    if let Some(c) = p.tracks.iter_mut().find_map(|t| t.clips.iter_mut().find(|c| c.id == id)) {
        c.link = link;
    }
}

/// What is wrong with `p`, if anything.
fn problem(p: &Project) -> Option<String> {
    let mut ids = HashSet::new();
    let mut unique = |id: u64, what: &str| (!ids.insert(id)).then(|| format!("{what} {id} shares its id"));
    for t in &p.tracks {
        if let Some(e) = unique(t.id as u64, "track") {
            return Some(e);
        }
        for c in t.clips.iter() {
            let bad = |why: &str| Some(format!("clip {} on {}: {why}: {c:?}", c.id, t.name));
            if let Some(e) = unique(c.id, "clip") {
                return Some(e);
            }
            if c.start < Time::ZERO || c.duration <= Time::ZERO {
                return bad("bad place");
            }
            if c.fade_in < Time::ZERO || c.fade_out < Time::ZERO || c.fade_in + c.fade_out > c.duration {
                return bad("bad fades");
            }
            if !p.is_still(c) {
                let Some(s) = p.source(c.source) else { return bad("no source") };
                // Whole frames at a high speed may reach a little past the end.
                let slack = 8 * Time::from_frame(1, p.frame_rate).0;
                if c.source_in < Time::ZERO || c.source_end().0 > s.duration.0 + slack {
                    return bad("plays outside its file");
                }
            }
            if let Some(tr) = &c.transition_in {
                if let Some(e) = unique(tr.id, "transition") {
                    return Some(e);
                }
                if p.cut_before(c.id).is_none() || tr.duration <= Time::ZERO {
                    return bad("a transition without a cut");
                }
            }
            if c.ramp.is_some_and(|r| p.ramp(r).is_none()) {
                return bad("a piece of no ramp");
            }
        }
        for w in t.clips.windows(2) {
            if w[1].start < w[0].end() {
                return Some(format!("{}: clips {} and {} overlap: {:?} {:?}", t.name, w[0].id, w[1].id, w[0], w[1]));
            }
        }
    }
    let spans: Vec<_> = p.block_spans().collect();
    for (i, b) in spans.iter().enumerate() {
        if let Some(e) = unique(b.id, "block") {
            return Some(e);
        }
        if b.start < Time::ZERO || b.end <= b.start {
            return Some(format!("block {b:?} has a bad place"));
        }
        if let Some(o) =
            spans[..i].iter().find(|o| (o.kind, o.lane) == (b.kind, b.lane) && o.start < b.end && b.start < o.end)
        {
            return Some(format!("blocks overlap: {o:?} {b:?}"));
        }
    }
    if p.markers.iter().any(|m| m.time < Time::ZERO) || p.markers.windows(2).any(|w| w[1].time <= w[0].time) {
        return Some(format!("markers: {:?}", p.markers));
    }
    let mut fixed = p.clone();
    let notes = fixed.repair();
    if !notes.is_empty() {
        return Some(format!("loading it would repair it: {notes:?}"));
    }
    if fixed != *p {
        let (a, b) = (text(p), text(&fixed));
        let differs = a.lines().zip(b.lines()).find(|(a, b)| a != b);
        return Some(format!("loading it would change it: {differs:?}"));
    }
    None
}

/// The linked clips of one file that play at the same time, and how far apart in the file.
fn together(p: &Project) -> Vec<(ClipId, ClipId, i64)> {
    let all: Vec<&Clip> = p.tracks.iter().flat_map(|t| t.clips.iter()).filter(|c| c.link.is_some()).collect();
    let mut out = vec![];
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            let (from, to) = (a.start.max(b.start), a.end().min(b.end()));
            if a.link == b.link && a.source == b.source && a.stream != b.stream && from < to {
                out.push((a.id, b.id, apart(a, b)));
            }
        }
    }
    out
}

/// How far apart two clips play in their file (whenever they do).
fn apart(a: &Clip, b: &Clip) -> i64 {
    if a.speed != b.speed || a.reverse != b.reverse {
        return i64::MAX;
    }
    let at = |c: &Clip| {
        let before = c.speed.source_span(c.start);
        if c.reverse { c.source_end() + before } else { c.source_in - before }
    };
    (at(a).0 - at(b).0).abs()
}

/// Rounding, over many edits of the same clip.
const IN_SYNC: i64 = 705_600_000 / 500;

/// Clips that played together, in sync, before an edit and no longer do.
fn out_of_sync(before: &[(ClipId, ClipId, i64)], p: &Project) -> Vec<(ClipId, ClipId)> {
    let in_sync = before.iter().filter(|(_, _, d)| *d < IN_SYNC / 2);
    let apart_now = |&&(a, b, _): &&(ClipId, ClipId, i64)| {
        let (Some((_, a)), Some((_, b))) = (p.clip(a), p.clip(b)) else { return false };
        // (Of a clip cut in two, the other half may be the one that plays along.)
        let along = a.start < b.end() && b.start < a.end();
        // (A piece of one frame gets no shorter at a higher speed: it plays more of its file.)
        let tiny = a.duration.min(b.duration) <= Time::from_frame(1, p.frame_rate) + Time(1);
        a.link == b.link && along && !tiny && apart(a, b) > IN_SYNC
    };
    in_sync.filter(apart_now).map(|&(a, b, _)| (a, b)).collect()
}

/// How long linked clips play along with each other, over all pairs of them.
fn linked_overlap(p: &Project) -> i64 {
    let all: Vec<&Clip> = p.tracks.iter().flat_map(|t| t.clips.iter()).filter(|c| c.link.is_some()).collect();
    let mut sum = 0;
    for (i, a) in all.iter().enumerate() {
        for b in all[i + 1..].iter().filter(|b| a.link == b.link) {
            sum += (a.end().min(b.end()) - a.start.max(b.start)).0.max(0);
        }
    }
    sum
}

/// Whether linked clips play in different directions, or some are pieces of
/// a ramp (which turns round by its own rules).
fn mixed(p: &Project) -> bool {
    let all: Vec<&Clip> = p.tracks.iter().flat_map(|t| t.clips.iter()).filter(|c| c.link.is_some()).collect();
    let differ = |a: &Clip, b: &Clip| a.link == b.link && a.reverse != b.reverse;
    all.iter().enumerate().any(|(i, a)| a.ramp.is_some() || all[i + 1..].iter().any(|b| differ(a, b)))
}

fn text(p: &Project) -> String {
    file::to_string(&ProjectFile::new(p.clone()))
}

fn session(seed: u64, steps: usize) {
    let mut rng = Rng(seed);
    let mut p = start(&mut rng);
    let mut log: Vec<String> = vec![];
    // As the app's history: snapshots that share what an edit did not touch.
    let mut undo: Vec<(Project, String)> = vec![];
    for step in 0..steps {
        let before = p.clone();
        // Only an edit of clips with all their links keeps them together.
        let synced = together(&p);
        let what = edit(&mut p, &mut rng);
        let moved_apart = ["move ", "delete "].iter().any(|w| what.starts_with(w));
        // Cut or turned round, linked clips still play along with as much of each other.
        // (Turning one that was turned alone before is another matter.)
        let whole = what.starts_with("split ") || what.starts_with("reverse ") && !mixed(&before);
        log.push(what);
        let recent = || log[log.len().saturating_sub(4)..].join("\n  ");
        if let Some(why) = problem(&p) {
            if std::env::var_os("VOID_EDIT_DUMP").is_some() {
                println!("before: {before:#?}");
            }
            panic!("seed {seed}, step {step}: {why}\n  {}", recent());
        }
        if !moved_apart {
            let apart = out_of_sync(&synced, &p);
            let places = |p: &Project| {
                let clips = p.tracks.iter().flat_map(|t| t.clips.iter().map(move |c| (t, c)));
                let of = |id| p.clip(id).and_then(|(_, c)| c.link);
                let linked = |c: &Clip| apart.iter().any(|&(a, _)| c.link == of(a));
                let show = |(t, c): (&Track, &Clip)| {
                    let (from, to, at) = (c.start.as_seconds(), c.end().as_seconds(), c.source_in.as_seconds());
                    let ramp = c.ramp;
                    format!(
                        "{} {} {from:.4}..{to:.4} from {at:.4} x{:?} {} {ramp:?}",
                        t.name, c.id, c.speed.0, c.reverse
                    )
                };
                clips.filter(|(_, c)| linked(c)).map(show).collect::<Vec<_>>().join("\n    ")
            };
            assert!(
                apart.is_empty(),
                "seed {seed}, step {step}: out of sync {apart:?}\n  {}\n  before:\n    {}\n  after:\n    {}",
                recent(),
                places(&before),
                places(&p)
            );
        }
        if whole {
            let (had, has) = (linked_overlap(&before), linked_overlap(&p));
            let recent = || log[log.len().saturating_sub(4)..].join("\n  ");
            assert!(has > had - IN_SYNC, "seed {seed}, step {step}: links lost, {had} to {has}\n  {}", recent());
        }
        undo.push((before, String::new()));
        if step % 16 == 0 {
            let n = undo.len() - 1;
            undo[n].1 = text(&undo[n].0);
        }
        if p.duration() > Time::from_seconds(900.0) {
            let ids: Vec<ClipId> = p.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.id)).skip(8).collect();
            p.delete(&ids);
        }
    }
    // Saved and opened again, it is the same project.
    let saved = text(&p);
    if let Some(dir) = std::env::var_os("VOID_EDIT_SAVE") {
        std::fs::write(std::path::Path::new(&dir).join(format!("{seed}.void")), &saved).unwrap();
    }
    let (loaded, notes) = file::from_str_notes(&saved).map(|(f, notes)| (f.project, notes)).unwrap();
    assert!(notes.is_empty(), "seed {seed}: {notes:?}");
    assert_eq!(text(&loaded), saved, "seed {seed}: changed by saving and opening");
    // Every snapshot still reads as it did when it was taken.
    for (i, (state, then)) in undo.iter().enumerate().rev() {
        assert!(then.is_empty() || text(state) == *then, "seed {seed}: undo to step {i} is not what it was");
    }
}

#[test]
fn random_sessions_keep_the_project_valid() {
    let number = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    if let Some(seed) = number("VOID_EDIT_SEED") {
        return session(seed, 160);
    }
    // Every session runs, so a failure shows how common it is; one thread per core.
    let sessions = number("VOID_EDIT_SESSIONS").unwrap_or(200);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()) as u64;
    let some = |first: u64| {
        let seeds = (first..sessions).step_by(threads as usize);
        seeds.filter(|&s| std::panic::catch_unwind(|| session(s, 160)).is_err()).collect::<Vec<u64>>()
    };
    let mut failed: Vec<u64> = std::thread::scope(|scope| {
        let running: Vec<_> = (0..threads).map(|t| scope.spawn(move || some(t))).collect();
        running.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    failed.sort();
    assert!(failed.is_empty(), "sessions {failed:?} failed (see above)");
}

//! Undo/redo through long mixed edit sequences, checked against a reference
//! that holds fully independent copies of every state (refactor R10).
//!
//! Projects share their large collections between snapshots (copy on write,
//! [`void_core::Shared`]). A write that leaked into a snapshot, or a snapshot
//! that lost a write, would make an undo, redo or jump land on a different
//! project than one that never shared anything. The driver below repeats
//! `EditorApp`'s plumbing (`edit`, `apply_live`, `finish_live`, `close_live`,
//! `apply_edited`, undo, redo, `jump_history`, opening a project, selection
//! pruning after each commit) on two editors: one as the app does it, one
//! whose every project and snapshot is rebuilt from its serialized text (so
//! nothing is shared, as with the old full clones). After every step both
//! must serialize identically and agree on the steps, position and selection.

use crate::history::History;
use std::collections::BTreeSet;
use void_core::file::{self, ProjectFile};
use void_core::{
    ClipId, Edge, Project, Rational, ShapeClip, ShapeKind, Source, SourceAudio, SourceVideo, TextClip, Time, TrackKind,
    Transform,
};

/// The project as it is saved: the exact `.void` text.
fn text(p: &Project) -> String {
    file::to_string(&ProjectFile::new(p.clone()))
}

/// A copy that shares nothing with `p`.
fn deep(p: &Project) -> Project {
    file::from_str(&text(p)).expect("round trip").project
}

/// `EditorApp`'s editing state and plumbing, with `commit` reduced to what
/// touches the project (the selection pruning and the engine's copy).
struct Editor {
    project: Project,
    player: std::sync::Arc<Project>,
    history: History,
    selection: BTreeSet<ClipId>,
    /// Rebuild every project and snapshot from text (the reference).
    independent: bool,
}

impl Editor {
    fn new(project: Project, independent: bool) -> Self {
        let mut e = Self {
            player: std::sync::Arc::new(project.clone()),
            project,
            history: History::default(),
            selection: BTreeSet::new(),
            independent,
        };
        e.copy_if_independent();
        e
    }

    fn own(&self, p: Project) -> Project {
        if self.independent { deep(&p) } else { p }
    }

    fn copy_if_independent(&mut self) {
        if self.independent {
            self.project = deep(&self.project);
        }
    }

    fn commit(&mut self) {
        crate::app::prune_selection(&self.project, &mut self.selection);
        self.player = std::sync::Arc::new(self.project.clone());
    }

    fn edit(&mut self, label: &str, f: impl FnOnce(&mut Project) -> bool) {
        self.close_live();
        let before = self.own(self.project.clone());
        if f(&mut self.project) {
            self.history.push(label, before);
            self.commit();
        }
    }

    fn apply_live(&mut self, label: &str, edited: Project, done: bool) {
        let edited = self.own(edited);
        let before = std::mem::replace(&mut self.project, edited);
        self.history.live(label, before, &self.project, done);
        self.commit();
    }

    fn finish_live(&mut self, label: &str) {
        self.history.finish_live(label, &self.project);
    }

    fn close_live(&mut self) {
        self.history.close_live(&self.project);
    }

    fn apply_edited(&mut self, label: &str, edited: Project) {
        self.close_live();
        let edited = self.own(edited);
        let before = std::mem::replace(&mut self.project, edited);
        self.history.push(label, before);
        self.commit();
    }

    fn undo(&mut self) {
        if let Some((_, before)) = self.history.undo(&self.project) {
            self.project = self.own(before);
            self.commit();
        }
    }

    fn redo(&mut self) {
        if let Some((_, after)) = self.history.redo(&self.project) {
            self.project = self.own(after);
            self.commit();
        }
    }

    fn jump(&mut self, state: usize) {
        if let Some((_, project)) = self.history.jump(state, &self.project) {
            self.project = self.own(project);
            self.commit();
        }
    }

    /// Open another project: a fresh history (as `session` does).
    fn open(&mut self, project: Project) {
        self.project = self.own(project);
        self.history = History::default();
        self.selection.clear();
        self.commit();
    }

    fn ids(&self) -> Vec<ClipId> {
        self.project.tracks.iter().flat_map(|t| t.clips.iter()).map(|c| c.id).collect()
    }

    fn blocks(&self) -> Vec<ClipId> {
        let p = &self.project;
        p.zooms.iter().map(|b| b.id).chain(p.blurs.iter().map(|b| b.id)).chain(p.shakes.iter().map(|b| b.id)).collect()
    }
}

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

fn source(i: usize) -> Source {
    let audio = |stream| SourceAudio { stream, channels: 2, sample_rate: 48_000, title: None };
    Source {
        id: 0,
        path: format!("/clips/rec-{i}.mp4").into(),
        name: format!("rec-{i}"),
        duration: secs(6.0),
        video: Some(SourceVideo {
            width: 1920,
            height: 1080,
            frame_rate: Rational::new(60, 1),
            codec: "h264".into(),
            bit_rate: 0,
            kind: Default::default(),
        }),
        audio: vec![audio(1), audio(2)],
        fingerprint: None,
    }
}

fn start_project() -> Project {
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    p.add_track(TrackKind::Video);
    let ids: Vec<_> = (0..12).map(|i| p.add_source(source(i))).collect();
    for i in 0..40 {
        p.place_source_at(ids[i % ids.len()], secs(i as f64 * 6.0), 0);
    }
    for i in 0..6 {
        p.add_zoom(secs(i as f64 * 30.0), secs(2.0));
        p.add_blur(secs(i as f64 * 30.0 + 5.0), secs(2.0));
        p.add_shake(secs(i as f64 * 30.0 + 10.0), secs(2.0));
        p.add_text(TextClip::new(format!("title {i}")), secs(i as f64 * 25.0), secs(3.0), 1);
    }
    p
}

/// A small deterministic random source (no dependency needed).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

/// One step of the sequence, applied the same way to `e`.
fn step(e: &mut Editor, op: usize, r: &mut Lcg, fixture: &Project) {
    let ids = e.ids();
    let id = ids[r.next(ids.len())];
    let other = ids[r.next(ids.len())];
    let blocks = e.blocks();
    let block = blocks.get(r.next(blocks.len())).copied();
    let t = secs(r.next(300) as f64 * 0.75);
    let x = r.next(100) as f32 / 100.0;
    e.selection.extend([id, other]);
    match op {
        28 => e.edit("Reverse", |p| p.set_reverse(&[id], x < 0.5)),
        0 => e.edit("Move clip", |p| p.move_clips(&[id], secs(0.5), 0, 0)),
        1 => e.edit("Split", |p| !p.split(&[id], t).is_empty()),
        2 => e.edit("Trim", |p| p.trim(id, Edge::End, t, false) != Time::ZERO),
        3 => e.edit("Delete", |p| {
            p.ripple_delete(&[id]);
            true
        }),
        4 => e.edit("Transform", |p| p.set_transform(id, Transform { x, ..Transform::default() })),
        5 => e.edit("Add zoom", |p| p.add_zoom(t, secs(1.0)).is_some()),
        6 => e.edit("Add blur", |p| p.add_blur(t, secs(1.0)).is_some()),
        7 => e.edit("Add shake", |p| p.add_shake(t, secs(1.0)).is_some()),
        8 => e.edit("Move block", |p| block.is_some_and(|b| p.move_block(b, secs(0.25), 0))),
        9 => e.edit("Delete block", |p| block.is_some_and(|b| p.delete_blocks(&[b]))),
        10 => e.edit("Add text", |p| p.add_text(TextClip::new("hello"), t, secs(2.0), 1) != 0),
        11 => e.edit("Edit text", |p| p.set_text(id, TextClip::new(format!("words {x}")))),
        12 => e.edit("Add shape", |p| p.add_shape(ShapeClip::new(ShapeKind::Ellipse), t, secs(2.0), 1) != 0),
        13 => e.edit("Shape style", |p| p.update_shapes(&[id], |s| s.style.outline_width = x * 10.0)),
        14 => e.edit("Marker", |p| p.add_marker(t, "chapter").is_some()),
        15 => e.edit("Fade", |p| p.set_fade(id, Edge::Start, secs(0.5))),
        // A live drag: several frames, one undo step at the end.
        16 => {
            for f in 0..5 {
                let mut p = e.project.clone();
                p.set_transform(id, Transform { y: f as f32 * 0.1, ..Transform::default() });
                e.apply_live("Drag", p, f == 4);
            }
        }
        // A field being typed in, closed by whatever comes next (or not at all).
        17 => {
            let mut p = e.project.clone();
            p.set_fade(id, Edge::End, secs(x as f64));
            e.apply_live("Fade field", p, false);
        }
        18 => e.finish_live("Fade field"),
        19 => e.close_live(),
        // A timeline gesture's edited copy.
        20 => {
            let mut p = e.project.clone();
            p.move_clips(&[other], secs(-0.5), 0, 0);
            e.apply_edited("Timeline move", p);
        }
        21 | 22 => e.undo(),
        23 => e.redo(),
        24 => {
            let n = e.history.steps().len();
            e.jump(r.next(n + 1));
        }
        25 => {
            e.undo();
            e.undo();
            e.redo();
        }
        // Load a saved project into the open one (as a single edit) …
        26 => e.apply_edited("Replace", fixture.clone()),
        // … or open it (the history starts over); rarely.
        _ => {
            if r.next(4) == 0 {
                e.open(start_project());
            } else {
                e.redo();
            }
        }
    }
}

/// Runs `n` random steps on both editors and checks them after each one.
/// Returns a digest of every state seen.
fn run(seed: u64, n: usize) -> u64 {
    let fixture = file::from_str(include_str!("../../core/tests/fixtures/v19.void")).unwrap().project;
    let mut shared = Editor::new(start_project(), false);
    let mut reference = Editor::new(start_project(), true);
    let (mut r1, mut r2) = (Lcg(seed), Lcg(seed));
    let mut digest = void_core::file::Fnv64::new();
    for i in 0..n {
        let op = r1.next(29);
        assert_eq!(op, r2.next(29));
        step(&mut shared, op, &mut r1, &fixture);
        step(&mut reference, op, &mut r2, &fixture);
        let (a, b) = (text(&shared.project), text(&reference.project));
        assert!(a == b, "step {i} (op {op}): the project differs from the reference");
        assert_eq!(shared.history.steps(), reference.history.steps(), "step {i}");
        assert_eq!(shared.history.position(), reference.history.position(), "step {i}");
        assert_eq!(shared.history.is_live(), reference.history.is_live(), "step {i}");
        assert_eq!(shared.selection, reference.selection, "step {i}");
        assert!(*shared.player == shared.project, "step {i}: the engine has the project");
        digest.write(a.as_bytes());
        digest.write(shared.history.steps().join("|").as_bytes());
    }
    // Every state still in the history is reachable and identical.
    let states = shared.history.steps().len();
    for s in (0..=states).rev().chain(0..=states) {
        shared.jump(s);
        reference.jump(s);
        assert!(text(&shared.project) == text(&reference.project), "jump to {s}");
    }
    digest.finish()
}

#[test]
fn reference_copies_round_trip_exactly() {
    let p = start_project();
    assert_eq!(text(&deep(&p)), text(&p));
}

#[test]
fn long_mixed_sequences_match_independent_copies() {
    for seed in [1, 2, 3, 0xdecade] {
        let digest = run(seed, 600);
        println!("seed {seed:#x}: digest {digest:016x}");
    }
}

/// Linked clips whose sound starts and ends elsewhere than the picture:
/// splitting and reversing them, then undo and redo, in every order of the
/// two and for each side the sound can stick out.
#[test]
fn undo_and_redo_of_linked_clips_that_differ_in_length() {
    for (starts, ends) in [(-1.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (1.0, -1.0), (0.0, 1.0), (-1.0, 0.0)] {
        for (i, order) in [[0, 1, 2], [1, 0, 2], [2, 1, 0], [1, 2, 0]].into_iter().enumerate() {
            let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
            let s = p.add_source(source(0));
            let ids = p.place_source_at(s, secs(20.0), 0);
            let picture = ids[0];
            // The picture plays 22 s to 24 s; its sounds stick out or fall short.
            p.trim(picture, Edge::Start, secs(22.0), false);
            p.trim(picture, Edge::End, secs(24.0), false);
            for t in &mut p.tracks {
                for c in t.clips.iter_mut().filter(|c| c.id != picture) {
                    (c.start, c.source_in) = (c.start + secs(starts / 2.0), c.source_in + secs(starts / 2.0));
                    c.duration += secs((ends - starts) / 2.0);
                }
            }
            let mut e = Editor::new(p, false);
            let mut states = vec![text(&e.project)];
            for op in order {
                let ids = e.ids();
                match op {
                    // (Inside only one of them when they differ there.)
                    0 => e.edit("Split", |p| !p.split(&ids, secs(22.3)).is_empty()),
                    1 => e.edit("Reverse", |p| p.set_reverse(&[picture], true)),
                    _ => e.edit("Speed", |p| p.set_speed(&[picture], void_core::Speed::from_f64(2.0))),
                }
                states.push(text(&e.project));
            }
            let what = format!("sound {starts} {ends}, order {i}");
            assert_eq!(e.history.steps().len(), 3, "{what}: each is one step");
            for back in [2, 1, 0] {
                e.undo();
                assert!(text(&e.project) == states[back], "{what}: undo to {back}");
            }
            for (on, state) in states.iter().enumerate().skip(1) {
                e.redo();
                assert!(text(&e.project) == *state, "{what}: redo to {on}");
            }
        }
    }
}

/// The 500-step limit: the oldest snapshots are dropped, the rest stay exact.
#[test]
fn a_full_history_keeps_its_newest_states_exact() {
    let mut e = Editor::new(start_project(), false);
    let mut states = vec![text(&e.project)];
    for i in 0..520 {
        e.edit("Marker", |p| p.add_marker(secs(1000.0 + i as f64), "m").is_some());
        states.push(text(&e.project));
    }
    assert_eq!(e.history.position(), 500);
    for back in 1..=500 {
        e.undo();
        assert!(text(&e.project) == states[520 - back], "undo {back}");
    }
    e.undo();
    assert!(text(&e.project) == states[20], "nothing older than the limit");
}

//! Cost of the editor's undo history on a large project (audit bug 18,
//! refactor R10): memory held by 500 undo steps and the time per edit, per
//! live-drag frame and per undo/redo, done the way `EditorApp` does them
//! (`edit`: snapshot, apply, push, commit a copy to the player; `apply_live`:
//! edit a copy, swap it in, commit; undo/redo: swap snapshots).
//!
//! It uses only the public `void-core` API, so the same file runs against an
//! older checkout for a before/after comparison:
//!
//! ```text
//! cargo run --release -p void-core --example history_cost
//! ```

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Instant;
use void_core::{
    ClipId, Project, Rational, ShapeClip, ShapeKind, Source, SourceAudio, SourceVideo, TextClip, Time, TrackKind,
    Transform,
};

/// Bytes currently allocated (a counting wrapper around the system allocator).
struct Counting;
static LIVE: AtomicIsize = AtomicIsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size() as isize, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        LIVE.fetch_add(new as isize - l.size() as isize, Ordering::Relaxed);
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

fn live() -> isize {
    LIVE.load(Ordering::Relaxed)
}

const LIMIT: usize = 500;

/// The editor's history plumbing, as `EditorApp` + `History` do it.
struct Editor {
    project: Project,
    player: Arc<Project>,
    undo: Vec<(String, Project)>,
    redo: Vec<(String, Project)>,
    live: Option<(String, Project)>,
}

impl Editor {
    fn new(project: Project) -> Self {
        let player = Arc::new(project.clone());
        Self { project, player, undo: vec![], redo: vec![], live: None }
    }

    fn commit(&mut self) {
        self.player = Arc::new(self.project.clone());
    }

    fn push(&mut self, label: &str, before: Project) {
        self.close_live();
        self.undo.push((label.into(), before));
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn close_live(&mut self) {
        if let Some((label, before)) = self.live.take()
            && before != self.project
        {
            self.undo.push((label, before));
            if self.undo.len() > LIMIT {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
    }

    fn edit(&mut self, label: &str, f: impl FnOnce(&mut Project) -> bool) {
        self.close_live();
        let before = self.project.clone();
        if f(&mut self.project) {
            self.push(label, before);
            self.commit();
        }
    }

    fn apply_live(&mut self, label: &str, edited: Project, done: bool) {
        let before = std::mem::replace(&mut self.project, edited);
        if self.live.is_none() {
            self.live = Some((label.into(), before));
        }
        if done {
            self.close_live();
        }
        self.commit();
    }

    fn undo(&mut self) -> bool {
        self.close_live();
        let Some((label, before)) = self.undo.pop() else { return false };
        self.redo.push((label, self.project.clone()));
        self.project = before;
        self.commit();
        true
    }

    fn redo(&mut self) -> bool {
        self.close_live();
        let Some((label, after)) = self.redo.pop() else { return false };
        self.undo.push((label, self.project.clone()));
        self.project = after;
        self.commit();
        true
    }
}

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

fn source(i: usize, len: f64) -> Source {
    let audio =
        |stream| SourceAudio { stream, channels: 2, sample_rate: 48_000, title: Some(format!("Track {stream}")) };
    Source {
        id: 0,
        path: format!("/clips/recording-{i:04}.mp4").into(),
        name: format!("recording-{i:04}"),
        duration: secs(len),
        video: Some(SourceVideo {
            width: 1920,
            height: 1080,
            frame_rate: Rational::new(60, 1),
            codec: "h264".into(),
            bit_rate: 80_000_000,
            kind: Default::default(),
        }),
        audio: vec![audio(1), audio(2)],
        fingerprint: None,
    }
}

/// A long-form project: `placements` source placements (a video and two audio
/// clips each) from `sources` files, a text clip every other placement, a
/// shape every fifth, and `blocks` zoom/blur/shake blocks plus markers.
fn build(sources: usize, placements: usize, blocks: usize) -> Project {
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    p.add_track(TrackKind::Video);
    p.add_track(TrackKind::Audio);
    let ids: Vec<_> = (0..sources).map(|i| p.add_source(source(i, 4.0))).collect();
    for i in 0..placements {
        p.place_source_at(ids[i % ids.len()], secs(i as f64 * 4.0), 0);
    }
    for i in 0..placements / 2 {
        let text = TextClip::new(format!("Caption number {i}: some words said on stream"));
        p.add_text(text, secs(i as f64 * 8.0), secs(3.0), 1);
    }
    for i in 0..placements / 5 {
        p.add_shape(ShapeClip::new(ShapeKind::Rectangle), secs(i as f64 * 20.0 + 1.0), secs(2.0), 1);
    }
    for i in 0..blocks {
        let at = secs(i as f64 * 9.0);
        match i % 3 {
            0 => p.add_zoom(at, secs(2.0)),
            1 => p.add_blur(at, secs(2.0)),
            _ => p.add_shake(at, secs(2.0)),
        };
        p.add_marker(at + secs(4.0), &format!("Chapter {i}"));
    }
    p
}

fn clip_ids(p: &Project) -> Vec<ClipId> {
    p.tracks.iter().flat_map(|t| t.clips.iter()).map(|c| c.id).collect()
}

fn ms(t: Instant, n: usize) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0 / n as f64
}

fn run(name: &str, build: impl FnOnce() -> Project) {
    let base = live();
    let project = build();
    let project_mem = live() - base;
    let clips = clip_ids(&project);
    let (sources, blocks) = (project.sources.len(), project.zooms.len() + project.blurs.len() + project.shakes.len());
    let mut ed = Editor::new(project);
    let start_mem = live() - base;

    // 500 edits, a mix of clip and block edits; the history fills to its limit.
    let edits = LIMIT;
    let t = Instant::now();
    for i in 0..edits {
        let id = clips[(i * 7919) % clips.len()];
        match i % 4 {
            0 => ed.edit("Transform", |p| {
                p.set_transform(id, Transform { x: 0.01 * (i % 50) as f32, ..Transform::default() })
            }),
            1 => ed.edit("Move clip", |p| p.move_clips(&[id], secs(if i % 8 == 1 { 0.5 } else { -0.5 }), 0, 0)),
            2 => ed.edit("Add marker", |p| p.add_marker(secs(1.0 + i as f64 * 0.37), "m").is_some()),
            _ => ed.edit("Add zoom", |p| p.add_zoom(secs(100_000.0 + i as f64 * 3.0), secs(1.0)).is_some()),
        }
    }
    let per_edit = ms(t, edits);
    // What the editor holds beyond the project and the player's copy at the start.
    let history_mem = live() - base - start_mem;

    // A 300-frame live drag (a transform handle), one step at the end.
    let id = clips[clips.len() / 2];
    let frames = 300;
    let t = Instant::now();
    for f in 0..frames {
        let mut p = ed.project.clone();
        p.set_transform(id, Transform { x: f as f32 / frames as f32, ..Transform::default() });
        ed.apply_live("Transform", p, f + 1 == frames);
    }
    let per_frame = ms(t, frames);

    let steps = ed.undo.len();
    let t = Instant::now();
    while ed.undo() {}
    let per_undo = ms(t, steps);
    let t = Instant::now();
    while ed.redo() {}
    let per_redo = ms(t, steps);

    println!(
        "{name}: {} clips, {} sources, {} blocks | project {:.2} MB | history ({} steps) {:.1} MB | \
         edit {:.3} ms | drag frame {:.3} ms | undo {:.3} ms | redo {:.3} ms",
        clips.len(),
        sources,
        blocks,
        project_mem as f64 / 1e6,
        steps,
        history_mem as f64 / 1e6,
        per_edit,
        per_frame,
        per_undo,
        per_redo,
    );
}

fn main() {
    run("small", || build(2, 4, 3));
    run("large", || build(200, 650, 200));
}

//! Reversed clips: background pre-rendering of reversed source ranges.
//!
//! Long-GOP footage can't be decoded backwards in real time (a frame needs
//! the keyframe and everything between), so a reversed clip is *rendered*
//! once and then played forwards like any other file:
//!
//! - **Video**: the range the clip uses (plus the handles of its transitions),
//!   frame-exact, as an **all-intra** H.264 file with the frames in reverse
//!   order, at the source's frame rate and colour tags, at most 1920 px on the
//!   long side. It is built from short segments (a `reverse` filter holds a
//!   whole segment in memory) and concatenated losslessly.
//! - **Audio**: the range of one stream as a FLAC file, reversed with
//!   `areverse` (padded with silence at the end first, so the file is exactly
//!   as long as the video range and time `r` in it is source time `hi - r`).
//!
//! The renders live in `~/.cache/void-editor/reverse/`, named
//! `<stem>-<hash>-<lo>-<hi>.<ext>` (`lo` and `hi` in flicks, the hash covers
//! the source's content, the stream and [`REVERSE_VERSION`]). Any render that
//! *covers* a clip's range serves it, so trimming a reversed clip, or
//! splitting it, needs no new render, and a render outlives the session.
//!
//! [`rewrite`] is how the rest of the engine sees them: for every reversed
//! clip whose render is ready, the project snapshot given to the workers
//! swaps in a synthetic source (the render) and a forward clip with the same
//! speed, so speed, keep-pitch, crop, transitions, scrubbing and export are
//! ordinary playback of an ordinary file. Clips still being prepared stay
//! reversed in the snapshot; the video worker shows a proxy frame or holds
//! the first picture, and the audio is silent, until the render is ready.

use crate::proxy::cache_key;
use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use void_core::{
    Clip, ClipId, Project, Rational, Source, SourceAudio, SourceId, SourceVideo, StreamRef, Time, VideoKind,
};
use void_media::backend::{self as hw, Backend};
use void_media::process::{background_command, spawn_tied};

/// Bump when the render format changes, so old renders are rebuilt. 2: video
/// pieces start at the video stream's first frame, not the container's start.
/// (Padding a range that runs past the video's last frame, see [`build_video`],
/// needed no bump: such a range never rendered before, and every render that
/// passed the frame count holds the same frames now.)
pub const REVERSE_VERSION: u32 = 2;
/// Synthetic source ids start here (real ids count up from 1).
const SYNTH_BASE: SourceId = 0x8000_0000;
/// Longest side of a reversed render, px.
const MAX_LONG_SIDE: u32 = 1920;
/// Intra quantiser of the render (H.264 QP). 26 stays within ~1 level (mean
/// absolute difference, 0-255) of the original on busy game footage, small
/// enough under the export encoder's own loss, and keeps a 1080p120 render
/// near 180 Mbit/s: every random access into it (a seek, a cut) decodes a
/// whole intra frame, so size is decode time.
const RENDER_QP: u32 = 26;
/// Spare source before and after the handles of a transition, so changing the
/// transition's length a little doesn't ask for a new render.
const HANDLE_PAD: Time = Time(void_core::time::TICKS_PER_SECOND);
/// Memory one segment may hold in the `reverse` filter, bytes.
const SEGMENT_BYTES: u64 = 360 << 20;
/// Segments encoded at once.
const PARALLEL: usize = 2;
/// How far a container's duration may sit under the true end: it is stored
/// in whole microseconds (`AV_TIME_BASE`), rounded either way.
const DURATION_ROUNDING: Time = Time((void_core::time::TICKS_PER_SECOND + 999_999) / 1_000_000);

/// Which stream of a source a render holds.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Video,
    /// Audio stream index in the file.
    Audio(usize),
}

/// A range of one stream of a source that has to be rendered reversed. Video
/// ranges are whole frames (`lo` and `hi` are frame boundaries).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Need {
    pub source: SourceId,
    pub part: Part,
    pub lo: Time,
    pub hi: Time,
}

impl Need {
    /// Same stream and `other`'s range lies inside this one.
    pub fn covers(&self, other: &Need) -> bool {
        self.source == other.source && self.part == other.part && self.lo <= other.lo && other.hi <= self.hi
    }
}

/// A finished render, ready to play.
#[derive(Clone, Debug)]
pub struct Ready {
    pub need: Need,
    pub path: PathBuf,
    /// Id of the synthetic source the render plays as.
    pub id: SourceId,
    /// Render size (video), 0 for audio.
    pub width: u32,
    pub height: u32,
    pub bit_rate: u64,
}

impl Ready {
    fn new(need: Need, path: PathBuf) -> Self {
        let mut h = void_core::file::Fnv64::new();
        h.write(path.as_os_str().as_encoded_bytes());
        let id = SYNTH_BASE | (h.finish() as u32 & 0x7fff_ffff);
        let (mut width, mut height, mut bit_rate) = (0, 0, 0);
        if need.part == Part::Video
            && let Ok(info) = void_media::probe(&path)
            && let Some(v) = info.video_streams().next()
        {
            (width, height) = (v.width, v.height);
            let secs = (need.hi - need.lo).as_seconds().max(0.001);
            bit_rate = (std::fs::metadata(&path).map_or(0, |m| m.len()) as f64 * 8.0 / secs) as u64;
        }
        Self { need, path, id, width, height, bit_rate }
    }
}

/// Is `id` a synthetic source made by [`rewrite`]?
pub fn is_synthetic(id: SourceId) -> bool {
    id & SYNTH_BASE != 0
}

/// The range a reversed clip needs rendered. `extended` is the clip as the
/// track plays it (extended over its transitions, see
/// [`void_core::Track::resolved_lanes`]), `orig` the clip itself. `None` for
/// clips that can't be reversed (text, stills, no such stream).
fn need_of(project: &Project, orig: &Clip, extended: &Clip) -> Option<Need> {
    if !orig.reverse || project.is_still(orig) {
        return None;
    }
    let src = project.source(orig.source)?;
    let part = match orig.stream {
        StreamRef::Video => {
            let v = src.video.as_ref().filter(|v| v.kind != VideoKind::Still)?;
            let _ = v;
            Part::Video
        }
        StreamRef::Audio(i) => {
            src.audio.iter().find(|a| a.stream == i)?;
            Part::Audio(i)
        }
        StreamRef::Text | StreamRef::Shape => return None,
    };
    let handles = extended.start != orig.start || extended.duration != orig.duration;
    let pad = if handles { HANDLE_PAD } else { Time::ZERO };
    let (mut lo, mut hi) = (extended.source_in - pad, extended.source_end() + pad);
    // The pieces of a speed ramp share one render of the whole ramp, so they
    // stay one continuous stretch of one source after `rewrite` (and the
    // player carries on through their cuts). Padded like a clip with handles,
    // so a transition at either end usually fits the same render.
    if let Some(ramp) = orig.ramp {
        for c in project
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter(|c| c.ramp == Some(ramp) && c.source == orig.source && c.stream == orig.stream && c.reverse)
        {
            lo = lo.min(c.source_in - HANDLE_PAD);
            hi = hi.max(c.source_end() + HANDLE_PAD);
        }
    }
    aligned(src, part, lo, hi)
}

/// `lo..hi` clamped to the file and, for video, to whole frames.
fn aligned(src: &Source, part: Part, lo: Time, hi: Time) -> Option<Need> {
    let (mut lo, mut hi) = (lo.max(Time::ZERO), hi.min(src.duration));
    if part == Part::Video {
        let fps = src.video.as_ref()?.frame_rate;
        // Whole frames inside the file: the last, partial one is left out.
        // The container stores its duration in whole microseconds, so a
        // file of exactly 301 frames at 30 fps says 10.033333 s, a hair under
        // frame 301's end: allow that rounding, or the last frame is dropped.
        let last = (src.duration + DURATION_ROUNDING).to_frame(fps);
        let first = lo.to_frame(fps);
        let end = (hi.to_frame(fps) + i64::from(Time::from_frame(hi.to_frame(fps), fps) < hi)).min(last);
        lo = Time::from_frame(first, fps);
        hi = Time::from_frame(end, fps);
    }
    (hi > lo).then_some(Need { source: src.id, part, lo, hi })
}

/// Everything the project needs rendered, without duplicates.
pub fn needs(project: &Project) -> Vec<Need> {
    let mut out: Vec<Need> = vec![];
    for track in &project.tracks {
        if !track.clips.iter().any(|c| c.reverse) {
            continue;
        }
        let [a, b] = track.resolved_lanes();
        for e in a.iter().chain(&b) {
            let Some(orig) = track.clips.iter().find(|c| c.id == e.id) else { continue };
            if let Some(n) = need_of(project, orig, e)
                && !out.contains(&n)
            {
                out.push(n);
            }
        }
    }
    out
}

/// The render one clip needs (for status display).
pub fn clip_need(project: &Project, id: ClipId) -> Option<Need> {
    let (track, orig) = project.clip(id)?;
    let [a, b] = track.resolved_lanes();
    let e = a.iter().chain(&b).find(|c| c.id == id)?;
    need_of(project, orig, e)
}

/// The project as the playback workers and export see it: each reversed clip
/// with a ready render becomes a forward clip of the render (same speed,
/// keep-pitch, fades, crop, transitions...). Clips without one stay reversed.
/// Unchanged (the same `Arc`) when nothing is reversed.
pub fn rewrite(project: Arc<Project>, ready: &[Ready]) -> Arc<Project> {
    if !project.tracks.iter().any(|t| t.clips.iter().any(|c| c.reverse)) {
        return project;
    }
    let mut p = (*project).clone();
    let mut added: Vec<Source> = vec![];
    for track in &mut p.tracks {
        if !track.clips.iter().any(|c| c.reverse) {
            continue;
        }
        let [a, b] = project.track(track.id).map(|t| t.resolved_lanes()).unwrap_or_default();
        for c in &mut track.clips {
            let Some(e) = a.iter().chain(&b).find(|e| e.id == c.id) else { continue };
            let Some(need) = need_of(&project, c, e) else { continue };
            let Some(r) = ready.iter().filter(|r| r.need.covers(&need)).min_by_key(|r| r.need.hi - r.need.lo) else {
                continue;
            };
            let Some(orig) = project.source(c.source) else { continue };
            if !added.iter().any(|s| s.id == r.id) {
                added.push(synthetic(orig, r));
            }
            // Time `r` in the render is source time `hi - r`; the clip's
            // first picture is the one just under the top of its range.
            c.source_in = r.need.hi - c.source_end();
            c.source = r.id;
            c.stream = if r.need.part == Part::Video { StreamRef::Video } else { StreamRef::Audio(0) };
            c.reverse = false;
        }
    }
    p.sources.extend(added);
    Arc::new(p)
}

/// The synthetic source a render plays as.
fn synthetic(orig: &Source, r: &Ready) -> Source {
    let name = format!("{} (reversed)", orig.name);
    let duration = r.need.hi - r.need.lo;
    match r.need.part {
        Part::Video => {
            let v = orig.video.as_ref();
            Source {
                id: r.id,
                path: r.path.clone(),
                name,
                duration,
                video: Some(SourceVideo {
                    width: r.width,
                    height: r.height,
                    frame_rate: v.map_or(Rational::new(60, 1), |v| v.frame_rate),
                    codec: "h264".into(),
                    bit_rate: r.bit_rate,
                    kind: VideoKind::Video,
                }),
                audio: vec![],
                fingerprint: None,
            }
        }
        Part::Audio(i) => {
            let a = orig.audio.iter().find(|a| a.stream == i);
            Source {
                id: r.id,
                path: r.path.clone(),
                name,
                duration,
                video: None,
                audio: vec![SourceAudio {
                    stream: 0,
                    channels: a.map_or(2, |a| a.channels),
                    sample_rate: a.map_or(48_000, |a| a.sample_rate),
                    title: a.and_then(|a| a.title.clone()),
                }],
                fingerprint: None,
            }
        }
    }
}

/// What the render of a range is doing.
#[derive(Clone, Debug, PartialEq)]
pub enum ReverseStatus {
    Queued,
    /// Progress 0..=1.
    Building(f32),
    Ready,
    Failed(String),
}

struct Job {
    need: Need,
    source: Source,
}

#[derive(Default)]
struct Shared {
    ready: Vec<Ready>,
    queue: Vec<Job>,
    building: Option<(Need, f32)>,
    failed: HashMap<Need, String>,
    /// What the last request asked for.
    wanted: Vec<Need>,
}

/// Owns the render worker thread.
pub struct ReverseManager {
    shared: Arc<Mutex<Shared>>,
    wake: crossbeam_channel::Sender<()>,
    cancel: Arc<AtomicBool>,
    abort_current: Arc<AtomicBool>,
    changes: Arc<AtomicU64>,
    cache_dir: PathBuf,
    /// Size limit of the cache in bytes (Preferences > Storage).
    limit: Arc<AtomicU64>,
}

impl ReverseManager {
    /// `notify` is called (from the worker) whenever a status changes.
    pub fn new(notify: impl Fn() + Send + 'static) -> Self {
        let cache_dir = cache_dir();
        remove_partials(&cache_dir);
        // No limit until the owner sets one (`set_cache_limit`), see `ProxyManager`.
        let limit = Arc::new(AtomicU64::new(u64::MAX));
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (wake, rx) = crossbeam_channel::unbounded::<()>();
        let cancel = Arc::new(AtomicBool::new(false));
        let abort_current = Arc::new(AtomicBool::new(false));
        let changes = Arc::new(AtomicU64::new(0));
        let (s, c, a, ch, d, l) =
            (shared.clone(), cancel.clone(), abort_current.clone(), changes.clone(), cache_dir.clone(), limit.clone());
        void_media::guard::spawn("reverse", "the reversed clip renderer", move || {
            worker(s, rx, c, a, ch, d, l, notify)
        })
        .expect("spawn reverse thread");
        Self { shared, wake, cancel, abort_current, changes, cache_dir, limit }
    }

    /// Set the cache size limit (bytes): the least recently used renders go
    /// (on the worker) until the cache fits, never the open project's ones or
    /// any an export is reading (audit bug 4).
    pub fn set_cache_limit(&self, bytes: u64) {
        self.limit.store(bytes, Ordering::Relaxed);
        let _ = self.wake.send(());
    }

    /// Make sure everything `project` needs gets rendered: reuse renders on
    /// disk, queue the rest, forget requests nothing wants any more.
    pub fn request(&self, project: &Project) {
        let needs = needs(project);
        let mut sh = self.shared.lock();
        let mut changed = sh.wanted != needs;
        sh.wanted = needs.clone();
        for need in &needs {
            if sh.ready.iter().any(|r| r.need.covers(need))
                || sh.queue.iter().any(|j| j.need.covers(need))
                || sh.building.as_ref().is_some_and(|(b, _)| b.covers(need))
                || sh.failed.contains_key(need)
            {
                continue;
            }
            let Some(source) = project.source(need.source) else { continue };
            match find_cached(&self.cache_dir, source, need) {
                Some(r) => {
                    sh.ready.push(r);
                    changed = true;
                }
                None => {
                    sh.queue.push(Job { need: need.clone(), source: source.clone() });
                    changed = true;
                }
            }
        }
        let before = sh.queue.len();
        sh.queue.retain(|j| needs.contains(&j.need));
        changed |= sh.queue.len() != before;
        if sh.building.as_ref().is_some_and(|(b, _)| !needs.iter().any(|n| b.covers(n))) {
            self.abort_current.store(true, Ordering::Relaxed);
        }
        sh.failed.retain(|n, _| needs.contains(n));
        drop(sh);
        if changed {
            self.changes.fetch_add(1, Ordering::Relaxed);
            let _ = self.wake.send(());
        }
    }

    /// Forget every request (a different project was opened). Renders stay on disk.
    pub fn reset(&self) {
        let mut sh = self.shared.lock();
        sh.queue.clear();
        sh.ready.clear();
        sh.failed.clear();
        sh.wanted.clear();
        drop(sh);
        self.abort_current.store(true, Ordering::Relaxed);
        self.changes.fetch_add(1, Ordering::Relaxed);
    }

    /// Try the renders that failed again.
    pub fn retry(&self) {
        self.shared.lock().failed.clear();
        self.changes.fetch_add(1, Ordering::Relaxed);
    }

    /// Finished renders, for the player.
    pub fn ready(&self) -> Vec<Ready> {
        self.shared.lock().ready.clone()
    }

    /// State of the render a range needs.
    pub fn status(&self, need: &Need) -> ReverseStatus {
        let sh = self.shared.lock();
        if sh.ready.iter().any(|r| r.need.covers(need)) {
            ReverseStatus::Ready
        } else if let Some(e) = sh.failed.get(need) {
            ReverseStatus::Failed(e.clone())
        } else if let Some((b, p)) = &sh.building
            && b.covers(need)
        {
            ReverseStatus::Building(*p)
        } else {
            ReverseStatus::Queued
        }
    }

    /// Changes counter (compare with a previous value to detect updates).
    pub fn changes(&self) -> u64 {
        self.changes.load(Ordering::Relaxed)
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }
}

impl Drop for ReverseManager {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.abort_current.store(true, Ordering::Relaxed);
        let _ = self.wake.send(());
    }
}

/// `~/.cache/void-editor/reverse`.
pub fn cache_dir() -> PathBuf {
    void_media::paths::cache().unwrap_or_else(|| std::env::temp_dir().join("void-editor")).join("reverse")
}

/// Render everything `project` needs and doesn't have yet, on this thread
/// (export waits for its renders). `progress` gets 0..=1 over the whole set.
/// Returns every render the project can use.
pub fn render_all(project: &Project, stop: &dyn Fn() -> bool, progress: &dyn Fn(f32)) -> Result<Vec<Ready>> {
    render_all_in(&cache_dir(), project, stop, progress)
}

/// [`render_all`] for an export: every render it returns is also held in
/// use ([`crate::disk_cache::hold`]) until the holds are dropped, so clearing
/// the cache or evicting can't delete them while the export reads them
/// (audit bug 5). Each one is held as soon as it is found or made.
pub fn render_all_held(
    project: &Project,
    stop: &dyn Fn() -> bool,
    progress: &dyn Fn(f32),
) -> Result<(Vec<Ready>, Vec<crate::disk_cache::InUse>)> {
    let mut holds = vec![];
    let ready = render_all_into(&cache_dir(), project, stop, progress, &mut holds)?;
    Ok((ready, holds))
}

/// [`render_all`] with the renders kept in `dir`.
pub fn render_all_in(
    dir: &Path,
    project: &Project,
    stop: &dyn Fn() -> bool,
    progress: &dyn Fn(f32),
) -> Result<Vec<Ready>> {
    render_all_into(dir, project, stop, progress, &mut vec![])
}

fn render_all_into(
    dir: &Path,
    project: &Project,
    stop: &dyn Fn() -> bool,
    progress: &dyn Fn(f32),
    holds: &mut Vec<crate::disk_cache::InUse>,
) -> Result<Vec<Ready>> {
    let dir = dir.to_path_buf();
    std::fs::create_dir_all(&dir)?;
    let needs = needs(project);
    let mut ready: Vec<Ready> = vec![];
    let total = needs.len().max(1) as f32;
    for (i, need) in needs.iter().enumerate() {
        if ready.iter().any(|r| r.need.covers(need)) {
            continue;
        }
        let source = project.source(need.source).context("source of a reversed clip is gone")?;
        let r = match find_cached(&dir, source, need) {
            Some(r) => r,
            None => {
                let path = build(source, need, &dir, stop, &|p| progress((i as f32 + p) / total))?;
                Ready::new(need.clone(), path)
            }
        };
        holds.push(crate::disk_cache::hold(&r.path));
        ready.push(r);
        progress((i + 1) as f32 / total);
    }
    Ok(ready)
}

#[allow(clippy::too_many_arguments)]
fn worker(
    shared: Arc<Mutex<Shared>>,
    wake: crossbeam_channel::Receiver<()>,
    cancel: Arc<AtomicBool>,
    abort_current: Arc<AtomicBool>,
    changes: Arc<AtomicU64>,
    dir: PathBuf,
    limit: Arc<AtomicU64>,
    notify: impl Fn(),
) {
    let bump = || {
        changes.fetch_add(1, Ordering::Relaxed);
        notify();
    };
    // Keep the cache under its limit (at start, after each render, and when
    // the limit changes: every wake-up). The open project's renders stay.
    let fit = || {
        let keep: Vec<PathBuf> = shared.lock().ready.iter().map(|r| r.path.clone()).collect();
        crate::disk_cache::prune(&dir, limit.load(Ordering::Relaxed), &|p| keep.iter().any(|k| k == p));
    };
    loop {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        fit();
        let job = {
            let mut sh = shared.lock();
            // Whatever the playhead is likely to need first isn't known here;
            // shortest first gets small clips playing soonest.
            let best = sh.queue.iter().enumerate().min_by_key(|(_, j)| j.need.hi - j.need.lo).map(|(i, _)| i);
            let job = best.map(|i| sh.queue.remove(i));
            if let Some(j) = &job {
                sh.building = Some((j.need.clone(), 0.0));
            }
            job
        };
        let Some(job) = job else {
            if wake.recv().is_err() {
                return;
            }
            continue;
        };
        bump();
        abort_current.store(false, Ordering::Relaxed);
        let started = std::time::Instant::now();
        let stop = || cancel.load(Ordering::Relaxed) || abort_current.load(Ordering::Relaxed);
        let result = build(&job.source, &job.need, &dir, &stop, &|p| {
            if let Some((_, cur)) = shared.lock().building.as_mut() {
                *cur = p;
            }
            bump();
        });
        let mut sh = shared.lock();
        sh.building = None;
        let wanted = sh.wanted.iter().any(|n| job.need.covers(n));
        match result {
            Ok(path) if wanted => {
                log::info!(
                    "reversed {:?} of {} ({:.1} s) ready in {:.1}s",
                    job.need.part,
                    job.source.name,
                    (job.need.hi - job.need.lo).as_seconds(),
                    started.elapsed().as_secs_f64()
                );
                sh.ready.push(Ready::new(job.need, path));
            }
            // No longer wanted: the file stays in the cache for later.
            Ok(_) => {}
            Err(e) if wanted && !stop() => {
                log::error!("reverse render of {}: {e:#}", job.source.name);
                sh.failed.insert(job.need, format!("{e:#}"));
            }
            Err(_) => {}
        }
        drop(sh);
        bump();
    }
}

// ---- cache --------------------------------------------------------------

/// `<stem>-<hash>-` for a source's stream: the prefix of its renders.
fn file_prefix(src: &Source, part: Part) -> Result<String> {
    let tag: Vec<u8> = match part {
        Part::Video => vec![0],
        Part::Audio(i) => [&[1u8][..], &(i as u32).to_le_bytes()].concat(),
    };
    let extra: [&[u8]; 3] = [&REVERSE_VERSION.to_le_bytes(), &tag, &RENDER_QP.to_le_bytes()];
    let (stem, hash) = cache_key(&src.path, &extra)?;
    Ok(format!("{stem}-{hash:016x}-"))
}

fn extension(part: Part) -> &'static str {
    match part {
        Part::Video => "mp4",
        Part::Audio(_) => "flac",
    }
}

fn render_path(dir: &Path, src: &Source, need: &Need) -> Result<PathBuf> {
    Ok(dir.join(format!("{}{}-{}.{}", file_prefix(src, need.part)?, need.lo.0, need.hi.0, extension(need.part))))
}

/// The smallest finished render on disk that covers `need`.
fn find_cached(dir: &Path, src: &Source, need: &Need) -> Option<Ready> {
    let prefix = file_prefix(src, need.part).ok()?;
    let ext = format!(".{}", extension(need.part));
    let best = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let range = name.strip_prefix(&prefix)?.strip_suffix(&ext)?;
            let (lo, hi) = range.split_once('-')?;
            let (lo, hi) = (Time(lo.parse().ok()?), Time(hi.parse().ok()?));
            (lo <= need.lo && need.hi <= hi).then(|| (hi - lo, e.path(), Need { lo, hi, ..need.clone() }))
        })
        .min_by_key(|(len, ..)| *len)?;
    let (_, path, found) = best;
    // Recently used renders are the last to go when the cache is pruned.
    crate::disk_cache::touch(&path);
    Some(Ready::new(found, path))
}

fn remove_partials(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().contains(".partial") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

// ---- building -------------------------------------------------------------

/// Render `need` into the cache; returns the finished file.
fn build(src: &Source, need: &Need, dir: &Path, stop: &dyn Fn() -> bool, progress: &dyn Fn(f32)) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let final_path = render_path(dir, src, need)?;
    let partial = final_path.with_extension(format!("partial.{}", extension(need.part)));
    // A panic (audit bug 3) fails this render only: the worker goes on with
    // the next one, an export reports it.
    let result = void_media::guard::catch("a reversed clip render", || match need.part {
        Part::Video => build_video(src, need, &partial, stop, progress),
        Part::Audio(stream) => build_audio(src, need, stream, &partial, stop),
    })
    .unwrap_or_else(|e| Err(e.into()));
    if let Err(e) = result {
        let _ = std::fs::remove_file(&partial);
        crate::proxy::remove_build_leftovers(&final_path);
        return Err(e);
    }
    std::fs::rename(&partial, &final_path)?;
    progress(1.0);
    Ok(final_path)
}

/// Size of the render: the source's, shrunk to at most [`MAX_LONG_SIDE`].
pub fn render_size(w: u32, h: u32) -> (u32, u32) {
    let even = |x: f64| ((x / 2.0).round() as u32 * 2).max(2);
    let long = w.max(h);
    if long <= MAX_LONG_SIDE {
        return (w & !1, h & !1);
    }
    let k = MAX_LONG_SIDE as f64 / long as f64;
    (even(w as f64 * k), even(h as f64 * k))
}

fn base_command() -> Command {
    // Low CPU and idle I/O priority: playback always wins.
    let mut cmd = background_command(void_media::tools::ffmpeg());
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"]);
    cmd
}

fn build_audio(src: &Source, need: &Need, stream: usize, out: &Path, stop: &dyn Fn() -> bool) -> Result<()> {
    let len = (need.hi - need.lo).as_seconds();
    let mut cmd = base_command();
    // Sound that starts late in its file is late in the range too: silence up to it.
    let (from, lead) = match void_media::audio::late_start(&src.path, stream) {
        Some(zero) => (need.lo.as_seconds() + zero, "aresample=async=1:first_pts=0,"),
        None => (need.lo.as_seconds(), ""),
    };
    cmd.args(["-ss", &format!("{from:.6}"), "-t", &format!("{len:.6}"), "-i"]).arg(&src.path);
    // Padded to the exact length first: reversed, the padding is the start,
    // so time r in the render is source time hi - r even when the stream ends early.
    cmd.args(["-map", &format!("0:{stream}"), "-vn", "-sn", "-dn"]);
    cmd.args(["-af", &format!("{lead}apad=whole_dur={len:.6},atrim=end={len:.6},areverse")]);
    cmd.args(["-c:a", "flac", "-sample_fmt", "s32"]).arg(out);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = spawn_tied(&mut cmd).context("starting ffmpeg (is it installed?)")?;
    let stderr = child.stderr.take().unwrap();
    let log = std::thread::spawn(move || BufReader::new(stderr).lines().map_while(Result::ok).collect::<Vec<_>>());
    let status = loop {
        if stop() {
            let _ = child.kill();
            let _ = child.wait();
            bail!("cancelled");
        }
        if let Some(s) = child.try_wait()? {
            break s;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let lines = log.join().unwrap_or_default();
    if !status.success() {
        bail!("ffmpeg failed to reverse the audio: {}", lines.join(" | "));
    }
    Ok(())
}

/// One reversed piece of the video: frames `bottom..top` (frame indices),
/// then `pad` copies of frame `top - 1` in front of them (the reversed
/// piece's first picture held: the part of the range past the video's end).
struct Segment {
    bottom: i64,
    top: i64,
    pad: i64,
    out: PathBuf,
}

impl Segment {
    /// Frames in the reversed piece.
    fn frames(&self) -> i64 {
        self.top - self.bottom + self.pad
    }
}

/// How many frames the video stream really has on the `fps` grid, counted
/// from its first frame; `None` when that can't be told. The source's
/// duration is the container's, which is the *longest* stream's: an OBS
/// recording's audio often runs a few milliseconds past its last picture,
/// and at 120 fps that is often a whole frame more than the video holds
/// (`120fps blur test.mp4`: 3008 frames, container 25.077 s = 3009 frames).
fn video_frames(
    path: &Path,
    stream: Option<&void_media::VideoStreamInfo>,
    fps: Rational,
    variable: bool,
) -> Option<i64> {
    // A variable-rate source is resampled onto the grid up to its end.
    if variable {
        let secs = stream?.duration?;
        return Some((secs * fps.as_f64()).round() as i64);
    }
    // A constant-rate one has one frame per grid step: its count is exact.
    void_media::count_video_frames(path).ok().flatten().map(|n| n as i64)
}

/// The pieces that make `lo..hi` (frame indices) reversed, from the top of
/// the range down, at most `seg_frames` each. Frames from `real_end` on don't
/// exist in the file: playback and export hold the last real frame there
/// (the decoder has nothing more), so the top piece repeats it instead, and
/// the render keeps exactly `hi - lo` frames (time `r` in it stays source
/// time `hi - r`).
fn plan_segments(lo: i64, hi: i64, real_end: Option<i64>, seg_frames: i64) -> Vec<(i64, i64, i64)> {
    let (dlo, dhi) = match real_end {
        Some(end) if end < hi && end > lo => (lo, end),
        // Wholly past the end: the last real frame, held for the whole range.
        Some(end) if end < hi && end > 0 => (end - 1, end),
        _ => (lo, hi),
    };
    let mut out = vec![];
    let mut top = dhi;
    while top > dlo {
        let bottom = (top - seg_frames).max(dlo);
        out.push((bottom, top, 0));
        top = bottom;
    }
    if let Some(first) = out.first_mut() {
        first.2 = (hi - lo) - (dhi - dlo);
    }
    out
}

fn build_video(
    src: &Source,
    need: &Need,
    partial: &Path,
    stop: &dyn Fn() -> bool,
    progress: &dyn Fn(f32),
) -> Result<()> {
    let v = src.video.as_ref().context("no video stream")?;
    let fps = v.frame_rate;
    let (lo, hi) = (need.lo.to_frame(fps), need.hi.to_frame(fps));
    let frames = hi - lo;
    let info = void_media::probe(&src.path)?;
    let tags = info.video_streams().next().map(|s| s.color.clone()).unwrap_or_default();
    // Where frame 0 sits on the `ffmpeg` program's clock (audit of the
    // Windows report "3008 frames, expected 3009").
    let offset = info.video_streams().next().map_or(0.0, |s| s.start_offset);
    // A variable-rate source's frames aren't on the `fps` grid; its pieces
    // are resampled onto it so each holds exactly its frames (audit bug 10).
    let variable = void_media::measure_timing(&src.path).ok().flatten().is_some_and(|t| t.variable);
    let (w, h) = render_size(v.width, v.height);

    // Segments from the top of the range down: their reversed pieces
    // concatenated in this order are the whole range reversed.
    let seg_frames = (SEGMENT_BYTES / (v.width as u64 * v.height as u64 * 3 / 2).max(1)).clamp(24, 240) as i64;
    let real_end = video_frames(&src.path, info.video_streams().next(), fps, variable);
    if real_end.is_some_and(|e| e < hi) {
        log::info!(
            "reverse {}: frames {lo}..{hi} wanted, the video has {} (the container runs on past it); holding the last one",
            src.name,
            real_end.unwrap_or(0)
        );
    }
    let segments: Vec<Segment> = plan_segments(lo, hi, real_end, seg_frames)
        .into_iter()
        .enumerate()
        .map(|(i, (bottom, top, pad))| Segment { bottom, top, pad, out: partial.with_extension(format!("seg{i}.mp4")) })
        .collect();
    if segments.is_empty() {
        bail!("{} has no video frames to reverse", src.name);
    }
    let cleanup = |segments: &[Segment]| segments.iter().for_each(|s| drop(std::fs::remove_file(&s.out)));

    let hw_decode = if v.codec == "h264" { Backend::Software } else { hw::cli_decode_backend() };
    let encode = hw::intra_encoder().unwrap_or(Backend::Software);
    let mut running: Vec<(usize, Child, bool)> = vec![];
    let mut next = 0;
    let mut done = 0;
    let mut short: Vec<String> = vec![];
    let outcome: Result<()> = (|| {
        while done < segments.len() {
            if stop() {
                bail!("cancelled");
            }
            while running.len() < PARALLEL && next < segments.len() {
                let child =
                    spawn_segment(src, &segments[next], fps, (w, h), &tags, (hw_decode, encode), variable, offset)?;
                running.push((next, child, true));
                next += 1;
            }
            let mut i = 0;
            while i < running.len() {
                match running[i].1.try_wait()? {
                    None => i += 1,
                    Some(status) if status.success() => {
                        let (idx, _, _) = running.remove(i);
                        let seg = &segments[idx];
                        let got = void_media::count_video_frames(&seg.out).ok().flatten().unwrap_or(0) as i64;
                        log::debug!("reverse piece {idx}: frames {}..{} + {}, got {got}", seg.bottom, seg.top, seg.pad);
                        if got != seg.frames() {
                            short.push(format!(
                                "piece {idx} (frames {}..{}, {} held) has {got}, expected {}",
                                seg.bottom,
                                seg.top,
                                seg.pad,
                                seg.frames()
                            ));
                        }
                        done += 1;
                    }
                    Some(_) if running[i].2 => {
                        // Failed: this piece again wholly in software (decode
                        // too: the hardware decoder may be what failed).
                        let idx = running[i].0;
                        log::warn!(
                            "reverse segment {idx} failed ({} decode, {} encode); retrying in software",
                            hw_decode.label(),
                            encode.label()
                        );
                        running[i].1 = spawn_segment(
                            src,
                            &segments[idx],
                            fps,
                            (w, h),
                            &tags,
                            (Backend::Software, Backend::Software),
                            variable,
                            offset,
                        )?;
                        running[i].2 = false;
                        i += 1;
                    }
                    Some(_) => bail!("ffmpeg failed to reverse {}", src.name),
                }
            }
            progress(done as f32 / segments.len() as f32 * 0.95);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if !short.is_empty() {
            bail!("reversed render of {} is missing frames: {}", src.name, short.join("; "));
        }
        Ok(())
    })();
    if let Err(e) = outcome {
        for (_, c, _) in &mut running {
            let _ = c.kill();
            let _ = c.wait();
        }
        cleanup(&segments);
        return Err(e);
    }

    // Glue the pieces: all-intra, so a stream copy is exact.
    let list = partial.with_extension("txt");
    let body: String =
        segments.iter().map(|s| format!("file '{}'\n", s.out.display().to_string().replace('\'', "'\\''"))).collect();
    std::fs::write(&list, body)?;
    let status = void_media::process::command(void_media::tools::ffmpeg())
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&list)
        .args(["-c", "copy", "-movflags", "+faststart", "-f", "mp4"])
        .arg(partial)
        .status()
        .context("running ffmpeg concat")?;
    let _ = std::fs::remove_file(&list);
    cleanup(&segments);
    if !status.success() {
        bail!("joining the reversed pieces failed");
    }
    let got = void_media::probe(partial)?.video_streams().next().map_or(0, |s| s.frame_count);
    if got != frames {
        bail!("reversed render has {got} frames, expected {frames}");
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn spawn_segment(
    src: &Source,
    seg: &Segment,
    fps: Rational,
    (w, h): (u32, u32),
    tags: &void_media::ColorTags,
    (decode, encode): (Backend, Backend),
    variable: bool,
    offset: f64,
) -> Result<Child> {
    let mut cmd = segment_command_with(src, seg, fps, (w, h), tags, (decode, encode), variable, offset)?;
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = spawn_tied(&mut cmd).context("starting ffmpeg (is it installed?)")?;
    let stderr = child.stderr.take().unwrap();
    let _ = void_media::guard::spawn("reverse-log", "an ffmpeg log reader", move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            log::warn!("ffmpeg: {line}");
        }
    });
    Ok(child)
}

/// The `ffmpeg` command for one reversed piece: decode with `decode` (frames
/// always come back to system memory for `reverse`), encode all-intra H.264
/// with `encode` (software: x264).
#[cfg(test)]
fn segment_command(
    src: &Source,
    seg: &Segment,
    fps: Rational,
    (w, h): (u32, u32),
    tags: &void_media::ColorTags,
    decode: Backend,
    encode: Backend,
) -> Result<Command> {
    segment_command_with(src, seg, fps, (w, h), tags, (decode, encode), false, 0.0)
}

/// [`segment_command`] for a source with a `variable` frame rate too: its
/// frames are first resampled onto the `fps` grid (from the seek point, which
/// is on the grid), so `trim` picks exactly `bottom..top` there as well.
/// `offset`: seconds from the container's start to the video's first frame
/// ([`void_media::VideoStreamInfo::start_offset`]); frame `n` sits at
/// `n / fps + offset` on the `ffmpeg` program's clock.
#[allow(clippy::too_many_arguments)]
fn segment_command_with(
    src: &Source,
    seg: &Segment,
    fps: Rational,
    (w, h): (u32, u32),
    tags: &void_media::ColorTags,
    (decode, encode): (Backend, Backend),
    variable: bool,
    offset: f64,
) -> Result<Command> {
    let v = src.video.as_ref().context("no video stream")?;
    let d = Time::from_frame(1, fps);
    // Seek a few frames early (that seek may be off by a frame at a tie: a
    // stream's time base is often exactly one frame), then let `trim` pick
    // exactly the frames bottom..top. `trim` rounds its limits to the nearest
    // tick of the stream's time base, so they sit a quarter of a frame before
    // the first wanted frame and the first unwanted one: far from a tie
    // whatever the time base. It sees times relative to the seek point.
    let coarse = (seg.bottom - 4).max(0);
    // The resampling grid of a variable-rate source starts at the seek point,
    // so its frames carry no offset after it.
    let offset = if variable { 0.0 } else { offset };
    let seek = ((Time::from_frame(coarse, fps).as_seconds() + offset) * 1e6).round() / 1e6;
    let margin = d.as_seconds() / 4.0;
    let start = Time::from_frame(seg.bottom, fps).as_seconds() + offset - margin - seek;
    let end = Time::from_frame(seg.top, fps).as_seconds() + offset - margin - seek;
    let len = Time::from_frame(seg.top - coarse + 4, fps);
    let mut cmd = base_command();
    cmd.args(hw::cli_devices(decode, encode));
    if decode == Backend::Software {
        cmd.args(["-threads", "8"]);
    } else {
        // Without an output format, frames are copied back for the filters.
        cmd.args(hw::backend(decode).cli_decode_args(false));
    }
    cmd.args(["-ss", &format!("{seek:.6}"), "-t", &format!("{:.6}", len.as_seconds()), "-i"]);
    cmd.arg(&src.path);
    cmd.args(["-map", "0:v:0", "-an", "-sn", "-dn", "-fps_mode", "passthrough"]);
    let scale = if (w, h) != (v.width, v.height) { format!("scale={w}:{h}:flags=area,") } else { String::new() };
    // Every piece starts at 0 and steps by exactly one frame.
    let pts = format!("setpts=N*{}/({}*TB)", fps.den, fps.num);
    let grid = if variable { format!("fps=fps={}/{}:start_time=0,", fps.num, fps.den) } else { String::new() };
    // Past the video's end the last frame is held (see `plan_segments`): it
    // is the reversed piece's first one.
    let hold = if seg.pad > 0 { format!(",tpad=start={}:start_mode=clone", seg.pad) } else { String::new() };
    let pick = format!("{grid}trim=start={start:.6}:end={end:.6},reverse{hold}");
    let vf = format!("{pick},{pts},{scale}{}", hw::backend(encode).upload_filter());
    cmd.args(["-vf", &vf]);
    if let Some(args) = hw::backend(encode).intra_args(RENDER_QP) {
        cmd.args(args);
    } else {
        cmd.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "16", "-g", "1", "-bf", "0"]);
    }
    for (flag, value) in [
        ("-color_range", tags.range.as_str()),
        ("-colorspace", tags.matrix.as_str()),
        ("-color_primaries", tags.primaries.as_str()),
        ("-color_trc", tags.transfer.as_str()),
        ("-chroma_sample_location", tags.chroma_location.as_str()),
    ] {
        if value != "unknown" && !value.is_empty() {
            cmd.args([flag, value]);
        }
    }
    cmd.arg(&seg.out);
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{TrackKind, TransitionKind};

    fn secs(s: f64) -> Time {
        Time::from_seconds(s)
    }

    fn clip_mut(p: &mut Project, id: void_core::ClipId) -> &mut Clip {
        p.tracks.iter_mut().flat_map(|t| t.clips.iter_mut()).find(|c| c.id == id).unwrap()
    }

    fn project() -> (Project, Vec<void_core::ClipId>) {
        let mut p = Project::default();
        let s = p.add_source(Source {
            id: 0,
            path: "a.mp4".into(),
            name: "a".into(),
            duration: secs(30.0),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: Rational::new(60, 1),
                codec: "h264".into(),
                bit_rate: 0,
                kind: VideoKind::Video,
            }),
            audio: vec![SourceAudio { stream: 1, channels: 2, sample_rate: 48000, title: None }],
            fingerprint: None,
        });
        let mut v = vec![];
        for i in 0..2 {
            let ids = p.place_source(s, secs(10.0 * i as f64));
            for &id in &ids {
                clip_mut(&mut p, id).duration = secs(10.0);
            }
            v.push(ids[0]);
        }
        (p, v)
    }

    /// VAAPI and software pieces are the commands the engine ran before the
    /// backend layer, written out from that code.
    #[test]
    fn a_variable_rate_source_is_resampled_onto_the_grid_first() {
        let (p, _) = project();
        let seg = Segment { bottom: 100, top: 160, pad: 0, out: "o.mp4".into() };
        let tags = void_media::ColorTags::default();
        let fps = Rational::new(30000, 1001);
        let args = |variable| {
            let c = segment_command_with(
                &p.sources[0],
                &seg,
                fps,
                (1920, 1080),
                &tags,
                (Backend::Software, Backend::Software),
                variable,
                0.0,
            )
            .unwrap();
            c.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ")
        };
        assert!(args(true).contains("-vf fps=fps=30000/1001:start_time=0,trim=start="), "{}", args(true));
        assert!(!args(false).contains("fps=fps"));
    }

    /// Linux command lines (`nice`/`ionice`, VAAPI render node), pinned byte for byte.
    #[cfg(target_os = "linux")]
    #[test]
    fn segment_commands_per_backend() {
        let (p, _) = project();
        let src = &p.sources[0];
        let tags = void_media::ColorTags {
            matrix: "bt709".into(),
            range: "tv".into(),
            transfer: "bt709".into(),
            primaries: "bt709".into(),
            chroma_location: "left".into(),
        };
        let seg = Segment { bottom: 100, top: 160, pad: 0, out: "o.mp4".into() };
        let fps = Rational::new(60, 1);
        let cmd = |d, e| {
            let c = segment_command(src, &seg, fps, (1920, 1080), &tags, d, e).unwrap();
            c.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ")
        };
        let node = hw::render_node();
        let head = "-n 15 ionice -c 3 ffmpeg -nostdin -hide_banner -loglevel error -y";
        let dev = format!("-init_hw_device vaapi=va:{node} -filter_hw_device va");
        let input = "-ss 1.600000 -t 1.133333 -i a.mp4 -map 0:v:0 -an -sn -dn -fps_mode passthrough";
        let pick = "trim=start=0.062500:end=1.062500,reverse,setpts=N*1/(60*TB)";
        let tail = "-color_range tv -colorspace bt709 -color_primaries bt709 -color_trc bt709 -chroma_sample_location left o.mp4";
        use Backend::*;
        assert_eq!(
            cmd(Vaapi, Vaapi),
            format!(
                "{head} {dev} -hwaccel vaapi -hwaccel_device va {input} -vf {pick},format=nv12,hwupload \
                 -c:v h264_vaapi -rc_mode CQP -qp 26 -g 1 -bf 0 {tail}"
            )
        );
        assert_eq!(
            cmd(Software, Software),
            format!(
                "{head} -threads 8 {input} -vf {pick},format=yuv420p -c:v libx264 -preset veryfast -crf 16 -g 1 -bf 0 {tail}"
            )
        );
        assert_eq!(
            cmd(Nvidia, Nvidia),
            format!(
                "{head} -hwaccel cuda {input} -vf {pick},format=nv12 \
                 -c:v h264_nvenc -preset p4 -rc constqp -qp 26 -g 1 -bf 0 {tail}"
            )
        );
    }

    #[test]
    fn a_reversed_ramp_needs_one_render_and_plays_as_one_stretch() {
        let (mut p, v) = project();
        assert!(p.set_reverse(&[v[0]], true));
        let params = void_core::RampParams::preset(void_core::RampPreset::SlowDip);
        let id = p.add_ramp(v[0], params, secs(5.0), Time::ZERO, secs(10.0)).unwrap();
        let ns = needs(&p);
        assert_eq!(ns.len(), 2, "one render per stream for all the pieces: {ns:?}");
        // With the renders ready, the pieces are forward clips of one
        // render, still one continuous stretch (the engine plays through).
        let ready: Vec<Ready> = ns
            .iter()
            .enumerate()
            .map(|(i, n)| Ready {
                need: n.clone(),
                path: format!("r{i}").into(),
                id: SYNTH_BASE | i as u32,
                width: 0,
                height: 0,
                bit_rate: 0,
            })
            .collect();
        let r = rewrite(Arc::new(p.clone()), &ready);
        for (_, pieces) in r.ramp_pieces(id) {
            assert!(pieces.iter().all(|c| !c.reverse && is_synthetic(c.source)));
            assert!(pieces.windows(2).all(|w| Project::continues(w[0], w[1])));
        }
    }

    fn fake_ready(need: &Need) -> Ready {
        let path = PathBuf::from(format!("/render-{}-{}", need.lo.0, need.hi.0));
        let mut r = Ready::new(need.clone(), path);
        r.width = 1920;
        r.height = 1080;
        r
    }

    #[test]
    fn needs_cover_the_used_range_only() {
        let (mut p, v) = project();
        assert!(needs(&p).is_empty(), "nothing is reversed");
        p.trim(v[0], void_core::Edge::Start, secs(2.0), false);
        p.set_reverse(&v[..1], true);
        let n = needs(&p);
        // One video and one audio range; the clip uses source 2..10 s.
        assert_eq!(n.len(), 2);
        let video = n.iter().find(|n| n.part == Part::Video).unwrap();
        assert_eq!((video.lo, video.hi), (secs(2.0), secs(10.0)));
        assert!(n.iter().any(|n| n.part == Part::Audio(1)));
        // The range follows trims: a reversed clip's tail is the bottom of its range.
        p.trim(v[0], void_core::Edge::End, secs(6.0), false);
        let n = needs(&p);
        let video = n.iter().find(|n| n.part == Part::Video).unwrap();
        assert_eq!((video.lo, video.hi), (secs(6.0), secs(10.0)));
    }

    #[test]
    fn video_ranges_are_whole_frames_inside_the_file() {
        let (mut p, v) = project();
        p.set_reverse(&v[1..], true);
        let c = p.clip(v[1]).unwrap().1.clone();
        clip_mut(&mut p, c.id).source_in = secs(20.0) + Time(1); // starts 1 flick into a frame
        clip_mut(&mut p, c.id).duration = secs(10.0);
        let n = needs(&p);
        let video = n.iter().find(|n| n.part == Part::Video).unwrap();
        let fps = Rational::new(60, 1);
        assert_eq!(video.lo, Time::from_frame(video.lo.to_frame(fps), fps));
        assert_eq!(video.hi, Time::from_frame(video.hi.to_frame(fps), fps));
        assert!(video.lo <= secs(20.0) + Time(1) && video.hi <= secs(30.0));
    }

    #[test]
    fn a_duration_rounded_down_to_the_microsecond_keeps_the_last_frame() {
        // 301 frames at 30 fps end at 10.0333... s; the container says
        // 10.033333 s (whole microseconds), a hair under: frame 300 is whole.
        let (p, _) = project();
        let mut src = p.sources[0].clone();
        let fps = Rational::new(30, 1);
        src.video.as_mut().unwrap().frame_rate = fps;
        src.duration = secs(10.033333);
        let n = aligned(&src, Part::Video, Time::ZERO, src.duration).unwrap();
        assert_eq!(n.hi, Time::from_frame(301, fps));
        // A genuinely partial last frame is still left out.
        src.duration = secs(10.03);
        let n = aligned(&src, Part::Video, Time::ZERO, src.duration).unwrap();
        assert_eq!(n.hi, Time::from_frame(300, fps));
    }

    #[test]
    fn pieces_past_the_videos_end_hold_its_last_frame() {
        // The range ends where the video does: no padding.
        assert_eq!(plan_segments(0, 300, Some(300), 121), vec![(179, 300, 0), (58, 179, 0), (0, 58, 0)]);
        // `120fps blur test.mp4`: 3008 frames, the container says 3009. The
        // top piece holds frame 3007 once more; the pieces still add up.
        let p = plan_segments(0, 3009, Some(3008), 121);
        assert_eq!(p[0], (2887, 3008, 1));
        assert_eq!(p.last().unwrap().0, 0);
        assert_eq!(p.iter().map(|(b, t, pad)| t - b + pad).sum::<i64>(), 3009);
        // A range wholly past the end is the last frame, held throughout.
        assert_eq!(plan_segments(3010, 3020, Some(3008), 121), vec![(3007, 3008, 9)]);
        // Unknown length: as asked.
        assert_eq!(plan_segments(10, 20, None, 121), vec![(10, 20, 0)]);
        // Mid-file ranges are untouched.
        assert_eq!(plan_segments(10, 20, Some(3008), 121), vec![(10, 20, 0)]);
    }

    #[test]
    fn a_held_piece_pads_after_reversing() {
        let (p, _) = project();
        let src = &p.sources[0];
        let fps = Rational::new(60, 1);
        let seg = Segment { bottom: 100, top: 160, pad: 2, out: "o.mp4".into() };
        let cmd =
            segment_command(src, &seg, fps, (1920, 1080), &Default::default(), Backend::Software, Backend::Software)
                .unwrap();
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let vf = &args[args.iter().position(|a| a == "-vf").unwrap() + 1];
        assert!(vf.contains(",reverse,tpad=start=2:start_mode=clone,setpts="), "{vf}");
    }

    #[test]
    fn transitions_ask_for_handles() {
        let (mut p, v) = project();
        p.set_reverse(&v[..1], true);
        let alone = needs(&p).into_iter().find(|n| n.part == Part::Video).unwrap();
        assert_eq!((alone.lo, alone.hi), (secs(0.0), secs(10.0)));
        p.add_transition(v[1], TransitionKind::CrossDissolve, secs(2.0), false);
        let with = needs(&p).into_iter().find(|n| n.part == Part::Video).unwrap();
        // The tail plays 1 s further down... which is the file's start here,
        // and the head would play above, but this clip has no incoming transition.
        assert_eq!(with.lo, Time::ZERO);
        assert!(with.hi >= secs(10.0) && with.covers(&alone));
    }

    #[test]
    fn rewrite_turns_ready_clips_into_forward_clips_of_the_render() {
        let (mut p, v) = project();
        p.set_reverse(&v[..1], true);
        p.trim(v[0], void_core::Edge::Start, secs(2.0), false); // starts at 2 s, plays source 0..8 backwards
        let mut want = needs(&p);
        want.sort_by_key(|n| n.part == Part::Video);
        // Render a bigger range than needed (as after a trim): it still serves.
        let video = want.iter().find(|n| n.part == Part::Video).unwrap();
        let big = Need { hi: secs(10.0), ..video.clone() };
        let r = fake_ready(&big);
        let q = rewrite(Arc::new(p.clone()), std::slice::from_ref(&r));
        let c = q.clip(v[0]).unwrap().1;
        assert!(!c.reverse && c.source == r.id && c.stream == StreamRef::Video);
        // The clip's first picture is the top of its range (8 s): 2 s into a
        // render that starts at the 10 s mark.
        assert_eq!(c.source_in, secs(2.0));
        assert_eq!(c.source_time(c.start), secs(2.0));
        assert_eq!(q.source(r.id).unwrap().duration, secs(10.0));
        // Its audio has no render yet: it stays reversed (silent for the mixer).
        let a = q.tracks_of(TrackKind::Audio).next().unwrap().clips[0].clone();
        assert!(a.reverse);
        // Nothing reversed: the very same project comes back.
        let (plain, _) = project();
        let plain = Arc::new(plain);
        assert!(Arc::ptr_eq(&rewrite(plain.clone(), &[r]), &plain));
    }

    #[test]
    fn a_colour_grade_survives_the_reverse_rewrite() {
        let (mut p, v) = project();
        let grade = void_core::ColorGrade { exposure: 0.5, saturation: -0.3, ..Default::default() };
        p.set_color(&v[..1], Some(grade));
        p.set_reverse(&v[..1], true);
        let ready: Vec<Ready> = needs(&p).iter().map(fake_ready).collect();
        let q = rewrite(Arc::new(p), &ready);
        let c = q.clip(v[0]).unwrap().1;
        assert!(!c.reverse && c.color == Some(grade), "the synthetic forward clip keeps its grade");
    }

    #[test]
    fn splits_and_trims_reuse_the_render() {
        let (mut p, v) = project();
        p.set_reverse(&v[..1], true);
        let whole: Vec<Need> = needs(&p);
        let ready: Vec<Ready> = whole.iter().map(fake_ready).collect();
        let right = p.split(&v[..1], secs(4.0));
        p.trim(v[0], void_core::Edge::End, secs(3.0), false);
        let all = needs(&p);
        assert!(!all.is_empty());
        for n in &all {
            assert!(ready.iter().any(|r| r.need.covers(n)), "{n:?} is inside the first render");
        }
        let q = rewrite(Arc::new(p), &ready);
        for id in [v[0], right[0]] {
            assert!(!q.clip(id).unwrap().1.reverse, "both halves play from the render");
        }
    }

    #[test]
    fn render_sizes() {
        assert_eq!(render_size(1920, 1080), (1920, 1080));
        assert_eq!(render_size(1080, 1920), (1080, 1920));
        assert_eq!(render_size(3840, 2160), (1920, 1080));
        assert_eq!(render_size(1281, 721), (1280, 720));
    }

    /// Audit bug 5: renders an export uses are held, so Clear (and eviction)
    /// keep them until the export lets go; then they can be cleared.
    #[test]
    fn renders_an_export_uses_survive_clear_until_released() {
        let dir = std::env::temp_dir().join(format!("void-reverse-held-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (mut p, v) = project();
        // A real file for the source (renders are keyed by its content).
        let src_file = dir.join("src.mp4");
        std::fs::write(&src_file, vec![7u8; 4096]).unwrap();
        p.sources[0].path = src_file.clone();
        assert!(p.set_reverse(&[v[0]], true));
        // Every render is already in the cache: no ffmpeg needed.
        let mut made = vec![];
        for need in needs(&p) {
            let path = render_path(&dir, &p.sources[0], &need).unwrap();
            std::fs::write(&path, b"render").unwrap();
            made.push(path);
        }
        assert!(!made.is_empty());
        let mut holds = vec![];
        let ready = render_all_into(&dir, &p, &|| false, &|_| {}, &mut holds).unwrap();
        assert_eq!(ready.len(), made.len());
        std::fs::remove_file(&src_file).unwrap();
        let swept = crate::disk_cache::clear(&dir, &|_| false).unwrap();
        assert_eq!(swept.kept, made.len());
        assert!(made.iter().all(|m| m.exists()), "held renders are kept");
        let pruned = crate::disk_cache::prune(&dir, 0, &|_| false);
        assert_eq!(pruned.removed, 0, "and never evicted");
        drop(holds);
        crate::disk_cache::clear(&dir, &|_| false).unwrap();
        assert!(made.iter().all(|m| !m.exists()), "released: cleared");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

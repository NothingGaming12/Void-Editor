//! Local usage statistics (Preferences > Statistics).
//!
//! **Only on this computer.** Counts, durations and dates are kept in
//! `statistics.toml` in the data folder; nothing is sent anywhere, nothing
//! goes into bug or crash reports or project files, and no name, path or
//! content is ever stored ([`model`] has no field that could hold one).
//!
//! The editor reports what happened through one call, [`Stats::record`],
//! from one hook per event (edits are mapped from their undo label in
//! [`edit_events`]; undo, redo, exports, captions, projects and imports
//! call it where they finish), and [`Stats::tick`] once per frame for time.
//! Counters live in memory; the file is written at most once a minute when
//! something changed, and at exit, by a writer thread (atomically: a temp
//! file, then a rename). A missing, empty or broken file never stops the
//! editor: it starts fresh (a broken file is kept once as
//! `statistics.broken-<date>.toml`). A file from a newer version is shown but
//! never written over. With tracking off nothing is counted or written.

pub mod model;

use model::{Data, Loaded};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The file's name in the data folder.
pub const FILE: &str = "statistics.toml";
/// At most one write per this many seconds.
pub const FLUSH_SECS: f64 = 60.0;
/// The longest gap between two frames counted as open time (longer ones:
/// the computer slept).
pub const MAX_GAP_SECS: f64 = 120.0;

/// Something worth counting. Never carries a name, path or content.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Split,
    ClipsAdded(u32),
    ClipsDeleted(u32),
    Undo,
    Redo,
    TransitionAdded,
    /// A speed change or a speed ramp.
    SpeedChange,
    ZoomBlock,
    BlurBlock,
    TextClip,
    Marker,
    Export(ExportFacts),
    /// An auto captions run finished, over this many seconds of audio.
    Captions(f64),
    ProjectCreated,
    ProjectOpened,
    /// Media files imported, and their total length in seconds.
    MediaImported(u32, f64),
}

/// A finished export, in numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportFacts {
    /// "MP4 H.264", "Audio only MP3": a fixed label, never a file name.
    pub format: String,
    /// Timeline time exported, seconds.
    pub video_secs: f64,
    /// Size of the file written.
    pub bytes: u64,
    /// How long it took, seconds.
    pub wall_secs: f64,
    /// A vertical 9:16 picture.
    pub vertical: bool,
}

/// The events an edit with this undo label stands for. `clips` is the
/// number of clips before and after it. Labels not listed count nothing
/// (trims, moves, property changes, ...).
pub fn edit_events(label: &str, clips: (usize, usize)) -> Vec<Event> {
    let added = clips.1.saturating_sub(clips.0) as u32;
    let removed = clips.0.saturating_sub(clips.1) as u32;
    match label {
        "Split" => vec![Event::Split],
        "Place clip" | "Append clip" | "Add sound" | "Text to speech" | "Paste" | "Duplicate" if added > 0 => {
            vec![Event::ClipsAdded(added)]
        }
        "Delete" | "Ripple delete" | "Remove media" | "Delete track" if removed > 0 => {
            vec![Event::ClipsDeleted(removed)]
        }
        "Add transition" => vec![Event::TransitionAdded],
        "Speed" | "Speed ramp" | "Edit speed ramp" => vec![Event::SpeedChange],
        "Add zoom" => vec![Event::ZoomBlock],
        "Add blur" => vec![Event::BlurBlock],
        "Add text" => vec![Event::TextClip],
        "Add marker" | "Marker" => vec![Event::Marker],
        _ => vec![],
    }
}

/// A moment: Unix time and the local offset then (tests pass made-up ones).
#[derive(Clone, Copy, Debug)]
pub struct Now {
    pub unix: f64,
    pub offset: i64,
}

impl Now {
    pub fn day(&self) -> i32 {
        model::local_day(self.unix.floor() as i64, self.offset)
    }
}

fn unix_now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Why the file is not written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadOnly {
    /// Benches and screenshots: shown, never written.
    Run,
    /// Written by a newer Void Editor.
    Newer,
}

enum Job {
    Write(Box<Data>),
    Delete,
    Quit,
}

/// The writer thread: writes and deletes the file in order, off the UI thread.
struct Writer {
    tx: crossbeam_channel::Sender<Job>,
    done: crossbeam_channel::Receiver<()>,
}

impl Writer {
    fn start(path: PathBuf) -> Option<Writer> {
        let (tx, rx) = crossbeam_channel::unbounded::<Job>();
        let (done_tx, done) = crossbeam_channel::bounded(1);
        void_media::guard::spawn("stats-writer", "the statistics writer", move || {
            for job in rx {
                match job {
                    Job::Write(data) => {
                        if let Err(e) = write(&path, &data) {
                            log::debug!("statistics: couldn't write {}: {e}", path.display());
                        }
                    }
                    Job::Delete => {
                        let _ = std::fs::remove_file(&path);
                    }
                    Job::Quit => break,
                }
            }
            let _ = done_tx.send(());
        })
        .ok()?;
        Some(Writer { tx, done })
    }
}

/// Write `data` to `path` atomically (a temp file, then a rename).
pub fn write(path: &Path, data: &Data) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    void_core::file::write_atomic(path, model::to_toml(data).as_bytes())
}

/// Read `path`: the data and what to tell the user. A broken file is moved
/// aside once (`statistics.broken-<date>.toml`) and a fresh start made.
pub fn load(path: &Path, today: i32) -> (Data, Option<ReadOnly>, Option<String>) {
    let text = match std::fs::read(path) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(_) => return (Data::default(), None, None),
    };
    match model::parse(&text) {
        Loaded::Fresh => (Data::default(), None, None),
        Loaded::Ok(d) => (d, None, None),
        Loaded::Newer(d) => (
            d,
            Some(ReadOnly::Newer),
            Some("This statistics file is from a newer Void Editor: shown, but not updated.".into()),
        ),
        Loaded::Corrupt(e) => {
            log::warn!("statistics: {} can't be read ({e}); starting fresh", path.display());
            let aside = broken_path(path, today);
            let kept = std::fs::rename(path, &aside).is_ok();
            let note = if kept {
                format!(
                    "The statistics file couldn't be read; it was kept as {} and counting started fresh.",
                    aside.display()
                )
            } else {
                "The statistics file couldn't be read; counting started fresh.".into()
            };
            (Data::default(), None, Some(note))
        }
    }
}

/// `statistics.broken-2026-12-18.toml` next to `path`.
pub fn broken_path(path: &Path, today: i32) -> PathBuf {
    path.with_file_name(format!("statistics.broken-{}.toml", model::date_text(today)))
}

/// The statistics of this run.
pub struct Stats {
    pub data: Data,
    enabled: bool,
    read_only: Option<ReadOnly>,
    path: Option<PathBuf>,
    writer: Option<Writer>,
    dirty: bool,
    last_flush: f64,
    /// This run's open time so far, and when it was last ticked.
    session_secs: f64,
    session_counted: bool,
    last_tick: Option<f64>,
    /// Fractions of a second not yet added to a day.
    open_frac: f64,
    last_active_minute: Option<i64>,
    /// The local offset and when it was looked up (once a minute).
    offset: Option<(f64, i64)>,
    /// A message for the Statistics page (a broken or newer file).
    pub note: Option<String>,
}

impl Stats {
    /// Load from the data folder. `writable` is false for benches and
    /// screenshots (the file is read, never written).
    pub fn open(enabled: bool, writable: bool) -> Self {
        let path = void_media::paths::data().map(|d| d.join(FILE));
        Self::open_at(
            path,
            enabled,
            writable,
            Now { unix: unix_now(), offset: void_media::localtime::offset_at(unix_now() as i64) },
        )
    }

    /// [`Self::open`] with the file at `path` (tests).
    pub fn open_at(path: Option<PathBuf>, enabled: bool, writable: bool, now: Now) -> Self {
        let (data, mut read_only, note) = match &path {
            Some(p) => load(p, now.day()),
            None => (Data::default(), None, None),
        };
        if !writable {
            read_only = Some(ReadOnly::Run);
        }
        let writer = match (&path, &read_only) {
            (Some(p), None) => Writer::start(p.clone()),
            _ => None,
        };
        Self {
            data,
            enabled,
            read_only,
            path,
            writer,
            dirty: false,
            last_flush: now.unix,
            session_secs: 0.0,
            session_counted: false,
            last_tick: None,
            open_frac: 0.0,
            last_active_minute: None,
            offset: None,
            note,
        }
    }

    /// Counting is on (the "Track statistics on this computer" switch).
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Counts are recorded (on, and not a read-only run).
    fn counting(&self) -> bool {
        self.enabled && self.read_only != Some(ReadOnly::Run)
    }

    pub fn read_only(&self) -> Option<&ReadOnly> {
        self.read_only.as_ref()
    }

    /// The real clock, with the local offset looked up once a minute.
    pub fn now(&mut self) -> Now {
        let unix = unix_now();
        let offset = match self.offset {
            Some((at, o)) if (unix - at).abs() < 60.0 => o,
            _ => {
                let o = void_media::localtime::offset_at(unix as i64);
                self.offset = Some((unix, o));
                o
            }
        };
        Now { unix, offset }
    }

    /// Today's local day.
    pub fn today(&mut self) -> i32 {
        self.now().day()
    }

    /// Count `event` now.
    pub fn record(&mut self, event: Event) {
        if self.counting() {
            let now = self.now();
            self.record_at(event, now);
        }
    }

    /// Count `event` at `now`.
    pub fn record_at(&mut self, event: Event, now: Now) {
        if !self.counting() {
            return;
        }
        let day = now.day();
        let d = &mut self.data;
        let c = d.day_mut(day);
        let add = |n: &mut u32, k: u32| *n = n.saturating_add(k);
        match event {
            Event::Split => add(&mut c.splits, 1),
            Event::ClipsAdded(n) => add(&mut c.clips_added, n),
            Event::ClipsDeleted(n) => add(&mut c.clips_deleted, n),
            Event::Undo => add(&mut c.undos, 1),
            Event::Redo => add(&mut c.redos, 1),
            Event::TransitionAdded => add(&mut c.transitions, 1),
            Event::SpeedChange => add(&mut c.speed_changes, 1),
            Event::ZoomBlock => add(&mut c.zooms, 1),
            Event::BlurBlock => add(&mut c.blurs, 1),
            Event::TextClip => add(&mut c.texts, 1),
            Event::Marker => add(&mut c.markers, 1),
            Event::Export(f) => {
                add(&mut c.exports, 1);
                let l = &mut d.lifetime;
                let secs = if f.video_secs.is_finite() { f.video_secs.max(0.0) } else { 0.0 };
                l.exported_secs += secs;
                *l.export_formats.entry(f.format).or_default() += 1;
                l.biggest_export_bytes = l.biggest_export_bytes.max(f.bytes);
                if f.wall_secs > 0.0 && secs > 0.0 {
                    l.fastest_export_x = l.fastest_export_x.max(secs / f.wall_secs);
                }
                if f.vertical {
                    l.vertical_exports += 1;
                }
            }
            Event::Captions(secs) => {
                d.lifetime.caption_runs += 1;
                d.lifetime.captioned_secs += if secs.is_finite() { secs.max(0.0) } else { 0.0 };
            }
            Event::ProjectCreated => d.lifetime.projects_created += 1,
            Event::ProjectOpened => d.lifetime.projects_opened += 1,
            Event::MediaImported(n, secs) => {
                d.lifetime.media_imported += n;
                d.lifetime.imported_secs += if secs.is_finite() { secs.max(0.0) } else { 0.0 };
            }
        }
        self.dirty = true;
    }

    /// Once per frame: open time, active minutes, sessions, and a write when
    /// one is due. `input` is whether the frame had keyboard or mouse input.
    /// Cheap: without input it does nothing more than once a second.
    pub fn tick(&mut self, input: bool) {
        if !self.counting() {
            return;
        }
        let unix = unix_now();
        if !input && self.last_tick.is_some_and(|t| unix >= t && unix - t < 1.0) {
            return;
        }
        let now = self.now();
        self.tick_at(now, input);
        self.flush_if_due(now.unix);
    }

    /// [`Self::tick`] at `now` (tests).
    pub fn tick_at(&mut self, now: Now, input: bool) {
        if !self.counting() {
            return;
        }
        let day = now.day();
        if !self.session_counted {
            self.session_counted = true;
            self.data.day_mut(day).sessions += 1;
            self.dirty = true;
        }
        if let Some(t) = self.last_tick {
            let dt = (now.unix - t).clamp(0.0, MAX_GAP_SECS);
            self.session_secs += dt;
            self.open_frac += dt;
            if self.open_frac >= 1.0 {
                let whole = self.open_frac.floor();
                self.open_frac -= whole;
                let c = self.data.day_mut(day);
                c.open_secs = c.open_secs.saturating_add(whole as u64);
                self.data.session_length(self.session_secs as u64);
                self.dirty = true;
            }
        }
        self.last_tick = Some(now.unix);
        if input {
            let minute = (now.unix.floor() as i64).div_euclid(60);
            if self.last_active_minute != Some(minute) {
                self.last_active_minute = Some(minute);
                self.data.day_mut(day).active_minutes += 1;
                self.dirty = true;
            }
        }
    }

    /// Write if something changed and the last write is a minute old.
    pub fn flush_if_due(&mut self, unix: f64) {
        if self.dirty && (unix - self.last_flush >= FLUSH_SECS || unix < self.last_flush) {
            self.flush(unix);
        }
    }

    /// Hand the data to the writer thread now (if anything changed).
    pub fn flush(&mut self, unix: f64) {
        self.last_flush = unix;
        if !self.dirty || self.read_only.is_some() {
            return;
        }
        if let Some(w) = &self.writer {
            let _ = w.tx.send(Job::Write(Box::new(self.data.clone())));
        }
        self.dirty = false;
    }

    /// Switch counting on or off. Off writes what was counted until now and
    /// then nothing more; the data is kept until reset. On starts counting
    /// again from now (time while off is not counted).
    pub fn set_enabled(&mut self, on: bool) {
        if on == self.enabled {
            return;
        }
        if !on {
            self.flush(unix_now());
        }
        self.enabled = on;
        self.last_tick = None;
        self.open_frac = 0.0;
    }

    /// Forget everything and delete the file.
    pub fn reset(&mut self) {
        self.data = Data::default();
        self.dirty = false;
        self.session_counted = false;
        self.session_secs = 0.0;
        self.last_tick = None;
        self.open_frac = 0.0;
        self.last_active_minute = None;
        self.note = None;
        match (&self.writer, &self.path) {
            (Some(w), _) => {
                let _ = w.tx.send(Job::Delete);
            }
            (None, Some(p)) if self.read_only == Some(ReadOnly::Newer) => {
                let _ = std::fs::remove_file(p);
                self.read_only = None;
                self.writer = Writer::start(p.clone());
            }
            _ => {}
        }
    }

    /// At exit: write what changed and wait (at most `wait`) for the writer.
    pub fn shutdown(&mut self, wait: Duration) {
        let now = unix_now();
        if self.counting() {
            // The time since the last frame.
            let n = self.now();
            self.tick_at(n, false);
        }
        self.flush(now);
        if let Some(w) = self.writer.take() {
            let _ = w.tx.send(Job::Quit);
            let _ = w.done.recv_timeout(wait);
        }
    }

    /// Wait until every write sent so far is on disk (tests).
    #[cfg(test)]
    fn sync(&mut self) {
        if let Some(w) = self.writer.take() {
            let _ = w.tx.send(Job::Quit);
            let _ = w.done.recv_timeout(Duration::from_secs(5));
            self.writer = self.path.clone().and_then(Writer::start);
        }
    }
}

impl Drop for Stats {
    fn drop(&mut self) {
        if let Some(w) = self.writer.take() {
            let _ = w.tx.send(Job::Quit);
        }
    }
}

#[cfg(test)]
mod tests;

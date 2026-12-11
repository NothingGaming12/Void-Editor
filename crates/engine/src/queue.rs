//! The render queue: exports that run one at a time in the background.
//!
//! A job is a **snapshot**: the project as it was when the job was queued
//! (a `.void` file in `~/.cache/void-editor/queue/`) plus the export
//! settings, so the user can keep editing, switch projects or change the
//! dialog afterwards. Jobs run through [`start_export`] unchanged: always from
//! the originals, with the partial-file safety and the decode check.
//!
//! The queue is persisted in `index.ron` next to the snapshots (not in any
//! `.void` file). Jobs that were queued or running when the program ended come
//! back as [`JobStatus::Queued`] and the queue is *held* until the user
//! resumes it ([`RenderQueue::resume`]) or discards them.

use crate::export::{
    AudioFormat, Codec, Container, ExportJob, ExportProgress, ExportSettings, Framing, Phase, Preset, RateMode,
    start_export,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use void_core::file;
use void_core::{Project, Time};

/// Identifies a job for the lifetime of the queue (never reused).
pub type JobId = u64;

/// Where a job is.
#[derive(Clone, Debug, PartialEq)]
pub enum JobStatus {
    Queued,
    Running,
    Done,
    Failed(String),
    Cancelled,
}

impl JobStatus {
    /// Done, failed or cancelled.
    pub fn finished(&self) -> bool {
        !matches!(self, JobStatus::Queued | JobStatus::Running)
    }
}

/// One queued export.
pub struct QueueJob {
    pub id: JobId,
    /// Name of the project it was made from (shown in the list).
    pub project_name: String,
    pub settings: ExportSettings,
    /// Also write the markers as YouTube chapters when the job finishes.
    pub chapters: bool,
    /// The project snapshot.
    pub snapshot: PathBuf,
    pub status: JobStatus,
    /// Live progress while running.
    pub progress: Option<Arc<parking_lot::Mutex<ExportProgress>>>,
    run: Option<ExportJob>,
}

impl QueueJob {
    /// The output file's name.
    pub fn file_name(&self) -> String {
        self.settings.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// Progress 0..1 (1 when done, 0 when waiting).
    pub fn fraction(&self) -> f32 {
        match &self.status {
            JobStatus::Done => 1.0,
            JobStatus::Running => self.progress.as_ref().map_or(0.0, |p| p.lock().fraction()),
            _ => 0.0,
        }
    }

    /// Time left, once the video phase has a speed.
    pub fn eta(&self) -> Option<std::time::Duration> {
        self.progress.as_ref().and_then(|p| p.lock().eta())
    }
}

/// The queue. Owned by the UI thread; the exports run on their own threads.
pub struct RenderQueue {
    dir: PathBuf,
    jobs: Vec<QueueJob>,
    next_id: JobId,
    /// Nothing starts while held (jobs restored from the last session).
    held: bool,
    /// This window owns the queue folder (audit bug 9). `None`: another
    /// running window does; this queue stays empty and does nothing, so the
    /// two never run the same job or overwrite each other's index.
    lock: Option<crate::lock::FileLock>,
    owned: bool,
}

/// Why a window that doesn't own the queue can't add to it.
pub const NOT_OWNER: &str = "Another Void Editor window is running and owns the render queue: queue the export \
                             there, or close that window and reopen this one";

// ---- Persistence ----------------------------------------------------------

/// [`ExportSettings`] as plain data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct StoredSettings {
    path: String,
    width: u32,
    height: u32,
    fps: i64,
    /// `fps` × 1000/1001 (see [`Preset::ntsc`]); absent in older indexes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ntsc: bool,
    preset_kbps: (u32, u32),
    codec: String,
    bitrate_kbps: u32,
    range: Option<(i64, i64)>,
    separate_audio: bool,
    /// "crop" | "fit".
    framing: String,
    offset: f32,
    software_fallback: bool,
    force_software: bool,
    cbr: bool,
    audio_format: String,
    audio_kbps: Option<u32>,
    audio_only: bool,
    /// Blurred background in the bars of a fitted frame: `[strength, dim, zoom]`.
    #[serde(default)]
    fit_blur: Option<[f32; 3]>,
    /// Fit under this many bytes (see [`crate::size_fit`]); absent in older indexes.
    #[serde(default)]
    size_limit: Option<u64>,
}

impl StoredSettings {
    fn of(s: &ExportSettings) -> Self {
        Self {
            path: s.path.display().to_string(),
            width: s.preset.width,
            height: s.preset.height,
            fps: s.preset.fps,
            ntsc: s.preset.ntsc,
            preset_kbps: s.preset.bitrate_kbps,
            codec: s.codec.id().into(),
            bitrate_kbps: s.bitrate_kbps,
            range: s.range.map(|(a, b)| (a.0, b.0)),
            separate_audio: s.separate_audio,
            framing: if matches!(s.framing, Framing::Fit) { "fit" } else { "crop" }.into(),
            offset: match s.framing {
                Framing::Crop { offset } => offset,
                Framing::Fit => 0.0,
            },
            software_fallback: s.software_fallback,
            force_software: s.force_software,
            cbr: s.rate_mode == RateMode::Cbr,
            audio_format: s.audio_format.key().into(),
            audio_kbps: s.audio_kbps,
            audio_only: s.audio_only,
            fit_blur: s.fit_blur.map(|f| [f.strength, f.dim, f.zoom]),
            size_limit: s.size_limit,
        }
    }

    fn settings(&self) -> ExportSettings {
        ExportSettings {
            path: PathBuf::from(&self.path),
            preset: Preset {
                name: Preset::MATCH_PROJECT,
                width: self.width,
                height: self.height,
                fps: self.fps,
                ntsc: self.ntsc,
                bitrate_kbps: self.preset_kbps,
            },
            codec: Codec::parse(&self.codec),
            bitrate_kbps: self.bitrate_kbps,
            range: self.range.map(|(a, b)| (Time(a), Time(b))),
            separate_audio: self.separate_audio,
            framing: if self.framing == "fit" { Framing::Fit } else { Framing::Crop { offset: self.offset } },
            software_fallback: self.software_fallback,
            force_software: self.force_software,
            rate_mode: if self.cbr { RateMode::Cbr } else { RateMode::Vbr },
            audio_format: AudioFormat::parse(&self.audio_format).unwrap_or_default(),
            audio_kbps: self.audio_kbps,
            audio_only: self.audio_only,
            fit_blur: self.fit_blur.map(|[strength, dim, zoom]| void_core::BlurFill { strength, dim, zoom }),
            size_limit: self.size_limit,
            chapters: None, // filled in when the job starts
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct StoredJob {
    id: JobId,
    project_name: String,
    settings: StoredSettings,
    chapters: bool,
    snapshot: String,
    /// "queued" | "failed" | "cancelled"; a running job is stored as queued.
    status: String,
    error: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Index {
    next_id: JobId,
    jobs: Vec<StoredJob>,
}

/// `~/.cache/void-editor/queue`.
pub fn default_dir() -> PathBuf {
    void_media::paths::cache().unwrap_or_else(|| std::env::temp_dir().join("void-editor")).join("queue")
}

impl RenderQueue {
    /// A queue stored in `dir`, with the jobs a previous session left there.
    /// Unfinished ones come back queued and the queue is held.
    pub fn open(dir: &Path) -> Self {
        let mut q = Self { dir: dir.to_path_buf(), jobs: vec![], next_id: 1, held: false, lock: None, owned: true };
        match crate::lock::try_lock(&dir.join("queue.lock")) {
            Ok(Some(l)) => q.lock = Some(l),
            Ok(None) => {
                log::warn!("the render queue in {} is owned by another running window", dir.display());
                q.owned = false;
                return q;
            }
            // No lock possible (read-only folder...): behave as before.
            Err(e) => log::warn!("render queue lock: {e}"),
        }
        let Ok(text) = std::fs::read_to_string(q.index_path()) else { return q };
        let index: Index = match ron::from_str(&text) {
            Ok(i) => i,
            Err(e) => {
                log::warn!("render queue index unreadable, starting empty: {e}");
                return q;
            }
        };
        q.next_id = index.next_id.max(1);
        for j in index.jobs {
            let snapshot = PathBuf::from(&j.snapshot);
            if !snapshot.is_file() {
                continue; // nothing to run or retry
            }
            let status = match j.status.as_str() {
                "failed" => JobStatus::Failed(j.error.clone()),
                "cancelled" => JobStatus::Cancelled,
                _ => JobStatus::Queued,
            };
            q.next_id = q.next_id.max(j.id + 1);
            q.jobs.push(QueueJob {
                id: j.id,
                project_name: j.project_name,
                settings: j.settings.settings(),
                chapters: j.chapters,
                snapshot,
                status,
                progress: None,
                run: None,
            });
        }
        q.held = q.jobs.iter().any(|j| j.status == JobStatus::Queued);
        q
    }

    fn index_path(&self) -> PathBuf {
        self.dir.join("index.ron")
    }

    fn persist(&self) {
        if !self.owned {
            return;
        }
        let jobs = self
            .jobs
            .iter()
            .filter(|j| j.status != JobStatus::Done)
            .map(|j| StoredJob {
                id: j.id,
                project_name: j.project_name.clone(),
                settings: StoredSettings::of(&j.settings),
                chapters: j.chapters,
                snapshot: j.snapshot.display().to_string(),
                status: match j.status {
                    JobStatus::Failed(_) => "failed",
                    JobStatus::Cancelled => "cancelled",
                    _ => "queued",
                }
                .into(),
                error: if let JobStatus::Failed(e) = &j.status { e.clone() } else { String::new() },
            })
            .collect();
        let index = Index { next_id: self.next_id, jobs };
        let text = match ron::ser::to_string_pretty(&index, ron::ser::PrettyConfig::default().new_line("\n")) {
            Ok(t) => t,
            Err(e) => return log::warn!("render queue index not saved: {e}"),
        };
        if let Err(e) =
            std::fs::create_dir_all(&self.dir).and_then(|_| file::write_atomic(&self.index_path(), text.as_bytes()))
        {
            log::warn!("render queue index not saved: {e}");
        }
    }

    // ---- Reading ------------------------------------------------------

    pub fn jobs(&self) -> &[QueueJob] {
        &self.jobs
    }

    pub fn job(&self, id: JobId) -> Option<&QueueJob> {
        self.jobs.iter().find(|j| j.id == id)
    }

    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    /// Whether the queue waits for [`RenderQueue::resume`].
    /// Whether this window owns the queue (another running window may).
    pub fn owned(&self) -> bool {
        self.owned
    }

    pub fn held(&self) -> bool {
        self.held
    }

    /// Whether a job is running.
    pub fn running(&self) -> bool {
        self.jobs.iter().any(|j| j.status == JobStatus::Running)
    }

    /// Jobs waiting to run.
    pub fn waiting(&self) -> usize {
        self.jobs.iter().filter(|j| j.status == JobStatus::Queued).count()
    }

    /// The compact status-bar text, e.g. `Export 2/3 · 41%`; `None` when empty.
    pub fn chip(&self) -> Option<String> {
        if self.jobs.is_empty() {
            return None;
        }
        let total = self.jobs.len();
        let done = self.jobs.iter().filter(|j| j.status == JobStatus::Done).count();
        let failed = self.jobs.iter().filter(|j| matches!(j.status, JobStatus::Failed(_))).count();
        if let Some(j) = self.jobs.iter().find(|j| j.status == JobStatus::Running) {
            return Some(format!("Export {}/{total} · {:.0}%", done + 1, j.fraction() * 100.0));
        }
        if self.held {
            return Some(format!("Export {done}/{total} · paused"));
        }
        if self.waiting() > 0 {
            return Some(format!("Export {}/{total} · starting", done + 1));
        }
        Some(match failed {
            0 => format!("Export {done}/{total} done"),
            n => format!("Export {done}/{total} · {n} failed"),
        })
    }

    // ---- Changing -----------------------------------------------------

    /// Queue a snapshot of `project` with `settings`. Fails when the snapshot
    /// can't be written or another unfinished job already writes that file.
    pub fn add(
        &mut self,
        project: &Project,
        project_name: &str,
        settings: ExportSettings,
        chapters: bool,
    ) -> Result<JobId, String> {
        if !self.owned {
            return Err(NOT_OWNER.to_string());
        }
        if self.jobs.iter().any(|j| !j.status.finished() && j.settings.path == settings.path) {
            return Err(format!("{} is already in the queue", settings.path.display()));
        }
        let id = self.next_id;
        let snapshot = self.dir.join(format!("job-{id}.void"));
        let text = file::to_string(&file::ProjectFile::new(project.clone()));
        std::fs::create_dir_all(&self.dir)
            .and_then(|_| file::write_atomic(&snapshot, text.as_bytes()))
            .map_err(|e| format!("couldn't save the project snapshot: {e}"))?;
        self.next_id += 1;
        self.jobs.push(QueueJob {
            id,
            project_name: project_name.to_string(),
            settings,
            chapters,
            snapshot,
            status: JobStatus::Queued,
            progress: None,
            run: None,
        });
        self.persist();
        Ok(id)
    }

    /// Cancel a job: a waiting one is marked cancelled, a running one is
    /// stopped (its partial file removed) and becomes cancelled when it ends.
    pub fn cancel(&mut self, id: JobId) {
        let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) else { return };
        match j.status {
            JobStatus::Queued => j.status = JobStatus::Cancelled,
            JobStatus::Running => {
                if let Some(r) = &j.run {
                    r.cancel();
                }
            }
            _ => {}
        }
        self.persist();
    }

    /// Run a failed or cancelled job again from its snapshot.
    pub fn retry(&mut self, id: JobId) -> bool {
        let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) else { return false };
        if !matches!(j.status, JobStatus::Failed(_) | JobStatus::Cancelled) || !j.snapshot.is_file() {
            return false;
        }
        j.status = JobStatus::Queued;
        j.progress = None;
        self.persist();
        true
    }

    /// Take a finished job out of the list (and delete its snapshot).
    /// A waiting job is cancelled first; a running one is left alone.
    pub fn remove(&mut self, id: JobId) {
        let Some(pos) = self.jobs.iter().position(|j| j.id == id) else { return };
        if self.jobs[pos].status == JobStatus::Running {
            return;
        }
        let j = self.jobs.remove(pos);
        let _ = std::fs::remove_file(&j.snapshot);
        self.persist();
    }

    /// Remove every finished job.
    pub fn clear_finished(&mut self) {
        let ids: Vec<_> = self.jobs.iter().filter(|j| j.status.finished()).map(|j| j.id).collect();
        for id in ids {
            self.remove(id);
        }
    }

    /// Let the jobs of the last session run.
    pub fn resume(&mut self) {
        self.held = false;
    }

    /// Drop the waiting jobs of the last session instead of running them.
    pub fn discard_waiting(&mut self) {
        let ids: Vec<_> = self.jobs.iter().filter(|j| j.status == JobStatus::Queued).map(|j| j.id).collect();
        for id in ids {
            if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                j.status = JobStatus::Cancelled;
            }
            self.remove(id);
        }
        self.held = false;
    }

    /// Call every UI frame: collect a finished job and start the next one
    /// unless the queue is held or `blocked` (another export is running).
    /// `notify` wakes the UI as progress comes in.
    pub fn update(&mut self, blocked: bool, notify: impl Fn() + Clone + Send + 'static) {
        if !self.owned {
            return;
        }
        let mut changed = false;
        if let Some(j) = self.jobs.iter_mut().find(|j| j.status == JobStatus::Running) {
            let phase = j.run.as_ref().map(|r| r.progress.lock().phase.clone());
            match phase {
                Some(Phase::Done) => {
                    j.status = JobStatus::Done;
                    j.run = None;
                    let _ = std::fs::remove_file(&j.snapshot);
                    changed = true;
                }
                Some(Phase::Cancelled) => {
                    j.status = JobStatus::Cancelled;
                    j.run = None;
                    changed = true;
                }
                Some(Phase::Failed(e)) => {
                    j.status = JobStatus::Failed(e);
                    j.run = None;
                    changed = true;
                }
                _ => {}
            }
        }
        if !self.held && !blocked && !self.running() {
            let next = self.jobs.iter().position(|j| j.status == JobStatus::Queued);
            if let Some(i) = next {
                self.start(i, notify);
                changed = true;
            }
        }
        if changed {
            self.persist();
        }
    }

    fn start(&mut self, i: usize, notify: impl Fn() + Send + 'static) {
        let j = &mut self.jobs[i];
        let project = match file::load(&j.snapshot) {
            Ok(f) => f.project,
            Err(e) => {
                j.status = JobStatus::Failed(format!("the project snapshot can't be read: {e}"));
                return;
            }
        };
        // The export writes the chapters once the file is done (bug 15).
        let mut settings = j.settings.clone();
        if j.chapters && !project.markers.is_empty() {
            settings.chapters = Some(match j.settings.range {
                Some((a, b)) => project.chapters_text_in(a, b),
                None => project.chapters_text(),
            });
        }
        let run = start_export(Arc::new(project), settings, notify);
        j.progress = Some(run.progress.clone());
        j.run = Some(run);
        j.status = JobStatus::Running;
    }

    /// Stop everything and forget it all (throw-away queues, benches): the
    /// running job is cancelled, its partial file removed, nothing is kept.
    pub fn cancel_all_and_clear(&mut self, timeout: std::time::Duration) {
        for j in self.jobs.iter().filter(|j| j.status == JobStatus::Running) {
            if let Some(r) = &j.run {
                r.cancel_and_wait(timeout);
            }
        }
        for j in self.jobs.drain(..) {
            let _ = std::fs::remove_file(&j.snapshot);
        }
        self.held = false;
        self.persist();
    }

    /// Stop for good (quitting): cancel the running job, wait for its
    /// partial file to go, and keep it queued so the next start offers it.
    pub fn shutdown(&mut self, timeout: std::time::Duration) {
        for j in self.jobs.iter_mut().filter(|j| j.status == JobStatus::Running) {
            if let Some(r) = &j.run
                && !r.cancel_and_wait(timeout)
            {
                log::warn!("queued export did not stop in time; its partial file is removed at the next start");
            }
            j.run = None;
            j.status = JobStatus::Queued;
        }
        self.persist();
    }
}

/// Settings for a file that sits next to `path` under another name:
/// `clip.mp4` + `-vertical` = `clip-vertical.mp4`.
pub fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    path.with_file_name(format!("{stem}{suffix}{ext}"))
}

/// Container of a path's extension (for tests and the UI).
pub fn container_of(path: &Path) -> Option<Container> {
    path.extension().and_then(|e| Container::parse(&e.to_string_lossy()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_settings_keep_an_ntsc_rate_and_old_files_are_whole() {
        let s = ExportSettings {
            preset: Preset::matching_rate(1920, 1080, void_core::Rational::new(60000, 1001)),
            ..Default::default()
        };
        let text = ron::to_string(&StoredSettings::of(&s)).unwrap();
        let back: StoredSettings = ron::from_str(&text).unwrap();
        assert_eq!(back.settings().preset.rate(), void_core::Rational::new(60000, 1001));
        // A whole rate writes nothing new (older builds read it as before).
        let whole = ron::to_string(&StoredSettings::of(&ExportSettings::default())).unwrap();
        assert!(!whole.contains("ntsc"), "{whole}");
        let back: StoredSettings = ron::from_str(&whole).unwrap();
        assert_eq!(back.settings().preset.rate(), void_core::Rational::new(60, 1));
    }

    #[test]
    fn stored_settings_keep_the_blurred_bars_and_old_files_have_none() {
        let fill = void_core::BlurFill { strength: 0.4, dim: 0.2, zoom: 1.3 };
        let s = ExportSettings { framing: Framing::Fit, fit_blur: Some(fill), ..Default::default() };
        let back = StoredSettings::of(&s).settings();
        assert_eq!((back.framing, back.fit_blur), (Framing::Fit, Some(fill)));
        // An index written before the option existed has no such key.
        let text = ron::to_string(&StoredSettings::of(&ExportSettings::default())).unwrap();
        assert!(!text.is_empty());
        let old = text.replace(",fit_blur:None", "");
        assert!(!old.contains("fit_blur"));
        let parsed: StoredSettings = ron::from_str(&old).unwrap();
        assert_eq!(parsed.settings().fit_blur, None);
    }

    #[test]
    fn stored_settings_keep_the_size_limit_and_old_files_have_none() {
        let s = ExportSettings { size_limit: Some(10_000_000), ..Default::default() };
        let text = ron::to_string(&StoredSettings::of(&s)).unwrap();
        let back: StoredSettings = ron::from_str(&text).unwrap();
        assert_eq!(back.settings().size_limit, Some(10_000_000));
        let old =
            ron::to_string(&StoredSettings::of(&ExportSettings::default())).unwrap().replace(",size_limit:None", "");
        assert!(!old.contains("size_limit"));
        let parsed: StoredSettings = ron::from_str(&old).unwrap();
        assert_eq!(parsed.settings().size_limit, None);
    }

    /// Audit bug 3: a job whose export panics is marked failed and the queue
    /// goes on to the next job instead of staying "Running" forever.
    #[test]
    fn a_panicking_job_fails_and_the_next_one_starts() {
        let dir = std::env::temp_dir().join(format!("void-queue-panic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut q = RenderQueue::open(&dir);
        let out = dir.join("out");
        let s = |name: &str| ExportSettings { path: out.join(name), ..Default::default() };
        let a = q.add(&Project::default(), "p", s("a-panic-for-test.mp4"), false).unwrap();
        let b = q.add(&Project::default(), "p", s("b-panic-for-test.mp4"), false).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < until && !q.jobs().iter().all(|j| j.status.finished()) {
            q.update(false, || {});
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for id in [a, b] {
            match &q.job(id).unwrap().status {
                JobStatus::Failed(e) => assert!(e.contains("internal error"), "{e}"),
                other => panic!("job {id}: expected Failed, got {other:?}"),
            }
        }
        assert!(!q.running());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Audit bug 15: a job's chapters are written only when it succeeds
    /// (a failed job leaves no `.txt` behind).
    #[test]
    fn a_failed_job_writes_no_chapters() {
        let dir = std::env::temp_dir().join(format!("void-queue-chapters-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut q = RenderQueue::open(&dir);
        let mut p = Project::default();
        p.markers.push(void_core::Marker { id: 99, time: Time::ZERO, name: "Intro".into() });
        let out = dir.join("v-panic-for-test.mp4");
        let id = q.add(&p, "p", ExportSettings { path: out.clone(), ..Default::default() }, true).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < until && !q.job(id).unwrap().status.finished() {
            q.update(false, || {});
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(matches!(q.job(id).unwrap().status, JobStatus::Failed(_)));
        assert!(!out.with_extension("txt").exists(), "no chapters for a failed export");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Audit bug 9: a second window opening the same queue folder doesn't
    /// load, run or overwrite the first one's jobs, and says why.
    #[test]
    fn a_second_window_does_not_share_the_queue() {
        let _forks = crate::lock::fork_guard();
        let dir = std::env::temp_dir().join(format!("void-queue-two-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut first = RenderQueue::open(&dir);
        assert!(first.owned());
        let s = ExportSettings { path: dir.join("a.mp4"), ..Default::default() };
        first.add(&Project::default(), "p", s.clone(), false).unwrap();
        let mut second = RenderQueue::open(&dir);
        assert!(!second.owned() && second.jobs().is_empty());
        assert_eq!(second.add(&Project::default(), "p", s, false).unwrap_err(), NOT_OWNER);
        second.update(false, || {});
        assert!(!second.running());
        let index = std::fs::read_to_string(dir.join("index.ron")).unwrap();
        assert!(index.contains("a.mp4"), "the owner's index is untouched");
        // Once the owner is gone, the next window takes over its jobs.
        drop(first);
        drop(second);
        let third = RenderQueue::open(&dir);
        assert!(third.owned() && third.jobs().len() == 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

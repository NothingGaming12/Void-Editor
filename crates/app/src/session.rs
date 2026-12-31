//! Projects: save / open (`.void`), autosave, crash recovery, missing-media
//! relink, recent projects, the window title and the unsaved-changes prompt.
//!
//! - **Dirty tracking:** every [`EditorApp::commit`] bumps a revision; the
//!   project is unsaved while it differs from the revision last saved.
//! - **Autosave:** while unsaved, a background thread writes the project to
//!   `~/.local/share/void-editor/autosave/session-<time>-<pid>.void` 2 s after
//!   the last edit, and at least every 30 s during continuous editing. Writes
//!   are atomic. The user's project file is never touched by autosave.
//! - **Recovery:** the autosave is deleted after a save and on a clean exit,
//!   so one that's left at startup (and whose process is gone) comes from a
//!   crash or kill. It's offered for restore if it's newer than its project
//!   file (or the session was untitled).

use crate::app::EditorApp;
use crossbeam_channel::{Receiver, Sender};
use egui::RichText;
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use void_core::file::{self, AutosaveInfo, ProjectFile};
use void_core::{Fingerprint, Project, SourceId};
use void_engine::media_link::{MediaIssue, find_siblings, resolve_media};

/// Autosave this long after the last edit…
pub const AUTOSAVE_IDLE: Duration = Duration::from_secs(2);
/// …and at least this often while edits keep coming.
pub const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(30);
/// A failed autosave is tried again this long after it.
const AUTOSAVE_RETRY: Duration = Duration::from_secs(15);
/// Most recent projects remembered (the start screen shows `Session::recent_max`).
pub const RECENT_LIMIT: usize = 50;

fn data_dir() -> PathBuf {
    void_media::paths::data().unwrap_or_else(|| std::env::temp_dir().join("void-editor"))
}

/// Autosaves: big and tied to this machine, so `%LOCALAPPDATA%` on Windows.
pub fn autosave_dir() -> PathBuf {
    void_media::paths::local_data_sub("autosave").unwrap_or_else(|| data_dir().join("autosave"))
}

fn recent_file() -> PathBuf {
    data_dir().join("recent.txt")
}

pub(crate) fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Something waiting for the unsaved-changes prompt.
#[derive(Clone, Debug)]
pub enum Pending {
    Quit,
    /// Close the project and go back to the start screen.
    Close,
    /// Create the project from the New Project dialog, then open it.
    Create(crate::new_project::NewProjectSpec),
    /// `None`: ask for the file.
    Open(Option<PathBuf>),
    /// Restart into the downloaded update (after "Save and restart").
    Update,
    /// Open a version from the version history as a new project.
    OpenVersion(PathBuf),
}

/// State of the relink window.
#[derive(Default)]
pub struct Relink {
    pub issues: Vec<MediaIssue>,
    /// Other missing files found next to the one just located: (source, path).
    pub suggestions: Vec<(SourceId, PathBuf)>,
    pub note: Option<String>,
    /// The first Locate button got keyboard focus once (not modal: never again).
    pub focused: bool,
}

/// An autosave left by a crashed or killed session.
#[derive(Clone, Debug)]
pub struct Recoverable {
    pub autosave: PathBuf,
    pub project_path: Option<PathBuf>,
    pub written: u64,
    pub clips: usize,
}

/// Autosave writer statistics (F3 overlay, benches).
#[derive(Clone, Debug, Default)]
pub struct AutosaveStats {
    pub writes: u64,
    pub last_ms: f64,
    pub max_ms: f64,
    pub bytes: usize,
    pub error: Option<String>,
}

enum Msg {
    Write(PathBuf, Box<ProjectFile>),
    /// Keep a version (see `versions`) in this folder.
    Version(PathBuf, Box<ProjectFile>, crate::versions::Summary),
    Delete(PathBuf),
    /// Delete an older autosave that the last write replaced, if that write worked.
    Replaced(PathBuf),
    Flush(Sender<()>),
}

/// Background thread that serializes and writes autosaves, in order (so a
/// delete after a save can't be overtaken by an older pending write).
struct Writer {
    tx: Sender<Msg>,
    stats: Arc<Mutex<AutosaveStats>>,
    /// Versions written so far.
    versions: Arc<std::sync::atomic::AtomicU64>,
}

impl Writer {
    fn new() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded::<Msg>();
        let stats = Arc::new(Mutex::new(AutosaveStats::default()));
        let versions: Arc<std::sync::atomic::AtomicU64> = Arc::default();
        let (st, vs) = (stats.clone(), versions.clone());
        void_media::guard::spawn("autosave", "autosave", move || writer(rx, st, vs)).expect("spawn autosave thread");
        Self { tx, stats, versions }
    }

    /// Wait (bounded) until everything queued is written or deleted.
    fn flush(&self, timeout: Duration) {
        let (tx, rx) = crossbeam_channel::bounded(1);
        if self.tx.send(Msg::Flush(tx)).is_ok() {
            let _ = rx.recv_timeout(timeout);
        }
    }
}

fn writer(rx: Receiver<Msg>, stats: Arc<Mutex<AutosaveStats>>, versions: Arc<std::sync::atomic::AtomicU64>) {
    for msg in rx {
        match msg {
            Msg::Write(path, file) => {
                let started = Instant::now();
                // A panic fails this one autosave (reported below), not the
                // writer: later autosaves and flushes keep working (bug 3).
                let Ok(text) = void_media::guard::catch("autosave", || file::to_string(&file)) else {
                    stats.lock().error = Some(format!("autosave {}: internal error", path.display()));
                    continue;
                };
                let result = path
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|_| file::write_atomic(&path, text.as_bytes()));
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                let mut s = stats.lock();
                s.writes += 1;
                s.last_ms = ms;
                s.max_ms = s.max_ms.max(ms);
                s.bytes = text.len();
                s.error = result.err().map(|e| format!("autosave {}: {e}", path.display()));
                if let Some(e) = &s.error {
                    log::error!("{e}");
                }
            }
            Msg::Version(dir, file, summary) => {
                let write = || crate::versions::write(&dir, &file, &summary, unix_now(), crate::versions::LIMITS);
                match void_media::guard::catch("keeping a version", write) {
                    Ok(Ok(true)) => {
                        versions.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                    Ok(Ok(false)) => {}
                    // The project itself is safe: only noted in the log.
                    Ok(Err(e)) => log::warn!("version history {}: {e}", dir.display()),
                    Err(e) => log::warn!("version history {}: {e}", dir.display()),
                }
            }
            Msg::Delete(path) => {
                let _ = std::fs::remove_file(path);
            }
            Msg::Replaced(old) => {
                if stats.lock().error.is_none() {
                    let _ = std::fs::remove_file(old);
                }
            }
            Msg::Flush(done) => {
                let _ = done.send(());
            }
        }
    }
}

pub struct Session {
    /// The project file (`None`: untitled).
    pub path: Option<PathBuf>,
    revision: u64,
    saved: u64,
    autosaved: u64,
    last_change: Instant,
    last_autosave: Instant,
    /// The revision and time of the last version kept (`versions`).
    versioned: u64,
    last_version: Instant,
    pub autosave_path: PathBuf,
    /// The last autosave written went wrong, and the user was told.
    autosave_failed: bool,
    writer: Writer,
    pub recent: Vec<PathBuf>,
    /// How many recent projects to keep and show (the `recent_projects` setting).
    pub recent_max: usize,
    /// Autosave at least this often while there are unsaved changes.
    pub autosave_interval: Duration,
    pub relink: Option<Relink>,
    pub pending: Option<Pending>,
    /// The user confirmed quitting (saved, discarded, or nothing to save).
    pub quit_confirmed: bool,
    pub recovery: Vec<Recoverable>,
    title: String,
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    pub fn new() -> Self {
        let name = format!("session-{}-{}.{}", unix_now(), std::process::id(), file::EXTENSION);
        Self {
            path: None,
            revision: 0,
            saved: 0,
            autosaved: 0,
            last_change: Instant::now(),
            last_autosave: Instant::now(),
            versioned: 0,
            last_version: Instant::now(),
            autosave_path: autosave_dir().join(name),
            autosave_failed: false,
            writer: Writer::new(),
            recent: load_recent(),
            recent_max: 10,
            autosave_interval: AUTOSAVE_INTERVAL,
            relink: None,
            pending: None,
            quit_confirmed: false,
            recovery: vec![],
            title: String::new(),
        }
    }

    /// The project changed (called from `commit`).
    pub fn touch(&mut self) {
        self.revision += 1;
        self.last_change = Instant::now();
    }

    pub fn dirty(&self) -> bool {
        self.revision != self.saved
    }

    fn mark_saved(&mut self) {
        self.saved = self.revision;
        self.autosaved = self.revision;
    }

    pub fn name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map_or_else(|| "Untitled".to_string(), |s| s.to_string_lossy().into_owned())
    }

    pub fn autosave_stats(&self) -> AutosaveStats {
        self.writer.stats.lock().clone()
    }

    /// What to tell the user when autosaves start to fail; once, until one works again.
    fn autosave_problem(&mut self) -> Option<String> {
        let failed = self.writer.stats.lock().error.is_some();
        let new = failed && !self.autosave_failed;
        self.autosave_failed = failed;
        let why = self.writer.stats.lock().error.clone().filter(|_| new)?;
        Some(format!("Can't {why}. Save the project (Ctrl+S) to be safe; autosave keeps trying."))
    }

    /// Counts up with every version kept, so the window reads its list again.
    pub fn versions_written(&self) -> u64 {
        self.writer.versions.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Remove this session's autosave (after a save, or a deliberate discard).
    fn discard_autosave(&mut self) {
        let _ = self.writer.tx.send(Msg::Delete(self.autosave_path.clone()));
        self.autosaved = self.revision;
    }

    /// On exit: delete the autosave and wait for the writer.
    pub fn shutdown(&mut self) {
        self.discard_autosave();
        self.writer.flush(Duration::from_secs(3));
    }

    fn add_recent(&mut self, path: &Path) {
        let path = void_core::file::canonical(path).unwrap_or_else(|_| path.to_path_buf());
        self.recent.retain(|p| *p != path);
        self.recent.insert(0, path);
        // Keep the full list: lowering the setting only shows fewer.
        self.recent.truncate(RECENT_LIMIT);
        save_recent(&self.recent);
    }

    pub fn forget_recent(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        save_recent(&self.recent);
    }
}

fn load_recent() -> Vec<PathBuf> {
    std::fs::read_to_string(recent_file())
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .take(RECENT_LIMIT)
        .collect()
}

fn save_recent(list: &[PathBuf]) {
    let text: String = list.iter().map(|p| format!("{}\n", p.display())).collect();
    let path = recent_file();
    let result =
        path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| file::write_atomic(&path, text.as_bytes()));
    if let Err(e) = result {
        log::warn!("recent projects: {e}");
    }
}

/// Autosaves left by sessions that didn't exit cleanly. Stale ones (older
/// than their saved project) are deleted; temp files of interrupted writes too.
pub fn scan_recoverable() -> Vec<Recoverable> {
    let dir = autosave_dir();
    let mut out = vec![];
    for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && name.contains(".tmp-") {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        if path.extension().is_none_or(|e| e != file::EXTENSION) {
            continue;
        }
        let f = match file::load(&path) {
            Ok(f) => f,
            Err(e) => {
                log::warn!("autosave {}: {e}", path.display());
                continue;
            }
        };
        let Some(info) = f.autosave.clone() else { continue };
        if info.pid != std::process::id() && void_media::process::process_alive_since(info.pid, info.written) {
            continue; // another running window's autosave
        }
        let newer = match &info.project_path {
            None => true,
            Some(p) => std::fs::metadata(p)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .is_none_or(|t| info.written >= t.as_secs()),
        };
        if newer {
            let clips = f.project.tracks.iter().map(|t| t.clips.len()).sum();
            out.push(Recoverable { autosave: path, project_path: info.project_path, written: info.written, clips });
        } else {
            let _ = std::fs::remove_file(&path);
        }
    }
    out.sort_by_key(|r| std::cmp::Reverse(r.written));
    out
}

impl EditorApp {
    /// Everything that goes into the project file.
    pub fn project_file(&self) -> ProjectFile {
        let mut f = ProjectFile::new(self.project.clone());
        f.view = file::ViewState {
            playhead: self.player.position(),
            px_per_sec: self.view.timeline.px_per_sec,
            scroll: self.view.timeline.scroll,
            scroll_y: self.view.timeline.scroll_y,
        };
        f.export = Some(self.export.dialog.prefs());
        f.proxy_resolution = Some(self.jobs.proxies.resolution().label().to_string());
        f
    }

    /// Ctrl+S: save, or ask where (then `then` runs after saving). Returns
    /// whether it saved right away.
    pub fn save(&mut self, then: Option<Pending>) -> bool {
        match self.session.path.clone() {
            Some(p) => self.save_to(&p),
            None => {
                self.save_as(then);
                false
            }
        }
    }

    /// Ctrl+Shift+S: ask for a file (answered in [`Self::on_dialog`]).
    pub fn save_as(&mut self, then: Option<Pending>) {
        let default = self.session.path.clone().unwrap_or_else(|| {
            dirs::video_dir().or_else(dirs::home_dir).unwrap_or_default().join(format!("Untitled.{}", file::EXTENSION))
        });
        self.dialogs.show(crate::file_dialog::Purpose::SaveProject(then), move || {
            crate::file_dialog::save_file("Save project", &default, crate::file_dialog::PROJECT_FILTER)
                .into_iter()
                .collect()
        });
    }

    /// A file dialog was answered (empty `paths`: cancelled).
    pub fn on_dialog(&mut self, purpose: crate::file_dialog::Purpose, paths: Vec<PathBuf>, ctx: &egui::Context) {
        use crate::file_dialog::Purpose;
        let Some(first) = paths.first().cloned() else { return };
        match purpose {
            Purpose::Import => self.import(paths, false),
            Purpose::OpenProject => self.open_path(&first),
            Purpose::SaveProject(then) => {
                let path = crate::file_dialog::with_extension(first, crate::file_dialog::PROJECT_FILTER);
                if self.save_to(&path)
                    && let Some(p) = then
                {
                    self.perform(p, ctx);
                }
            }
            Purpose::ExportFolder => {
                self.export.dialog.set_folder(&first);
                self.remember_export_settings();
            }
            Purpose::FramePng(at) => crate::frames::write_frame(self, &first, at, ctx),
            Purpose::Chapters => crate::markers_ui::write_chapters(&self.project, &mut self.status, &first),
            Purpose::StatsExport => crate::stats_ui::write_export(self, first),
            Purpose::ImportTheme => self.windows.themes.offer_import(&first),
            Purpose::ExportTheme(data) => self.windows.themes.write_export(&first, &data),
            Purpose::SoundsFolder => crate::sounds_ui::folder_chosen(self, &first),
            Purpose::AddSounds => crate::sounds_ui::add_files(self, paths, ctx),
            Purpose::ProjectFolder => self.windows.new_project.set_folder(&first),
            Purpose::ProjectsFolder => {
                self.settings.project_folder = Some(first.clone());
                self.settings.save();
            }
            Purpose::ModelsFolder => {
                let before = self.settings.clone();
                self.settings.caption_models_folder = Some(first.clone());
                crate::prefs_ui::apply(self, &before, ctx);
            }
            Purpose::Locate(source) => self.located(source, &first),
            Purpose::ImportLut => self.import_lut(&first),
            Purpose::LocateLut(id) => self.locate_lut(id, &first),
        }
    }

    /// The user picked a new file for an offline source.
    fn located(&mut self, source: SourceId, path: &Path) {
        let issue = self.session.relink.as_ref().and_then(|r| r.issues.iter().find(|i| i.source == source).cloned());
        let Some(issue) = issue else { return };
        match self.relink_source(source, path) {
            Ok(same) => {
                let project = self.project.clone();
                if let Some(rl) = &mut self.session.relink {
                    rl.issues.retain(|i| i.source != source);
                    rl.suggestions = find_siblings(&project, &rl.issues, &issue, path);
                    rl.note = (!same).then(|| {
                        format!(
                            "{} has different content than the original (size or data differ). Relinked anyway.",
                            issue.name
                        )
                    });
                }
            }
            Err(e) => {
                if let Some(rl) = &mut self.session.relink {
                    rl.note = Some(e);
                }
            }
        }
        self.finish_relink_if_done();
    }

    fn finish_relink_if_done(&mut self) {
        if self.session.relink.as_ref().is_some_and(|r| r.issues.is_empty()) {
            self.session.relink = None;
            self.status = Some("All media relinked".into());
        }
    }

    pub fn save_to(&mut self, path: &Path) -> bool {
        self.close_live();
        let started = Instant::now();
        let mut f = self.project_file();
        f.set_relative_paths(path);
        match file::write_atomic(path, file::to_string(&f).as_bytes()) {
            Ok(()) => {
                self.session.path = Some(path.to_path_buf());
                self.session.mark_saved();
                self.session.discard_autosave();
                self.session.add_recent(path);
                self.keep_version(f, crate::versions::Kind::Saved);
                self.status =
                    Some(format!("Saved {} ({:.0} ms)", file_name(path), started.elapsed().as_secs_f64() * 1000.0));
                true
            }
            Err(e) => {
                self.status = Some(format!("Couldn't save {}: {e}", file_name(path)));
                false
            }
        }
    }

    /// New / Open / Quit: ask about unsaved changes first.
    pub fn request(&mut self, p: Pending, ctx: &egui::Context) {
        let export_running = matches!(p, Pending::Quit) && self.export.dialog.busy();
        if self.session.dirty() || export_running {
            self.session.pending = Some(p);
        } else {
            self.perform(p, ctx);
        }
    }

    fn perform(&mut self, p: Pending, ctx: &egui::Context) {
        self.session.pending = None;
        match p {
            Pending::Quit => {
                self.session.quit_confirmed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Pending::Close => self.close_project(),
            Pending::Update => crate::update_ui::restart(self, ctx),
            Pending::OpenVersion(path) => self.open_version_copy(&path),
            Pending::Create(spec) => self.create_project(&spec),
            Pending::Open(Some(path)) => self.open_path(&path),
            Pending::Open(None) => {
                let start = self.session.path.clone().or_else(|| self.session.recent.first().cloned());
                self.dialogs.show(crate::file_dialog::Purpose::OpenProject, move || {
                    crate::file_dialog::open_file(
                        "Open project",
                        Some(crate::file_dialog::PROJECT_FILTER),
                        start.as_deref(),
                    )
                    .into_iter()
                    .collect()
                });
            }
        }
    }

    /// Close the project (after the prompt): an empty untitled project, which
    /// shows the start screen.
    pub fn close_project(&mut self) {
        self.session.discard_autosave();
        let (w, h) = self.default_size();
        let f = ProjectFile::new(Project::new(self.launch.default_fps, w, h));
        self.load_file(f, None, false);
        self.status = None;
    }

    /// Create `<folder>/<name>/<name>.void` with an empty project and open it.
    pub fn create_project(&mut self, spec: &crate::new_project::NewProjectSpec) {
        let path = spec.path();
        if path.exists() {
            self.status = Some(format!("{} already exists", path.display()));
            return;
        }
        let mut f = match &spec.template {
            Some(t) => match crate::templates::load(t) {
                Ok(f) => f,
                Err(e) => {
                    self.status = Some(format!("Couldn't read the template {}: {e}", crate::templates::name_of(t)));
                    return;
                }
            },
            None => ProjectFile::new(Project::new(spec.frame_rate(), spec.width, spec.height)),
        };
        if let Err(e) = path.parent().map_or(Ok(()), std::fs::create_dir_all) {
            self.status = Some(format!("Couldn't create {}: {e}", path.display()));
            return;
        }
        (f.project.frame_rate, f.project.width, f.project.height) = (spec.frame_rate(), spec.width, spec.height);
        if let Some(style) = f.caption_look.take() {
            self.use_template_caption_style(style);
        }
        self.session.discard_autosave();
        self.load_file(f, Some(path.clone()), false);
        let missing = self.session.relink.as_ref().map_or(0, |r| r.issues.len());
        if self.save_to(&path) {
            let missing = match missing {
                0 => String::new(),
                n => format!(". {n} media file{} of the template can't be found", if n == 1 { "" } else { "s" }),
            };
            self.status = Some(format!("Created {}{missing}", path.display()));
            self.stats.record(crate::stats::Event::ProjectCreated);
        }
        self.settings.project_folder = Some(spec.parent.clone());
        self.settings.save();
    }

    /// Open the New Project dialog in the last-used project folder.
    pub fn open_new_project_dialog(&mut self) {
        let folder = self
            .settings
            .project_folder
            .clone()
            .filter(|p| p.is_dir())
            .or_else(dirs::video_dir)
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        let (w, h) = self.default_size();
        self.windows.new_project.open_new(folder, (w, h), self.settings.project_fps);
    }

    pub fn open_path(&mut self, path: &Path) {
        let started = Instant::now();
        // A relative path (from the command line) would resolve media to
        // relative paths that depend on the working folder.
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let path = absolute.as_path();
        match file::load_notes(path) {
            Ok((f, notes)) => {
                self.session.discard_autosave();
                self.load_file(f, Some(path.to_path_buf()), false);
                self.stats.record(crate::stats::Event::ProjectOpened);
                let missing = self.session.relink.as_ref().map_or(0, |r| r.issues.len());
                self.status = Some(format!(
                    "Opened {} ({:.0} ms){}{}",
                    file_name(path),
                    started.elapsed().as_secs_f64() * 1000.0,
                    if missing > 0 { format!(", {missing} media file(s) missing") } else { String::new() },
                    repair_summary(&notes)
                ));
            }
            Err(e) => self.status = Some(format!("Couldn't open {}: {e}", file_name(path))),
        }
    }

    /// Replace the current project with `f` (opened, restored or new). Starts
    /// a clean undo history.
    pub fn load_file(&mut self, mut f: ProjectFile, path: Option<PathBuf>, restored: bool) {
        let (issues, unsaved) = open_state(&mut f, path.as_deref(), restored);
        self.reset_media();
        self.project = f.project;
        // A fresh history: an open field edit of the old project is dropped
        // with it, never applied to the new one (bug 7).
        self.history = Default::default();
        self.selection.clear();
        self.view.fit_pending = false;
        self.view.timeline.px_per_sec = f.view.px_per_sec;
        self.view.timeline.scroll = f.view.scroll;
        self.view.timeline.scroll_y = f.view.scroll_y;
        if let Some(e) = &f.export {
            self.export.dialog.apply_prefs(e);
        }
        if let Some(res) = f.proxy_resolution.as_deref().and_then(void_engine::ProxyResolution::parse) {
            self.set_proxy_resolution(res);
        }
        self.session.path = path.clone();
        self.commit();
        let online: Vec<SourceId> =
            self.project.sources.iter().map(|s| s.id).filter(|id| !self.offline.contains(id)).collect();
        for id in online {
            self.register_media(id);
        }
        self.player.pause();
        self.player.seek(f.view.playhead);
        if !unsaved {
            self.session.mark_saved();
        }
        // What was opened needs no version: it is in the file.
        self.session.versioned = self.session.revision;
        self.session.last_version = Instant::now();
        if let Some(p) = path.as_deref().filter(|_| !restored) {
            self.session.add_recent(p);
        }
        self.session.relink = (!issues.is_empty()).then(|| Relink { issues, ..Default::default() });
    }

    /// Forget all per-source background state (ids are per project).
    fn reset_media(&mut self) {
        // Results still on their way (speech, file dialogs) belong to the
        // old project (audit bug 14).
        self.generation += 1;
        self.dialogs.generation = self.generation;
        self.panels.sounds.stop_preview(&self.player);
        self.jobs.proxies.reset();
        self.windows.captions.cancel_job();
        crate::camera_ui::stop(self, false);
        self.tools.countdown = None;
        self.windows.silence.close();
        self.jobs.proxy_changes = None;
        self.jobs.reverse.reset();
        self.jobs.reverse_changes = None;
        self.tools.color_clipboard = None;
        self.tools.effects_clipboard = None;
        let ctx = self.egui_ctx.clone();
        self.jobs.thumb_worker = void_engine::ThumbnailWorker::new(move || ctx.request_repaint());
        self.jobs.thumbs = Default::default();
        let ctx = self.egui_ctx.clone();
        self.jobs.waveforms = void_engine::WaveformCache::new(move || ctx.request_repaint());
    }

    /// Point a source at a new file (relink). An undoable edit.
    pub fn relink_source(&mut self, source: SourceId, path: &Path) -> Result<bool, String> {
        let path = void_core::file::canonical(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let fp = void_engine::fingerprint(&path).map_err(|e| format!("{e:#}"))?;
        let expected: Option<Fingerprint> = self.project.source(source).and_then(|s| s.fingerprint);
        let same = expected.is_none_or(|e| e.same_content(&fp));
        self.edit("Relink media", |p| {
            let Some(s) = p.sources.iter_mut().find(|s| s.id == source) else { return false };
            s.path = path.clone();
            s.fingerprint = Some(fp);
            true
        });
        self.register_media(source);
        Ok(same)
    }

    /// Show the relink window for these (offline) sources.
    pub fn open_relink(&mut self, sources: &[SourceId]) {
        let issues = sources
            .iter()
            .filter_map(|id| self.project.source(*id))
            .map(|s| MediaIssue { source: s.id, name: s.name.clone(), expected: s.path.clone(), replaced: false })
            .collect();
        self.session.relink = Some(Relink { issues, ..Default::default() });
    }

    /// Queue a version of the saved project's state `f`, if they are kept.
    fn keep_version(&mut self, f: ProjectFile, kind: crate::versions::Kind) {
        self.session.versioned = self.session.revision;
        self.session.last_version = Instant::now();
        let Some(path) = self.session.path.as_deref().filter(|_| self.settings.version_history) else { return };
        let dir = crate::versions::dir_of(&crate::versions::root(), path);
        let summary = crate::versions::Summary::of(kind, &f.project, self.last_edit());
        let _ = self.session.writer.tx.send(Msg::Version(dir, Box::new(f), summary));
    }

    /// Keep a version of the current state of the project saved at `path`
    /// before returning, whatever the setting says.
    pub(crate) fn keep_version_now(&mut self, path: &Path, kind: crate::versions::Kind) -> std::io::Result<()> {
        // Versions still queued come first.
        self.session.writer.flush(Duration::from_secs(3));
        let mut f = self.project_file();
        f.set_relative_paths(path);
        let summary = crate::versions::Summary::of(kind, &f.project, self.last_edit());
        let dir = crate::versions::dir_of(&crate::versions::root(), path);
        crate::versions::write(&dir, &f, &summary, unix_now(), crate::versions::LIMITS).map(|_| ())
    }

    /// The last edit's name ("" when nothing was edited yet).
    fn last_edit(&self) -> &str {
        let n = self.history.position();
        n.checked_sub(1).and_then(|i| self.history.steps().get(i).copied()).unwrap_or("")
    }

    /// The open project makes way for a copy: its autosave goes.
    pub(crate) fn discard_for_copy(&mut self) {
        self.session.discard_autosave();
    }

    /// Autosave when due, and keep a version every few minutes of changes
    /// (call every frame).
    pub fn autosave_tick(&mut self, ctx: &egui::Context) {
        let s = &self.session;
        if s.dirty()
            && s.versioned != s.revision
            && s.last_version.elapsed() >= crate::versions::EVERY
            && let Some(p) = s.path.clone()
            && !self.history.is_live()
        {
            let mut f = self.project_file();
            f.set_relative_paths(&p);
            self.keep_version(f, crate::versions::Kind::Automatic);
        }
        if let Some(e) = self.session.autosave_problem() {
            self.status = Some(e);
        }
        let s = &self.session;
        if !s.dirty() {
            return;
        }
        if s.autosaved == s.revision {
            // Written, or not (a full disk): then again after a while, edits or not.
            if s.autosave_failed {
                let since = s.last_autosave.elapsed();
                if since >= AUTOSAVE_RETRY {
                    self.autosave_now();
                } else {
                    ctx.request_repaint_after(AUTOSAVE_RETRY - since);
                }
            }
            return;
        }
        let idle = s.last_change.elapsed();
        let since = s.last_autosave.elapsed();
        let interval = s.autosave_interval;
        if idle >= AUTOSAVE_IDLE || since >= interval {
            self.autosave_now();
        } else {
            ctx.request_repaint_after((AUTOSAVE_IDLE - idle).min(interval.saturating_sub(since)));
        }
    }

    /// Queue an autosave of the current state (written in the background).
    pub fn autosave_now(&mut self) {
        let mut f = self.project_file();
        if let Some(p) = &self.session.path {
            f.set_relative_paths(p);
        }
        f.autosave = Some(AutosaveInfo {
            project_path: self.session.path.clone(),
            pid: std::process::id(),
            written: unix_now(),
        });
        let _ = self.session.writer.tx.send(Msg::Write(self.session.autosave_path.clone(), Box::new(f)));
        self.session.autosaved = self.session.revision;
        self.session.last_autosave = Instant::now();
        // Look at how it went even if nothing else moves.
        self.egui_ctx.request_repaint_after(Duration::from_secs(1));
    }

    fn restore(&mut self, r: &Recoverable) {
        match file::load(&r.autosave) {
            Ok(f) => {
                self.load_file(f, r.project_path.clone(), true);
                self.session.touch(); // unsaved until the user saves
                // The old autosave goes once this session has its own: whatever
                // brought the editor down may well do it again right away.
                self.autosave_now();
                let _ = self.session.writer.tx.send(Msg::Replaced(r.autosave.clone()));
                self.status = Some("Restored the autosaved project: save it to keep it".into());
            }
            Err(e) => self.status = Some(format!("Couldn't restore {}: {e}", r.autosave.display())),
        }
    }
}

/// What to add to the status line after a file needed repairs ("" when it didn't).
/// Find `f`'s media and LUTs for opening it from `path`. Returns the missing
/// media and whether the opened project starts out unsaved: only a restored
/// autosave, or media / LUTs found at a different place than the file says
/// (saving records the new place). Nothing else about opening a project is a
/// change: a new spelling of the same file (a relative or symlinked project
/// path) is not.
pub(crate) fn open_state(f: &mut ProjectFile, path: Option<&Path>, restored: bool) -> (Vec<MediaIssue>, bool) {
    let (issues, paths_changed) = resolve_media(f, path);
    (issues, restored || paths_changed)
}

fn repair_summary(notes: &[String]) -> String {
    if notes.is_empty() {
        return String::new();
    }
    for n in notes {
        log::warn!("project repaired: {n}");
    }
    format!(". The file was damaged and has been repaired: {}", notes.join(" "))
}

/// Keyboard default for a dialog: focus `button` when nothing has focus, so
/// Space / Enter answers the dialog without the mouse.
fn focus_default(ui: &egui::Ui, button: &egui::Response) {
    if ui.memory(|m| m.focused().is_none()) {
        button.request_focus();
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn fmt_time(unix: u64) -> String {
    let ago = unix_now().saturating_sub(unix);
    match ago {
        0..60 => format!("{ago} s ago"),
        60..3600 => format!("{} min ago", ago / 60),
        3600..86400 => format!("{} h ago", ago / 3600),
        _ => format!("{} days ago", ago / 86400),
    }
}

/// Window title, close handling and all project dialogs. Call once per frame.
pub fn show(app: &mut EditorApp, ctx: &egui::Context, allow_prompts: bool) {
    let title = format!("{}{} — Void Editor", app.session.name(), if app.session.dirty() { " •" } else { "" });
    if title != app.session.title {
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
        app.session.title = title;
    }
    if !allow_prompts {
        return; // bench mode
    }
    if ctx.input(|i| i.viewport().close_requested()) && !app.session.quit_confirmed {
        if app.session.dirty() || app.export.dialog.busy() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            app.session.pending = Some(Pending::Quit);
        } else {
            app.session.quit_confirmed = true;
        }
    }
    recovery_dialog(app, ctx);
    relink_dialog(app, ctx);
    prompt(app, ctx);
}

fn prompt(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(p) = app.session.pending.clone() else { return };
    let dirty = app.session.dirty();
    let export = matches!(p, Pending::Quit) && app.export.dialog.busy();
    if !dirty && !export {
        app.perform(p, ctx);
        return;
    }
    let r = app.theme.roles.clone();
    let theme = app.theme.clone();
    let mut choice = None;
    crate::widgets::modal(ctx, egui::Id::unique("unsaved-prompt")).show(ctx, |ui| {
        ui.set_max_width(380.0);
        if dirty {
            crate::widgets::dialog_title(ui, &theme, &format!("Save changes to “{}”?", app.session.name()));
            ui.label(RichText::new("Your changes are lost if you don't save them.").color(r.text_hint));
        }
        if export {
            if dirty {
                ui.add_space(4.0);
            } else {
                crate::widgets::dialog_title(ui, &theme, "An export is still running.");
            }
            ui.label(RichText::new("Quitting cancels the export and deletes the unfinished file.").color(r.text_hint));
        }
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            if dirty {
                let save = crate::widgets::primary_button(ui, &theme, "Save");
                focus_default(ui, &save);
                if save.clicked() {
                    choice = Some(1);
                }
                if crate::widgets::danger_button(ui, &theme, "Don't save").clicked() {
                    choice = Some(2);
                }
                if crate::widgets::button(ui, "Cancel").clicked() {
                    choice = Some(0);
                }
            } else {
                let keep = crate::widgets::button(ui, "Keep exporting");
                focus_default(ui, &keep);
                if keep.clicked() {
                    choice = Some(0);
                }
                if crate::widgets::danger_button(ui, &theme, "Cancel export and quit").clicked() {
                    choice = Some(2);
                }
            }
        });
    });
    match choice {
        Some(0) => app.session.pending = None,
        Some(1) => {
            app.session.pending = None;
            // Untitled: the save dialog's answer carries on with `p`.
            if app.save(Some(p.clone())) {
                app.perform(p, ctx);
            }
        }
        Some(2) => {
            app.session.discard_autosave();
            app.perform(p, ctx);
        }
        _ => {}
    }
}

fn recovery_dialog(app: &mut EditorApp, ctx: &egui::Context) {
    if app.session.recovery.is_empty() {
        return;
    }
    let r = app.theme.roles.clone();
    let theme = app.theme.clone();
    let mut action = None;
    crate::widgets::modal(ctx, egui::Id::unique("recovery")).show(ctx, |ui| {
        ui.set_max_width(460.0);
        crate::widgets::dialog_title(ui, &theme, "Restore unsaved work?");
        ui.label(
            RichText::new("Void Editor didn't close normally. These autosaves have changes that weren't saved.")
                .color(r.text_hint),
        );
        ui.add_space(6.0);
        for (i, rec) in app.session.recovery.iter().enumerate() {
            ui.horizontal(|ui| {
                let name = rec.project_path.as_ref().map_or_else(
                    || "Untitled project".to_string(),
                    |p| p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()),
                );
                ui.label(RichText::new(name).color(r.text));
                ui.label(
                    RichText::new(format!("{} clips · autosaved {}", rec.clips, fmt_time(rec.written)))
                        .color(r.text_hint),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::widgets::button(ui, "Discard").clicked() {
                        action = Some((i, false));
                    }
                    let restore = crate::widgets::primary_button(ui, &theme, "Restore");
                    if i == 0 {
                        focus_default(ui, &restore);
                    }
                    if restore.clicked() {
                        action = Some((i, true));
                    }
                });
            });
        }
    });
    if let Some((i, restore)) = action {
        let rec = app.session.recovery.remove(i);
        if restore {
            app.restore(&rec);
        } else {
            let _ = std::fs::remove_file(&rec.autosave);
        }
    }
}

fn relink_dialog(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(relink) = &app.session.relink else { return };
    let r = app.theme.roles.clone();
    let issues = relink.issues.clone();
    let suggestions = relink.suggestions.clone();
    let note = relink.note.clone();
    let focus_first = !relink.focused;
    let mut locate: Option<MediaIssue> = None;
    let (mut apply_suggestions, mut close) = (false, false);
    let mut open = true;
    egui::Window::new("Missing media").title_bar(false).collapsible(false).resizable(false).min_width(520.0).max_width(520.0).constrain_to(crate::widgets::dialog_area(ctx)).show(
        ctx,
        |ui| {
            crate::widgets::window_title(ui, "Missing media", &mut open);
            ui.label(
                RichText::new("These files weren't found where the project expects them. Their clips stay on the timeline (shown as offline) until you relink them.")
                    .color(r.text_hint),
            );
            ui.add_space(6.0);
            for (n, issue) in issues.iter().enumerate() {
                ui.horizontal(|ui| {
                    let text_w = (ui.available_width() - 90.0).max(200.0);
                    ui.vertical(|ui| {
                        ui.set_width(text_w);
                        ui.add(egui::Label::new(RichText::new(&issue.name).color(r.text)).truncate());
                        let why = if issue.replaced { "replaced by a different file at" } else { "was at" };
                        let path = issue.expected.display().to_string();
                        ui.add(egui::Label::new(RichText::new(format!("{why} {path}")).size(crate::style::TEXT_SMALL).color(r.text_hint)).truncate())
                            .on_hover_text(path);
                    });
                    let button = crate::widgets::button(ui, "Locate…");
                    if n == 0 && focus_first {
                        button.request_focus();
                    }
                    if button.clicked() {
                        locate = Some(issue.clone());
                    }
                });
                ui.add_space(4.0);
            }
            if let Some(n) = &note {
                ui.add_space(4.0);
                ui.label(RichText::new(n).color(r.warning));
            }
            if !suggestions.is_empty() {
                ui.add_space(6.0);
                let dir = suggestions[0].1.parent().map(|d| d.display().to_string()).unwrap_or_default();
                ui.label(format!("Found {} more of the missing files in {dir}.", suggestions.len()));
                if crate::widgets::primary_button(ui, &app.theme.clone(), &format!("Relink {} more", suggestions.len())).clicked() {
                    apply_suggestions = true;
                }
            }
            ui.add_space(6.0);
            if crate::widgets::button(ui, "Close (keep clips offline)").clicked() {
                close = true;
            }
        },
    );
    if let Some(rl) = &mut app.session.relink {
        rl.focused = true;
    }
    if !open || close {
        app.session.relink = None;
        return;
    }
    if let Some(issue) = locate {
        let start = issue.expected.parent().filter(|d| d.is_dir()).map(Path::to_path_buf);
        let ext = issue.expected.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "mp4".into());
        let title = format!("Locate {}", issue.name);
        app.dialogs.show(crate::file_dialog::Purpose::Locate(issue.source), move || {
            crate::file_dialog::open_file(&title, Some(("Media", &[ext.as_str()])), start.as_deref())
                .into_iter()
                .collect()
        });
    }
    if apply_suggestions {
        for (source, path) in suggestions {
            if app.relink_source(source, &path).is_ok()
                && let Some(rl) = &mut app.session.relink
            {
                rl.issues.retain(|i| i.source != source);
            }
        }
        if let Some(rl) = &mut app.session.relink {
            rl.suggestions.clear();
        }
    }
    app.finish_relink_if_done();
}

/// What a click on a recent project's row did.
enum RecentClick {
    Open,
    Forget,
}

/// `text` shortened to fit `max_width` by replacing its middle with an
/// ellipsis, measuring each character with `width`. Returns `text` itself
/// when it fits.
fn elide_middle(text: &str, max_width: f32, mut width: impl FnMut(char) -> f32) -> String {
    let widths: Vec<f32> = text.chars().map(&mut width).collect();
    if widths.iter().sum::<f32>() <= max_width {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut room = max_width - width('…');
    let (mut head, mut tail) = (0, chars.len());
    // Take characters alternately from the start and the end while they fit.
    while head < tail {
        let take_head = head <= chars.len() - tail;
        let next = if take_head { widths[head] } else { widths[tail - 1] };
        if next > room {
            break;
        }
        room -= next;
        if take_head {
            head += 1;
        } else {
            tail -= 1;
        }
    }
    chars[..head].iter().chain(std::iter::once(&'…')).chain(chars[tail..].iter()).collect()
}

/// One recent project: the name, its folder (dimmed, shortened in the
/// middle if long), and a remove button that shows while the row is hovered.
/// A missing project is dimmed and can only be removed.
fn recent_row(ui: &mut egui::Ui, theme: &crate::theme::Theme, path: &std::path::Path) -> Option<RecentClick> {
    use crate::icons::{self, Icon};
    let r = &theme.roles;
    let exists = path.exists();
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = path.parent().map(|d| d.display().to_string()).unwrap_or_default();
    let h = crate::style::DIALOG_CONTROL_H;
    let (rect, row) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
    row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, exists, &name));
    let close = egui::Rect::from_center_size(
        egui::pos2(rect.right() - h / 2.0, rect.center().y),
        egui::Vec2::splat(crate::style::icon_button()),
    );
    let forget = ui.interact(close, row.id.with("forget"), egui::Sense::click());
    forget.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Remove from list"));
    let hot = row.hovered() || forget.hovered() || row.has_focus() || forget.has_focus();
    if ui.is_rect_visible(rect) {
        let i = crate::design::motion::interact(ui.ctx(), &row);
        let p = ui.painter();
        // The remove button's own hover keeps the row lit.
        let lit = i.hover.max(i.focus).max(crate::widgets::row_hover(ui, &forget));
        if lit > 0.0 {
            let fill = if exists { r.widget } else { r.panel };
            p.rect_filled(rect, crate::style::RADIUS, fill.gamma_multiply(lit));
        }
        let pad = crate::style::S8;
        let name_ink = if exists { r.text } else { r.text_disabled };
        let name_galley = p.layout_no_wrap(name, egui::FontId::proportional(crate::style::TEXT_BODY), name_ink);
        let name_at = egui::pos2(rect.left() + pad, rect.center().y - name_galley.size().y / 2.0);
        let name_w = name_galley.size().x;
        p.galley(name_at, name_galley, name_ink);
        // The folder fills the space between the name and the remove button.
        let dir = if exists { dir } else { format!("{dir} (missing)") };
        let room =
            ((close.left() - crate::style::S4) - (name_at.x + name_w + crate::style::S12)).min(rect.width() * 0.6);
        if room > 24.0 {
            // Shortened in the middle: the start of a path says where it
            // lives and the end which folder it is; both matter more than
            // the middle.
            let font = egui::FontId::proportional(crate::style::TEXT_SMALL);
            let dir = ui.ctx().fonts_mut(|f| elide_middle(&dir, room, |c| f.glyph_width(&font, c)));
            let g = p.layout_no_wrap(dir, font, r.text_hint);
            let at = egui::pos2(close.left() - crate::style::S4 - g.size().x, rect.center().y - g.size().y / 2.0);
            p.galley(at, g, r.text_hint);
        }
        // The remove button fades in with the row (and stays while focused).
        let shown = if hot { lit.max(i.focus) } else { lit };
        if shown > 0.0 {
            let ink = if forget.hovered() { r.text } else { r.text_hint };
            icons::paint_sized(
                p,
                close.center(),
                crate::design::tokens::icon::SM,
                Icon::Close,
                ink.gamma_multiply(shown),
            );
        }
    }
    if forget.on_hover_text("Remove from list").clicked() {
        Some(RecentClick::Forget)
    } else if exists && row.on_hover_text(path.display().to_string()).clicked() {
        Some(RecentClick::Open)
    } else {
        None
    }
}

/// Start screen (empty untitled project): new / open / import and recent projects.
pub fn start_screen(app: &mut EditorApp, ui: &mut egui::Ui) {
    let r = app.theme.roles.clone();
    let mut action: Option<Pending> = None;
    let mut import = false;
    let mut new = false;
    let mut forget = None;
    let theme = app.theme.clone();
    // One centred column: title and subtitle, the three ways in (New is
    // the primary action) as one centred row of equal buttons, then the
    // recent projects as rows the width of the column.
    let column = 520.0_f32.min(ui.available_width() - 2.0 * crate::style::S16).max(0.0);
    let left = ui.max_rect().center().x - column / 2.0;
    // The pixel look's whole cells can leave little height (150 % on a 1080p
    // screen): then no logo and a small margin, and the column scrolls
    // instead of growing over the timeline.
    let pixel = crate::looks::is_pixel();
    let short = pixel && ui.available_height() < 260.0;
    let margin = if short { crate::style::S4 } else { (ui.available_height() * 0.18).max(crate::style::S16) };
    let top = ui.max_rect().top() + margin;
    let area = egui::Rect::from_min_size(egui::pos2(left, top), egui::vec2(column, ui.max_rect().bottom() - top));
    let mut column = |ui: &mut egui::Ui| {
        if !short {
            crate::logo::show(ui, crate::logo::START_SLOT, 1.0);
        }
        ui.add_space(crate::style::S4);
        ui.label(RichText::new("Void Editor").font(crate::style::semibold(crate::style::TEXT_DISPLAY)).color(r.text));
        ui.add_space(crate::style::S2);
        ui.label(RichText::new("Start a project, or drop media files on the window").color(r.text_hint));
        ui.add_space(crate::style::S16);
        ui.horizontal(|ui| {
            crate::widgets::dialog_spacing(ui);
            const LABELS: [&str; 3] = ["New project…", "Open project…", "Import media…"];
            let w = crate::widgets::button_width(ui, &LABELS);
            let gap = ui.spacing().item_spacing.x;
            ui.add_space(((ui.available_width() - 3.0 * w - 2.0 * gap) / 2.0).max(0.0));
            if crate::widgets::primary_button_sized(ui, &theme, LABELS[0], w).clicked() {
                new = true;
            }
            if crate::widgets::add_button(ui, egui::Button::new(LABELS[1]).min_size(egui::vec2(w, 0.0))).clicked() {
                action = Some(Pending::Open(None));
            }
            if crate::widgets::add_button(ui, egui::Button::new(LABELS[2]).min_size(egui::vec2(w, 0.0))).clicked() {
                import = true;
            }
        });
        if !app.session.recent.is_empty() && app.session.recent_max > 0 {
            ui.add_space(crate::style::XXL_GAP);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.label(
                    RichText::new("Recent projects")
                        .font(crate::style::semibold(crate::style::TEXT_BODY))
                        .color(r.text_secondary),
                );
                ui.add_space(crate::style::S2);
                crate::widgets::rule(ui, &theme);
                ui.add_space(crate::style::S2);
                ui.spacing_mut().item_spacing.y = 0.0;
                // A forgotten project's row leaves, and the rows below slide up.
                let list = egui::Id::unique("recent-list");
                let continuing = crate::design::motion::list_begin(ui.ctx(), list);
                let origin = ui.cursor().top();
                for p in app.session.recent.iter().take(app.session.recent_max) {
                    let row = list.with(p);
                    match crate::design::motion::list_item(ui, row, origin, continuing, |ui| recent_row(ui, &theme, p))
                    {
                        Some(RecentClick::Open) => action = Some(Pending::Open(Some(p.clone()))),
                        Some(RecentClick::Forget) => forget = Some(p.clone()),
                        None => {}
                    }
                }
            });
        }
    };
    ui.scope_builder(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::top_down(egui::Align::Center)), |ui| {
        if pixel {
            egui::ScrollArea::vertical().show(ui, column);
        } else {
            column(ui);
        }
    });
    if let Some(p) = forget {
        app.session.forget_recent(&p);
    }
    if import {
        app.open_import_dialog();
    }
    if new {
        app.open_new_project_dialog();
    }
    if let Some(a) = action {
        let ctx = ui.ctx().clone();
        app.request(a, &ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Msg};
    use super::{Session, elide_middle, open_state};
    use crate::history::History;
    use std::path::{Path, PathBuf};
    use void_core::file::{self, ProjectFile};
    use void_core::{Fingerprint, Project, Rational, Source, Time};

    /// What `EditorApp::load_file` does to the history and the unsaved
    /// state: a fresh history, one commit, then saved unless `open_state`
    /// says otherwise.
    fn open(f: &mut ProjectFile, path: Option<&Path>) -> (Session, History) {
        let mut session = Session::new();
        let history = History::default();
        let (_, unsaved) = open_state(f, path, false);
        session.touch();
        if !unsaved {
            session.mark_saved();
        }
        (session, history)
    }

    fn assert_clean(name: &str, session: &Session, history: &History) {
        assert!(!session.dirty(), "{name}: opened as unsaved");
        assert_eq!(history.position(), 0, "{name}: undo steps after opening");
        assert!(history.steps().is_empty(), "{name}: {:?}", history.steps());
    }

    /// A generated sample: media and a LUT next to the project, with paths
    /// spelled another way than the opened project's folder (as `void-bench`
    /// wrote them, relative to the folder it ran in, or through `..`).
    fn generated_sample(dir: &Path) -> PathBuf {
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let media = dir.join("clip.mp4");
        std::fs::write(&media, vec![7u8; 4096]).unwrap();
        let cube = dir.join("look.cube");
        std::fs::write(&cube, "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n").unwrap();
        let other = |name: &str| dir.join("sub").join("..").join(name);
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let id = p.add_source(Source {
            id: 0,
            path: other("clip.mp4"),
            name: "clip.mp4".into(),
            duration: Time::from_seconds(10.0),
            video: None,
            audio: vec![],
            fingerprint: Fingerprint::of(&media).ok(),
        });
        p.append_source(id);
        p.add_lut("look", other("look.cube"), Fingerprint::of(&cube).ok());
        let path = dir.join("edit.void");
        let mut f = ProjectFile::new(p);
        f.set_relative_paths(&path);
        file::write_atomic(&path, file::to_string(&f).as_bytes()).unwrap();
        path
    }

    #[test]
    fn opening_a_project_leaves_it_saved_with_no_undo_steps() {
        // A new project.
        let mut f = ProjectFile::new(Project::new(Rational::new(60, 1), 1920, 1080));
        let (s, h) = open(&mut f, None);
        assert_clean("new", &s, &h);
        // Old fixtures (their media is offline: missing is not a change).
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/fixtures");
        for v in [1, 10, 19] {
            let path = fixtures.join(format!("v{v}.void"));
            let mut f = file::load(&path).unwrap();
            let (s, h) = open(&mut f, Some(&path));
            assert_clean(&format!("v{v}"), &s, &h);
        }
        // A generated sample, opened through the plain path and through
        // other spellings of its folder.
        let dir = std::env::temp_dir().join(format!("void-open-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = generated_sample(&dir);
        for opened in [path.clone(), dir.join("sub").join("..").join("edit.void"), file::canonical(&path).unwrap()] {
            let mut f = file::load(&opened).unwrap();
            let (s, h) = open(&mut f, Some(&opened));
            assert_clean(&opened.display().to_string(), &s, &h);
            assert!(f.project.sources.iter().all(|s| s.path.is_file()));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn edits_and_restored_autosaves_are_unsaved() {
        let mut f = ProjectFile::new(Project::new(Rational::new(60, 1), 1920, 1080));
        let (mut s, _) = open(&mut f, None);
        s.touch(); // an edit's commit
        assert!(s.dirty());
        s.mark_saved();
        assert!(!s.dirty());
        let (_, unsaved) = open_state(&mut f, None, true);
        assert!(unsaved, "a restored autosave is unsaved work");
    }

    /// A failed autosave is reported once, and the autosave it was to replace
    /// (one just restored after a crash) stays until a write works.
    #[test]
    fn a_failed_autosave_is_reported_and_keeps_the_restored_one() {
        let dir = std::env::temp_dir().join(format!("void-autosave-fails-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("old.void");
        std::fs::write(&old, "the crashed session").unwrap();
        // A folder that can't be made stands in for a full disk.
        let blocked = dir.join("file");
        std::fs::write(&blocked, "").unwrap();
        let mut s = Session::new();
        let f = || Box::new(ProjectFile::new(Project::new(Rational::new(30, 1), 640, 360)));
        let write = |s: &Session, to: PathBuf| {
            s.writer.tx.send(Msg::Write(to, f())).unwrap();
            s.writer.tx.send(Msg::Replaced(old.clone())).unwrap();
            s.writer.flush(Duration::from_secs(10));
        };
        assert_eq!(s.autosave_problem(), None);
        write(&s, blocked.join("a.void"));
        assert!(s.autosave_problem().is_some_and(|e| e.contains("autosave")));
        assert_eq!(s.autosave_problem(), None, "said once");
        assert!(s.autosave_failed && old.exists());
        write(&s, dir.join("a.void"));
        assert_eq!(s.autosave_problem(), None);
        assert!(!s.autosave_failed && !old.exists() && dir.join("a.void").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn long_paths_lose_their_middle_and_keep_both_ends() {
        let w = |_: char| 1.0;
        assert_eq!(elide_middle("/home/me", 20.0, w), "/home/me");
        let short = elide_middle("/home/me/videos/projects/shorts", 11.0, w);
        assert_eq!(short.chars().count(), 11);
        assert!(short.starts_with("/home") && short.ends_with("shorts") || short.ends_with("horts"), "{short}");
        assert!(short.contains('…'));
        assert_eq!(elide_middle("abcdef", 0.5, w), "…");
    }
}

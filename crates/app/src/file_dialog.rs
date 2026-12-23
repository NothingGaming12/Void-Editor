//! Native file dialogs with fallbacks for setups without an XDG portal.
//!
//! Linux order: the XDG desktop portal (via `rfd`) when a portal is on the
//! session bus; otherwise `zenity` (GTK) or `kdialog`. If none is available
//! the caller's path field is the fallback (dialogs return `None`).
//! Windows: always `rfd` (the native `IFileDialog`).

use std::path::PathBuf;
use std::process::Command;

/// Should `rfd` show the dialog? Windows: always (native dialogs, no portal).
#[cfg(windows)]
fn portal_available() -> bool {
    true
}

/// Is an XDG desktop portal on the session bus? (Plain runit/seatd setups often lack one.)
#[cfg(not(windows))]
fn portal_available() -> bool {
    Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply",
            "--dest=org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus.NameHasOwner",
            "string:org.freedesktop.portal.Desktop",
        ])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("boolean true"))
}

fn has(tool: &str) -> bool {
    Command::new("which").arg(tool).output().is_ok_and(|o| o.status.success())
}

/// A file type a dialog offers: its name and extensions (lower case, no dot),
/// e.g. `("Void project", &["void"])`.
pub type Filter<'a> = (&'a str, &'a [&'a str]);

/// The project file type.
pub const PROJECT_FILTER: Filter<'static> = ("Void project", &[void_core::file::EXTENSION]);

/// Ask for a file to save to, of the type `filter` (the dialog lists it as
/// the file type, and the answer ends in its first extension).
pub fn save_file(title: &str, default: &std::path::Path, filter: Filter) -> Option<PathBuf> {
    let answer = if portal_available() {
        // Windows: without a filter `IFileDialog` lists only "All Files";
        // `rfd` also takes the first extension as the default one. The
        // portal shows it as the file type too.
        let mut d = rfd::FileDialog::new().set_title(title).add_filter(filter.0, filter.1);
        if let Some(dir) = default.parent() {
            d = d.set_directory(dir);
        }
        if let Some(name) = default.file_name() {
            d = d.set_file_name(name.to_string_lossy());
        }
        d.save_file()
    } else if has("zenity") {
        run(Command::new("zenity").args(zenity_save_args(title, default, filter)))
    } else if has("kdialog") {
        run(Command::new("kdialog").args(kdialog_save_args(title, default, filter)))
    } else {
        None
    };
    answer.map(|p| with_extension(p, filter))
}

/// `zenity` arguments of [`save_file`]: the one file type, and the
/// overwrite question (the portal and Windows dialogs ask it themselves).
fn zenity_save_args(title: &str, default: &std::path::Path, (name, exts): Filter) -> Vec<String> {
    let globs = exts.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(" ");
    let mut args: Vec<String> =
        ["--file-selection", "--save", "--confirm-overwrite", "--title", title, "--filename"].map(String::from).into();
    args.push(default.display().to_string());
    args.push(format!("--file-filter={name} | {globs}"));
    args
}

/// `kdialog` arguments of [`save_file`]: its filter is `Name (*.ext)`.
fn kdialog_save_args(title: &str, default: &std::path::Path, (name, exts): Filter) -> Vec<String> {
    let globs = exts.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(" ");
    let mut args: Vec<String> = ["--title", title, "--getsavefilename"].map(String::from).into();
    args.push(default.display().to_string());
    args.push(format!("{name} ({globs})"));
    args
}

/// `path` with the filter's first extension added when it has none of its
/// extensions (any case): `zenity` and `kdialog` return what was typed.
pub fn with_extension(mut path: PathBuf, (_, exts): Filter) -> PathBuf {
    let has = path.extension().is_some_and(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x)));
    if let Some(first) = exts.first().filter(|_| !has) {
        path.as_mut_os_string().push(format!(".{first}"));
    }
    path
}

/// Importable file extensions (lower case).
pub const VIDEO_EXTS: &[&str] = &["mp4", "mkv", "mov", "avi", "webm", "m4v"];
pub const AUDIO_EXTS: &[&str] = &["mp3", "wav", "opus", "ogg", "flac", "m4a", "aac"];
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif"];

/// Ask for media files to open.
pub fn open_files(title: &str) -> Vec<PathBuf> {
    let all: Vec<&str> = VIDEO_EXTS.iter().chain(AUDIO_EXTS).chain(IMAGE_EXTS).copied().collect();
    if portal_available() {
        return rfd::FileDialog::new()
            .set_title(title)
            .add_filter("Media", &all)
            .add_filter("Video", VIDEO_EXTS)
            .add_filter("Audio", AUDIO_EXTS)
            .add_filter("Images", IMAGE_EXTS)
            .add_filter("All files", &["*"])
            .pick_files()
            .unwrap_or_default();
    }
    let globs = |exts: &[&str]| {
        exts.iter().flat_map(|e| [format!("*.{e}"), format!("*.{}", e.to_uppercase())]).collect::<Vec<_>>().join(" ")
    };
    let out = if has("zenity") {
        Command::new("zenity")
            .args(["--file-selection", "--multiple", "--separator=\n", "--title", title])
            .arg(format!("--file-filter=Media | {}", globs(&all)))
            .arg(format!("--file-filter=Video | {}", globs(VIDEO_EXTS)))
            .arg(format!("--file-filter=Audio | {}", globs(AUDIO_EXTS)))
            .arg(format!("--file-filter=Images | {}", globs(IMAGE_EXTS)))
            .arg("--file-filter=All files | *")
            .output()
            .ok()
    } else if has("kdialog") {
        Command::new("kdialog")
            .args(["--title", title, "--getopenfilename", ".", "--multiple", "--separate-output"])
            .output()
            .ok()
    } else {
        None
    };
    out.filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect())
        .unwrap_or_default()
}

/// Ask for one file to open. `filter` is (name, extensions); `start` is the
/// folder (or a file in it) to start in.
pub fn open_file(title: &str, filter: Option<(&str, &[&str])>, start: Option<&std::path::Path>) -> Option<PathBuf> {
    let start_dir = start.map(|p| if p.is_dir() { p.to_path_buf() } else { p.parent().unwrap_or(p).to_path_buf() });
    if portal_available() {
        let mut d = rfd::FileDialog::new().set_title(title);
        if let Some((name, exts)) = filter {
            d = d.add_filter(name, exts);
        }
        d = d.add_filter("All files", &["*"]);
        if let Some(dir) = start_dir.filter(|d| d.is_dir()) {
            d = d.set_directory(dir);
        }
        return d.pick_file();
    }
    let start = start_dir.filter(|d| d.is_dir()).map(|d| format!("{}/", d.display())).unwrap_or_default();
    if has("zenity") {
        let mut cmd = Command::new("zenity");
        cmd.args(["--file-selection", "--title", title]);
        if !start.is_empty() {
            cmd.args(["--filename", &start]);
        }
        if let Some((name, exts)) = filter {
            let globs: Vec<String> = exts.iter().map(|e| format!("*.{e}")).collect();
            cmd.arg(format!("--file-filter={name} | {}", globs.join(" ")));
            cmd.arg("--file-filter=All files | *");
        }
        return run(&mut cmd);
    }
    if has("kdialog") {
        let filter = filter
            .map(|(name, exts)| {
                format!("{name} ({})", exts.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(" "))
            })
            .unwrap_or_default();
        let start = if start.is_empty() { ".".to_string() } else { start };
        return run(Command::new("kdialog").args(["--title", title, "--getopenfilename", &start, &filter]));
    }
    None
}

/// Ask for a folder.
pub fn pick_folder(title: &str, start: Option<&std::path::Path>) -> Option<PathBuf> {
    let start = start.filter(|d| d.is_dir());
    if portal_available() {
        let mut d = rfd::FileDialog::new().set_title(title);
        if let Some(dir) = start {
            d = d.set_directory(dir);
        }
        return d.pick_folder();
    }
    let start = start.map(|d| format!("{}/", d.display())).unwrap_or_default();
    if has("zenity") {
        let mut cmd = Command::new("zenity");
        cmd.args(["--file-selection", "--directory", "--title", title]);
        if !start.is_empty() {
            cmd.args(["--filename", &start]);
        }
        return run(&mut cmd);
    }
    if has("kdialog") {
        let start = if start.is_empty() { ".".to_string() } else { start };
        return run(Command::new("kdialog").args(["--title", title, "--getexistingdirectory", &start]));
    }
    None
}

fn run(cmd: &mut Command) -> Option<PathBuf> {
    let o = cmd.output().ok()?;
    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (o.status.success() && !s.is_empty()).then(|| PathBuf::from(s))
}

/// What a dialog's answer is for.
#[derive(Clone, Debug)]
pub enum Purpose {
    Import,
    OpenProject,
    /// Save the project there, then carry on with the pending action (if any).
    SaveProject(Option<crate::session::Pending>),
    /// Folder for the Export dialog.
    ExportFolder,
    /// Folder for the New Project dialog.
    ProjectFolder,
    /// Save the frame at this time as a PNG there.
    FramePng(void_core::Time),
    /// Save the markers as a chapters text file there.
    Chapters,
    /// Folder of the Sounds tab.
    SoundsFolder,
    /// Copy the chosen files into My sounds.
    AddSounds,
    /// Preferences > General: where the New Project dialog starts.
    ProjectsFolder,
    /// Preferences > Captions: the whisper models folder.
    ModelsFolder,
    /// Import the chosen `.cube` LUT.
    ImportLut,
    /// Point this LUT at the chosen file.
    LocateLut(void_core::LutId),
    /// Relink this source to the chosen file.
    Locate(void_core::SourceId),
    /// Preferences > Statistics: write the statistics as JSON there.
    StatsExport,
    /// Preferences > Appearance: check the chosen theme file and offer to add it.
    ImportTheme,
    /// Preferences > Appearance: write this theme there.
    ExportTheme(Box<crate::themes::ThemeData>),
}

impl Purpose {
    /// Whether the answer belongs to the project that was open when the
    /// dialog was shown (a frame time, a LUT or source id, an import into
    /// it). Such answers are dropped when another project is open by the
    /// time the dialog closes (audit bug 14); folder choices and Open Project
    /// are not tied to a project.
    pub fn project_bound(&self) -> bool {
        !matches!(
            self,
            Purpose::OpenProject
                | Purpose::ExportFolder
                | Purpose::ProjectFolder
                | Purpose::SoundsFolder
                | Purpose::AddSounds
                | Purpose::ProjectsFolder
                | Purpose::ModelsFolder
                | Purpose::StatsExport
                | Purpose::ImportTheme
                | Purpose::ExportTheme(_)
        )
    }
}

/// Keep `answer` (shown during project `shown_in`) if it is still for the
/// project open now (`current`); see [`Purpose::project_bound`].
pub fn still_current(answer: &Purpose, shown_in: u64, current: u64) -> bool {
    shown_in == current || !answer.project_bound()
}

/// Runs file dialogs on a worker thread so the window keeps repainting (and
/// the compositor never sees it as "not responding"). One dialog at a time;
/// answers are picked up with [`Dialogs::poll`] on a later frame.
pub struct Dialogs {
    tx: crossbeam_channel::Sender<(Purpose, Vec<PathBuf>, u64)>,
    rx: crossbeam_channel::Receiver<(Purpose, Vec<PathBuf>, u64)>,
    /// The project generation now (`EditorApp::generation`); answers carry
    /// the one they were asked in.
    pub generation: u64,
    open: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ctx: egui::Context,
}

impl Dialogs {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Self { tx, rx, generation: 0, open: Default::default(), ctx }
    }

    /// Show a dialog: `f` runs on a worker thread and returns the chosen paths
    /// (empty: cancelled).
    pub fn show(&self, purpose: Purpose, f: impl FnOnce() -> Vec<PathBuf> + Send + 'static) {
        use std::sync::atomic::Ordering;
        if self.open.swap(true, Ordering::Relaxed) {
            return;
        }
        let (tx, open, ctx, generation) = (self.tx.clone(), self.open.clone(), self.ctx.clone(), self.generation);
        std::thread::Builder::new()
            .name("file-dialog".into())
            .spawn(move || {
                // A panicking dialog counts as cancelled and must not leave
                // `open` set, which would block every later dialog (bug 3).
                let paths = void_media::guard::catch("the file dialog", f).unwrap_or_default();
                open.store(false, Ordering::Relaxed);
                let _ = tx.send((purpose, paths, generation));
                ctx.request_repaint();
            })
            .expect("spawn dialog thread");
    }

    /// An answer, if a dialog closed since the last call. `Err` carries
    /// an answer dropped because another project was opened meanwhile.
    pub fn poll(&self) -> Option<Result<(Purpose, Vec<PathBuf>), Purpose>> {
        let (purpose, paths, shown_in) = self.rx.try_recv().ok()?;
        Some(if still_current(&purpose, shown_in, self.generation) { Ok((purpose, paths)) } else { Err(purpose) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every save dialog path offers the one file type: Windows and the portal
    /// through `rfd`'s filter (else "All Files"), `zenity` and `kdialog`
    /// through their own flags; the answer gets its extension.
    #[test]
    fn save_dialogs_offer_the_file_type() {
        let default = std::path::Path::new("/v/Untitled.void");
        let z = zenity_save_args("Save project", default, PROJECT_FILTER);
        assert!(z.contains(&"--file-filter=Void project | *.void".to_string()), "{z:?}");
        assert!(z.contains(&"--confirm-overwrite".to_string()));
        assert!(z.contains(&"/v/Untitled.void".to_string()));
        let k = kdialog_save_args("Save project", default, PROJECT_FILTER);
        assert_eq!(k.last().unwrap(), "Void project (*.void)");
        assert_eq!(k[k.len() - 2], "/v/Untitled.void");
        let png = ("PNG image", &["png"][..]);
        assert_eq!(with_extension("/v/a".into(), PROJECT_FILTER), PathBuf::from("/v/a.void"));
        assert_eq!(with_extension("/v/a.void".into(), PROJECT_FILTER), PathBuf::from("/v/a.void"));
        assert_eq!(with_extension("/v/a.VOID".into(), PROJECT_FILTER), PathBuf::from("/v/a.VOID"));
        assert_eq!(with_extension("/v/a.b".into(), PROJECT_FILTER), PathBuf::from("/v/a.b.void"));
        assert_eq!(with_extension("/v/shot".into(), png), PathBuf::from("/v/shot.png"));
    }

    /// Audit bug 14: an answer for a project that was closed meanwhile is
    /// dropped; folder choices and Open Project still count.
    #[test]
    fn stale_project_answers_are_dropped() {
        let frame = Purpose::FramePng(void_core::Time::ZERO);
        assert!(still_current(&frame, 3, 3));
        assert!(!still_current(&frame, 2, 3), "asked in project 2, answered in 3");
        for bound in [Purpose::Import, Purpose::LocateLut(1), Purpose::Locate(1), Purpose::Chapters, Purpose::ImportLut]
        {
            assert!(bound.project_bound() && !still_current(&bound, 0, 1), "{bound:?}");
        }
        for free in [Purpose::OpenProject, Purpose::ExportFolder, Purpose::SoundsFolder, Purpose::ModelsFolder] {
            assert!(!free.project_bound() && still_current(&free, 0, 1), "{free:?}");
        }
    }
}

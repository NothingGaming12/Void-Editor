//! Installing an update the user asked for: how this copy was installed, the
//! download and its checks, and putting the new version in place.
//!
//! | Copy | What "Update now" does |
//! |---|---|
//! | AppImage | replaces the AppImage file itself, under the same name |
//! | Windows installer | runs the new installer silently over the old version |
//! | anything else | nothing: shows the command or the release page |
//!
//! The order is what keeps a failure harmless: everything is downloaded into
//! a private folder and checked against the release's `SHA256SUMS` first; an
//! AppImage must then also start and name its version. Only after that, and
//! only when the editor is about to close with nothing unsaved, is the
//! installed copy touched. See `restart` for what happens after the restart.

use super::source::{GetError, Source};
use super::{is_newer, sha256};
use parking_lot::Mutex;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// No release file comes near this (the installer is about 85 MB).
const MAX_BYTES: u64 = 600 << 20;
/// `SHA256SUMS` is about 1 KB.
const MAX_SUMS_BYTES: u64 = 256 << 10;
/// How long the new AppImage may take to print its version.
const TRIAL_LIMIT: Duration = Duration::from_secs(60);

// ---------------------------------------------------------- how it was installed

/// How the running copy was installed.
// Each system detects its own kinds only.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The AppImage file that is running.
    AppImage(PathBuf),
    /// The Windows installer, into this folder (winget uses the same installer).
    Installer(PathBuf),
    /// The Windows zip.
    Portable,
    Scoop,
    /// An Arch package of this name.
    Pacman(&'static str),
    /// Some other package under `/usr`.
    System,
    /// Built from source, or not known.
    Source,
}

/// What to tell a copy that cannot update itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manual {
    pub text: &'static str,
    /// A command to copy, if there is one.
    pub command: Option<String>,
}

impl Kind {
    /// How to update by hand; `None` when "Update now" works.
    pub fn manual(&self) -> Option<Manual> {
        let (text, command) = match self {
            Kind::AppImage(_) | Kind::Installer(_) => return None,
            Kind::Portable => ("This is the portable version. Download the new zip from the release page.", None),
            Kind::Scoop => {
                ("This copy was installed with Scoop. Update it with:", Some("scoop update void-editor".into()))
            }
            Kind::Pacman(name) => (
                "This copy is an Arch package. Update it with your AUR helper, for example:",
                Some(format!("yay -S {name}")),
            ),
            Kind::System => ("This copy was installed by your system's package manager. Update it there.", None),
            Kind::Source => {
                ("This copy was built from source. Get the new source or a download from the release page.", None)
            }
        };
        Some(Manual { text, command })
    }
}

/// How this copy was installed (looked up once).
pub fn kind() -> &'static Kind {
    static KIND: std::sync::OnceLock<Kind> = std::sync::OnceLock::new();
    KIND.get_or_init(|| {
        let exe = std::env::current_exe().unwrap_or_default();
        let kind = detect(&exe);
        log::debug!("installed as {kind:?}");
        kind
    })
}

/// Built by cargo and run from its target folder.
fn in_target_folder(exe: &Path) -> bool {
    let parent = exe.parent();
    parent.and_then(Path::file_name).is_some_and(|n| n == "release" || n == "debug")
        && parent.is_some_and(|p| p.join("deps").is_dir())
}

#[cfg(not(windows))]
fn detect(exe: &Path) -> Kind {
    let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(k) = appimage(exe, var("APPIMAGE"), var("APPDIR")) {
        return k;
    }
    if in_target_folder(exe) || !(exe.starts_with("/usr") || exe.starts_with("/opt")) || exe.starts_with("/usr/local") {
        return Kind::Source;
    }
    pacman_package(Path::new("/var/lib/pacman/local")).map_or(Kind::System, Kind::Pacman)
}

/// The AppImage `exe` runs from. `APPIMAGE` alone proves nothing: a program
/// started from another AppImage (a terminal, say) inherits it, so `exe` must
/// lie in the folder that AppImage is mounted at.
#[cfg_attr(windows, allow(dead_code))]
fn appimage(exe: &Path, file: Option<PathBuf>, mount: Option<PathBuf>) -> Option<Kind> {
    let (file, mount) = (file?, mount?);
    let mount = mount.canonicalize().unwrap_or(mount);
    let exe = exe.canonicalize().unwrap_or_else(|_| exe.to_path_buf());
    if !exe.starts_with(&mount) || !file.is_file() {
        return None;
    }
    // A link to the AppImage keeps pointing at the replaced file.
    Some(Kind::AppImage(file.canonicalize().unwrap_or(file)))
}

/// Which of this project's packages pacman's database lists.
#[cfg_attr(windows, allow(dead_code))]
fn pacman_package(db: &Path) -> Option<&'static str> {
    let names: Vec<String> =
        std::fs::read_dir(db).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    if names.iter().any(|n| n.starts_with("void-editor-git-")) {
        return Some("void-editor-git");
    }
    let plain =
        |n: &String| n.strip_prefix("void-editor-").is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()));
    names.iter().any(plain).then_some("void-editor")
}

#[cfg(windows)]
fn detect(exe: &Path) -> Kind {
    let dir = exe.parent().unwrap_or(Path::new("")).to_path_buf();
    if in_target_folder(exe) {
        return Kind::Source;
    }
    if in_scoop(exe) {
        return Kind::Scoop;
    }
    let same = |a: &Path, b: &Path| match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if dir.join("unins000.exe").is_file() && installed_folder().is_some_and(|d| same(&d, &dir)) {
        return Kind::Installer(dir);
    }
    if dir.join("THIRD-PARTY-LICENSES.md").is_file() { Kind::Portable } else { Kind::Source }
}

/// `…\scoop\apps\void-editor\…`: Scoop's layout, wherever its root is.
#[cfg_attr(not(windows), allow(dead_code))]
fn in_scoop(exe: &Path) -> bool {
    let parts: Vec<String> = exe.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
    parts.windows(2).any(|w| w == ["apps", "void-editor"])
        && exe.ancestors().any(|d| {
            d.join("manifest.json").is_file() || d.file_name().is_some_and(|n| n.eq_ignore_ascii_case("scoop"))
        })
}

/// `AppGuid` in scripts/installer/void-editor.iss.
macro_rules! app_guid {
    () => {
        "CAFEB311-6B70-4ACA-BA6C-92A0FC4E9B10"
    };
}
pub(super) use app_guid;

/// Where the installer's entry in the registry says it installed to.
#[cfg(windows)]
fn installed_folder() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    const KEY: &str = concat!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{", app_guid!(), "}_is1");
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name) = (wide(KEY), wide("InstallLocation"));
    let mut buf = [0u16; 1024];
    let mut bytes = size_of_val(&buf) as u32;
    // SAFETY: NUL-terminated strings, and a buffer whose size in bytes is passed.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if r != 0 {
        return None;
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    (len > 0).then(|| PathBuf::from(std::ffi::OsString::from_wide(&buf[..len])))
}

// ------------------------------------------------------------------ names, sums

/// The version of `tag` (`v1.2.0` is `1.2.0`), when it is safe to build file
/// names and addresses from.
fn version_of(tag: &str) -> Option<&str> {
    super::Version::parse(tag)?;
    let v = tag.strip_prefix(['v', 'V']).unwrap_or(tag);
    v.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c)).then_some(v)
}

/// The release file `kind` installs.
fn asset(kind: &Kind, version: &str) -> Option<String> {
    match kind {
        Kind::AppImage(_) => Some(format!("void-editor-{version}-x86_64.AppImage")),
        Kind::Installer(_) => Some(format!("void-editor-{version}-windows-x64-setup.exe")),
        _ => None,
    }
}

/// The checksum `SHA256SUMS` lists for `name`: the one line naming exactly
/// it. `None` without one, or when two lines disagree.
fn listed_sum(sums: &str, name: &str) -> Option<String> {
    let mut found: Option<String> = None;
    for line in sums.lines() {
        let Some((sum, file)) = line.split_once(' ') else { continue };
        // "<sum>  name" (text) or "<sum> *name" (binary).
        if file.strip_prefix([' ', '*']) != Some(name) {
            continue;
        }
        if sum.len() != 64 || !sum.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let sum = sum.to_ascii_lowercase();
        if found.as_ref().is_some_and(|f| *f != sum) {
            return None;
        }
        found = Some(sum);
    }
    found
}

// ------------------------------------------------------------------- the worker

/// A verified update, ready to be put in place when the editor closes.
/// Dropping it removes what was downloaded.
#[derive(Debug)]
pub struct Prepared {
    pub tag: String,
    pub(super) how: How,
    /// The private download folder, removed on drop.
    _dir: Scratch,
}

#[derive(Debug)]
pub(super) enum How {
    /// `staged` lies next to `target`, so replacing it is one rename.
    AppImage { staged: Staged, target: PathBuf },
    /// `_held` keeps the checked file from being changed until it runs.
    #[cfg_attr(not(windows), allow(dead_code))]
    Installer { setup: PathBuf, _held: File },
}

/// What the updater is doing.
#[derive(Clone, Debug, Default)]
pub enum Stage {
    #[default]
    Idle,
    /// Bytes so far, and in all when known.
    Downloading(u64, Option<u64>),
    Checking,
    /// Waiting for the editor to be closed and restarted.
    Ready(Arc<Mutex<Option<Prepared>>>),
    Failed(String),
}

impl Stage {
    pub fn working(&self) -> bool {
        matches!(self, Stage::Downloading(..) | Stage::Checking)
    }
}

/// The updater: at most one job, in the background, polled by the UI.
#[derive(Default)]
pub struct Installer {
    stage: Arc<Mutex<Stage>>,
    /// When the UI first saw [`Stage::Ready`].
    ready_since: Option<Instant>,
    cancel: Arc<AtomicBool>,
}

impl Installer {
    pub fn stage(&self) -> Stage {
        self.stage.lock().clone()
    }

    /// How long the update has been ready ([`Stage::Ready`]), from the first call.
    pub fn ready_for(&mut self, now: Instant) -> Duration {
        now.duration_since(*self.ready_since.get_or_insert(now))
    }

    /// Start updating to `tag`. Ignored while a job runs.
    pub fn start(&mut self, tag: &str, ctx: &egui::Context) {
        self.start_with(source(), kind().clone(), tag, env!("CARGO_PKG_VERSION"), ctx.clone());
    }

    fn start_with(&mut self, source: Arc<dyn Source>, kind: Kind, tag: &str, running: &str, ctx: egui::Context) {
        if self.stage.lock().working() {
            return;
        }
        // A fresh pair: a cancelled job still winding down keeps its own.
        *self = Self::default();
        *self.stage.lock() = Stage::Downloading(0, None);
        let (stage, cancel) = (self.stage.clone(), self.cancel.clone());
        let on_panic = self.stage.clone();
        let (tag, running) = (tag.to_string(), running.to_string());
        let spawned = void_media::guard::spawn_with(
            "update-install",
            "the update",
            move || {
                let report = |s: Stage| {
                    *stage.lock() = s;
                    ctx.request_repaint();
                };
                let folder = downloads_folder();
                super::journal::note(&folder, &format!("update from {running} to {tag} ({kind:?})"));
                let result = prepare(&*source, &kind, &tag, &running, &folder, &report, &cancel);
                super::journal::note(
                    &folder,
                    &match &result {
                        Ok(_) => "downloaded and checked".to_string(),
                        Err(GetError::Cancelled) => "cancelled".into(),
                        Err(GetError::Failed(e)) => format!("failed, nothing was changed: {e}"),
                    },
                );
                report(match result {
                    Ok(_) if cancel.load(Ordering::SeqCst) => Stage::Idle,
                    Ok(p) => Stage::Ready(Arc::new(Mutex::new(Some(p)))),
                    Err(GetError::Cancelled) => Stage::Idle,
                    Err(GetError::Failed(e)) => {
                        log::warn!("update to {tag}: {e}");
                        Stage::Failed(e)
                    }
                });
            },
            move |e| *on_panic.lock() = Stage::Failed(e.to_string()),
        );
        if let Err(e) = spawned {
            *self.stage.lock() = Stage::Failed(format!("Couldn't start the update: {e}"));
        }
    }

    /// Stop, and throw away what was downloaded. Nothing was installed yet.
    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        // The job, if any, keeps the old stage and ends on its own.
        *self = Self::default();
    }

    pub fn fail(&mut self, why: String) {
        log::warn!("update: {why}");
        *self.stage.lock() = Stage::Failed(why);
    }
}

/// Where the files come from. Release builds: GitHub, always.
fn source() -> Arc<dyn Source> {
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("VOID_UPDATE_SOURCE") {
        return Arc::new(super::source::Folder(dir.into()));
    }
    Arc::new(super::source::GitHub)
}

/// `<local data>/updates`: the download folders and the restart record.
pub fn downloads_folder() -> PathBuf {
    void_media::paths::local_data().unwrap_or_else(|| std::env::temp_dir().join("void-editor")).join("updates")
}

/// Download, check and stage the update to `tag`. Nothing installed changes.
fn prepare(
    source: &dyn Source,
    kind: &Kind,
    tag: &str,
    running: &str,
    folder: &Path,
    report: &dyn Fn(Stage),
    cancel: &AtomicBool,
) -> Result<Prepared, GetError> {
    let fail = |e: String| GetError::Failed(e);
    let version = version_of(tag).ok_or_else(|| fail(format!("\"{tag}\" is not a version this updater knows.")))?;
    if !is_newer(tag, running) {
        return Err(fail(format!("Version {version} is not newer than the one you have ({running}).")));
    }
    let name = asset(kind, version).ok_or_else(|| fail("This copy can't update itself.".into()))?;
    // Before downloading anything: can the result be written at all?
    let mut staged = None;
    match kind {
        Kind::AppImage(target) => staged = Some(Staged::beside(target).map_err(fail)?),
        Kind::Installer(dir) => {
            writable(dir).map_err(|e| fail(format!("The folder {} can't be written to ({e}).", dir.display())))?
        }
        _ => {}
    }
    let dir = Scratch::new(folder).map_err(|e| fail(format!("Couldn't create a folder for the download: {e}")))?;
    let sums = dir.0.join("SHA256SUMS");
    source.get(tag, "SHA256SUMS", &sums, MAX_SUMS_BYTES, &|_, _| {}, cancel)?;
    let sums = std::fs::read(&sums).map_err(|e| fail(e.to_string()))?;
    let want = listed_sum(&String::from_utf8_lossy(&sums), &name)
        .ok_or_else(|| fail(format!("The release's checksum file doesn't list {name}, so it can't be checked.")))?;
    let file = dir.0.join(&name);
    source.get(tag, &name, &file, MAX_BYTES, &|done, total| report(Stage::Downloading(done, total)), cancel)?;
    report(Stage::Checking);
    let damaged = || fail("The download is damaged or incomplete (its checksum is wrong). Nothing was changed.".into());
    let how = match kind {
        Kind::AppImage(target) => {
            let staged = staged.expect("made above");
            staged.fill(&file, target).map_err(|e| fail(format!("Couldn't write next to the AppImage: {e}")))?;
            // The copy that will be installed is the one that is checked.
            let sum = File::open(&staged.0).and_then(sha256::of_reader).map_err(|e| fail(e.to_string()))?;
            if sum != want {
                return Err(damaged());
            }
            trial(&staged.0, version, cancel)?;
            How::AppImage { staged, target: target.clone() }
        }
        _ => {
            let held = open_held(&file).map_err(|e| fail(e.to_string()))?;
            if sha256::of_reader(&held).map_err(|e| fail(e.to_string()))? != want {
                return Err(damaged());
            }
            How::Installer { setup: file, _held: held }
        }
    };
    if cancel.load(Ordering::SeqCst) {
        return Err(GetError::Cancelled);
    }
    Ok(Prepared { tag: tag.to_string(), how, _dir: dir })
}

/// Open for reading so that, on Windows, nobody can write or delete the file
/// while it is open.
fn open_held(file: &Path) -> std::io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        o.share_mode(FILE_SHARE_READ);
    }
    o.open(file)
}

/// A file can be created in `dir`.
fn writable(dir: &Path) -> std::io::Result<()> {
    let probe = dir.join(format!(".void-editor-write-test-{}", std::process::id()));
    OpenOptions::new().write(true).create_new(true).open(&probe)?;
    std::fs::remove_file(&probe)
}

/// Run the new AppImage with `--version`: it must start on this system (a
/// newer one may need a newer glibc) and be the version the release says.
fn trial(image: &Path, version: &str, cancel: &AtomicBool) -> Result<(), GetError> {
    use std::io::Read;
    let fail = |why: String| {
        GetError::Failed(format!("The new version doesn't start on this system ({why}). Nothing was changed."))
    };
    let mut cmd = void_media::process::command(image);
    super::restart::clean_environment(&mut cmd);
    cmd.arg("--version");
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    let mut child = void_media::process::spawn_tied(&mut cmd).map_err(|e| fail(e.to_string()))?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if cancel.load(Ordering::SeqCst) || started.elapsed() > TRIAL_LIMIT => {
                let _ = child.kill();
                let _ = child.wait();
                let cancelled = cancel.load(Ordering::SeqCst);
                return Err(if cancelled { GetError::Cancelled } else { fail("it doesn't answer".into()) });
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(fail(e.to_string())),
        }
    };
    let mut out = String::new();
    if let Some(o) = child.stdout.take() {
        let _ = o.take(4096).read_to_string(&mut out);
    }
    if !status.success() {
        return Err(fail(status.to_string()));
    }
    if out.trim() != format!("void-editor {version}") {
        return Err(fail("it names another version".into()));
    }
    Ok(())
}

/// A private folder, removed with everything in it when dropped.
#[derive(Debug)]
struct Scratch(PathBuf);

impl Scratch {
    fn new(parent: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(parent)?;
        clean_stale(parent);
        let dir = parent.join(format!("{SCRATCH}{}-{}", std::process::id(), unique()));
        #[allow(unused_mut)]
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b.create(&dir)?; // fails if it exists: never someone else's
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const SCRATCH: &str = "download-";

/// Remove download folders of editors that are gone.
pub(super) fn clean_stale(parent: &Path) {
    for e in std::fs::read_dir(parent).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let pid = name.strip_prefix(SCRATCH).and_then(|n| n.split('-').next()?.parse::<u32>().ok());
        if pid.is_some_and(|p| p != std::process::id() && !void_media::process::process_alive(p)) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// A name part no other call gives (within this process; the pid does the rest).
fn unique() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

/// The new AppImage next to the old one, removed when dropped unless it was
/// moved into place.
#[derive(Debug)]
pub(super) struct Staged(pub PathBuf);

impl Staged {
    /// An empty file next to `target`: proof that its folder can be written.
    fn beside(target: &Path) -> Result<Self, String> {
        let dir = target.parent().unwrap_or(Path::new("/"));
        let path = dir.join(format!(".void-editor-update-{}-{}", std::process::id(), unique()));
        let mut o = OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        o.open(&path).map_err(|e| {
            format!(
                "The folder {} can't be written to ({e}). Move the AppImage to a folder of your own, or download \
                 the new version from the release page.",
                dir.display()
            )
        })?;
        Ok(Self(path))
    }

    /// Copy `file` in, with `target`'s permissions plus "executable".
    fn fill(&self, file: &Path, target: &Path) -> std::io::Result<()> {
        let mut out = OpenOptions::new().write(true).truncate(true).open(&self.0)?;
        std::io::copy(&mut File::open(file)?, &mut out)?;
        out.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(target)?.permissions().mode() & 0o777;
            std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(mode | 0o500))?;
        }
        let _ = target;
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The old version kept next to `target` until the new one has started.
pub(super) fn backup_path(target: &Path) -> PathBuf {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    target.with_file_name(format!(".{name}.previous"))
}

/// Put `staged` in `target`'s place, keeping the old file as [`backup_path`].
/// `target` names a whole AppImage at every moment: the old one until the
/// rename, the new one after it.
pub(super) fn swap(staged: &Path, target: &Path) -> Result<PathBuf, String> {
    let backup = backup_path(target);
    let _ = std::fs::remove_file(&backup);
    // A second name for the old file; a copy where links don't exist.
    if std::fs::hard_link(target, &backup).is_err()
        && let Err(e) = std::fs::copy(target, &backup)
    {
        let _ = std::fs::remove_file(&backup);
        return Err(format!("Couldn't keep a backup of the old version: {e}. Nothing was changed."));
    }
    if let Err(e) = std::fs::rename(staged, target) {
        let _ = std::fs::remove_file(&backup);
        return Err(format!("Couldn't replace {}: {e}. Nothing was changed.", target.display()));
    }
    Ok(backup)
}

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;

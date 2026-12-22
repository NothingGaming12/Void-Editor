//! The last step of an update, and the first moments of the new version.
//!
//! [`apply`] runs when nothing is unsaved and the editor is about to close:
//! an AppImage is replaced (the old file is kept as a backup), the Windows
//! installer is started and waits for the editor to exit. A small record in
//! the data folder says what was attempted. The next start reads it:
//!
//! - **The new version runs:** once its window has been up for a few seconds
//!   the backup and the record go ([`confirm`]).
//! - **The new version starts but never gets that far**, [`MAX_STARTS`]
//!   times: the next start puts the old AppImage back and runs it. (A new
//!   version that can't run at all was already refused by `install`'s trial.)
//! - **The old version runs again** (the installer failed or was blocked, or
//!   the AppImage was put back): it says so.

use super::install::{self, How, Kind, Prepared};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Starts without a [`confirm`] after which the old version is put back.
const MAX_STARTS: u32 = 2;
/// How long the new version's window must have been up.
pub const CONFIRM_AFTER: Duration = Duration::from_secs(5);

/// What the last update attempted.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
struct Record {
    from: String,
    to: String,
    /// The replaced AppImage (empty: the Windows installer).
    appimage: Option<PathBuf>,
    /// The project to open again.
    reopen: Option<PathBuf>,
    starts: u32,
    rolled_back: bool,
}

fn record_path(folder: &Path) -> PathBuf {
    folder.join("pending.toml")
}

impl Record {
    fn read(folder: &Path) -> Option<Self> {
        toml::from_str(&std::fs::read_to_string(record_path(folder)).ok()?).ok()
    }

    fn write(&self, folder: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(folder)?;
        let text = toml::to_string(self).map_err(std::io::Error::other)?;
        void_core::file::write_atomic(&record_path(folder), text.as_bytes())
    }

    fn remove(folder: &Path) {
        let _ = std::fs::remove_file(record_path(folder));
    }
}

/// What a start after an update has to do.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Startup {
    /// The project that was open before the restart.
    pub reopen: Option<PathBuf>,
    /// Shown in the status bar.
    pub message: Option<String>,
    /// A version that didn't work here: don't offer it by pop-up again.
    pub skip: Option<String>,
    /// Call [`confirm`] once the window has been up for [`CONFIRM_AFTER`].
    pub confirm: bool,
}

/// The program to start once this one has closed ([`relaunch`]).
static NEXT: parking_lot::Mutex<Option<PathBuf>> = parking_lot::Mutex::new(None);

/// Put `prepared` in place. On `Ok` the editor must close at once; on `Err`
/// (in words for the user) the installed copy is as it was.
pub fn apply(prepared: Prepared, reopen: Option<PathBuf>) -> Result<(), String> {
    apply_in(&install::downloads_folder(), prepared, reopen, env!("CARGO_PKG_VERSION"))
}

fn apply_in(folder: &Path, prepared: Prepared, reopen: Option<PathBuf>, running: &str) -> Result<(), String> {
    let to = prepared.tag.trim_start_matches(['v', 'V']).to_string();
    let mut record = Record { from: running.into(), to, reopen, ..Default::default() };
    if let How::AppImage { target, .. } = &prepared.how {
        record.appimage = Some(target.clone());
    }
    record.write(folder).map_err(|e| format!("Couldn't prepare the restart: {e}. Nothing was changed."))?;
    let done = match &prepared.how {
        How::AppImage { staged, target } => {
            install::swap(&staged.0, target).map(|_| *NEXT.lock() = Some(target.clone()))
        }
        How::Installer { setup, .. } => run_setup(setup, &folder.join("setup.log")),
    };
    if done.is_err() {
        Record::remove(folder);
        return done;
    }
    if matches!(prepared.how, How::Installer { .. }) {
        // The setup program is running from the download folder; a later start removes it.
        std::mem::forget(prepared);
    }
    Ok(())
}

/// Start the installer. It waits for the editor to close, installs over the
/// old version without questions and starts the editor again, the old one if
/// it failed (`/UPDATE=1`, scripts/installer/void-editor.iss). It is not tied
/// to the editor's life, and needs no administrator rights.
fn run_setup(setup: &Path, log: &Path) -> Result<(), String> {
    let mut cmd = void_media::process::command(setup);
    cmd.args(setup_arguments(log));
    if let Some(d) = setup.parent() {
        cmd.current_dir(d);
    }
    cmd.spawn().map(|_| ()).map_err(|e| {
        // ERROR_ELEVATION_REQUIRED, ERROR_CANCELLED, ERROR_ACCESS_DENIED / virus found.
        let why = match e.raw_os_error() {
            Some(740 | 1223) => "Windows asked for permission and it was not given".to_string(),
            Some(5 | 225 | 1260) => "Windows or an antivirus program blocked it".to_string(),
            _ => e.to_string(),
        };
        format!("Couldn't start the installer: {why}. Nothing was changed.")
    })
}

fn setup_arguments(log: &Path) -> Vec<std::ffi::OsString> {
    let mut log_arg = std::ffi::OsString::from("/LOG=");
    log_arg.push(log);
    vec!["/VERYSILENT".into(), "/SUPPRESSMSGBOXES".into(), "/NORESTART".into(), "/UPDATE=1".into(), log_arg]
}

/// Call after the window closed: start the new AppImage, if one was put in
/// place. If even that fails, the old one is put back and started.
pub fn relaunch() {
    let Some(target) = NEXT.lock().take() else { return };
    if let Err(e) = start(&target) {
        log::error!("the updated editor didn't start: {e}");
        if put_back(&install::downloads_folder(), &target) {
            let _ = start(&target);
        }
    }
}

fn start(program: &Path) -> std::io::Result<()> {
    let mut cmd = Command::new(program);
    clean_environment(&mut cmd);
    cmd.stdin(std::process::Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    cmd.spawn().map(|_| ())
}

/// Remove what the running AppImage added to the environment (AppRun and the
/// AppImage runtime), so the next one doesn't look into the old one's mount.
pub(super) fn clean_environment(cmd: &mut Command) {
    let Some(mount) = std::env::var_os("APPDIR").map(PathBuf::from) else { return };
    if let Some(path) = std::env::var_os("PATH") {
        let kept = std::env::split_paths(&path).filter(|p| !p.starts_with(&mount));
        if let Ok(p) = std::env::join_paths(kept) {
            cmd.env("PATH", p);
        }
    }
    for v in ["APPIMAGE", "APPDIR", "ARGV0", "OWD", "ESPEAK_DATA_PATH"] {
        cmd.env_remove(v);
    }
}

/// The old AppImage back in `target`'s place, and the record saying so.
fn put_back(folder: &Path, target: &Path) -> bool {
    let backup = install::backup_path(target);
    if let Err(e) = std::fs::rename(&backup, target) {
        log::error!("couldn't put {} back: {e}", backup.display());
        return false;
    }
    if let Some(mut r) = Record::read(folder) {
        r.rolled_back = true;
        let _ = r.write(folder);
    }
    true
}

/// Call early in `main` (not in benches and screenshots). Returns what the
/// editor should do about the last update; does not return when the old
/// version has to be put back and started instead.
pub fn startup() -> Startup {
    let folder = install::downloads_folder();
    install::clean_stale(&folder);
    let image = match install::kind() {
        Kind::AppImage(p) => Some(p.as_path()),
        _ => None,
    };
    match startup_in(&folder, image, env!("CARGO_PKG_VERSION")) {
        Step::Go(s) => s,
        Step::Restart(target) => match start(&target) {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                log::error!("couldn't start the previous version: {e}");
                Startup::default()
            }
        },
    }
}

#[derive(Debug, PartialEq)]
enum Step {
    Go(Startup),
    /// The old version was put back at this path: run it instead.
    Restart(PathBuf),
}

fn startup_in(folder: &Path, image: Option<&Path>, running: &str) -> Step {
    let Some(mut r) = Record::read(folder) else { return Step::Go(Startup::default()) };
    // Another copy's update (a second AppImage, a source build): not ours.
    if r.appimage.as_deref() != image {
        return Step::Go(Startup::default());
    }
    if running != r.to {
        Record::remove(folder);
        if running != r.from {
            return Step::Go(Startup::default()); // replaced by hand since
        }
        let message = if r.rolled_back {
            format!("Version {} didn't start properly, so {} was put back.", r.to, r.from)
        } else {
            format!(
                "The update to {} was not installed; you still have {}. Try again, or use the release page.",
                r.to, r.from
            )
        };
        let skip = r.rolled_back.then(|| format!("v{}", r.to));
        return Step::Go(Startup { reopen: r.reopen, message: Some(message), skip, confirm: false });
    }
    if let Some(target) = image
        && r.starts >= MAX_STARTS
        && put_back(folder, target)
    {
        return Step::Restart(target.to_path_buf());
    }
    let first = r.starts == 0;
    r.starts += 1;
    if let Err(e) = r.write(folder) {
        log::warn!("update record: {e}");
    }
    let message = first.then(|| format!("Updated to version {}.", r.to));
    // Only the first time: a project the new version can't open must not be tried again.
    Step::Go(Startup { reopen: r.reopen.filter(|_| first), message, skip: None, confirm: true })
}

/// The new version works: forget the update and remove the old version.
pub fn confirm() {
    confirm_in(&install::downloads_folder());
}

fn confirm_in(folder: &Path) {
    if let Some(target) = Record::read(folder).and_then(|r| r.appimage) {
        let _ = std::fs::remove_file(install::backup_path(&target));
    }
    Record::remove(folder);
    install::clean_stale(folder);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("void-restart-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// An AppImage at `<dir>/app` swapped from "old" to "new", as `apply` leaves it.
    fn updated(dir: &Path) -> PathBuf {
        let target = dir.join("app");
        std::fs::write(&target, "old").unwrap();
        std::fs::write(dir.join("staged"), "new").unwrap();
        install::swap(&dir.join("staged"), &target).unwrap();
        let r = Record {
            from: "1.1.0".into(),
            to: "1.2.0".into(),
            appimage: Some(target.clone()),
            reopen: Some("/p/a.void".into()),
            ..Default::default()
        };
        r.write(dir).unwrap();
        target
    }

    #[test]
    fn a_working_update_is_confirmed_and_the_backup_removed() {
        let d = scratch("ok");
        let target = updated(&d);
        let Step::Go(s) = startup_in(&d, Some(&target), "1.2.0") else { panic!() };
        assert_eq!(s.reopen.as_deref(), Some(Path::new("/p/a.void")));
        assert!(s.confirm && s.message.unwrap().contains("1.2.0") && s.skip.is_none());
        assert!(install::backup_path(&target).exists(), "kept until the new version has run");
        confirm_in(&d);
        assert!(!install::backup_path(&target).exists() && !record_path(&d).exists());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(startup_in(&d, Some(&target), "1.2.0"), Step::Go(Startup::default()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_version_that_keeps_dying_is_rolled_back() {
        let d = scratch("rollback");
        let target = updated(&d);
        for n in 0..MAX_STARTS {
            let Step::Go(s) = startup_in(&d, Some(&target), "1.2.0") else { panic!("start {n}") };
            assert_eq!(s.reopen.is_some(), n == 0, "the project is reopened once only");
        }
        assert_eq!(startup_in(&d, Some(&target), "1.2.0"), Step::Restart(target.clone()));
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "old", "the old version is back");
        let Step::Go(s) = startup_in(&d, Some(&target), "1.1.0") else { panic!() };
        assert!(s.message.unwrap().contains("put back") && !s.confirm);
        assert_eq!(s.skip.as_deref(), Some("v1.2.0"));
        assert!(!record_path(&d).exists(), "said once");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_failed_installer_is_reported_by_the_old_version() {
        let d = scratch("failed");
        let r = Record { from: "1.1.0".into(), to: "1.2.0".into(), ..Default::default() };
        r.write(&d).unwrap();
        let Step::Go(s) = startup_in(&d, None, "1.1.0") else { panic!() };
        assert!(s.message.unwrap().contains("not installed") && s.skip.is_none());
        // And a record of another copy, or a damaged one, is left out of it.
        updated(&d);
        assert_eq!(startup_in(&d, None, "1.2.0"), Step::Go(Startup::default()));
        std::fs::write(record_path(&d), "\u{1}not toml").unwrap();
        assert_eq!(startup_in(&d, None, "1.2.0"), Step::Go(Startup::default()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_installer_runs_silently_in_update_mode() {
        let a = setup_arguments(Path::new("C:\\a b\\setup.log"));
        assert!(a.contains(&"/VERYSILENT".into()) && a.contains(&"/UPDATE=1".into()));
        assert_eq!(a.last().unwrap(), "/LOG=C:\\a b\\setup.log");
    }
}

//! Update tests on throwaway files and folders: no network, never a real installation.

use super::super::source::Folder;
use super::*;

struct Fixture {
    root: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(self.root.join("apps"), std::fs::Permissions::from_mode(0o755));
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const NAME: &str = "void-editor-1.2.0-x86_64.AppImage";
/// A stand-in for the new AppImage: it answers `--version`.
const NEW: &str = "#!/bin/sh\necho void-editor 1.2.0\n";

impl Fixture {
    /// `<root>/release` (the files on GitHub), `<root>/apps/app` (the installed AppImage), `<root>/data`.
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("void-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["release", "apps", "data"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("apps/app"), "old").unwrap();
        let f = Self { root };
        f.publish(NEW);
        f
    }

    /// Publish `text` as the release's AppImage, with its right checksum.
    fn publish(&self, text: &str) {
        std::fs::write(self.root.join("release").join(NAME), text).unwrap();
        let sum = sha256::of_reader(text.as_bytes()).unwrap();
        std::fs::write(self.root.join("release/SHA256SUMS"), format!("{sum}  {NAME}\n")).unwrap();
    }

    fn target(&self) -> PathBuf {
        self.root.join("apps/app")
    }

    fn run(&self, tag: &str, running: &str, cancel: &AtomicBool, report: &dyn Fn(Stage)) -> Result<Prepared, GetError> {
        let kind = Kind::AppImage(self.target());
        prepare(&Folder(self.root.join("release")), &kind, tag, running, &self.root.join("data"), report, cancel)
    }

    fn update(&self) -> Result<Prepared, GetError> {
        self.run("v1.2.0", "1.1.0", &AtomicBool::new(false), &|_| {})
    }

    /// The installed copy is as it was and nothing was left lying around.
    fn untouched(&self) {
        assert_eq!(std::fs::read_to_string(self.target()).unwrap(), "old");
        let names = |d: &str| -> Vec<String> {
            let e = std::fs::read_dir(self.root.join(d)).unwrap().flatten();
            e.map(|e| e.file_name().to_string_lossy().into_owned()).collect()
        };
        assert_eq!(names("apps"), ["app"]);
        assert!(names("data").is_empty(), "{:?}", names("data"));
    }

    fn fails(&self, words: &str) {
        match self.update() {
            Err(GetError::Failed(e)) => assert!(e.contains(words), "{e:?} should contain {words:?}"),
            other => panic!("{other:?}"),
        }
        self.untouched();
    }
}

#[cfg(unix)]
#[test]
fn an_appimage_is_replaced_under_its_own_name() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new("ok");
    std::fs::set_permissions(f.target(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let steps = Mutex::new(vec![]);
    let p = f.run("v1.2.0", "1.1.0", &AtomicBool::new(false), &|s| steps.lock().push(s)).unwrap();
    assert!(matches!(steps.lock()[0], Stage::Downloading(n, Some(t)) if n == t && n == NEW.len() as u64));
    assert!(matches!(steps.lock().last(), Some(Stage::Checking)));
    assert_eq!(std::fs::read_to_string(f.target()).unwrap(), "old", "nothing changes before the restart");
    let How::AppImage { staged, target } = &p.how else { panic!() };
    let backup = swap(&staged.0, target).unwrap();
    drop(p);
    assert_eq!(std::fs::read_to_string(f.target()).unwrap(), NEW);
    assert_eq!(std::fs::metadata(f.target()).unwrap().permissions().mode() & 0o777, 0o755);
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), "old");
    assert_eq!(std::fs::read_dir(f.root.join("apps")).unwrap().count(), 2, "the app and its backup, nothing else");
    assert_eq!(std::fs::read_dir(f.root.join("data")).unwrap().count(), 0, "the download is gone");
}

#[test]
fn a_wrong_checksum_changes_nothing() {
    let f = Fixture::new("sum");
    std::fs::write(f.root.join("release").join(NAME), "#!/bin/sh\necho evil\n").unwrap();
    f.fails("checksum is wrong");
    // A checksum file without the file, or an unreadable one.
    std::fs::write(f.root.join("release/SHA256SUMS"), format!("{}  other\n", "0".repeat(64))).unwrap();
    f.fails("doesn't list");
    std::fs::remove_file(f.root.join("release/SHA256SUMS")).unwrap();
    f.fails("SHA256SUMS");
}

#[test]
fn a_truncated_download_changes_nothing() {
    let f = Fixture::new("cut");
    std::fs::write(f.root.join("release").join(NAME), &NEW[..NEW.len() - 5]).unwrap();
    f.fails("damaged or incomplete");
}

#[test]
fn an_offline_download_changes_nothing() {
    struct Offline;
    impl Source for Offline {
        fn get(
            &self,
            _: &str,
            _: &str,
            _: &Path,
            _: u64,
            _: super::super::source::OnProgress,
            _: &AtomicBool,
        ) -> Result<(), GetError> {
            Err(GetError::Failed("Couldn't reach GitHub.".into()))
        }
    }
    let f = Fixture::new("offline");
    let kind = Kind::AppImage(f.target());
    let r = prepare(&Offline, &kind, "v1.2.0", "1.1.0", &f.root.join("data"), &|_| {}, &AtomicBool::new(false));
    assert!(matches!(r, Err(GetError::Failed(e)) if e.contains("reach")));
    f.untouched();
}

#[test]
fn cancelling_removes_the_download() {
    let f = Fixture::new("cancel");
    let cancel = AtomicBool::new(false);
    let r = f.run("v1.2.0", "1.1.0", &cancel, &|_| cancel.store(true, Ordering::SeqCst));
    assert!(matches!(r, Err(GetError::Cancelled)), "{r:?}");
    f.untouched();
}

#[test]
fn only_newer_versions_with_plain_names() {
    let f = Fixture::new("older");
    let no = AtomicBool::new(false);
    for (tag, running) in [("v1.2.0", "1.2.0"), ("v1.2.0", "1.3.0"), ("v1.2.0-rc.1", "1.2.0")] {
        assert!(
            matches!(f.run(tag, running, &no, &|_| {}), Err(GetError::Failed(e)) if e.contains("not newer")),
            "{tag}"
        );
    }
    for tag in ["v9.0.0-../../x", "v9/../1", "latest", "v9.0.0-a b"] {
        assert!(matches!(f.run(tag, "1.0.0", &no, &|_| {}), Err(GetError::Failed(_))), "{tag}");
    }
    f.untouched();
}

#[cfg(unix)]
#[test]
fn a_new_version_that_does_not_run_is_refused() {
    let f = Fixture::new("trial");
    f.publish("#!/bin/sh\nexit 1\n");
    f.fails("doesn't start");
    f.publish("#!/bin/sh\necho void-editor 1.1.0\n");
    f.fails("another version");
    f.publish("not a program");
    f.fails("doesn't start");
}

#[cfg(unix)]
#[test]
fn a_read_only_folder_is_reported_before_downloading() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new("ro");
    let apps = f.root.join("apps");
    std::fs::set_permissions(&apps, std::fs::Permissions::from_mode(0o555)).unwrap();
    // Root writes anywhere (the CI container): nothing to test there.
    if writable(&apps).is_ok() {
        return;
    }
    std::fs::remove_file(f.root.join("release").join(NAME)).unwrap();
    f.fails("can't be written to");
}

#[test]
fn a_failed_swap_keeps_the_old_file() {
    let f = Fixture::new("swap");
    let e = swap(&f.root.join("missing"), &f.target()).unwrap_err();
    assert!(e.contains("Nothing was changed"), "{e}");
    f.untouched();
}

#[test]
fn the_background_job_ends_ready_failed_or_cancelled() {
    let f = Fixture::new("job");
    std::fs::write(f.root.join("release/SHA256SUMS"), "x").unwrap();
    let mut i = Installer::default();
    let source = Arc::new(Folder(f.root.join("release")));
    // A kind that can't update itself fails before writing anywhere.
    i.start_with(source, Kind::Portable, "v1.2.0", "1.1.0", egui::Context::default());
    let t = Instant::now();
    while i.stage().working() && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(matches!(i.stage(), Stage::Failed(e) if e.contains("can't update itself")));
    i.cancel();
    assert!(matches!(i.stage(), Stage::Idle));
    f.untouched();
}

#[test]
fn checksum_lines_are_matched_exactly() {
    let (a, b) = ("a".repeat(64), "B".repeat(64));
    let sums = format!("{a}  x.exe\n{b} *y.exe\r\n{a}  dir/z.exe\nshort  s.exe\n");
    assert_eq!(listed_sum(&sums, "x.exe"), Some(a.clone()));
    assert_eq!(listed_sum(&sums, "y.exe"), Some("b".repeat(64)));
    assert_eq!(listed_sum(&sums, "z.exe"), None);
    assert_eq!(listed_sum(&sums, "s.exe"), None);
    assert_eq!(listed_sum(&sums, "exe"), None);
    assert_eq!(listed_sum(&format!("{a}  x\n{b}  x\n"), "x"), None, "two different sums");
}

#[test]
fn how_a_copy_was_installed() {
    let f = Fixture::new("kind");
    let mount = f.root.join("mount/usr/bin");
    std::fs::create_dir_all(&mount).unwrap();
    let exe = mount.join("void-editor");
    std::fs::write(&exe, "").unwrap();
    let root = Some(f.root.join("mount"));
    let k = appimage(&exe, Some(f.target()), root.clone());
    assert_eq!(k, Some(Kind::AppImage(f.target().canonicalize().unwrap())));
    // Inherited from another AppImage: the program is not in its mount.
    assert_eq!(appimage(Path::new("/usr/bin/void-editor"), Some(f.target()), root), None);
    assert_eq!(appimage(&exe, None, None), None);

    let db = f.root.join("pacman");
    std::fs::create_dir_all(db.join("void-editor-themes-1-1")).unwrap();
    assert_eq!(pacman_package(&db), None);
    std::fs::create_dir_all(db.join("void-editor-1.1.0-1")).unwrap();
    assert_eq!(pacman_package(&db), Some("void-editor"));
    std::fs::create_dir_all(db.join("void-editor-git-1.1.0.r3-1")).unwrap();
    assert_eq!(pacman_package(&db), Some("void-editor-git"));
    assert_eq!(pacman_package(&f.root.join("none")), None);

    let scoop = f.root.join("scoop/apps/void-editor/current");
    std::fs::create_dir_all(&scoop).unwrap();
    assert!(in_scoop(&scoop.join("void-editor.exe")));
    assert!(!in_scoop(&f.root.join("tools/void-editor/void-editor.exe")));

    // Only the two that can update themselves have nothing to say.
    assert!(Kind::AppImage("/a".into()).manual().is_none() && Kind::Installer("/a".into()).manual().is_none());
    assert_eq!(Kind::Scoop.manual().unwrap().command.as_deref(), Some("scoop update void-editor"));
    for k in [Kind::Portable, Kind::System, Kind::Source, Kind::Pacman("void-editor")] {
        assert!(k.manual().is_some() && asset(&k, "1.2.0").is_none(), "{k:?}");
    }
}

//! Crash reports. A panic hook writes a report file; the next start offers it
//! (see `report_ui`). **Nothing is ever sent**; the files stay on disk until
//! the user copies one into an issue.
//!
//! The hook is careful not to make things worse: it reads only values already
//! in memory (no GPU or UI calls), never blocks on a lock, never panics
//! itself (it is wrapped in `catch_unwind`), writes at most a few files per
//! run, and a panic in the hook is not re-entered.

use crate::report::{self, Redactor, ReportInput, SysInfo};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Crash files kept (seen ones count); older ones are deleted.
pub const KEEP: usize = 5;
/// Files one run may write (a panicking loop must not fill the disk).
const MAX_PER_RUN: usize = 3;
/// Backtrace characters kept.
const MAX_BACKTRACE: usize = 24_000;

/// Where crash files go: `<local data dir>/void-editor/crashes`
/// (`%LOCALAPPDATA%` on Windows; see `void_media::paths`).
pub fn dir() -> Option<PathBuf> {
    void_media::paths::local_data_sub("crashes")
}

/// The panic message, location and backtrace as report text.
pub fn describe(message: &str, location: Option<&str>, backtrace: &str) -> String {
    let mut s = format!("panic: {message}\n");
    if let Some(l) = location {
        s.push_str(&format!("at: {l}\n"));
    }
    s.push_str("\nbacktrace:\n");
    let mut bt = backtrace.to_string();
    if bt.len() > MAX_BACKTRACE {
        let mut cut = MAX_BACKTRACE;
        while !bt.is_char_boundary(cut) {
            cut -= 1;
        }
        bt.truncate(cut);
        bt.push_str("\n(... backtrace cut)");
    }
    s.push_str(&bt);
    s
}

/// Write one crash report into `dir` and prune old ones. Returns its path.
/// The file is the finished (redacted) report text, which the next start shows
/// for editing.
pub fn write_report(
    dir: &Path,
    crash: &str,
    sys: SysInfo,
    log: Vec<String>,
    red: &Redactor,
    now: u64,
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let input = ReportInput { description: String::new(), sys, crash: Some(crash.to_string()), log };
    let mut text = report::assemble(&input, red);
    // Tell the reader what happened, in their words, instead of the bug hint.
    text = text.replace(
        report::DESCRIPTION_HINT,
        "Void Editor crashed. (Add what you were doing just before, if you remember.)",
    );
    let mut n = 0;
    let path = loop {
        let p = dir.join(format!("crash-{now}{}.txt", if n == 0 { String::new() } else { format!("-{n}") }));
        if !p.exists() {
            break p;
        }
        n += 1;
    };
    let tmp = path.with_extension("txt.partial");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &path)?;
    prune(dir, KEEP);
    Ok(path)
}

/// Is `p` a crash file the user has not been shown yet.
fn is_new(p: &Path) -> bool {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name.starts_with("crash-") && name.ends_with(".txt") && !name.ends_with(".seen.txt")
}

fn is_crash_file(p: &Path) -> bool {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name.starts_with("crash-") && name.ends_with(".txt")
}

/// Crash files (all, new and seen), newest first. The name carries the time.
fn all(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> =
        std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_crash_file(p)).collect();
    // `crash-<unix>[-n][.seen].txt`: newest first by the number, then name.
    let key = |p: &PathBuf| {
        let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let secs: u64 =
            n.trim_start_matches("crash-").split(['-', '.']).next().and_then(|s| s.parse().ok()).unwrap_or(0);
        (secs, n.to_string())
    };
    v.sort_by_key(|p| std::cmp::Reverse(key(p)));
    v
}

/// Delete all but the newest `keep` crash files, and stray partial files.
pub fn prune(dir: &Path, keep: usize) {
    for p in all(dir).into_iter().skip(keep) {
        let _ = std::fs::remove_file(p);
    }
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.path().extension().is_some_and(|x| x == "partial") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Crash files not yet shown, newest first.
pub fn pending(dir: &Path) -> Vec<PathBuf> {
    all(dir).into_iter().filter(|p| is_new(p)).collect()
}

/// Remember that the user has seen `path` (it is kept, as `.seen.txt`, until pruned).
pub fn mark_seen(path: &Path) {
    if is_new(path) {
        let seen = path.with_file_name(
            path.file_name().and_then(|n| n.to_str()).unwrap_or("crash").trim_end_matches(".txt").to_string()
                + ".seen.txt",
        );
        let _ = std::fs::rename(path, seen);
    }
}

/// Mark every new file seen (the user chose "Don't ask again").
pub fn mark_all_seen(dir: &Path) {
    for p in pending(dir) {
        mark_seen(&p);
    }
}

/// Install the panic hook. Call once, early in `main`, after the logger.
pub fn install() {
    static IN_HOOK: AtomicBool = AtomicBool::new(false);
    static WRITTEN: AtomicUsize = AtomicUsize::new(0);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // A panic while writing the report must not start another report.
        if !IN_HOOK.swap(true, Ordering::SeqCst) && WRITTEN.load(Ordering::SeqCst) < MAX_PER_RUN {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let message = match info.payload().downcast_ref::<&str>() {
                    Some(s) => (*s).to_string(),
                    None => info.payload().downcast_ref::<String>().cloned().unwrap_or_else(|| "(no message)".into()),
                };
                let location = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
                let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
                let backtrace = std::backtrace::Backtrace::force_capture().to_string();
                let mut crash = describe(&message, location.as_deref(), &backtrace);
                crash.insert_str(0, &format!("thread: {thread}\n"));
                if let Some(dir) = dir()
                    && write_report(
                        &dir,
                        &crash,
                        SysInfo::gather(),
                        report::recent_log(report::REPORT_LOG_LINES),
                        &Redactor::system(),
                        crate::update::unix_now(),
                    )
                    .is_ok()
                {
                    WRITTEN.fetch_add(1, Ordering::SeqCst);
                }
            }));
        }
        IN_HOOK.store(false, Ordering::SeqCst);
        // The usual message on stderr.
        previous(info);
        // A panic on the main thread ends the program here, at once: unwinding
        // through window and GPU teardown after a bad failure can hang or
        // fault again. 101 is Rust's own exit code for a panic.
        if std::thread::current().name() == Some("main") {
            std::process::exit(101);
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sys() -> SysInfo {
        SysInfo {
            version: "0.1.0".into(),
            commit: "abc".into(),
            os: "Linux".into(),
            kernel: "7".into(),
            gpu: "GPU".into(),
            backends: "VAAPI".into(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("void-crash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_crash_file_is_a_redacted_report_with_the_panic_and_the_log() {
        let dir = scratch("write");
        let red = Redactor::new(Some("/home/nothing"), Some("nothing"));
        let crash = describe("index out of bounds", Some("/home/nothing/src/x.rs:1:2"), "0: main\n1: /home/nothing/y");
        let p =
            write_report(&dir, &crash, sys(), vec!["1.0 INFO open /home/nothing/a.mp4".into()], &red, 1000).unwrap();
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(
            t.contains("panic: index out of bounds") && t.contains("at: ~/src/x.rs:1:2") && t.contains("open ~/a.mp4")
        );
        assert!(t.contains("Void Editor crashed.") && !t.contains("/home/nothing"), "{t}");
        assert!(t.contains("commit abc") && t.contains("GPU"));
        assert_eq!(pending(&dir), vec![p.clone()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_files_are_offered_once_and_only_the_last_few_are_kept() {
        let dir = scratch("keep");
        let red = Redactor::default();
        let mut paths = vec![];
        for n in 0..8 {
            paths.push(write_report(&dir, "panic: x", sys(), vec![], &red, 1000 + n).unwrap());
        }
        let left = all(&dir);
        assert_eq!(left.len(), KEEP, "older files are deleted");
        assert_eq!(left[0], paths[7], "newest first");
        assert!(!paths[0].exists() && paths[7].exists());
        assert_eq!(pending(&dir).len(), KEEP);
        // Dismissing marks one seen; it stays on disk but is not offered again.
        mark_seen(&paths[7]);
        assert!(!paths[7].exists());
        assert_eq!(pending(&dir).len(), KEEP - 1);
        assert_eq!(all(&dir).len(), KEEP);
        mark_all_seen(&dir);
        assert!(pending(&dir).is_empty() && all(&dir).len() == KEEP);
        // Seen files still age out like the others.
        write_report(&dir, "panic: y", sys(), vec![], &red, 2000).unwrap();
        assert_eq!(all(&dir).len(), KEEP);
        assert_eq!(pending(&dir).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_crashes_in_one_second_do_not_overwrite_and_partials_are_swept() {
        let dir = scratch("same");
        let red = Redactor::default();
        let a = write_report(&dir, "panic: a", sys(), vec![], &red, 5).unwrap();
        let b = write_report(&dir, "panic: b", sys(), vec![], &red, 5).unwrap();
        assert_ne!(a, b);
        std::fs::write(dir.join("crash-9.txt.partial"), "half").unwrap();
        prune(&dir, KEEP);
        assert!(!dir.join("crash-9.txt.partial").exists());
        assert_eq!(pending(&dir).len(), 2);
        assert!(pending(&scratch("missing")).is_empty(), "no folder: nothing pending");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn long_backtraces_are_cut() {
        let d = describe("m", None, &"frame\n".repeat(10_000));
        assert!(d.len() < MAX_BACKTRACE + 200 && d.ends_with("(... backtrace cut)"));
    }

    /// The real hook, in a child process: it writes the file, then the
    /// process exits with the panic code and no abort or hang.
    #[test]
    fn the_panic_hook_writes_a_file_and_the_process_ends_normally() {
        if std::env::var("VOID_CRASH_CHILD").is_ok() {
            report::init_logging();
            log::info!("child about to panic");
            install();
            let _ = std::thread::Builder::new().name("main".into()).spawn(|| panic!("boom")).unwrap().join();
            return;
        }
        let home = scratch("hook");
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "crash::tests::the_panic_hook_writes_a_file_and_the_process_ends_normally",
                "--nocapture",
            ])
            .env("VOID_CRASH_CHILD", "1")
            .env("XDG_DATA_HOME", &home)
            // Windows ignores XDG_*; this names the same folder there.
            .env("VOID_DATA_DIR", home.join("void-editor"))
            .env("RUST_LOG", "info")
            .output()
            .unwrap();
        // The child's "main"-named thread panics: the hook exits with 101.
        assert_eq!(out.status.code(), Some(101), "{}", String::from_utf8_lossy(&out.stderr));
        let files = pending(&home.join("void-editor").join("crashes"));
        assert_eq!(files.len(), 1, "{}", String::from_utf8_lossy(&out.stderr));
        let t = std::fs::read_to_string(&files[0]).unwrap();
        assert!(t.contains("panic: boom") && t.contains("child about to panic") && t.contains("## Environment"), "{t}");
        let _ = std::fs::remove_dir_all(&home);
    }
}

//! The updater's log: `updates/update.log`, one line per step, over all
//! updates, so that a failed one can be explained afterwards. On Windows each
//! run of the installer writes its own `setup-<from>-to-<to>-<time>.log` next
//! to it. (1.2.0 wrote one `setup.log`, and a second try erased the first.)
//! Nothing here is ever sent anywhere.

use std::io::Write;
use std::path::{Path, PathBuf};

/// `update.log` starts again beyond this size (the old one stays as `.old`).
const MAX_BYTES: u64 = 256 << 10;
/// How many installer logs stay.
const KEEP: usize = 5;
/// How the installer's log names the reason (`DeinitializeSetup` in
/// scripts/installer/void-editor.iss).
pub(super) const FAILED: &str = "Update failed: ";

/// `<folder>/update.log`.
pub fn path(folder: &Path) -> PathBuf {
    folder.join("update.log")
}

/// Add a line. A log that can't be written must not stop an update.
pub(super) fn note(folder: &Path, text: &str) {
    let file = path(folder);
    if std::fs::metadata(&file).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = std::fs::rename(&file, folder.join("update.log.old"));
    }
    let _ = std::fs::create_dir_all(folder);
    let line = format!(
        "{} [{} {}] {}\n",
        utc(super::unix_now()),
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        text.replace('\n', " ")
    );
    let f = std::fs::OpenOptions::new().append(true).create(true).open(file);
    let _ = f.and_then(|mut f| f.write_all(line.as_bytes()));
}

/// `2026-12-28T21:47:15Z`.
fn utc(secs: u64) -> String {
    let (days, s) = ((secs / 86400) as i64, secs % 86400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

/// Where the installer of the update `from` to `to` writes its log; older ones go.
pub(super) fn setup_log(folder: &Path, from: &str, to: &str) -> PathBuf {
    let mut old: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with("setup-") && name.ends_with(".log")
        })
        .collect();
    old.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    for p in old.iter().rev().skip(KEEP - 1) {
        let _ = std::fs::remove_file(p);
    }
    folder.join(format!("setup-{from}-to-{to}-{}.log", super::unix_now()))
}

/// Why the installer that wrote `log` failed, in its own words.
pub(super) fn setup_failure(log: &Path) -> Option<String> {
    let text = String::from_utf8_lossy(&std::fs::read(log).ok()?).into_owned();
    let line = text.lines().rev().find_map(|l| l.split_once(FAILED))?.1.trim();
    (!line.is_empty()).then(|| line.chars().take(300).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_dated_and_added() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc(1_798_494_433), "2026-12-28T21:47:13Z");
        let d = std::env::temp_dir().join(format!("void-update-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        note(&d, "one\ntwo");
        note(&d, "three");
        let text = std::fs::read_to_string(path(&d)).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains("] one two\n") && text.ends_with("] three\n"));
        // Installer logs: the newest stay, the update log is not one of them.
        for n in 0..KEEP + 3 {
            std::fs::write(d.join(format!("setup-1-to-2-{n}.log")), "").unwrap();
        }
        assert!(!setup_log(&d, "1.2.0", "1.2.1").exists());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), KEEP - 1 + 1);
        assert_eq!(setup_failure(&d.join("none.log")), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}

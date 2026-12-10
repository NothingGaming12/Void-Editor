//! Derived-media caches on disk (proxies, reversed clip renders): which
//! files are in use, least-recently-used eviction under a size limit,
//! clearing that leaves in-use files alone, and free-space checks.
//!
//! * **In use** (audit bug 5): an export holds the reverse renders it reads
//!   ([`hold`]); clearing a cache in Preferences and eviction skip every held
//!   file and every `.partial` file (a build is writing it). Playback is
//!   released by the app before it clears a cache (the player switches to
//!   the originals), and eviction never touches the open project's files
//!   (the `protect` argument).
//! * **Limit** (audit bug 4): [`prune`] deletes the least recently used files
//!   (by modification time; a cache hit [`touch`]es its file) until the
//!   folder fits its limit.

use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Bytes in a gigabyte, as shown in Preferences (decimal, like the sizes).
pub const GB: u64 = 1_000_000_000;
/// Default proxy cache limit.
pub const DEFAULT_PROXY_LIMIT: u64 = 20 * GB;
/// Default reverse render cache limit (the old fixed cap).
pub const DEFAULT_REVERSE_LIMIT: u64 = 40 * GB;
/// Free space left on the disk after a new proxy, at the least: saves,
/// autosaves and exports need room too.
pub const SPACE_MARGIN: u64 = 2 * GB;

static IN_USE: LazyLock<Mutex<HashMap<PathBuf, usize>>> = LazyLock::new(Default::default);

/// A file marked in use until this is dropped (see [`hold`]).
#[derive(Debug)]
pub struct InUse {
    path: PathBuf,
}

impl Drop for InUse {
    fn drop(&mut self) {
        let mut m = IN_USE.lock();
        if let Some(n) = m.get_mut(&self.path) {
            *n -= 1;
            if *n == 0 {
                m.remove(&self.path);
            }
        }
    }
}

/// Mark `path` in use (counted: several holders may hold one file).
pub fn hold(path: &Path) -> InUse {
    let path = path.to_path_buf();
    *IN_USE.lock().entry(path.clone()).or_insert(0) += 1;
    InUse { path }
}

/// Whether anything holds `path`.
pub fn in_use(path: &Path) -> bool {
    IN_USE.lock().contains_key(path)
}

/// Mark `path` as just used, so eviction keeps it longest.
pub fn touch(path: &Path) {
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

/// A file a build is still writing (`<name>.partial.<ext>` and its pieces).
fn is_partial(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n.to_string_lossy().contains(".partial"))
}

/// Never deleted by [`prune`] or [`clear`]: held, being written, or protected.
fn keep(path: &Path, protect: &dyn Fn(&Path) -> bool) -> bool {
    is_partial(path) || in_use(path) || protect(path)
}

/// What [`prune`] or [`clear`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Swept {
    /// Files deleted and their bytes.
    pub removed: usize,
    pub freed: u64,
    /// Files kept because they are in use, being written or protected.
    pub kept: usize,
    /// Bytes left in the folder.
    pub left: u64,
}

/// Plain files directly in `dir`: (last used, size, path).
fn files(dir: &Path) -> Vec<(std::time::SystemTime, u64, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    entries
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok().filter(|m| m.is_file())?;
            Some((m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path()))
        })
        .collect()
}

/// Delete the least recently used files in `dir` until it holds at most
/// `limit` bytes. In-use, partial and `protect`ed files are never deleted, so
/// the folder can stay over its limit when they alone exceed it.
pub fn prune(dir: &Path, limit: u64, protect: &dyn Fn(&Path) -> bool) -> Swept {
    let mut list = files(dir);
    let mut s = Swept { left: list.iter().map(|f| f.1).sum(), ..Default::default() };
    list.sort();
    for (_, len, path) in list {
        if s.left <= limit {
            break;
        }
        if keep(&path, protect) {
            s.kept += 1;
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            log::info!("cache over its limit: removed {}", path.display());
            s.removed += 1;
            s.freed += len;
            s.left -= len;
        }
    }
    s
}

/// Delete every file in `dir` except in-use, partial and `protect`ed ones.
pub fn clear(dir: &Path, protect: &dyn Fn(&Path) -> bool) -> std::io::Result<Swept> {
    let list = files(dir);
    let mut s = Swept { left: list.iter().map(|f| f.1).sum(), ..Default::default() };
    let mut first_error = None;
    for (_, len, path) in list {
        if keep(&path, protect) {
            s.kept += 1;
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => {
                s.removed += 1;
                s.freed += len;
                s.left -= len;
            }
            Err(e) => {
                first_error.get_or_insert(e);
            }
        }
    }
    match first_error {
        Some(e) => Err(e),
        None => Ok(s),
    }
}

/// Free bytes on the disk holding `dir` (its nearest existing ancestor);
/// `None` where it can't be told.
pub fn free_space(dir: &Path) -> Option<u64> {
    let mut d = dir;
    while !d.exists() {
        d = d.parent()?;
    }
    free_space_at(d)
}

#[cfg(unix)]
fn free_space_at(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: `c` is a valid NUL-terminated path and `st` a plain C struct
    // that statvfs fills in.
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c.as_ptr(), &mut st) != 0 {
            return None;
        }
        Some(st.f_bavail as u64 * st.f_frsize as u64)
    }
}

#[cfg(windows)]
fn free_space_at(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut avail: u64 = 0;
    // SAFETY: `wide` is a NUL-terminated UTF-16 path; the out pointers are
    // valid for one u64 or null (not wanted).
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(avail)
}

#[cfg(not(any(unix, windows)))]
fn free_space_at(_dir: &Path) -> Option<u64> {
    None
}

/// Whether `free` bytes leave room for `need` more plus [`SPACE_MARGIN`].
/// Unknown free space counts as enough.
pub fn room_for(free: Option<u64>, need: u64) -> bool {
    free.is_none_or(|f| f >= need.saturating_add(SPACE_MARGIN))
}

/// About how big a proxy of `seconds` of footage at `short_side` pixels is:
/// 720p all-intra proxies measured 10.7 to 17.3 GB per hour (the top of that
/// is used), scaled by the pixel count for the other sizes.
pub fn proxy_estimate(seconds: f64, short_side: u32) -> u64 {
    let per_second_720 = 17.3e9 / 3600.0;
    let scale = (short_side as f64 / 720.0).powi(2);
    (seconds.max(0.0) * per_second_720 * scale) as u64
}

/// "1.2 GB", "340 MB", "12 KB".
pub fn size_label(b: u64) -> String {
    let b = b as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} KB", b / 1e3)
    } else {
        format!("{b:.0} bytes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("void-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A file of `len` bytes last used `age` seconds ago.
    fn file(dir: &Path, name: &str, len: usize, age: u64) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, vec![0u8; len]).unwrap();
        let f = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
        p
    }

    #[test]
    fn prune_removes_the_least_recently_used_first() {
        let d = scratch("lru");
        let old = file(&d, "old.mp4", 100, 300);
        let mid = file(&d, "mid.mp4", 100, 200);
        let new = file(&d, "new.mp4", 100, 100);
        let s = prune(&d, 150, &|_| false);
        assert_eq!((s.removed, s.freed, s.left), (2, 200, 100));
        assert!(!old.exists() && !mid.exists() && new.exists());
        // Under the limit: nothing happens.
        assert_eq!(prune(&d, 150, &|_| false).removed, 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn touching_a_file_makes_it_the_last_to_go() {
        let d = scratch("touch");
        let a = file(&d, "a.mp4", 100, 300);
        let b = file(&d, "b.mp4", 100, 200);
        touch(&a);
        prune(&d, 100, &|_| false);
        assert!(a.exists() && !b.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Audit bug 5: files an export holds, partial files and protected ones
    /// (the open project's) survive both eviction and Clear.
    #[test]
    fn held_partial_and_protected_files_are_never_deleted() {
        let d = scratch("held");
        let held = file(&d, "export-reads-this.mp4", 100, 500);
        let partial = file(&d, "x.partial.mp4", 100, 400);
        let seg = file(&d, "x.partial.seg0.mp4", 100, 400);
        let open = file(&d, "open-project.mp4", 100, 300);
        let free = file(&d, "free.mp4", 100, 200);
        let guard = hold(&held);
        let protect = |p: &Path| p == open;
        let s = prune(&d, 0, &protect);
        assert_eq!((s.removed, s.kept), (1, 4));
        assert!(held.exists() && partial.exists() && seg.exists() && open.exists() && !free.exists());
        let s = clear(&d, &|_| false).unwrap();
        assert!(held.exists() && partial.exists() && !open.exists(), "Clear keeps held files only");
        assert_eq!((s.removed, s.kept), (1, 3));
        // Released: the next Clear removes it.
        drop(guard);
        assert!(!in_use(&held));
        clear(&d, &|_| false).unwrap();
        assert!(!held.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn holds_are_counted() {
        let p = Path::new("/nonexistent/void-cache-count.mp4");
        let (a, b) = (hold(p), hold(p));
        drop(a);
        assert!(in_use(p));
        drop(b);
        assert!(!in_use(p));
    }

    #[test]
    fn space_checks_and_estimates() {
        assert!(room_for(None, u64::MAX), "unknown counts as enough");
        assert!(!room_for(Some(GB), 0), "the margin is kept free");
        assert!(room_for(Some(10 * GB), 5 * GB));
        assert!(!room_for(Some(6 * GB), 5 * GB));
        let hour = proxy_estimate(3600.0, 720);
        assert!((17 * GB..18 * GB).contains(&hour), "{hour}");
        assert_eq!(proxy_estimate(3600.0, 1080), (hour as f64 * 2.25) as u64);
        assert!(free_space(&std::env::temp_dir().join("void-no-such/dir")).is_some_and(|f| f > 0));
        assert_eq!(size_label(1_500_000_000), "1.5 GB");
    }
}

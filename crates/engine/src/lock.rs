//! Advisory file locks between running copies of the editor (audit bug 9).
//!
//! The render queue folder and the export registry are shared by every
//! window on the machine. A lock (`flock` on Unix) makes one window own the
//! queue and serializes the registry's read-modify-write. The kernel drops
//! a lock when its process ends, so a crash never leaves a stale one.

use std::fs::File;
use std::path::Path;

/// A held lock; released when dropped (or when the process ends).
#[derive(Debug)]
pub struct FileLock {
    _file: File,
}

fn open(path: &Path) -> std::io::Result<File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path)
}

/// Take the lock at `path` without waiting: `Ok(None)` when another holder
/// (another running window) has it.
pub fn try_lock(path: &Path) -> std::io::Result<Option<FileLock>> {
    let file = open(path)?;
    if flock(&file, false)? { Ok(Some(FileLock { _file: file })) } else { Ok(None) }
}

/// Take the lock at `path`, waiting for its holder (for short critical
/// sections only).
pub fn lock(path: &Path) -> std::io::Result<FileLock> {
    let file = open(path)?;
    flock(&file, true)?;
    Ok(FileLock { _file: file })
}

/// Exclusive `flock`; `Ok(false)` if `wait` is off and someone holds it.
#[cfg(unix)]
fn flock(file: &File, wait: bool) -> std::io::Result<bool> {
    use std::os::unix::io::AsRawFd;
    let op = libc::LOCK_EX | if wait { 0 } else { libc::LOCK_NB };
    loop {
        // SAFETY: a valid open file descriptor and a plain flag argument.
        if unsafe { libc::flock(file.as_raw_fd(), op) } == 0 {
            return Ok(true);
        }
        let e = std::io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EINTR) => continue,
            Some(libc::EWOULDBLOCK) => return Ok(false),
            _ => return Err(e),
        }
    }
}

/// Windows (later): `LockFileEx`. Until then every lock is granted.
#[cfg(not(unix))]
fn flock(_file: &File, _wait: bool) -> std::io::Result<bool> {
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two holders in one process stand in for two windows: `flock` locks
    /// belong to the open file, not the process.
    #[test]
    fn one_holder_at_a_time_and_released_on_drop() {
        let p = std::env::temp_dir().join(format!("void-lock-{}/x.lock", std::process::id()));
        let a = try_lock(&p).unwrap().expect("free");
        assert!(try_lock(&p).unwrap().is_none(), "held by the first");
        drop(a);
        let b = lock(&p).unwrap();
        assert!(try_lock(&p).unwrap().is_none());
        drop(b);
        assert!(try_lock(&p).unwrap().is_some());
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }
}

//! The editor's own folders: settings, data, local data and caches, each
//! ending in `void-editor`. Every crate asks here instead of calling `dirs`
//! itself, so the two things that differ between systems live in one place:
//!
//! - **Roaming vs local data on Windows.** `dirs` maps both config and data to
//!   `%APPDATA%` (Roaming, copied between machines at sign-in on managed
//!   networks). Whisper models (up to ~1.6 GB), autosaves, crash files and
//!   speech scratch files belong in `%LOCALAPPDATA%`: [`local_data_sub`] puts
//!   them there and moves what an earlier build left in Roaming. On Linux
//!   [`local_data`] and [`data`] are the same folder
//!   (`~/.local/share/void-editor`), so nothing changes there.
//! - **Test overrides.** `VOID_CONFIG_DIR`, `VOID_DATA_DIR` and `VOID_CACHE_DIR`
//!   name the `void-editor` folders themselves. Windows ignores `XDG_*`
//!   (`dirs` asks the shell for known folders), so tests that redirect a child
//!   process set these. Unset (always, in normal use) they change nothing.

use std::path::{Path, PathBuf};

/// The last part of every folder here.
pub const APP: &str = "void-editor";

fn from_env(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Settings, keymap, theme: `~/.config/void-editor`, `%APPDATA%\void-editor`.
pub fn config() -> Option<PathBuf> {
    from_env("VOID_CONFIG_DIR").or_else(|| Some(dirs::config_dir()?.join(APP)))
}

/// Small data that may follow the user (recent projects, session state):
/// `~/.local/share/void-editor`, `%APPDATA%\void-editor`.
pub fn data() -> Option<PathBuf> {
    from_env("VOID_DATA_DIR").or_else(|| Some(dirs::data_dir()?.join(APP)))
}

/// Big or machine-bound data: `~/.local/share/void-editor` (the same as
/// [`data`]), `%LOCALAPPDATA%\void-editor`. Use [`local_data_sub`] for a
/// folder an earlier Windows build kept in Roaming.
pub fn local_data() -> Option<PathBuf> {
    from_env("VOID_DATA_DIR").or_else(|| Some(dirs::data_local_dir()?.join(APP)))
}

/// Caches: `~/.cache/void-editor`, `%LOCALAPPDATA%\void-editor`.
pub fn cache() -> Option<PathBuf> {
    from_env("VOID_CACHE_DIR").or_else(|| Some(dirs::cache_dir()?.join(APP)))
}

/// `local_data()/<name>`. On Windows, the first call in a run moves
/// `%APPDATA%\void-editor\<name>` (where builds before this one kept it) into
/// it, entry by entry, so models are not downloaded again and autosaves and
/// crash files are still found. An entry that already exists at the new
/// place is left in the old folder. Nothing moves on Linux (same folder) or
/// with `VOID_DATA_DIR` set.
pub fn local_data_sub(name: &str) -> Option<PathBuf> {
    let new = local_data()?.join(name);
    #[cfg(windows)]
    if from_env("VOID_DATA_DIR").is_none()
        && let Some(old) = dirs::data_dir().map(|d| d.join(APP).join(name))
    {
        static DONE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
        let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
        if !done.iter().any(|n| n == name) {
            done.push(name.to_string());
            if let Err(e) = move_folder(&old, &new) {
                log::warn!("couldn't move {} to {}: {e}", old.display(), new.display());
            }
        }
    }
    Some(new)
}

/// Move the entries of folder `old` into `new` (created if needed), then
/// remove `old` if that left it empty. Same volume: a rename each; across
/// volumes (a redirected Roaming folder): copy, then delete. Entries already
/// in `new` are kept in `old`. A missing `old` is not an error.
pub fn move_folder(old: &Path, new: &Path) -> std::io::Result<()> {
    if !old.is_dir() || old == new {
        return Ok(());
    }
    std::fs::create_dir_all(new)?;
    let mut first_error = None;
    for entry in std::fs::read_dir(old)?.flatten() {
        let to = new.join(entry.file_name());
        if to.exists() {
            continue;
        }
        let from = entry.path();
        let moved = std::fs::rename(&from, &to).or_else(|_| copy_then_remove(&from, &to));
        match moved {
            Ok(()) => log::info!("moved {} to {}", from.display(), to.display()),
            Err(e) => {
                first_error.get_or_insert(e);
            }
        }
    }
    // Only succeeds when empty: a kept duplicate stays where it was.
    let _ = std::fs::remove_dir(old);
    first_error.map_or(Ok(()), Err)
}

fn copy_then_remove(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)?.flatten() {
            copy_then_remove(&entry.path(), &to.join(entry.file_name()))?;
        }
        std::fs::remove_dir(from)
    } else {
        std::fs::copy(from, to)?;
        std::fs::remove_file(from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_folder_ends_in_the_app_name() {
        for d in [config(), data(), local_data(), cache()].into_iter().flatten() {
            assert_eq!(d.file_name().unwrap(), APP, "{}", d.display());
        }
        #[cfg(target_os = "linux")]
        if std::env::var_os("VOID_DATA_DIR").is_none() {
            assert_eq!(local_data(), data(), "Linux keeps one data folder");
        }
    }

    #[test]
    fn moving_a_folder_keeps_entries_already_moved_and_removes_the_empty_old_one() {
        let base = std::env::temp_dir().join(format!("void-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (old, new) = (base.join("roaming").join("models"), base.join("local").join("models"));
        std::fs::create_dir_all(old.join("sub")).unwrap();
        std::fs::write(old.join("ggml-small.bin"), b"model").unwrap();
        std::fs::write(old.join("sub").join("x"), b"x").unwrap();
        move_folder(&old, &new).unwrap();
        assert_eq!(std::fs::read(new.join("ggml-small.bin")).unwrap(), b"model");
        assert_eq!(std::fs::read(new.join("sub").join("x")).unwrap(), b"x");
        assert!(!old.exists(), "the emptied old folder is removed");
        // A name already at the new place is not overwritten; the old copy stays.
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("ggml-small.bin"), b"older").unwrap();
        move_folder(&old, &new).unwrap();
        assert_eq!(std::fs::read(new.join("ggml-small.bin")).unwrap(), b"model");
        assert!(old.join("ggml-small.bin").exists());
        // Nothing to move is fine.
        move_folder(&base.join("missing"), &new).unwrap();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn copying_across_volumes_moves_nested_folders() {
        let base = std::env::temp_dir().join(format!("void-paths-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("a").join("b")).unwrap();
        std::fs::write(base.join("a").join("b").join("f"), b"1").unwrap();
        copy_then_remove(&base.join("a"), &base.join("c")).unwrap();
        assert_eq!(std::fs::read(base.join("c").join("b").join("f")).unwrap(), b"1");
        assert!(!base.join("a").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}

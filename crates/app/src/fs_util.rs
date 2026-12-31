//! Small file-system helpers shared by the app.

use std::path::{Path, PathBuf};

/// A file name `<stem>.<ext>` in `dir` that doesn't exist yet: if taken,
/// `<stem>-2.<ext>`, `<stem>-3.<ext>`, …
pub fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..).map(|n| dir.join(format!("{stem}-{n}.{ext}"))).find(|p| !p.exists()).unwrap()
}

/// `path` can't be read as what it should be, and the next save would replace
/// it: copy it to `<name>.broken.<ext>` first (numbered if that holds
/// something else). The original stays, so a hand-edited file can be fixed
/// in place. Returns the copy.
pub fn keep_broken(path: &Path) -> std::io::Result<PathBuf> {
    let bytes = std::fs::read(path)?;
    let part = |s: Option<&std::ffi::OsStr>| s.unwrap_or_default().to_string_lossy().into_owned();
    let (stem, ext) = (format!("{}.broken", part(path.file_stem())), part(path.extension()));
    let dir = path.parent().unwrap_or(Path::new(""));
    let first = dir.join(format!("{stem}.{ext}"));
    if std::fs::read(&first).is_ok_and(|b| b == bytes) {
        return Ok(first);
    }
    let to = unique_path(dir, &stem, &ext);
    std::fs::write(&to, bytes)?;
    Ok(to)
}

/// [`keep_broken`] for one of the app's own files, and tell the user.
pub fn report_broken(what: &str, path: &Path, why: &str) {
    log::error!("{what} {}: {why}; using defaults", path.display());
    let kept = match keep_broken(path) {
        Ok(to) => format!(" A copy was kept as {}.", to.display()),
        Err(_) => String::new(),
    };
    void_media::backend::push_notice(format!("The {what} file couldn't be read, so the defaults are used.{kept}"));
}

/// Device names Windows refuses as a file name, with or without an extension.
fn reserved_on_windows(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || upper
            .strip_prefix("COM")
            .or_else(|| upper.strip_prefix("LPT"))
            .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
}

/// `name` made writable as a file name, changing only what the file system
/// can't take. Spaces inside the name stay; spaces around it are trimmed.
/// On Windows `< > : " / \ | ? *` and control characters become `-`,
/// trailing dots go, and a reserved device name gets a `_` ("CON" to
/// "CON_"). Elsewhere only `/` and NUL become `-`. May return an empty
/// string (the caller falls back to the default name).
pub fn safe_file_name(name: &str, windows: bool) -> String {
    let illegal = |c: char| {
        if windows { c.is_control() || r#"<>:"/\|?*"#.contains(c) } else { c == '/' || c == '\0' }
    };
    let name: String = name.chars().map(|c| if illegal(c) { '-' } else { c }).collect();
    if !windows {
        return name.trim().to_string();
    }
    let name = name.trim_start().trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    let (stem, rest) = name.split_at(name.find('.').unwrap_or(name.len()));
    if reserved_on_windows(stem.trim_end()) { format!("{}_{rest}", stem.trim_end()) } else { name.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_file_is_kept_and_never_over_another() {
        let dir = std::env::temp_dir().join(format!("void-broken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.toml");
        std::fs::write(&file, "ui_scale = \"big").unwrap();
        let kept = keep_broken(&file).unwrap();
        assert_eq!(kept, dir.join("settings.broken.toml"));
        assert_eq!(keep_broken(&file).unwrap(), kept, "the same text is kept once");
        std::fs::write(&file, "another").unwrap();
        assert_eq!(keep_broken(&file).unwrap(), dir.join("settings.broken-2.toml"));
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "ui_scale = \"big");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "another");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn numbers_a_taken_name() {
        let dir = std::env::temp_dir().join(format!("void-fs-util-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(unique_path(&dir, "a", "wav"), dir.join("a.wav"));
        std::fs::write(dir.join("a.wav"), b"").unwrap();
        assert_eq!(unique_path(&dir, "a", "wav"), dir.join("a-2.wav"));
        std::fs::write(dir.join("a-2.wav"), b"").unwrap();
        assert_eq!(unique_path(&dir, "a", "wav"), dir.join("a-3.wav"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

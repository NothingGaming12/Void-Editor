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

#[cfg(test)]
mod tests {
    use super::*;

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

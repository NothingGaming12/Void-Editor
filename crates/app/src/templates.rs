//! Project templates on disk: `<data>/templates/<name>.void`, ordinary
//! project files (so old ones migrate like projects) reduced by
//! [`void_core::Project::as_template`], plus the caption style in use. Media
//! stays where it is; only its place is remembered.

use crate::fs_util;
use std::path::{Path, PathBuf};
use void_core::file::{self, ProjectFile};

/// Where templates are kept.
pub fn root() -> PathBuf {
    void_media::paths::data().unwrap_or_else(std::env::temp_dir).join("templates")
}

/// Every template in `root`, by name.
pub fn list(root: &Path) -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir(root) else { return vec![] };
    let mut out: Vec<PathBuf> =
        dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == file::EXTENSION)).collect();
    out.sort_by_key(|p| name_of(p).to_lowercase());
    out
}

pub fn name_of(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// The file of the template called `name`, or why it can't be called that
/// (the same names work on Linux and Windows).
pub fn path_for(root: &Path, name: &str) -> Result<PathBuf, String> {
    let name = crate::new_project::validate_name(name)?;
    if name.contains(['<', '>', ':', '"', '|', '?', '*']) || name.chars().any(char::is_control) || name.ends_with('.') {
        return Err("The name can't contain < > : \" | ? * or end with a dot.".into());
    }
    if fs_util::safe_file_name(name, true) != name {
        return Err(format!("Windows keeps the name \"{name}\" for itself. Choose another."));
    }
    if name.chars().count() > 80 {
        return Err("The name is too long.".into());
    }
    Ok(root.join(format!("{name}.{}", file::EXTENSION)))
}

pub fn load(path: &Path) -> Result<ProjectFile, String> {
    file::load(path).map_err(|e| e.to_string())
}

pub fn save(path: &Path, f: &ProjectFile) -> Result<(), String> {
    let write = || {
        path.parent().map_or(Ok(()), std::fs::create_dir_all)?;
        file::write_atomic(path, file::to_string(f).as_bytes())
    };
    write().map_err(|e| e.to_string())
}

/// Give the template at `path` another name; never over another template.
pub fn rename(path: &Path, name: &str) -> Result<PathBuf, String> {
    let to = path_for(path.parent().unwrap_or(Path::new("")), name)?;
    if to == path {
        return Ok(to);
    }
    // Only the case changed on a file system that ignores it: the same file.
    if to.exists() && !file::same_file(path, &to) {
        return Err(format!("There is already a template called \"{}\".", name_of(&to)));
    }
    std::fs::rename(path, &to).map_err(|e| e.to_string())?;
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{Project, Rational};

    #[test]
    fn templates_are_saved_listed_renamed_and_survive_damage() {
        let dir = std::env::temp_dir().join(format!("void-templates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(list(&dir).is_empty());
        let f = ProjectFile::new(Project::new(Rational::new(30, 1), 1080, 1920));
        let short = path_for(&dir, " Shorts ").unwrap();
        let long = path_for(&dir, "long 1.0").unwrap();
        save(&short, &f).unwrap();
        save(&long, &f).unwrap();
        assert_eq!(list(&dir).iter().map(|p| name_of(p)).collect::<Vec<_>>(), ["long 1.0", "Shorts"]);
        assert_eq!(load(&short).unwrap(), f);
        assert!(rename(&short, "long 1.0").unwrap_err().contains("already"));
        assert!(rename(&short, "a/b").is_err() && rename(&short, "what?").is_err());
        assert!(
            path_for(&dir, "con").is_err() && path_for(&dir, "NUL.old").is_err() && path_for(&dir, "Console").is_ok()
        );
        let new = rename(&short, "Vertical").unwrap();
        assert!(!short.exists() && load(&new).unwrap() == f);
        // A missing intro is reported when a project is made from it, and only that.
        let mut intro = f.clone();
        let id = intro.project.add_source(void_core::Source {
            id: 0,
            path: dir.join("gone.mp4"),
            name: "gone.mp4".into(),
            duration: void_core::Time::from_seconds(2.0),
            video: None,
            audio: vec![],
            fingerprint: None,
        });
        save(&new, &intro).unwrap();
        let mut opened = load(&new).unwrap();
        let (issues, _) = crate::session::open_state(&mut opened, Some(&dir.join("P/P.void")), false);
        assert_eq!(issues.iter().map(|i| i.source).collect::<Vec<_>>(), [id]);
        assert_eq!(opened.project.sources.len(), 1);
        std::fs::write(&new, "(version: 22, project: (").unwrap();
        assert!(load(&new).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

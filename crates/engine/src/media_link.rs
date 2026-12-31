//! Finding a project's media again on load, and relinking moved files.
//!
//! A source is accepted at a candidate path only if the file's content
//! matches the [`Fingerprint`](void_core::Fingerprint) stored with the
//! project (size + head/tail hash), so a different file that happens to sit
//! at the old path is reported as replaced instead of silently used.

use crate::proxy::fingerprint;
use std::path::{Path, PathBuf};
use void_core::{Project, ProjectFile, SourceId};

/// A source whose file wasn't found (or was replaced) on load.
#[derive(Clone, Debug)]
pub struct MediaIssue {
    pub source: SourceId,
    pub name: String,
    /// Where it was when the project was saved.
    pub expected: PathBuf,
    /// A file exists there but its content differs (replaced or re-encoded).
    pub replaced: bool,
}

/// Resolve each source's file: next to the project (relative path) first,
/// then the absolute path, accepting a candidate only if its content matches
/// the stored fingerprint. Returns the problems and whether any path changed.
pub fn resolve_media(f: &mut ProjectFile, project_path: Option<&Path>) -> (Vec<MediaIssue>, bool) {
    let mut issues = vec![];
    let mut changed = false;
    let ids: Vec<SourceId> = f.project.sources.iter().map(|s| s.id).collect();
    for id in ids {
        let candidates = match project_path {
            Some(p) => f.candidates(id, p),
            None => f.project.source(id).map(|s| vec![s.path.clone()]).unwrap_or_default(),
        };
        let s = f.project.sources.iter_mut().find(|s| s.id == id).expect("source exists");
        let mut replaced = false;
        let mut found = None;
        for c in candidates.iter().filter(|c| c.is_file()) {
            match (s.fingerprint, fingerprint(c)) {
                (Some(want), Ok(have)) if want.same_content(&have) => found = Some((c.clone(), Some(have))),
                (None, have) => found = Some((c.clone(), have.ok())),
                _ => replaced = true,
            }
            if found.is_some() {
                break;
            }
        }
        match found {
            Some((path, fp)) => {
                if path != s.path {
                    // Another spelling of the same file (the project opened
                    // through a relative path or a symlink) is not a change:
                    // only media found somewhere else marks the project unsaved.
                    if !void_core::file::same_file(&path, &s.path) {
                        log::info!("media {}: found at {}", s.name, path.display());
                        changed = true;
                    }
                    s.path = path;
                }
                if fp.is_some() {
                    s.fingerprint = fp;
                }
                upright_size(s);
            }
            None => {
                issues.push(MediaIssue { source: id, name: s.name.clone(), expected: s.path.clone(), replaced });
            }
        }
    }
    if f.project.resolve_luts(project_path) {
        changed = true;
    }
    (issues, changed)
}

/// Projects saved before pictures were turned upright hold the recorded size
/// of a portrait phone video (1920x1080): take the size it is shown at.
fn upright_size(s: &mut void_core::Source) {
    let Some(v) = s.video.as_mut().filter(|v| v.width != v.height) else { return };
    if void_media::orientation_of(&s.path).swap
        && let Ok(info) = void_media::probe(&s.path)
        && let Some(now) = info.video_streams().next()
        && (now.width, now.height) == (v.height, v.width)
    {
        (v.width, v.height) = (now.width, now.height);
    }
}

/// Other missing files that sit next to `located` (the new location of
/// `from`): same layout relative to the old folder, or the same file name in
/// the new folder. Only files whose content matches are suggested.
pub fn find_siblings(
    project: &Project,
    issues: &[MediaIssue],
    from: &MediaIssue,
    located: &Path,
) -> Vec<(SourceId, PathBuf)> {
    let (Some(old_dir), Some(new_dir)) = (from.expected.parent(), located.parent()) else { return vec![] };
    let mut out = vec![];
    for issue in issues.iter().filter(|i| i.source != from.source) {
        let mut candidates = vec![];
        if let Ok(rel) = issue.expected.strip_prefix(old_dir) {
            candidates.push(new_dir.join(rel));
        }
        if let Some(name) = issue.expected.file_name() {
            candidates.push(new_dir.join(name));
        }
        let want = project.source(issue.source).and_then(|s| s.fingerprint);
        if let Some(c) = candidates.into_iter().find(|c| {
            c.is_file()
                && match (want, fingerprint(c)) {
                    (Some(w), Ok(h)) => w.same_content(&h),
                    (None, _) => true,
                    _ => false,
                }
        }) {
            out.push((issue.source, c));
        }
    }
    out
}

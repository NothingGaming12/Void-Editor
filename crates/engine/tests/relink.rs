//! Finding media again on load: moved files, moved folders, replaced files,
//! and projects moved together with their media.

use std::path::{Path, PathBuf};
use void_core::{Project, ProjectFile, Rational, Source, SourceId, SourceVideo, Time, file};
use void_engine::media_link::{find_siblings, resolve_media};

struct Fixture {
    root: PathBuf,
    project_path: PathBuf,
    file: ProjectFile,
    ids: Vec<SourceId>,
}

/// `root/proj/edit.void` referencing `root/media/{a,b}.mp4` and `root/media/sub/c.mp4`.
fn fixture(name: &str) -> Fixture {
    let root = std::env::temp_dir().join(format!("void-relink-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("media/sub")).unwrap();
    std::fs::create_dir_all(root.join("proj")).unwrap();
    let mut project = Project::new(Rational::new(60, 1), 1920, 1080);
    let mut ids = vec![];
    for (i, rel) in ["media/a.mp4", "media/b.mp4", "media/sub/c.mp4"].iter().enumerate() {
        let path = root.join(rel);
        // Distinct content; one file spans more than head + tail.
        let len = if i == 0 { 5 * 1024 * 1024 } else { 1000 + i };
        std::fs::write(&path, vec![i as u8 + 1; len]).unwrap();
        let path = void_core::file::canonical(&path).unwrap();
        ids.push(project.add_source(Source {
            id: 0,
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            fingerprint: Some(void_engine::fingerprint(&path).unwrap()),
            path,
            duration: Time::from_seconds(10.0),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: Rational::new(60, 1),
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: vec![],
        }));
        project.append_source(*ids.last().unwrap());
    }
    let project_path = root.join("proj/edit.void");
    let mut f = ProjectFile::new(project);
    f.set_relative_paths(&project_path);
    file::write_atomic(&project_path, file::to_string(&f).as_bytes()).unwrap();
    Fixture { root, project_path, file: f, ids }
}

fn reload(fx: &Fixture, project_path: &Path) -> ProjectFile {
    file::load(project_path).unwrap_or_else(|_| fx.file.clone())
}

#[test]
fn unmoved_media_resolves_without_changes() {
    let fx = fixture("same");
    let mut f = reload(&fx, &fx.project_path);
    let (issues, changed) = resolve_media(&mut f, Some(&fx.project_path));
    assert!(issues.is_empty() && !changed);
    assert_eq!(f.project, fx.file.project);
    std::fs::remove_dir_all(&fx.root).unwrap();
}

#[test]
fn one_moved_file_is_reported_and_relinked() {
    let fx = fixture("one");
    std::fs::create_dir_all(fx.root.join("elsewhere")).unwrap();
    let moved = fx.root.join("elsewhere/a renamed.mp4");
    std::fs::rename(fx.root.join("media/a.mp4"), &moved).unwrap();
    let mut f = reload(&fx, &fx.project_path);
    let (issues, _) = resolve_media(&mut f, Some(&fx.project_path));
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].source, fx.ids[0]);
    assert!(!issues[0].replaced);
    // Clips are never dropped: the source stays (offline) with all its clips.
    assert_eq!(f.project.tracks.iter().map(|t| t.clips.len()).sum::<usize>(), 3);
    // Locating it: content matches; nothing else is missing, so no suggestions.
    let fp = void_engine::fingerprint(&moved).unwrap();
    assert!(f.project.source(fx.ids[0]).unwrap().fingerprint.unwrap().same_content(&fp));
    assert!(find_siblings(&f.project, &issues, &issues[0], &moved).is_empty());
    std::fs::remove_dir_all(&fx.root).unwrap();
}

#[test]
fn moved_folder_relinks_the_rest_from_one_file() {
    let fx = fixture("folder");
    std::fs::rename(fx.root.join("media"), fx.root.join("footage 2026")).unwrap();
    let mut f = reload(&fx, &fx.project_path);
    let (issues, _) = resolve_media(&mut f, Some(&fx.project_path));
    assert_eq!(issues.len(), 3);
    // The user locates a.mp4; b.mp4 (same folder) and sub/c.mp4 (same layout) are offered.
    let located = fx.root.join("footage 2026/a.mp4");
    let a = issues.iter().find(|i| i.source == fx.ids[0]).unwrap();
    let mut found = find_siblings(&f.project, &issues, a, &located);
    found.sort();
    assert_eq!(
        found,
        vec![(fx.ids[1], fx.root.join("footage 2026/b.mp4")), (fx.ids[2], fx.root.join("footage 2026/sub/c.mp4"))]
    );
    std::fs::remove_dir_all(&fx.root).unwrap();
}

#[test]
fn replaced_file_is_not_used_silently() {
    let fx = fixture("replaced");
    // Same name and size, different content (e.g. a re-encode).
    std::fs::write(fx.root.join("media/b.mp4"), vec![9u8; 1001]).unwrap();
    let mut f = reload(&fx, &fx.project_path);
    let before = f.project.source(fx.ids[1]).unwrap().path.clone();
    let (issues, _) = resolve_media(&mut f, Some(&fx.project_path));
    assert_eq!(issues.len(), 1);
    assert!(issues[0].replaced);
    assert_eq!(f.project.source(fx.ids[1]).unwrap().path, before);
    std::fs::remove_dir_all(&fx.root).unwrap();
}

#[test]
fn project_moved_with_its_media_uses_relative_paths() {
    let fx = fixture("together");
    let new_root = fx.root.with_file_name(format!("{}-moved", fx.root.file_name().unwrap().to_string_lossy()));
    let _ = std::fs::remove_dir_all(&new_root);
    std::fs::rename(&fx.root, &new_root).unwrap();
    let project_path = new_root.join("proj/edit.void");
    let mut f = file::load(&project_path).unwrap();
    let (issues, changed) = resolve_media(&mut f, Some(&project_path));
    assert!(issues.is_empty(), "{issues:?}");
    assert!(changed);
    assert_eq!(
        f.project.source(fx.ids[2]).unwrap().path,
        void_core::file::canonical(&new_root).unwrap().join("media/sub/c.mp4")
    );
    std::fs::remove_dir_all(&new_root).unwrap();
}

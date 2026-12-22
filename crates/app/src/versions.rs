//! Version history: snapshots of a saved project, taken on every save and
//! every few minutes while it changes, in
//! `<local data>/versions/<project>-<hash of its path>/<unix time>-<number>-<pid>.void`.
//!
//! Each is a complete project file (it can be opened by hand) with one
//! comment line first that holds the list's summary, so listing reads a few
//! bytes per file. Media files are referred to, never touched. This module is
//! the store; the window is [`crate::versions_ui`].

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;
use void_core::file::{self, ProjectFile};

/// A snapshot at least this often while the project keeps changing.
pub const EVERY: Duration = Duration::from_secs(5 * 60);

/// What is kept.
#[derive(Clone, Copy)]
pub struct Limits {
    /// Versions of one project, and their size.
    pub count: usize,
    pub bytes: u64,
    /// All projects together.
    pub total_bytes: u64,
}

pub const LIMITS: Limits = Limits { count: 100, bytes: 100_000_000, total_bytes: 500_000_000 };

/// All versions younger than this are kept; then one per hour…
const KEEP_ALL_SECS: u64 = 3 * 3600;
/// …and past this one per day.
const KEEP_HOURLY_SECS: u64 = 2 * 86_400;

/// Why a version was taken.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Saved,
    Automatic,
    /// The state that a restore replaced.
    BeforeRestore,
}

impl Kind {
    const ALL: [(Kind, &'static str); 3] =
        [(Kind::Saved, "saved"), (Kind::Automatic, "automatic"), (Kind::BeforeRestore, "before-restore")];

    fn id(self) -> &'static str {
        Self::ALL.iter().find(|(k, _)| *k == self).map_or("saved", |(_, id)| id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Saved => "Saved",
            Kind::Automatic => "Automatic",
            Kind::BeforeRestore => "Before a restore",
        }
    }
}

/// A version in the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    pub path: PathBuf,
    /// When it was taken, seconds since the epoch.
    pub unix: u64,
    pub bytes: u64,
    /// `None`: its first line can't be read (a damaged file).
    pub summary: Option<Summary>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub kind: Kind,
    pub clips: usize,
    pub seconds: f64,
    /// The last edit before it, in the words of the undo history.
    pub last_edit: String,
}

const MARK: &str = "// Version: ";

impl Summary {
    pub fn of(kind: Kind, project: &void_core::Project, last_edit: &str) -> Self {
        Summary {
            kind,
            clips: project.tracks.iter().map(|t| t.clips.len()).sum(),
            seconds: project.duration().as_seconds(),
            last_edit: last_edit.chars().filter(|c| !c.is_control()).take(80).collect(),
        }
    }

    fn line(&self) -> String {
        format!("{MARK}{}; {}; {:.3}; {}\n", self.kind.id(), self.clips, self.seconds, self.last_edit)
    }

    fn parse(line: &str) -> Option<Self> {
        let mut it = line.strip_prefix(MARK)?.splitn(4, "; ");
        let kind = it.next()?;
        Some(Summary {
            kind: Kind::ALL.iter().find(|(_, id)| *id == kind)?.0,
            clips: it.next()?.parse().ok()?,
            seconds: it.next()?.parse::<f64>().ok().filter(|s| s.is_finite() && *s >= 0.0)?,
            last_edit: it.next()?.trim_end().to_string(),
        })
    }
}

/// The folder of all projects' versions.
pub fn root() -> PathBuf {
    void_media::paths::local_data_sub("versions").unwrap_or_else(|| std::env::temp_dir().join("void-editor-versions"))
}

/// The folder of the versions of the project saved at `project`.
pub fn dir_of(root: &Path, project: &Path) -> PathBuf {
    let path = file::canonical(project).unwrap_or_else(|_| project.to_path_buf());
    // FNV-1a: stable between builds, unlike the standard library's hasher.
    let hash = path
        .to_string_lossy()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    let stem: String = project.file_stem().unwrap_or_default().to_string_lossy().chars().take(40).collect();
    let stem: String = stem.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
    root.join(format!("{stem}-{hash:016x}"))
}

fn time_of(path: &Path) -> Option<u64> {
    if path.extension()? != file::EXTENSION {
        return None;
    }
    path.file_stem()?.to_str()?.split('-').next()?.parse().ok()
}

/// The versions in `dir`, newest first. Anything else in the folder is ignored.
pub fn list(dir: &Path) -> Vec<Version> {
    let mut out = vec![];
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let (Some(unix), Ok(meta)) = (time_of(&path), entry.metadata()) else { continue };
        if !meta.is_file() {
            continue;
        }
        let mut head = vec![];
        let _ = std::fs::File::open(&path).and_then(|f| f.take(1024).read_to_end(&mut head));
        let head = String::from_utf8_lossy(&head);
        let summary = head.lines().next().and_then(Summary::parse);
        out.push(Version { path, unix, bytes: meta.len(), summary });
    }
    out.sort_by(|a, b| (b.unix, &b.path).cmp(&(a.unix, &a.path)));
    out
}

/// Read a version. A damaged one is an error, never a panic.
pub fn load(path: &Path) -> Result<ProjectFile, String> {
    void_media::guard::catch("reading a version", || file::load(path))
        .map_err(|_| "the file is damaged".to_string())?
        .map_err(|e| e.to_string())
}

/// Write a version of `f` taken at `now` into `dir`, then clean up. `false`:
/// nothing written, since the newest version is the same project.
pub fn write(dir: &Path, f: &ProjectFile, summary: &Summary, now: u64, limits: Limits) -> std::io::Result<bool> {
    let newest = list(dir).into_iter().next();
    if let Some(v) = &newest
        && load(&v.path).is_ok_and(|old| old.project == f.project)
    {
        return Ok(false);
    }
    std::fs::create_dir_all(dir)?;
    // Never earlier than the newest, whatever the clock did, so the order holds;
    // numbered within a second for the same reason.
    let now = newest.map_or(now, |v| now.max(v.unix));
    let same = list(dir).iter().filter(|v| v.unix == now).count();
    let path = dir.join(format!("{now}-{same:03}-{}.{}", std::process::id(), file::EXTENSION));
    file::write_atomic(&path, (summary.line() + &file::to_string(f)).as_bytes())?;
    clean(dir, now, limits);
    if let Some(root) = dir.parent() {
        clean_all(root, &path, limits.total_bytes);
    }
    Ok(true)
}

/// Which of `versions` (newest first) to delete.
fn surplus(versions: &[Version], now: u64, limits: Limits) -> Vec<PathBuf> {
    let mut out = vec![];
    let (mut kept, mut bytes, mut last_slot) = (0usize, 0u64, None);
    for v in versions {
        let age = now.saturating_sub(v.unix);
        // The newest of each hour, then of each day.
        let slot = match age {
            0..=KEEP_ALL_SECS => None,
            a if a <= KEEP_HOURLY_SECS => Some((1, v.unix / 3600)),
            _ => Some((2, v.unix / 86_400)),
        };
        let crowded = slot.is_some() && slot == last_slot;
        // The newest is kept however large it is.
        let full = kept > 0 && (kept >= limits.count || bytes + v.bytes > limits.bytes);
        if crowded || full {
            out.push(v.path.clone());
        } else {
            last_slot = slot;
            kept += 1;
            bytes += v.bytes;
        }
    }
    out
}

fn clean(dir: &Path, now: u64, limits: Limits) {
    for p in surplus(&list(dir), now, limits) {
        let _ = std::fs::remove_file(p);
    }
    // Left over from an interrupted write.
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a.as_secs() > 3600));
        if name.starts_with('.') && name.contains(".tmp-") && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Delete the oldest versions of any project until all fit in `total`; `keep` stays.
fn clean_all(root: &Path, keep: &Path, total: u64) {
    let mut all: Vec<(u64, u64, PathBuf)> = vec![];
    for d in std::fs::read_dir(root).into_iter().flatten().flatten() {
        for e in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            if let (Some(unix), Ok(m)) = (time_of(&e.path()), e.metadata()) {
                all.push((unix, m.len(), e.path()));
            }
        }
    }
    let mut size: u64 = all.iter().map(|a| a.1).sum();
    all.sort();
    for (_, bytes, path) in all {
        if size <= total {
            break;
        }
        if path != keep && std::fs::remove_file(&path).is_ok() {
            size -= bytes;
            // The project's folder, if that was its last version.
            let _ = path.parent().map(std::fs::remove_dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{Project, Rational, TextClip, Time};

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("void-versions-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    fn project(clips: usize) -> ProjectFile {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        for i in 0..clips {
            p.add_text(TextClip::new("x"), Time::from_seconds(i as f64), Time::from_seconds(1.0), 0);
        }
        ProjectFile::new(p)
    }

    fn take(dir: &Path, clips: usize, at: u64, limits: Limits) -> bool {
        let f = project(clips);
        write(dir, &f, &Summary::of(Kind::Saved, &f.project, "Add text; big\n"), at, limits).unwrap()
    }

    #[test]
    fn a_version_is_listed_and_reads_back() {
        let d = temp("list");
        let dir = d.0.join("a");
        assert!(list(&dir).is_empty(), "no folder yet");
        assert!(take(&dir, 1, 100, LIMITS));
        assert!(!take(&dir, 1, 200, LIMITS), "nothing changed");
        assert!(take(&dir, 2, 200, LIMITS));
        assert!(take(&dir, 3, 200, LIMITS), "two within a second");
        assert!(take(&dir, 4, 50, LIMITS), "the clock went back");
        let v = list(&dir);
        assert_eq!(v.len(), 4);
        assert_eq!(load(&v[0].path).unwrap().project, project(4).project, "newest first");
        assert_eq!(v[3].unix, 100);
        let s = v[3].summary.clone().unwrap();
        assert_eq!((s.kind, s.clips, s.seconds, s.last_edit.as_str()), (Kind::Saved, 1, 1.0, "Add text; big"));
    }

    #[test]
    fn damaged_versions_are_listed_but_do_no_harm() {
        let d = temp("bad");
        take(&d.0, 1, 100, LIMITS);
        let good = std::fs::read(&list(&d.0)[0].path).unwrap();
        std::fs::write(d.0.join("200-1.void"), b"").unwrap();
        std::fs::write(d.0.join("201-1.void"), [0xffu8; 4000]).unwrap();
        std::fs::write(d.0.join("202-1.void"), &good[..good.len() / 2]).unwrap();
        std::fs::write(d.0.join("203-1.void"), "// Version: saved; -4; NaN; x\n(version: 9999)").unwrap();
        std::fs::write(d.0.join("notes.txt"), b"mine").unwrap();
        std::fs::create_dir(d.0.join("204-1.void")).unwrap();
        let v = list(&d.0);
        assert_eq!(v.iter().map(|v| v.unix).collect::<Vec<_>>(), [203, 202, 201, 200, 100]);
        assert_eq!(v.iter().filter(|v| v.summary.is_none()).count(), 3);
        assert!(v[..4].iter().all(|v| load(&v.path).is_err()));
        // A damaged newest version doesn't stop the next one.
        assert!(take(&d.0, 1, 300, LIMITS));
        assert!(d.0.join("notes.txt").exists());
    }

    #[test]
    fn old_versions_thin_out_and_the_limits_hold() {
        let v = |unix: u64, bytes: u64| Version { path: format!("{unix}").into(), unix, bytes, summary: None };
        let now = 100 * 86_400;
        // Every 5 minutes for ten days, newest first.
        let all: Vec<Version> = (0..2880).map(|i| v(now - i * 300, 10)).collect();
        let gone = surplus(&all, now, LIMITS).len();
        let kept = all.len() - gone;
        assert!((37 + 40..=100).contains(&kept), "{kept}: 3 hours of all, 45 hours, 8 days");
        assert!(!surplus(&all, now, LIMITS).contains(&all[0].path));
        assert_eq!(all.len() - surplus(&all, now, Limits { count: 5, ..LIMITS }).len(), 5);
        assert_eq!(all.len() - surplus(&all, now, Limits { bytes: 35, ..LIMITS }).len(), 3);
        assert_eq!(
            surplus(&[v(now, 10), v(now - 1, 1)], now, Limits { bytes: 5, ..LIMITS }).len(),
            1,
            "never the newest"
        );
    }

    #[test]
    fn all_projects_share_a_size_limit() {
        let d = temp("total");
        let (a, b) = (dir_of(&d.0, Path::new("/v/My film.void")), dir_of(&d.0, Path::new("/w/My film.void")));
        assert_ne!(a, b, "the same name in two folders");
        assert!(a.file_name().unwrap().to_str().unwrap().starts_with("My_film-"));
        take(&a, 1, 100, LIMITS);
        take(&a, 2, 200, LIMITS);
        take(&b, 1, 300, LIMITS);
        assert_eq!((list(&a).len(), list(&b).len()), (2, 1));
        take(&b, 2, 400, Limits { total_bytes: 1, ..LIMITS });
        assert_eq!((list(&a).len(), list(&b).len()), (0, 1), "only the one just written is left");
        assert!(!a.exists());
    }
}

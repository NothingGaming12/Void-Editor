//! Sound-effects library: a folder scanned recursively for audio files.
//!
//! [`SoundLibrary::scan`] walks the folder on a low-priority background
//! thread. Every file gets its duration and a small waveform
//! ([`WAVE_POINTS`] peak bytes) from one quick mono 8 kHz decode. Results are
//! cached in `~/.cache/void-editor/sounds/index-<hash of folder>.tsv`, keyed
//! by size and modification time, so reopening a big folder costs a directory
//! walk and no decoding. The list fills in while it is being built.
//!
//! Nothing here touches the player: previews decode with [`decode_preview`]
//! and play through the audio-scrub snippet path.

use anyhow::{Context, Result};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use void_core::file::Fnv64;
use void_media::AudioDecoder;

/// File extensions (lower case) the library lists.
pub const EXTENSIONS: [&str; 5] = ["wav", "mp3", "ogg", "flac", "m4a"];
/// Peak bytes in an entry's small waveform.
pub const WAVE_POINTS: usize = 48;
/// Sample rate of the analysis decode.
const ANALYSIS_RATE: u32 = 8_000;
/// Only this much of a file is decoded for its waveform; the rest is ignored.
const ANALYSIS_SECONDS: usize = 60;
/// Longest preview decoded, seconds.
pub const PREVIEW_SECONDS: usize = 30;
const CACHE_HEADER: &str = "VESI 1";

/// One audio file in the library.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundEntry {
    pub path: PathBuf,
    /// Path relative to the library folder, `/`-separated (folder groups come from it).
    pub rel: String,
    pub duration_secs: f64,
    /// [`WAVE_POINTS`] peak values over the analysed stretch (0-255).
    pub wave: Vec<u8>,
    size: u64,
    mtime: u128,
}

/// What a scan has found so far.
#[derive(Default)]
struct Shared {
    entries: Vec<SoundEntry>,
    /// Files found by the walk (the denominator of the progress).
    total: usize,
    done: bool,
    /// Bumped whenever `entries` changes.
    revision: u64,
}

/// A running (or finished) scan of one folder. Dropping it cancels the scan.
pub struct SoundLibrary {
    folder: PathBuf,
    shared: Arc<Mutex<Shared>>,
    cancel: Arc<AtomicBool>,
}

/// A snapshot of the library for drawing.
pub struct Snapshot {
    pub entries: Vec<SoundEntry>,
    pub total: usize,
    pub done: bool,
    pub revision: u64,
}

impl SoundLibrary {
    /// Start scanning `folder` in the background.
    pub fn scan(folder: &Path) -> Self {
        Self::start(folder, false)
    }

    /// [`SoundLibrary::scan`] of the sounds that come with the editor, writing
    /// the ones missing from `folder` first (see [`crate::sound_pack`]).
    pub fn scan_pack(folder: &Path) -> Self {
        Self::start(folder, true)
    }

    fn start(folder: &Path, pack: bool) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (s, c, f) = (shared.clone(), cancel.clone(), folder.to_path_buf());
        let s2 = shared.clone();
        let spawned = void_media::guard::spawn_with(
            "sound-scan",
            "the sound library scan",
            move || {
                void_media::process::lower_thread_priority();
                if pack && let Err(e) = crate::sound_pack::install(&f, &c) {
                    // Whatever could be written is still listed.
                    log::warn!("sound library {}: {e}", f.display());
                }
                run_scan(&f, &s, &c);
            },
            // Show what was found so far as finished rather than scanning forever.
            move |_| s2.lock().done = true,
        );
        if let Err(e) = spawned {
            log::error!("sound scan thread: {e}");
            shared.lock().done = true;
        }
        Self { folder: folder.to_path_buf(), shared, cancel }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Revision counter: changes when the list does (cheap to poll).
    pub fn revision(&self) -> u64 {
        self.shared.lock().revision
    }

    pub fn snapshot(&self) -> Snapshot {
        let s = self.shared.lock();
        Snapshot { entries: s.entries.clone(), total: s.total, done: s.done, revision: s.revision }
    }
}

impl Drop for SoundLibrary {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// True for a file name with one of [`EXTENSIONS`].
pub fn is_sound_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Every sound file under `folder` (recursively; symlinked folders are not
/// followed, so a loop cannot hang the scan), sorted by relative path.
/// Each result is (path, relative path, size, mtime in ns).
pub fn walk(folder: &Path, cancel: &AtomicBool) -> Vec<(PathBuf, String, u64, u128)> {
    let mut out = vec![];
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        for e in read.flatten() {
            let path = e.path();
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                stack.push(path);
            } else if is_sound_file(&path)
                && let Ok(meta) = std::fs::metadata(&path)
                && meta.is_file()
            {
                let Ok(rel) = path.strip_prefix(folder) else { continue };
                let rel = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                out.push((path, rel, meta.len(), mtime));
            }
        }
    }
    out.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then_with(|| a.1.cmp(&b.1)));
    out
}

fn run_scan(folder: &Path, shared: &Mutex<Shared>, cancel: &AtomicBool) {
    let files = walk(folder, cancel);
    let cache_path = cache_path(folder);
    let cached: HashMap<String, SoundEntry> = cache_path
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| parse_index(&t, folder).into_iter().map(|e| (e.rel.clone(), e)).collect())
        .unwrap_or_default();
    shared.lock().total = files.len();
    let mut fresh = 0usize;
    for (path, rel, size, mtime) in files {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let entry = match cached.get(&rel) {
            Some(c) if c.size == size && c.mtime == mtime => c.clone(),
            _ => match analyse(&path) {
                Ok((duration_secs, wave)) => {
                    fresh += 1;
                    SoundEntry { path, rel, duration_secs, wave, size, mtime }
                }
                Err(e) => {
                    log::debug!("sounds: skipping {}: {e:#}", path.display());
                    shared.lock().total -= 1;
                    continue;
                }
            },
        };
        let mut s = shared.lock();
        s.entries.push(entry);
        s.revision += 1;
        drop(s);
        // Save progress now and then, so an interrupted first scan is not lost.
        if fresh > 0 && fresh.is_multiple_of(100) {
            save_index(cache_path.as_deref(), shared);
        }
    }
    {
        let mut s = shared.lock();
        s.done = true;
        s.revision += 1;
    }
    if fresh > 0 || cached.len() != shared.lock().entries.len() {
        save_index(cache_path.as_deref(), shared);
    }
}

fn save_index(path: Option<&Path>, shared: &Mutex<Shared>) {
    let Some(path) = path else { return };
    let text = serialize_index(&shared.lock().entries);
    let result = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(path.with_extension("partial"), text))
        .and_then(|_| std::fs::rename(path.with_extension("partial"), path));
    if let Err(e) = result {
        log::warn!("sound index {}: {e}", path.display());
    }
}

/// Where the index of `folder` is cached.
pub fn cache_path(folder: &Path) -> Option<PathBuf> {
    let mut h = Fnv64::new();
    h.write(folder.as_os_str().as_encoded_bytes());
    Some(void_media::paths::cache()?.join("sounds").join(format!("index-{:016x}.tsv", h.finish())))
}

/// Duration and small waveform of a file: one mono 8 kHz decode of (at most)
/// its first [`ANALYSIS_SECONDS`]; the duration comes from the container.
fn analyse(path: &Path) -> Result<(f64, Vec<u8>)> {
    let info = void_media::probe(path)?;
    let mut dec = AudioDecoder::open(path, None, ANALYSIS_RATE, 1)?;
    let limit = ANALYSIS_SECONDS * ANALYSIS_RATE as usize;
    let mut samples: Vec<f32> = vec![];
    while samples.len() < limit {
        match dec.next_chunk()? {
            Some(c) => samples.extend(c.samples),
            None => break,
        }
    }
    samples.truncate(limit);
    let duration = if info.duration.as_seconds() > 0.0 {
        info.duration.as_seconds()
    } else {
        samples.len() as f64 / ANALYSIS_RATE as f64
    };
    Ok((duration, wave_of(&samples)))
}

/// [`WAVE_POINTS`] peaks (0-255) spread evenly over `samples`.
pub fn wave_of(samples: &[f32]) -> Vec<u8> {
    (0..WAVE_POINTS)
        .map(|i| {
            let (a, b) = (i * samples.len() / WAVE_POINTS, (i + 1) * samples.len() / WAVE_POINTS);
            let peak = samples[a..b.max(a)].iter().fold(0.0f32, |m, s| m.max(s.abs()));
            (peak.min(1.0) * 255.0).round() as u8
        })
        .collect()
}

/// Decode a file for preview: stereo f32 at `rate`, at most [`PREVIEW_SECONDS`].
pub fn decode_preview(path: &Path, rate: u32) -> Result<Vec<f32>> {
    let mut dec = AudioDecoder::open(path, None, rate, 2).with_context(|| format!("{}", path.display()))?;
    let limit = PREVIEW_SECONDS * rate as usize * 2;
    let mut out: Vec<f32> = vec![];
    while out.len() < limit {
        match dec.next_chunk()? {
            Some(c) => out.extend(c.samples),
            None => break,
        }
    }
    out.truncate(limit);
    Ok(out)
}

/// The cache file's text: a header, then one tab-separated line per entry
/// (`rel size mtime duration_ms wave-hex`). Names with tabs or newlines are not stored.
pub fn serialize_index(entries: &[SoundEntry]) -> String {
    let mut out = format!("{CACHE_HEADER}\n");
    for e in entries.iter().filter(|e| !e.rel.contains(['\t', '\n'])) {
        let hex: String = e.wave.iter().map(|b| format!("{b:02x}")).collect();
        out += &format!("{}\t{}\t{}\t{}\t{hex}\n", e.rel, e.size, e.mtime, (e.duration_secs * 1000.0).round() as u64);
    }
    out
}

/// Parse [`serialize_index`] output; bad lines or a wrong header are skipped.
pub fn parse_index(text: &str, folder: &Path) -> Vec<SoundEntry> {
    let mut lines = text.lines();
    if lines.next() != Some(CACHE_HEADER) {
        return vec![];
    }
    lines
        .filter_map(|l| {
            let mut f = l.split('\t');
            let rel = f.next()?.to_string();
            let size = f.next()?.parse().ok()?;
            let mtime = f.next()?.parse().ok()?;
            let ms: u64 = f.next()?.parse().ok()?;
            let hex = f.next()?;
            let wave: Vec<u8> =
                (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
            (wave.len() == WAVE_POINTS).then(|| SoundEntry {
                path: folder.join(&rel),
                rel,
                duration_secs: ms as f64 / 1000.0,
                wave,
                size,
                mtime,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows: a junction (what `mklink /J` makes, no admin rights needed)
    /// pointing back up the tree is not followed, so the scan ends.
    #[cfg(windows)]
    #[test]
    fn a_junction_loop_does_not_hang_the_scan() {
        let root = std::env::temp_dir().join(format!("void-sounds-junction-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sfx")).unwrap();
        std::fs::write(root.join("sfx").join("hit.wav"), b"RIFF").unwrap();
        let link = root.join("sfx").join("loop");
        let made =
            void_media::process::command("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&root).output().unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stdout));
        let files = walk(&root, &AtomicBool::new(false));
        let rels: Vec<_> = files.iter().map(|f| f.1.as_str()).collect();
        assert_eq!(rels, ["sfx/hit.wav"]);
        std::fs::remove_dir(&link).unwrap(); // the junction itself, not its target
        std::fs::remove_dir_all(&root).unwrap();
    }
    fn entry(rel: &str) -> SoundEntry {
        SoundEntry {
            path: Path::new("/lib").join(rel),
            rel: rel.into(),
            duration_secs: 1.234,
            wave: (0..WAVE_POINTS as u8).collect(),
            size: 99,
            mtime: 123_456_789_012,
        }
    }

    #[test]
    fn index_round_trips_and_skips_bad_lines() {
        let entries = vec![entry("a.wav"), entry("drums/kick one.flac")];
        let text = serialize_index(&entries);
        assert_eq!(parse_index(&text, Path::new("/lib")), entries);
        let broken = format!("{text}garbage\nx\t1\t2\t3\tzz\n");
        assert_eq!(parse_index(&broken, Path::new("/lib")).len(), 2);
        assert!(parse_index("VESI 9\n", Path::new("/lib")).is_empty());
        assert!(serialize_index(&[entry("bad\tname.wav")]).lines().count() == 1, "tabbed names are not stored");
    }

    #[test]
    fn extensions_are_case_insensitive() {
        for ok in ["a.wav", "B.MP3", "c.Ogg", "d.flac", "e.m4a"] {
            assert!(is_sound_file(Path::new(ok)), "{ok}");
        }
        for no in ["a.txt", "b.mp4", "wav", "c.wav.bak"] {
            assert!(!is_sound_file(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn wave_has_fixed_size_and_follows_the_loudness() {
        let mut s = vec![0.0f32; 4800];
        s[4000] = 0.5;
        let w = wave_of(&s);
        assert_eq!(w.len(), WAVE_POINTS);
        assert_eq!(w.iter().max(), Some(&128));
        assert_eq!(w[0], 0);
        assert_eq!(wave_of(&[]).len(), WAVE_POINTS, "empty audio still gives a flat wave");
    }

    #[test]
    fn walk_is_recursive_filtered_and_sorted() {
        let dir = std::env::temp_dir().join(format!("void-sounds-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("b/deep")).unwrap();
        std::fs::create_dir_all(dir.join("a")).unwrap();
        for f in ["z.wav", "a/one.MP3", "b/deep/two.ogg", "b/readme.txt", "a/pic.png"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let found = walk(&dir, &AtomicBool::new(false));
        let rels: Vec<_> = found.iter().map(|f| f.1.as_str()).collect();
        assert_eq!(rels, ["a/one.MP3", "b/deep/two.ogg", "z.wav"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

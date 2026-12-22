//! Project files (`.void`): human-readable RON with a schema version.
//!
//! - [`ProjectFile`] is the current schema ([`VERSION`]). Times are integer
//!   flicks, like everywhere else in the model.
//! - Older versions are kept as frozen structs (module `v1`, …) and migrated
//!   forward on load, so a file saved by any earlier Void Editor still opens.
//!   Files from a *newer* version are refused with a clear error rather than
//!   half-read.
//! - Media is referenced by absolute path (in [`Source::path`]) plus a path
//!   relative to the project file ([`MediaRef::relative`]), and identified by a
//!   content [`Fingerprint`] so moved or replaced files are detected.
//! - [`write_atomic`] writes via a temp file + rename, so a crash mid-write
//!   leaves either the old or the new file, never a torn one.
//!
//! Adding a version: copy the current structs into a frozen `vN` module, bump
//! [`VERSION`], change the current structs, and add `vN → current` to
//! [`from_str`]. A version whose only change is new fields with neutral
//! defaults can migrate by parsing with the current structs (v2 → v3), and
//! still gets a bump when an older build would silently drop the new data.
//!
//! History: v1 = Phase 4 model. v2 = mixer, marks, relative media, view and
//! export state. v3 = per-clip `speed` and `keep_pitch` (an older build
//! would ignore them and play the clips at the wrong speed, so v2 builds
//! refuse v3 files instead). v4 = text clips. v5 = the zoom lane
//! (`Project::zooms`); a v4 build would drop the blocks, so it refuses v5.
//! v6 = effects: the blur lane (`Project::blurs`) and per-clip `chroma_key`;
//! a v5 build would drop both, so it refuses v6. v7 = blur sub-lanes and the
//! per-block text switch (`BlurBlock::lane`, `blur_text`); a v6 build would
//! put every block back in one lane and blur text again, so it refuses v7.
//! v8 = per-clip `crop`; a v7 build would show cropped clips whole, so it
//! refuses v8. v9 = transitions (`Clip::transition_in`); a v8 build would
//! play hard cuts instead, so it refuses v9. v10 = reversed clips
//! (`Clip::reverse`); a v9 build would play them forwards, so it refuses v10. v11 = the black box blur style
//! (`BlurKind::BlackBox`); a v10 build cannot read the new variant, so it
//! refuses v11. v12 = generated caption sets
//! (`TextClip::caption_set`); a v11 build would drop the field on save and lose
//! the grouping, so it refuses v12. v13 = markers (`Project::markers`); a v12
//! build would drop them on save, so it refuses v13. v14 = text animation
//! presets, per-word caption timings and the word highlight style
//! (`TextClip::{anim_in, anim_out, words}`, `TextStyle::highlight`); a v13 build
//! would drop them on save, so it refuses v14. v15 = per-clip `vignette` and
//! `glow`, and the shake lane (`Project::shakes`); a v14 build would drop them
//! on save, so it refuses v15. v16 = speed ramps (`Project::ramps`,
//! `Clip::ramp`); a v15 build would play the pieces right but drop the ramp
//! grouping on save, so it refuses v16. v17 = per-clip colour correction
//! (`Clip::color`) and the project's LUT files (`Project::luts`); a v16 build would
//! drop them on save and show the clips ungraded, so it refuses v17. v18 =
//! camera follow: a zoom block's moving focus (`ZoomBlock::motion`: a glide or
//! a recorded path); a v17 build would show a fixed zoom and drop the motion on
//! save, so it refuses v18. v19 = per-clip "fit with blurred background"
//! (`Clip::blur_fill`) and the export dialog's blurred-background framing; a v18
//! build would drop the option on save and show black bars, so it refuses v19. v20 = shape and callout clips (`StreamRef::Shape`,
//! `Clip::shape`); a v19 build would fail to read them, so it refuses v20.
//! v21 = the creative batch: per-clip effect stacks (`Clip::effects`, text ids
//! with named values, see [`crate::fx`]) and the extra vignette, glow and
//! colour fields, the later transition kinds and their options, and the later
//! text animations, emphasis and word reveal; a v20 build would drop or fail
//! to read them, so it refuses v21. v22 = the 1.2 batch: music ducking
//! (`Track::duck`, `Project::ducking`), a zoom block's `zoom_captions` and the
//! look of new text (`Project::text_look`); a
//! v21 build would drop them on save, so it refuses v22.

use crate::project::{Project, SourceId};
use crate::time::Time;
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

/// Current schema version.
pub const VERSION: u32 = 22;
/// Project file extension.
pub const EXTENSION: &str = "void";
/// Bytes hashed at each end of a media file for its fingerprint.
pub const FINGERPRINT_SPAN: u64 = 2 * 1024 * 1024;

const HEADER: &str = "// Void Editor project (https://github.com/NothingGaming12/Void-Editor).\n\
// Times are in flicks: 705600000 per second. Paths: `media` holds paths\n\
// relative to this file; `sources[].path` is the absolute path when saved.\n";

/// Identity of a media file's content: size, modification time, and a hash
/// of its size plus the first and last [`FINGERPRINT_SPAN`] bytes.
///
/// Content matches on `size` + `hash`; `mtime` alone changing (a `touch`, a
/// copy without `-p`) is not treated as a different file.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Fingerprint {
    pub size: u64,
    /// Seconds since the Unix epoch (0 if unknown).
    pub mtime: u64,
    pub hash: u64,
}

impl Fingerprint {
    /// Read the head and tail of `path` (cheap: ≤ 4 MB, any file size).
    pub fn of(path: &Path) -> std::io::Result<Self> {
        let mut f = std::fs::File::open(path)?;
        let meta = f.metadata()?;
        let size = meta.len();
        let mtime =
            meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        let mut h = Fnv64::new();
        h.write(&size.to_le_bytes());
        let mut buf = vec![0u8; FINGERPRINT_SPAN.min(size) as usize];
        f.read_exact(&mut buf)?;
        h.write(&buf);
        if size > FINGERPRINT_SPAN {
            let tail = FINGERPRINT_SPAN.min(size - FINGERPRINT_SPAN);
            f.seek(SeekFrom::Start(size - tail))?;
            buf.resize(tail as usize, 0);
            f.read_exact(&mut buf)?;
            h.write(&buf);
        }
        Ok(Self { size, mtime, hash: h.finish() })
    }

    /// Same content (ignores `mtime`).
    pub fn same_content(&self, other: &Fingerprint) -> bool {
        self.size == other.size && self.hash == other.hash
    }
}

/// FNV-1a 64: tiny and stable across Rust versions (unlike `DefaultHasher`),
/// so hashes can be stored in files and cache names.
pub struct Fnv64(u64);

impl Fnv64 {
    pub fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    pub fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= *b as u64;
            self.0 = self.0.wrapping_mul(0x100_0000_01b3);
        }
    }

    pub fn finish(&self) -> u64 {
        self.0
    }
}

impl Default for Fnv64 {
    fn default() -> Self {
        Self::new()
    }
}

/// Where a source's file was, relative to the project file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaRef {
    pub source: SourceId,
    /// Path relative to the project file's folder (`None` if not expressible,
    /// e.g. another drive on Windows).
    pub relative: Option<PathBuf>,
}

/// Timeline view and playhead, restored on load.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewState {
    pub playhead: Time,
    /// Horizontal zoom.
    pub px_per_sec: f32,
    /// Seconds at the left edge of the lanes.
    pub scroll: f64,
    /// Vertical track scroll, pixels.
    pub scroll_y: f32,
}

impl ViewState {
    /// Finite values in range (a hand-edited file could hold NaN or huge numbers).
    pub fn sanitized(mut self) -> Self {
        let d = Self::default();
        self.playhead = self.playhead.bounded().max(Time::ZERO);
        self.px_per_sec =
            if self.px_per_sec.is_finite() { self.px_per_sec.clamp(0.001, 100_000.0) } else { d.px_per_sec };
        self.scroll = if self.scroll.is_finite() { self.scroll.clamp(0.0, 3.6e6) } else { 0.0 };
        self.scroll_y = if self.scroll_y.is_finite() { self.scroll_y.max(0.0) } else { 0.0 };
        self
    }
}

impl Default for ViewState {
    fn default() -> Self {
        Self { playhead: Time::ZERO, px_per_sec: 20.0, scroll: 0.0, scroll_y: 0.0 }
    }
}

/// Export dialog settings, kept per project. Strings rather than engine
/// types so the format doesn't depend on the encoder crate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportPrefs {
    pub path: String,
    /// Legacy preset name ("YouTube 1080p60", …); superseded by `resolution`
    /// and `fps`, still read from old files.
    pub preset: String,
    /// "h264" | "hevc".
    pub codec: String,
    /// `None`: the preset's default for the codec.
    pub bitrate_mbps: Option<f32>,
    pub use_marks: bool,
    pub separate_audio: bool,
    /// Shorts framing: crop (with offset) or fit.
    pub crop: bool,
    pub crop_offset: f32,
    pub software_fallback: bool,
    /// Simple dialog (quality by purpose) rather than Advanced.
    pub simple: bool,
    /// Simple-mode quality: "small" | "balanced" | "high".
    pub quality: String,
    /// "match" or "<w>x<h>". Empty in files from before the presets went away
    /// (`preset` is then read instead).
    pub resolution: String,
    /// "match" or a frame rate. Empty: see `resolution`.
    pub fps: String,
    /// "vbr" | "cbr".
    pub rate_mode: String,
    /// "mp4" | "mkv" | "mov".
    pub container: String,
    /// Soundtrack codec of a video: "aac" | "mp3" | "opus" | "flac".
    pub audio_codec: String,
    /// `None`: the codec's default.
    pub audio_kbps: Option<u32>,
    /// Export only the audio.
    pub audio_only: bool,
    /// Format of an audio-only export: "mp3" | "opus" | "wav" | "flac" | "aac".
    pub audio_format: String,
    /// Also write the markers as YouTube chapters next to the export (`.txt`).
    pub chapters: bool,
    /// Also export the other aspect (vertical from a wide project and the
    /// reverse) as a second job.
    pub dual: bool,
    /// Offset of the second version's crop window, -1..1.
    pub dual_offset: f32,
    /// "auto" (empty) or "<w>x<h>" for the second version.
    pub dual_resolution: String,
    /// Mbit/s of the second version in Advanced; `None` = the size's default.
    pub dual_bitrate_mbps: Option<f32>,
    /// Framing "fit": a blurred copy of the picture fills the bars instead of black.
    pub fit_blur: bool,
    /// The second (other aspect) version is the whole frame fitted over a blurred
    /// background instead of a crop.
    pub dual_fit: bool,
    /// "Fit under a size limit" is on (video exports; each output gets the limit).
    pub size_limit: bool,
    /// The chosen limit: a preset id of `void_engine::size_fit::SIZE_PRESETS`
    /// ("discord-10", "25", …) or "custom".
    pub size_limit_choice: String,
    /// The custom limit in MB (1 MB = 1 000 000 bytes).
    pub size_limit_mb: f32,
}

impl ExportPrefs {
    /// Finite values in range (a hand-edited file could hold NaN or infinity).
    pub fn sanitized(mut self) -> Self {
        let d = Self::default();
        let unit = |x: f32| if x.is_finite() { x.clamp(-1.0, 1.0) } else { 0.0 };
        self.crop_offset = unit(self.crop_offset);
        self.dual_offset = unit(self.dual_offset);
        let rate = |x: Option<f32>| x.filter(|v| v.is_finite() && *v > 0.0).map(|v| v.min(1000.0));
        self.bitrate_mbps = rate(self.bitrate_mbps);
        self.dual_bitrate_mbps = rate(self.dual_bitrate_mbps);
        self.size_limit_mb =
            if self.size_limit_mb.is_finite() { self.size_limit_mb.clamp(0.1, 1.0e6) } else { d.size_limit_mb };
        self
    }
}

impl Default for ExportPrefs {
    fn default() -> Self {
        Self {
            path: String::new(),
            preset: String::new(),
            codec: "h264".into(),
            bitrate_mbps: None,
            use_marks: true,
            separate_audio: false,
            crop: true,
            crop_offset: 0.0,
            software_fallback: true,
            simple: true,
            quality: "balanced".into(),
            resolution: String::new(),
            fps: String::new(),
            rate_mode: "vbr".into(),
            container: "mp4".into(),
            audio_codec: "aac".into(),
            audio_kbps: None,
            audio_only: false,
            audio_format: "mp3".into(),
            chapters: false,
            dual: false,
            dual_offset: 0.0,
            dual_resolution: String::new(),
            dual_bitrate_mbps: None,
            fit_blur: false,
            size_limit: false,
            size_limit_choice: "discord-10".into(),
            size_limit_mb: 10.0,
            dual_fit: false,
        }
    }
}

/// Present only in autosave files.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutosaveInfo {
    /// The project file this is an autosave of (`None`: untitled).
    pub project_path: Option<PathBuf>,
    /// Process that wrote it (a live pid means another window owns it).
    pub pid: u32,
    /// Seconds since the Unix epoch.
    pub written: u64,
}

/// A `.void` file, current schema.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectFile {
    pub version: u32,
    pub project: Project,
    #[serde(default)]
    pub media: Vec<MediaRef>,
    #[serde(default)]
    pub view: ViewState,
    #[serde(default)]
    pub export: Option<ExportPrefs>,
    /// Proxy resolution label ("720p", …).
    #[serde(default)]
    pub proxy_resolution: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autosave: Option<AutosaveInfo>,
    /// The caption style in use, only in project templates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption_look: Option<crate::CaptionStyle>,
}

impl ProjectFile {
    pub fn new(project: Project) -> Self {
        Self {
            version: VERSION,
            project,
            media: vec![],
            view: ViewState::default(),
            export: None,
            proxy_resolution: None,
            autosave: None,
            caption_look: None,
        }
    }

    /// Fill `media` with paths relative to `project_path`'s folder.
    pub fn set_relative_paths(&mut self, project_path: &Path) {
        let dir = project_path.parent().unwrap_or(Path::new(""));
        // Windows: sources hold canonical paths, but the project's folder can
        // arrive through another spelling of the same place (an 8.3 short
        // name such as `C:\Users\RUNNER~1`, a junction), which shares no
        // prefix with them and loses every relative path. Compare like with
        // like. Linux keeps the path as given, so its output is unchanged.
        #[cfg(windows)]
        let dir = &canonical(dir).unwrap_or_else(|_| dir.to_path_buf());
        self.media = self
            .project
            .sources
            .iter()
            .map(|s| MediaRef { source: s.id, relative: relative_path(dir, &s.path) })
            .collect();
        for l in &mut self.project.luts {
            l.relative = relative_path(dir, &l.path);
        }
    }

    /// Candidate locations for a source's file, in order of preference: next
    /// to the project (relative path), then the absolute path.
    pub fn candidates(&self, source: SourceId, project_path: &Path) -> Vec<PathBuf> {
        let dir = project_path.parent().unwrap_or(Path::new(""));
        // Windows: the same spelling `set_relative_paths` used (see there).
        #[cfg(windows)]
        let dir = &canonical(dir).unwrap_or_else(|_| dir.to_path_buf());
        let mut out = vec![];
        if let Some(rel) = self.media.iter().find(|m| m.source == source).and_then(|m| m.relative.as_ref()) {
            out.push(normalize(&dir.join(rel)));
            // A project saved by an older Windows build wrote `media\a.mp4`.
            #[cfg(not(windows))]
            if let Some(s) = rel.to_str().filter(|s| s.contains('\\')) {
                out.push(normalize(&dir.join(s.replace('\\', "/"))));
            }
        }
        if let Some(s) = self.project.source(source)
            && !out.contains(&s.path)
        {
            out.push(s.path.clone());
        }
        out
    }
}

/// Load errors.
#[derive(Debug)]
pub enum FileError {
    Io(std::io::Error),
    /// Not valid RON or doesn't match the schema of its version.
    Parse(String),
    /// Written by a newer Void Editor.
    Newer(u32),
    Unknown(u32),
}

impl std::fmt::Display for FileError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Parse(e) => write!(f, "not a valid Void Editor project: {e}"),
            Self::Newer(v) => write!(
                f,
                "this project was saved by a newer Void Editor (format version {v}; this build reads up to {VERSION}). \
                 Update Void Editor to open it"
            ),
            Self::Unknown(v) => write!(f, "unknown project format version {v}"),
        }
    }
}

impl std::error::Error for FileError {}

impl From<std::io::Error> for FileError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Serialize to RON (with a short explanatory header).
pub fn to_string(file: &ProjectFile) -> String {
    // `\n` on every system (ron defaults to `\r\n` on Windows): a project
    // saved on Windows is byte-for-byte what Linux would write.
    let config = ron::ser::PrettyConfig::new().struct_names(false).indentor("  ".to_string()).new_line("\n");
    let body = ron::ser::to_string_pretty(file, config).expect("project serializes");
    format!("{HEADER}{body}\n")
}

/// Parse any supported version, migrating to the current schema. Anything
/// that had to be repaired is dropped silently; see [`from_str_notes`].
pub fn from_str(s: &str) -> Result<ProjectFile, FileError> {
    from_str_notes(s).map(|(f, _)| f)
}

/// Like [`from_str`], and also returns a note for each repair made to a
/// damaged file (see [`crate::repair`]). Never panics on malformed input: it
/// returns an error, or a repaired project.
pub fn from_str_notes(s: &str) -> Result<(ProjectFile, Vec<String>), FileError> {
    #[derive(Deserialize)]
    struct Header {
        version: u32,
    }
    let parse = |e: ron::error::SpannedError| FileError::Parse(e.to_string());
    // Skipping every other field with serde is slow in ron (~80 ms for a
    // 450-clip project vs ~1 ms for the typed parse), so read the leading
    // `version:` directly and fall back to that only for reordered files.
    let version = match peek_version(s) {
        Some(v) => v,
        None => ron::from_str::<Header>(s).map_err(parse)?.version,
    };
    match version {
        1 => Ok((ron::from_str::<v1::File>(s).map_err(parse)?.migrate(), vec![])),
        // v2 → v3 only added clip `speed` (default normal) and `keep_pitch`
        // (default on); v3 → v4 only added text clips (`Clip::text`, absent
        // by default); v4 → v5 only added the zoom lane (`Project::zooms`,
        // absent when empty); v5 → v6 only added the blur lane (`Project::blurs`)
        // and `Clip::chroma_key` (absent by default); v6 → v7 only added
        // `BlurBlock::lane` (default 0: v6 had one lane) and `blur_text`
        // (default off: text is no longer blurred); v7 → v8 only added
        // `Clip::crop` (absent = nothing cut); v8 → v9 only added
        // `Clip::transition_in` (absent = a hard cut); v9 → v10 only added
        // `Clip::reverse` (absent = forwards); v10 → v11 only added the
        // `BlurKind::BlackBox` variant; v11 → v12 only added `TextClip::caption_set`
        // (absent = an ordinary text clip); v12 → v13 only added `Project::markers`
        // (absent when empty); v13 → v14 only added text animation presets, word
        // timings and the highlight style (all defaulted); v14 → v15 only added vignette,
        // glow and the shake lane; v15 → v16 only added speed ramps (`Project::ramps`,
        // `Clip::ramp`, absent by default); v16 → v17 only added `Clip::color` and
        // `Project::luts` (absent by default); v17 → v18 only added
        // `ZoomBlock::motion` (absent = a fixed focus); v18 → v19 only added
        // `Clip::blur_fill` and two export prefs; v19 → v20 only added shape clips
        // (`StreamRef::Shape`, `Clip::shape`, absent by default); v20 → v21 only added
        // `Clip::effects` and vignette, glow, colour, transition and text fields
        // whose defaults change nothing. All parse with the current structs.
        2..=VERSION => {
            let mut file: ProjectFile = ron::from_str(s).map_err(parse)?;
            file.version = VERSION;
            file.view = file.view.sanitized();
            file.export = file.export.map(ExportPrefs::sanitized);
            let notes = file.project.repair();
            Ok((file, notes))
        }
        v if v > VERSION => Err(FileError::Newer(v)),
        v => Err(FileError::Unknown(v)),
    }
}

/// `version` when it's the first field (as written by [`to_string`]).
fn peek_version(s: &str) -> Option<u32> {
    let mut rest = s.trim_start();
    while let Some(r) = rest.strip_prefix("//") {
        rest = r.split_once('\n').map_or("", |x| x.1).trim_start();
    }
    let rest =
        rest.strip_prefix('(')?.trim_start().strip_prefix("version")?.trim_start().strip_prefix(':')?.trim_start();
    let digits: &str = &rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())];
    digits.parse().ok()
}

/// Read and parse a project file.
pub fn load(path: &Path) -> Result<ProjectFile, FileError> {
    load_notes(path).map(|(f, _)| f)
}

/// Read and parse a project file, with the notes of [`from_str_notes`].
pub fn load_notes(path: &Path) -> Result<(ProjectFile, Vec<String>), FileError> {
    #[allow(unused_mut)]
    let mut loaded = from_str_notes(&std::fs::read_to_string(path)?)?;
    // An early Windows build saved `\\?\C:\...` paths: read them as `C:\...`.
    #[cfg(windows)]
    {
        let p = &mut loaded.0.project;
        if p.sources.iter().any(|s| plain_path(&s.path) != s.path) {
            for s in p.sources.iter_mut() {
                s.path = plain_path(&s.path);
            }
        }
        if p.luts.iter().any(|l| plain_path(&l.path) != l.path) {
            for l in p.luts.iter_mut() {
                l.path = plain_path(&l.path);
            }
        }
    }
    Ok(loaded)
}

/// `path.canonicalize()`, minus Windows' `\\?\` prefix whenever the plain
/// form names the same file ([`plain_path`]). Use this, never `canonicalize`,
/// for any path shown, saved in a project, or passed to `ffmpeg`. On other
/// systems it is exactly `canonicalize`.
pub fn canonical(path: &Path) -> std::io::Result<PathBuf> {
    path.canonicalize().map(|p| plain_path(&p))
}

/// Whether `a` and `b` name the same existing file, however they are spelled
/// (relative or absolute, `..`, symlinks, `\\?\`). Opening a project resolves
/// its media and LUTs to such spellings; a new spelling of the same file is
/// not a change to the project (it must not mark it unsaved).
pub fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || match (canonical(a), canonical(b)) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        }
}

/// Windows: `\\?\C:\a\b` becomes `C:\a\b` and `\\?\UNC\srv\share\x` becomes
/// `\\srv\share\x`, unless the plain form would mean something else (longer
/// than `MAX_PATH`, a reserved name such as `NUL`, a trailing dot or space,
/// characters plain paths forbid). Elsewhere `path` comes back unchanged.
pub fn plain_path(path: &Path) -> PathBuf {
    if cfg!(windows)
        && let Some(s) = path.to_str()
        && let Some(plain) = plain_windows(s)
    {
        return PathBuf::from(plain);
    }
    path.to_path_buf()
}

/// The string half of [`plain_path`] (separate so every system tests it).
fn plain_windows(s: &str) -> Option<String> {
    let (plain, rest) = if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        (format!(r"\\{unc}"), unc)
    } else {
        let rest = s.strip_prefix(r"\\?\")?;
        let b = rest.as_bytes();
        if !(b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\') {
            return None;
        }
        (rest.to_string(), &rest[3..])
    };
    if plain.len() >= 260 {
        return None;
    }
    let reserved = |name: &str| {
        let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
        matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
            || ((stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.len() == 4
                && stem.as_bytes()[3].is_ascii_digit()
                && stem.as_bytes()[3] != b'0')
    };
    let ok = rest.split('\\').filter(|c| !c.is_empty()).all(|c| {
        c != "."
            && c != ".."
            && !c.ends_with(['.', ' '])
            && !c.chars().any(|ch| ch < ' ' || "<>:\"/|?*".contains(ch))
            && !reserved(c)
    });
    ok.then_some(plain)
}

/// Write `bytes` to `path` atomically: a temp file in the same folder is
/// written and fsynced, then renamed over `path` (and the folder fsynced).
/// A crash at any point leaves the old file or the new one intact.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let prefix = format!(".{name}.tmp-");
    // Temp files left by a crash mid-write of this same file. Only those of
    // processes that are gone: another running instance (or another thread
    // of this one) may be in the middle of its own write (audit bug 9).
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if let Some(rest) = n.strip_prefix(&prefix)
                && !temp_owner_alive(rest)
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    // `<pid>-<n>`: unique per process and per write.
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!("{prefix}{}-{n}", std::process::id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        rename_replacing(&tmp, path)?;
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// `std::fs::rename` over an existing file. On Windows a backup tool, an
/// antivirus scanner or a sync client (Dropbox, OneDrive) briefly holding the
/// old file open without delete sharing makes the replace fail with a sharing
/// violation or access denied; it is tried again for up to about a second.
/// Elsewhere this is a plain rename.
fn rename_replacing(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION.
        const BUSY: [i32; 3] = [5, 32, 33];
        let mut tries = 0;
        loop {
            match std::fs::rename(from, to) {
                Err(e) if tries < 20 && e.raw_os_error().is_some_and(|c| BUSY.contains(&c)) => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                other => return other,
            }
        }
    }
    #[cfg(not(windows))]
    std::fs::rename(from, to)
}

/// Whether the process that named a temp file `<pid>[-<n>]` may still be
/// writing it. Without `/proc` (not Linux) nothing can be told, so every
/// temp counts as alive and is left alone (a stray temp is harmless; a
/// deleted one in the middle of a write is not).
fn temp_owner_alive(suffix: &str) -> bool {
    let pid = suffix.split('-').next().unwrap_or("");
    let Ok(pid) = pid.parse::<u32>() else { return false };
    let proc = Path::new("/proc");
    !proc.is_dir() || proc.join(pid.to_string()).exists()
}

/// `target` relative to `base_dir` (both made absolute lexically). Parts are
/// joined with `/` on every system, so a project saved on Windows opens on
/// Linux (Windows accepts `/`; Linux output is what it always was).
pub fn relative_path(base_dir: &Path, target: &Path) -> Option<PathBuf> {
    let abs = |p: &Path| {
        if p.is_absolute() { normalize(p) } else { normalize(&std::env::current_dir().unwrap_or_default().join(p)) }
    };
    let (base, target) = (abs(base_dir), abs(target));
    let (b, t): (Vec<_>, Vec<_>) = (base.components().collect(), target.components().collect());
    // Different roots (Windows drives) can't be expressed relatively.
    if b.first() != t.first() {
        return None;
    }
    let common = b.iter().zip(&t).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<std::borrow::Cow<str>> = vec!["..".into(); b.len() - common];
    parts.extend(t[common..].iter().map(|c| c.as_os_str().to_string_lossy()));
    Some(PathBuf::from(parts.join("/")))
}

/// Resolve `.` and `..` lexically (no filesystem access).
pub fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

/// Version 1: the model as of Phase 4 (before the mixer): absolute media
/// paths only, no fingerprints, no track volume/mute/solo, no clip
/// gain/fades, no in/out marks, no view or export state. Frozen: never edit.
mod v1 {
    use crate::project::{self as cur, LinkId};
    use crate::time::{Rational, Time};
    use serde::Deserialize;
    use std::path::PathBuf;

    #[derive(Deserialize)]
    pub struct File {
        #[allow(dead_code)]
        pub version: u32,
        pub project: Project,
    }

    #[derive(Deserialize)]
    pub struct Project {
        frame_rate: Rational,
        width: u32,
        height: u32,
        sources: Vec<Source>,
        tracks: Vec<Track>,
        next_id: u64,
    }

    #[derive(Deserialize)]
    struct Source {
        id: u32,
        path: PathBuf,
        name: String,
        duration: Time,
        video: Option<SourceVideo>,
        audio: Vec<SourceAudio>,
    }

    #[derive(Deserialize)]
    struct SourceVideo {
        width: u32,
        height: u32,
        frame_rate: Rational,
        codec: String,
        bit_rate: u64,
    }

    #[derive(Deserialize)]
    struct SourceAudio {
        stream: usize,
        channels: u32,
        sample_rate: u32,
        title: Option<String>,
    }

    #[derive(Deserialize)]
    enum TrackKind {
        Video,
        Audio,
    }

    #[derive(Deserialize)]
    enum StreamRef {
        Video,
        Audio(usize),
    }

    #[derive(Deserialize)]
    struct Track {
        id: u32,
        kind: TrackKind,
        name: String,
        clips: Vec<Clip>,
    }

    #[derive(Deserialize)]
    struct Clip {
        id: u64,
        source: u32,
        stream: StreamRef,
        start: Time,
        source_in: Time,
        duration: Time,
        link: Option<LinkId>,
    }

    impl File {
        pub fn migrate(self) -> super::ProjectFile {
            let p = self.project;
            let mut project = cur::Project::new(p.frame_rate, p.width, p.height);
            project.tracks.clear();
            project.sources = p
                .sources
                .into_iter()
                .map(|s| cur::Source {
                    id: s.id,
                    path: s.path,
                    name: s.name,
                    duration: s.duration,
                    video: s.video.map(|v| cur::SourceVideo {
                        width: v.width,
                        height: v.height,
                        frame_rate: v.frame_rate,
                        codec: v.codec,
                        bit_rate: v.bit_rate,
                        kind: Default::default(),
                    }),
                    audio: s
                        .audio
                        .into_iter()
                        .map(|a| cur::SourceAudio {
                            stream: a.stream,
                            channels: a.channels,
                            sample_rate: a.sample_rate,
                            title: a.title,
                        })
                        .collect(),
                    fingerprint: None,
                })
                .collect();
            project.tracks = p
                .tracks
                .into_iter()
                .map(|t| cur::Track {
                    id: t.id,
                    kind: match t.kind {
                        TrackKind::Video => cur::TrackKind::Video,
                        TrackKind::Audio => cur::TrackKind::Audio,
                    },
                    name: t.name,
                    clips: t
                        .clips
                        .into_iter()
                        .map(|c| cur::Clip {
                            id: c.id,
                            source: c.source,
                            stream: match c.stream {
                                StreamRef::Video => cur::StreamRef::Video,
                                StreamRef::Audio(i) => cur::StreamRef::Audio(i),
                            },
                            start: c.start,
                            source_in: c.source_in,
                            duration: c.duration,
                            link: c.link,
                            gain_db: 0.0,
                            fade_in: Time::ZERO,
                            fade_out: Time::ZERO,
                            transform: cur::Transform::IDENTITY,
                            speed: cur::Speed::NORMAL,
                            keep_pitch: true,
                            reverse: false,
                            effects: Vec::new(),
                            text: None,
                            shape: None,
                            chroma_key: None,
                            crop: cur::Crop::NONE,
                            transition_in: None,
                            vignette: None,
                            glow: None,
                            blur_fill: None,
                            ramp: None,
                            color: None,
                        })
                        .collect(),
                    volume_db: 0.0,
                    mute: false,
                    solo: false,
                    duck: Default::default(),
                    implicit: false,
                })
                .collect();
            project.set_next_id(p.next_id);
            project.repair();
            super::ProjectFile::new(project)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Audit bug 9: a write never deletes another live process's temp file
    /// (a second instance saving the same file), only those of dead ones.
    #[test]
    fn atomic_writes_keep_live_temps_and_sweep_dead_ones() {
        let d = std::env::temp_dir().join(format!("void-atomic-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let target = d.join("p.void");
        let live = d.join(format!(".p.void.tmp-{}-999", std::process::id()));
        let dead = d.join(".p.void.tmp-4000000000");
        std::fs::write(&live, "another write in progress").unwrap();
        std::fs::write(&dead, "left by a crash").unwrap();
        write_atomic(&target, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        assert!(live.exists(), "a running writer's temp is left alone");
        if Path::new("/proc").is_dir() {
            assert!(!dead.exists(), "a dead process's temp is swept");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn relative_paths() {
        let r = |b: &str, t: &str| relative_path(Path::new(b), Path::new(t)).map(|p| p.display().to_string());
        assert_eq!(r("/home/u/proj", "/home/u/proj/clips/a.mp4").as_deref(), Some("clips/a.mp4"));
        assert_eq!(r("/home/u/proj", "/home/u/videos/a.mp4").as_deref(), Some("../videos/a.mp4"));
        assert_eq!(r("/home/u/proj", "/home/u/proj/a.mp4").as_deref(), Some("a.mp4"));
        assert_eq!(normalize(Path::new("/a/b/../c/./d")), PathBuf::from("/a/c/d"));
    }

    #[test]
    fn verbatim_prefixes_are_dropped_only_when_safe() {
        let p = |s: &str| plain_windows(s);
        assert_eq!(p(r"\\?\C:\Users\me\clip.mp4").as_deref(), Some(r"C:\Users\me\clip.mp4"));
        assert_eq!(p(r"\\?\UNC\nas\share\a b.mp4").as_deref(), Some(r"\\nas\share\a b.mp4"));
        assert_eq!(p(r"C:\already\plain.mp4"), None);
        assert_eq!(p(r"\\?\C:\x\nul.txt"), None, "reserved name");
        assert_eq!(p(r"\\?\C:\x\com1"), None);
        assert_eq!(p(r"\\?\C:\x\com0").as_deref(), Some(r"C:\x\com0"));
        assert_eq!(p(r"\\?\C:\x\trailing."), None);
        assert_eq!(p(r"\\?\C:\a/b"), None, "a slash is a literal character in a verbatim path");
        assert_eq!(p(&format!(r"\\?\C:\{}", "a".repeat(300))), None, "longer than MAX_PATH");
        assert_eq!(p(r"\\?\Volume{0}\x"), None);
        // Off Windows the path is never touched.
        if !cfg!(windows) {
            assert_eq!(plain_path(Path::new(r"\\?\C:\a")), PathBuf::from(r"\\?\C:\a"));
        }
    }

    #[test]
    fn canonical_paths_are_plain() {
        let c = canonical(&std::env::temp_dir()).unwrap();
        assert!(!c.to_string_lossy().starts_with(r"\\?\"), "{c:?}");
        assert!(c.is_absolute());
    }

    /// Relative media paths are `/`-separated on every system, and a
    /// backslash path written by an older Windows build still resolves.
    #[test]
    fn relative_media_paths_are_portable() {
        let mut f = ProjectFile::new(Project::default());
        let base = if cfg!(windows) { "C:\\u\\proj" } else { "/u/proj" };
        let clip = Path::new(base).join("media").join("a.mp4");
        let id = f.project.add_source(crate::project::Source {
            id: 0,
            path: clip.clone(),
            name: "a".into(),
            duration: crate::Time::ZERO,
            video: None,
            audio: vec![],
            fingerprint: None,
        });
        let proj = Path::new(base).join("p.void");
        f.set_relative_paths(&proj);
        assert_eq!(f.media[0].relative.as_deref(), Some(Path::new("media/a.mp4")));
        assert!(to_string(&f).contains("\"media/a.mp4\""));
        f.media[0].relative = Some(PathBuf::from("media\\a.mp4"));
        assert!(f.candidates(id, &proj).contains(&clip), "{:?}", f.candidates(id, &proj));
    }

    #[test]
    fn version_peek() {
        assert_eq!(peek_version("// c\n// d\n(\n  version: 2,\n  project: ()"), Some(2));
        assert_eq!(peek_version("(project: (), version: 2)"), None);
        assert!(matches!(from_str("(project: (), version: 77)"), Err(FileError::Newer(77))));
    }

    #[test]
    fn newer_version_is_refused() {
        let err = from_str("(version: 99, project: ())").unwrap_err();
        assert!(matches!(err, FileError::Newer(99)), "{err}");
        assert!(matches!(from_str("not ron at all"), Err(FileError::Parse(_))));
    }

    /// Windows: a save goes through while another program holds the old
    /// file open for a moment (no delete sharing), as scanners and sync
    /// clients do.
    #[cfg(windows)]
    #[test]
    fn a_save_waits_out_a_reader_holding_the_old_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("void-atomic-busy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.void");
        write_atomic(&path, b"one").unwrap();
        // FILE_SHARE_READ | FILE_SHARE_WRITE, no FILE_SHARE_DELETE.
        let held = std::fs::OpenOptions::new().read(true).share_mode(1 | 2).open(&path).unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            drop(held);
        });
        write_atomic(&path, b"two").unwrap();
        release.join().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn atomic_write_replaces_and_cleans_up() {
        let dir = std::env::temp_dir().join(format!("void-atomic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.void");
        // A temp file left by a crash mid-write (of a process that is gone:
        // pid 1 would be alive, and live writers' temps are kept).
        std::fs::write(dir.join(".p.void.tmp-4000000000"), b"torn").unwrap();
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        // The sweep of dead writers' temps needs `/proc` (Windows: W5 of
        // docs/windows-port.md); elsewhere every temp counts as alive.
        let names: Vec<_> = if Path::new("/proc").is_dir() {
            names
        } else {
            names.into_iter().filter(|n| n != ".p.void.tmp-4000000000").collect()
        };
        assert_eq!(names, vec![std::ffi::OsString::from("p.void")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fingerprint_detects_changed_content() {
        let dir = std::env::temp_dir().join(format!("void-fp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.bin");
        let mut data = vec![7u8; (FINGERPRINT_SPAN * 3) as usize];
        std::fs::write(&path, &data).unwrap();
        let a = Fingerprint::of(&path).unwrap();
        assert!(a.same_content(&Fingerprint::of(&path).unwrap()));
        // A change in the last bytes (e.g. a re-encode with the same size).
        *data.last_mut().unwrap() = 8;
        std::fs::write(&path, &data).unwrap();
        assert!(!a.same_content(&Fingerprint::of(&path).unwrap()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

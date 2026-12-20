//! The export dialog and export progress.
//!
//! **Basic** rows (Video or Audio only, quality, size limit, file name, folder) and a
//! collapsed **Advanced** section with everything else (encoding by quality
//! or a custom codec and bitrate, container, resolution, frame rate,
//! audio, encoder, framing, second version, range, chapters). Output size
//! and frame rate are plain dropdowns, with "Match project" as the default.
//! The dialog opens centred over a soft accent glow; while it exports it
//! shows a percentage, a bar and the time left (`crate::export_progress`). The same dialog exports a video or only its mixed
//! audio. [`ExportDialog::settings`] turns the form into the engine's
//! [`ExportSettings`]; everything else here is layout.

use crate::app::EditorApp;
use egui::RichText;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use void_core::file::ExportPrefs;
use void_engine::export::{
    self, AudioFormat, Codec, Container, ExportJob, ExportSettings, Framing, Phase, Preset, Quality, RateMode,
};
use void_engine::queue::with_suffix;
use void_engine::size_fit;

/// Output sizes offered besides "Match project": (label, width, height).
pub const SIZES: &[(&str, u32, u32)] = &[
    ("3840×2160 (4K)", 3840, 2160),
    ("2560×1440", 2560, 1440),
    ("1920×1080", 1920, 1080),
    ("1280×720", 1280, 720),
    ("854×480", 854, 480),
    ("1080×1920 (vertical, Shorts)", 1080, 1920),
    ("720×1280 (vertical)", 720, 1280),
    ("1080×1080 (square)", 1080, 1080),
];

/// Extensions the dialog can produce, plus a few common ones people paste.
const MEDIA_EXTS: &[&str] = &["mp4", "mkv", "mov", "m4a", "mp3", "opus", "flac", "wav", "aac", "ogg", "webm"];

/// `name` trimmed, without a trailing media extension (any case). A name that is
/// only an extension (".mp4") is empty. Other dots stay: "clip.final" is a name.
fn base_name(name: &str) -> &str {
    let name = name.trim();
    match name.rsplit_once('.') {
        Some((stem, ext)) if MEDIA_EXTS.iter().any(|e| ext.eq_ignore_ascii_case(e)) => stem.trim_end(),
        _ => name,
    }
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
fn safe_file_name(name: &str, windows: bool) -> String {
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

/// What a typed or pasted name is written as, without its media extension
/// (the format supplies that). Empty if nothing is left.
fn clean_name(name: &str) -> String {
    let windows = cfg!(windows);
    safe_file_name(base_name(&safe_file_name(name, windows)), windows)
}

/// Id of the File name text field.
fn name_field_id() -> egui::Id {
    egui::Id::unique("export-file-name")
}

/// The File name text field. The buffer is left exactly as typed while the
/// field has focus: tidying it on every key trimmed each space the moment it
/// was typed. It is tidied ([`clean_name`]) when the field is left, and an
/// empty, unfocused field shows `default_name` again.
fn name_field(ui: &mut egui::Ui, name: &mut String, default_name: &str, width: f32) {
    let id = name_field_id();
    if name.trim().is_empty() && !ui.memory(|m| m.has_focus(id)) {
        *name = default_name.to_string();
    }
    let edit = ui.add(egui::TextEdit::singleline(name).id(id).desired_width(width).hint_text(default_name));
    if edit.lost_focus() {
        *name = clean_name(name);
    }
}

/// Frame rates offered besides "Match project".
/// The frame rate choices: (rate, NTSC: × 1000/1001), slowest first.
pub const RATE_CHOICES: &[(i64, bool)] = &[
    (24, true),
    (24, false),
    (25, false),
    (30, true),
    (30, false),
    (50, false),
    (60, true),
    (60, false),
    (120, true),
    (120, false),
];

pub struct ExportDialog {
    pub open: bool,
    /// Folder the file goes in; remembered across restarts.
    folder: String,
    /// File name without extension; empty = the project's name.
    name: String,
    pub(crate) simple: bool,
    quality: Quality,
    /// `None` = match the project.
    size: Option<(u32, u32)>,
    fps: Option<i64>,
    /// The chosen `fps` is an NTSC rate (× 1000/1001: 30 is 29.97).
    ntsc: bool,
    codec: Codec,
    /// Mbit/s; `None` = the default for the size, frame rate and codec.
    bitrate: Option<f32>,
    rate_mode: RateMode,
    container: Container,
    audio_codec: AudioFormat,
    /// kbit/s; `None` = the codec's default.
    audio_kbps: Option<u32>,
    audio_only: bool,
    audio_format: AudioFormat,
    /// Write the markers as YouTube chapters (`.txt`) next to the export.
    chapters: bool,
    use_marks: bool,
    separate: bool,
    crop: bool,
    offset: f32,
    /// With Fit framing: a blurred copy of the picture fills the bars.
    fit_blur: bool,
    pub(crate) software_fallback: bool,
    /// Always encode in software (Preferences > Export > Encoder).
    pub(crate) force_software: bool,
    /// "Report a bug" was clicked next to the experimental label (the
    /// window opens the link through the app's opener).
    pub(crate) report_bug: bool,
    /// Also export the other aspect as a second queued job.
    pub(crate) dual: bool,
    /// Crop window offset of the second version, -1..1.
    pub(crate) dual_offset: f32,
    /// The second version fits the whole frame over a blurred background
    /// instead of cropping.
    pub(crate) dual_fit: bool,
    /// Size of the second version; `None` = [`other_aspect_size`].
    dual_size: Option<(u32, u32)>,
    /// Set when a size read from the project file had to be rounded to an
    /// even number of pixels; shown under the resolution.
    size_note: Option<String>,
    /// Mbit/s of the second version in Advanced; `None` = the default.
    dual_bitrate: Option<f32>,
    /// "Fit under a size limit": each video output picks its own size, frame
    /// rate and bitrates to stay under the limit (`void_engine::size_fit`).
    pub(crate) fit_size: bool,
    /// A preset id of [`size_fit::SIZE_PRESETS`] or [`size_fit::CUSTOM_ID`].
    pub(crate) fit_choice: String,
    /// The custom limit, MB.
    pub(crate) fit_custom_mb: f32,
    /// Waiting for "replace existing file?" confirmation, and for what.
    confirm_replace: Option<Start>,
    pub job: Option<ExportJob>,
    /// The Advanced section is open. Not saved: it starts collapsed every
    /// time the dialog opens (reset when it closes).
    pub(crate) advanced_open: bool,
    /// Kept in the middle of the editor window: set each time the dialog
    /// opens, cleared once the user moves it by its title row.
    centered: bool,
    /// What the progress view shows for the running job (monotonic
    /// percentage, smoothed time left).
    pub view: crate::export_progress::ProgressView,
}

/// What a confirmed export does.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Start {
    /// Run now in the dialog (one file).
    Now,
    /// Add the job (and the second version, if on) to the queue.
    Queue,
}

/// Size of the second version when the user hasn't picked one: 1080×1920
/// beside a wide output, 1920×1080 beside a vertical one.
pub fn other_aspect_size(output: (u32, u32)) -> (u32, u32) {
    if output.0 >= output.1 { (1080, 1920) } else { (1920, 1080) }
}

/// Sizes offered for the second version: (label, width, height).
const DUAL_SIZES_VERTICAL: &[(&str, u32, u32)] =
    &[("1080×1920", 1080, 1920), ("720×1280", 720, 1280), ("540×960", 540, 960)];
const DUAL_SIZES_WIDE: &[(&str, u32, u32)] =
    &[("1920×1080", 1920, 1080), ("1280×720", 1280, 720), ("3840×2160", 3840, 2160)];

/// The crop window (normalised source rectangle) a version of `project` at
/// `out` size shows with the centre-crop at `offset`. This is exactly what
/// export draws ([`export::framing_rect`]).
pub fn crop_window(project: &void_core::Project, out: (u32, u32), offset: f32) -> [f32; 4] {
    export::framing_rect(project.width, project.height, out.0, out.1, Framing::Crop { offset })
}

impl Default for ExportDialog {
    fn default() -> Self {
        let folder = dirs::video_dir().or_else(dirs::home_dir).unwrap_or_default();
        Self {
            open: false,
            folder: folder.display().to_string(),
            name: String::new(),
            simple: true,
            quality: Quality::Balanced,
            size: None,
            fps: None,
            ntsc: false,
            codec: Codec::H264,
            bitrate: None,
            rate_mode: RateMode::Vbr,
            container: Container::Mp4,
            audio_codec: AudioFormat::Aac,
            audio_kbps: None,
            audio_only: false,
            audio_format: AudioFormat::Mp3,
            chapters: false,
            use_marks: true,
            separate: false,
            crop: true,
            offset: 0.0,
            fit_blur: false,
            software_fallback: true,
            force_software: false,
            report_bug: false,
            dual: false,
            dual_offset: 0.0,
            dual_fit: false,
            dual_size: None,
            size_note: None,
            dual_bitrate: None,
            fit_size: false,
            fit_choice: size_fit::SIZE_PRESETS[0].id.to_string(),
            fit_custom_mb: 10.0,
            confirm_replace: None,
            job: None,
            advanced_open: false,
            centered: true,
            view: Default::default(),
        }
    }
}

/// Size and rate that a pre-1.0 preset name stood for.
fn legacy_preset(name: &str) -> Option<((u32, u32), i64)> {
    Preset::ALL.iter().find(|p| p.name == name).map(|p| ((p.width, p.height), p.fps))
}

impl ExportDialog {
    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.finished())
    }

    /// A dialog holding the settings saved in `settings.toml`.
    pub fn from_prefs(p: &ExportPrefs) -> Self {
        let mut d = Self::default();
        d.apply_prefs(p);
        d
    }

    /// The folder chosen with Browse….
    pub fn set_folder(&mut self, folder: &Path) {
        self.folder = folder.display().to_string();
    }

    /// Settings to store (in the project file and `settings.toml`).
    pub fn prefs(&self) -> ExportPrefs {
        ExportPrefs {
            path: self.path("").display().to_string(),
            preset: Preset::MATCH_PROJECT.into(),
            codec: self.codec.id().into(),
            bitrate_mbps: self.bitrate,
            use_marks: self.use_marks,
            separate_audio: self.separate,
            crop: self.crop,
            crop_offset: self.offset,
            software_fallback: self.software_fallback,
            simple: self.simple,
            quality: self.quality.key().into(),
            resolution: self.size.map_or("match".into(), |(w, h)| format!("{w}x{h}")),
            fps: self.fps.map_or("match".into(), |f| void_engine::export::rate_label(f, self.ntsc)),
            rate_mode: if self.rate_mode == RateMode::Cbr { "cbr" } else { "vbr" }.into(),
            container: self.container.ext().into(),
            audio_codec: self.audio_codec.key().into(),
            audio_kbps: self.audio_kbps,
            audio_only: self.audio_only,
            audio_format: self.audio_format.key().into(),
            chapters: self.chapters,
            dual: self.dual,
            dual_offset: self.dual_offset,
            fit_blur: self.fit_blur,
            dual_fit: self.dual_fit,
            dual_resolution: self.dual_size.map_or(String::new(), |(w, h)| format!("{w}x{h}")),
            dual_bitrate_mbps: self.dual_bitrate,
            size_limit: self.fit_size,
            size_limit_choice: self.fit_choice.clone(),
            size_limit_mb: self.fit_custom_mb,
        }
    }

    /// Restore settings (unknown or empty values keep the current ones).
    /// A path whose folder no longer exists keeps the current folder, so the
    /// dialog never falls back to a made-up default.
    pub fn apply_prefs(&mut self, p: &ExportPrefs) {
        let path = Path::new(&p.path);
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty() && d.is_dir()) {
            self.folder = dir.display().to_string();
        }
        // The saved path of an unnamed export is just ".mp4": keep the current name then.
        let stem = base_name(p.path.rsplit(['/', '\\']).next().unwrap_or_default()).to_string();
        if !stem.is_empty() {
            self.name = stem;
        }
        // Files from before the presets went away only have a preset name.
        let legacy = if p.resolution.is_empty() { legacy_preset(&p.preset) } else { None };
        self.size = match p.resolution.split_once('x') {
            Some((w, h)) => w.parse().ok().zip(h.parse().ok()),
            None => legacy.map(|(size, _)| size),
        };
        self.size_note = None;
        if let Some((w, h)) = self.size {
            let (ew, eh) = (void_engine::export::even_dim(w), void_engine::export::even_dim(h));
            if (ew, eh) != (w, h) {
                self.size_note = Some(rounded_note(w, h, ew, eh));
                self.size = Some((ew, eh));
            }
        }
        let parsed = void_engine::export::parse_rate(&p.fps);
        self.fps = parsed.map(|(f, _)| f).or(legacy.map(|(_, fps)| fps)).filter(|f| *f > 0);
        self.ntsc = parsed.is_some_and(|(_, ntsc)| ntsc);
        self.codec = Codec::parse(&p.codec);
        self.bitrate = p.bitrate_mbps;
        self.use_marks = p.use_marks;
        self.separate = p.separate_audio;
        self.crop = p.crop;
        self.offset = p.crop_offset.clamp(-1.0, 1.0);
        self.software_fallback = p.software_fallback;
        self.simple = p.simple;
        self.quality = Quality::parse(&p.quality).unwrap_or_default();
        self.rate_mode = if p.rate_mode == "cbr" { RateMode::Cbr } else { RateMode::Vbr };
        self.container = Container::parse(&p.container).unwrap_or_default();
        self.audio_codec = AudioFormat::parse(&p.audio_codec).unwrap_or_default();
        self.audio_kbps = p.audio_kbps;
        self.audio_only = p.audio_only;
        self.audio_format = AudioFormat::parse(&p.audio_format).unwrap_or(AudioFormat::Mp3);
        self.chapters = p.chapters;
        self.dual = p.dual;
        self.dual_offset = p.dual_offset.clamp(-1.0, 1.0);
        self.fit_blur = p.fit_blur;
        self.dual_fit = p.dual_fit;
        self.dual_size = p
            .dual_resolution
            .split_once('x')
            .and_then(|(w, h)| w.parse::<u32>().ok().zip(h.parse::<u32>().ok()))
            .map(|(w, h)| (void_engine::export::even_dim(w), void_engine::export::even_dim(h)));
        self.dual_bitrate = p.dual_bitrate_mbps;
        self.fit_size = p.size_limit;
        // An id that is gone (a preset Discord dropped) falls back to the first one.
        self.fit_choice = if size_fit::limit_bytes(&p.size_limit_choice, 1.0).is_some() {
            p.size_limit_choice.clone()
        } else {
            size_fit::SIZE_PRESETS[0].id.to_string()
        };
        if p.size_limit_mb.is_finite() && p.size_limit_mb > 0.0 {
            self.fit_custom_mb = p.size_limit_mb.max(size_fit::MIN_LIMIT_MB as f32);
        }
    }

    /// The size limit in bytes, if "Fit under a size limit" applies (video only).
    pub fn size_limit(&self) -> Option<u64> {
        (self.fit_size && !self.audio_only)
            .then(|| size_fit::limit_bytes(&self.fit_choice, self.fit_custom_mb as f64))
            .flatten()
    }

    /// Label of the chosen limit: "Discord 10 MB", "8 MB".
    fn fit_label(&self) -> String {
        size_fit::SIZE_PRESETS
            .iter()
            .find(|p| p.id == self.fit_choice)
            .map_or_else(|| format!("Custom ({} MB)", self.fit_custom_mb), |p| p.label.to_string())
    }

    /// The size fit of every job one click makes (main, then second version):
    /// what each will be encoded at, or why it can't fit. Empty without a limit.
    pub fn fit_plans(
        &self,
        project: &void_core::Project,
        marks: Option<(void_core::Time, void_core::Time)>,
    ) -> Vec<Result<size_fit::FitPlan, size_fit::FitError>> {
        self.jobs(project, marks, "x").iter().filter_map(|s| export::fit_plan(project, s)).collect()
    }

    /// File extension for what is being exported.
    fn ext(&self) -> &'static str {
        if self.audio_only {
            self.audio_format.ext()
        } else if self.fit_size {
            // A size-limited export is always an MP4 (plays inline on Discord).
            Container::Mp4.ext()
        } else {
            self.container.ext()
        }
    }

    /// The file name without extension, as it is written ([`clean_name`]);
    /// `default_name` (the project's name) when nothing is left of the field.
    fn stem(&self, default_name: &str) -> String {
        let typed = clean_name(&self.name);
        if typed.is_empty() { clean_name(default_name) } else { typed }
    }

    /// Full output path.
    pub fn path(&self, default_name: &str) -> PathBuf {
        PathBuf::from(self.folder.trim()).join(format!("{}.{}", self.stem(default_name), self.ext()))
    }

    /// Why the output can't be written, if it can't.
    fn path_problem(&self) -> Option<&'static str> {
        let folder = self.folder.trim();
        (folder.is_empty() || !Path::new(folder).is_dir()).then_some("The folder doesn't exist.")
    }

    /// Output size, frame rate and the bitrate that goes with them.
    /// "Match project" keeps an NTSC project rate (29.97) exact; other
    /// fractional rates round to whole frames per second.
    fn output(&self, project: &void_core::Project) -> Preset {
        let (w, h) = self.size.unwrap_or((project.width, project.height));
        match self.fps {
            Some(fps) => Preset { ntsc: self.ntsc, ..Preset::matching(w, h, fps) },
            None => Preset::matching_rate(w, h, project.frame_rate),
        }
    }

    /// Video bitrate in Mbit/s as it will be encoded.
    fn mbps(&self, preset: &Preset) -> f32 {
        self.mbps_with(preset, self.bitrate)
    }

    /// Like [`Self::mbps`] with another Advanced bitrate (the second version's).
    fn mbps_with(&self, preset: &Preset, custom: Option<f32>) -> f32 {
        // Simple mode always encodes H.264.
        let codec = if self.simple { Codec::H264 } else { self.codec };
        let default = preset.default_kbps(codec) as f32 / 1000.0;
        if self.simple { default * self.quality.video_scale() as f32 } else { custom.unwrap_or(default) }
    }

    /// Size of the main output for `project`.
    fn output_size(&self, project: &void_core::Project) -> (u32, u32) {
        let p = self.output(project);
        (p.width, p.height)
    }

    /// Size of the second version.
    fn second_size(&self, project: &void_core::Project) -> (u32, u32) {
        self.dual_size.unwrap_or_else(|| other_aspect_size(self.output_size(project)))
    }

    /// File-name suffix of the second version.
    fn second_suffix(&self, project: &void_core::Project) -> &'static str {
        if self.output_size(project).0 >= self.output_size(project).1 { "-vertical" } else { "-landscape" }
    }

    /// The second version: the same range, codec and audio as the main one,
    /// the other aspect at [`Self::second_size`] with the centre crop at
    /// `dual_offset`, a bitrate that follows its size, and `<name>-vertical`
    /// (or `-landscape`) as the file name. `None` without video or the option.
    pub fn second_settings(
        &self,
        project: &void_core::Project,
        marks: Option<(void_core::Time, void_core::Time)>,
        default_name: &str,
    ) -> Option<ExportSettings> {
        if !self.dual || self.audio_only {
            return None;
        }
        let mut s = self.settings(project, marks, default_name);
        let (w, h) = self.second_size(project);
        s.preset = s.preset.resized(w, h);
        s.bitrate_kbps = (self.mbps_with(&s.preset, self.dual_bitrate) * 1000.0).round() as u32;
        if self.dual_fit {
            s.framing = Framing::Fit;
            s.fit_blur = Some(void_core::BlurFill::default());
        } else {
            s.framing = Framing::Crop { offset: self.dual_offset };
        }
        s.path = with_suffix(&s.path, self.second_suffix(project));
        Some(s)
    }

    /// Every job one click makes: the main export, then the second version.
    pub fn jobs(
        &self,
        project: &void_core::Project,
        marks: Option<(void_core::Time, void_core::Time)>,
        default_name: &str,
    ) -> Vec<ExportSettings> {
        let mut jobs = vec![self.settings(project, marks, default_name)];
        jobs.extend(self.second_settings(project, marks, default_name));
        jobs
    }

    /// The engine settings the form stands for.
    pub fn settings(
        &self,
        project: &void_core::Project,
        marks: Option<(void_core::Time, void_core::Time)>,
        default_name: &str,
    ) -> ExportSettings {
        let preset = self.output(project);
        // Simple mode is always H.264 in an MP4 with AAC: plays anywhere.
        let (codec, container, rate_mode) = if self.simple {
            (Codec::H264, Container::Mp4, RateMode::Vbr)
        } else {
            (self.codec, self.container, self.rate_mode)
        };
        let container = if self.size_limit().is_some() { Container::Mp4 } else { container };
        let wanted = if self.simple { AudioFormat::Aac } else { self.audio_codec };
        let audio_format = if self.audio_only {
            self.audio_format
        } else if container.supports(wanted) {
            wanted
        } else {
            AudioFormat::Aac
        };
        let audio_kbps = if self.simple {
            Some(audio_format.tier_kbps(self.quality)).filter(|k| *k > 0)
        } else {
            self.audio_kbps.filter(|_| !audio_format.lossless())
        };
        let mut path = self.path(default_name);
        if self.simple && !self.audio_only {
            path.set_extension(container.ext());
        }
        ExportSettings {
            path,
            preset,
            codec,
            bitrate_kbps: (self.mbps(&preset) * 1000.0).round() as u32,
            range: if self.use_marks { marks } else { None },
            separate_audio: self.separate && !self.simple && !self.audio_only,
            framing: if self.crop { Framing::Crop { offset: self.offset } } else { Framing::Fit },
            fit_blur: (!self.crop && self.fit_blur).then(void_core::BlurFill::default),
            software_fallback: self.software_fallback,
            force_software: self.force_software,
            rate_mode,
            audio_format,
            audio_kbps,
            audio_only: self.audio_only,
            size_limit: self.size_limit(),
            chapters: None,
        }
    }

    /// Estimated size of the file in bytes, and the length it covers.
    pub fn estimate(
        &self,
        project: &void_core::Project,
        marks: Option<(void_core::Time, void_core::Time)>,
    ) -> (u64, f64) {
        let s = self.settings(project, marks, "x");
        let (a, b) = export::export_range(project, &s);
        let seconds = (b - a).as_seconds();
        let streams = if s.separate_audio {
            let tracks: Vec<_> = project.tracks_of(void_core::TrackKind::Audio).collect();
            void_audio::mix::audible(&tracks.iter().map(|t| (t.mute, t.solo)).collect::<Vec<_>>())
                .iter()
                .filter(|a| **a)
                .count()
                .max(1)
        } else {
            1
        };
        if let Some(Ok(plan)) = export::fit_plan(project, &s) {
            return (plan.estimated_bytes, seconds);
        }
        (export::estimate_size(&s, seconds, streams), seconds)
    }
}

/// "312 MB", "1.4 GB".
fn fmt_size(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1000.0)
    } else if mb >= 10.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{mb:.1} MB")
    }
}

fn fmt_len(seconds: f64) -> String {
    let s = seconds.round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// One-line progress for the transport bar while the dialog is closed:
/// "Exporting 42% · About 3 min left" (never frame counts).
pub fn status_line(export: &crate::state::Exports, now: f64) -> Option<String> {
    let job = export.dialog.job.as_ref()?;
    let p = job.progress.lock();
    match &p.phase {
        Phase::Done | Phase::Cancelled | Phase::Failed(_) => None,
        phase => Some(format!(
            "Exporting {}% · {}",
            export.dialog.view.percent(),
            remaining_label(phase, &export.dialog.view, now)
        )),
    }
}

/// The line under the progress bar: "Preparing…" before the export has
/// started its audio or video, then "Calculating…", the time left, and
/// "Finishing…" at 100%.
fn remaining_label(phase: &Phase, view: &crate::export_progress::ProgressView, now: f64) -> String {
    match phase {
        Phase::Preparing => "Preparing…".to_string(),
        _ => view.remaining(now).label(),
    }
}

/// Feed the running job's progress to [`ExportDialog::view`]; called every
/// frame (open or closed dialog: the transport bar shows it too).
pub fn track(export: &mut crate::state::Exports, now: f64) {
    let d = &mut export.dialog;
    let Some(job) = &d.job else { return };
    let p = job.progress.lock();
    if !matches!(p.phase, Phase::Cancelled | Phase::Failed(_)) {
        d.view.update(now, crate::export_progress::overall_fraction(&p));
    }
}

/// Largest height of the export form (Basic and an open Advanced section
/// with a second version scroll inside it).
const FORM_H: f32 = 600.0;

/// The export form's height in a dialog area (below the title bar) `avail`
/// points tall: at most [`FORM_H`], less in a short window so the whole dialog
/// (title, summary and buttons, about 200 points, plus a margin) fits under
/// the title bar; its rows scroll. Never under 160 points.
fn form_height(avail: f32) -> f32 {
    FORM_H.min((avail - 290.0).max(160.0))
}

/// Width of the Export dialog in a roomy window.
const DIALOG_W: f32 = 580.0;

/// Width of the dialog in a dialog area `avail` points wide: [`DIALOG_W`],
/// narrower in a small window so it never hangs off the side, never under 360.
fn dialog_width(avail: f32) -> f32 {
    DIALOG_W.min(avail - 2.0 * crate::style::S16).max(360.0)
}

/// Width of the label column, the same in Basic and Advanced so their rows line up.
const LABEL_W: f32 = 108.0;

/// Width of `text` laid out on one line in the button style.
fn text_width(ui: &egui::Ui, text: egui::WidgetText) -> f32 {
    text.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button).size().x
}

/// Width of a text field that shares the rest of its form row with a
/// widget `beside` points wide (Browse…, the `.mp4` suffix).
///
/// The fields had a fixed 270 points, which made the Folder row wider than
/// the dialog: the vertical-only form then grew the window after its title
/// row had been laid out, so the close button sat in the middle of the top
/// edge with an empty strip right of it (and the scroll bar widened it
/// again on the Advanced page). Sized from the row, the form fits the
/// dialog whether or not the scroll bar's gutter is shown.
fn field_width(ui: &egui::Ui, beside: f32) -> f32 {
    (ui.available_width() - beside - ui.spacing().item_spacing.x).max(120.0)
}

/// The Export window's id, given to the window explicitly so its glow is
/// painted into the very same layer (a separate layer would draw over it).
fn window_id() -> egui::Id {
    egui::Id::unique("export-dialog")
}

/// The Export window's layer.
fn window_layer() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Middle, window_id())
}

/// What the collapsed Advanced section is set to, in a few words, so
/// nothing that applies is invisible: "H.264 · second version · whole timeline".
fn advanced_summary(d: &ExportDialog, has_marks: bool) -> String {
    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if d.audio_only {
        if !d.simple && !d.audio_format.lossless() {
            parts.push("custom bitrate");
        }
    } else {
        parts.push(if d.simple { "H.264" } else { d.codec.label() });
        if !d.simple {
            parts.push("custom bitrate");
        }
        if d.dual {
            parts.push("second version");
        }
    }
    parts.push(if d.use_marks && has_marks { "in to out" } else { "whole timeline" });
    parts.join(" · ")
}

pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    track(&mut app.export, now);
    if !app.export.dialog.open {
        return;
    }
    let r = app.theme.roles.clone();
    let mut open = true;
    let project = app.player.project().clone();
    let marks = project.marked_range();
    let offline_count = app.offline.len();
    let queue_busy = app.export.queue.running();
    let default_name = if app.session.path.is_some() { app.session.name() } else { "export".to_string() };
    let mut start_now: Option<Start> = None;
    let theme = app.theme.clone();

    let layer = window_layer();
    let width = dialog_width(crate::widgets::dialog_area(ctx).width());
    let window = crate::widgets::dialog_window(ctx, "Export", width).id(window_id()).title_bar(false);
    // Centred in the editor window each time it opens, and kept there while
    // it grows or shrinks (Advanced) until the user moves it by its title.
    let window = crate::widgets::centre_until_moved(ctx, window, layer, &mut app.export.dialog.centered);
    let glow = crate::widgets::Glow::reserve(ctx, layer);
    let mut opacity = 1.0;

    let shown = window.show(ctx, |ui| {
        opacity = ui.opacity();
        crate::widgets::window_title(ui, "Export", &mut open);
        let d = &mut app.export.dialog;
        let dialogs = &app.dialogs;
        let busy = d.busy();
        crate::widgets::dialog_spacing(ui);
        ui.spacing_mut().item_spacing.y = crate::style::S8;
        ui.add_space(crate::style::S8);
        let label = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).color(r.text_hint));
        if busy {
            progress_view(ui, &theme, d, now);
        } else {
            // One scroll area for both sections, at most `form_height` tall
            // (less in a short window); it shrinks to fit the Basic rows.
            let form_h = form_height(crate::widgets::dialog_area(ui.ctx()).height());
            let scroll = egui::ScrollArea::vertical()
                .id_salt("export-form-scroll")
                .auto_shrink([false, true])
                .max_height(form_h);
            scroll.show(ui, |ui| {
                let grid = |id: &str| egui::Grid::new(id).num_columns(2).spacing([16.0, 10.0]).min_col_width(LABEL_W);
                grid("export-basic").show(ui, |ui| {
                    label(ui, "Export");
                    ui.horizontal(|ui| {
                        crate::widgets::segmented(
                            ui,
                            &theme,
                            &mut d.audio_only,
                            &[(false, "Video"), (true, "Audio only")],
                        );
                    });
                    ui.end_row();
                    // Video and Audio only: the rows below the switch
                    // cross-fade in.
                    let fade = crate::design::motion::fade_on_change(
                        ui.ctx(),
                        egui::Id::unique("export-page"),
                        d.audio_only as u64,
                    );
                    if fade < 1.0 {
                        ui.multiply_opacity(fade);
                    }
                    if d.audio_only {
                        audio_basic_rows(d, ui, &r);
                    } else {
                        quality_row(d, ui, &r, &project);
                        size_limit_row(d, ui, &r);
                    }

                    label(ui, "File name");
                    ui.horizontal(|ui| {
                        let ext = RichText::new(format!(".{}", d.ext())).monospace().color(r.text_hint);
                        let w = field_width(ui, text_width(ui, ext.clone().into()));
                        name_field(ui, &mut d.name, &default_name, w);
                        ui.label(ext);
                    });
                    ui.end_row();

                    label(ui, "Folder");
                    ui.horizontal(|ui| {
                        let browse = text_width(ui, "Browse…".into()) + 2.0 * ui.spacing().button_padding.x;
                        let w = field_width(ui, browse);
                        ui.add(egui::TextEdit::singleline(&mut d.folder).desired_width(w));
                        if crate::widgets::button(ui, "Browse…").clicked() {
                            let current = PathBuf::from(d.folder.trim());
                            dialogs.show(crate::file_dialog::Purpose::ExportFolder, move || {
                                crate::file_dialog::pick_folder("Export to", Some(&current)).into_iter().collect()
                            });
                        }
                    });
                    ui.end_row();
                });

                ui.add_space(crate::style::S4);
                let summary = advanced_summary(d, marks.is_some());
                if crate::widgets::disclosure(ui, &theme, "Advanced", &summary, &mut d.advanced_open).changed()
                    && d.advanced_open
                {
                    ui.scroll_to_cursor(Some(egui::Align::Min));
                }
                if d.advanced_open {
                    ui.add_space(crate::style::S4);
                    grid("export-advanced").show(ui, |ui| {
                        mode_row(d, ui, &theme, &project);
                        if d.audio_only {
                            audio_advanced_rows(d, ui, &r);
                        } else {
                            video_rows(d, ui, &theme, &project);
                        }
                        range_rows(d, ui, &r, &project, marks.is_some());
                    });
                }
            });
        }
        if !busy {
            ui.add_space(crate::style::S4);
            ui.separator();
        }

        let (bytes, seconds) = d.estimate(&project, marks);
        let detail = if d.audio_only {
            String::new()
        } else {
            let p = d.output(&project);
            format!(" · {}×{} @ {} fps", p.width, p.height, p.rate_label())
        };
        let summary = (!busy).then(|| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("About {}", fmt_size(bytes)))
                        .font(crate::style::semibold(crate::style::TEXT_BODY))
                        .color(r.text),
                );
                ui.label(RichText::new(format!("· {}{detail}", fmt_len(seconds))).color(r.text_hint));
            })
        });
        if let Some(summary) = summary {
            summary.response.on_hover_text(
                "Estimated from the bitrate and the length. Variable bitrate often comes out a little smaller.",
            );
        }
        let plans = if d.audio_only { vec![] } else { d.fit_plans(&project, marks) };
        let fit_blocked = plans.iter().any(|p| p.is_err());
        if !d.busy() {
            let names = ["", "Second version: "];
            for (i, plan) in plans.iter().enumerate() {
                let prefix = if plans.len() > 1 { names[i.min(1)] } else { "" };
                let (text, colour) = match plan {
                    Ok(p) => (p.summary(), r.text_hint),
                    Err(e) => (e.to_string(), r.danger),
                };
                ui.label(RichText::new(format!("{prefix}{text}")).size(crate::style::TEXT_SMALL).color(colour));
            }
        }

        if let Some(job) = &d.job {
            let p = job.progress.lock();
            match &p.phase {
                Phase::Done => {
                    ui.label(
                        RichText::new(format!("Exported to {}", job.settings.path.display())).color(r.proxy_ready),
                    );
                }
                Phase::Cancelled => {
                    ui.label(RichText::new("Export cancelled (partial file removed).").color(r.text_hint));
                }
                Phase::Failed(e) => {
                    ui.label(RichText::new("Export failed (no file written):").color(r.danger));
                    ui.add(
                        egui::Label::new(RichText::new(e).monospace().size(crate::style::TEXT_SMALL).color(r.text))
                            .selectable(true),
                    );
                }
                _ => {}
            }
        }

        // Buttons at the right (added right to left); notes fill the left.
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            let problem = d.path_problem();
            let ready =
                problem.is_none() && project.duration() > void_core::Time::ZERO && offline_count == 0 && !fit_blocked;
            let jobs = d.jobs(&project, marks, &default_name);
            let any_exists = jobs.iter().any(|j| j.path.exists());
            let two = jobs.len() > 1;
            let ask = |action: Start, d: &mut ExportDialog| {
                if any_exists {
                    d.confirm_replace = Some(action);
                    None
                } else {
                    Some(action)
                }
            };
            if let Some(action) = d.confirm_replace {
                if crate::widgets::danger_button(ui, &theme, "Replace").clicked() {
                    d.confirm_replace = None;
                    start_now = Some(action);
                }
                if crate::widgets::button(ui, "Keep it").clicked() {
                    d.confirm_replace = None;
                }
                let text = if two { "A file exists. Replace it?" } else { "File exists. Replace it?" };
                ui.label(RichText::new(text).color(r.warning));
                return;
            }
            let queue = ui.add_enabled_ui(ready, |ui| crate::widgets::button(ui, "Add to queue")).inner.on_hover_text(
                "Snapshot the project and these settings as a job. Jobs run one at a time in the background, \
                     so you can keep editing.",
            );
            if busy {
                if crate::widgets::button(ui, "Cancel export").clicked()
                    && let Some(j) = &d.job
                {
                    j.cancel();
                }
                if queue.clicked() {
                    start_now = ask(Start::Queue, d);
                }
                return;
            }
            // A second version always goes through the queue (two files).
            let plain_blocked = queue_busy && !two;
            let export = ui
                .add_enabled_ui(ready && !plain_blocked, |ui| crate::widgets::primary_button(ui, &theme, "Export"))
                .inner
                .on_hover_text(if two { "Queues both files and starts them one after the other." } else { "" })
                .on_disabled_hover_text("A queued export is running. Use Add to queue.");
            if export.clicked() {
                start_now = ask(if two { Start::Queue } else { Start::Now }, d);
            }
            if queue.clicked() {
                start_now = ask(Start::Queue, d);
            }
            if let Some(p) = problem {
                ui.label(RichText::new(p).color(r.danger));
            }
            // Never export with clips silently missing.
            if offline_count > 0 {
                ui.label(
                    RichText::new(format!("{offline_count} media file(s) offline: relink them before exporting."))
                        .color(r.danger),
                );
            }
        });
    });
    if let Some(shown) = &shown {
        let corner = ctx.global_style().visuals.window_corner_radius;
        glow.paint(ctx, shown.response.rect, corner, r.accent, opacity);
    }
    if std::mem::take(&mut app.export.dialog.report_bug) {
        app.opener.open_url(void_media::backend::BUG_REPORT_URL);
    }
    // A field edit still open becomes its own undo step before the export
    // snapshot is taken (bug 7).
    if start_now.is_some() {
        app.close_live();
    }
    match start_now {
        Some(Start::Now) => {
            start(&mut app.export.dialog, project.clone(), marks, &default_name, ctx);
            app.remember_export_settings();
        }
        Some(Start::Queue) => {
            enqueue(app, &project, marks, &default_name);
            app.remember_export_settings();
            open = false;
        }
        None => {}
    }
    if !open {
        app.export.dialog.open = false; // export keeps running; progress shows in the transport bar
        app.export.dialog.advanced_open = false; // collapsed again next time
        app.remember_export_settings();
    }
}

/// The running export: a big percentage, a smooth bar and the time left
/// under it (no frame counts), the file it writes above, and the size-limit
/// note when one applies.
fn progress_view(ui: &mut egui::Ui, theme: &crate::theme::Theme, d: &ExportDialog, now: f64) {
    let r = &theme.roles;
    let Some(job) = &d.job else { return };
    let (phase, fit) = {
        let p = job.progress.lock();
        (p.phase.clone(), p.fit.clone())
    };
    let name = job.settings.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    ui.add_space(crate::style::S8);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(format!("Exporting {name}")).color(r.text_hint));
        ui.add_space(crate::style::S4);
        ui.label(
            RichText::new(format!("{}%", d.view.percent()))
                .font(crate::style::semibold(crate::style::TEXT_FIGURE))
                .color(r.text),
        );
        ui.add_space(crate::style::S6);
        ui.add(
            crate::widgets::progress_bar(ui, theme, d.view.fraction())
                .desired_height(crate::style::S8)
                .corner_radius(crate::design::tokens::radius::corners(crate::design::tokens::radius::MD)),
        );
        ui.add_space(crate::style::S6);
        ui.label(RichText::new(remaining_label(&phase, &d.view, now)).color(r.text_secondary));
        if let Some(fit) = fit {
            ui.label(RichText::new(fit).size(crate::style::TEXT_SMALL).color(r.text_hint));
        }
    });
    ui.add_space(crate::style::S12);
    // The time left counts down between engine updates.
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
}

/// Quality of a video export: the dropdown, or with a custom bitrate (set in
/// Advanced) what it is.
fn quality_row(d: &mut ExportDialog, ui: &mut egui::Ui, r: &crate::theme::Roles, project: &void_core::Project) {
    ui.label(RichText::new("Quality").color(r.text_hint));
    if d.simple {
        crate::widgets::combo("quality").selected_text(d.quality.label()).width(240.0).show_ui(ui, |ui| {
            for q in Quality::ALL {
                ui.selectable_value(&mut d.quality, q, q.label()).on_hover_text(q.hint());
            }
        });
    } else {
        let mbps = d.mbps(&d.output(project));
        ui.label(RichText::new(format!("Custom: {mbps:.2} Mbit/s {} (Advanced)", d.codec.label())).color(r.text))
            .on_hover_text("Set under Advanced. Choose By quality there to pick a quality instead.");
    }
    ui.end_row();
}

/// "Encoding: By quality / Custom bitrate" (Advanced): whether the bitrate
/// comes from the quality choice (and H.264) or from the codec and bitrate rows.
fn mode_row(d: &mut ExportDialog, ui: &mut egui::Ui, theme: &crate::theme::Theme, project: &void_core::Project) {
    if d.audio_only && d.audio_format.lossless() {
        return;
    }
    ui.label(RichText::new("Encoding").color(theme.roles.text_hint));
    ui.horizontal(|ui| {
        let was_simple = d.simple;
        crate::widgets::segmented(ui, theme, &mut d.simple, &[(true, "By quality"), (false, "Custom bitrate")]);
        if was_simple && !d.simple && d.bitrate.is_none() {
            // The custom bitrate starts from what the quality was about to use.
            d.bitrate = Some((d.mbps(&d.output(project)) * 4.0).round() / 4.0);
        }
    });
    ui.end_row();
}

/// Range and chapters (Advanced, video and audio).
fn range_rows(
    d: &mut ExportDialog,
    ui: &mut egui::Ui,
    r: &crate::theme::Roles,
    project: &void_core::Project,
    has_marks: bool,
) {
    ui.label(RichText::new("Range").color(r.text_hint));
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.add_enabled_ui(has_marks, |ui| {
                ui.radio(d.use_marks && has_marks, "In to out").clicked().then(|| d.use_marks = true)
            })
            .response
            .on_disabled_hover_text("Set in and out marks on the timeline (I and O) to export just that part.");
            if ui.radio(!(d.use_marks && has_marks), "Whole timeline").clicked() {
                d.use_marks = false;
            }
        });
        if !has_marks {
            ui.label(
                RichText::new("No in/out marks set. Press I and O on the timeline to export a range.")
                    .size(crate::style::TEXT_SMALL)
                    .color(r.text_disabled),
            );
        }
    });
    ui.end_row();

    if !project.markers.is_empty() {
        ui.label(RichText::new("Chapters").color(r.text_hint));
        crate::widgets::checkbox(ui, &mut d.chapters, "Also write the markers as YouTube chapters (.txt)")
            .on_hover_text("A text file next to the export, named like it, with one `0:00 Name` line per marker.");
        ui.end_row();
    }
}

/// The Advanced rows of a video export (Quality is in Basic).
fn video_rows(d: &mut ExportDialog, ui: &mut egui::Ui, theme: &crate::theme::Theme, project: &void_core::Project) {
    let r = &theme.roles;
    let label = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).color(r.text_hint));
    if !d.simple {
        label(ui, "Container");
        crate::widgets::combo("container").selected_text(d.container.label()).show_ui(ui, |ui| {
            for c in Container::ALL {
                ui.selectable_value(&mut d.container, c, c.label());
            }
        });
        ui.end_row();

        label(ui, "Video codec");
        let before = d.codec;
        crate::widgets::segmented_tips(
            ui,
            theme,
            &mut d.codec,
            &[(Codec::H264, "H.264"), (Codec::Hevc, "HEVC"), (Codec::Av1, "AV1")],
            &["", "", "Smallest files; needs an AV1 hardware encoder (RX 7000+, RTX 40+) or a slow software encode"],
        );
        ui.end_row();
        if d.codec != before {
            d.bitrate = None; // back to the default for the codec
        }

        label(ui, "Bitrate");
        ui.horizontal(|ui| {
            let preset = d.output(project);
            let mut mbps = d.mbps(&preset);
            if crate::widgets::field(
                ui,
                egui::DragValue::new(&mut mbps).range(1.0..=400.0).speed(0.25).suffix(" Mbit/s"),
            )
            .changed()
            {
                d.bitrate = Some(mbps);
            }
            crate::widgets::segmented_tips(
                ui,
                theme,
                &mut d.rate_mode,
                &[(RateMode::Vbr, "Variable"), (RateMode::Cbr, "Constant")],
                &[
                    "Average bitrate; busy scenes may use up to 1.25× (recommended)",
                    "The same bitrate throughout; bigger for simple scenes",
                ],
            );
        });
        ui.end_row();
    }

    size_rows(d, ui, r, project);

    if !d.simple {
        label(ui, "Audio codec");
        ui.horizontal(|ui| {
            if !d.container.supports(d.audio_codec) {
                d.audio_codec = AudioFormat::Aac;
            }
            crate::widgets::combo("audio-codec").selected_text(d.audio_codec.label()).show_ui(ui, |ui| {
                for f in AudioFormat::ALL.into_iter().filter(|f| d.container.supports(*f)) {
                    ui.selectable_value(&mut d.audio_codec, f, f.label());
                }
            });
            if d.audio_codec.lossless() {
                ui.label(RichText::new("lossless").color(r.text_hint));
            } else {
                audio_bitrate(d, ui, d.audio_codec);
            }
        });
        ui.end_row();

        label(ui, "Audio tracks");
        crate::widgets::checkbox(ui, &mut d.separate, "Keep tracks separate (one stream per track)");
        ui.end_row();
    }
    encoder_row(d, ui, r, project);

    let (tw, th) = (project.width as f32, project.height as f32);
    let p = d.output(project);
    if ((tw / th) - (p.width as f32 / p.height as f32)).abs() > 0.01 {
        label(ui, "Framing");
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.radio_value(&mut d.crop, true, "Crop to fill");
                ui.radio_value(&mut d.crop, false, "Fit the whole frame");
            });
            if !d.crop {
                crate::widgets::checkbox(ui, &mut d.fit_blur, "Blurred background instead of black bars")
                    .on_hover_text("Fills the bars with a blurred, enlarged copy of the picture.");
            }
            if d.crop {
                ui.horizontal(|ui| {
                    crate::widgets::slider(ui, r, &mut d.offset, -1.0..=1.0, "", false);
                    ui.label("left to right");
                });
            }
        });
        ui.end_row();
    }

    second_version_rows(d, ui, r, project);
}

/// "Fit under a size limit": the switch, the limit (presets from
/// [`size_fit::SIZE_PRESETS`], or a custom MB field).
fn size_limit_row(d: &mut ExportDialog, ui: &mut egui::Ui, r: &crate::theme::Roles) {
    ui.label(RichText::new("Size limit").color(r.text_hint));
    ui.horizontal(|ui| {
        crate::widgets::checkbox(ui, &mut d.fit_size, "Fit under").on_hover_text(
            "Picks the bitrate, then lowers the audio, the frame rate and the resolution as needed so the file              stays under the limit. The file is checked after the export and encoded again smaller if it came              out over. Always an MP4.",
        );
        ui.add_enabled_ui(d.fit_size, |ui| {
            crate::widgets::combo("size-limit").selected_text(d.fit_label()).width(130.0).show_ui(ui, |ui| {
                for p in size_fit::SIZE_PRESETS {
                    ui.selectable_value(&mut d.fit_choice, p.id.to_string(), p.label);
                }
                ui.selectable_value(&mut d.fit_choice, size_fit::CUSTOM_ID.to_string(), "Custom");
            });
            if d.fit_choice == size_fit::CUSTOM_ID {
                crate::widgets::field(
                    ui,
                    egui::DragValue::new(&mut d.fit_custom_mb)
                        .range(size_fit::MIN_LIMIT_MB as f32..=100_000.0)
                        .speed(0.5)
                        .max_decimals(1)
                        .suffix(" MB"),
                );
            }
        });
    });
    ui.end_row();
}

/// "Also export a vertical 9:16 version" and its own settings: size, bitrate,
/// the crop window's offset with a preview of what it keeps.
/// Which encoder the export is expected to use (from the hardware
/// detection; the export itself probes at the output size), with the
/// experimental warning for NVIDIA, the reason for a fallback, and what the
/// encoder can't do. Advanced mode adds the software fallback switch.
fn encoder_row(d: &mut ExportDialog, ui: &mut egui::Ui, r: &crate::theme::Roles, project: &void_core::Project) {
    use void_media::backend as hw;
    let codec = if d.simple { Codec::H264 } else { d.codec };
    let out = d.output(project);
    let software = d.software_fallback || d.force_software;
    ui.label(RichText::new("Encoder").color(r.text_hint));
    ui.vertical(|ui| {
        let small = |t: String, c| RichText::new(t).size(crate::style::TEXT_SMALL).color(c);
        let expected = if d.force_software {
            Some(hw::Resolved { backend: hw::Backend::Software, fallback: None, skipped: vec![] })
        } else {
            hw::expected_encoder(codec, software)
        };
        match expected {
            Some(e) => {
                ui.label(void_engine::export::encoder_label(e.backend, codec));
                if let Some(f) = e.fallback {
                    ui.label(small(f, r.warning));
                }
                if e.backend.experimental() {
                    ui.horizontal(|ui| {
                        ui.label(small(hw::EXPERIMENTAL_NOTE.to_string(), r.warning));
                        if ui.small_button("Report a bug").clicked() {
                            d.report_bug = true;
                        }
                    });
                }
                if let Some(note) = hw::backend(e.backend).size_note(codec, out.width, out.height) {
                    let then = if software { "; software will be used" } else { "" };
                    ui.label(small(format!("{note}{then}"), r.warning));
                }
            }
            None => {
                ui.label(small(
                    format!("No {} encoder works on this machine. Turn on the software fallback.", codec.label()),
                    r.danger,
                ));
            }
        }
        if hw::detecting() {
            ui.label(small("Detecting hardware encoders…".into(), r.text_hint));
        }
        if !d.simple {
            crate::widgets::checkbox(ui, &mut d.software_fallback, "Fall back to software (x264 / x265 / SVT-AV1)")
                .on_hover_text("If no hardware encoder works, or one fails part way, the export runs on the CPU");
        }
    });
    ui.end_row();
}

fn second_version_rows(d: &mut ExportDialog, ui: &mut egui::Ui, r: &crate::theme::Roles, project: &void_core::Project) {
    let label = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).color(r.text_hint));
    let main = d.output_size(project);
    let (to_vertical, name) = (main.0 >= main.1, d.second_suffix(project));
    label(ui, "Second version");
    let turned_on = crate::widgets::checkbox(
        ui,
        &mut d.dual,
        if to_vertical { "Also export a vertical 9:16 version" } else { "Also export a 16:9 version" },
    )
    .on_hover_text(format!(
        "Queues a second file next to the first, named like it with {name} added, cropped to the other shape."
    ))
    .changed()
        && d.dual;
    ui.end_row();
    if !d.dual {
        return;
    }
    // The form keeps its height: bring the rows this reveals into view.
    let reveal = |ui: &mut egui::Ui| {
        if turned_on {
            ui.scroll_to_cursor(Some(egui::Align::Max));
        }
    };
    let (w, h) = d.second_size(project);
    label(ui, "Size");
    ui.horizontal(|ui| {
        let sizes = if to_vertical { DUAL_SIZES_VERTICAL } else { DUAL_SIZES_WIDE };
        let before = d.dual_size;
        let current = format!("{w}×{h}");
        crate::widgets::combo("dual-size").selected_text(current).show_ui(ui, |ui| {
            for (name, sw, sh) in sizes {
                ui.selectable_value(&mut d.dual_size, Some((*sw, *sh)), *name);
            }
        });
        if d.dual_size != before {
            d.dual_bitrate = None;
        }
        if !d.simple {
            let preset = d.output(project).resized(w, h);
            let mut mbps = d.mbps_with(&preset, d.dual_bitrate);
            if crate::widgets::field(
                ui,
                egui::DragValue::new(&mut mbps).range(1.0..=400.0).speed(0.25).suffix(" Mbit/s"),
            )
            .changed()
            {
                d.dual_bitrate = Some(mbps);
            }
        }
    });
    ui.end_row();

    label(ui, "Framing");
    // Wraps rather than widening the dialog (see `field_width`).
    ui.horizontal_wrapped(|ui| {
        ui.radio_value(&mut d.dual_fit, false, "Crop to fill");
        ui.radio_value(&mut d.dual_fit, true, "Fit over a blurred background");
    });
    ui.end_row();
    if d.dual_fit {
        reveal(ui);
        return;
    }

    crate::screenshot::scroll_here(ui, "export-crop");
    label(ui, "Crop window");
    // Top-aligned in a row exactly as tall as the box. (`ui.horizontal`
    // centres its items on a control-high row: the box hung below the row
    // the grid reserved and covered the Range row under it.)
    let row = egui::vec2(ui.available_width(), CROP_BOX.y);
    ui.allocate_ui_with_layout(row, egui::Layout::left_to_right(egui::Align::Min), |ui| {
        crop_preview(ui, r, project, (w, h), d.dual_offset);
        ui.vertical(|ui| {
            let side = if project.width as f32 / project.height as f32 > w as f32 / h as f32 {
                "left to right"
            } else {
                "top to bottom"
            };
            ui.horizontal(|ui| {
                // The rail (egui's 100 points at most) takes what the row leaves
                // beside the value field (80 points) and the side, so the row fits.
                let side_w = text_width(ui, side.into());
                let gaps = 3.0 * ui.spacing().item_spacing.x;
                ui.spacing_mut().slider_width = (ui.available_width() - 80.0 - side_w - gaps).clamp(60.0, 100.0);
                crate::widgets::slider(ui, r, &mut d.dual_offset, -1.0..=1.0, "", false);
                ui.label(side);
            });
            let win = crop_window(project, (w, h), d.dual_offset);
            ui.label(
                RichText::new(format!(
                    "Keeps {:.0}×{:.0} of {}×{}",
                    win[2] * project.width as f32,
                    win[3] * project.height as f32,
                    project.width,
                    project.height
                ))
                .size(crate::style::TEXT_SMALL)
                .color(r.text_hint),
            );
        });
    });
    ui.end_row();
    reveal(ui);
}

/// Size of the crop preview's box.
const CROP_BOX: egui::Vec2 = egui::vec2(120.0, 68.0);

/// The project frame with the second version's crop window lit and the rest dimmed.
fn crop_preview(
    ui: &mut egui::Ui,
    r: &crate::theme::Roles,
    project: &void_core::Project,
    out: (u32, u32),
    offset: f32,
) {
    const BOX: egui::Vec2 = CROP_BOX;
    let ar = project.width as f32 / project.height.max(1) as f32;
    let size = if ar >= BOX.x / BOX.y { egui::vec2(BOX.x, BOX.x / ar) } else { egui::vec2(BOX.y * ar, BOX.y) };
    let (rect, _) = ui.allocate_exact_size(BOX, egui::Sense::hover());
    let frame = egui::Rect::from_center_size(rect.center(), size);
    let win = crop_window(project, out, offset);
    let lit = egui::Rect::from_min_size(
        frame.min + egui::vec2(win[0] * frame.width(), win[1] * frame.height()),
        egui::vec2(win[2] * frame.width(), win[3] * frame.height()),
    );
    let p = ui.painter();
    p.rect_filled(frame, 2.0, r.lanes);
    let dim = r.letterbox.gamma_multiply(0.75);
    let bars = [
        egui::Rect::from_min_max(frame.min, egui::pos2(lit.left(), frame.bottom())),
        egui::Rect::from_min_max(egui::pos2(lit.right(), frame.top()), frame.max),
        egui::Rect::from_min_max(egui::pos2(lit.left(), frame.top()), egui::pos2(lit.right(), lit.top())),
        egui::Rect::from_min_max(egui::pos2(lit.left(), lit.bottom()), egui::pos2(lit.right(), frame.bottom())),
    ];
    for b in bars {
        p.rect_filled(b, 0.0, dim);
    }
    p.rect_stroke(lit, 1.0, egui::Stroke::new(1.5, r.accent), egui::StrokeKind::Inside);
    p.rect_stroke(frame, 2.0, egui::Stroke::new(1.0, r.border), egui::StrokeKind::Inside);
}

/// "1921×1080 was rounded to 1920×1080: encoders need even sizes."
fn rounded_note(w: u32, h: u32, ew: u32, eh: u32) -> String {
    format!("{w}×{h} was rounded to {ew}×{eh}: video sizes must be even and between 16 and 16384.")
}

/// Resolution and frame rate dropdowns.
fn size_rows(d: &mut ExportDialog, ui: &mut egui::Ui, r: &crate::theme::Roles, project: &void_core::Project) {
    let label = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).color(r.text_hint));
    let before = (d.size, d.fps, d.ntsc);
    label(ui, "Resolution");
    let match_label = format!("Match project ({}×{})", project.width, project.height);
    let current = match d.size {
        None => match_label.clone(),
        Some((w, h)) => SIZES.iter().find(|s| (s.1, s.2) == (w, h)).map_or(format!("{w}×{h}"), |s| s.0.to_string()),
    };
    crate::widgets::combo("resolution").selected_text(current).width(240.0).show_ui(ui, |ui| {
        ui.selectable_value(&mut d.size, None, match_label);
        for (name, w, h) in SIZES {
            ui.selectable_value(&mut d.size, Some((*w, *h)), *name);
        }
    });
    ui.end_row();
    if let Some(note) = d.size_note.clone() {
        ui.label("");
        ui.label(RichText::new(note).color(r.warning).size(crate::style::TEXT_SMALL));
        ui.end_row();
    }

    label(ui, "Frame rate");
    let (project_fps, project_ntsc) = void_engine::export::split_rate(project.frame_rate);
    let match_label = format!("Match project ({} fps)", void_engine::export::rate_label(project_fps, project_ntsc));
    let mut choice = d.fps.map(|f| (f, d.ntsc));
    let current = choice.map_or(match_label.clone(), |(f, n)| format!("{} fps", void_engine::export::rate_label(f, n)));
    crate::widgets::combo("fps").selected_text(current).width(240.0).show_ui(ui, |ui| {
        ui.selectable_value(&mut choice, None, match_label);
        for &(f, n) in RATE_CHOICES {
            ui.selectable_value(&mut choice, Some((f, n)), format!("{} fps", void_engine::export::rate_label(f, n)));
        }
    });
    (d.fps, d.ntsc) = (choice.map(|(f, _)| f), choice.is_some_and(|(_, n)| n));
    ui.end_row();
    if (d.size, d.fps, d.ntsc) != before {
        d.size_note = None;
        d.bitrate = None; // back to the default for the new size
    }
}

/// kbit/s field for a lossy audio codec.
fn audio_bitrate(d: &mut ExportDialog, ui: &mut egui::Ui, format: AudioFormat) {
    let Some((lo, hi)) = format.kbps_range() else { return };
    let mut kbps = d.audio_kbps.unwrap_or_else(|| format.default_kbps(1));
    if crate::widgets::field(ui, egui::DragValue::new(&mut kbps).range(lo..=hi).suffix(" kbit/s")).changed() {
        d.audio_kbps = Some(kbps);
    }
}

/// The Basic rows of an audio-only export: the format and, unless it is
/// lossless or the bitrate is custom (Advanced), the quality.
fn audio_basic_rows(d: &mut ExportDialog, ui: &mut egui::Ui, r: &crate::theme::Roles) {
    let label = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).color(r.text_hint));
    let named = |f: AudioFormat| match f {
        AudioFormat::Mp3 => "MP3 (small, plays anywhere)",
        AudioFormat::Opus => "Opus (small, best quality per size)",
        AudioFormat::Wav => "WAV (uncompressed)",
        AudioFormat::Flac => "FLAC (lossless, smaller than WAV)",
        AudioFormat::Aac => "AAC (.m4a)",
    };
    label(ui, "Format");
    let before = d.audio_format;
    crate::widgets::combo("audio-format").selected_text(named(d.audio_format)).width(260.0).show_ui(ui, |ui| {
        for f in AudioFormat::ALL {
            ui.selectable_value(&mut d.audio_format, f, named(f));
        }
    });
    ui.end_row();
    if d.audio_format != before {
        d.audio_kbps = None;
    }
    if d.audio_format.lossless() {
        return;
    }
    label(ui, "Quality");
    if d.simple {
        crate::widgets::combo("quality").selected_text(d.quality.label()).width(240.0).show_ui(ui, |ui| {
            for q in Quality::ALL {
                ui.selectable_value(&mut d.quality, q, q.label());
            }
        });
    } else {
        let kbps = d.audio_kbps.unwrap_or_else(|| d.audio_format.default_kbps(1));
        ui.label(RichText::new(format!("Custom: {kbps} kbit/s (Advanced)")).color(r.text))
            .on_hover_text("Set under Advanced. Choose By quality there to pick a quality instead.");
    }
    ui.end_row();
}

/// The Advanced rows of an audio-only export: the custom bitrate.
fn audio_advanced_rows(d: &mut ExportDialog, ui: &mut egui::Ui, r: &crate::theme::Roles) {
    if d.simple || d.audio_format.lossless() {
        return;
    }
    ui.label(RichText::new("Bitrate").color(r.text_hint));
    ui.horizontal(|ui| audio_bitrate(d, ui, d.audio_format));
    ui.end_row();
}

/// `--bench-export PATH`: start an export with the dialog's defaults (whole
/// timeline, match project, simple balanced) without showing the dialog.
pub fn start_bench(d: &mut ExportDialog, project: Arc<void_core::Project>, path: PathBuf, ctx: &egui::Context) {
    *d = ExportDialog::default();
    d.use_marks = false;
    if let Some(dir) = path.parent() {
        d.set_folder(dir);
    }
    d.name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let _ = std::fs::remove_file(d.path(""));
    start(d, project, None, "", ctx);
}

/// `--bench-export` through the render queue (`VOID_BENCH_QUEUE=1`): the same
/// defaults as [`start_bench`], run from a snapshot by a throw-away queue.
pub fn start_bench_queued(
    d: &mut ExportDialog,
    queue: &mut void_engine::queue::RenderQueue,
    project: &void_core::Project,
    path: PathBuf,
) {
    *d = ExportDialog::default();
    d.use_marks = false;
    if let Some(dir) = path.parent() {
        d.set_folder(dir);
    }
    d.name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let _ = std::fs::remove_file(d.path(""));
    queue.resume();
    if let Err(e) = queue.add(project, "bench", d.settings(project, None, ""), false) {
        log::error!("bench queue: {e}");
    }
}

/// Write the chapters next to `output` (same name, `.txt`). A failure is
/// logged, not fatal: the export itself matters more.
/// The chapters text of an export (all markers, or those between the marks).
fn chapters_text(project: &void_core::Project, marks: Option<(void_core::Time, void_core::Time)>) -> String {
    match marks {
        Some((a, b)) => project.chapters_text_in(a, b),
        None => project.chapters_text(),
    }
}

/// Queue the dialog's job (and the second version, if on) with a snapshot of
/// `project`. Failures go to the status line; the first job writes the chapters.
pub fn enqueue(
    app: &mut EditorApp,
    project: &void_core::Project,
    marks: Option<(void_core::Time, void_core::Time)>,
    default_name: &str,
) {
    let jobs = app.export.dialog.jobs(project, marks, default_name);
    let chapters = app.export.dialog.chapters && !project.markers.is_empty();
    let name = if app.session.path.is_some() { app.session.name() } else { "Untitled".to_string() };
    let mut added = 0;
    for (i, settings) in jobs.into_iter().enumerate() {
        match app.export.queue.add(project, &name, settings, chapters && i == 0) {
            Ok(_) => added += 1,
            Err(e) => {
                app.status = Some(e);
                break;
            }
        }
    }
    if added > 0 {
        app.status = Some(match added {
            1 => "Added 1 export to the queue".to_string(),
            n => format!("Added {n} exports to the queue"),
        });
    }
    // Restored jobs wait for a decision: show them (and every new job, if
    // Preferences > Export says so).
    if app.export.queue.held() || (added > 0 && app.settings.queue_show_on_add) {
        app.export.show_queue = true;
    }
}

fn start(
    d: &mut ExportDialog,
    project: Arc<void_core::Project>,
    marks: Option<(void_core::Time, void_core::Time)>,
    default_name: &str,
    ctx: &egui::Context,
) {
    let mut settings = d.settings(&project, marks, default_name);
    // Written by the export once the file is finished (audit bug 15).
    if d.chapters && !project.markers.is_empty() {
        settings.chapters = Some(chapters_text(&project, marks.filter(|_| d.use_marks)));
    }
    let ctx = ctx.clone();
    d.view = Default::default();
    d.job = Some(export::start_export(project, settings, move || ctx.request_repaint()));
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // tests tweak one field of a default dialog
mod tests {
    use super::*;

    /// The form keeps its full height in a big window and shrinks (never
    /// under 160) so the dialog fits under the title bar in a small one (#95).
    #[test]
    fn export_form_fits_the_space_below_the_title_bar() {
        assert_eq!(form_height(950.0 - 32.0), FORM_H);
        let small = form_height(633.0 - 32.0);
        assert!(small < FORM_H && small + 210.0 <= 633.0 - 32.0, "{small}");
        assert_eq!(form_height(300.0), 160.0);
    }
    use void_core::{Project, Time};

    fn project() -> Project {
        Project::default()
    }

    #[test]
    fn defaults_follow_the_project() {
        let d = ExportDialog::default();
        let p = project();
        let s = d.settings(&p, None, "clip");
        assert_eq!((s.preset.width, s.preset.height, s.preset.fps), (p.width, p.height, 60));
        assert_eq!(s.codec, Codec::H264);
        assert_eq!(s.path.file_name().unwrap(), "clip.mp4");
        assert_eq!(s.audio_format, AudioFormat::Aac);
        assert!(!s.audio_only);
    }

    #[test]
    fn ntsc_rates_match_the_project_and_round_trip_through_the_settings() {
        let ntsc = void_core::Rational::new(30000, 1001);
        let p = Project::new(ntsc, 1920, 1080);
        // Match project: exactly 29.97 (was 30).
        let d = ExportDialog::default();
        let s = d.settings(&p, None, "x");
        assert_eq!(s.preset.rate(), ntsc);
        // The second version keeps it.
        let mut dual = ExportDialog::default();
        dual.dual = true;
        assert_eq!(dual.second_settings(&p, None, "x").unwrap().preset.rate(), ntsc);
        // An explicit 59.94 survives the settings file.
        let mut d = ExportDialog::default();
        (d.fps, d.ntsc) = (Some(60), true);
        assert_eq!(d.prefs().fps, "59.94");
        let back = ExportDialog::from_prefs(&d.prefs());
        assert_eq!(back.settings(&project(), None, "x").preset.rate(), void_core::Rational::new(60000, 1001));
        // Whole rates are written as before.
        d.ntsc = false;
        assert_eq!(d.prefs().fps, "60");
        assert!(!ExportDialog::from_prefs(&d.prefs()).ntsc);
    }

    #[test]
    fn simple_quality_scales_the_bitrate() {
        let p = project();
        let kbps = |q| {
            let mut d = ExportDialog::default();
            d.quality = q;
            d.settings(&p, None, "x").bitrate_kbps
        };
        let balanced = kbps(Quality::Balanced);
        assert_eq!(balanced, 24_000, "1080p60 H.264 default");
        assert_eq!(kbps(Quality::Small) * 2, balanced);
        assert_eq!(kbps(Quality::High), balanced * 2);
        // Simple ignores the Advanced fields.
        let mut d = ExportDialog::default();
        d.codec = Codec::Hevc;
        d.bitrate = Some(5.0);
        d.container = Container::Mkv;
        let s = d.settings(&p, None, "x");
        assert_eq!((s.codec, s.bitrate_kbps), (Codec::H264, 24_000));
        assert_eq!(s.path.extension().unwrap(), "mp4");
    }

    #[test]
    fn advanced_uses_every_field() {
        let p = project();
        let mut d = ExportDialog::default();
        d.simple = false;
        d.codec = Codec::Hevc;
        d.bitrate = Some(12.5);
        d.rate_mode = RateMode::Cbr;
        d.container = Container::Mkv;
        d.audio_codec = AudioFormat::Opus;
        d.audio_kbps = Some(128);
        d.size = Some((1080, 1920));
        d.fps = Some(30);
        let s = d.settings(&p, None, "short");
        assert_eq!((s.preset.width, s.preset.height, s.preset.fps), (1080, 1920, 30));
        assert_eq!((s.codec, s.bitrate_kbps, s.rate_mode), (Codec::Hevc, 12_500, RateMode::Cbr));
        assert_eq!((s.audio_format, s.audio_kbps), (AudioFormat::Opus, Some(128)));
        assert_eq!(s.path.file_name().unwrap(), "short.mkv");
        // MP4 can't hold Opus here: falls back to AAC rather than failing later.
        d.container = Container::Mp4;
        assert_eq!(d.settings(&p, None, "short").audio_format, AudioFormat::Aac);
    }

    #[test]
    fn name_field_holds_only_the_base_name() {
        assert_eq!(base_name(".mp4"), "");
        assert_eq!(base_name("take 1.MKV"), "take 1");
        assert_eq!(base_name("  a.b.mp4 "), "a.b");
        assert_eq!(base_name("clip.final"), "clip.final");
        let mut d = ExportDialog::default();
        // A pre-fix settings file saved the unnamed export as ".mp4".
        d.apply_prefs(&ExportPrefs { path: "/tmp/.mp4".into(), ..Default::default() });
        assert_eq!(d.name, "");
        assert_eq!(d.stem("proj"), "proj");
        assert_eq!(d.stem(""), "");
        d.apply_prefs(&ExportPrefs { path: "/tmp/render.mp4".into(), ..Default::default() });
        assert_eq!(d.name, "render");
        d.name = "pasted.mov".into();
        d.audio_only = true;
        assert_eq!(d.path("x").file_name().unwrap(), "pasted.mp3");
    }

    #[test]
    fn names_extensions_and_problems() {
        let dir = std::env::temp_dir();
        let mut d = ExportDialog::default();
        d.set_folder(&dir);
        assert_eq!(d.path("proj"), dir.join("proj.mp4"), "empty name uses the project's");
        d.name = "my edit.MP4".into();
        assert_eq!(d.path("proj"), dir.join("my edit.mp4"), "a typed extension isn't doubled");
        d.name = "clip.final".into();
        assert_eq!(d.path(""), dir.join("clip.final.mp4"));
        d.audio_only = true;
        d.audio_format = AudioFormat::Flac;
        assert_eq!(d.path(""), dir.join("clip.final.flac"));
        assert_eq!(d.path_problem(), None);
        d.name = "a/b".into();
        assert_eq!(d.path(""), dir.join("a-b.flac"), "a slash is replaced, never a subfolder");
        d.name = "ok".into();
        d.set_folder(&dir.join("void-no-such-folder-xyz"));
        assert!(d.path_problem().is_some());
    }

    #[test]
    fn file_names_keep_spaces_and_replace_only_what_the_file_system_refuses() {
        for windows in [true, false] {
            for kept in ["my cool video", "Été à Zürich 動画 🎬", "clip.final", "a - b (2)", "console", "COM0"]
            {
                assert_eq!(safe_file_name(kept, windows), kept);
            }
            assert_eq!(safe_file_name("  my cool video  ", windows), "my cool video");
            assert_eq!(safe_file_name("a/b\0c", windows), "a-b-c");
            assert_eq!(safe_file_name("   ", windows), "");
        }
        assert_eq!(safe_file_name(r#"a<b>c:d"e/f\g|h?i*j"#, true), "a-b-c-d-e-f-g-h-i-j");
        assert_eq!(safe_file_name("tab\there\u{1}", true), "tab-here-");
        assert_eq!(safe_file_name("name. . ", true), "name");
        assert_eq!(safe_file_name("...", true), "");
        for (name, safe) in
            [("CON", "CON_"), ("prn", "prn_"), ("Aux", "Aux_"), ("nul.final", "nul_.final"), ("com1", "com1_")]
        {
            assert_eq!(safe_file_name(name, true), safe);
        }
        assert_eq!(safe_file_name("LPT9", true), "LPT9_");
        // Linux takes everything but "/" and NUL, as before.
        assert_eq!(safe_file_name(r#"a<b>:"\|?*."#, false), r#"a<b>:"\|?*."#);
        assert_eq!(safe_file_name("CON", false), "CON");
    }

    #[test]
    fn a_name_with_nothing_left_falls_back_to_the_default() {
        let mut d = ExportDialog::default();
        d.name = "   ".into();
        assert_eq!(d.stem("my project"), "my project");
        d.name = " .mp4 ".into();
        assert_eq!(d.stem("my project"), "my project");
        assert_eq!(clean_name("clip.mp4 "), "clip");
    }

    #[test]
    fn a_name_with_spaces_reaches_every_job() {
        let dir = std::env::temp_dir();
        let mut d = ExportDialog::default();
        d.set_folder(&dir);
        d.name = "my cool video".into();
        d.dual = true;
        let jobs = d.jobs(&project(), None, "export");
        assert_eq!(jobs[0].path, dir.join("my cool video.mp4"));
        assert_eq!(jobs[1].path, dir.join("my cool video-vertical.mp4"));
    }

    /// Run the File name field for one frame with `events`.
    fn type_frame(ctx: &egui::Context, name: &mut String, events: Vec<egui::Event>) {
        let input = egui::RawInput { events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| name_field(ui, name, "export", 300.0));
        out.textures_delta.clear();
    }

    /// Space could not be typed: the field was trimmed on every key.
    #[test]
    fn spaces_can_be_typed_in_the_file_name() {
        let ctx = egui::Context::default();
        let mut name = String::new();
        type_frame(&ctx, &mut name, vec![]);
        assert_eq!(name, "export", "an empty field shows the default");
        ctx.memory_mut(|m| m.request_focus(name_field_id()));
        type_frame(&ctx, &mut name, vec![]);
        // Select all, then type one character per frame, as a keyboard does.
        let select_all = egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        type_frame(&ctx, &mut name, vec![select_all]);
        for c in " my cool video ".chars() {
            type_frame(&ctx, &mut name, vec![egui::Event::Text(c.to_string())]);
        }
        assert_eq!(name, " my cool video ");
        // While it has focus the editor's shortcuts stay off (`handle_keys`).
        assert!(ctx.egui_wants_keyboard_input());
        ctx.memory_mut(|m| m.surrender_focus(name_field_id()));
        type_frame(&ctx, &mut name, vec![]);
        type_frame(&ctx, &mut name, vec![]);
        assert_eq!(name, "my cool video", "tidied once the field is left");
    }

    #[test]
    fn audio_only_settings() {
        let p = project();
        let mut d = ExportDialog::default();
        d.audio_only = true;
        d.separate = true;
        d.audio_format = AudioFormat::Mp3;
        let s = d.settings(&p, None, "x");
        assert!(s.audio_only && !s.separate_audio, "audio-only is always one mix");
        assert_eq!((s.audio_format, s.audio_kbps), (AudioFormat::Mp3, Some(192)));
        assert_eq!(s.path.extension().unwrap(), "mp3");
        d.audio_format = AudioFormat::Wav;
        assert_eq!(d.settings(&p, None, "x").audio_kbps, None);
    }

    #[test]
    fn estimate_updates_with_settings() {
        let mut p = project();
        let (bytes, secs) = ExportDialog::default().estimate(&p, None);
        assert_eq!((bytes, secs), (0, 0.0), "nothing on the timeline");
        p.add_text(
            void_core::text::TextClip { text: "hi".into(), ..Default::default() },
            Time::ZERO,
            Time::from_seconds(60.0),
            1,
        );
        let mut d = ExportDialog::default();
        let (balanced, secs) = d.estimate(&p, None);
        assert_eq!(secs, 60.0);
        // 24 Mbit/s video + 192 kbit/s audio for 60 s, +1 % container.
        let expected = ((24_000_000.0 + 192_000.0) / 8.0 * 60.0 * 1.01) as u64;
        assert!(balanced.abs_diff(expected) < expected / 100, "{balanced} vs {expected}");
        d.quality = Quality::Small;
        assert!(d.estimate(&p, None).0 < balanced * 6 / 10, "small is about half");
        d.quality = Quality::High;
        assert!(d.estimate(&p, None).0 > balanced * 18 / 10);
        // A range counts only its own length.
        let marks = Some((Time::from_seconds(10.0), Time::from_seconds(20.0)));
        let (ranged, secs) = d.estimate(&p, marks);
        assert_eq!(secs, 10.0);
        assert!(ranged < d.estimate(&p, None).0 / 5);
        // Advanced bitrate and audio-only follow their fields.
        d.simple = false;
        d.bitrate = Some(8.0);
        assert!(d.estimate(&p, None).0 < 70_000_000);
        d.audio_only = true;
        d.audio_format = AudioFormat::Wav;
        assert_eq!(d.estimate(&p, None).0, (48_000.0 * 2.0 * 3.0 * 60.0) as u64);
    }

    #[test]
    fn prefs_round_trip() {
        let dir = std::env::temp_dir();
        let mut d = ExportDialog::default();
        d.set_folder(&dir);
        d.name = "render".into();
        d.simple = false;
        d.quality = Quality::High;
        d.size = Some((1080, 1920));
        d.fps = Some(30);
        d.codec = Codec::Hevc;
        d.bitrate = Some(9.0);
        d.rate_mode = RateMode::Cbr;
        d.container = Container::Mkv;
        d.audio_codec = AudioFormat::Flac;
        d.audio_kbps = Some(200);
        d.audio_only = true;
        d.audio_format = AudioFormat::Opus;
        d.use_marks = false;
        d.chapters = true;
        let prefs = d.prefs();
        // Through TOML, as settings.toml stores it.
        let text = toml::to_string_pretty(&prefs).unwrap();
        let back: ExportPrefs = toml::from_str(&text).unwrap();
        assert_eq!(back, prefs);
        assert_eq!(ExportDialog::from_prefs(&back).prefs(), prefs);
    }

    #[test]
    fn old_files_and_missing_folders() {
        // A project file from before the redesign: path, preset name, no new fields.
        let old = ExportPrefs {
            path: "/definitely/not/a/folder/out.mp4".into(),
            preset: "YouTube Shorts 1080×1920 60 fps".into(),
            codec: "hevc".into(),
            bitrate_mbps: Some(20.0),
            ..Default::default()
        };
        let mut d = ExportDialog::default();
        let folder = d.folder.clone();
        d.apply_prefs(&old);
        assert_eq!(d.folder, folder, "a vanished folder keeps the current one");
        assert_eq!(d.name, "out");
        assert_eq!((d.size, d.fps), (Some((1080, 1920)), Some(60)), "the preset becomes size and rate");
        assert_eq!((d.codec, d.bitrate), (Codec::Hevc, Some(20.0)));
        // "Match project" and unknown names mean matching.
        let mut d = ExportDialog::default();
        d.apply_prefs(&ExportPrefs { preset: "Match project".into(), ..Default::default() });
        assert_eq!((d.size, d.fps), (None, None));
        // An empty prefs (a project without any) keeps the folder and name.
        let mut d = ExportDialog::default();
        d.name = "keep".into();
        d.apply_prefs(&ExportPrefs::default());
        assert_eq!(d.name, "keep");
        // Old file text with none of the new keys still parses.
        let toml_old = "path = \"\"\npreset = \"1080p120\"\ncodec = \"h264\"";
        let p: ExportPrefs = toml::from_str(toml_old).unwrap();
        assert!(p.simple && p.resolution.is_empty());
    }

    #[test]
    fn labels_use_renderable_text() {
        // Every fixed label must be drawable with egui's built-in fonts: a
        // missing glyph shows as a box (the old "In → out").
        let ctx = egui::Context::default();
        ctx.set_fonts(egui::FontDefinitions::default());
        let mut out = ctx.run_ui(Default::default(), |_| {});
        out.textures_delta.clear(); // no renderer in tests
        let mut labels: Vec<String> = SIZES.iter().map(|s| s.0.to_string()).collect();
        labels.extend(
            [
                "Simple",
                "Advanced",
                "In to out",
                "Whole timeline",
                "left to right",
                "Browse…",
                "No in/out marks set. Press I and O on the timeline to export a range.",
                "Set in and out marks on the timeline (I and O) to export just that part.",
                "Match project (1920×1080)",
                "Variable",
                "Constant",
                "Fit (black bars)",
            ]
            .map(String::from),
        );
        labels.extend(Quality::ALL.iter().flat_map(|q| [q.label().to_string(), q.hint().to_string()]));
        labels.extend(AudioFormat::ALL.iter().map(|f| f.label().to_string()));
        for label in labels {
            for ch in label.chars() {
                assert!(
                    ctx.fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(14.0), ch)),
                    "no glyph for {ch:?} in {label:?}"
                );
            }
        }
    }

    #[test]
    fn odd_sizes_from_a_project_file_are_rounded_and_explained() {
        let mut d = ExportDialog::default();
        let prefs = void_core::file::ExportPrefs {
            resolution: "1921x1081".into(),
            dual_resolution: "1081x1919".into(),
            ..Default::default()
        };
        d.apply_prefs(&prefs);
        assert_eq!(d.size, Some((1920, 1080)));
        assert_eq!(d.dual_size, Some((1080, 1918)));
        let note = d.size_note.clone().expect("the dialog says why the size changed");
        assert!(note.contains("1921×1081") && note.contains("1920×1080"), "{note}");
        let p = project();
        let (w, h) = d.output_size(&p);
        assert!(w % 2 == 0 && h % 2 == 0);
        // Absurd sizes too.
        d.apply_prefs(&void_core::file::ExportPrefs { resolution: "0x99999999999".into(), ..Default::default() });
        assert_eq!(d.size, None, "unparsable stays 'match project'");
        d.apply_prefs(&void_core::file::ExportPrefs { resolution: "0x99999".into(), ..Default::default() });
        assert_eq!(d.size, Some((16, 16384)));
    }

    #[test]
    fn sizes_are_even() {
        for (_, w, h) in SIZES {
            assert!(w % 2 == 0 && h % 2 == 0, "{w}x{h}: NV12 needs even sizes");
        }
    }

    fn dual_dialog() -> ExportDialog {
        let mut d = ExportDialog::default();
        d.dual = true;
        d
    }

    #[test]
    fn second_version_is_the_other_aspect_with_its_own_name_and_bitrate() {
        let p = project(); // 1920x1080 @ 60
        let mut d = dual_dialog();
        d.folder = "/v".into();
        let jobs = d.jobs(&p, None, "clip");
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].path.file_name().unwrap(), "clip.mp4");
        assert_eq!((jobs[0].preset.width, jobs[0].preset.height), (1920, 1080));
        assert_eq!(jobs[1].path.file_name().unwrap(), "clip-vertical.mp4");
        assert_eq!((jobs[1].preset.width, jobs[1].preset.height, jobs[1].preset.fps), (1080, 1920, 60));
        // 1080x1920 has the pixels of 1080p: the same default bitrate.
        assert_eq!(jobs[1].bitrate_kbps, jobs[0].bitrate_kbps);
        assert_eq!(jobs[1].framing, Framing::Crop { offset: 0.0 });
        // Same codec, range and audio as the main file.
        assert_eq!(
            (jobs[1].codec, jobs[1].audio_format, jobs[1].range),
            (jobs[0].codec, jobs[0].audio_format, jobs[0].range)
        );
        // Its own size and offset; the main file is untouched.
        d.dual_size = Some((720, 1280));
        d.dual_offset = -0.5;
        let jobs = d.jobs(&p, None, "clip");
        assert_eq!((jobs[1].preset.width, jobs[1].preset.height), (720, 1280));
        assert!(jobs[1].bitrate_kbps < jobs[0].bitrate_kbps / 2 + 1000);
        assert_eq!(jobs[1].framing, Framing::Crop { offset: -0.5 });
        assert_eq!(jobs[0].framing, ExportDialog::default().settings(&p, None, "clip").framing);
        // Advanced: its own bitrate.
        d.simple = false;
        d.dual_bitrate = Some(9.0);
        assert_eq!(d.jobs(&p, None, "clip")[1].bitrate_kbps, 9000);
    }

    #[test]
    fn the_reverse_direction_for_vertical_projects_and_no_second_job_without_the_option() {
        let mut p = project();
        p.width = 1080;
        p.height = 1920;
        let d = dual_dialog();
        let jobs = d.jobs(&p, None, "clip");
        assert_eq!((jobs[0].preset.width, jobs[0].preset.height), (1080, 1920));
        assert_eq!((jobs[1].preset.width, jobs[1].preset.height), (1920, 1080));
        assert_eq!(jobs[1].path.file_name().unwrap(), "clip-landscape.mp4");
        assert_eq!(ExportDialog::default().jobs(&p, None, "clip").len(), 1);
        let mut audio = dual_dialog();
        audio.audio_only = true;
        assert_eq!(audio.jobs(&p, None, "clip").len(), 1, "audio has no picture to crop");
    }

    #[test]
    fn fit_framing_can_fill_the_bars_with_a_blurred_background() {
        let p = project();
        let mut d = ExportDialog::default();
        d.folder = "/v".into();
        d.crop = false;
        assert_eq!(d.settings(&p, None, "clip").fit_blur, None, "black bars by default");
        d.fit_blur = true;
        let s = d.settings(&p, None, "clip");
        assert_eq!((s.framing, s.fit_blur), (Framing::Fit, Some(void_core::BlurFill::default())));
        // Cropping has no bars to fill.
        d.crop = true;
        assert_eq!(d.settings(&p, None, "clip").fit_blur, None);
        // The second version: fit with the blurred background instead of a crop.
        let mut d = dual_dialog();
        d.folder = "/v".into();
        d.dual_fit = true;
        let jobs = d.jobs(&p, None, "clip");
        assert_eq!((jobs[1].framing, jobs[1].fit_blur), (Framing::Fit, Some(void_core::BlurFill::default())));
        assert_eq!((jobs[0].framing, jobs[0].fit_blur), (Framing::Crop { offset: 0.0 }, None));
        // Both survive prefs; older files have neither.
        d.fit_blur = true;
        let text = toml::to_string(&d.prefs()).unwrap();
        let mut back = ExportDialog::default();
        back.apply_prefs(&toml::from_str(&text).unwrap());
        assert!(back.fit_blur && back.dual_fit);
        let mut old = ExportDialog::default();
        old.apply_prefs(&toml::from_str("path = \"/tmp/x.mp4\"").unwrap());
        assert!(!old.fit_blur && !old.dual_fit);
    }

    #[test]
    fn crop_windows_follow_the_offset_and_match_what_export_draws() {
        let p = project(); // 16:9 into 9:16
        let win = |off| crop_window(&p, (1080, 1920), off);
        let centre = win(0.0);
        // 9:16 out of 16:9 keeps 31.6 % of the width, all of the height, centred.
        let w = (9.0f32 / 16.0) / (16.0 / 9.0);
        assert!((centre[2] - w).abs() < 1e-5 && (centre[3] - 1.0).abs() < 1e-6);
        assert!((centre[0] - (1.0 - w) / 2.0).abs() < 1e-5);
        assert!(win(-1.0)[0].abs() < 1e-6, "left edge");
        assert!((win(1.0)[0] + w - 1.0).abs() < 1e-5, "right edge");
        assert!(win(0.5)[0] > centre[0] && win(-0.5)[0] < centre[0]);
        // The window is the very rectangle the export's framing uses.
        assert_eq!(win(0.3), export::framing_rect(1920, 1080, 1080, 1920, Framing::Crop { offset: 0.3 }));
        // A vertical project into 16:9 slides vertically instead.
        let mut v = project();
        v.width = 1080;
        v.height = 1920;
        let w = crop_window(&v, (1920, 1080), -1.0);
        assert!(w[0].abs() < 1e-6 && w[1].abs() < 1e-6 && (w[2] - 1.0).abs() < 1e-6 && w[3] < 0.4);
        // Offsets past the ends are clamped.
        assert_eq!(win(5.0), win(1.0));
    }

    #[test]
    fn av1_is_an_advanced_codec_that_survives_prefs() {
        let mut d = ExportDialog { simple: false, codec: Codec::Av1, ..Default::default() };
        let p = d.prefs();
        assert_eq!(p.codec, "av1");
        let back = ExportDialog::from_prefs(&p);
        assert_eq!(back.codec, Codec::Av1);
        let project = void_core::Project::default();
        let s = back.settings(&project, None, "x");
        assert_eq!((s.codec, s.bitrate_kbps), (Codec::Av1, s.preset.default_kbps(Codec::Hevc)));
        // Simple mode is always H.264.
        d.simple = true;
        assert_eq!(d.settings(&project, None, "x").codec, Codec::H264);
    }

    #[test]
    fn the_second_version_survives_prefs() {
        let mut d = dual_dialog();
        d.dual_offset = 0.4;
        d.dual_size = Some((720, 1280));
        d.dual_bitrate = Some(7.5);
        let prefs = d.prefs();
        let text = toml::to_string(&prefs).unwrap();
        let mut back = ExportDialog::default();
        back.apply_prefs(&toml::from_str(&text).unwrap());
        assert!(back.dual && back.dual_size == Some((720, 1280)) && back.dual_bitrate == Some(7.5));
        assert!((back.dual_offset - 0.4).abs() < 1e-6);
        // Older files have none of it.
        let mut old = ExportDialog::default();
        old.apply_prefs(&toml::from_str("path = \"/tmp/x.mp4\"").unwrap());
        assert!(!old.dual && old.dual_size.is_none());
    }

    fn minute_project() -> Project {
        let mut p = Project::default();
        p.add_text(void_core::TextClip::default(), void_core::Time::ZERO, void_core::Time::from_seconds(60.0), 0);
        p
    }

    #[test]
    fn a_size_limit_is_an_mp4_with_the_limit_and_shows_its_plan() {
        let p = minute_project();
        let mut d = ExportDialog::default();
        d.simple = false;
        d.container = Container::Mkv;
        d.audio_codec = AudioFormat::Opus;
        assert_eq!(d.settings(&p, None, "x").size_limit, None);
        assert!(d.fit_plans(&p, None).is_empty());
        d.fit_size = true;
        let s = d.settings(&p, None, "x");
        assert_eq!(s.size_limit, Some(10_000_000), "Discord 10 MB is the first preset");
        assert_eq!(s.path.extension().unwrap(), "mp4");
        assert_eq!(s.audio_format, AudioFormat::Aac, "Opus doesn't go in an MP4");
        let plans = d.fit_plans(&p, None);
        assert_eq!(plans.len(), 1);
        let plan = plans[0].as_ref().unwrap();
        assert!(plan.summary().starts_with("To fit 10 MB: "), "{}", plan.summary());
        // The estimate shown is the plan's.
        assert_eq!(d.estimate(&p, None).0, plan.estimated_bytes);
        // Custom limits.
        d.fit_choice = size_fit::CUSTOM_ID.into();
        d.fit_custom_mb = 8.0;
        assert_eq!(d.settings(&p, None, "x").size_limit, Some(8_000_000));
        // Too small: the dialog has the reason (and Export is disabled for it).
        d.fit_custom_mb = 0.2;
        assert!(d.fit_plans(&p, None)[0].is_err());
        // Audio only has no limit.
        d.audio_only = true;
        assert_eq!(d.settings(&p, None, "x").size_limit, None);
    }

    #[test]
    fn the_limit_applies_to_each_output_of_a_dual_export() {
        let p = minute_project();
        let mut d = dual_dialog();
        d.fit_size = true;
        d.fit_choice = "25".into();
        let jobs = d.jobs(&p, None, "x");
        assert_eq!(jobs.len(), 2);
        assert!(jobs.iter().all(|j| j.size_limit == Some(25_000_000)));
        let plans = d.fit_plans(&p, None);
        assert_eq!(plans.len(), 2);
        assert!(plans.iter().all(|p| p.as_ref().is_ok_and(|p| p.estimated_bytes <= 25_000_000)));
    }

    #[test]
    fn the_size_limit_choice_survives_prefs_and_old_files_have_it_off() {
        let mut d = ExportDialog::default();
        d.fit_size = true;
        d.fit_choice = size_fit::CUSTOM_ID.into();
        d.fit_custom_mb = 7.5;
        let prefs = d.prefs();
        let text = toml::to_string(&prefs).unwrap();
        let back = ExportDialog::from_prefs(&toml::from_str(&text).unwrap());
        assert!(back.fit_size && back.fit_choice == size_fit::CUSTOM_ID && back.fit_custom_mb == 7.5);
        assert_eq!(back.prefs(), prefs);
        for preset in size_fit::SIZE_PRESETS {
            d.fit_choice = preset.id.into();
            assert_eq!(ExportDialog::from_prefs(&d.prefs()).fit_choice, preset.id);
        }
        let old = ExportDialog::from_prefs(&toml::from_str("path = \"/tmp/x.mp4\"").unwrap());
        assert!(!old.fit_size && old.fit_choice == size_fit::SIZE_PRESETS[0].id);
        // A preset that left the list falls back to the first one.
        let gone =
            ExportDialog::from_prefs(&toml::from_str("size_limit = true\nsize_limit_choice = \"discord-8\"").unwrap());
        assert!(gone.fit_size && gone.fit_choice == size_fit::SIZE_PRESETS[0].id);
    }
}

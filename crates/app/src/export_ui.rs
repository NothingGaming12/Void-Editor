//! The export dialog and export progress.
//!
//! Two layouts over one set of settings: **Simple** (quality named by file
//! size, no numbers) and **Advanced** (codec, rate mode, bitrate, container,
//! audio codec). Output size and frame rate are plain dropdowns, with "Match
//! project" as the default. The same dialog exports a video or only its mixed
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

/// Frame rates offered besides "Match project".
pub const FRAME_RATES: &[i64] = &[24, 25, 30, 50, 60, 120];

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
    software_fallback: bool,
    /// Waiting for "replace existing file?" confirmation.
    confirm_replace: bool,
    pub job: Option<ExportJob>,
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
            software_fallback: true,
            confirm_replace: false,
            job: None,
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
            codec: match self.codec {
                Codec::H264 => "h264",
                Codec::Hevc => "hevc",
            }
            .into(),
            bitrate_mbps: self.bitrate,
            use_marks: self.use_marks,
            separate_audio: self.separate,
            crop: self.crop,
            crop_offset: self.offset,
            software_fallback: self.software_fallback,
            simple: self.simple,
            quality: self.quality.key().into(),
            resolution: self.size.map_or("match".into(), |(w, h)| format!("{w}x{h}")),
            fps: self.fps.map_or("match".into(), |f| f.to_string()),
            rate_mode: if self.rate_mode == RateMode::Cbr { "cbr" } else { "vbr" }.into(),
            container: self.container.ext().into(),
            audio_codec: self.audio_codec.key().into(),
            audio_kbps: self.audio_kbps,
            audio_only: self.audio_only,
            audio_format: self.audio_format.key().into(),
            chapters: self.chapters,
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
        self.fps = p.fps.parse().ok().or(legacy.map(|(_, fps)| fps)).filter(|f| *f > 0);
        self.codec = if p.codec == "hevc" { Codec::Hevc } else { Codec::H264 };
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
    }

    /// File extension for what is being exported.
    fn ext(&self) -> &'static str {
        if self.audio_only { self.audio_format.ext() } else { self.container.ext() }
    }

    /// The file name without extension; `default_name` (the project's name)
    /// when the field is empty. A typed or pasted media extension is dropped.
    fn stem(&self, default_name: &str) -> String {
        let typed = base_name(&self.name);
        if typed.is_empty() { base_name(default_name) } else { typed }.to_string()
    }

    /// Full output path.
    pub fn path(&self, default_name: &str) -> PathBuf {
        PathBuf::from(self.folder.trim()).join(format!("{}.{}", self.stem(default_name), self.ext()))
    }

    /// Why the output can't be written, if it can't.
    fn path_problem(&self, default_name: &str) -> Option<&'static str> {
        if self.folder.trim().is_empty() || !Path::new(self.folder.trim()).is_dir() {
            Some("The folder doesn't exist.")
        } else if self.stem(default_name).contains(['/', '\\', '\0']) {
            Some("The file name can't contain slashes.")
        } else {
            None
        }
    }

    /// Output size, frame rate and the bitrate that goes with them.
    fn output(&self, project: &void_core::Project) -> Preset {
        let project_fps = (project.frame_rate.num as f64 / project.frame_rate.den.max(1) as f64).round() as i64;
        let (w, h) = self.size.unwrap_or((project.width, project.height));
        Preset::matching(w, h, self.fps.unwrap_or(project_fps))
    }

    /// Video bitrate in Mbit/s as it will be encoded.
    fn mbps(&self, preset: &Preset) -> f32 {
        // Simple mode always encodes H.264.
        let codec = if self.simple { Codec::H264 } else { self.codec };
        let default = preset.default_kbps(codec) as f32 / 1000.0;
        if self.simple { default * self.quality.video_scale() as f32 } else { self.bitrate.unwrap_or(default) }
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
            software_fallback: self.software_fallback,
            force_software: false,
            rate_mode,
            audio_format,
            audio_kbps,
            audio_only: self.audio_only,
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

/// One-line progress for the transport bar while the dialog is closed.
pub fn status_line(app: &EditorApp) -> Option<String> {
    let job = app.export.job.as_ref()?;
    let p = job.progress.lock();
    match &p.phase {
        Phase::Done | Phase::Cancelled | Phase::Failed(_) => None,
        _ => Some(format!(
            "Exporting {:.0}%{}",
            p.fraction() * 100.0,
            p.eta().map(|e| format!(" · {}", fmt_eta(e))).unwrap_or_default()
        )),
    }
}

fn fmt_eta(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02} left", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02} left", s / 60, s % 60)
    }
}

pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.export.open {
        return;
    }
    let r = app.theme.roles.clone();
    let mut open = true;
    let project = app.player.project().clone();
    let marks = project.marked_range();
    let offline_count = app.offline.len();
    let default_name = if app.session.path.is_some() { app.session.name() } else { "export".to_string() };
    let mut start_now = false;
    let theme = app.theme.clone();
    crate::widgets::dialog_window("Export", 460.0).open(&mut open).show(ctx, |ui| {
        let d = &mut app.export;
        let dialogs = &app.dialogs;
        let busy = d.busy();
        crate::widgets::dialog_spacing(ui);
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal(|ui| {
                let was_simple = d.simple;
                crate::widgets::segmented(ui, &theme, &mut d.simple, &[(true, "Simple"), (false, "Advanced")]);
                if was_simple && !d.simple && d.bitrate.is_none() {
                    // Advanced starts from what Simple was about to use.
                    d.bitrate = Some((d.mbps(&d.output(&project)) * 4.0).round() / 4.0);
                }
            });
            ui.add_space(4.0);
            egui::Grid::new("export-form").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                let label = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).color(r.text_hint));

                label(ui, "Folder");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.folder).desired_width(270.0));
                    if ui.button("Browse…").clicked() {
                        let current = PathBuf::from(d.folder.trim());
                        dialogs.show(crate::file_dialog::Purpose::ExportFolder, move || {
                            crate::file_dialog::pick_folder("Export to", Some(&current)).into_iter().collect()
                        });
                    }
                });
                ui.end_row();

                label(ui, "File name");
                ui.horizontal(|ui| {
                    if d.name.trim().is_empty() {
                        d.name = default_name.clone();
                    }
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut d.name).desired_width(270.0).hint_text(default_name.clone()),
                    );
                    if edit.changed() {
                        // The format supplies the extension; never keep a typed one.
                        d.name = base_name(&d.name).to_string();
                    }
                    ui.label(RichText::new(format!(".{}", d.ext())).monospace().color(r.text_hint));
                });
                ui.end_row();

                label(ui, "Export");
                ui.horizontal(|ui| {
                    crate::widgets::segmented(ui, &theme, &mut d.audio_only, &[(false, "Video"), (true, "Audio only")]);
                });
                ui.end_row();

                if d.audio_only {
                    audio_only_rows(d, ui, &r);
                } else {
                    video_rows(d, ui, &r, &project);
                }

                label(ui, "Range");
                let has_marks = marks.is_some();
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(has_marks, |ui| {
                            ui.radio(d.use_marks && has_marks, "In to out").clicked().then(|| d.use_marks = true)
                        })
                        .response
                        .on_disabled_hover_text(
                            "Set in and out marks on the timeline (I and O) to export just that part.",
                        );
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
                    label(ui, "Chapters");
                    ui.checkbox(&mut d.chapters, "Also write the markers as YouTube chapters (.txt)").on_hover_text(
                        "A text file next to the export, named like it, with one `0:00 Name` line per marker.",
                    );
                    ui.end_row();
                }
            });
        });
        ui.separator();

        let (bytes, seconds) = d.estimate(&project, marks);
        let detail = if d.audio_only {
            String::new()
        } else {
            let p = d.output(&project);
            format!(" · {}×{} @ {} fps", p.width, p.height, p.fps)
        };
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("About {}", fmt_size(bytes)))
                    .font(crate::style::semibold(crate::style::TEXT_BODY))
                    .color(r.text),
            );
            ui.label(RichText::new(format!("· {}{detail}", fmt_len(seconds))).color(r.text_hint));
        })
        .response
        .on_hover_text("Estimated from the bitrate and the length. Variable bitrate often comes out a little smaller.");
        ui.add_space(4.0);

        if let Some(job) = &d.job {
            let p = job.progress.lock().clone();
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
                phase => {
                    let text = match phase {
                        Phase::Preparing => match p.reversing {
                            Some(f) => format!("Rendering reversed clips… {:.0}%", f * 100.0),
                            None => "Preparing…".to_string(),
                        },
                        Phase::Audio => "Mixing audio…".to_string(),
                        Phase::Finishing => "Finishing file…".to_string(),
                        _ => format!(
                            "{}/{} frames · {:.0} fps{} · {}",
                            p.frames_done,
                            p.frames_total,
                            p.fps(),
                            p.eta().map(|e| format!(" · {}", fmt_eta(e))).unwrap_or_default(),
                            p.encoder
                        ),
                    };
                    ui.add(egui::ProgressBar::new(p.fraction()).show_percentage().fill(r.accent));
                    ui.label(RichText::new(text).size(crate::style::TEXT_SMALL).color(r.text_hint));
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
            }
        }

        // Buttons at the right (added right to left); notes fill the left.
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            if busy {
                if ui.button("Cancel export").clicked()
                    && let Some(j) = &d.job
                {
                    j.cancel();
                }
                return;
            }
            if d.confirm_replace {
                if crate::widgets::danger_button(ui, &theme, "Replace").clicked() {
                    d.confirm_replace = false;
                    start_now = true;
                }
                if ui.button("Keep it").clicked() {
                    d.confirm_replace = false;
                }
                ui.label(RichText::new("File exists. Replace it?").color(r.warning));
                return;
            }
            let problem = d.path_problem(&default_name);
            let ready = problem.is_none() && project.duration() > void_core::Time::ZERO && offline_count == 0;
            let export = ui.add_enabled_ui(ready, |ui| crate::widgets::primary_button(ui, &theme, "Export")).inner;
            if export.clicked() {
                if d.path(&default_name).exists() {
                    d.confirm_replace = true;
                } else {
                    start_now = true;
                }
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
    if start_now {
        start(&mut app.export, project.clone(), marks, &default_name, ctx);
        app.remember_export_settings();
    }
    if !open {
        app.export.open = false; // export keeps running; progress shows in the transport bar
        app.remember_export_settings();
    }
}

/// Rows of the form for a video export.
fn video_rows(d: &mut ExportDialog, ui: &mut egui::Ui, r: &crate::theme::Roles, project: &void_core::Project) {
    let label = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).color(r.text_hint));
    if d.simple {
        label(ui, "Quality");
        egui::ComboBox::from_id_salt("quality").selected_text(d.quality.label()).width(200.0).show_ui(ui, |ui| {
            for q in Quality::ALL {
                ui.selectable_value(&mut d.quality, q, q.label()).on_hover_text(q.hint());
            }
        });
        ui.end_row();
    } else {
        label(ui, "Container");
        egui::ComboBox::from_id_salt("container").selected_text(d.container.label()).show_ui(ui, |ui| {
            for c in Container::ALL {
                ui.selectable_value(&mut d.container, c, c.label());
            }
        });
        ui.end_row();

        label(ui, "Video codec");
        let before = d.codec;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut d.codec, Codec::H264, "H.264");
            ui.selectable_value(&mut d.codec, Codec::Hevc, "HEVC");
        });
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
            ui.selectable_value(&mut d.rate_mode, RateMode::Vbr, "Variable")
                .on_hover_text("Average bitrate; busy scenes may use up to 1.25× (recommended)");
            ui.selectable_value(&mut d.rate_mode, RateMode::Cbr, "Constant")
                .on_hover_text("The same bitrate throughout; bigger for simple scenes");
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
            egui::ComboBox::from_id_salt("audio-codec").selected_text(d.audio_codec.label()).show_ui(ui, |ui| {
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
        ui.checkbox(&mut d.separate, "Keep tracks separate (one stream per track)");
        ui.end_row();

        label(ui, "Encoder");
        ui.checkbox(&mut d.software_fallback, "Fall back to x264/x265 if VAAPI isn't available");
        ui.end_row();
    }

    let (tw, th) = (project.width as f32, project.height as f32);
    let p = d.output(project);
    if ((tw / th) - (p.width as f32 / p.height as f32)).abs() > 0.01 {
        label(ui, "Framing");
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.radio_value(&mut d.crop, true, "Crop to fill");
                ui.radio_value(&mut d.crop, false, "Fit (black bars)");
            });
            if d.crop {
                ui.add(egui::Slider::new(&mut d.offset, -1.0..=1.0).text("left to right"));
            }
        });
        ui.end_row();
    }
}

/// Resolution and frame rate dropdowns.
fn size_rows(d: &mut ExportDialog, ui: &mut egui::Ui, r: &crate::theme::Roles, project: &void_core::Project) {
    let label = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).color(r.text_hint));
    let before = (d.size, d.fps);
    label(ui, "Resolution");
    let match_label = format!("Match project ({}×{})", project.width, project.height);
    let current = match d.size {
        None => match_label.clone(),
        Some((w, h)) => SIZES.iter().find(|s| (s.1, s.2) == (w, h)).map_or(format!("{w}×{h}"), |s| s.0.to_string()),
    };
    egui::ComboBox::from_id_salt("resolution").selected_text(current).width(240.0).show_ui(ui, |ui| {
        ui.selectable_value(&mut d.size, None, match_label);
        for (name, w, h) in SIZES {
            ui.selectable_value(&mut d.size, Some((*w, *h)), *name);
        }
    });
    ui.end_row();

    label(ui, "Frame rate");
    let project_fps = (project.frame_rate.num as f64 / project.frame_rate.den.max(1) as f64).round() as i64;
    let match_label = format!("Match project ({project_fps} fps)");
    let current = d.fps.map_or(match_label.clone(), |f| format!("{f} fps"));
    egui::ComboBox::from_id_salt("fps").selected_text(current).width(240.0).show_ui(ui, |ui| {
        ui.selectable_value(&mut d.fps, None, match_label);
        for f in FRAME_RATES {
            ui.selectable_value(&mut d.fps, Some(*f), format!("{f} fps"));
        }
    });
    ui.end_row();
    if (d.size, d.fps) != before {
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

/// Rows of the form for an audio-only export.
fn audio_only_rows(d: &mut ExportDialog, ui: &mut egui::Ui, r: &crate::theme::Roles) {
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
    egui::ComboBox::from_id_salt("audio-format").selected_text(named(d.audio_format)).width(260.0).show_ui(ui, |ui| {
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
    if d.simple {
        label(ui, "Quality");
        egui::ComboBox::from_id_salt("quality").selected_text(d.quality.label()).width(200.0).show_ui(ui, |ui| {
            for q in Quality::ALL {
                ui.selectable_value(&mut d.quality, q, q.label());
            }
        });
    } else {
        label(ui, "Bitrate");
        ui.horizontal(|ui| audio_bitrate(d, ui, d.audio_format));
    }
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

/// Write the chapters next to `output` (same name, `.txt`). A failure is
/// logged, not fatal: the export itself matters more.
fn write_chapters(output: &Path, project: &void_core::Project, marks: Option<(void_core::Time, void_core::Time)>) {
    let text = match marks {
        Some((a, b)) => project.chapters_text_in(a, b),
        None => project.chapters_text(),
    };
    let path = output.with_extension("txt");
    if let Err(e) = std::fs::write(&path, text) {
        log::warn!("couldn't write chapters to {}: {e}", path.display());
    }
}

fn start(
    d: &mut ExportDialog,
    project: Arc<void_core::Project>,
    marks: Option<(void_core::Time, void_core::Time)>,
    default_name: &str,
    ctx: &egui::Context,
) {
    let settings = d.settings(&project, marks, default_name);
    if d.chapters && !project.markers.is_empty() {
        write_chapters(&settings.path, &project, marks.filter(|_| d.use_marks));
    }
    let ctx = ctx.clone();
    d.job = Some(export::start_export(project, settings, move || ctx.request_repaint()));
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // tests tweak one field of a default dialog
mod tests {
    use super::*;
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
        assert_eq!(d.path_problem(""), None);
        d.name = "a/b".into();
        assert!(d.path_problem("").is_some());
        d.name = "ok".into();
        d.set_folder(&dir.join("void-no-such-folder-xyz"));
        assert!(d.path_problem("").is_some());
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
            void_core::text::TextClip { text: "hi".into(), style: Default::default(), caption_set: 0 },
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
    fn sizes_are_even() {
        for (_, w, h) in SIZES {
            assert!(w % 2 == 0 && h % 2 == 0, "{w}x{h}: NV12 needs even sizes");
        }
    }
}

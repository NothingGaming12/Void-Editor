//! The export dialog and export progress.

use crate::app::EditorApp;
use egui::RichText;
use std::path::PathBuf;
use std::sync::Arc;
use void_engine::export::{self, Codec, ExportJob, ExportSettings, Framing, Phase, Preset};

pub struct ExportDialog {
    pub open: bool,
    path: String,
    /// 0 = match the project; `i` = `Preset::ALL[i - 1]`.
    preset: usize,
    /// The project's own size and rate (refreshed from the project).
    project_preset: Preset,
    codec: Codec,
    /// Mbit/s; `None` = the preset's default for the codec.
    bitrate: Option<f32>,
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
        let dir = dirs::video_dir().or_else(dirs::home_dir).unwrap_or_default();
        Self {
            open: false,
            path: dir.join("export.mp4").display().to_string(),
            preset: 0,
            project_preset: Preset::matching(1920, 1080, 60),
            codec: Codec::H264,
            bitrate: None,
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

impl ExportDialog {
    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.finished())
    }

    /// The output path chosen with Browse….
    pub fn set_path(&mut self, path: &std::path::Path) {
        self.path = path.display().to_string();
    }

    /// Settings to store in the project file.
    pub fn prefs(&self) -> void_core::file::ExportPrefs {
        void_core::file::ExportPrefs {
            path: self.path.clone(),
            preset: self.preset().name.to_string(),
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
        }
    }

    /// Restore settings from a project file (unknown values keep the current ones).
    pub fn apply_prefs(&mut self, p: &void_core::file::ExportPrefs) {
        if !p.path.is_empty() {
            self.path = p.path.clone();
        }
        if p.preset == Preset::MATCH_PROJECT {
            self.preset = 0;
        } else if let Some(i) = Preset::ALL.iter().position(|x| x.name == p.preset) {
            self.preset = i + 1;
        }
        self.codec = if p.codec == "hevc" { Codec::Hevc } else { Codec::H264 };
        self.bitrate = p.bitrate_mbps;
        self.use_marks = p.use_marks;
        self.separate = p.separate_audio;
        self.crop = p.crop;
        self.offset = p.crop_offset.clamp(-1.0, 1.0);
        self.software_fallback = p.software_fallback;
    }

    fn preset(&self) -> Preset {
        match self.preset {
            0 => self.project_preset,
            i => Preset::ALL[i - 1],
        }
    }

    /// Follow the project's resolution and frame rate for "Match project".
    fn refresh(&mut self, project: &void_core::Project) {
        let fps = (project.frame_rate.num as f64 / project.frame_rate.den.max(1) as f64).round() as i64;
        let p = Preset::matching(project.width, project.height, fps);
        if p != self.project_preset {
            self.project_preset = p;
            if self.preset == 0 {
                self.bitrate = None;
            }
        }
    }

    fn mbps(&self) -> f32 {
        self.bitrate.unwrap_or(self.preset().default_kbps(self.codec) as f32 / 1000.0)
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
    app.export.refresh(&project);
    let marks = project.marked_range();
    let offline_count = app.offline.len();
    egui::Window::new("Export").open(&mut open).collapsible(false).resizable(false).default_width(420.0).show(
        ctx,
        |ui| {
            let d = &mut app.export;
            let dialogs = &app.dialogs;
            let busy = d.busy();
            ui.add_enabled_ui(!busy, |ui| {
                egui::Grid::new("export-form").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    ui.label(RichText::new("File").color(r.text_hint));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut d.path).desired_width(290.0));
                        if ui.button("Browse…").clicked() {
                            let current = PathBuf::from(&d.path);
                            dialogs.show(crate::file_dialog::Purpose::ExportPath, move || {
                                crate::file_dialog::save_file("Export to", &current).into_iter().collect()
                            });
                        }
                    });
                    ui.end_row();

                    ui.label(RichText::new("Preset").color(r.text_hint));
                    let before = (d.preset, d.codec);
                    let label = |p: &Preset| {
                        if p.name == Preset::MATCH_PROJECT {
                            format!("Match project ({}×{} @ {} fps)", p.width, p.height, p.fps)
                        } else {
                            p.name.to_string()
                        }
                    };
                    egui::ComboBox::from_id_salt("preset").selected_text(label(&d.preset())).show_ui(ui, |ui| {
                        ui.selectable_value(&mut d.preset, 0, label(&d.project_preset));
                        for (i, p) in Preset::ALL.iter().enumerate() {
                            ui.selectable_value(&mut d.preset, i + 1, p.name);
                        }
                    });
                    ui.end_row();

                    ui.label(RichText::new("Codec").color(r.text_hint));
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut d.codec, Codec::H264, "H.264");
                        ui.selectable_value(&mut d.codec, Codec::Hevc, "HEVC");
                    });
                    ui.end_row();
                    if (d.preset, d.codec) != before {
                        d.bitrate = None; // back to the preset's default
                    }

                    ui.label(RichText::new("Bitrate").color(r.text_hint));
                    let mut mbps = d.mbps();
                    if ui
                        .add(egui::DragValue::new(&mut mbps).range(2.0..=200.0).speed(0.25).suffix(" Mbit/s"))
                        .changed()
                    {
                        d.bitrate = Some(mbps);
                    }
                    ui.end_row();

                    ui.label(RichText::new("Range").color(r.text_hint));
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(marks.is_some(), |ui| {
                            ui.radio_value(&mut d.use_marks, true, "In → out");
                        });
                        ui.radio_value(&mut d.use_marks, false, "Whole timeline");
                    });
                    ui.end_row();

                    let (tw, th) = (project.width as f32, project.height as f32);
                    let p = d.preset();
                    if ((tw / th) - (p.width as f32 / p.height as f32)).abs() > 0.01 {
                        ui.label(RichText::new("Framing").color(r.text_hint));
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut d.crop, true, "Crop to fill");
                                ui.radio_value(&mut d.crop, false, "Fit (black bars)");
                            });
                            if d.crop {
                                ui.add(egui::Slider::new(&mut d.offset, -1.0..=1.0).text("left ← → right"));
                            }
                        });
                        ui.end_row();
                    }

                    ui.label(RichText::new("Audio").color(r.text_hint));
                    ui.checkbox(&mut d.separate, "Keep audio tracks separate (one stream per track)");
                    ui.end_row();

                    ui.label("");
                    ui.checkbox(&mut d.software_fallback, "Fall back to x264/x265 if VAAPI isn't available");
                    ui.end_row();
                });
            });
            ui.separator();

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
                            egui::Label::new(RichText::new(e).monospace().size(11.0).color(r.text)).selectable(true),
                        );
                    }
                    phase => {
                        let text = match phase {
                            Phase::Preparing => "Preparing…".to_string(),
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
                        ui.label(RichText::new(text).size(11.5).color(r.text_hint));
                        ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    }
                }
            }

            ui.horizontal(|ui| {
                if busy {
                    if ui.button("Cancel export").clicked()
                        && let Some(j) = &d.job
                    {
                        j.cancel();
                    }
                    return;
                }
                if d.confirm_replace {
                    ui.label(RichText::new("File exists. Replace it?").color(r.warning));
                    if ui.button("Replace").clicked() {
                        d.confirm_replace = false;
                        start(d, project.clone(), marks, ctx);
                    }
                    if ui.button("Keep it").clicked() {
                        d.confirm_replace = false;
                    }
                    return;
                }
                // Never export with clips silently missing.
                let offline = offline_count;
                if offline > 0 {
                    ui.label(
                        RichText::new(format!("{offline} media file(s) offline: relink them before exporting."))
                            .color(r.danger),
                    );
                }
                let ready = !d.path.trim().is_empty() && project.duration() > void_core::Time::ZERO && offline == 0;
                if ui.add_enabled(ready, egui::Button::new(RichText::new("Export").strong())).clicked() {
                    if PathBuf::from(d.path.trim()).exists() {
                        d.confirm_replace = true;
                    } else {
                        start(d, project.clone(), marks, ctx);
                    }
                }
            });
        },
    );
    if !open {
        app.export.open = false; // export keeps running; progress shows in the transport bar
    }
}

/// `--bench-export PATH`: start an export with the dialog's defaults (whole
/// timeline) without showing the dialog.
pub fn start_bench(d: &mut ExportDialog, project: Arc<void_core::Project>, path: PathBuf, ctx: &egui::Context) {
    d.path = path.display().to_string();
    d.use_marks = false;
    d.refresh(&project);
    let _ = std::fs::remove_file(&path);
    start(d, project, None, ctx);
}

fn start(
    d: &mut ExportDialog,
    project: Arc<void_core::Project>,
    marks: Option<(void_core::Time, void_core::Time)>,
    ctx: &egui::Context,
) {
    let preset = d.preset();
    let settings = ExportSettings {
        path: PathBuf::from(d.path.trim()),
        preset,
        codec: d.codec,
        bitrate_kbps: (d.mbps() * 1000.0) as u32,
        range: if d.use_marks { marks } else { None },
        separate_audio: d.separate,
        framing: if d.crop { Framing::Crop { offset: d.offset } } else { Framing::Fit },
        software_fallback: d.software_fallback,
        force_software: false,
    };
    let ctx = ctx.clone();
    d.job = Some(export::start_export(project, settings, move || ctx.request_repaint()));
}

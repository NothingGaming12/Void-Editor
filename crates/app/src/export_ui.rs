//! The export dialog and export progress.

use crate::app::EditorApp;
use egui::RichText;
use std::path::PathBuf;
use std::sync::Arc;
use void_engine::export::{self, Codec, ExportJob, ExportSettings, Framing, Phase, Preset};

pub struct ExportDialog {
    pub open: bool,
    path: String,
    preset: usize,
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
    /// The window was asked to close while exporting.
    confirm_quit: bool,
    quit_confirmed: bool,
    pub job: Option<ExportJob>,
}

impl Default for ExportDialog {
    fn default() -> Self {
        let dir = dirs::video_dir().or_else(dirs::home_dir).unwrap_or_default();
        Self {
            open: false,
            path: dir.join("export.mp4").display().to_string(),
            preset: 0,
            codec: Codec::H264,
            bitrate: None,
            use_marks: true,
            separate: false,
            crop: true,
            offset: 0.0,
            software_fallback: true,
            confirm_replace: false,
            confirm_quit: false,
            quit_confirmed: false,
            job: None,
        }
    }
}

impl ExportDialog {
    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.finished())
    }

    fn preset(&self) -> Preset {
        Preset::ALL[self.preset]
    }

    fn mbps(&self) -> f32 {
        self.bitrate.unwrap_or(self.preset().default_kbps(self.codec) as f32 / 1000.0)
    }
}

/// Closing the window during an export asks first; quitting cancels it (and
/// `on_exit` waits for the partial file to be removed).
pub fn guard_close(app: &mut EditorApp, ctx: &egui::Context) {
    let d = &mut app.export;
    if ctx.input(|i| i.viewport().close_requested()) && d.busy() && !d.quit_confirmed {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        d.confirm_quit = true;
    }
    if !d.confirm_quit {
        return;
    }
    if !d.busy() {
        d.confirm_quit = false;
        return;
    }
    let r = &app.theme.roles;
    egui::Modal::new(egui::Id::unique("export-quit")).show(ctx, |ui| {
        ui.label(RichText::new("An export is still running.").strong());
        ui.label(RichText::new("Quitting cancels it and deletes the unfinished file.").color(r.text_hint));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Keep exporting").clicked() {
                d.confirm_quit = false;
            }
            if ui.button(RichText::new("Cancel export and quit").color(r.danger)).clicked() {
                d.quit_confirmed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    });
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
    egui::Window::new("Export").open(&mut open).collapsible(false).resizable(false).default_width(420.0).show(
        ctx,
        |ui| {
            let d = &mut app.export;
            let busy = d.busy();
            ui.add_enabled_ui(!busy, |ui| {
                egui::Grid::new("export-form").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    ui.label(RichText::new("File").color(r.text_hint));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut d.path).desired_width(290.0));
                        if ui.button("Browse…").clicked()
                            && let Some(p) = crate::file_dialog::save_file("Export to", std::path::Path::new(&d.path))
                        {
                            d.path = p.display().to_string();
                        }
                    });
                    ui.end_row();

                    ui.label(RichText::new("Preset").color(r.text_hint));
                    let before = (d.preset, d.codec);
                    egui::ComboBox::from_id_salt("preset").selected_text(d.preset().name).show_ui(ui, |ui| {
                        for (i, p) in Preset::ALL.iter().enumerate() {
                            ui.selectable_value(&mut d.preset, i, p.name);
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
                let ready = !d.path.trim().is_empty() && project.duration() > void_core::Time::ZERO;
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

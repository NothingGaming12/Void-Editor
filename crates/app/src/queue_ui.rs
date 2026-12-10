//! The render queue window: one row per job with its progress, ETA and status,
//! and Cancel / Retry / Remove / Open folder. It is a plain window that opens
//! from the status bar chip or the View menu and never opens by itself, except
//! to ask what to do with the jobs a previous session left unfinished.
//!
//! The queue itself is [`void_engine::queue::RenderQueue`].

use egui::{RichText, Vec2};
use void_engine::queue::{JobId, JobStatus};

/// What a row's buttons asked for.
enum Act {
    Cancel(JobId),
    Retry(JobId),
    Remove(JobId),
    Open(JobId),
}

/// "1:05" / "1:02:03".
fn clock(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Show the window while `app.export.show_queue` is on.
pub fn show(
    export: &mut crate::state::Exports,
    opener: &crate::opener::Opener,
    theme: &std::sync::Arc<crate::theme::Theme>,
    status: &mut Option<String>,
    ctx: &egui::Context,
) {
    if !export.show_queue {
        return;
    }
    let theme = theme.clone();
    let r = &theme.roles;
    let mut open = true;
    let mut acts: Vec<Act> = vec![];
    let (mut resume, mut discard, mut clear) = (false, false, false);
    let held = export.queue.held();
    let waiting = export.queue.waiting();
    egui::Window::new("Render queue")
        .title_bar(false)
        .default_size(Vec2::new(560.0, 320.0))
        .default_pos(egui::pos2(ctx.content_rect().center().x - 280.0, 90.0))
        .resizable(true)
        .collapsible(false)
        .show(ctx, |ui| {
            crate::widgets::window_title(ui, "Render queue", &mut open);
            if held {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("{waiting} export(s) from the last session weren't finished."))
                            .color(r.warning),
                    );
                    if crate::widgets::primary_button(ui, &theme, "Resume").clicked() {
                        resume = true;
                    }
                    if crate::widgets::button(ui, "Discard").clicked() {
                        discard = true;
                    }
                });
                ui.separator();
            }
            if export.queue.is_empty() {
                crate::widgets::hint(
                    ui,
                    &theme,
                    "No exports queued. Use Add to queue in the Export dialog; jobs run one at a time in the background.",
                );
                return;
            }
            egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(ui.available_height() - 30.0).show(
                ui,
                |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    // Added jobs fade in; removed ones close their gap smoothly.
                    let list = egui::Id::unique("queue-list");
                    let continuing = crate::design::motion::list_begin(ui.ctx(), list);
                    let origin = ui.cursor().top();
                    for job in export.queue.jobs() {
                        crate::design::motion::list_item(ui, list.with(job.id), origin, continuing, |ui| {
                            egui::Frame::new()
                                .fill(r.field)
                                .corner_radius(crate::style::RADIUS_SMALL)
                                .inner_margin(egui::Margin::symmetric(8, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    row(ui, &theme, job, &mut acts);
                                });
                        });
                    }
                },
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if crate::widgets::add_button_enabled(ui, export.queue.jobs().iter().any(|j| j.status.finished()), egui::Button::new("Clear finished")).clicked() {
                    clear = true;
                }
            });
        });
    if !open {
        export.show_queue = false;
    }
    if resume {
        export.queue.resume();
    }
    if discard {
        export.queue.discard_waiting();
    }
    if clear {
        export.queue.clear_finished();
    }
    for a in acts {
        match a {
            Act::Cancel(id) => export.queue.cancel(id),
            Act::Retry(id) => {
                if !export.queue.retry(id) {
                    *status = Some("That job can't be retried: its snapshot is gone".into());
                }
            }
            Act::Remove(id) => export.queue.remove(id),
            Act::Open(id) => {
                if let Some(dir) = export.queue.job(id).and_then(|j| j.settings.path.parent().map(|p| p.to_path_buf()))
                {
                    opener.open_folder(&dir);
                }
            }
        }
    }
    if export.queue.running() {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
}

/// One job.
fn row(ui: &mut egui::Ui, theme: &crate::theme::Theme, job: &void_engine::queue::QueueJob, acts: &mut Vec<Act>) {
    let r = &theme.roles;
    let small = |text: String, color| RichText::new(text).size(crate::style::TEXT_SMALL).color(color);
    let s = &job.settings;
    ui.horizontal(|ui| {
        let (color, status) = match &job.status {
            JobStatus::Queued => (r.text_disabled, "Waiting".to_string()),
            JobStatus::Running => (r.proxy_building, "Exporting".to_string()),
            JobStatus::Done => (r.proxy_ready, "Done".to_string()),
            JobStatus::Failed(_) => (r.danger, "Failed".to_string()),
            JobStatus::Cancelled => (r.text_hint, "Cancelled".to_string()),
        };
        crate::widgets::status_dot(ui, color, "");
        ui.label(RichText::new(job.file_name()).font(crate::style::semibold(crate::style::TEXT_BODY)).color(r.text))
            .on_hover_text(s.path.display().to_string());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if matches!(job.status, JobStatus::Queued | JobStatus::Running)
                && crate::widgets::button(ui, "Cancel").clicked()
            {
                acts.push(Act::Cancel(job.id));
            }
            if matches!(job.status, JobStatus::Failed(_) | JobStatus::Cancelled)
                && crate::widgets::button(ui, "Retry").clicked()
            {
                acts.push(Act::Retry(job.id));
            }
            if job.status != JobStatus::Running && crate::widgets::button(ui, "Remove").clicked() {
                acts.push(Act::Remove(job.id));
            }
            if crate::widgets::button(ui, "Open folder").clicked() {
                acts.push(Act::Open(job.id));
            }
            ui.label(small(status, color));
        });
    });
    let detail = if s.audio_only {
        format!("{} · audio only", job.project_name)
    } else {
        format!(
            "{} · {}×{} @ {} fps · {}",
            job.project_name,
            s.preset.width,
            s.preset.height,
            s.preset.rate_label(),
            s.codec.label()
        )
    };
    ui.label(small(detail, r.text_hint));
    if let Some(limit) = s.size_limit.filter(|_| !s.audio_only) {
        // While it runs the engine says what it chose; before, the limit.
        let fit = job.progress.as_ref().and_then(|p| p.lock().fit.clone());
        let text = fit.unwrap_or_else(|| format!("Fits under {}", void_engine::size_fit::fmt_mb(limit)));
        ui.label(small(text, r.text_hint));
    }
    match &job.status {
        JobStatus::Running => {
            ui.add(crate::widgets::progress_bar(ui, theme, job.fraction()).show_percentage());
            if let Some(p) = &job.progress {
                let p = p.lock();
                let line = match p.phase {
                    void_engine::export::Phase::Preparing => match p.reversing {
                        Some(f) => format!("Rendering reversed clips… {:.0}%", f * 100.0),
                        None => "Preparing…".to_string(),
                    },
                    void_engine::export::Phase::Audio => "Mixing audio…".to_string(),
                    void_engine::export::Phase::Finishing => "Finishing file…".to_string(),
                    _ => format!(
                        "{:.0} fps{}",
                        p.fps(),
                        p.eta().map(|e| format!(" · {} left", clock(e))).unwrap_or_default()
                    ),
                };
                ui.label(small(line, r.text_hint));
            }
        }
        JobStatus::Failed(e) => {
            ui.add(
                egui::Label::new(RichText::new(e).monospace().size(crate::style::TEXT_SMALL).color(r.danger))
                    .selectable(true),
            );
        }
        _ => {}
    }
}

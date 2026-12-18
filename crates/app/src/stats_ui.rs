//! The Statistics page (Preferences > Statistics) and the per-frame glue
//! that feeds [`crate::stats::Stats`]: input for the active-time count and
//! finished exports. Local only: counts, durations and dates, never names,
//! paths or content (see `stats/mod.rs`).

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use egui::{Align2, FontId, RichText, Sense, Vec2};
use void_engine::export::{ExportSettings, Phase};
use void_engine::queue::{JobId, JobStatus};

use crate::app::EditorApp;
use crate::stats::model::{self, Data};
use crate::stats::{Event, ExportFacts};
use crate::style;
use crate::theme::Theme;

/// Finished exports already counted, so each one counts once.
#[derive(Default)]
pub struct Counted {
    /// The start time of the export dialog's job last counted.
    dialog: Option<Instant>,
    /// Queue jobs counted (or finished before this run).
    queue: HashSet<JobId>,
    /// The queue's jobs restored from the last session were set aside.
    primed: bool,
}

/// Once per frame: input for active time, finished exports, the flush.
pub fn frame(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.stats.enabled() {
        return;
    }
    let input = ctx.input(|i| {
        i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Key { .. }
                    | egui::Event::Text(_)
                    | egui::Event::PointerButton { .. }
                    | egui::Event::MouseWheel { .. }
                    | egui::Event::PointerMoved(_)
                    | egui::Event::Paste(_)
                    | egui::Event::Zoom(_)
            )
        })
    });
    app.stats.tick(input);
    count_exports(app);
    // Open time keeps adding up while the window is idle.
    ctx.request_repaint_after(std::time::Duration::from_secs(30));
}

/// What an export was, without its name or path.
fn facts(settings: &ExportSettings, frames_total: u64, wall_secs: f64, fallback_secs: f64) -> ExportFacts {
    let format = if settings.audio_only {
        format!("Audio only {}", settings.audio_format.label())
    } else {
        let container = void_engine::queue::container_of(&settings.path).unwrap_or_default();
        format!("{} {}", container.label(), settings.codec.label())
    };
    let rate = settings.preset.rate().as_f64();
    let video_secs = match settings.range {
        Some((a, b)) => (b.as_seconds() - a.as_seconds()).max(0.0),
        None if frames_total > 0 && rate > 0.0 => frames_total as f64 / rate,
        None => fallback_secs,
    };
    let (w, h) = (settings.preset.width as u64, settings.preset.height as u64);
    ExportFacts {
        format,
        video_secs,
        bytes: std::fs::metadata(&settings.path).map_or(0, |m| m.len()),
        wall_secs,
        vertical: !settings.audio_only && h * 9 == w * 16,
    }
}

/// Count the export dialog's job and the queue's jobs as they finish.
fn count_exports(app: &mut EditorApp) {
    let duration = app.project.duration().as_seconds();
    let counted = &mut app.export.counted;
    if !counted.primed {
        counted.primed = true;
        counted.queue.extend(app.export.queue.jobs().iter().filter(|j| j.status.finished()).map(|j| j.id));
    }
    let mut events = Vec::new();
    if let Some(job) = &app.export.dialog.job {
        let p = job.progress.lock();
        if p.phase == Phase::Done && counted.dialog != Some(p.started) {
            counted.dialog = Some(p.started);
            events.push(facts(&job.settings, p.frames_total, p.started.elapsed().as_secs_f64(), duration));
        }
    }
    for j in app.export.queue.jobs() {
        if !j.status.finished() || !counted.queue.insert(j.id) || j.status != JobStatus::Done {
            continue;
        }
        let (frames, wall) =
            j.progress.as_ref().map_or((0, 0.0), |p| (p.lock().frames_total, p.lock().started.elapsed().as_secs_f64()));
        events.push(facts(&j.settings, frames, wall, duration));
    }
    for e in events {
        app.stats.record(Event::Export(e));
    }
}

/// The user chose where to save the exported statistics.
pub fn write_export(app: &mut EditorApp, path: PathBuf) {
    let path = crate::file_dialog::with_extension(path, ("JSON", &["json"]));
    let today = app.stats.today();
    let json = model::to_json(&app.stats.data, today);
    app.status = Some(match void_core::file::write_atomic(&path, json.as_bytes()) {
        Ok(()) => format!("Saved statistics to {}", path.display()),
        Err(e) => format!("Couldn't save statistics: {e}"),
    });
}

fn plural(n: u64, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// One summary card: a small label over a large figure.
fn card(ui: &mut egui::Ui, theme: &Theme, w: f32, label: &str, value: &str) {
    let r = &theme.roles;
    let h = style::TEXT_SMALL + style::TEXT_HEADING + style::S8 * 2.0 + style::S4;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, style::RADIUS, r.raised);
    let inner = rect.shrink(style::S8);
    p.text(inner.left_top(), Align2::LEFT_TOP, label, FontId::proportional(style::TEXT_SMALL), r.text_hint);
    p.text(inner.left_bottom(), Align2::LEFT_BOTTOM, value, style::semibold(style::TEXT_HEADING), r.text);
}

/// Active minutes over the last 30 days, one bar a day; hover for the day.
fn chart(ui: &mut egui::Ui, theme: &Theme, days: &[(i32, u32)]) {
    let r = &theme.roles;
    let w = ui.available_width();
    let h = 96.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, style::RADIUS, r.field);
    let max = days.iter().map(|d| d.1).max().unwrap_or(0).max(1) as f32;
    let n = days.len().max(1) as f32;
    let slot = (rect.width() - style::S8) / n;
    let gap = (slot * 0.2).clamp(1.0, style::S4);
    let base = rect.bottom() - style::S4;
    let top = rect.top() + style::S8;
    let hover = resp.hover_pos().map(|pos| ((pos.x - rect.left() - style::S4) / slot).floor() as isize);
    for (i, &(_, minutes)) in days.iter().enumerate() {
        let x = rect.left() + style::S4 + i as f32 * slot;
        let bar_h = ((base - top) * minutes as f32 / max).max(if minutes > 0 { 2.0 } else { 1.0 });
        let bar =
            egui::Rect::from_min_max(egui::pos2(x + gap / 2.0, base - bar_h), egui::pos2(x + slot - gap / 2.0, base));
        let colour = if hover == Some(i as isize) {
            r.accent_hover
        } else if minutes > 0 {
            r.accent
        } else {
            r.border_subtle
        };
        p.rect_filled(bar, style::RADIUS_SMALL.min(slot / 4.0), colour);
    }
    if let Some(i) = hover.filter(|&i| i >= 0 && (i as usize) < days.len()) {
        let (day, minutes) = days[i as usize];
        resp.on_hover_text_at_pointer(format!(
            "{} ({}): {} active",
            model::date_text(day),
            model::WEEKDAYS[model::weekday(day)],
            model::hours_minutes(minutes as u64 * 60)
        ));
    }
    ui.horizontal(|ui| {
        if let Some(&(first, _)) = days.first() {
            crate::widgets::hint(ui, theme, model::date_text(first));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            crate::widgets::hint(ui, theme, "Today");
        });
    });
}

/// Active time by weekday: one labelled bar per day of the week.
fn weekdays(ui: &mut egui::Ui, theme: &Theme, minutes: [u32; 7]) {
    let r = &theme.roles;
    let label_w = crate::prefs_ui::info_label_w(ui, &model::WEEKDAYS);
    let max = minutes.iter().copied().max().unwrap_or(0).max(1) as f32;
    let values: Vec<String> = minutes.iter().map(|&m| model::hours_minutes(m as u64 * 60)).collect();
    let value_font = style::mono(style::TEXT_SMALL);
    // The value column fits the widest figure, so none is cut short.
    let value_w = values
        .iter()
        .map(|v| ui.painter().layout_no_wrap(v.clone(), value_font.clone(), r.text).size().x)
        .fold(0.0, f32::max);
    let row_h = ui.spacing().interact_size.y;
    for (i, value) in values.iter().enumerate() {
        ui.horizontal(|ui| {
            let (label, _) = ui.allocate_exact_size(Vec2::new(label_w, row_h), Sense::hover());
            ui.painter().text(
                label.left_center(),
                Align2::LEFT_CENTER,
                model::WEEKDAYS[i],
                FontId::proportional(style::TEXT_BODY),
                r.text_hint,
            );
            let w = (ui.available_width() - value_w - ui.spacing().item_spacing.x).max(style::S16);
            let (row, _) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::hover());
            let rect = egui::Rect::from_center_size(row.center(), Vec2::new(w, style::S8));
            let p = ui.painter();
            p.rect_filled(rect, style::RADIUS_SMALL, r.field);
            if minutes[i] > 0 {
                let fill = egui::Rect::from_min_size(
                    rect.min,
                    Vec2::new(rect.width() * minutes[i] as f32 / max, rect.height()),
                );
                p.rect_filled(fill, style::RADIUS_SMALL, r.accent);
            }
            let (cell, _) = ui.allocate_exact_size(Vec2::new(value_w, row_h), Sense::hover());
            ui.painter().text(cell.right_center(), Align2::RIGHT_CENTER, value, value_font.clone(), r.text_secondary);
        });
    }
}

/// Labelled rows under a section title.
fn rows(ui: &mut egui::Ui, theme: &Theme, title: &str, rows: &[(&str, String)]) {
    crate::widgets::section(ui, theme, title);
    let labels: Vec<&str> = rows.iter().map(|r| r.0).collect();
    let w = crate::prefs_ui::info_label_w(ui, &labels);
    for (label, value) in rows {
        crate::prefs_ui::info_row(ui, theme, w, label, value.clone());
    }
}

/// The figures as rows, by section.
fn sections(ui: &mut egui::Ui, theme: &Theme, d: &Data, today: i32) {
    let t = d.totals();
    let l = &d.lifetime;
    let n = |v: u32| v.to_string();
    let first = d.first_used.map_or("Not yet".to_string(), model::date_text);
    crate::screenshot::scroll_here(ui, "stats-rows");
    rows(
        ui,
        theme,
        "Time",
        &[
            ("Time open", model::hours_minutes(t.open_secs)),
            ("Active editing", model::hours_minutes(t.active_minutes as u64 * 60)),
            ("Sessions", n(t.sessions)),
            ("Longest session", model::hours_minutes(l.longest_session_secs)),
            ("First used", first),
            ("Current streak", plural(d.current_streak(today) as u64, "day")),
            ("Best streak", plural(d.best_streak() as u64, "day")),
        ],
    );
    crate::widgets::hint(
        ui,
        theme,
        "A minute counts as active editing when you press a key, click, scroll or move the mouse in the editor \
         during it; after 60 seconds without input the editor counts as idle. A day counts towards a streak when \
         the editor was open for a minute or more that day (local dates).",
    );
    rows(
        ui,
        theme,
        "Editing",
        &[
            ("Cuts", n(t.splits)),
            ("Clips added", n(t.clips_added)),
            ("Clips deleted", n(t.clips_deleted)),
            ("Undos", n(t.undos)),
            ("Redos", n(t.redos)),
            ("Transitions", n(t.transitions)),
            ("Speed changes", n(t.speed_changes)),
            ("Zoom blocks", n(t.zooms)),
            ("Blur blocks", n(t.blurs)),
            ("Text clips", n(t.texts)),
            ("Markers", n(t.markers)),
        ],
    );
    let mut export_rows = vec![
        ("Exports", n(t.exports)),
        ("Time exported", model::hours_minutes(l.exported_secs as u64)),
        (
            "Biggest file",
            if l.biggest_export_bytes > 0 { model::size_text(l.biggest_export_bytes) } else { "None".into() },
        ),
        (
            "Fastest export",
            if l.fastest_export_x > 0.0 { format!("{:.1}x real time", l.fastest_export_x) } else { "None".into() },
        ),
        ("9:16 versions", n(l.vertical_exports)),
    ];
    let formats: Vec<(String, String)> = l.export_formats.iter().map(|(k, v)| (k.clone(), n(*v))).collect();
    export_rows.extend(formats.iter().map(|(k, v)| (k.as_str(), v.clone())));
    rows(ui, theme, "Exports", &export_rows);
    rows(
        ui,
        theme,
        "Projects and media",
        &[
            ("Projects created", n(l.projects_created)),
            ("Projects opened", n(l.projects_opened)),
            ("Media imported", n(l.media_imported)),
            ("Media duration", model::hours_minutes(l.imported_secs as u64)),
            ("Caption runs", n(l.caption_runs)),
            ("Transcribed", model::hours_minutes(l.captioned_secs as u64)),
        ],
    );
}

/// Preferences > Statistics, above the "Track statistics" switch (a footer
/// row below a rule). The tracking-off notice stays at the top.
pub fn page(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme) {
    let r = &theme.roles;
    let today = app.stats.today();
    if !app.stats.enabled() {
        ui.label(
            RichText::new("Tracking is off: nothing new is counted. What was counted before is kept.")
                .size(style::TEXT_SMALL)
                .color(r.warning),
        );
    }
    if let Some(note) = &app.stats.note {
        ui.label(RichText::new(note).size(style::TEXT_SMALL).color(r.warning));
    }
    ui.add_space(style::S8);
    let d = &app.stats.data;
    if d.is_empty() {
        ui.label(RichText::new("No statistics yet").font(style::semibold(style::TEXT_TITLE)).color(r.text));
        ui.label(
            RichText::new("Time, edits and exports add up here as you use the editor.")
                .size(style::TEXT_SMALL)
                .color(r.text_hint),
        );
    } else {
        let t = d.totals();
        let cards = [
            ("Time open", model::hours_minutes(t.open_secs)),
            ("Active editing", model::hours_minutes(t.active_minutes as u64 * 60)),
            ("Exports", t.exports.to_string()),
            ("Projects", (d.lifetime.projects_created + d.lifetime.projects_opened).to_string()),
            ("Current streak", plural(d.current_streak(today) as u64, "day")),
        ];
        // As many cards a row as fit, each at least wide enough for its text.
        let gap = style::S8;
        let min_w = cards
            .iter()
            .map(|(l, v)| {
                let f = |s: &str, font: FontId| ui.painter().layout_no_wrap(s.into(), font, r.text).size().x;
                f(l, FontId::proportional(style::TEXT_SMALL)).max(f(v, style::semibold(style::TEXT_HEADING)))
            })
            .fold(0.0, f32::max)
            + style::S16 * 1.5;
        let avail = ui.available_width();
        let per_row = (((avail + gap) / (min_w + gap)).floor() as usize).clamp(1, cards.len());
        let w = (avail - gap * (per_row as f32 - 1.0)) / per_row as f32;
        for chunk in cards.chunks(per_row) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (label, value) in chunk {
                    card(ui, theme, w, label, value);
                }
            });
            ui.add_space(gap - ui.spacing().item_spacing.y);
        }
        crate::widgets::section(ui, theme, "Last 30 days");
        chart(ui, theme, &d.last_days(today, 30));
        crate::widgets::section(ui, theme, "By weekday");
        weekdays(ui, theme, d.by_weekday());
        sections(ui, theme, d, today);
    }
    ui.add_space(style::S12);
    ui.horizontal_wrapped(|ui| {
        let empty = app.stats.data.is_empty();
        // A newer build's file is shown, never deleted by this one.
        let newer = app.stats.read_only() == Some(&crate::stats::ReadOnly::Newer);
        if crate::widgets::add_button(ui, egui::Button::new("Copy summary")).clicked() {
            crate::opener::copy_text(ui.ctx(), model::summary(&app.stats.data, today));
            app.status = Some("Statistics summary copied".into());
        }
        if ui.add_enabled_ui(!empty, |ui| crate::widgets::button(ui, "Export statistics...")).inner.clicked() {
            let default = dirs::document_dir().unwrap_or_default().join("void-editor-statistics.json");
            app.dialogs.show(crate::file_dialog::Purpose::StatsExport, move || {
                crate::file_dialog::save_file("Export statistics", &default, ("JSON", &["json"])).into_iter().collect()
            });
        }
        if !app.windows.prefs.stats_confirm_reset {
            if ui
                .add_enabled_ui(!empty && !newer, |ui| crate::widgets::button(ui, "Reset statistics..."))
                .inner
                .clicked()
            {
                app.windows.prefs.stats_confirm_reset = true;
            }
        } else {
            ui.label(RichText::new("Delete all statistics?").size(style::TEXT_SMALL).color(r.text));
            if crate::widgets::danger_button(ui, theme, "Reset").clicked() {
                app.stats.reset();
                app.windows.prefs.stats_confirm_reset = false;
                app.status = Some("Statistics reset".into());
            }
            if crate::widgets::button(ui, "Cancel").clicked() {
                app.windows.prefs.stats_confirm_reset = false;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_engine::export::{AudioFormat, Preset};

    #[test]
    fn export_facts_carry_no_name_or_path() {
        let s = ExportSettings {
            path: PathBuf::from("/private/My secret video.mkv"),
            preset: Preset::SHORTS_1080X1920,
            ..Default::default()
        };
        let f = facts(&s, 600, 5.0, 99.0);
        assert!(f.format.starts_with("MKV "), "{}", f.format);
        assert!(!f.format.contains("secret") && !f.format.contains("private"));
        assert!(f.vertical);
        assert!((f.video_secs - 10.0).abs() < 1e-9, "600 frames at 60 fps");
        let audio = ExportSettings {
            audio_only: true,
            audio_format: AudioFormat::Mp3,
            path: PathBuf::from("/x/a.mp3"),
            ..Default::default()
        };
        let f = facts(&audio, 0, 1.0, 42.0);
        assert_eq!(f.format, "Audio only MP3");
        assert!(!f.vertical);
        assert_eq!(f.video_secs, 42.0, "no range and no frames: the timeline's length");
    }
}

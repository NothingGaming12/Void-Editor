//! File > Version history: the snapshots [`crate::versions`] keeps of the
//! open project, with Restore, Open as copy and Delete.

use crate::app::EditorApp;
use crate::versions::{self, Kind, Summary, Version};
use egui::{Align2, Sense, Vec2};
use std::path::{Path, PathBuf};

fn row_h() -> f32 {
    if crate::looks::is_pixel() { 48.0 } else { 40.0 }
}

/// The window's state.
#[derive(Default)]
pub struct VersionsUi {
    pub open: bool,
    list: Vec<Version>,
    /// What `list` was read for: the folder and the number of versions written.
    read: Option<(PathBuf, u64)>,
    selected: Option<PathBuf>,
}

/// "Today 14:05", "Yesterday 09:30", "2026-12-18 21:07".
fn time_text(unix: u64, now: u64) -> String {
    use crate::stats::model::{date_text, local_day};
    let offset = void_media::localtime::offset_at(unix as i64);
    let day = local_day(unix as i64, offset);
    let today = local_day(now as i64, void_media::localtime::offset_at(now as i64));
    let secs = (unix as i64 + offset).rem_euclid(86_400);
    let day = match today - day {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => date_text(day),
    };
    format!("{day} {:02}:{:02}", secs / 3600, secs % 3600 / 60)
}

/// "12 clips · 3:20 · Split clip".
fn summary_text(s: &Summary) -> String {
    let secs = s.seconds.round() as u64;
    let length = match secs / 3600 {
        0 => format!("{}:{:02}", secs / 60, secs % 60),
        h => format!("{h}:{:02}:{:02}", secs / 60 % 60, secs % 60),
    };
    let edit = if s.last_edit.is_empty() { String::new() } else { format!(" · {}", s.last_edit) };
    format!("{} clip{} · {length}{edit}", s.clips, if s.clips == 1 { "" } else { "s" })
}

enum Act {
    Restore(PathBuf),
    Copy(PathBuf),
    Delete(PathBuf),
}

/// Show the window while it is open.
pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.windows.versions.open {
        return;
    }
    let dir = app.session.path.as_deref().map(|p| versions::dir_of(&versions::root(), p));
    let written = app.session.versions_written();
    if let Some(d) = &dir
        && app.windows.versions.read.as_ref() != Some(&(d.clone(), written))
    {
        app.windows.versions.list = versions::list(d);
        app.windows.versions.read = Some((d.clone(), written));
    }
    let theme = app.theme.clone();
    let r = &theme.roles;
    let now = crate::session::unix_now();
    let mut open = true;
    let mut act = None;
    let pos = egui::pos2(ctx.content_rect().center().x - 210.0, 80.0);
    crate::widgets::dialog_window(ctx, "Version history", 420.0).default_pos(pos).title_bar(false).show(ctx, |ui| {
        crate::widgets::window_title(ui, "Version history", &mut open);
        crate::widgets::dialog_spacing(ui);
        if dir.is_none() {
            crate::widgets::hint(ui, &theme, "Save the project first: versions are kept from then on.");
            return;
        }
        if !app.settings.version_history {
            crate::widgets::hint(
                ui,
                &theme,
                "Version history is off (Preferences > General). Older versions stay here.",
            );
        }
        let state = &mut app.windows.versions;
        if state.list.is_empty() {
            crate::widgets::hint(
                ui,
                &theme,
                "No versions yet. One is kept at each save, and every 5 minutes while you edit.",
            );
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(320.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for v in &state.list {
                let selected = state.selected.as_ref() == Some(&v.path);
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h()), Sense::click());
                let (time, kind) = (time_text(v.unix, now), v.summary.as_ref().map_or("Damaged", |s| s.kind.label()));
                let below = v.summary.as_ref().map_or_else(|| "This version can't be read".into(), summary_text);
                resp.widget_info(|| {
                    let text = format!("{time}, {kind}, {below}");
                    egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, selected, text)
                });
                if ui.is_rect_visible(rect) {
                    let p = ui.painter();
                    let hover = crate::widgets::row_hover(ui, &resp);
                    if selected {
                        p.rect_filled(rect, crate::style::RADIUS_SMALL, theme.accent_fill());
                    } else if hover > 0.0 {
                        p.rect_filled(rect, crate::style::RADIUS_SMALL, r.widget_hover.gamma_multiply(hover));
                    }
                    let inner = rect.shrink2(Vec2::new(10.0, 5.0));
                    let body = egui::FontId::proportional(crate::style::TEXT_BODY);
                    let small = egui::FontId::proportional(crate::style::TEXT_SMALL);
                    p.text(inner.left_top(), Align2::LEFT_TOP, &time, body, r.text);
                    let color = if v.summary.is_some() { r.text_hint } else { r.danger };
                    p.text(inner.right_top(), Align2::RIGHT_TOP, kind, small.clone(), color);
                    let line = p.layout_job({
                        let mut job = egui::text::LayoutJob::simple_singleline(below, small, r.text_hint);
                        job.wrap = egui::text::TextWrapping::truncate_at_width(inner.width());
                        job
                    });
                    p.galley(inner.left_bottom() - Vec2::new(0.0, line.size().y), line, r.text_hint);
                }
                if resp.clicked() {
                    state.selected = Some(v.path.clone());
                }
            }
        });
        let total: u64 = state.list.iter().map(|v| v.bytes).sum();
        let n = state.list.len();
        crate::widgets::hint(
            ui,
            &theme,
            format!(
                "{n} version{}, {}. Media files are never part of one.",
                if n == 1 { "" } else { "s" },
                crate::prefs_ui::bytes_label(total)
            ),
        );
        let chosen = state.list.iter().find(|v| Some(&v.path) == state.selected.as_ref());
        let usable = chosen.is_some_and(|v| v.summary.is_some());
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            let path = || chosen.map(|v| v.path.clone()).unwrap_or_default();
            ui.add_enabled_ui(usable, |ui| {
                if crate::widgets::primary_button(ui, &theme, "Restore")
                    .on_hover_text("Go back to this version. The project as it is now is kept as a version first")
                    .clicked()
                {
                    act = Some(Act::Restore(path()));
                }
            });
            if crate::widgets::add_button_enabled(ui, usable, egui::Button::new("Open as copy"))
                .on_hover_text("Open it as a new, unsaved project. This project's file stays as it is")
                .clicked()
            {
                act = Some(Act::Copy(path()));
            }
            if crate::widgets::add_button_enabled(ui, chosen.is_some(), egui::Button::new("Delete")).clicked() {
                act = Some(Act::Delete(path()));
            }
        });
    });
    app.windows.versions.open = open;
    match act {
        Some(Act::Restore(p)) => app.restore_version(&p),
        Some(Act::Copy(p)) => app.request(crate::session::Pending::OpenVersion(p), ctx),
        Some(Act::Delete(p)) => {
            if let Err(e) = std::fs::remove_file(&p) {
                app.status = Some(format!("Couldn't delete the version: {e}"));
            }
            app.windows.versions.read = None;
        }
        None => {}
    }
}

impl EditorApp {
    fn load_version(&self, path: &Path) -> Result<void_core::file::ProjectFile, String> {
        versions::load(path).map_err(|e| format!("Couldn't read that version: {e}"))
    }

    /// Replace the project with the version at `path`, after keeping the
    /// current state as a version. Unsaved until the user saves.
    pub fn restore_version(&mut self, path: &Path) {
        let Some(project) = self.session.path.clone() else { return };
        let f = match self.load_version(path) {
            Ok(f) => f,
            Err(e) => {
                self.status = Some(e);
                return;
            }
        };
        self.close_live();
        if let Err(e) = self.keep_version_now(&project, Kind::BeforeRestore) {
            self.status = Some(format!("Not restored: the current project couldn't be kept first ({e})"));
            return;
        }
        self.load_file(f, Some(project), true);
        self.session.touch();
        self.status = Some("Restored the version. Save to keep it; the state before is in the list".into());
        self.windows.versions.read = None;
    }

    /// Open the version at `path` as an untitled project.
    pub fn open_version_copy(&mut self, path: &Path) {
        match self.load_version(path) {
            Ok(mut f) => {
                // Media next to the project is found from where the project is.
                void_engine::media_link::resolve_media(&mut f, self.session.path.as_deref());
                self.discard_for_copy();
                self.load_file(f, None, true);
                self.session.touch();
                self.windows.versions.open = false;
                self.status = Some("Opened the version as a new project: save it under a name to keep it".into());
            }
            Err(e) => self.status = Some(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_read_naturally() {
        let s = Summary { kind: Kind::Saved, clips: 1, seconds: 200.4, last_edit: "Split".into() };
        assert_eq!(summary_text(&s), "1 clip · 3:20 · Split");
        let s = Summary { clips: 12, seconds: 3725.0, last_edit: String::new(), ..s };
        assert_eq!(summary_text(&s), "12 clips · 1:02:05");
        let now = 1_797_970_000;
        assert!(time_text(now, now).starts_with("Today "));
        assert!(time_text(now - 86_400, now).starts_with("Yesterday "));
        assert!(time_text(now - 5 * 86_400, now).starts_with("2026-12-"));
    }
}

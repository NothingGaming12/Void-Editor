//! Markers and chapters: add / jump actions, the list in the properties
//! panel and the YouTube chapters text.
//!
//! The model is `void_core::markers`; the ruler ticks are drawn by the
//! timeline. Everything here goes through `EditorApp::edit`, so each change is
//! one undo step.

use crate::app::EditorApp;
use crate::icons::Icon;
use egui::RichText;
use void_core::{MarkerId, Time};

/// Add a marker at the playhead (`M`).
pub fn add(app: &mut EditorApp) {
    let at = app.player.position();
    let before = app.project.markers.len();
    app.edit("Add marker", |p| p.add_marker(at, "").is_some());
    if app.project.markers.len() == before {
        app.status = Some("There is already a marker here".into());
    }
}

/// Move the playhead to the next or previous marker.
pub fn jump(app: &mut EditorApp, forward: bool) {
    let at = app.player.position();
    let target = if forward { app.project.next_marker(at) } else { app.project.prev_marker(at) }.map(|m| m.time);
    match target {
        Some(t) => {
            app.player.pause();
            app.player.seek(t);
        }
        None => app.status = Some(format!("No {} marker", if forward { "next" } else { "previous" })),
    }
}

/// Put the chapters on the clipboard.
pub fn copy_chapters(project: &void_core::Project, status: &mut Option<String>, ctx: &egui::Context) {
    let text = project.chapters_text();
    if text.is_empty() {
        *status = Some("No markers to copy. Press M to add one at the playhead".into());
        return;
    }
    crate::opener::copy_text(ctx, text);
    *status = Some(format!("Copied {} chapters", project.markers.len()));
}

/// Ask where to save the chapters as a text file.
pub fn save_chapters(app: &mut EditorApp) {
    if app.project.markers.is_empty() {
        app.status = Some("No markers to save. Press M to add one at the playhead".into());
        return;
    }
    let dir = app
        .session
        .path
        .as_ref()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .or_else(dirs::video_dir)
        .unwrap_or_default();
    let name = app
        .session
        .path
        .as_ref()
        .and_then(|p| p.file_stem())
        .map_or("chapters".to_string(), |s| format!("{}-chapters", s.to_string_lossy()));
    let default = dir.join(format!("{name}.txt"));
    app.dialogs.show(crate::file_dialog::Purpose::Chapters, move || {
        crate::file_dialog::save_file("Save chapters", &default, ("Text", &["txt"])).into_iter().collect()
    });
}

/// The user chose a file for the chapters.
pub fn write_chapters(project: &void_core::Project, status: &mut Option<String>, path: &std::path::Path) {
    let mut path = path.to_path_buf();
    if path.extension().is_none() {
        path.set_extension("txt");
    }
    *status = Some(match std::fs::write(&path, project.chapters_text()) {
        Ok(()) => format!("Saved chapters to {}", path.display()),
        Err(e) => format!("Couldn't save chapters: {e}"),
    });
}

/// The "Markers" section of the properties panel (nothing selected).
pub fn properties(app: &mut EditorApp, ui: &mut egui::Ui) {
    let theme = app.theme.clone();
    let r = &theme.roles;
    let project = app.player.project().clone();
    let fps = project.frame_rate;
    let count = project.markers.len();
    crate::widgets::section_with(
        ui,
        &theme,
        "Markers",
        "Press M to add a marker at the playhead. Markers move with ripple edits and become YouTube chapters.",
        |ui| {
            if crate::widgets::icon_button(ui, &theme, Icon::Plus, || {
                crate::panels::tip(&app.keymap, "Add a marker at the playhead", crate::keymap::Action::AddMarker)
            })
            .clicked()
            {
                add(app);
            }
        },
    );
    if count == 0 {
        crate::widgets::hint(ui, &theme, "No markers. Press M to add one at the playhead.");
        return;
    }
    let at = app.player.position();
    let mut jump_to: Option<Time> = None;
    let mut delete: Option<MarkerId> = None;
    let mut rename: Option<(MarkerId, String)> = None;
    for m in &project.markers {
        ui.horizontal(|ui| {
            let here = m.time == at;
            let stamp =
                RichText::new(format!("{:>8}", crate::timeline::ruler_label(m.time.as_seconds(), true, fps.as_f64())))
                    .font(crate::style::mono(crate::style::TEXT_SMALL))
                    .color(if here { r.accent } else { r.text_hint });
            if ui.add(egui::Button::new(stamp).frame(false)).on_hover_text("Jump to this marker").clicked() {
                jump_to = Some(m.time);
            }
            // The name is edited in a buffer kept while the field has focus,
            // and committed when it loses it (one undo step).
            let key = ui.make_persistent_id(("marker-name", m.id));
            let mut buffer = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_else(|| m.name.clone());
            let width = (ui.available_width() - crate::style::icon_button() - ui.spacing().item_spacing.x).max(40.0);
            let edit = ui.add(egui::TextEdit::singleline(&mut buffer).desired_width(width).hint_text("Name"));
            if edit.changed() || edit.has_focus() {
                ui.data_mut(|d| d.insert_temp(key, buffer.clone()));
            }
            if edit.lost_focus() {
                ui.data_mut(|d| d.remove_temp::<String>(key));
                if buffer.trim() != m.name {
                    rename = Some((m.id, buffer));
                }
            }
            if crate::widgets::icon_button(ui, &theme, Icon::Trash, || "Delete this marker".to_string()).clicked() {
                delete = Some(m.id);
            }
        });
    }
    if let Some(t) = jump_to {
        app.player.pause();
        app.player.seek(t);
    }
    if let Some((id, name)) = rename {
        app.edit("Rename marker", |p| p.rename_marker(id, &name));
    }
    if let Some(id) = delete {
        app.edit("Delete marker", |p| p.delete_marker(id));
    }
    ui.add_space(crate::style::S2);
    ui.horizontal(|ui| {
        if ui
            .button("Copy YouTube chapters")
            .on_hover_text("`0:00 Name` lines, ready to paste into a description")
            .clicked()
        {
            let ctx = ui.ctx().clone();
            copy_chapters(&app.project, &mut app.status, &ctx);
        }
        if crate::widgets::button(ui, "Save .txt…").clicked() {
            save_chapters(app);
        }
    });
    if let Some(w) = project.chapter_warning() {
        ui.label(RichText::new(w).size(crate::style::TEXT_SMALL).color(r.warning));
    }
}

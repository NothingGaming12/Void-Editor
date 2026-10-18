//! Side panels: media list, properties, transport bar.

use crate::app::EditorApp;
use egui::{RichText, Sense};
use void_core::{SourceId, StreamRef, Time};

fn heading(ui: &mut egui::Ui, app: &EditorApp, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).size(12.0).color(app.theme.roles.text_secondary).strong());
    ui.add_space(2.0);
}

fn fmt_duration(t: Time) -> String {
    let s = t.as_seconds().max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Imported files. Drag an item onto the timeline, or double-click to append.
pub fn media_list(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        heading(ui, app, "Media");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Import").on_hover_text("Import media (Ctrl+I)").clicked() {
                app.open_import_dialog();
            }
        });
    });
    ui.separator();
    if app.project.sources.is_empty() {
        ui.label(RichText::new("Drop files here or click Import.").color(app.theme.roles.text_hint));
        return;
    }
    let r = app.theme.roles.clone();
    let mut append: Option<SourceId> = None;
    egui::ScrollArea::vertical().show(ui, |ui| {
        for s in &app.project.sources {
            let id = ui.make_persistent_id(("media", s.id));
            let resp = ui
                .dnd_drag_source(id, s.id, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(&s.name).color(r.text));
                    let mut info = vec![fmt_duration(s.duration)];
                    if let Some(v) = &s.video {
                        info.push(format!("{}×{}", v.width, v.height));
                        info.push(format!("{} fps", v.frame_rate.as_f64().round()));
                    }
                    match s.audio.len() {
                        0 => {}
                        1 => info.push("1 audio".into()),
                        n => info.push(format!("{n} audio tracks")),
                    }
                    ui.label(RichText::new(info.join(" · ")).size(11.0).color(r.text_hint));
                    if s.video.is_some() {
                        let n = app.thumbs.count(s.id);
                        if n > 0 {
                            ui.label(RichText::new(format!("{n} thumbnails")).size(10.0).color(r.text_disabled));
                        }
                    }
                })
                .response;
            let resp = ui.interact(resp.rect, id.with("click"), Sense::click());
            if resp.double_clicked() {
                append = Some(s.id);
            }
            resp.on_hover_text("Drag onto the timeline, or double-click to append");
            ui.add_space(4.0);
        }
    });
    if let Some(id) = append {
        app.append(id);
    }
}

/// Context-sensitive info about the selection (read-only until editing lands).
pub fn properties(app: &mut EditorApp, ui: &mut egui::Ui) {
    let r = app.theme.roles.clone();
    heading(ui, app, "Properties");
    ui.separator();
    let project = app.player.project().clone();
    let row = |ui: &mut egui::Ui, k: &str, v: String| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(k).color(r.text_hint));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(v).color(r.text))
            });
        });
    };
    let first = app.selection.iter().next().copied();
    if app.selection.len() > 1 {
        let n = app.selection.len();
        ui.label(RichText::new(format!("{n} clips selected")).color(r.text_hint));
        ui.add_space(4.0);
    }
    match first.and_then(|id| project.clip(id)) {
        Some((track, clip)) => {
            let source = project.source(clip.source);
            ui.label(RichText::new(source.map_or("missing", |s| s.name.as_str())).color(r.text).strong());
            ui.add_space(4.0);
            row(ui, "Track", track.name.clone());
            row(
                ui,
                "Stream",
                match clip.stream {
                    StreamRef::Video => "video".into(),
                    StreamRef::Audio(i) => format!("audio #{i}"),
                },
            );
            row(ui, "Start", clip.start.to_string());
            row(ui, "End", clip.end().to_string());
            row(ui, "Duration", clip.duration.to_string());
            row(ui, "Source in", clip.source_in.to_string());
            if clip.link.is_some() {
                row(ui, "Linked", "yes".into());
            }
        }
        None => {
            ui.label(RichText::new("Nothing selected").color(r.text_hint));
            ui.add_space(8.0);
            row(ui, "Project", format!("{}×{} @ {} fps", project.width, project.height, project.frame_rate));
            row(ui, "Duration", project.duration().to_string());
        }
    }
}

pub fn transport(app: &mut EditorApp, ui: &mut egui::Ui) {
    let r = app.theme.roles.clone();
    ui.horizontal_centered(|ui| {
        let playing = app.player.is_playing();
        if ui.button(if playing { "Pause" } else { "Play" }).on_hover_text("Space").clicked() {
            app.player.toggle();
        }
        let fps = app.player.frame_rate();
        let pos = app.player.position();
        ui.label(RichText::new(pos.to_string()).monospace().color(r.text));
        ui.label(RichText::new(format!("/ {}", app.player.duration())).monospace().color(r.text_hint));
        ui.label(RichText::new(format!("frame {}", pos.to_frame(fps))).monospace().color(r.text_disabled));
        if let Some(status) = &app.status {
            ui.label(RichText::new(status.lines().next().unwrap_or_default()).color(r.text_hint));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let snap = if app.snapping { "Snap on" } else { "Snap off" };
            if ui.selectable_label(app.snapping, snap).on_hover_text("Toggle snapping (N)").clicked() {
                app.snapping = !app.snapping;
            }
            if ui.button("Shortcuts").on_hover_text("F1").clicked() {
                app.run_cheat_sheet_toggle();
            }
        });
    });
}

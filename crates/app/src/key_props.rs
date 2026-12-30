//! Chroma key controls in the properties panel of a video clip.
//!
//! Every change is applied live (the preview redraws as you drag) and the
//! gesture becomes one undo step. The key applies to all selected video clips.

use crate::app::EditorApp;
use egui::RichText;
use void_core::{ChromaKey, Clip};

/// Undo label of every chroma key edit (they merge into one step per gesture).
const LABEL: &str = "Edit chroma key";

/// A labelled percent field for a 0…1 value; `true` while it is being edited.
pub fn percent(ui: &mut egui::Ui, label: &str, value: &mut f32, tip: &str, hint: egui::Color32) -> bool {
    ui.horizontal(|ui| {
        crate::widgets::row_label(ui, label, hint);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut v = *value * 100.0;
            let resp = crate::widgets::field(
                ui,
                egui::DragValue::new(&mut v).range(0.0..=100.0).speed(0.4).fixed_decimals(0).suffix(" %"),
            );
            let changed = resp.changed();
            if changed {
                *value = v / 100.0;
            }
            resp.on_hover_text(tip);
            changed
        })
        .inner
    })
    .inner
}

pub fn show(app: &mut EditorApp, ui: &mut egui::Ui, clip: &Clip) {
    let r = app.theme.roles.clone();
    crate::widgets::section(ui, &app.theme.clone(), "Chroma key");
    let mut on = clip.chroma_key.is_some();
    let mut key = clip.chroma_key.unwrap_or_default();
    let before = clip.chroma_key;
    let mut live = false;
    let mut discrete = false;
    if crate::widgets::checkbox(ui, &mut on, RichText::new("Key out a colour").color(r.text))
        .on_hover_text("Make one colour (a green screen) transparent so the layers below show through")
        .changed()
    {
        discrete = true;
    }
    if on {
        ui.horizontal(|ui| {
            crate::widgets::row_label(ui, "Colour", r.text_hint);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let picking = app.tools.eyedropper.is_some();
                let label = if picking { "Click the preview..." } else { "Pick" };
                if ui.selectable_label(picking, label).on_hover_text("Click a colour on the preview").clicked() {
                    app.tools.eyedropper = if picking { None } else { Some(clip.id) };
                }
                let button = ui.color_edit_button_srgb(&mut key.color);
                live |= button.changed();
                if crate::looks::is_pixel() {
                    let [r, g, b] = key.color;
                    crate::looks::pixel::swatch(ui.painter(), button.rect, [r, g, b, 255]);
                }
            });
        });
        live |=
            percent(ui, "Tolerance", &mut key.tolerance, "How far from the key colour is still removed", r.text_hint);
        live |=
            percent(ui, "Softness", &mut key.softness, "Width of the soft edge around the removed area", r.text_hint);
        live |= percent(
            ui,
            "Spill",
            &mut key.spill,
            "Remove the key colour's glow from the edges of what stays",
            r.text_hint,
        );
    }
    let after = on.then_some(key.clamped());
    if (live || discrete) && after != before {
        let ids: Vec<_> = app.selection.iter().copied().collect();
        let mut p = app.project.clone();
        p.set_chroma_key(&ids, after);
        app.apply_live(LABEL, p, discrete);
    } else if !live && !ui.input(|i| i.pointer.any_down()) {
        app.finish_live(LABEL);
    }
}

/// The key a toggle (`Shift+K`) gives the selection: removed if every video
/// clip has one, else the default green screen on all of them.
pub fn toggled(clips: &[&Clip]) -> Option<ChromaKey> {
    if !clips.is_empty() && clips.iter().all(|c| c.chroma_key.is_some()) { None } else { Some(ChromaKey::default()) }
}

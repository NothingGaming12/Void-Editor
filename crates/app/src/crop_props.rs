//! Crop controls in the properties panel of a video or image clip.
//!
//! Four percent fields (how much of each edge of the source frame is cut
//! off) and Reset. Changes apply live and each gesture is one undo step, like
//! the transform fields; the same edges can be dragged on the preview
//! (`preview_handles`).

use crate::app::EditorApp;
use egui::RichText;
use void_core::{Clip, Crop};

/// Undo label of a crop edit from the panel.
const LABEL: &str = "Crop";

pub fn show(app: &mut EditorApp, ui: &mut egui::Ui, clip: &Clip) {
    let r = app.theme.roles.clone();
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Crop").color(r.text_hint));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let reset = ui.add_enabled(!clip.crop.is_none(), egui::Button::new("Reset").small());
            if reset.on_hover_text("Show the whole frame").clicked() {
                let id = clip.id;
                app.edit("Reset crop", |p| p.set_crop(&[id], Crop::NONE));
            }
        });
    });
    let c = clip.crop;
    let mut v = [c.left, c.right, c.top, c.bottom].map(|x| x * 100.0);
    let max = (1.0 - Crop::MIN_VISIBLE) * 100.0;
    let mut live = None;
    for (i, label) in ["Left", "Right", "Top", "Bottom"].into_iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).color(r.text_hint));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let resp =
                    ui.add(egui::DragValue::new(&mut v[i]).range(0.0..=max).speed(0.25).fixed_decimals(1).suffix(" %"));
                let resp =
                    resp.on_hover_text(format!("How much of the frame's {} edge is cut off", label.to_lowercase()));
                if resp.changed() || resp.drag_stopped() || resp.lost_focus() {
                    live = Some(!resp.dragged() && !resp.has_focus());
                }
            });
        });
    }
    if let Some(done) = live {
        let crop = Crop { left: v[0] / 100.0, right: v[1] / 100.0, top: v[2] / 100.0, bottom: v[3] / 100.0 };
        let mut p = app.project.clone();
        p.set_crop(&[clip.id], crop);
        app.apply_live(LABEL, p, done);
    }
    ui.label(RichText::new("Drag the edge handles on the preview to crop.").size(10.5).color(r.text_disabled));
}

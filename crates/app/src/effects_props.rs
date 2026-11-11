//! Vignette and glow controls in the properties panel of a video clip (the
//! "Effects" section).
//!
//! Every change is applied live (the preview redraws as you drag) and the
//! gesture becomes one undo step. The effects apply to all selected video
//! clips; text and audio clips are skipped by the model.

use crate::app::EditorApp;
use crate::key_props::percent;
use egui::RichText;
use void_core::{Clip, Glow};

/// Undo label of every effect edit (they merge into one step per gesture).
const LABEL: &str = "Edit effects";

pub fn show(app: &mut EditorApp, ui: &mut egui::Ui, clip: &Clip) {
    let r = app.theme.roles.clone();
    crate::widgets::section(ui, &app.theme.clone(), "Effects");
    let mut live = false;
    let mut discrete = false;

    let mut vignette_on = clip.vignette.is_some();
    let mut vignette = clip.vignette.unwrap_or_default();
    discrete |= ui
        .checkbox(&mut vignette_on, RichText::new("Vignette").color(r.text))
        .on_hover_text("Darken the picture towards its edges")
        .changed();
    if vignette_on {
        live |= percent(ui, "Amount", &mut vignette.amount, "How dark the corners get", r.text_hint);
        live |= percent(ui, "Softness", &mut vignette.softness, "How far in towards the centre it fades", r.text_hint);
    }

    let mut glow_on = clip.glow.is_some();
    let mut glow = clip.glow.unwrap_or_default();
    discrete |= ui
        .checkbox(&mut glow_on, RichText::new("Glow").color(r.text))
        .on_hover_text("A soft bloom around the bright parts of the picture")
        .changed();
    if glow_on {
        live |= percent(ui, "Threshold", &mut glow.threshold, "How bright a part must be to glow", r.text_hint);
        ui.horizontal(|ui| {
            crate::widgets::row_label(ui, "Amount", r.text_hint);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut v = glow.amount * 100.0;
                let resp = crate::widgets::field(
                    ui,
                    egui::DragValue::new(&mut v)
                        .range(0.0..=Glow::MAX_AMOUNT * 100.0)
                        .speed(0.5)
                        .fixed_decimals(0)
                        .suffix(" %"),
                );
                if resp.changed() {
                    glow.amount = v / 100.0;
                    live = true;
                }
                resp.on_hover_text("Strength of the added light");
            });
        });
        live |= percent(ui, "Radius", &mut glow.radius, "Size of the bloom", r.text_hint);
    }

    let vignette = vignette_on.then_some(vignette.clamped());
    let glow = glow_on.then_some(glow.clamped());
    if (live || discrete) && (vignette != clip.vignette || glow != clip.glow) {
        let ids: Vec<_> = app.selection.iter().copied().collect();
        let mut p = app.project.clone();
        p.set_vignette(&ids, vignette);
        p.set_glow(&ids, glow);
        app.apply_live(LABEL, p, discrete);
    } else if !live && !ui.input(|i| i.pointer.any_down()) {
        app.finish_live(LABEL);
    }
}

//! "Fit with blurred background" in the properties panel of a video or image
//! clip (the "Background" section).
//!
//! The clip is drawn fitted inside the frame (nothing cropped) over a blurred,
//! scaled-to-fill copy of itself. Changes apply live to all selected video
//! clips and a gesture is one undo step. The look is drawn by the shared
//! compositor, so the preview and the export agree.

use crate::app::EditorApp;
use crate::key_props::percent;
use egui::RichText;
use void_core::{BlurFill, Clip};

/// Undo label of every edit here (they merge into one step per gesture).
const LABEL: &str = "Edit background";

pub fn show(app: &mut EditorApp, ui: &mut egui::Ui, clip: &Clip) {
    let r = app.theme.roles.clone();
    crate::widgets::section(ui, &app.theme.clone(), "Background");
    let mut live = false;
    let mut on = clip.blur_fill.is_some();
    let mut fill = clip.blur_fill.unwrap_or_default();
    let discrete = crate::widgets::checkbox(ui, &mut on, RichText::new("Fit with blurred background").color(r.text))
        .on_hover_text(
            "Show the whole picture inside the frame over a blurred, enlarged copy of itself, \
             for example a 16:9 clip in a vertical project",
        )
        .changed();
    if on {
        live |= percent(ui, "Blur", &mut fill.strength, "How blurred the background is", r.text_hint);
        live |= percent(ui, "Dim", &mut fill.dim, "How much the background is darkened", r.text_hint);
        ui.horizontal(|ui| {
            crate::widgets::row_label(ui, "Zoom", r.text_hint);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut v = fill.zoom * 100.0;
                let resp = crate::widgets::field(
                    ui,
                    egui::DragValue::new(&mut v)
                        .range(100.0..=BlurFill::MAX_ZOOM * 100.0)
                        .speed(0.5)
                        .fixed_decimals(0)
                        .suffix(" %"),
                );
                if resp.changed() {
                    fill.zoom = v / 100.0;
                    live = true;
                }
                resp.on_hover_text("Enlarge the background beyond covering the frame");
            });
        });
    }
    let fill = on.then_some(fill.clamped());
    if (live || discrete) && fill != clip.blur_fill {
        let ids: Vec<_> = app.selection.iter().copied().collect();
        let mut p = app.project.clone();
        p.set_blur_fill(&ids, fill);
        app.apply_live(LABEL, p, discrete);
    } else if !live && !ui.input(|i| i.pointer.any_down()) {
        app.finish_live(LABEL);
    }
}

//! Shake blocks in the properties panel: amount, frequency, decay and the
//! edge over-scale of the selected block. Changes apply live and each
//! gesture is one undo step.

use crate::app::EditorApp;
use egui::RichText;
use std::collections::BTreeSet;
use void_core::{ClipId, MAX_SHAKE_EDGE, MAX_SHAKE_HZ, MIN_SHAKE_HZ, Project, ShakeBlock};

const LABEL: &str = "Edit shake";

/// The selected shake block (when no clip is selected).
pub fn selected<'a>(project: &'a Project, selection: &BTreeSet<ClipId>) -> Option<&'a ShakeBlock> {
    if selection.iter().any(|id| project.clip(*id).is_some()) {
        return None;
    }
    selection.iter().find_map(|id| project.shake(*id))
}

fn row<R>(ui: &mut egui::Ui, label: &str, hint: egui::Color32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        crate::widgets::row_label(ui, label, hint);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add).inner
    })
    .inner
}

pub fn properties(app: &mut EditorApp, ui: &mut egui::Ui, block: &ShakeBlock) {
    let r = app.theme.roles.clone();
    let project = app.player.project().clone();
    ui.label(RichText::new("Shake").color(r.text).font(crate::style::semibold(crate::style::TEXT_BODY)));
    ui.add_space(4.0);
    for (k, v) in
        [("Start", block.start.to_string()), ("End", block.end().to_string()), ("Duration", block.duration.to_string())]
    {
        row(ui, k, r.text_hint, |ui| ui.label(RichText::new(v).color(r.text)));
    }
    ui.add_space(6.0);

    let mut params = block.clone();
    let mut change: Option<bool> = None; // Some(done)
    let mut note = |resp: &egui::Response| {
        if resp.changed() || resp.drag_stopped() || resp.lost_focus() {
            change = Some(!resp.dragged() && !resp.has_focus());
        }
    };
    let mut percent = |ui: &mut egui::Ui, label: &str, value: &mut f32, max: f32, tip: &str| {
        row(ui, label, r.text_hint, |ui| {
            let mut v = *value * 100.0;
            let resp = crate::widgets::field(
                ui,
                egui::DragValue::new(&mut v).range(0.0..=max * 100.0).speed(0.5).fixed_decimals(0).suffix(" %"),
            );
            if resp.changed() {
                *value = v / 100.0;
            }
            note(&resp.on_hover_text(tip));
        });
    };
    percent(ui, "Amount", &mut params.amount, 1.0, "How far the picture moves and turns at the start");
    let mut decay = params.decay;
    percent(ui, "Decay", &mut decay, 1.0, "How fast it calms down: 0 % stays strong to the end");
    params.decay = decay;
    let mut edge = params.edge;
    percent(
        ui,
        "Edge fill",
        &mut edge,
        MAX_SHAKE_EDGE,
        "Zooms in just enough that no black edges show (100 %); 0 % never zooms (edges may show)",
    );
    params.edge = edge;
    row(ui, "Frequency", r.text_hint, |ui| {
        let resp = crate::widgets::field(
            ui,
            egui::DragValue::new(&mut params.frequency)
                .range(MIN_SHAKE_HZ..=MAX_SHAKE_HZ)
                .speed(0.1)
                .fixed_decimals(1)
                .suffix(" Hz"),
        );
        note(&resp.on_hover_text("How fast it shakes"));
    });

    if let Some(done) = change {
        let mut p = (*project).clone();
        p.set_shake(block.id, &params);
        app.apply_live(LABEL, p, done);
    }
    ui.add_space(6.0);
    ui.label(
        RichText::new(
            "Shakes the picture under the text on top. Drag the block or its edges on the shake lane; Delete removes it.",
        )
        .size(crate::style::TEXT_MICRO)
        .color(r.text_disabled),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{Rational, Time};

    #[test]
    fn a_shake_block_is_selected_only_without_clips() {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let id = p.add_shake(Time::ZERO, Time::from_seconds(1.0)).unwrap();
        let sel: BTreeSet<ClipId> = [id].into_iter().collect();
        assert_eq!(selected(&p, &sel).map(|b| b.id), Some(id));
        assert!(selected(&p, &BTreeSet::new()).is_none());
    }

    /// Regression: `commit()` pruned the selection with a list that did not
    /// know shake blocks, so the first live edit deselected the block and the
    /// panel stopped accepting changes. Edit every property repeatedly, as
    /// the panel does (`set_shake` then `prune_selection`), for all block kinds.
    #[test]
    fn a_selected_block_survives_repeated_property_edits() {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let shake = p.add_shake(Time::ZERO, Time::from_seconds(1.0)).unwrap();
        let zoom = p.add_zoom(Time::from_seconds(5.0), Time::from_seconds(2.0)).unwrap();
        let blur = p.add_blur(Time::from_seconds(9.0), Time::from_seconds(2.0)).unwrap();
        for id in [shake, zoom, blur] {
            let mut sel: BTreeSet<ClipId> = [id].into_iter().collect();
            for i in 0..6 {
                let f = i as f32;
                let mut s = p.shake(shake).unwrap().clone();
                s.amount = 0.2 + 0.1 * f;
                s.frequency = 5.0 + f;
                s.decay = 0.1 * f;
                s.edge = 0.2 * f;
                p.set_shake(shake, &s);
                let mut z = p.zoom(zoom).unwrap().clone();
                z.amount = 1.5 + 0.2 * f;
                p.set_zoom(zoom, &z);
                let mut b = p.blur(blur).unwrap().clone();
                b.strength = 0.1 * f;
                p.set_blur(blur, &b);
                crate::app::prune_selection(&p, &mut sel);
                assert!(sel.contains(&id), "block {id} lost its selection after edit {i}");
            }
        }
        let sel: BTreeSet<ClipId> = [shake].into_iter().collect();
        let s = selected(&p, &sel).expect("still selected");
        assert_eq!((s.amount, s.frequency), (0.2 + 0.5, 10.0));
        // A deleted block does leave the selection.
        let mut sel: BTreeSet<ClipId> = [shake].into_iter().collect();
        p.delete_shakes(&[shake]);
        crate::app::prune_selection(&p, &mut sel);
        assert!(sel.is_empty());
    }
}

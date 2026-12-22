//! "Music ducking" in the project's properties: each audio track's part
//! (voice, music or neither) and how far and how fast the music goes down.

use crate::app::EditorApp;
use void_core::{DuckRole, Ducking, TrackKind};

/// The roles as the choices are named.
pub const ROLES: [(DuckRole, &str); 3] =
    [(DuckRole::None, "Off"), (DuckRole::Voice, "Voice"), (DuckRole::Music, "Music")];

pub fn properties(app: &mut EditorApp, ui: &mut egui::Ui) {
    let theme = app.theme.clone();
    let project = app.project.clone();
    crate::widgets::section(ui, &theme, "Music ducking");
    let mut roles = vec![];
    for t in project.tracks_of(TrackKind::Audio) {
        crate::widgets::prop_row(ui, &theme, &t.name, |ui| {
            let mut role = t.duck;
            ui.push_id(t.id, |ui| {
                if crate::widgets::segmented(ui, &theme, &mut role, &ROLES) {
                    roles.push((t.id, role));
                }
            });
        });
    }
    for (id, role) in roles {
        app.edit("Music ducking", |p| p.set_duck_role(id, role));
    }
    if !project.ducks() {
        crate::widgets::hint(ui, &theme, "Lowers the tracks set to Music while a track set to Voice is heard.");
        return;
    }
    let d = project.ducking;
    let mut new = d;
    let mut done = false;
    let mut row = |ui: &mut egui::Ui, label: &str, tip: &str, drag: egui::DragValue| {
        crate::widgets::prop_row(ui, &theme, label, |ui| {
            let resp = crate::widgets::field(ui, drag).on_hover_text(tip);
            done |=
                resp.drag_stopped() || resp.lost_focus() || (resp.changed() && !resp.dragged() && !resp.has_focus());
        });
    };
    let drag = |v, range, speed, decimals, suffix| {
        egui::DragValue::new(v).range(range).speed(speed).fixed_decimals(decimals).suffix(suffix)
    };
    row(ui, "Lower by", "How far the music goes down", drag(&mut new.amount_db, Ducking::AMOUNT, 0.2, 1, " dB"));
    row(
        ui,
        "Threshold",
        "The voice counts as heard above this level. Raise it if noise lowers the music, lower it if quiet speech doesn't",
        drag(&mut new.threshold_db, Ducking::THRESHOLD, 0.25, 1, " dB"),
    );
    row(
        ui,
        "Attack",
        "How long the music takes to go down. It starts early, so it is down when the voice begins",
        drag(&mut new.attack, Ducking::ATTACK, 0.01, 2, " s"),
    );
    row(
        ui,
        "Release",
        "How long the music takes to come back after the voice",
        drag(&mut new.release, Ducking::RELEASE, 0.01, 2, " s"),
    );
    if new != d || done {
        let mut p = project.clone();
        p.set_ducking(new);
        app.apply_live("Music ducking", p, done);
    }
}

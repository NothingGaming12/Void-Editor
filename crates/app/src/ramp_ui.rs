//! Speed ramp dialog (`Shift+R`) and the ramp section of the properties
//! panel.
//!
//! A ramp is picked from presets ([`void_core::RampPreset`]) with three
//! numbers: ramp length, target speed and hold length. The dialog draws the
//! resulting speed curve and the constant-speed steps it is made of at the
//! project's frame rate, and says how much longer or shorter the clip gets.
//! Applying is one edit (`Project::add_ramp`, or `set_ramp` for a clip that
//! already has one): one undo step. Where the ramp goes is
//! `void_core::ramp_window`: the in/out range when it lies on the clip,
//! else the whole clip, anchored at the playhead for the dip, speed-up and
//! hit-slow.

use crate::app::EditorApp;
use crate::theme::Theme;
use egui::{Pos2, RichText, Stroke, Vec2};
use std::collections::BTreeSet;
use void_core::ramp::{MAX_HOLD_SECONDS, MAX_RAMP_SECONDS, MIN_RAMP_SECONDS};
use void_core::{ClipId, Project, RampId, RampParams, RampPreset, Speed, StreamRef, Time, ramp_window};

/// The dialog's state.
#[derive(Default)]
pub struct RampDialog {
    open: bool,
    /// The Apply button takes focus once, so Enter applies.
    focus: bool,
    params: RampParams,
    /// The clip the ramp goes on.
    target: Option<ClipId>,
    /// Editing this ramp (the target is one of its pieces).
    editing: Option<RampId>,
    /// The target's own speed outside the ramp (for the curve).
    base: Speed,
}

impl RampDialog {
    /// The dialog is showing.
    pub fn is_open(&self) -> bool {
        self.open
    }
}

/// The clip a ramp applies to: a selected footage or audio clip (under the
/// playhead first), else the topmost video clip under the playhead. Text and
/// stills have no speed.
pub fn target(project: &Project, selection: &BTreeSet<ClipId>, at: Time) -> Option<ClipId> {
    let ok = |id: &ClipId| project.clip(*id).is_some_and(|(_, c)| c.stream != StreamRef::Text && !project.is_still(c));
    let selected: Vec<ClipId> = selection.iter().copied().filter(ok).collect();
    // A video clip first (its audio follows), the one under the playhead first.
    let video = |id: &ClipId| project.clip(*id).is_some_and(|(_, c)| c.stream == StreamRef::Video);
    let under = |id: &ClipId| project.clip(*id).is_some_and(|(_, c)| c.contains(at));
    selected
        .iter()
        .copied()
        .find(|id| video(id) && under(id))
        .or_else(|| selected.iter().copied().find(under))
        .or_else(|| selected.iter().copied().find(video))
        .or_else(|| selected.first().copied())
        .or_else(|| project.top_video_at(at).map(|h| h.clip.id).filter(ok))
}

/// Open the dialog (`Shift+R`, the tool bar, the properties panel).
pub fn open(app: &mut EditorApp) {
    let at = app.player.picture_time();
    let Some(id) = target(&app.project, &app.selection, at) else {
        app.status = Some("Speed ramp: select a clip, or put the playhead on one".into());
        return;
    };
    let (_, clip) = app.project.clip(id).unwrap();
    let ramp = clip.ramp.and_then(|r| app.project.ramp(r)).cloned();
    let d = &mut app.windows.ramp;
    d.open = true;
    d.focus = true;
    d.target = Some(id);
    d.editing = ramp.as_ref().map(|r| r.id);
    d.base = ramp.as_ref().map_or(clip.speed, |r| r.base);
    d.params = ramp.map_or(app.settings.ramp, |r| r.params);
}

/// Put the dialog's ramp on its target (or change the ramp it edits): one
/// undo step, or a status line saying why not.
fn apply(app: &mut EditorApp) {
    let Some(id) = app.windows.ramp.target else { return };
    let params = app.windows.ramp.params.clamped();
    let mut p = app.project.clone();
    let result = match app.windows.ramp.editing.filter(|r| p.ramp(*r).is_some()) {
        Some(ramp) => p.set_ramp(ramp, params).map(|_| ramp),
        None => {
            let Some((_, clip)) = p.clip(id) else { return };
            let frame = Time::from_frame(1, p.frame_rate);
            let (a, lo, hi) = ramp_window(clip, params.preset, app.player.picture_time(), p.marked_range(), frame);
            p.add_ramp(id, params, a, lo, hi)
        }
    };
    match result {
        Ok(ramp) => {
            let label = if app.windows.ramp.editing.is_some() { "Edit speed ramp" } else { "Speed ramp" };
            app.edit(label, |q| {
                *q = p;
                true
            });
            // Select the whole ramp (with its audio).
            let pieces: Vec<ClipId> =
                app.project.ramp_pieces(ramp).iter().flat_map(|(_, v)| v.iter().map(|c| c.id)).collect();
            app.selection = pieces.into_iter().collect();
            app.status = Some(format!("{} {}", params.preset.label(), params.target.label()));
            app.settings.ramp = params;
            app.settings.save();
        }
        // Same numbers as before: nothing to do.
        Err(void_core::RampError::TooShort) if app.windows.ramp.editing.is_some() => {}
        Err(e) => app.status = Some(format!("Speed ramp: {}", e.message())),
    }
}

/// Apply the dialog's ramp now (screenshots).
pub fn apply_now(app: &mut EditorApp) {
    app.windows.ramp.open = false;
    apply(app);
}

/// Remove ramp `id` (pieces merged back into one clip): one undo step.
pub fn remove(app: &mut EditorApp, id: RampId) {
    app.edit("Remove speed ramp", |p| p.remove_ramp(id));
    app.status = Some("Speed ramp removed".into());
}

/// The dialog.
pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.windows.ramp.open {
        return;
    }
    let theme = app.theme.clone();
    let r = &theme.roles;
    let fps = app.project.frame_rate;
    let (mut go, mut close, mut remove_it) = (false, false, false);
    let d = &mut app.windows.ramp;
    let modal = crate::widgets::modal(ctx, egui::Id::unique("speed-ramp")).show(ctx, |ui| {
        ui.set_width(360.0);
        crate::widgets::dialog_title(ui, &theme, if d.editing.is_some() { "Edit speed ramp" } else { "Speed ramp" });
        crate::widgets::dialog_spacing(ui);
        let before = d.params.preset;
        crate::widgets::combo("ramp-preset")
            .width(ui.available_width())
            .selected_text(d.params.preset.label())
            .show_ui(ui, |ui| {
                for p in RampPreset::ALL {
                    ui.selectable_value(&mut d.params.preset, p, p.label()).on_hover_text(p.describe());
                }
            });
        if d.params.preset != before {
            d.params = RampParams::preset(d.params.preset);
        }
        ui.label(RichText::new(d.params.preset.describe()).size(crate::style::TEXT_SMALL).color(r.text_hint));
        ui.add_space(crate::style::S4);
        crate::widgets::prop_row(ui, &theme, "Ramp", |ui| {
            crate::widgets::field(
                ui,
                egui::DragValue::new(&mut d.params.ramp_seconds)
                    .range(MIN_RAMP_SECONDS..=MAX_RAMP_SECONDS)
                    .speed(0.01)
                    .fixed_decimals(2)
                    .suffix(" s"),
            )
            .on_hover_text("How long each change of speed takes")
        });
        crate::widgets::prop_row(ui, &theme, "Speed", |ui| {
            let mut pct = d.params.target.as_f64() * 100.0;
            let resp = crate::widgets::field(
                ui,
                egui::DragValue::new(&mut pct)
                    .range(Speed::MIN * 100.0..=Speed::MAX * 100.0)
                    .speed(1.0)
                    .max_decimals(1)
                    .suffix(" %"),
            )
            .on_hover_text("The speed held in the middle (slow motion below 100 %, faster above)");
            if resp.changed() {
                d.params.target = Speed::from_f64(pct / 100.0);
            }
        });
        crate::widgets::prop_row(ui, &theme, "Hold", |ui| {
            crate::widgets::field(
                ui,
                egui::DragValue::new(&mut d.params.hold_seconds)
                    .range(0.0..=MAX_HOLD_SECONDS)
                    .speed(0.02)
                    .fixed_decimals(2)
                    .suffix(" s"),
            )
            .on_hover_text("How long the target speed is held")
        });
        ui.add_space(crate::style::S6);
        curve(ui, &theme, &d.params, d.base, fps);
        let change = d.params.timeline_change(d.base);
        let note = if change.abs() < 0.005 {
            "The clip keeps its length".to_string()
        } else if change > 0.0 {
            format!("Adds {change:.2} s; later clips move along")
        } else {
            format!("Saves {:.2} s; later clips move along", -change)
        };
        ui.label(RichText::new(note).size(crate::style::TEXT_SMALL).color(r.text_hint));
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            let button = crate::widgets::primary_button(ui, &theme, "Apply");
            if std::mem::take(&mut d.focus) {
                button.request_focus();
            }
            go = button.clicked();
            close = crate::widgets::button(ui, "Cancel").clicked();
            if d.editing.is_some() {
                remove_it = crate::widgets::danger_button(ui, &theme, "Remove ramp").clicked();
            }
        });
    });
    if modal.should_close() {
        close = true;
    }
    if go {
        app.windows.ramp.open = false;
        apply(app);
    } else if remove_it {
        app.windows.ramp.open = false;
        if let Some(id) = app.windows.ramp.editing {
            remove(app, id);
        }
    } else if close {
        app.windows.ramp.open = false;
    }
}

/// The speed curve of `params` with normal speed around it: the smooth
/// curve, and the steps the clip is cut into at `fps` (what plays).
pub fn curve(ui: &mut egui::Ui, theme: &Theme, params: &RampParams, base: Speed, fps: void_core::Rational) {
    let r = &theme.roles;
    // Room for the upper label over its line.
    let margin = if crate::looks::is_pixel() {
        20.0
    } else if crate::looks::is_own() {
        16.0
    } else {
        14.0
    };
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 96.0 + 2.0 * (margin - 12.0)), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, crate::style::RADIUS_SMALL, r.field);
    let plot = rect.shrink2(Vec2::new(8.0, margin));
    let shape = params.shape_seconds(base).max(0.05);
    let pad = (shape * 0.15).max(0.1);
    let total = shape + 2.0 * pad;
    let (b, t) = (base.as_f64(), params.target.as_f64());
    let (lo, hi) = (b.min(t).ln(), b.max(t).ln().max(b.min(t).ln() + 1e-6));
    let y = |s: f64| plot.bottom() - ((s.ln() - lo) / (hi - lo)) as f32 * plot.height();
    let x = |u: f64| plot.left() + ((u + pad) / total) as f32 * plot.width();
    // Normal speed and the target, as faint lines with labels.
    for (s, label) in [(b, base.label()), (t, params.target.label())] {
        let yy = y(s);
        p.hline(plot.x_range(), yy, Stroke::new(1.0, crate::theme::with_alpha(r.text, 0.18)));
        p.text(
            Pos2::new(rect.right() - 4.0, yy - 1.0),
            egui::Align2::RIGHT_BOTTOM,
            label,
            egui::FontId::monospace(crate::style::TEXT_MICRO),
            r.text_hint,
        );
    }
    // The steps actually played (whole frames at the project rate).
    let mut u = 0.0;
    let mut steps = vec![Pos2::new(x(-pad), y(b)), Pos2::new(x(0.0), y(b))];
    for (frames, speed) in params.pieces(base, fps, 1.0) {
        let d = frames as f64 * fps.den as f64 / fps.num as f64;
        steps.push(Pos2::new(x(u), y(speed.as_f64())));
        steps.push(Pos2::new(x(u + d), y(speed.as_f64())));
        u += d;
    }
    steps.push(Pos2::new(x(u), y(b)));
    steps.push(Pos2::new(x(shape + pad), y(b)));
    p.add(egui::Shape::line(steps, Stroke::new(1.0, crate::theme::with_alpha(r.accent, 0.45))));
    // The smooth curve the steps follow.
    let n = 120;
    let smooth: Vec<Pos2> = (0..=n)
        .map(|i| {
            let u = -pad + total * i as f64 / n as f64;
            let s = if (0.0..=shape).contains(&u) { params.speed_at(base, u) } else { b };
            Pos2::new(x(u), y(s))
        })
        .collect();
    p.add(egui::Shape::line(smooth, Stroke::new(1.5, r.accent)));
}

/// The ramp section of the properties panel, for a piece of a ramp.
pub fn properties(app: &mut EditorApp, ui: &mut egui::Ui, project: &Project, id: RampId) {
    let Some(ramp) = project.ramp(id).cloned() else { return };
    let theme = app.theme.clone();
    let r = &theme.roles;
    crate::widgets::section_with(
        ui,
        &theme,
        "Speed ramp",
        "The ramp is made of short pieces at constant speeds; it plays and exports as one clip. Edit it here, or remove it to get one clip back.",
        |_| {},
    );
    crate::widgets::value_row(
        ui,
        &theme,
        "Preset",
        format!("{} {}", ramp.params.preset.label(), ramp.params.target.label()),
    );
    crate::widgets::value_row(ui, &theme, "Ramp", format!("{:.2} s", ramp.params.ramp_seconds));
    crate::widgets::value_row(ui, &theme, "Hold", format!("{:.2} s", ramp.params.hold_seconds));
    ui.add_space(crate::style::S4);
    curve(ui, &theme, &ramp.params, ramp.base, project.frame_rate);
    ui.horizontal(|ui| {
        if crate::widgets::button(ui, "Edit…").on_hover_text("Change the preset, lengths or speed (Shift+R)").clicked()
        {
            open(app);
        }
        if ui
            .button(RichText::new("Remove").color(r.danger))
            .on_hover_text("One clip at the base speed again")
            .clicked()
        {
            remove(app, id);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{Rational, Source, SourceAudio, SourceVideo};

    /// One 10 s clip (video + one audio stream) at 0 s; (project, video, audio).
    fn project() -> (Project, ClipId, ClipId) {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let s = p.add_source(Source {
            id: 0,
            path: "a.mp4".into(),
            name: "a".into(),
            duration: Time::from_seconds(10.0),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: Rational::new(60, 1),
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: vec![SourceAudio { stream: 1, channels: 2, sample_rate: 48000, title: None }],
            fingerprint: None,
        });
        let ids = p.place_source(s, Time::ZERO);
        (p, ids[0], ids[1])
    }

    #[test]
    fn the_target_prefers_selected_video_under_the_playhead() {
        let (p, v, a) = project();
        let none = BTreeSet::new();
        assert_eq!(target(&p, &none, Time::from_seconds(1.0)), Some(v), "the video under the playhead");
        assert_eq!(target(&p, &none, Time::from_seconds(99.0)), None);
        let audio: BTreeSet<ClipId> = [a].into_iter().collect();
        assert_eq!(target(&p, &audio, Time::from_seconds(99.0)), Some(a), "a selected audio clip");
        let both: BTreeSet<ClipId> = [a, v].into_iter().collect();
        assert_eq!(target(&p, &both, Time::from_seconds(1.0)), Some(v));
    }
}

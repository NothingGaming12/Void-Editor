//! Properties of shape clips: kind, colours, outline, corner radius, shadow,
//! In/Out animation and saved styles.
//!
//! Every change is applied live to **all selected shapes** (each from its own
//! content: only the fields you touched change) and the gesture becomes one
//! undo step.

use crate::app::EditorApp;
use crate::text_props::{Change, color_button, row};
use egui::RichText;
use void_core::{AnimKind, Clip, ClipId, Project, ShapeClip, ShapeKind, ShapeShadow, ShapeStylePreset, TextAnim};

/// Undo label of every shape edit (they merge into one step per gesture).
const LABEL: &str = "Edit shape";

/// Copy each field of `new` that differs from `orig` onto `target`: how a
/// multi-selection changes one thing on all shapes. Geometry is never copied.
pub fn apply_diff(orig: &ShapeClip, new: &ShapeClip, target: &mut ShapeClip) {
    macro_rules! field {
        ($($path:tt)+) => {
            if new.$($path)+ != orig.$($path)+ {
                target.$($path)+ = new.$($path)+;
            }
        };
    }
    field!(kind);
    field!(style.fill);
    field!(style.outline);
    field!(style.outline_width);
    field!(style.radius);
    field!(style.shadow);
    field!(style.both_ends);
    field!(style.dim);
    field!(anim_in.kind);
    field!(anim_in.seconds);
    field!(anim_in.distance);
    field!(anim_out.kind);
    field!(anim_out.seconds);
    field!(anim_out.distance);
}

/// The shape clips among `ids`.
pub fn shape_ids(project: &Project, ids: impl IntoIterator<Item = ClipId>) -> Vec<ClipId> {
    ids.into_iter().filter(|id| project.clip(*id).is_some_and(|(_, c)| c.is_shape())).collect()
}

fn percent(ui: &mut egui::Ui, v: &mut f32, tip: &str) -> Change {
    let mut pct = *v * 100.0;
    let resp = crate::widgets::field(
        ui,
        egui::DragValue::new(&mut pct).range(0.0..=100.0).speed(0.5).max_decimals(0).suffix(" %"),
    );
    let ch = Change::of_drag(&resp);
    resp.on_hover_text(tip);
    if ch != Change::None {
        *v = pct / 100.0;
    }
    ch
}

fn pixels(ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, tip: &str) -> Change {
    let resp =
        crate::widgets::field(ui, egui::DragValue::new(v).range(range).speed(0.25).max_decimals(1).suffix(" px"));
    let ch = Change::of_drag(&resp);
    resp.on_hover_text(tip);
    ch
}

/// The shape section of the properties panel for the selection; `clip` is the
/// first selected shape (it supplies the values shown).
pub fn show(app: &mut EditorApp, ui: &mut egui::Ui, clip: &Clip) {
    let Some(original) = clip.shape.as_ref().filter(|_| clip.is_shape()) else { return };
    let targets = shape_ids(&app.project, app.selection.iter().copied());
    let theme = app.theme.clone();
    let r = theme.roles.clone();
    let hint = r.text_hint;
    let mut sc = original.clone();
    let mut change = Change::None;
    let mut opacity = clip.transform.opacity;
    let mut opacity_change = Change::None;
    let mut previewed = None;
    let mut chosen: Option<ShapeStylePreset> = None;
    let mut delete: Option<String> = None;

    if targets.len() > 1 {
        ui.label(
            RichText::new(format!("Editing {} shapes together", targets.len()))
                .size(crate::style::TEXT_SMALL)
                .color(hint),
        );
    }
    crate::widgets::section(ui, &theme, "Shape");
    row(ui, "Type", hint, |ui| {
        let mut kind = sc.kind;
        crate::widgets::combo("shape-kind").width(150.0).selected_text(kind.label()).show_ui(ui, |ui| {
            for k in ShapeKind::ALL {
                ui.selectable_value(&mut kind, k, k.label());
            }
        });
        if kind != sc.kind {
            sc.kind = kind;
            change.merge(Change::Done);
        }
    });
    let kind = sc.kind;
    let st = &mut sc.style;
    if kind.has_fill() {
        row(ui, "Fill", hint, |ui| {
            let mut filled = st.fill[3] > 0;
            if crate::widgets::checkbox(ui, &mut filled, "").on_hover_text("No fill when off").changed() {
                st.fill[3] = if filled { 110 } else { 0 };
                change.merge(Change::Done);
            }
            ui.add_enabled_ui(filled, |ui| change.merge(color_button(ui, "shape-fill", &mut st.fill)));
        });
    }
    row(ui, if kind.is_line() { "Colour" } else { "Outline" }, hint, |ui| {
        change.merge(color_button(ui, "shape-outline", &mut st.outline));
    });
    row(ui, if kind.is_line() { "Thickness" } else { "Outline width" }, hint, |ui| {
        change.merge(pixels(ui, &mut st.outline_width, 0.0..=void_core::ShapeStyle::MAX_WIDTH, "In project pixels"));
    });
    if kind.has_radius() {
        row(ui, "Corner radius", hint, |ui| {
            change.merge(percent(ui, &mut st.radius, "0 is sharp, 100 a pill"));
        });
    }
    if kind == ShapeKind::Arrow {
        row(ui, "Arrowheads", hint, |ui| {
            let mut both = st.both_ends;
            if crate::widgets::segmented(ui, &theme, &mut both, &[(true, "Both ends"), (false, "End only")]) {
                st.both_ends = both;
                change.merge(Change::Done);
            }
        });
    }
    if kind == ShapeKind::Highlight {
        row(ui, "Dim outside", hint, |ui| {
            change.merge(percent(ui, &mut st.dim, "How dark everything outside the box gets"));
        });
    }
    if kind != ShapeKind::Highlight {
        crate::widgets::section(ui, &theme, "Shadow");
        row(ui, "Drop shadow", hint, |ui| {
            let mut on = st.shadow.is_some();
            if crate::widgets::checkbox(ui, &mut on, "").changed() {
                st.shadow = on.then(ShapeShadow::default);
                change.merge(Change::Done);
            }
            if let Some(sh) = st.shadow.as_mut() {
                change.merge(color_button(ui, "shape-shadow", &mut sh.color));
            }
        });
        if let Some(sh) = st.shadow.as_mut() {
            row(ui, "Offset", hint, |ui| {
                change.merge(pixels(ui, &mut sh.dy, -400.0..=400.0, "Down"));
                change.merge(pixels(ui, &mut sh.dx, -400.0..=400.0, "Right"));
            });
            row(ui, "Softness", hint, |ui| {
                change.merge(pixels(ui, &mut sh.blur, 0.0..=200.0, "How soft the edge is"));
            });
        }
    }
    crate::widgets::section(ui, &theme, "Opacity");
    row(ui, "Opacity", hint, |ui| {
        let resp = crate::widgets::field(
            ui,
            egui::DragValue::new(&mut opacity)
                .range(0.0..=1.0)
                .speed(0.01)
                .custom_formatter(|v, _| format!("{:.0} %", v * 100.0)),
        );
        opacity_change = Change::of_drag(&resp);
    });

    crate::widgets::section(ui, &theme, "Animation").on_hover_text(
        "How the shape arrives and leaves. Wipe draw: a line or arrow draws itself from start to end, a box outlines itself",
    );
    for (label, intro) in [("In", true), ("Out", false)] {
        let a = if intro { &mut sc.anim_in } else { &mut sc.anim_out };
        row(ui, label, hint, |ui| {
            let mut seconds = a.seconds;
            ui.add_enabled_ui(!a.is_none(), |ui| {
                let resp = crate::widgets::field(
                    ui,
                    egui::DragValue::new(&mut seconds)
                        .range(0.05..=TextAnim::MAX_SECONDS)
                        .speed(0.01)
                        .fixed_decimals(2)
                        .suffix(" s"),
                );
                if resp.changed() {
                    a.seconds = seconds;
                    change.merge(Change::Live);
                }
                resp.on_hover_text("Length of the animation");
            });
            let mut kind = a.kind;
            crate::widgets::combo(("shape-anim", label)).width(110.0).selected_text(kind.label()).show_ui(ui, |ui| {
                for k in AnimKind::SHAPES {
                    ui.selectable_value(&mut kind, k, k.label());
                }
            });
            if kind != a.kind {
                a.set_kind(kind);
                change.merge(Change::Done);
                previewed = (kind != AnimKind::None).then_some(intro);
            }
        });
        change.merge(crate::text_props::distance_row(ui, &theme, label, a));
    }

    // Saved looks (settings.toml).
    crate::widgets::section(ui, &theme, "Styles")
        .on_hover_text("Save the type, colours, outline, shadow and animations under a name, and apply them later");
    let saved = app.settings.shape_styles.clone();
    if !saved.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for preset in &saved {
                let resp = ui
                    .button(preset.name.as_str())
                    .on_hover_text(format!("Apply \"{}\" to the selected shapes (right-click: delete)", preset.name));
                if resp.clicked() {
                    chosen = Some(preset.clone());
                }
                crate::widgets::context_menu(&resp, |ui| {
                    if crate::widgets::button(ui, "Delete style").clicked() {
                        delete = Some(preset.name.clone());
                        ui.close();
                    }
                });
            }
        });
    }
    let name_id = ui.make_persistent_id("shape-style-name");
    let mut name: String = ui.data_mut(|d| d.get_temp(name_id).unwrap_or_default());
    let mut save = false;
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut name).desired_width(110.0).hint_text("Name"));
        save = crate::widgets::add_button_enabled(ui, !name.trim().is_empty(), egui::Button::new("Save as style"))
            .on_hover_text("Keep this shape's look as your own style")
            .clicked();
    });
    ui.data_mut(|d| d.insert_temp(name_id, if save { String::new() } else { name.clone() }));

    // Apply what changed to every selected shape as one live edit.
    let mut edited: Option<Project> = None;
    if change != Change::None && sc != *original {
        let mut p = app.project.clone();
        p.update_shapes(&targets, |s| apply_diff(original, &sc, s));
        if kind != original.kind {
            app.settings.shape_kind = kind;
            app.settings.save();
        }
        edited = Some(p);
    }
    if opacity_change != Change::None && opacity != clip.transform.opacity {
        let mut p = edited.take().unwrap_or_else(|| app.project.clone());
        for id in &targets {
            if let Some((_, c)) = p.clip(*id) {
                let t = void_core::Transform { opacity, ..c.transform };
                p.set_transform(*id, t);
            }
        }
        edited = Some(p);
        change.merge(opacity_change);
    }
    if let Some(preset) = chosen {
        let mut p = edited.take().unwrap_or_else(|| app.project.clone());
        p.update_shapes(&targets, |s| *s = preset.apply(s));
        edited = Some(p);
        change = Change::Done;
    }
    match edited {
        Some(p) => app.apply_live(LABEL, p, change == Change::Done),
        None if !ui.input(|i| i.pointer.any_down()) => app.finish_live(LABEL),
        None => {}
    }
    if save {
        app.save_shape_style(name.trim(), &sc);
    }
    if let Some(n) = delete {
        app.settings.shape_styles.retain(|s| s.name != n);
        app.settings.save();
    }
    if let Some(intro) = previewed {
        app.preview_text_anim(clip.id, intro);
    }
}

impl EditorApp {
    /// Keep a shape's look under `name` (replacing a style of that name).
    pub fn save_shape_style(&mut self, name: &str, shape: &ShapeClip) {
        let preset = ShapeStylePreset::from_shape(name, shape);
        self.settings.shape_styles.retain(|s| s.name != name);
        self.settings.shape_styles.push(preset);
        self.settings.save();
        self.status = Some(format!("Saved shape style \"{name}\""));
    }

    /// Add a shape at the playhead on the next free layer (above V1, like
    /// text), of the kind used last, and select it.
    pub fn add_shape(&mut self) {
        let at = self.player.position();
        let len = void_core::Time::from_seconds(void_core::DEFAULT_SHAPE_SECONDS);
        let shape = ShapeClip::new(self.settings.shape_kind);
        let mut created = None;
        self.edit("Add shape", |p| {
            created = Some(p.add_shape(shape.clone(), at, len, 1));
            true
        });
        if let Some(id) = created {
            self.selection = [id].into_iter().collect();
            self.status = Some("Shape added: drag it on the preview, change it in the properties panel".into());
        }
    }

    /// Copy the selected shape and text clips.
    pub fn copy_clips(&mut self) {
        let copied: Vec<_> = self
            .selection
            .iter()
            .filter_map(|id| Some((self.project.video_index_of(*id)?, self.project.clip(*id)?.1.clone())))
            .filter(|(_, c)| c.is_synthetic())
            .collect();
        if copied.is_empty() {
            self.status = Some("Nothing to copy: select a shape or a text clip".into());
            return;
        }
        self.status = Some(format!("Copied {} clip{}", copied.len(), if copied.len() == 1 { "" } else { "s" }));
        self.tools.clip_clipboard = copied;
    }

    /// Paste the copied clips with the earliest at the playhead.
    pub fn paste_clips(&mut self) {
        let at = self.player.position();
        self.paste_at(at, "Paste");
    }

    /// Paste a copy of the selected shape and text clips right after the
    /// selection (one undo step).
    pub fn duplicate_clips(&mut self) {
        let sel: Vec<_> = self
            .selection
            .iter()
            .filter_map(|id| Some((self.project.video_index_of(*id)?, self.project.clip(*id)?.1.clone())))
            .filter(|(_, c)| c.is_synthetic())
            .collect();
        let Some(end) = sel.iter().map(|(_, c)| c.end()).max() else {
            self.status = Some("Nothing to duplicate: select a shape or a text clip".into());
            return;
        };
        self.tools.clip_clipboard = sel;
        self.paste_at(end, "Duplicate");
    }

    fn paste_at(&mut self, at: void_core::Time, label: &str) {
        if self.tools.clip_clipboard.is_empty() {
            self.status = Some("Nothing copied yet".into());
            return;
        }
        let clips = self.tools.clip_clipboard.clone();
        let mut created = vec![];
        self.edit(label, |p| {
            created = p.paste_synthetic(&clips, at);
            !created.is_empty()
        });
        if !created.is_empty() {
            self.selection = created.into_iter().collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{Project, Rational, Time};

    fn t(s: f64) -> Time {
        Time::from_seconds(s)
    }

    #[test]
    fn a_multi_selection_changes_only_the_touched_field_on_each_shape() {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let mut a = ShapeClip::new(ShapeKind::Rectangle);
        a.style.outline_width = 3.0;
        let mut b = ShapeClip::new(ShapeKind::Ellipse);
        b.style.outline = [1, 2, 3, 255];
        let (ia, ib) = (p.add_shape(a.clone(), t(0.0), t(2.0), 1), p.add_shape(b.clone(), t(0.0), t(2.0), 1));
        // The panel shows `a` and the user changes its outline width and the
        // In preset: both shapes get exactly those two things.
        let mut edited = a.clone();
        edited.style.outline_width = 14.0;
        edited.anim_in.kind = AnimKind::Wipe;
        assert!(p.update_shapes(&[ia, ib], |s| apply_diff(&a, &edited, s)));
        let (na, nb) = (p.clip(ia).unwrap().1.shape.clone().unwrap(), p.clip(ib).unwrap().1.shape.clone().unwrap());
        assert_eq!((na.style.outline_width, nb.style.outline_width), (14.0, 14.0));
        assert_eq!((na.anim_in.kind, nb.anim_in.kind), (AnimKind::Wipe, AnimKind::Wipe));
        assert_eq!((na.kind, nb.kind), (ShapeKind::Rectangle, ShapeKind::Ellipse), "kinds untouched");
        assert_eq!(nb.style.outline, [1, 2, 3, 255], "the other shape keeps its own colour");
        // Geometry is never part of a panel edit.
        let mut moved = edited.clone();
        moved.a = [0.9, 0.9];
        let mut target = nb.clone();
        apply_diff(&edited, &moved, &mut target);
        assert_eq!(target.a, nb.a);
    }

    #[test]
    fn saved_styles_apply_to_every_selected_shape() {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let ids: Vec<_> =
            (0..2).map(|i| p.add_shape(ShapeClip::new(ShapeKind::Line), t(i as f64), t(1.0), 1)).collect();
        let mut look = ShapeClip::new(ShapeKind::Arrow);
        look.style.outline = [10, 20, 30, 255];
        look.style.both_ends = true;
        let preset = ShapeStylePreset::from_shape("Mine", &look);
        p.update_shapes(&ids, |s| *s = preset.apply(s));
        for id in ids {
            let s = p.clip(id).unwrap().1.shape.clone().unwrap();
            assert_eq!((s.kind, s.style.outline, s.style.both_ends), (ShapeKind::Arrow, [10, 20, 30, 255], true));
        }
    }

    #[test]
    fn shape_ids_keeps_only_shapes() {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let s = p.add_shape(ShapeClip::new(ShapeKind::Ellipse), t(0.0), t(1.0), 1);
        let x = p.add_text(void_core::TextClip::new("hi"), t(0.0), t(1.0), 1);
        assert_eq!(shape_ids(&p, [s, x, 9999]), vec![s]);
    }
}

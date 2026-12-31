//! Colour correction in the properties panel of a video or image clip (the
//! "Color" section), LUT import, and the Copy / Paste color actions.
//!
//! No keyframes. A slider edit applies to every selected video or image
//! clip, changing only that field (each clip keeps its other values), and the
//! gesture is one undo step. **Before / after** only bypasses the grade in the
//! preview (`EditorApp::grade_bypass`); export always applies it. The maths
//! lives in `void_core::grade` and the layer shader.

use crate::app::EditorApp;
use std::path::{Path, PathBuf};
use void_core::{Clip, ColorGrade, LutId, LutUse, Project, StreamRef};

/// Undo label of every slider edit (they merge into one step per gesture).
const LABEL: &str = "Edit color";

/// The sliders: label, tooltip, range, drag speed, and how to read and
/// write one in a grade. Exposure is shown in stops, the rest in percent.
struct Slider {
    label: &'static str,
    tip: &'static str,
    /// Display units per stored unit (100 for percent, 1 for stops).
    scale: f32,
    suffix: &'static str,
    decimals: usize,
    get: fn(&ColorGrade) -> f32,
    set: fn(&mut ColorGrade, f32),
}

const SLIDERS: [Slider; 11] = [
    Slider {
        label: "Exposure",
        tip: "Brightness in stops (applied in linear light)",
        scale: 1.0,
        suffix: " EV",
        decimals: 2,
        get: |g| g.exposure,
        set: |g, v| g.exposure = v,
    },
    Slider {
        label: "Brightness",
        tip: "Move every tone up or down by the same step",
        scale: 100.0,
        suffix: " %",
        decimals: 0,
        get: |g| g.brightness,
        set: |g, v| g.brightness = v,
    },
    Slider {
        label: "Contrast",
        tip: "Push the picture away from mid grey",
        scale: 100.0,
        suffix: " %",
        decimals: 0,
        get: |g| g.contrast,
        set: |g, v| g.contrast = v,
    },
    Slider {
        label: "Gamma",
        tip: "Brighten or darken the mid tones; black and white stay",
        scale: 100.0,
        suffix: " %",
        decimals: 0,
        get: |g| g.gamma,
        set: |g, v| g.gamma = v,
    },
    Slider {
        label: "Saturation",
        tip: "How colourful everything is (-100 % is black and white)",
        scale: 100.0,
        suffix: " %",
        decimals: 0,
        get: |g| g.saturation,
        set: |g, v| g.saturation = v,
    },
    Slider {
        label: "Vibrance",
        tip: "Like saturation, but lifts dull colours more than strong ones",
        scale: 100.0,
        suffix: " %",
        decimals: 0,
        get: |g| g.vibrance,
        set: |g, v| g.vibrance = v,
    },
    Slider {
        label: "Hue",
        tip: "Turn every colour around the colour wheel",
        scale: 1.0,
        suffix: "°",
        decimals: 0,
        get: |g| g.hue,
        set: |g, v| g.hue = v,
    },
    Slider {
        label: "Temperature",
        tip: "Cool (blue) to warm (orange) white balance",
        scale: 100.0,
        suffix: " %",
        decimals: 0,
        get: |g| g.temperature,
        set: |g, v| g.temperature = v,
    },
    Slider {
        label: "Tint",
        tip: "Green to magenta white balance",
        scale: 100.0,
        suffix: " %",
        decimals: 0,
        get: |g| g.tint,
        set: |g, v| g.tint = v,
    },
    Slider {
        label: "Highlights",
        tip: "Darken (recover) or brighten the bright parts",
        scale: 100.0,
        suffix: " %",
        decimals: 0,
        get: |g| g.highlights,
        set: |g, v| g.highlights = v,
    },
    Slider {
        label: "Shadows",
        tip: "Lift or deepen the dark parts",
        scale: 100.0,
        suffix: " %",
        decimals: 0,
        get: |g| g.shadows,
        set: |g, v| g.shadows = v,
    },
];

/// The clips the Color controls act on: selected video and image clips.
fn targets(
    project: &void_core::Project,
    selection: &std::collections::BTreeSet<void_core::ClipId>,
) -> Vec<void_core::ClipId> {
    selection
        .iter()
        .copied()
        .filter(|id| project.clip(*id).is_some_and(|(_, c)| c.stream == StreamRef::Video && !c.is_text()))
        .collect()
}

pub fn show(app: &mut EditorApp, ui: &mut egui::Ui, clip: &Clip) {
    let r = app.theme.roles.clone();
    let theme = app.theme.clone();
    let ids = targets(&app.project, &app.selection);
    let grade = clip.color.unwrap_or_default();
    crate::widgets::section_with(
        ui,
        &theme,
        "Color",
        "Per-clip colour correction. Copy / paste it from the Edit menu.",
        |ui| {
            let reset =
                crate::widgets::add_button_enabled(ui, clip.color.is_some(), egui::Button::new("Reset").small());
            if reset.on_hover_text("Remove the colour correction (and LUT)").clicked() {
                let ids = ids.clone();
                app.edit("Reset color", |p| p.set_color(&ids, None));
            }
            if let Some(g) = clip.color {
                let mut on = !g.off;
                let tip = "Use this clip's colour correction (off keeps the settings)";
                if crate::widgets::checkbox(ui, &mut on, "On").on_hover_text(tip).changed() {
                    let ids = ids.clone();
                    app.edit(if on { "Turn color on" } else { "Turn color off" }, |p| {
                        p.update_color(&ids, |mut g| {
                            g.off = !on;
                            g
                        })
                    });
                }
            }
            let on = app.preview.grade_bypass;
            let label = if on { "Before" } else { "After" };
            if ui
                .selectable_label(on, label)
                .on_hover_text("Show the picture without colour correction in the preview (export is unaffected)")
                .clicked()
            {
                app.preview.grade_bypass = !app.preview.grade_bypass;
            }
        },
    );
    if ids.len() > 1 {
        crate::widgets::hint(ui, &theme, format!("Editing {} clips together", ids.len()));
    }

    // Sliders: report which one changed and whether the gesture is over.
    let mut edit: Option<(usize, f32, bool)> = None;
    for (i, s) in SLIDERS.iter().enumerate() {
        ui.horizontal(|ui| {
            crate::widgets::row_label(ui, s.label, r.text_hint);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let max = match s.label {
                    "Exposure" => void_core::grade::MAX_EXPOSURE,
                    "Hue" => void_core::grade::MAX_HUE,
                    _ => 1.0,
                } * s.scale;
                let mut v = (s.get)(&grade) * s.scale;
                let resp = crate::widgets::field(
                    ui,
                    egui::DragValue::new(&mut v)
                        .range(-max..=max)
                        .speed(if i == 0 { 0.01 } else { 0.4 })
                        .fixed_decimals(s.decimals)
                        .suffix(s.suffix),
                );
                if resp.double_clicked() {
                    edit = Some((i, 0.0, true));
                } else if resp.changed() || resp.drag_stopped() || resp.lost_focus() {
                    edit = Some((i, v / s.scale, !resp.dragged() && !resp.has_focus()));
                }
                resp.on_hover_text(format!("{} (double-click to reset)", s.tip));
            });
        });
    }
    let mut mono = grade.mono;
    let tip = "Remove the colour; the sliders above still set how bright each colour comes out";
    if crate::widgets::checkbox(ui, &mut mono, "Black and white").on_hover_text(tip).changed() {
        let ids = ids.clone();
        app.edit("Black and white", |p| {
            p.update_color(&ids, |mut g| {
                g.mono = mono;
                g
            })
        });
    }
    lut_rows(app, ui, clip, &ids);

    if let Some((i, value, done)) = edit {
        let mut p = app.project.clone();
        p.update_color(&ids, |mut g| {
            (SLIDERS[i].set)(&mut g, value);
            g
        });
        app.apply_live(LABEL, p, done);
    } else if !ui.input(|i| i.pointer.any_down()) {
        app.finish_live(LABEL);
    }
}

fn lut_rows(app: &mut EditorApp, ui: &mut egui::Ui, clip: &Clip, ids: &[void_core::ClipId]) {
    let r = app.theme.roles.clone();
    let theme = app.theme.clone();
    let current = clip.color.and_then(|g| g.lut);
    let name = |app: &EditorApp, id: LutId| app.project.lut(id).map_or("(missing)".to_string(), |l| l.name.clone());
    let mut choose: Option<Option<LutId>> = None;
    crate::widgets::prop_row(ui, &theme, "LUT", |ui| {
        if crate::widgets::small_button(ui, "Import…").on_hover_text("Load a .cube 3D LUT").clicked() {
            choose_lut_file(&mut app.dialogs, &app.settings);
        }
        let shown = current.map_or("None".to_string(), |u| name(app, u.id));
        crate::widgets::combo("lut_choice").selected_text(shown).width(110.0).show_ui(ui, |ui| {
            if ui.selectable_label(current.is_none(), "None").clicked() {
                choose = Some(None);
            }
            for l in &app.project.luts {
                if ui.selectable_label(current.is_some_and(|u| u.id == l.id), &l.name).clicked() {
                    choose = Some(Some(l.id));
                }
            }
        });
    });
    if let Some(pick) = choose {
        let ids = ids.to_vec();
        let intensity = current.map_or(1.0, |u| u.intensity);
        if let Some(id) = pick {
            warm(&app.project, id);
        }
        app.edit("Set LUT", |p| {
            p.update_color(&ids, |mut g| {
                g.lut = pick.map(|id| LutUse { id, intensity });
                g
            })
        });
    }
    let Some(use_) = current else { return };
    if app.project.offline_luts().contains(&use_.id) {
        ui.horizontal(|ui| {
            crate::widgets::status_dot(ui, r.danger, "LUT file missing");
            if crate::widgets::small_button(ui, "Locate…").clicked() {
                let start = app.settings.lut_folder.clone();
                app.dialogs.show(crate::file_dialog::Purpose::LocateLut(use_.id), move || {
                    crate::file_dialog::open_file("Locate LUT", Some(("LUT", &["cube"])), start.as_deref())
                        .into_iter()
                        .collect()
                });
            }
        });
    }
    let mut v = use_.intensity;
    if crate::key_props::percent(ui, "Intensity", &mut v, "How much of the LUT's look is mixed in", r.text_hint) {
        let ids = ids.to_vec();
        let mut p = app.project.clone();
        p.update_color(&ids, |mut g| {
            if let Some(l) = &mut g.lut {
                l.intensity = v;
            }
            g
        });
        app.apply_live("Edit LUT intensity", p, false);
    } else if !ui.input(|i| i.pointer.any_down()) {
        app.finish_live("Edit LUT intensity");
    }
}

/// Parse a LUT now, so the first frame that uses it doesn't pay for reading it.
fn warm(project: &void_core::Project, id: LutId) {
    if let Some(l) = project.lut(id) {
        let _ = void_core::lut::load_cached(&l.path);
    }
}

fn choose_lut_file(dialogs: &mut crate::file_dialog::Dialogs, settings: &crate::settings::Settings) {
    let start = settings.lut_folder.clone();
    dialogs.show(crate::file_dialog::Purpose::ImportLut, move || {
        crate::file_dialog::open_file("Import LUT", Some(("3D LUT", &["cube"])), start.as_deref()).into_iter().collect()
    });
}

/// Where a project's LUT copies live: `<project folder>/media/luts/` (an
/// unsaved project uses the app data folder).
pub fn luts_dir(project_file: Option<&Path>) -> PathBuf {
    crate::tts::media_dir(project_file).join("luts")
}

/// A file name in `dir` that doesn't exist yet: `name.cube`, `name-2.cube`, …
fn unique_in(dir: &Path, file_name: &std::ffi::OsStr) -> PathBuf {
    let stem = Path::new(file_name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    crate::fs_util::unique_path(dir, &stem, "cube")
}

impl EditorApp {
    /// A `.cube` file was chosen: check it parses, copy it into the project's
    /// media folder (kept in place if the copy fails), add it to the project
    /// and apply it to the selected clips, as one undo step "Import LUT".
    pub(crate) fn import_lut(&mut self, chosen: &Path) {
        let text = match std::fs::read_to_string(chosen) {
            Ok(t) => t,
            Err(e) => {
                self.status = Some(format!("{}: {e}", chosen.display()));
                return;
            }
        };
        if let Err(e) = void_core::lut::parse_cube(&text) {
            self.status = Some(format!("{}: {e}", chosen.file_name().unwrap_or_default().to_string_lossy()));
            return;
        }
        if let Some(dir) = chosen.parent() {
            self.settings.lut_folder = Some(dir.to_path_buf());
            self.settings.save();
        }
        let dir = luts_dir(self.session.path.as_deref());
        let copy = std::fs::create_dir_all(&dir)
            .ok()
            .map(|_| unique_in(&dir, chosen.file_name().unwrap_or_default()))
            .filter(|dest| std::fs::copy(chosen, dest).is_ok());
        let path = copy.unwrap_or_else(|| chosen.to_path_buf());
        let path = void_core::file::canonical(&path).unwrap_or(path);
        let name = chosen.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "LUT".into());
        let fingerprint = void_core::Fingerprint::of(&path).ok();
        let ids = targets(&self.project, &self.selection);
        let mut added = None;
        self.edit("Import LUT", |p| {
            let id = p.add_lut(&name, path.clone(), fingerprint);
            added = Some(id);
            p.update_color(&ids, |mut g| {
                g.lut = Some(LutUse { id, intensity: 1.0 });
                g
            });
            true
        });
        if let Some(id) = added {
            warm(&self.project, id);
            self.status = Some(format!("Added LUT {name}"));
        }
    }

    /// An offline LUT was located: point its entry at the chosen file.
    pub(crate) fn locate_lut(&mut self, id: LutId, chosen: &Path) {
        if let Err(e) = std::fs::read_to_string(chosen)
            .map_err(|e| e.to_string())
            .and_then(|t| void_core::lut::parse_cube(&t).map(|_| ()))
        {
            self.status = Some(format!("{}: {e}", chosen.display()));
            return;
        }
        let old = self.project.lut(id).map(|l| l.path.clone());
        let fp = void_core::Fingerprint::of(chosen).ok();
        let path = chosen.to_path_buf();
        self.edit("Relink LUT", |p| {
            let Some(l) = p.luts.iter_mut().find(|l| l.id == id) else { return false };
            l.path = path;
            l.fingerprint = fp;
            true
        });
        if let Some(old) = old {
            void_core::lut::forget(&old);
        }
        void_core::lut::forget(chosen);
        warm(&self.project, id);
    }

    /// Copy the colour grade of the first selected video clip (else the one
    /// under the playhead) so Paste color can put it on other clips.
    pub fn copy_color(&mut self) {
        let video = |app: &EditorApp, id: &void_core::ClipId| {
            app.project.clip(*id).is_some_and(|(_, c)| c.stream == StreamRef::Video && !c.is_text())
        };
        let from = self.speed_targets().into_iter().find(|id| video(self, id));
        let Some(clip) = from.and_then(|id| self.project.clip(id)).map(|(_, c)| c.clone()) else {
            self.status = Some("Select a video clip to copy its color".into());
            return;
        };
        self.tools.color_clipboard = Some(clip.color.unwrap_or_default());
        self.status = Some(if clip.color.is_some() { "Color copied" } else { "Color copied (no correction)" }.into());
    }

    /// Put the copied grade on every selected video and image clip: one undo
    /// step, "Paste color".
    pub fn paste_color(&mut self) {
        let Some(grade) = self.tools.color_clipboard else {
            self.status = Some("Nothing copied: use Copy color first".into());
            return;
        };
        let ids = targets(&self.project, &self.selection);
        if ids.is_empty() {
            self.status = Some("Select the clips to paste the color onto".into());
            return;
        }
        let grade = paste_grade(&self.project, grade);
        let n = ids.len();
        self.edit("Paste color", |p| p.set_color(&ids, grade));
        self.status = Some(format!("Color pasted on {n} clip{}", if n == 1 { "" } else { "s" }));
    }

    /// Before / after: bypass colour correction in the preview.
    pub fn toggle_color_bypass(&mut self) {
        self.preview.grade_bypass = !self.preview.grade_bypass;
        self.status = Some(
            if self.preview.grade_bypass { "Color correction off in the preview" } else { "Color correction on" }
                .into(),
        );
    }
}

/// The grade to paste: a LUT the project doesn't know (copied from another
/// project) is dropped.
fn paste_grade(project: &Project, mut g: ColorGrade) -> Option<ColorGrade> {
    if g.lut.is_some_and(|l| project.lut(l.id).is_none()) {
        g.lut = None;
    }
    Some(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::Rational;

    #[test]
    fn sliders_read_and_write_their_own_field() {
        let mut g = ColorGrade::default();
        for (i, s) in SLIDERS.iter().enumerate() {
            (s.set)(&mut g, 0.1 * (i + 1) as f32);
        }
        for (i, s) in SLIDERS.iter().enumerate() {
            assert!(((s.get)(&g) - 0.1 * (i + 1) as f32).abs() < 1e-6, "{}", s.label);
        }
        let labels: Vec<_> = SLIDERS.iter().map(|s| s.label).collect();
        assert_eq!(
            labels,
            [
                "Exposure",
                "Brightness",
                "Contrast",
                "Gamma",
                "Saturation",
                "Vibrance",
                "Hue",
                "Temperature",
                "Tint",
                "Highlights",
                "Shadows"
            ]
        );
    }

    #[test]
    fn paste_drops_a_lut_the_project_does_not_have() {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let known = p.add_lut("a", "/a.cube".into(), None);
        let g = ColorGrade { exposure: 1.0, lut: Some(LutUse { id: known, intensity: 0.5 }), ..Default::default() };
        assert_eq!(paste_grade(&p, g), Some(g));
        let stray = ColorGrade { lut: Some(LutUse { id: 12345, intensity: 1.0 }), ..g };
        assert_eq!(paste_grade(&p, stray).unwrap().lut, None);
    }

    #[test]
    fn luts_are_copied_next_to_the_project_with_unique_names() {
        let dir = std::env::temp_dir().join(format!("void-lutdir-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = unique_in(&dir, std::ffi::OsStr::new("Look.CUBE"));
        assert_eq!(a.file_name().unwrap(), "Look.cube");
        std::fs::write(&a, "x").unwrap();
        assert_eq!(unique_in(&dir, std::ffi::OsStr::new("Look.cube")).file_name().unwrap(), "Look-2.cube");
        assert_eq!(luts_dir(Some(Path::new("/p/a.void"))), Path::new("/p/media/luts"));
        std::fs::remove_dir_all(&dir).ok();
    }
}

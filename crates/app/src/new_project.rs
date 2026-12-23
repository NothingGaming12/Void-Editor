//! The New Project dialog (name, folder, resolution, frame rate), also used
//! to change the current project's resolution and frame rate.
//!
//! Create makes `<folder>/<name>/<name>.void`, saves the empty project there
//! and opens it (after the unsaved-changes prompt, see [`Pending::Create`]).

use crate::app::EditorApp;
use crate::session::Pending;
use egui::RichText;
use std::path::PathBuf;
use void_core::Rational;

/// Common sizes; the last entry of the dropdown is "Custom".
pub const RESOLUTIONS: &[(&str, u32, u32)] = &[
    ("1920×1080 (1080p)", 1920, 1080),
    ("2560×1440 (1440p)", 2560, 1440),
    ("3840×2160 (4K)", 3840, 2160),
    ("1280×720 (720p)", 1280, 720),
    ("1080×1920 (vertical, Shorts)", 1080, 1920),
    ("1440×2560 (vertical)", 1440, 2560),
];
pub const FRAME_RATES: &[i64] = &[24, 25, 30, 50, 60, 120];
/// The NTSC rates offered after [`FRAME_RATES`]: each × 1000/1001 (23.976,
/// 29.97, 59.94, 119.88).
pub const NTSC_RATES: &[i64] = &[24, 30, 60, 120];

/// A validated request to create a project.
#[derive(Clone, Debug, PartialEq)]
pub struct NewProjectSpec {
    /// The folder chosen in the dialog (the project gets a subfolder in it).
    pub parent: PathBuf,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: i64,
    /// `fps` × 1000/1001 (29.97 for 30).
    pub ntsc: bool,
    /// The template file to start from.
    pub template: Option<PathBuf>,
}

impl NewProjectSpec {
    /// `<parent>/<name>/<name>.void`.
    pub fn path(&self) -> PathBuf {
        self.parent.join(&self.name).join(format!("{}.{}", self.name, void_core::file::EXTENSION))
    }

    pub fn frame_rate(&self) -> Rational {
        void_engine::export::rate_of(self.fps, self.ntsc)
    }
}

/// Check a project name: non-empty and usable as a file and folder name.
pub fn validate_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a project name.".into());
    }
    if name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
        return Err("The name can't contain / or \\.".into());
    }
    Ok(name)
}

/// Check a size: even (4:2:0 video needs it) and within encoder limits.
pub fn validate_size(width: u32, height: u32) -> Result<(), String> {
    if !(16..=8192).contains(&width) || !(16..=8192).contains(&height) {
        return Err("Width and height must be between 16 and 8192.".into());
    }
    if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return Err("Width and height must be even numbers.".into());
    }
    Ok(())
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum Mode {
    New,
    /// Change the open project's resolution and frame rate.
    Settings,
}

pub struct NewProjectDialog {
    open: bool,
    mode: Mode,
    name: String,
    folder: String,
    /// Index into [`RESOLUTIONS`]; `RESOLUTIONS.len()` = custom.
    res: usize,
    custom: [u32; 2],
    /// Index into [`FRAME_RATES`]; `FRAME_RATES.len()` = custom; past that,
    /// into [`NTSC_RATES`] (see [`ntsc_index`]).
    fps: usize,
    custom_fps: i64,
    /// Templates on offer, and the one to start from.
    templates: Vec<PathBuf>,
    template: Option<PathBuf>,
    error: Option<String>,
    /// The project file already exists: offer to open it.
    exists: Option<PathBuf>,
}

impl Default for NewProjectDialog {
    fn default() -> Self {
        Self {
            open: false,
            mode: Mode::New,
            name: "Untitled".into(),
            folder: String::new(),
            res: 0,
            custom: [1920, 1080],
            fps: 4,
            custom_fps: 60,
            templates: vec![],
            template: None,
            error: None,
            exists: None,
        }
    }
}

impl NewProjectDialog {
    /// The dialog is showing.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open for a new project, starting in `folder` with the default `size`
    /// and frame rate (Preferences > General).
    pub fn open_new(&mut self, folder: PathBuf, size: (u32, u32), fps: i64) {
        *self = Self {
            open: true,
            folder: folder.display().to_string(),
            res: RESOLUTIONS.iter().position(|r| (r.1, r.2) == size).unwrap_or(RESOLUTIONS.len()),
            custom: [size.0, size.1],
            fps: FRAME_RATES.iter().position(|&f| f == fps).unwrap_or(FRAME_RATES.len()),
            custom_fps: fps.max(1),
            templates: crate::templates::list(&crate::templates::root()),
            ..Default::default()
        };
    }

    /// Start from the template at `path` (its frame size and rate; they can
    /// still be changed), or from nothing.
    pub fn choose_template(&mut self, path: Option<PathBuf>) {
        self.error = None;
        if let Some(p) = &path {
            match crate::templates::load(p) {
                Ok(f) => {
                    let keep = std::mem::take(self);
                    self.open_settings(f.project.width, f.project.height, f.project.frame_rate);
                    *self =
                        Self { res: self.res, custom: self.custom, fps: self.fps, custom_fps: self.custom_fps, ..keep };
                }
                Err(e) => {
                    self.error = Some(format!("Couldn't read the template {}: {e}", crate::templates::name_of(p)));
                    return;
                }
            }
        }
        self.template = path;
    }

    /// Open to edit the current project's resolution and frame rate.
    pub fn open_settings(&mut self, width: u32, height: u32, fps: Rational) {
        let fps_int = (fps.num as f64 / fps.den.max(1) as f64).round() as i64;
        *self = Self {
            open: true,
            mode: Mode::Settings,
            res: RESOLUTIONS.iter().position(|r| (r.1, r.2) == (width, height)).unwrap_or(RESOLUTIONS.len()),
            custom: [width, height],
            fps: match void_engine::export::split_rate(fps) {
                (n, true) => NTSC_RATES.iter().position(|&f| f == n).map_or(FRAME_RATES.len(), ntsc_index),
                _ => FRAME_RATES.iter().position(|&f| f == fps_int && fps.den == 1).unwrap_or(FRAME_RATES.len()),
            },
            custom_fps: fps_int.max(1),
            ..Default::default()
        };
    }

    pub fn set_folder(&mut self, folder: &std::path::Path) {
        self.folder = folder.display().to_string();
        self.exists = None;
    }

    fn size(&self) -> (u32, u32) {
        RESOLUTIONS.get(self.res).map_or((self.custom[0], self.custom[1]), |r| (r.1, r.2))
    }

    /// The whole rate, or the nominal one of an NTSC rate (30 for 29.97).
    fn rate(&self) -> i64 {
        match self.fps.checked_sub(ntsc_index(0)) {
            Some(i) => NTSC_RATES.get(i).copied().unwrap_or(self.custom_fps),
            None => FRAME_RATES.get(self.fps).copied().unwrap_or(self.custom_fps),
        }
    }

    /// The chosen rate is an NTSC one (× 1000/1001).
    fn ntsc(&self) -> bool {
        self.fps.checked_sub(ntsc_index(0)).is_some_and(|i| i < NTSC_RATES.len())
    }

    fn spec(&self) -> Result<NewProjectSpec, String> {
        let name = validate_name(&self.name)?;
        let parent = PathBuf::from(self.folder.trim());
        if self.folder.trim().is_empty() || !parent.is_dir() {
            return Err("Choose an existing folder.".into());
        }
        let (width, height) = self.size();
        validate_size(width, height)?;
        let fps = self.rate();
        if !(1..=240).contains(&fps) {
            return Err("Frame rate must be between 1 and 240.".into());
        }
        Ok(NewProjectSpec {
            parent,
            name: name.to_string(),
            width,
            height,
            fps,
            ntsc: self.ntsc(),
            template: self.template.clone(),
        })
    }
}

/// The dialog's index of `NTSC_RATES[i]`.
fn ntsc_index(i: usize) -> usize {
    FRAME_RATES.len() + 1 + i
}

/// The frame rate combo's label of choice `i`.
fn rate_choice_label(i: usize) -> String {
    match i.checked_sub(ntsc_index(0)) {
        Some(n) => NTSC_RATES
            .get(n)
            .map_or_else(|| "Custom".into(), |f| format!("{} fps", void_engine::export::rate_label(*f, true))),
        None => FRAME_RATES.get(i).map_or_else(|| "Custom".to_string(), |f| format!("{f} fps")),
    }
}

pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.windows.new_project.open {
        return;
    }
    let r = app.theme.roles.clone();
    let theme = app.theme.clone();
    let mut create = false;
    let mut cancel = false;
    let mut browse = false;
    let mut open_existing = None;
    let d = &mut app.windows.new_project;
    let modal = crate::widgets::modal(ctx, egui::Id::unique("new-project")).show(ctx, |ui| {
        ui.set_width(440.0);
        let title = if d.mode == Mode::New { "New project" } else { "Project settings" };
        crate::widgets::dialog_title(ui, &theme, title);
        crate::widgets::dialog_spacing(ui);
        ui.add_space(8.0);
        egui::Grid::new("new-project-form").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            if d.mode == Mode::New {
                ui.label(RichText::new("Name").color(r.text_hint));
                let name = ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(300.0));
                if name.changed() {
                    d.exists = None;
                }
                ui.end_row();
                ui.label(RichText::new("Folder").color(r.text_hint));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.folder).desired_width(220.0));
                    browse = crate::widgets::button(ui, "Browse…").clicked();
                });
                ui.end_row();
            }
            if d.mode == Mode::New && !d.templates.is_empty() {
                ui.label(RichText::new("Template").color(r.text_hint));
                let name = |t: &Option<PathBuf>| t.as_deref().map_or("None".to_string(), crate::templates::name_of);
                let mut pick = None;
                crate::widgets::combo("np-template").width(220.0).selected_text(name(&d.template)).show_ui(ui, |ui| {
                    for t in std::iter::once(None).chain(d.templates.iter().cloned().map(Some)) {
                        if ui.selectable_label(d.template == t, name(&t)).clicked() {
                            pick = Some(t);
                        }
                    }
                });
                if let Some(t) = pick {
                    d.choose_template(t);
                }
                ui.end_row();
            }
            ui.label(RichText::new("Resolution").color(r.text_hint));
            // The size fields always sit on the same row (showing the preset's
            // size until Custom is picked), so choosing Custom never makes the
            // dialog taller.
            ui.horizontal(|ui| {
                let label = RESOLUTIONS.get(d.res).map_or("Custom", |r| r.0);
                crate::widgets::combo("np-res").width(150.0).selected_text(label).show_ui(ui, |ui| {
                    for (i, (name, _, _)) in RESOLUTIONS.iter().enumerate() {
                        ui.selectable_value(&mut d.res, i, *name);
                    }
                    ui.selectable_value(&mut d.res, RESOLUTIONS.len(), "Custom");
                });
                let custom = d.res == RESOLUTIONS.len();
                let mut preset = RESOLUTIONS.get(d.res).map_or([0, 0], |r| [r.1, r.2]);
                let size = if custom { &mut d.custom } else { &mut preset };
                ui.add_enabled_ui(custom, |ui| {
                    crate::widgets::field(ui, egui::DragValue::new(&mut size[0]).range(16..=8192).suffix(" px"));
                    ui.label("×");
                    crate::widgets::field(ui, egui::DragValue::new(&mut size[1]).range(16..=8192).suffix(" px"));
                });
            });
            ui.end_row();
            ui.label(RichText::new("Frame rate").color(r.text_hint));
            ui.horizontal(|ui| {
                let label = rate_choice_label(d.fps);
                crate::widgets::combo("np-fps").width(120.0).selected_text(label).show_ui(ui, |ui| {
                    for i in 0..FRAME_RATES.len() {
                        ui.selectable_value(&mut d.fps, i, rate_choice_label(i));
                    }
                    for i in (0..NTSC_RATES.len()).map(ntsc_index) {
                        ui.selectable_value(&mut d.fps, i, rate_choice_label(i));
                    }
                    ui.selectable_value(&mut d.fps, FRAME_RATES.len(), "Custom");
                });
                if d.fps == FRAME_RATES.len() {
                    crate::widgets::field(ui, egui::DragValue::new(&mut d.custom_fps).range(1..=240).suffix(" fps"));
                }
            });
            ui.end_row();
        });
        if d.mode == Mode::New
            && let Ok(spec) = d.spec()
        {
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!("Saved as {}", spec.path().display()))
                    .size(crate::style::TEXT_SMALL)
                    .color(r.text_disabled),
            );
        }
        if d.mode == Mode::Settings {
            ui.add_space(4.0);
            ui.label(
                RichText::new("Clips keep their timing; the preview and export use the new size and rate.")
                    .size(crate::style::TEXT_SMALL)
                    .color(r.text_disabled),
            );
        }
        if let Some(e) = &d.error {
            ui.add_space(4.0);
            ui.label(RichText::new(e).color(r.danger));
        }
        if let Some(p) = d.exists.clone()
            && crate::widgets::button(ui, "Open the existing project").clicked()
        {
            open_existing = Some(p);
        }
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            let label = if d.mode == Mode::New { "Create" } else { "Apply" };
            create = crate::widgets::primary_button(ui, &theme, label).clicked();
            cancel = crate::widgets::button(ui, "Cancel").clicked();
        });
    });
    if modal.should_close() {
        cancel = true;
    }
    if browse {
        let start = Some(PathBuf::from(app.windows.new_project.folder.trim())).filter(|p| p.is_dir());
        app.dialogs.show(crate::file_dialog::Purpose::ProjectFolder, move || {
            crate::file_dialog::pick_folder("Project folder", start.as_deref()).into_iter().collect()
        });
    }
    if let Some(p) = open_existing {
        app.windows.new_project.open = false;
        app.request(Pending::Open(Some(p)), ctx);
        return;
    }
    if cancel {
        app.windows.new_project.open = false;
        return;
    }
    if !create {
        return;
    }
    let d = &mut app.windows.new_project;
    match d.mode {
        Mode::New => match d.spec() {
            Ok(spec) if spec.path().exists() => {
                d.error = Some(format!("{} already exists.", spec.path().display()));
                d.exists = Some(spec.path());
            }
            Ok(spec) => {
                d.open = false;
                app.request(Pending::Create(spec), ctx);
            }
            Err(e) => d.error = Some(e),
        },
        Mode::Settings => {
            let (w, h) = d.size();
            let (fps, ntsc) = (d.rate(), d.ntsc());
            if let Err(e) = validate_size(w, h).and_then(|_| {
                if (1..=240).contains(&fps) { Ok(()) } else { Err("Frame rate must be between 1 and 240.".into()) }
            }) {
                d.error = Some(e);
                return;
            }
            d.open = false;
            app.edit("Project settings", |p| {
                let rate = void_engine::export::rate_of(fps, ntsc);
                let changed = (p.width, p.height, p.frame_rate) != (w, h, rate);
                p.width = w;
                p.height = h;
                p.frame_rate = rate;
                changed
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ntsc_rates_can_be_chosen_and_are_kept_by_project_settings() {
        let mut d = NewProjectDialog { fps: ntsc_index(1), ..Default::default() }; // 29.97
        assert_eq!((d.rate(), d.ntsc()), (30, true));
        assert_eq!(rate_choice_label(d.fps), "29.97 fps");
        d.open_settings(1920, 1080, Rational::new(60000, 1001));
        assert_eq!((d.rate(), d.ntsc(), rate_choice_label(d.fps)), (60, true, "59.94 fps".to_string()));
        d.open_settings(1920, 1080, Rational::new(60, 1));
        assert_eq!((d.rate(), d.ntsc()), (60, false));
    }

    #[test]
    fn names_and_sizes() {
        assert_eq!(validate_name("  My video "), Ok("My video"));
        assert!(validate_name("").is_err());
        assert!(validate_name("a/b").is_err());
        assert!(validate_name("..").is_err());
        assert!(validate_size(1080, 1920).is_ok());
        assert!(validate_size(1081, 1920).is_err(), "odd sizes break 4:2:0 encoding");
        assert!(validate_size(8, 8).is_err());
    }

    #[test]
    fn spec_path_is_a_subfolder() {
        let s = NewProjectSpec {
            parent: "/v".into(),
            name: "Clip".into(),
            width: 1920,
            height: 1080,
            fps: 60,
            ntsc: false,
            template: None,
        };
        assert_eq!(s.path(), PathBuf::from("/v/Clip/Clip.void"));
    }

    #[test]
    fn dialog_validates() {
        let dir = std::env::temp_dir();
        let mut d = NewProjectDialog::default();
        d.open_new(dir.clone(), (1920, 1080), 60);
        d.name = "Test".into();
        d.res = 4; // vertical
        d.fps = 2; // 30
        let s = d.spec().unwrap();
        assert_eq!((s.width, s.height, s.fps), (1080, 1920, 30));
        d.folder = "/definitely/not/here".into();
        assert!(d.spec().is_err());
        d.folder = dir.display().to_string();
        d.res = RESOLUTIONS.len();
        d.custom = [1001, 1000];
        assert!(d.spec().is_err());
        // Settings mode starts from the project's values.
        d.open_settings(1440, 2560, Rational::new(25, 1));
        assert_eq!((d.size(), d.rate()), ((1440, 2560), 25));
    }
}

//! File > Save as template and File > New from template: the two windows
//! over [`crate::templates`].

use crate::app::EditorApp;
use crate::templates;
use std::path::PathBuf;
use void_core::ClipId;
use void_core::file::ProjectFile;

/// State of both windows.
#[derive(Default)]
pub struct TemplatesUi {
    list_open: bool,
    list: Vec<PathBuf>,
    selected: Option<PathBuf>,
    /// The new name being typed for the selected template.
    rename: Option<String>,
    /// Delete was pressed once for the selected template.
    confirm_delete: bool,
    error: Option<String>,
    save: Option<SaveForm>,
}

struct SaveForm {
    name: String,
    keep_clips: bool,
    error: Option<String>,
    /// Save was pressed over this existing template: press again to replace it.
    replace: Option<PathBuf>,
}

impl TemplatesUi {
    pub fn is_open(&self) -> bool {
        self.list_open || self.save.is_some()
    }

    /// Show the list ("New from template").
    pub fn open(&mut self) {
        self.save = None;
        self.list_open = true;
        self.refresh();
        self.select(self.list.first().cloned());
    }

    pub fn close(&mut self) {
        self.list_open = false;
        self.save = None;
    }

    fn refresh(&mut self) {
        self.list = templates::list(&templates::root());
    }

    fn select(&mut self, path: Option<PathBuf>) {
        self.selected = path;
        (self.rename, self.confirm_delete, self.error) = (None, false, None);
    }
}

pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    list_window(app, ctx);
    save_window(app, ctx);
}

fn list_window(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.windows.templates.list_open {
        return;
    }
    let theme = app.theme.clone();
    let mut open = true;
    let mut start = None;
    let t = &mut app.windows.templates;
    let pos = egui::pos2(ctx.content_rect().center().x - 190.0, 100.0);
    crate::widgets::dialog_window(ctx, "Templates", 380.0).default_pos(pos).title_bar(false).show(ctx, |ui| {
        crate::widgets::window_title(ui, "New from template", &mut open);
        crate::widgets::dialog_spacing(ui);
        if t.list.is_empty() {
            crate::widgets::hint(
                ui,
                &theme,
                "No templates yet. Set a project up the way you like it, then use File > Save as template.",
            );
            return;
        }
        let mut pick = None;
        egui::ScrollArea::vertical().max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                for p in &t.list {
                    let selected = t.selected.as_ref() == Some(p);
                    let resp = ui.add(egui::Button::selectable(selected, templates::name_of(p)).truncate());
                    if resp.double_clicked() {
                        start = Some(p.clone());
                    } else if resp.clicked() {
                        pick = Some(p.clone());
                    }
                }
            });
        });
        if pick.is_some() {
            t.select(pick);
        }
        let Some(path) = t.selected.clone() else { return };
        let mut done = false;
        if let Some(name) = &mut t.rename {
            ui.add_space(crate::style::S6);
            ui.horizontal(|ui| {
                let field = crate::widgets::field(ui, egui::TextEdit::singleline(name).desired_width(220.0));
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                done = crate::widgets::button(ui, "Rename").clicked() || enter;
            });
        }
        if done {
            match templates::rename(&path, t.rename.as_deref().unwrap_or_default()) {
                Ok(new) => {
                    t.refresh();
                    t.select(Some(new));
                }
                Err(e) => t.error = Some(e),
            }
        }
        if let Some(e) = &t.error {
            ui.colored_label(theme.roles.danger, e);
        }
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            if crate::widgets::primary_button(ui, &theme, "New project…").clicked() {
                start = Some(path.clone());
            }
            if t.confirm_delete {
                if crate::widgets::danger_button(ui, &theme, "Delete template").clicked() {
                    let gone = std::fs::remove_file(&path);
                    t.refresh();
                    t.select(t.list.first().cloned());
                    t.error = gone.err().map(|e| format!("Couldn't delete it: {e}"));
                }
                if crate::widgets::button(ui, "Keep").clicked() {
                    t.confirm_delete = false;
                }
            } else {
                if crate::widgets::button(ui, "Delete…").clicked() {
                    (t.confirm_delete, t.rename) = (true, None);
                }
                if crate::widgets::button(ui, "Rename…").clicked() {
                    t.rename = Some(templates::name_of(&path));
                }
            }
        });
    });
    t.list_open = open;
    if let Some(p) = start {
        app.windows.templates.close();
        app.open_new_project_dialog();
        app.windows.new_project.choose_template(Some(p));
    }
}

fn save_window(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut form) = app.windows.templates.save.take() else { return };
    let theme = app.theme.clone();
    let clips = app.selected_clips();
    let (mut save, mut cancel) = (false, false);
    let modal = crate::widgets::modal(ctx, egui::Id::unique("save-template")).show(ctx, |ui| {
        ui.set_width(400.0);
        crate::widgets::dialog_title(ui, &theme, "Save as template");
        crate::widgets::dialog_spacing(ui);
        ui.horizontal(|ui| {
            ui.label("Name");
            let field = crate::widgets::field(ui, egui::TextEdit::singleline(&mut form.name).desired_width(260.0));
            if field.changed() {
                (form.error, form.replace) = (None, None);
            }
        });
        ui.add_enabled_ui(!clips.is_empty(), |ui| {
            let label = match clips.len() {
                0 => "Keep the selected clips".to_string(),
                1 => "Keep the selected clip".to_string(),
                n => format!("Keep the {n} selected clips"),
            };
            let mut on = form.keep_clips && !clips.is_empty();
            if crate::widgets::checkbox(ui, &mut on, &label).changed() {
                form.keep_clips = on;
            }
        });
        crate::widgets::hint(
            ui,
            &theme,
            "Kept: the frame size and rate, the tracks and their volumes, and the look of text and captions. \
             To keep an intro or outro, select its clips on the timeline first; their files stay where they are.",
        );
        if let Some(e) = &form.error {
            ui.colored_label(theme.roles.danger, e);
        }
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            let label = if form.replace.is_some() { "Replace" } else { "Save" };
            save = crate::widgets::primary_button(ui, &theme, label).clicked();
            cancel = crate::widgets::button(ui, "Cancel").clicked();
        });
    });
    if cancel || modal.should_close() {
        return;
    }
    if save {
        match templates::path_for(&templates::root(), &form.name) {
            Err(e) => form.error = Some(e),
            Ok(p) if p.exists() && form.replace.as_ref() != Some(&p) => {
                form.error = Some(format!("There is already a template called \"{}\".", templates::name_of(&p)));
                form.replace = Some(p);
            }
            Ok(p) => {
                let f = app.template_file(if form.keep_clips { &clips } else { &[] });
                match templates::save(&p, &f) {
                    Ok(()) => {
                        app.status = Some(format!("Saved the template \"{}\"", templates::name_of(&p)));
                        return;
                    }
                    Err(e) => form.error = Some(format!("Couldn't save it: {e}")),
                }
            }
        }
    }
    app.windows.templates.save = Some(form);
}

impl EditorApp {
    /// The clips in the selection (which also holds blocks), in time order.
    fn selected_clips(&self) -> Vec<ClipId> {
        let mut out: Vec<_> =
            self.selection.iter().filter_map(|&id| self.project.clip(id)).map(|(_, c)| (c.start, c.id)).collect();
        out.sort();
        out.into_iter().map(|(_, id)| id).collect()
    }

    /// File > Save as template.
    pub fn open_save_template(&mut self) {
        self.windows.templates.list_open = false;
        self.windows.templates.save = Some(SaveForm {
            name: self.session.path.as_deref().map(templates::name_of).unwrap_or_default(),
            keep_clips: !self.selected_clips().is_empty(),
            error: None,
            replace: None,
        });
    }

    /// The open project as a template with the clips `keep`. New text looks
    /// like the selected text clip, else the first one that isn't a caption.
    pub fn template_file(&self, keep: &[ClipId]) -> ProjectFile {
        let p = &self.project;
        let title = |c: &&void_core::Clip| c.text.as_ref().is_some_and(|t| t.caption_set == 0);
        let selected = self.selected_clips().into_iter().find(|&id| p.clip(id).is_some_and(|(_, c)| title(&c)));
        let first = || p.tracks.iter().flat_map(|t| t.clips.iter()).filter(title).min_by_key(|c| c.start).map(|c| c.id);
        let look = selected.or_else(|| if p.text_look.is_some() { None } else { first() });
        let mut f = self.project_file();
        f.project = p.as_template(keep, look);
        f.view.playhead = void_core::Time::ZERO;
        (f.view.scroll, f.view.scroll_y) = Default::default();
        f.caption_look = Some(self.chosen_caption_style());
        f
    }

    /// New captions in a project from a template use its caption style. One of
    /// your own that is gone or differs is added again, never replacing yours.
    pub(crate) fn use_template_caption_style(&mut self, mut style: void_core::CaptionStyle) {
        let own = &self.settings.caption_styles;
        let builtin = void_core::BuiltinCaptionStyle::ALL.iter().any(|b| b.name() == style.name);
        if !builtin && !own.contains(&style) {
            let base = style.name.clone();
            let mut n = 1;
            while own.iter().any(|s| s.name == style.name) {
                n += 1;
                style.name = format!("{base} {n}");
            }
            self.settings.caption_styles = crate::caption_styles_ui::with_saved(own, style.clone());
        }
        self.settings.caption_style = style.name;
        self.settings.save();
    }
}

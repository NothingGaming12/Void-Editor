//! The theme manager's windows: the theme list and accent on Preferences >
//! Appearance, the import question, and the theme editor.
//!
//! The editor is a floating window beside the interface it colours. Its draft
//! is the look while it is open ([`ThemesUi::draft_theme`]), without the
//! accent override, so what is picked is what shows. Nothing is written until
//! Save.

use super::store::{self, Store};
use super::{BaseLook, Group, Missing, READABLE, STYLE, TOKENS, ThemeData, file, presets, swatches};
use crate::app::EditorApp;
use crate::design::tokens::radius;
use crate::icons::{self, Icon};
use crate::style;
use crate::theme::Theme;
use crate::widgets;
use egui::{Color32, RichText, Sense, Stroke, Vec2};
use std::path::Path;

/// Width of the theme editor.
const EDITOR_W: f32 = 380.0;
/// Its label column.
const EDITOR_LABEL_W: f32 = 158.0;
/// Width of a hex field ("#rrggbbaa").
const HEX_W: f32 = 84.0;
/// Height of a theme's row on the Appearance page.
const CARD_H: f32 = 36.0;
/// File picker filter for theme files.
const FILTER: crate::file_dialog::Filter = ("Theme", &["toml"]);
/// Weak contrast pairs listed before "and N more".
const WEAK_SHOWN: usize = 3;

/// State of the theme manager (`app.windows.themes`).
#[derive(Default)]
pub struct ThemesUi {
    /// The themes folder, read when first needed.
    store: Option<Store>,
    editor: Option<Draft>,
    import: Option<Import>,
    /// "Delete" of this custom theme (its file stem) waits for confirmation.
    confirm_delete: Option<String>,
    /// The last result shown on the Appearance page, and whether it failed.
    message: Option<(String, bool)>,
    /// The accent picker changed the settings; they are saved when it is let go.
    accent_unsaved: bool,
    /// The frame the theme list was last drawn in (the folder is read again
    /// when the page comes back).
    listed: u64,
}

/// The theme being edited.
struct Draft {
    /// The custom theme's file stem.
    stem: String,
    saved: ThemeData,
    data: ThemeData,
    /// `data` resolved, and its weak contrast pairs.
    theme: Theme,
    weak: Vec<(&'static str, f32, f32)>,
    /// Which sections are open ([`Group::ALL`], then the numbers).
    open: [bool; Group::ALL.len() + 1],
    /// Close was pressed with unsaved changes.
    closing: bool,
    error: Option<String>,
}

impl Draft {
    fn new(stem: String, data: ThemeData) -> Self {
        let mut open = [false; Group::ALL.len() + 1];
        (open[0], open[2]) = (true, true);
        let theme = data.resolve();
        let weak = ThemeData::weak_contrast(&theme);
        Self { stem, saved: data.clone(), data, theme, weak, open, closing: false, error: None }
    }

    fn update(&mut self) {
        self.theme = self.data.resolve();
        self.weak = ThemeData::weak_contrast(&self.theme);
    }

    fn unsaved(&self) -> bool {
        self.data != self.saved
    }
}

/// A theme file the user picked: ready to add, or why it can't be used.
struct Import {
    file: String,
    theme: Result<Box<(ThemeData, Theme)>, String>,
}

impl ThemesUi {
    pub(crate) fn store(&mut self) -> &mut Store {
        self.store.get_or_insert_with(|| Store::open(store::dir()))
    }

    /// Read the themes folder again (F5, or the Appearance page coming back).
    pub fn reload(&mut self) {
        if let Some(s) = &mut self.store {
            s.reload();
        }
    }

    /// The look while the theme editor is open.
    pub fn draft_theme(&self) -> Option<Theme> {
        self.editor.as_ref().map(|d| d.theme.clone())
    }

    /// The theme editor is open.
    pub fn editing(&self) -> bool {
        self.editor.is_some()
    }

    /// Something of the theme manager is open over the editor.
    pub fn busy(&self) -> bool {
        self.editor.is_some() || self.import.is_some()
    }

    /// The user picked `path` to import: check it, then ask before adding it.
    pub fn offer_import(&mut self, path: &Path) {
        self.message = None;
        self.import = Some(Import {
            file: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            theme: file::load(path).map(|d| Box::new((d.clone(), d.resolve()))),
        });
    }

    /// Add the theme the import question is about: as a new theme, or over
    /// the custom theme `replace`. Returns its file stem.
    fn finish_import(&mut self, replace: Option<String>) -> Option<String> {
        let data = self.import.take()?.theme.ok()?.0;
        let result = match replace {
            None => self.store().add(data),
            Some(stem) => self.store().replace(&stem, &data).map(|()| stem),
        };
        match result {
            Ok(stem) => Some(stem),
            Err(e) => {
                self.message = Some((e, true));
                None
            }
        }
    }

    /// Write the theme editor's draft; its file stem (a new name renames the
    /// file). On failure the draft says why and stays as it is.
    fn save_draft(&mut self) -> Option<String> {
        let mut d = self.editor.take()?;
        d.data.name = file::clean_to(&d.data.name, file::MAX_NAME);
        d.data.author = file::clean_to(&d.data.author, file::MAX_AUTHOR);
        d.data.description = file::clean_to(&d.data.description, file::MAX_DESCRIPTION);
        let result = if d.data.name.is_empty() {
            Err("Give the theme a name.".to_string())
        } else {
            self.store().save(&d.stem, d.data.clone())
        };
        let saved = match result {
            Ok(stem) => {
                // The name as saved (another theme may already have had it).
                if let Some(c) = self.store().get(&stem) {
                    d.data.name = c.data.name.clone();
                }
                d.error = None;
                d.saved = d.data.clone();
                d.stem = stem.clone();
                Some(stem)
            }
            Err(e) => {
                d.error = Some(e);
                None
            }
        };
        d.closing = false;
        self.editor = Some(d);
        saved
    }

    /// The user chose where to export `data`.
    pub fn write_export(&mut self, path: &Path, data: &ThemeData) {
        let path = crate::file_dialog::with_extension(path.to_path_buf(), FILTER);
        self.message = Some(match store::write_file(&path, data) {
            Ok(()) => (format!("Saved \"{}\" to {}", data.name, path.display()), false),
            Err(e) => (e, true),
        });
    }

    /// Screenshots: a copy of `id`'s theme in the editor, nothing written.
    pub fn open_for_screenshot(&mut self, id: &str) {
        if let Some(mut data) = store::data_of(id, self.store()) {
            data.name = "My theme".into();
            self.editor = Some(Draft::new("My theme".into(), data));
        }
    }
}

/// Draw whatever is open (call every frame; cheap when nothing is).
pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    if app.windows.themes.accent_unsaved && !ctx.input(|i| i.pointer.any_down()) {
        app.windows.themes.accent_unsaved = false;
        app.settings.save();
    }
    if app.windows.themes.editor.is_some() {
        editor(app, ctx);
    }
    if app.windows.themes.import.is_some() {
        import(app, ctx);
    }
}

/// Make `id` the theme, now and at the next start.
pub(crate) fn select(app: &mut EditorApp, ctx: &egui::Context, id: String) {
    app.settings.theme = id;
    app.settings.save();
    app.reload_theme(ctx);
}

/// Screenshots: make `id` the theme, as a click in Preferences does.
pub fn choose_for_screenshot(app: &mut EditorApp, ctx: &egui::Context, id: String) {
    select(app, ctx, id);
}

/// Open the custom theme `stem` in the theme editor. Preferences closes, so
/// the interface being coloured is in view; it comes back afterwards.
fn edit(app: &mut EditorApp, ctx: &egui::Context, stem: &str) {
    let ui = &mut app.windows.themes;
    let Some(data) = ui.store().get(stem).map(|c| c.data.clone()) else { return };
    ui.editor = Some(Draft::new(stem.to_owned(), data));
    ui.message = None;
    app.windows.prefs.open = false;
    app.reload_theme(ctx);
}

fn close_editor(app: &mut EditorApp, ctx: &egui::Context) {
    app.windows.themes.editor = None;
    app.windows.prefs.open_at(crate::prefs_ui::Section::Appearance);
    app.reload_theme(ctx);
}

// ------------------------------------------------- Preferences > Appearance

/// The theme list with its buttons (a block of the Appearance page).
pub fn theme_block(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme) {
    let r = &theme.roles;
    let ctx = ui.ctx().clone();
    let frame = ctx.cumulative_frame_nr();
    let state = &mut app.windows.themes;
    if state.listed + 2 < frame {
        state.reload();
        state.confirm_delete = None;
        state.message = None;
    }
    state.listed = frame;
    let editing = state.editing();
    let active = app.settings.theme.clone();
    let mut picked = None;
    state.store();
    let shown = &*state.store.get_or_insert_with(Store::default);

    ui.label(RichText::new("Theme").font(style::semibold(style::TEXT_BODY)).color(r.text));
    ui.add_enabled_ui(!editing, |ui| {
        let builtin: Vec<_> =
            presets::all().iter().map(|p| (p.id.to_string(), p.data.name.as_str(), "Built-in", &p.theme)).collect();
        cards(ui, theme, &active, &builtin, &mut picked);
        if !shown.customs.is_empty() {
            ui.add_space(style::S4);
            ui.label(RichText::new("Your themes").size(style::TEXT_SMALL).color(r.text_hint));
            let own: Vec<_> = shown
                .customs
                .iter()
                .map(|c| (store::custom_id(&c.stem), c.data.name.as_str(), c.data.author.as_str(), &c.theme))
                .collect();
            cards(ui, theme, &active, &own, &mut picked);
        }
    });
    for (name, why) in shown.broken.iter().take(3) {
        note(ui, r.warning, format!("{name} can't be used. {why}"));
    }
    if shown.broken.len() > 3 {
        note(ui, r.warning, format!("{} more files in the themes folder can't be used.", shown.broken.len() - 3));
    }
    if let Some(id) = picked {
        app.windows.themes.confirm_delete = None;
        app.windows.themes.message = None;
        select(app, &ctx, id);
    }
    ui.add_space(style::S4);
    if editing {
        note(ui, r.text_hint, "Close the theme editor to choose another theme.".into());
    } else {
        theme_buttons(app, ui, theme, &ctx);
    }
    if let Some((text, failed)) = &app.windows.themes.message {
        note(ui, if *failed { r.danger } else { r.text_hint }, text.clone());
    }
    ui.add_space(style::S8);
}

/// Small wrapped text across the page.
fn note(ui: &mut egui::Ui, color: Color32, text: String) {
    ui.add(egui::Label::new(RichText::new(text).size(style::TEXT_SMALL).color(color)).wrap());
}

/// Themes in two columns: id, name, a second line and the resolved theme.
fn cards(
    ui: &mut egui::Ui,
    theme: &Theme,
    active: &str,
    themes: &[(String, &str, &str, &Theme)],
    picked: &mut Option<String>,
) {
    let gap = style::S8;
    let w = ((ui.available_width() - gap) / 2.0).floor();
    for pair in themes.chunks(2) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (id, name, by, look) in pair {
                let on = id == active || (active.is_empty() && id == presets::DEFAULT);
                if card(ui, theme, w, on, name, by, look).clicked() && !on {
                    *picked = Some(id.clone());
                }
            }
        });
    }
}

/// One theme: its swatches, name and author, and a tick when it is in use.
fn card(ui: &mut egui::Ui, theme: &Theme, w: f32, on: bool, name: &str, by: &str, look: &Theme) -> egui::Response {
    let r = &theme.roles;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, CARD_H), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, on, name));
    let hover = widgets::row_hover(ui, &resp);
    let p = ui.painter();
    let corner = radius::corners(radius::MD);
    let fill = if on { theme.accent_fill() } else { crate::theme::mix(r.panel, r.widget, hover) };
    let edge = if on { Stroke::new(1.5, r.accent) } else { Stroke::new(1.0, r.border_subtle) };
    p.rect(rect, corner, fill, edge, egui::StrokeKind::Inside);
    // The swatches side by side in one framed strip, on the theme's own colours.
    let cell = Vec2::new(11.0, 18.0);
    let colors = swatches(look);
    let strip = egui::Rect::from_min_size(
        egui::pos2(rect.left() + style::S8, rect.center().y - cell.y / 2.0),
        Vec2::new(cell.x * colors.len() as f32, cell.y),
    );
    for (i, c) in colors.into_iter().enumerate() {
        let at = egui::Rect::from_min_size(strip.min + Vec2::new(cell.x * i as f32, 0.0), cell);
        p.rect_filled(at, 0.0, c);
    }
    p.rect_stroke(strip, 0.0, Stroke::new(1.0, r.border), egui::StrokeKind::Outside);
    let left = strip.right() + style::S12;
    let right = rect.right() - style::S8 - if on { style::S16 } else { 0.0 };
    let line = |text: &str, size: f32, color: Color32, room: f32| {
        p.layout_job(egui::text::LayoutJob {
            wrap: egui::text::TextWrapping::truncate_at_width(room.max(0.0)),
            ..egui::text::LayoutJob::simple_singleline(text.to_owned(), egui::FontId::proportional(size), color)
        })
    };
    let name = line(name, style::TEXT_BODY, r.text, right - left);
    let after = left + name.size().x + style::S8;
    p.galley(egui::pos2(left, rect.center().y - name.size().y / 2.0), name, r.text);
    if !by.is_empty() && right - after > 24.0 {
        let by = line(by, style::TEXT_SMALL, r.text_hint, right - after);
        p.galley(egui::pos2(right - by.size().x, rect.center().y - by.size().y / 2.0), by, r.text_hint);
    }
    if on {
        let at = egui::pos2(rect.right() - style::S12, rect.center().y);
        icons::paint_sized(p, at, crate::design::tokens::icon::SM, Icon::Check, r.accent);
    }
    resp
}

/// New, Edit, Duplicate, Delete, Import, Export and the folder.
fn theme_buttons(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme, ctx: &egui::Context) {
    let active = app.settings.theme.clone();
    let own = store::custom_stem(&active).filter(|s| app.windows.themes.store().get(s).is_some()).map(str::to_owned);
    if let Some(stem) = app.windows.themes.confirm_delete.clone() {
        let name = app.windows.themes.store().get(&stem).map_or(stem.clone(), |c| c.data.name.clone());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("Delete \"{name}\"? Its file is removed for good.")).color(theme.roles.text),
            );
            if widgets::danger_button(ui, theme, "Delete theme").clicked() {
                app.windows.themes.confirm_delete = None;
                app.windows.themes.message = Some(match app.windows.themes.store().delete(&stem) {
                    Ok(()) => (format!("Deleted \"{name}\"."), false),
                    Err(e) => (e, true),
                });
                if app.windows.themes.store().get(&stem).is_none() {
                    select(app, ctx, presets::DEFAULT.into());
                }
            }
            if widgets::button(ui, "Keep").clicked() {
                app.windows.themes.confirm_delete = None;
            }
        });
        return;
    }
    let copy = |app: &mut EditorApp, name: &dyn Fn(&str) -> String| -> Option<String> {
        let state = &mut app.windows.themes;
        let mut data = store::data_of(&active, state.store())?;
        data.name = name(&data.name);
        // The copy is the user's: a preset's credit stays with the preset.
        if own.is_none() {
            (data.author, data.description) = Default::default();
        }
        match state.store().add(data) {
            Ok(stem) => {
                state.message = None;
                select(app, ctx, store::custom_id(&stem));
                Some(stem)
            }
            Err(e) => {
                state.message = Some((e, true));
                None
            }
        }
    };
    ui.horizontal_wrapped(|ui| {
        if widgets::button(ui, "New theme")
            .on_hover_text("Start a theme of your own from the chosen one and open it in the theme editor")
            .clicked()
            && let Some(stem) = copy(app, &|_| "My theme".into())
        {
            edit(app, ctx, &stem);
        }
        ui.add_enabled_ui(own.is_some(), |ui| {
            let why = "Built-in themes can't be changed. Use New theme or Duplicate to make one of your own";
            if widgets::button(ui, "Edit").on_disabled_hover_text(why).clicked()
                && let Some(stem) = &own
            {
                edit(app, ctx, stem);
            }
        });
        if widgets::button(ui, "Duplicate").on_hover_text("Add a copy of the chosen theme to your themes").clicked() {
            copy(app, &|n| n.to_owned());
        }
        ui.add_enabled_ui(own.is_some(), |ui| {
            if widgets::button(ui, "Delete").on_disabled_hover_text("Built-in themes can't be deleted").clicked() {
                app.windows.themes.confirm_delete = own.clone();
            }
        });
        if widgets::button(ui, "Import theme...").clicked() {
            app.dialogs.show(crate::file_dialog::Purpose::ImportTheme, || {
                crate::file_dialog::open_file("Import theme", Some(FILTER), dirs::download_dir().as_deref())
                    .into_iter()
                    .collect()
            });
        }
        if widgets::button(ui, "Export theme...").clicked()
            && let Some(data) = store::data_of(&active, app.windows.themes.store())
        {
            let default = dirs::document_dir().unwrap_or_default().join(format!(
                "{}.{}",
                store::file_stem(&data.name),
                file::EXTENSION
            ));
            app.dialogs.show(crate::file_dialog::Purpose::ExportTheme(Box::new(data)), move || {
                crate::file_dialog::save_file("Export theme", &default, FILTER).into_iter().collect()
            });
        }
        if widgets::icon_button(ui, theme, Icon::Folder, || "Open the themes folder".into()).clicked()
            && let Some(dir) = store::dir()
        {
            match std::fs::create_dir_all(&dir) {
                Ok(()) => app.opener.open_folder(&dir),
                Err(e) => app.windows.themes.message = Some((format!("The themes folder can't be opened: {e}."), true)),
            }
        }
    });
}

/// The accent colour: the theme's own, the palette's, or any colour.
pub fn accent_block(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme, label_w: f32) {
    let r = &theme.roles;
    let ctx = ui.ctx().clone();
    let editing = app.windows.themes.editing();
    let current = app.settings.accent.clone();
    let mut chosen: Option<String> = None;
    let mut live = false;
    ui.add_enabled_ui(!editing, |ui| {
        ui.horizontal(|ui| {
            crate::prefs_ui::info_label(ui, label_w, "Accent colour", r.text);
            ui.spacing_mut().item_spacing.x = style::S6;
            for (name, label, _) in crate::theme::ACCENTS {
                let colour = if name.is_empty() {
                    own_accent(app)
                } else {
                    store::accent_colors(theme, name).map_or(r.accent, |(c, _)| c)
                };
                let on = current == *name;
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, !editing, on, *label));
                let p = ui.painter();
                p.circle_filled(rect.center(), 7.0, colour);
                if on || resp.hovered() {
                    p.circle_stroke(rect.center(), 9.5, Stroke::new(1.5, if on { r.text } else { r.border }));
                }
                let tip = if name.is_empty() { "The theme's own accent" } else { label };
                if resp.on_hover_text(tip).clicked() && !on {
                    chosen = Some((*name).to_owned());
                }
            }
        });
        ui.horizontal(|ui| {
            ui.add_space(label_w + ui.spacing().item_spacing.x);
            let [red, green, blue, _] = r.accent.to_array();
            let mut c = [red, green, blue, 255];
            if crate::text_props::color_button_with(ui, "prefs-accent", &mut c, egui::color_picker::Alpha::Opaque)
                != crate::text_props::Change::None
            {
                chosen = Some(file::color_text([c[0], c[1], c[2], 255]));
                live = true;
            }
            let custom = crate::theme::parse_hex(&current).is_some();
            let text = if custom { format!("Custom colour {current}") } else { "Custom colour".into() };
            ui.label(RichText::new(text).color(if custom { r.text } else { r.text_secondary }));
            ui.add_enabled_ui(!current.is_empty(), |ui| {
                if widgets::button(ui, "Reset accent").on_hover_text("Use the theme's own accent again").clicked() {
                    chosen = Some(String::new());
                }
            });
        });
    });
    ui.horizontal(|ui| {
        ui.add_space(label_w + ui.spacing().item_spacing.x);
        let hint = if editing {
            "The theme editor shows the theme without this. It applies again when the editor is closed."
        } else {
            "Used instead of the theme's accent: playhead, selection, focus and main buttons"
        };
        note(ui, r.text_hint, hint.into());
    });
    ui.add_space(style::S4);
    if let Some(accent) = chosen {
        app.settings.accent = accent;
        if live {
            // Dragging in the picker: the look follows, the file is written on release.
            app.windows.themes.accent_unsaved = true;
        } else {
            app.settings.save();
        }
        let look = store::choose(&app.settings).theme;
        app.set_theme(&ctx, look);
    }
}

/// The chosen theme's accent without the override.
fn own_accent(app: &mut EditorApp) -> Color32 {
    let id = app.settings.theme.as_str();
    if let Some(p) = presets::by_id(id).filter(|p| p.id != presets::DEFAULT) {
        return p.theme.roles.accent;
    }
    if let Some(c) = store::custom_stem(id).and_then(|s| app.windows.themes.store.as_ref()?.get(s)) {
        return c.theme.roles.accent;
    }
    app.windows.prefs.theme_accent()
}

// ------------------------------------------------------------------- import

fn import(app: &mut EditorApp, ctx: &egui::Context) {
    let theme = app.theme.clone();
    let r = &theme.roles;
    app.windows.themes.store();
    let state = &app.windows.themes;
    let (Some(import), Some(store)) = (&state.import, &state.store) else { return };
    /// What the user chose; the string is the replaced theme's file stem.
    enum Choice {
        Add,
        Replace(String),
        Cancel,
    }
    let mut choice = None;
    let modal = widgets::modal(ctx, egui::Id::unique("theme-import")).show(ctx, |ui| {
        ui.set_width(400.0);
        widgets::dialog_spacing(ui);
        let (data, look) = match &import.theme {
            Ok(t) => &**t,
            Err(why) => {
                widgets::dialog_title(ui, &theme, "This theme can't be imported");
                ui.add(egui::Label::new(RichText::new(&import.file).color(r.text_secondary)).wrap());
                ui.add(egui::Label::new(RichText::new(why).color(r.text)).wrap());
                widgets::dialog_footer(ui, &theme, |ui| {
                    if widgets::primary_button(ui, &theme, "Close").clicked() {
                        choice = Some(Choice::Cancel);
                    }
                });
                return;
            }
        };
        widgets::dialog_title(ui, &theme, "Import theme");
        let w = ui.available_width();
        card(ui, &theme, w, false, &data.name, "", look);
        let author = if data.author.is_empty() { "Not given" } else { data.author.as_str() };
        widgets::value_row(ui, &theme, "Author", author);
        widgets::value_row(ui, &theme, "File", import.file.as_str());
        if !data.description.is_empty() {
            ui.add(egui::Label::new(RichText::new(&data.description).color(r.text_secondary)).wrap());
        }
        let name = store.free_name(&data.name);
        let same = store.by_name(&data.name);
        if name != data.name {
            let who = if same.is_some() { "You already have a theme" } else { "There is already a theme or file" };
            let text = format!("{who} called \"{}\". This one can be added as \"{name}\".", data.name);
            ui.add(egui::Label::new(RichText::new(text).color(r.text)).wrap());
        } else {
            note(ui, r.text_hint, "It is copied to your themes folder and used right away.".into());
        }
        widgets::dialog_footer(ui, &theme, |ui| {
            let add = if name == data.name { "Add theme" } else { "Add as a copy" };
            if widgets::primary_button(ui, &theme, add).clicked() {
                choice = Some(Choice::Add);
            }
            if let Some(c) = same
                && widgets::danger_button(ui, &theme, "Replace").on_hover_text("Overwrite your theme").clicked()
            {
                choice = Some(Choice::Replace(c.stem.clone()));
            }
            if widgets::button(ui, "Cancel").clicked() {
                choice = Some(Choice::Cancel);
            }
        });
    });
    let choice = match choice {
        Some(c) => c,
        None if modal.should_close() => Choice::Cancel,
        None => return,
    };
    let replace = match choice {
        Choice::Cancel => {
            app.windows.themes.import = None;
            return;
        }
        Choice::Add => None,
        Choice::Replace(stem) => Some(stem),
    };
    if let Some(stem) = app.windows.themes.finish_import(replace) {
        let name = app.windows.themes.store().get(&stem).map_or(stem.clone(), |c| c.data.name.clone());
        select(app, ctx, store::custom_id(&stem));
        app.windows.themes.message = Some((format!("Imported \"{name}\"."), false));
    }
}

// ------------------------------------------------------------- theme editor

/// What was pressed in the editor.
enum EditorAction {
    Save,
    SaveAndClose,
    Close,
}

fn editor(app: &mut EditorApp, ctx: &egui::Context) {
    let theme = app.theme.clone();
    let Some(d) = &mut app.windows.themes.editor else { return };
    let before = d.data.clone();
    let mut open = true;
    let mut action = None;
    let area = widgets::dialog_area(ctx);
    let title = if d.unsaved() { "Theme editor (unsaved changes)" } else { "Theme editor" };
    widgets::dialog_window(ctx, "Theme editor", EDITOR_W)
        .id(egui::Id::unique("theme-editor"))
        .title_bar(false)
        .default_pos(egui::pos2(area.right() - EDITOR_W - style::S16 * 3.0, area.top() + style::S16))
        .show(ctx, |ui| {
            widgets::window_title(ui, title, &mut open);
            widgets::dialog_spacing(ui);
            // The head and the footer stay put; the colours scroll.
            let room = (area.height() - 330.0).clamp(140.0, 440.0);
            head(ui, &theme, &mut d.data);
            widgets::rule(ui, &theme);
            egui::ScrollArea::vertical()
                .id_salt("theme-editor-colours")
                .min_scrolled_height(room)
                .max_height(room)
                .auto_shrink([false, false])
                .show(ui, |ui| sections(ui, &theme, d));
            widgets::rule(ui, &theme);
            contrast_note(ui, &theme, &d.weak);
            if let Some(e) = &d.error {
                note(ui, theme.roles.danger, e.clone());
            }
            footer(ui, &theme, d, &mut action);
        });
    if d.data != before {
        d.update();
        d.closing = false;
        let look = d.theme.clone();
        app.set_theme(ctx, look);
    }
    let Some(d) = &mut app.windows.themes.editor else { return };
    if !open {
        if d.unsaved() {
            d.closing = true;
            ctx.request_repaint();
        } else {
            action = Some(EditorAction::Close);
        }
    }
    match action {
        Some(EditorAction::Save) => {
            save(app);
        }
        Some(EditorAction::SaveAndClose) => {
            if save(app) {
                close_editor(app, ctx);
            }
        }
        Some(EditorAction::Close) => close_editor(app, ctx),
        None => {}
    }
}

/// Write the draft; true when it worked.
fn save(app: &mut EditorApp) -> bool {
    let Some(stem) = app.windows.themes.save_draft() else { return false };
    app.settings.theme = store::custom_id(&stem);
    app.settings.save();
    true
}

/// Name, author, description and base.
fn head(ui: &mut egui::Ui, theme: &Theme, data: &mut ThemeData) {
    let line = |ui: &mut egui::Ui, label: &str, text: &mut String, max: usize| {
        ui.horizontal(|ui| {
            label_cell(ui, theme, label);
            let edit = crate::widgets::text_edit(text).char_limit(max).desired_width(ui.available_width());
            let id = ui.add(edit).id;
            ui.ctx().accesskit_node_builder(id, |n| n.set_label(label));
        });
    };
    line(ui, "Name", &mut data.name, file::MAX_NAME);
    line(ui, "Author", &mut data.author, file::MAX_AUTHOR);
    line(ui, "Description", &mut data.description, file::MAX_DESCRIPTION);
    ui.horizontal(|ui| {
        label_cell(ui, theme, "Base")
            .on_hover_text("Dark or light controls, and where the colours this theme doesn't set come from");
        widgets::segmented(ui, theme, &mut data.base, &BaseLook::ALL.map(|b| (b, b.label())));
    });
}

fn label_cell(ui: &mut egui::Ui, theme: &Theme, label: &str) -> egui::Response {
    let size = Vec2::new(EDITOR_LABEL_W, ui.spacing().interact_size.y);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().with_clip_rect(rect).text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(style::TEXT_BODY),
        theme.roles.text_secondary,
    );
    resp
}

/// Every colour by purpose, then the numbers.
fn sections(ui: &mut egui::Ui, theme: &Theme, d: &mut Draft) {
    for (g, group) in Group::ALL.into_iter().enumerate() {
        widgets::disclosure(ui, theme, group.label(), "", &mut d.open[g]);
        if !d.open[g] {
            continue;
        }
        for (i, token) in TOKENS.iter().enumerate().filter(|(_, t)| t.group == group && !t.reserved) {
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    label_cell(ui, theme, token.label).on_hover_text(token.hint);
                    let mut c = (token.get)(&d.theme).to_array();
                    if let Some(set) = d.data.colors[i] {
                        c = set;
                    }
                    let at = egui::Rect::from_min_size(ui.cursor().min, ui.spacing().interact_size);
                    let picked = crate::text_props::color_button_with(
                        ui,
                        "theme-colour",
                        &mut c,
                        egui::color_picker::Alpha::OnlyBlend,
                    ) != crate::text_props::Change::None;
                    // Many of these are the colour of the window behind them.
                    let edge = Stroke::new(1.0, theme.roles.border);
                    ui.painter().rect_stroke(at, style::RADIUS, edge, egui::StrokeKind::Inside);
                    if hex_field(ui, token.label, &mut c) || picked {
                        d.data.colors[i] = Some(c);
                    }
                    let tip = match token.missing {
                        Missing::Base => format!("Back to the {} base's colour", d.data.base.label().to_lowercase()),
                        Missing::Same(..) | Missing::Derived => "Follow the theme's other colours again".into(),
                    };
                    reset(ui, theme, d.data.colors[i].is_some(), tip, || d.data.colors[i] = None);
                });
            });
        }
        ui.add_space(style::S4);
    }
    let numbers = &mut d.open[Group::ALL.len()];
    widgets::disclosure(ui, theme, "Strength and widths", "", numbers);
    if !*numbers {
        return;
    }
    for (i, key) in STYLE.iter().enumerate() {
        ui.push_id(("style", i), |ui| {
            ui.horizontal(|ui| {
                label_cell(ui, theme, key.label).on_hover_text(key.hint);
                ui.spacing_mut().slider_width = 60.0;
                let mut v = (key.get)(&d.theme);
                if widgets::slider(ui, &theme.roles, &mut v, key.min..=key.max, "", false).changed() {
                    d.data.style[i] = Some((v * 100.0).round() / 100.0);
                }
                let tip = format!("Back to the {} base's value", d.data.base.label().to_lowercase());
                reset(ui, theme, d.data.style[i].is_some(), tip, || d.data.style[i] = None);
            });
        });
    }
}

fn reset(ui: &mut egui::Ui, theme: &Theme, enabled: bool, tip: String, f: impl FnOnce()) {
    ui.add_enabled_ui(enabled, |ui| {
        if widgets::icon_button(ui, theme, Icon::Reset, || tip.clone()).clicked() {
            f();
        }
    });
}

/// A `#rrggbb` field. Keeps what is typed while it has focus and changes `c`
/// as soon as it reads as a colour.
fn hex_field(ui: &mut egui::Ui, label: &str, c: &mut [u8; 4]) -> bool {
    let id = ui.make_persistent_id("hex");
    let typing = ui.memory(|m| m.has_focus(id));
    let kept = typing.then(|| ui.data(|d| d.get_temp::<String>(id))).flatten();
    let mut text = kept.unwrap_or_else(|| file::color_text(*c));
    let edit = crate::widgets::text_edit(&mut text)
        .id(id)
        .char_limit(9)
        .font(style::mono(style::TEXT_SMALL))
        .desired_width(HEX_W);
    let resp = ui.add(edit);
    ui.ctx().accesskit_node_builder(id, |n| n.set_label(format!("{label}, hex colour")));
    let new = resp.changed().then(|| file::parse_color(text.trim())).flatten().filter(|n| n != c);
    ui.data_mut(|d| d.insert_temp(id, text));
    if let Some(n) = new {
        *c = n;
    }
    new.is_some()
}

/// What will be hard to read (a warning only: any theme can be saved).
fn contrast_note(ui: &mut egui::Ui, theme: &Theme, weak: &[(&'static str, f32, f32)]) {
    let r = &theme.roles;
    if weak.is_empty() {
        widgets::status_dot(ui, r.success, "Text is readable on every background");
        return;
    }
    widgets::status_dot(ui, r.warning, format!("Some text may be hard to read (below {READABLE}:1)"));
    let mut lines: Vec<String> = vec![];
    for (what, ratio, _) in weak.iter().take(WEAK_SHOWN) {
        lines.push(format!("{what} {ratio:.1}:1"));
    }
    if weak.len() > WEAK_SHOWN {
        lines.push(format!("and {} more", weak.len() - WEAK_SHOWN));
    }
    note(ui, r.text_hint, lines.join(", "));
}

fn footer(ui: &mut egui::Ui, theme: &Theme, d: &mut Draft, action: &mut Option<EditorAction>) {
    if d.closing {
        ui.label(RichText::new("Save the changes to this theme?").color(theme.roles.text));
        widgets::dialog_footer(ui, theme, |ui| {
            if widgets::primary_button(ui, theme, "Save").clicked() {
                *action = Some(EditorAction::SaveAndClose);
            }
            if widgets::danger_button(ui, theme, "Discard").clicked() {
                *action = Some(EditorAction::Close);
            }
            if widgets::button(ui, "Keep editing").clicked() {
                d.closing = false;
            }
        });
        return;
    }
    let unsaved = d.unsaved();
    widgets::dialog_footer(ui, theme, |ui| {
        ui.add_enabled_ui(unsaved, |ui| {
            if widgets::primary_button(ui, theme, "Save").clicked() {
                *action = Some(EditorAction::Save);
            }
        });
        ui.add_enabled_ui(unsaved, |ui| {
            if widgets::button(ui, "Revert changes").on_hover_text("Back to the theme as last saved").clicked() {
                d.data = d.saved.clone();
                d.error = None;
            }
        });
        if widgets::button(ui, "Close").clicked() {
            if unsaved {
                d.closing = true;
            } else {
                *action = Some(EditorAction::Close);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &str) -> (ThemesUi, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("void-themes-ui-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (ThemesUi { store: Some(Store::open(Some(dir.clone()))), ..Default::default() }, dir)
    }

    /// Runs `f` for one frame; returns what it returns.
    fn frame<R>(ctx: &egui::Context, events: Vec<egui::Event>, mut f: impl FnMut(&mut egui::Ui) -> R) -> R {
        let mut out = None;
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 900.0)));
        let input = egui::RawInput { events, screen_rect, ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| out = Some(f(ui)));
        output.textures_delta.clear();
        out.expect("ran")
    }

    #[test]
    fn a_draft_is_written_only_by_save_and_renames_its_file() {
        let (mut ui, dir) = state("save");
        let stem = ui.store().add(ThemeData::new("Dusk", BaseLook::Dark)).unwrap();
        let data = ui.store().get(&stem).unwrap().data.clone();
        ui.editor = Some(Draft::new(stem.clone(), data));
        let d = ui.editor.as_mut().unwrap();
        assert!(!d.unsaved());
        d.data.colors[0] = Some([1, 2, 3, 255]);
        d.data.name = "Dawn".into();
        d.update();
        assert!(d.unsaved());
        assert_eq!(ui.draft_theme().unwrap().roles.letterbox, Color32::from_rgb(1, 2, 3), "shown before it is saved");
        assert_eq!(file::load(&dir.join("Dusk.toml")).unwrap().colors[0], None, "not written yet");
        assert_eq!(ui.save_draft().as_deref(), Some("Dawn"));
        assert!(!dir.join("Dusk.toml").exists());
        assert_eq!(file::load(&dir.join("Dawn.toml")).unwrap().colors[0], Some([1, 2, 3, 255]));
        let d = ui.editor.as_mut().unwrap();
        assert!(!d.unsaved());
        // No name: refused with a message, the file and the draft stay.
        d.data.name = "  ".into();
        assert_eq!(ui.save_draft(), None);
        assert!(ui.editor.as_ref().unwrap().error.is_some());
        assert!(dir.join("Dawn.toml").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn importing_asks_first_and_never_overwrites_by_itself() {
        let (mut ui, dir) = state("import");
        let from = dir.with_extension("files");
        let _ = std::fs::remove_dir_all(&from);
        let mut data = ThemeData::new("Dusk", BaseLook::Light);
        data.colors[1] = Some([9, 8, 7, 255]);
        ui.write_export(&from.join("dusk"), &data);
        assert_eq!(ui.message.as_ref().map(|m| m.1), Some(false), "{:?}", ui.message);
        let path = from.join("dusk.toml");
        ui.offer_import(&path);
        assert!(ui.store().customs.is_empty(), "only offered");
        assert_eq!(ui.finish_import(None).as_deref(), Some("Dusk"));
        assert_eq!(ui.store().get("Dusk").unwrap().data, data, "the same theme after export and import");
        // Again: a copy beside it, or over it when the user says so.
        ui.offer_import(&path);
        assert_eq!(ui.finish_import(None).as_deref(), Some("Dusk 2"));
        ui.offer_import(&path);
        assert_eq!(ui.finish_import(Some("Dusk".into())).as_deref(), Some("Dusk"));
        assert_eq!(ui.store().customs.len(), 2);
        // A file that is no theme: a reason to show, nothing added.
        std::fs::write(from.join("bad.toml"), [0xff, 0, 1]).unwrap();
        ui.offer_import(&from.join("bad.toml"));
        assert!(ui.import.as_ref().unwrap().theme.is_err());
        assert_eq!(ui.finish_import(None), None);
        assert_eq!(ui.store().customs.len(), 2);
        let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(from));
    }

    #[test]
    fn the_hex_field_changes_the_colour_once_it_reads_as_one() {
        let ctx = egui::Context::default();
        crate::style::install_fonts(&ctx);
        let mut c = [0, 0, 0, 255];
        let mut id = None;
        for _ in 0..2 {
            frame(&ctx, vec![], |ui| {
                id = Some(ui.make_persistent_id("hex"));
                hex_field(ui, "Accent", &mut c)
            });
        }
        ctx.memory_mut(|m| m.request_focus(id.unwrap()));
        frame(&ctx, vec![], |ui| hex_field(ui, "Accent", &mut c));
        for _ in 0..9 {
            let pressed = |pressed| egui::Event::Key {
                key: egui::Key::Backspace,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Default::default(),
            };
            frame(&ctx, vec![pressed(true), pressed(false)], |ui| hex_field(ui, "Accent", &mut c));
        }
        assert_eq!(c, [0, 0, 0, 255], "half a colour changes nothing");
        assert!(!frame(&ctx, vec![egui::Event::Text("#C186f".into())], |ui| hex_field(ui, "Accent", &mut c)));
        assert!(frame(&ctx, vec![egui::Event::Text("9".into())], |ui| hex_field(ui, "Accent", &mut c)));
        assert_eq!(c, [0xc1, 0x86, 0xf9, 255]);
    }

    #[test]
    fn the_editor_draws_every_section_without_changing_the_theme() {
        let ctx = egui::Context::default();
        crate::style::install_fonts(&ctx);
        for p in presets::all() {
            let mut d = Draft::new("x".into(), p.data.clone());
            d.open = [true; Group::ALL.len() + 1];
            for _ in 0..3 {
                frame(&ctx, vec![], |ui| {
                    head(ui, &p.theme, &mut d.data);
                    sections(ui, &p.theme, &mut d);
                    contrast_note(ui, &p.theme, &d.weak);
                    footer(ui, &p.theme, &mut d, &mut None);
                });
            }
            assert!(!d.unsaved(), "{} changed by being shown", p.id);
        }
    }
}

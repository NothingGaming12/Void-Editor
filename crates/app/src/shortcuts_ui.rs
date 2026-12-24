//! Keyboard shortcuts: the searchable rebinding list (Preferences >
//! Keyboard) and the F1 quick view (the same list, read-only, with a button
//! to the Preferences page).
//!
//! * Type in the search box to filter by action name, group, id or key.
//! * Click a key cap, then press the new combination. Esc cancels, Backspace
//!   or Delete clears that binding; the **+** cap adds another binding.
//! * A combination another action already uses opens a warning with **Swap**
//!   (the other action gets the key this slot had), **Replace** (the other
//!   action loses it) and **Cancel**.
//! * Every change is written to `keymap.toml` at once (see
//!   [`Keymap::render_toml`](crate::keymap::Keymap::render_toml): only actions
//!   that differ from the defaults, and the rest of a hand-edited file is
//!   kept). **Reset** per action and **Reset all** restore the defaults.
//!
//! The list is one column: the longest action labels (a sentence for speed
//! ramps, bleep, transitions) don't fit beside their key caps in two columns
//! of the fixed window, so they wrap in a label column instead. The window
//! has a fixed size; the list scrolls inside it. Mouse-gesture rows are
//! read-only.

use crate::keymap::{Action, Binding, CHEAT_SHEET_SIZE, Keymap, MOUSE, Resolve};
use crate::keymap_presets::Preset;
use crate::theme::Theme;
use egui::{Event, Key, Modifiers, Sense, Stroke, StrokeKind, Vec2};
use std::path::PathBuf;

/// Widest action-name column (long labels wrap inside it).
const LABEL_W: f32 = 430.0;

/// What a click on a key cap is rebinding: an action's existing binding
/// (`Some(index)`) or a new one (`None`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub action: Action,
    pub index: Option<usize>,
}

/// A combination that another action already uses, waiting for Swap / Replace / Cancel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub slot: Slot,
    pub binding: Binding,
    pub others: Vec<Action>,
}

/// State of the shortcuts window.
pub struct ShortcutsUi {
    pub query: String,
    capture: Option<Slot>,
    conflict: Option<Conflict>,
    message: Option<String>,
    /// A preset switch waiting for Keep / Discard / Cancel (there are custom bindings).
    switching: Option<Preset>,
    /// Where changes are written (`None` = don't save; tests use a scratch file).
    path: Option<PathBuf>,
}

impl Default for ShortcutsUi {
    fn default() -> Self {
        Self::with_path(Keymap::user_path())
    }
}

impl ShortcutsUi {
    pub fn with_path(path: Option<PathBuf>) -> Self {
        Self { query: String::new(), capture: None, conflict: None, message: None, switching: None, path }
    }

    /// True while the window waits for a key press: global shortcuts must not fire.
    pub fn capturing(&self) -> bool {
        self.capture.is_some()
    }

    #[cfg(test)]
    pub fn pending_conflict(&self) -> Option<&Conflict> {
        self.conflict.as_ref()
    }

    /// Start rebinding `slot` (cancels a pending warning).
    pub fn begin(&mut self, slot: Slot) {
        self.conflict = None;
        self.message = None;
        self.capture = Some(slot);
    }

    /// Stop capturing and drop a pending warning.
    pub fn cancel(&mut self) {
        self.capture = None;
        self.conflict = None;
    }

    /// Write `km` to keymap.toml (the welcome dialog uses it too).
    pub fn save(&mut self, km: &Keymap) {
        self.persist(km);
    }

    fn persist(&mut self, km: &Keymap) {
        let Some(path) = &self.path else { return };
        if let Err(e) = km.save_to(path) {
            log::error!("keymap: can't save {}: {e}", path.display());
            self.message = Some(format!("Couldn't save {}: {e}", path.display()));
        }
    }

    /// A key was pressed while capturing. Esc cancels; Backspace / Delete
    /// clear the slot; anything else becomes the binding, or opens the
    /// conflict warning when another action has it.
    pub fn on_press(&mut self, km: &mut Keymap, key: Key, modifiers: Modifiers) {
        let Some(slot) = self.capture else { return };
        let bare = !(modifiers.ctrl || modifiers.command || modifiers.shift || modifiers.alt);
        if bare && key == Key::Escape {
            self.cancel();
            return;
        }
        if bare && matches!(key, Key::Backspace | Key::Delete) {
            if let Some(i) = slot.index {
                km.clear_slot(slot.action, i);
                self.persist(km);
            }
            self.cancel();
            return;
        }
        let Some(binding) = Binding::from_press(key, modifiers) else { return };
        self.capture = None;
        // Pressing the slot's own combination again changes nothing.
        if slot.index.and_then(|i| km.bindings(slot.action).get(i)) == Some(&binding) {
            return;
        }
        let others = km.users_of(binding, slot.action);
        if others.is_empty() {
            km.assign(slot.action, slot.index, binding, Resolve::Replace);
            self.persist(km);
        } else {
            self.conflict = Some(Conflict { slot, binding, others });
        }
    }

    /// Answer the conflict warning: `Some(how)` applies it, `None` cancels.
    pub fn resolve(&mut self, km: &mut Keymap, how: Option<Resolve>) {
        let Some(c) = self.conflict.take() else { return };
        if let Some(how) = how {
            km.assign(c.slot.action, c.slot.index, c.binding, how);
            self.persist(km);
        }
    }

    pub fn reset(&mut self, km: &mut Keymap, action: Action) {
        self.cancel();
        km.reset(action);
        self.persist(km);
    }

    /// Pick a preset from the dropdown: applied at once when there are no
    /// custom bindings, else it waits for [`ShortcutsUi::finish_switch`].
    pub fn choose_preset(&mut self, km: &mut Keymap, preset: Preset) {
        self.cancel();
        if preset == km.preset() {
            return;
        }
        if km.custom_actions().is_empty() {
            km.set_preset(preset, false);
            self.persist(km);
        } else {
            self.switching = Some(preset);
        }
    }

    /// Answer the switch warning: `Some(true)` keeps the custom bindings on
    /// top of the new preset, `Some(false)` drops them, `None` cancels.
    pub fn finish_switch(&mut self, km: &mut Keymap, keep: Option<bool>) {
        let Some(preset) = self.switching.take() else { return };
        if let Some(keep) = keep {
            km.set_preset(preset, keep);
            self.persist(km);
        }
    }

    #[cfg(test)]
    pub fn pending_switch(&self) -> Option<Preset> {
        self.switching
    }

    pub fn reset_all(&mut self, km: &mut Keymap) {
        self.cancel();
        km.reset_all();
        self.persist(km);
    }

    /// Take the key presses while a key cap waits for a combination, before
    /// any shortcut handler sees them (call every frame the editor is shown).
    pub fn capture_keys(&mut self, ctx: &egui::Context, km: &mut Keymap) {
        if self.capture.is_none() {
            return;
        }
        let presses: Vec<(Key, Modifiers)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    Event::Key { key, pressed: true, repeat: false, modifiers, .. } => Some((*key, *modifiers)),
                    _ => None,
                })
                .collect()
        });
        if !presses.is_empty() {
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Key { .. })));
            for (key, modifiers) in presses {
                self.on_press(km, key, modifiers);
            }
        }
    }

    /// The F1 quick view: the list with search, read-only. Returns true when
    /// "Change shortcuts…" was clicked (open Preferences > Keyboard).
    pub fn show(&mut self, ctx: &egui::Context, open: &mut bool, km: &mut Keymap, theme: &Theme) -> bool {
        if !*open {
            return false;
        }
        let mut window_open = *open;
        let mut edit = false;
        // Below the title bar, shorter (the list scrolls) in a short window.
        let area = crate::widgets::dialog_area(ctx);
        let size =
            crate::widgets::fit_window_size(CHEAT_SHEET_SIZE + egui::vec2(0.0, crate::widgets::WINDOW_TITLE_H), area);
        egui::Window::new("Keyboard shortcuts")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .constrain_to(area)
            .fixed_size(size)
            .max_size(size)
            .show(ctx, |ui| {
                crate::widgets::window_title(ui, "Keyboard shortcuts", &mut window_open);
                edit = self.contents(ui, km, theme, false, CHEAT_SHEET_SIZE)
            });
        *open = window_open && !edit;
        edit
    }

    /// The rebinding list (preset picker, search, key caps, conflicts) in
    /// `size`, for Preferences > Keyboard. Call [`Self::capture_keys`] first
    /// each frame.
    pub fn editor(&mut self, ui: &mut egui::Ui, km: &mut Keymap, theme: &Theme, size: Vec2) {
        self.contents(ui, km, theme, true, size);
    }

    /// The list; `editable` adds the preset picker, clickable key caps and
    /// Reset buttons. Returns true when the quick view's "Change shortcuts…"
    /// was clicked.
    fn contents(&mut self, ui: &mut egui::Ui, km: &mut Keymap, theme: &Theme, editable: bool, size: Vec2) -> bool {
        let r = &theme.roles;
        let label_w = (size.x - 330.0).clamp(220.0, LABEL_W);
        let mut go_edit = false;
        if !editable {
            self.cancel();
        }
        if editable {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Keyboard preset").color(r.text_hint));
                let mut pick = km.preset();
                crate::widgets::combo("keymap-preset").selected_text(pick.name()).width(220.0).show_ui(ui, |ui| {
                    for p in Preset::ALL {
                        ui.selectable_value(&mut pick, p, p.name());
                    }
                });
                if pick != km.preset() {
                    self.choose_preset(km, pick);
                }
                let custom = km.custom_actions().len();
                if custom > 0 {
                    ui.label(
                        egui::RichText::new(format!("{custom} custom on top"))
                            .size(crate::style::TEXT_SMALL)
                            .color(r.text_hint),
                    );
                }
            });
            if let Some(p) = self.switching {
                self.switch_box(ui, km, theme, p);
            }
        }
        // The button beside the search field (its letters are wider in the pixel look).
        let beside = if crate::looks::is_pixel() { 190.0 } else { 170.0 };
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::singleline(&mut self.query)
                .hint_text("Search actions or keys")
                .desired_width(size.x - beside);
            let resp = crate::widgets::field(ui, edit);
            if resp.changed() {
                self.cancel();
            }
            if editable {
                ui.add_enabled_ui(!km.all_default(), |ui| {
                    if crate::widgets::button(ui, "Reset all").on_hover_text("Restore every default shortcut").clicked()
                    {
                        self.reset_all(km);
                    }
                });
            } else if ui
                .button("Change shortcuts…")
                .on_hover_text("Rebind keys and pick a keyboard preset in Preferences (Ctrl+,)")
                .clicked()
            {
                go_edit = true;
            }
        });
        if let Some(c) = self.conflict.clone() {
            self.conflict_box(ui, km, theme, &c);
        } else if self.capture.is_some() {
            ui.label(
                egui::RichText::new("Press the new key combination. Esc cancels, Backspace or Delete clears it.")
                    .size(crate::style::TEXT_SMALL)
                    .color(r.accent),
            );
        } else if let Some(m) = &self.message {
            ui.label(egui::RichText::new(m).size(crate::style::TEXT_SMALL).color(r.danger));
        }
        ui.add_space(crate::style::S4);
        let query = self.query.trim().to_lowercase();
        // Never taller than the room left under the header rows (a conflict
        // box or a message above takes some), so the window around it keeps
        // its size.
        let list_h = size.y.min(ui.available_height()).max(0.0);
        egui::ScrollArea::vertical().id_salt(editable).auto_shrink([false, false]).max_height(list_h).show(ui, |ui| {
            let mut shown = 0;
            let mut group = "";
            egui::Grid::new("keys").num_columns(3).spacing([16.0, 4.0]).striped(false).show(ui, |ui| {
                for &a in Action::ALL {
                    if !matches(&query, a, km) {
                        continue;
                    }
                    shown += 1;
                    if a.group() != group {
                        group_title(ui, r, a.group(), group.is_empty());
                        group = a.group();
                        ui.end_row();
                    }
                    self.row(ui, km, theme, a, editable, label_w);
                    ui.end_row();
                }
                let mouse: Vec<_> = MOUSE.iter().filter(|(g, w)| mouse_matches(&query, g, w)).collect();
                if !mouse.is_empty() {
                    shown += mouse.len();
                    group_title(ui, r, "Mouse (fixed)", shown == mouse.len());
                    ui.end_row();
                    for (gesture, what) in mouse {
                        row_label(ui, r, what, label_w);
                        ui.label(
                            egui::RichText::new(*gesture)
                                .font(crate::style::mono(crate::style::TEXT_SMALL))
                                .color(r.text_secondary),
                        );
                        ui.end_row();
                    }
                }
            });
            if shown == 0 {
                ui.label(egui::RichText::new("No action or key matches.").color(r.text_hint));
            }
            ui.add_space(8.0);
            let path = Keymap::user_path().map(|p| p.display().to_string()).unwrap_or_default();
            let note = if editable {
                format!("Changes are saved to {path} as you make them (F5 reloads the file).")
            } else {
                format!("Keyboard preset: {}. Change keys in Preferences > Keyboard (Ctrl+,).", km.preset().name())
            };
            ui.add(
                egui::Label::new(egui::RichText::new(note).size(crate::style::TEXT_SMALL).color(r.text_hint)).wrap(),
            );
        });
        go_edit
    }

    fn switch_box(&mut self, ui: &mut egui::Ui, km: &mut Keymap, theme: &Theme, preset: Preset) {
        let r = &theme.roles;
        let n = km.custom_actions().len();
        egui::Frame::NONE
            .fill(r.field)
            .stroke(Stroke::new(1.0, r.warning))
            .corner_radius(crate::style::RADIUS)
            .inner_margin(crate::style::S8)
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "Switching to {} would overwrite your {n} custom binding{}.",
                        preset.name(),
                        if n == 1 { "" } else { "s" }
                    ))
                    .color(r.warning),
                );
                ui.horizontal(|ui| {
                    if crate::widgets::button(ui, "Keep mine on top").clicked() {
                        self.finish_switch(km, Some(true));
                    }
                    if crate::widgets::button(ui, "Use the preset only").clicked() {
                        self.finish_switch(km, Some(false));
                    }
                    if crate::widgets::button(ui, "Cancel").clicked() {
                        self.finish_switch(km, None);
                    }
                });
            });
    }

    fn conflict_box(&mut self, ui: &mut egui::Ui, km: &mut Keymap, theme: &Theme, c: &Conflict) {
        let r = &theme.roles;
        egui::Frame::NONE
            .fill(r.field)
            .stroke(Stroke::new(1.0, r.warning))
            .corner_radius(crate::style::RADIUS)
            .inner_margin(crate::style::S8)
            .show(ui, |ui| {
                let names: Vec<String> = c.others.iter().map(|a| format!("\"{}\"", short(a.label()))).collect();
                ui.label(
                    egui::RichText::new(format!("{} is already used by {}.", c.binding.label(), names.join(" and ")))
                        .color(r.warning),
                );
                let old = c.slot.index.and_then(|i| km.bindings(c.slot.action).get(i)).map(|b| b.label());
                let swap_hint = match &old {
                    Some(old) => format!("Swap: {} gets {old}.", names.join(" and ")),
                    None => "Swap: it ends up with no key.".to_string(),
                };
                ui.label(
                    egui::RichText::new(format!("{swap_hint} Replace: it loses the key. Cancel: nothing changes."))
                        .size(crate::style::TEXT_SMALL)
                        .color(r.text_hint),
                );
                ui.horizontal(|ui| {
                    if crate::widgets::button(ui, "Swap").clicked() {
                        self.resolve(km, Some(Resolve::Swap));
                    }
                    if crate::widgets::button(ui, "Replace").clicked() {
                        self.resolve(km, Some(Resolve::Replace));
                    }
                    if crate::widgets::button(ui, "Cancel").clicked() {
                        self.resolve(km, None);
                    }
                });
            });
    }

    fn row(&mut self, ui: &mut egui::Ui, km: &mut Keymap, theme: &Theme, a: Action, editable: bool, label_w: f32) {
        let r = &theme.roles;
        row_label(ui, r, a.label(), label_w);
        if !editable {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = crate::style::S4;
                let list = km.bindings(a);
                if list.is_empty() {
                    ui.label(egui::RichText::new("Unbound").size(crate::style::TEXT_SMALL).color(r.text_disabled));
                }
                for b in list {
                    cap(ui, theme, &b.label(), false, Sense::hover());
                }
            });
            ui.label("");
            return;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = crate::style::S4;
            let list: Vec<Binding> = km.bindings(a).to_vec();
            for (i, b) in list.iter().enumerate() {
                let slot = Slot { action: a, index: Some(i) };
                let active = self.capture == Some(slot);
                let text = if active { "Press keys…".to_string() } else { b.label() };
                if cap_button(ui, theme, &text, active)
                    .on_hover_text("Click, then press a new combination (Backspace clears)")
                    .clicked()
                {
                    self.begin(slot);
                }
            }
            let slot = Slot { action: a, index: None };
            let active = self.capture == Some(slot);
            let text = if active {
                "Press keys…"
            } else if list.is_empty() {
                "Unbound, click to set"
            } else {
                "+"
            };
            if cap_button(ui, theme, text, active).on_hover_text("Add a binding").clicked() {
                self.begin(slot);
            }
        });
        if !km.is_default(a) {
            if crate::widgets::small_button(ui, "Reset").on_hover_text("Back to the default keys").clicked() {
                self.reset(km, a);
            }
        } else {
            ui.label("");
        }
    }
}

/// The part of a long label before its first parenthesis or colon.
fn short(label: &str) -> &str {
    label.split([':', '(']).next().unwrap_or(label).trim_end()
}

/// Whether `a` shows for the lower-cased `query`: every word must appear in
/// its name, group, id or one of its bindings.
pub fn matches(query: &str, a: Action, km: &Keymap) -> bool {
    if query.is_empty() {
        return true;
    }
    let mut hay = format!("{} {} {}", a.label(), a.group(), a.id()).to_lowercase();
    for b in km.bindings(a) {
        hay.push(' ');
        hay.push_str(&b.label().to_lowercase());
        hay.push(' ');
        hay.push_str(&b.config_string().to_lowercase());
    }
    query.split_whitespace().all(|w| hay.contains(w))
}

fn mouse_matches(query: &str, gesture: &str, what: &str) -> bool {
    let hay = format!("{gesture} {what} mouse").to_lowercase();
    query.split_whitespace().all(|w| hay.contains(w))
}

/// The action column of a row: one control high with the text centred, so
/// it lines up with the key caps beside it (longer labels wrap).
fn row_label(ui: &mut egui::Ui, r: &crate::theme::Roles, text: &str, label_w: f32) {
    let h = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(Vec2::new(label_w, h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_size(Vec2::new(label_w, h));
        ui.add(egui::Label::new(egui::RichText::new(text).color(r.text)).wrap());
    });
}

/// A group title in the key list: semibold, with room above it (none above
/// the first), sitting on the rows it names.
fn group_title(ui: &mut egui::Ui, r: &crate::theme::Roles, text: &str, first: bool) {
    let h = if first { crate::style::control_h() } else { crate::style::control_h() + crate::style::S12 };
    ui.allocate_ui_with_layout(Vec2::new(0.0, h), egui::Layout::left_to_right(egui::Align::Max), |ui| {
        ui.set_min_height(h);
        ui.label(egui::RichText::new(text).font(crate::style::semibold(crate::style::TEXT_BODY)).color(r.text));
    });
}

/// A key cap that can be clicked; `active` while it waits for a key press.
fn cap_button(ui: &mut egui::Ui, theme: &Theme, text: &str, active: bool) -> egui::Response {
    cap(ui, theme, text, active, Sense::click())
}

/// A key cap; `sense` hover for the read-only quick view.
fn cap(ui: &mut egui::Ui, theme: &Theme, text: &str, active: bool, sense: Sense) -> egui::Response {
    let r = &theme.roles;
    let ink = if active { r.accent } else { r.text_secondary };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), crate::style::mono(crate::style::TEXT_MICRO), ink);
    let pixel = crate::looks::is_pixel();
    let pad = if pixel { Vec2::new(12.8, 6.4) } else { Vec2::new(2.0 * crate::style::S4, crate::style::S4) };
    let (rect, resp) = ui.allocate_exact_size(galley.size() + pad, sense);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let fill = if resp.hovered() && sense.senses_click() { r.widget_hover } else { r.widget };
        let edge = if active { r.accent } else { r.border };
        p.rect_filled(rect, crate::style::RADIUS_SMALL, fill);
        // The pixel look's key brings its own edge.
        if !pixel || active {
            p.rect_stroke(rect, crate::style::RADIUS_SMALL, Stroke::new(1.0, edge), StrokeKind::Inside);
        }
        p.galley(rect.center() - galley.size() / 2.0, galley, ink);
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(s: &str) -> Binding {
        Binding::parse(s).unwrap()
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("void-shortcuts-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("keymap.toml")
    }

    fn ui_at(path: &std::path::Path) -> ShortcutsUi {
        ShortcutsUi::with_path(Some(path.to_path_buf()))
    }

    fn slot(action: Action, index: Option<usize>) -> Slot {
        Slot { action, index }
    }

    #[test]
    fn a_free_combination_is_bound_and_saved() {
        let path = scratch("free");
        let (mut km, mut ui) = (Keymap::defaults(), ui_at(&path));
        ui.begin(slot(Action::Split, Some(0)));
        assert!(ui.capturing());
        ui.on_press(&mut km, Key::F9, Modifiers::CTRL | Modifiers::SHIFT);
        assert!(!ui.capturing() && ui.pending_conflict().is_none());
        assert_eq!(km.bindings(Action::Split), &[b("Ctrl+Shift+F9"), b("Ctrl+K")]);
        let saved = Keymap::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.bindings(Action::Split), km.bindings(Action::Split));
        // A new slot appends.
        ui.begin(slot(Action::SpeedReset, None));
        ui.on_press(&mut km, Key::F8, Modifiers::NONE);
        assert_eq!(km.bindings(Action::SpeedReset), &[b("F8")]);
    }

    #[test]
    fn escape_cancels_and_backspace_or_delete_clear() {
        let path = scratch("keys");
        let (mut km, mut ui) = (Keymap::defaults(), ui_at(&path));
        ui.begin(slot(Action::Split, Some(0)));
        ui.on_press(&mut km, Key::Escape, Modifiers::NONE);
        assert!(!ui.capturing() && km.all_default() && !path.exists());
        ui.begin(slot(Action::Split, Some(0)));
        ui.on_press(&mut km, Key::Backspace, Modifiers::NONE);
        assert_eq!(km.bindings(Action::Split), &[b("Ctrl+K")]);
        ui.begin(slot(Action::Split, Some(0)));
        ui.on_press(&mut km, Key::Delete, Modifiers::NONE);
        assert!(km.bindings(Action::Split).is_empty());
        let saved = Keymap::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(saved.bindings(Action::Split).is_empty(), "a cleared action stays cleared on reload");
        // Escape or Delete *with* a modifier are ordinary combinations.
        ui.begin(slot(Action::Split, None));
        ui.on_press(&mut km, Key::Delete, Modifiers::ALT);
        assert!(!ui.capturing() && km.bindings(Action::Split).contains(&b("Alt+Delete")));
        // Backspace on the "add" slot has nothing to clear: it just stops.
        let mut ui = ui_at(&path);
        ui.begin(slot(Action::Split, None));
        ui.on_press(&mut km, Key::Backspace, Modifiers::NONE);
        assert!(!ui.capturing());
    }

    #[test]
    fn a_taken_combination_asks_before_changing_anything() {
        let path = scratch("conflict");
        let (mut km, mut ui) = (Keymap::defaults(), ui_at(&path));
        ui.begin(slot(Action::Split, Some(0)));
        ui.on_press(&mut km, Key::Z, Modifiers::CTRL);
        let c = ui.pending_conflict().expect("Ctrl+Z belongs to Undo").clone();
        assert_eq!(c.others, vec![Action::Undo]);
        assert_eq!(c.binding, b("Ctrl+Z"));
        assert!(km.all_default() && !path.exists(), "nothing changes until answered");
        ui.resolve(&mut km, None);
        assert!(km.all_default() && ui.pending_conflict().is_none() && !path.exists());

        for (how, undo_keys) in [(Resolve::Swap, vec![b("S")]), (Resolve::Replace, vec![])] {
            let mut km = Keymap::defaults();
            let mut ui = ui_at(&path);
            ui.begin(slot(Action::Split, Some(0)));
            ui.on_press(&mut km, Key::Z, Modifiers::CTRL);
            ui.resolve(&mut km, Some(how));
            assert_eq!(km.bindings(Action::Split), &[b("Ctrl+Z"), b("Ctrl+K")]);
            assert_eq!(km.bindings(Action::Undo), undo_keys.as_slice());
            let saved = Keymap::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap();
            for &a in Action::ALL {
                assert_eq!(saved.bindings(a), km.bindings(a), "{}", a.id());
            }
        }
        // The slot's own key again is not a conflict and changes nothing.
        let mut km = Keymap::defaults();
        let mut ui = ui_at(&scratch("same"));
        ui.begin(slot(Action::Split, Some(0)));
        ui.on_press(&mut km, Key::S, Modifiers::NONE);
        assert!(ui.pending_conflict().is_none() && km.all_default());
    }

    #[test]
    fn reset_buttons_restore_and_save() {
        let path = scratch("reset");
        let (mut km, mut ui) = (Keymap::defaults(), ui_at(&path));
        ui.begin(slot(Action::Split, Some(0)));
        ui.on_press(&mut km, Key::F9, Modifiers::NONE);
        ui.begin(slot(Action::Delete, Some(0)));
        ui.on_press(&mut km, Key::F8, Modifiers::NONE);
        ui.reset(&mut km, Action::Split);
        assert!(km.is_default(Action::Split) && !km.is_default(Action::Delete));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("split") && text.contains("delete"), "{text}");
        ui.reset_all(&mut km);
        assert!(km.all_default());
        assert!(!std::fs::read_to_string(&path).unwrap().contains("delete"));
    }

    #[test]
    fn search_filters_by_name_group_id_and_key() {
        let km = Keymap::defaults();
        let hits = |q: &str| Action::ALL.iter().filter(|&&a| matches(q, a, &km)).copied().collect::<Vec<_>>();
        assert_eq!(hits("").len(), Action::ALL.len());
        assert!(hits("split").contains(&Action::Split));
        assert!(hits("SPLIT".to_lowercase().as_str()).contains(&Action::Split));
        assert!(hits("ctrl+k").contains(&Action::Split));
        assert!(hits("ctrl+shift+z").contains(&Action::Redo));
        assert!(hits("ripple_delete").contains(&Action::RippleDelete));
        assert!(hits("playback").contains(&Action::PlayPause));
        assert!(hits("ctrl bracket").contains(&Action::SpeedUp), "words match in any order");
        assert!(hits("zzzz").is_empty());
        assert!(!hits("split").contains(&Action::Undo));
        assert!(mouse_matches("scrub", "Drag ruler / empty lane", "Scrub"));
        assert!(!mouse_matches("split", "Wheel", "Pan timeline"));
    }

    fn frame(ctx: &egui::Context, events: Vec<Event>, mut f: impl FnMut(&egui::Context)) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| f(ui.ctx()));
        out.textures_delta.clear();
    }

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    /// Through the real window: the press is taken (nothing else sees it) and bound.
    #[test]
    fn the_window_captures_the_press_before_anything_else() {
        let path = scratch("window");
        let theme = Theme::load();
        let (mut km, mut ui) = (Keymap::defaults(), ui_at(&path));
        let ctx = egui::Context::default();
        let size = egui::vec2(700.0, 400.0);
        let editor = |c: &egui::Context, ui: &mut ShortcutsUi, km: &mut Keymap| {
            ui.capture_keys(c, km);
            egui::Window::new("prefs").show(c, |u| ui.editor(u, km, &theme, size));
        };
        frame(&ctx, vec![], |c| editor(c, &mut ui, &mut km));
        ui.begin(slot(Action::AddMarker, Some(0)));
        let mut seen = vec![];
        frame(&ctx, vec![press(Key::F7, Modifiers::NONE)], |c| {
            editor(c, &mut ui, &mut km);
            seen = c.input(|i| i.events.clone());
        });
        assert!(seen.iter().all(|e| !matches!(e, Event::Key { .. })), "the key was consumed: {seen:?}");
        assert!(!ui.capturing());
        assert_eq!(km.bindings(Action::AddMarker), &[b("F7")]);
        // The F1 quick view is read-only: an in-flight capture is dropped and keys pass through.
        ui.begin(slot(Action::AddMarker, None));
        let mut open = true;
        frame(&ctx, vec![press(Key::F6, Modifiers::NONE)], |c| {
            ui.show(c, &mut open, &mut km, &theme);
            seen = c.input(|i| i.events.clone());
        });
        assert!(!ui.capturing() && open);
        assert!(seen.iter().any(|e| matches!(e, Event::Key { .. })), "the quick view takes no keys");
        assert_eq!(km.bindings(Action::AddMarker), &[b("F7")]);
    }

    /// The window has one fixed size whatever the screen does, with a search box and the list inside.
    #[test]
    fn shortcuts_window_has_a_fixed_size_with_and_without_a_filter() {
        let theme = Theme::load();
        let ctx = egui::Context::default();
        let (mut km, mut ui) = (Keymap::defaults(), ShortcutsUi::with_path(None));
        let mut open = true;
        let mut sizes = vec![];
        for (h, query) in [(900.0, ""), (900.0, ""), (700.0, "split"), (900.0, "zzzz"), (900.0, "")] {
            ui.query = query.into();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, h))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |u| {
                ui.show(u.ctx(), &mut open, &mut km, &theme);
            });
            out.textures_delta.clear();
            let rect = ctx
                .memory(|m| {
                    m.areas()
                        .visible_layer_ids()
                        .into_iter()
                        .filter(|l| l.order == egui::Order::Middle)
                        .filter_map(|l| m.area_rect(l.id))
                        .next()
                })
                .expect("the window is shown");
            sizes.push(rect.size());
        }
        let first = sizes[1];
        assert!(sizes[1..].iter().all(|s| (*s - first).length() < 1.0), "{sizes:?}");
        assert!(first.y <= CHEAT_SHEET_SIZE.y + 60.0 && first.x <= CHEAT_SHEET_SIZE.x + 60.0, "{first:?}");
    }

    #[test]
    fn switching_presets_asks_only_when_custom_bindings_would_be_overwritten() {
        let path = scratch("presets");
        let (mut km, mut ui) = (Keymap::defaults(), ui_at(&path));
        // No custom bindings: applied at once and saved with the preset.
        ui.choose_preset(&mut km, Preset::Premiere);
        assert_eq!(ui.pending_switch(), None);
        assert_eq!(km.preset(), Preset::Premiere);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("preset = \"premiere\""), "{text}");
        assert_eq!(Keymap::from_toml(&text).unwrap().bindings(Action::Split), &[b("Ctrl+K")]);
        // A custom key on top of Premiere, then a switch: it waits.
        ui.begin(slot(Action::AddShake, None));
        ui.on_press(&mut km, Key::F9, Modifiers::NONE);
        ui.choose_preset(&mut km, Preset::Resolve);
        assert_eq!(ui.pending_switch(), Some(Preset::Resolve));
        assert_eq!(km.preset(), Preset::Premiere, "nothing changes until answered");
        ui.finish_switch(&mut km, None);
        assert_eq!(km.preset(), Preset::Premiere);
        // Keep mine: Resolve, with F9 still adding a shake block.
        ui.choose_preset(&mut km, Preset::Resolve);
        ui.finish_switch(&mut km, Some(true));
        assert_eq!(km.preset(), Preset::Resolve);
        assert_eq!(km.bindings(Action::AddShake), &[b("F9")]);
        assert_eq!(km.bindings(Action::Split), &[b("Ctrl+B")]);
        let back = Keymap::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(back.preset(), Preset::Resolve);
        assert_eq!(back.custom_actions(), vec![Action::AddShake]);
        // Use the preset only: the custom key is gone, and the file has no overrides.
        ui.choose_preset(&mut km, Preset::Void);
        ui.finish_switch(&mut km, Some(false));
        assert!(km.all_default() && km.preset() == Preset::Void);
        assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), "[bindings]");
    }
}

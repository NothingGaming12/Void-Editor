//! The "Effects" section in the properties panel of a video or image clip:
//! the **Add effect** menu and the clip's effects in the order they are drawn
//! (vignette, the stack of `void_core::fx`, glow).
//!
//! The stack's rows are built from the `void_core::EFFECTS` table, so a new
//! effect needs no code here. Every change is applied live (the preview
//! redraws as you drag), one gesture is one undo step, and edits apply to
//! all selected video clips; text and audio clips are skipped by the model.
//! Copy / Paste effects take the whole section to other clips.

use crate::app::EditorApp;
use crate::icons::Icon;
use crate::theme::{Roles, Theme};
use egui::{Layout, RichText};
use void_core::{
    Clip, ClipEffect, EFFECTS, EffectGroup, EffectSet, Glow, MAX_CLIP_EFFECTS, ParamKind, ParamSpec, Project,
    StackEdit, StreamRef, Vignette,
};

/// Undo label of every parameter edit (they merge into one step per gesture).
const LABEL: &str = "Edit effects";

/// What was done to the section this frame.
enum Change {
    Stack(StackEdit),
    Vignette(Option<Vignette>, &'static str),
    Glow(Option<Glow>, &'static str),
}

/// A change and whether its gesture is over.
type Edit = Option<(Change, bool)>;

pub fn show(app: &mut EditorApp, ui: &mut egui::Ui, clip: &Clip) {
    let theme = app.theme.clone();
    let mut edit: Edit = None;
    let mut mono = false;
    crate::widgets::section_with(ui, &theme, "Effects", "Drawn from top to bottom", |ui| {
        let add = egui::Button::new("Add effect").small();
        let (_, menu) = egui::containers::menu::MenuButton::from_button(add).ui(ui, |ui| {
            edit = add_menu(ui, &theme, clip, &mut mono);
        });
        let _ = menu;
    });
    if clip.effects.is_empty() && clip.vignette.is_none() && clip.glow.is_none() {
        crate::widgets::hint(ui, &theme, "No effects");
    }

    if let Some(v) = clip.vignette {
        edit = vignette_rows(ui, &theme, v).or(edit);
    }
    for (i, e) in clip.effects.iter().enumerate() {
        ui.push_id(("effect", i), |ui| {
            edit = stack_rows(ui, &theme, clip, i, e).or(edit.take());
        });
    }
    if let Some(g) = clip.glow {
        edit = glow_rows(ui, &theme, g).or(edit);
    }

    let ids: Vec<_> = app.selection.iter().copied().collect();
    if mono {
        app.edit("Black and white", |p| {
            p.update_color(&ids, |mut g| {
                (g.mono, g.off) = (true, false);
                g
            })
        });
        app.status = Some("Black and white is on: see the Color section".into());
        return;
    }
    let Some((change, done)) = edit else {
        if !ui.input(|i| i.pointer.any_down()) {
            app.finish_live(LABEL);
        }
        return;
    };
    let mut p = app.project.clone();
    let (changed, label) = match change {
        Change::Stack(e) => (p.edit_effects(&ids, &e), e.label()),
        Change::Vignette(v, label) => (p.set_vignette(&ids, v.map(Vignette::clamped)), label),
        Change::Glow(g, label) => (p.set_glow(&ids, g.map(Glow::clamped)), label),
    };
    if changed || label == LABEL {
        app.apply_live(label, p, done);
    }
}

/// The grouped **Add effect** menu. Vignette and glow are there once per clip.
fn add_menu(ui: &mut egui::Ui, theme: &Theme, clip: &Clip, mono: &mut bool) -> Edit {
    let mut edit = None;
    let full = clip.effects.len() >= MAX_CLIP_EFFECTS;
    let entry = |ui: &mut egui::Ui, enabled: bool, label: &str, tip: &str| {
        let hit = ui.add_enabled(enabled, egui::Button::new(label)).on_hover_text(tip).clicked();
        if hit {
            ui.close();
        }
        hit
    };
    for (n, group) in EffectGroup::ALL.into_iter().enumerate() {
        if n > 0 {
            ui.separator();
        }
        crate::widgets::hint(ui, theme, group.label());
        for s in EFFECTS.iter().filter(|s| s.group == group) {
            if entry(ui, !full, s.label, s.tip) {
                edit = Some((Change::Stack(StackEdit::Add(s.id)), true));
            }
        }
        match group {
            EffectGroup::Light => {
                if entry(ui, clip.vignette.is_none(), "Vignette", "Darken the picture towards its edges") {
                    edit = Some((Change::Vignette(Some(Vignette::default()), "Add effect"), true));
                }
                if entry(ui, clip.glow.is_none(), "Glow", "A soft bloom around the bright parts of the picture") {
                    edit = Some((Change::Glow(Some(Glow::default()), "Add effect"), true));
                }
            }
            EffectGroup::Color => {
                let on = clip.color.is_some_and(|g| g.mono && !g.off);
                *mono |= entry(ui, !on, "Black and white", "Remove the colour (a switch in the Color section)");
            }
            _ => {}
        }
    }
    edit
}

/// What a click in an effect's title row asks for.
#[derive(Copy, Clone, PartialEq)]
enum Title {
    Enable(bool),
    Remove,
    Reset,
    Up,
    Down,
}

/// An effect's title row: on / off, its name, then reset, move and remove.
/// `order` is `None` for an effect with a fixed place, else whether it can
/// move up and down.
fn title_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    tip: &str,
    on: bool,
    can_reset: bool,
    order: Option<[bool; 2]>,
) -> Option<Title> {
    let mut hit = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let mut on = on;
        let ink = if on { theme.roles.text } else { theme.roles.text_hint };
        if crate::widgets::checkbox(ui, &mut on, RichText::new(label).color(ink)).on_hover_text(tip).changed() {
            hit = Some(Title::Enable(on));
        }
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            let mut button = |ui: &mut egui::Ui, enabled: bool, icon: Icon, tip: &str, what: Title| {
                ui.add_enabled_ui(enabled, |ui| {
                    if crate::widgets::icon_button(ui, theme, icon, || tip.to_string()).clicked() {
                        hit = Some(what);
                    }
                });
            };
            button(ui, true, Icon::Trash, "Remove this effect", Title::Remove);
            button(ui, can_reset, Icon::Reset, "Reset to the defaults", Title::Reset);
            if let Some([up, down]) = order {
                button(ui, down, Icon::ChevronDown, "Move down (drawn later)", Title::Down);
                button(ui, up, Icon::ChevronUp, "Move up (drawn earlier)", Title::Up);
            }
        });
    });
    hit
}

/// A slider with a number field; double-click puts it back to `default`.
/// `value` is in stored units, shown times `scale`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn slider_row(
    ui: &mut egui::Ui,
    r: &Roles,
    label: &str,
    tip: &str,
    value: &mut f32,
    [min, max, default]: [f32; 3],
    scale: f32,
    suffix: &str,
) -> Option<bool> {
    ui.horizontal(|ui| {
        crate::widgets::row_label(ui, label, r.text_hint);
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            // The rail takes what the number field leaves.
            let gap = ui.spacing().item_spacing.x;
            ui.spacing_mut().slider_width = (ui.available_width() - 80.0 - 2.0 * gap).clamp(24.0, 160.0);
            let mut v = *value * scale;
            let resp = crate::widgets::slider(ui, r, &mut v, min * scale..=max * scale, suffix, false);
            let hit = if resp.double_clicked() {
                *value = default;
                Some(true)
            } else if resp.changed() || resp.drag_stopped() {
                *value = v / scale;
                Some(!resp.dragged() && !resp.has_focus())
            } else {
                None
            };
            resp.on_hover_text(format!("{tip} (double-click to reset)"));
            hit
        })
        .inner
    })
    .inner
}

/// A 0…1 parameter as [`slider_row`].
fn percent(ui: &mut egui::Ui, r: &Roles, label: &str, tip: &str, v: &mut f32, max: f32, default: f32) -> Option<bool> {
    slider_row(ui, r, label, tip, v, [0.0, max, default], 100.0, " %")
}

fn stack_rows(ui: &mut egui::Ui, theme: &Theme, clip: &Clip, i: usize, e: &ClipEffect) -> Edit {
    let effect = e.effect.clone();
    // Which of this kind it is (edits reach the same one on every selected clip).
    let nth = clip.effects[..i].iter().filter(|o| o.effect == e.effect).count();
    let spec = e.spec();
    let tip = spec.map_or_else(
        || format!("This version has no effect \"{}\": it is kept in the project and skipped", e.effect),
        |s| s.tip.to_string(),
    );
    let order = Some([i > 0, i + 1 < clip.effects.len()]);
    if let Some(t) = title_row(ui, theme, e.label(), &tip, e.enabled, !e.is_default(), order) {
        let edit = match t {
            Title::Enable(on) => StackEdit::Enable { effect, nth, on },
            Title::Remove => StackEdit::Remove { effect, nth },
            Title::Reset => StackEdit::Reset { effect, nth },
            Title::Up | Title::Down => StackEdit::Move { effect, nth, up: t == Title::Up },
        };
        return Some((Change::Stack(edit), true));
    }
    let mut edit = None;
    for p in spec.filter(|_| e.enabled).map_or(&[][..], |s| s.params) {
        if p.when.is_some_and(|(key, v)| e.value(key) != v) {
            continue;
        }
        if let Some((value, done)) = param_row(ui, theme, p, e.value(p.key)) {
            let set = StackEdit::Set { effect: effect.clone(), nth, key: p.key, value };
            edit = Some((Change::Stack(set), done));
        }
    }
    edit
}

/// One parameter of the table: its new value and whether the gesture is over.
fn param_row(ui: &mut egui::Ui, theme: &Theme, p: &ParamSpec, mut v: f32) -> Option<(f32, bool)> {
    let range = [p.min, p.max, p.default];
    match p.kind {
        ParamKind::Percent => slider_row(ui, &theme.roles, p.label, p.tip, &mut v, range, 100.0, " %"),
        ParamKind::Pixels => slider_row(ui, &theme.roles, p.label, p.tip, &mut v, range, 1.0, " px"),
        ParamKind::Degrees => slider_row(ui, &theme.roles, p.label, p.tip, &mut v, range, 1.0, "°"),
        ParamKind::Toggle => crate::widgets::prop_row(ui, theme, p.label, |ui| {
            let mut on = v > 0.5;
            let hit = crate::widgets::checkbox(ui, &mut on, "").on_hover_text(p.tip).changed();
            v = on as u8 as f32;
            hit.then_some(true)
        }),
        ParamKind::Choice(names) => crate::widgets::prop_row(ui, theme, p.label, |ui| {
            let options: Vec<(usize, &str)> = names.iter().copied().enumerate().collect();
            let mut at = v as usize;
            let hit = crate::widgets::segmented(ui, theme, &mut at, &options);
            v = at as f32;
            hit.then_some(true)
        }),
    }
    .map(|done| (v, done))
}

/// A colour button (opaque); true while the colour is being changed.
pub(crate) fn swatch(ui: &mut egui::Ui, salt: &str, c: &mut [u8; 3]) -> bool {
    use crate::text_props::{Change as Picked, color_button_with};
    let mut rgba = [c[0], c[1], c[2], 255];
    let changed = color_button_with(ui, salt, &mut rgba, egui::color_picker::Alpha::Opaque) != Picked::None;
    if changed {
        *c = [rgba[0], rgba[1], rgba[2]];
    }
    changed
}

fn vignette_rows(ui: &mut egui::Ui, theme: &Theme, mut v: Vignette) -> Edit {
    let r = &theme.roles;
    let d = Vignette::default();
    let tip = "Darken the picture towards its edges. Drawn before the effects below";
    let can_reset = Vignette { off: false, ..v } != d;
    if let Some(t) = title_row(ui, theme, "Vignette", tip, !v.off, can_reset, None) {
        let (v, label) = match t {
            Title::Enable(on) => {
                (Some(Vignette { off: !on, ..v }), if on { "Turn effect on" } else { "Turn effect off" })
            }
            Title::Reset => (Some(Vignette { off: v.off, ..d }), "Reset effect"),
            _ => (None, "Remove effect"),
        };
        return Some((Change::Vignette(v, label), true));
    }
    if v.off {
        return None;
    }
    let mut hit = percent(ui, r, "Amount", "How dark the corners get", &mut v.amount, 1.0, d.amount);
    hit = hit.or(slider_row(
        ui,
        r,
        "Size",
        "How far from the centre it ends (100 % = in the corners)",
        &mut v.size,
        [Vignette::MIN_SIZE, 1.0, d.size],
        100.0,
        " %",
    ));
    let soft = percent(ui, r, "Softness", "How far in towards the centre it fades", &mut v.softness, 1.0, d.softness);
    let tip = "0 % follows the shape of the picture, 100 % is a circle";
    let round = percent(ui, r, "Roundness", tip, &mut v.roundness, 1.0, d.roundness);
    hit = hit.or(soft).or(round);
    let color = crate::widgets::prop_row(ui, theme, "Colour", |ui| swatch(ui, "vignette", &mut v.color));
    hit = hit.or(color.then_some(false));
    hit.map(|done| (Change::Vignette(Some(v), LABEL), done))
}

fn glow_rows(ui: &mut egui::Ui, theme: &Theme, mut g: Glow) -> Edit {
    let r = &theme.roles;
    let d = Glow::default();
    let tip = "A soft bloom around the bright parts of the picture. Drawn after the effects above";
    let can_reset = Glow { off: false, ..g } != d;
    if let Some(t) = title_row(ui, theme, "Glow", tip, !g.off, can_reset, None) {
        let (g, label) = match t {
            Title::Enable(on) => (Some(Glow { off: !on, ..g }), if on { "Turn effect on" } else { "Turn effect off" }),
            Title::Reset => (Some(Glow { off: g.off, ..d }), "Reset effect"),
            _ => (None, "Remove effect"),
        };
        return Some((Change::Glow(g, label), true));
    }
    if g.off {
        return None;
    }
    let threshold =
        percent(ui, r, "Threshold", "How bright a part must be to glow", &mut g.threshold, 1.0, d.threshold);
    let amount = percent(ui, r, "Intensity", "Strength of the added light", &mut g.amount, Glow::MAX_AMOUNT, d.amount);
    let radius = percent(ui, r, "Radius", "Size of the bloom", &mut g.radius, 1.0, d.radius);
    let mut hit = threshold.or(amount).or(radius);
    let tint = crate::widgets::prop_row(ui, theme, "Tint", |ui| {
        let mut on = g.tint.is_some();
        let mut hit = None;
        let tip = "Give the glow one colour instead of the picture's own";
        if crate::widgets::checkbox(ui, &mut on, "").on_hover_text(tip).changed() {
            g.tint = on.then_some([255, 200, 140]);
            hit = Some(true);
        }
        if let Some(c) = &mut g.tint
            && swatch(ui, "glow", c)
        {
            hit = Some(false);
        }
        hit
    });
    hit = hit.or(tint);
    hit.map(|done| (Change::Glow(Some(g), LABEL), done))
}

/// The selected clips effects can go on: video and images.
fn targets(project: &Project, ids: impl IntoIterator<Item = void_core::ClipId>) -> Vec<void_core::ClipId> {
    ids.into_iter()
        .filter(|id| project.clip(*id).is_some_and(|(_, c)| c.stream == StreamRef::Video && !c.is_synthetic()))
        .collect()
}

impl EditorApp {
    /// Copy the effects (stack, vignette, glow) of the first selected video
    /// clip, else the one under the playhead.
    pub fn copy_effects(&mut self) {
        let from = targets(&self.project, self.speed_targets()).first().copied();
        let Some((_, clip)) = from.and_then(|id| self.project.clip(id)) else {
            self.status = Some("Select a video clip to copy its effects".into());
            return;
        };
        let set = EffectSet::of(clip);
        self.status = Some(if set.is_empty() { "Effects copied (none)" } else { "Effects copied" }.into());
        self.tools.effects_clipboard = Some(set);
    }

    /// Replace the effects of every selected video and image clip with the
    /// copied ones: one undo step, "Paste effects".
    pub fn paste_effects(&mut self) {
        let Some(set) = self.tools.effects_clipboard.clone() else {
            self.status = Some("Nothing copied: use Copy effects first".into());
            return;
        };
        let ids = targets(&self.project, self.selection.iter().copied());
        if ids.is_empty() {
            self.status = Some("Select the clips to paste the effects onto".into());
            return;
        }
        let n = ids.len();
        self.edit("Paste effects", |p| p.paste_effects(&ids, &set));
        self.status = Some(format!("Effects pasted on {n} clip{}", if n == 1 { "" } else { "s" }));
    }
}

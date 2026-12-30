//! The look's colours, all of them made from the chosen theme: `dress` turns
//! a theme into what the widgets paint with in this look, and leaves the
//! colours the frames, keys and wells are drawn in ([`Skin`]).

use super::super::material::Ids;
use super::super::palette::{HOVER, PRESSED, REST, light, shade};
use crate::theme::{Roles, Theme, contrast, luminance, mix};
use egui::Color32;
use std::cell::Cell;

/// Opacity of filled controls. Just short of opaque, which marks them as
/// controls and not as flat fills (`material`).
pub const SOLID: u8 = 248;

/// What the look draws its own shapes with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Skin {
    /// Round everything raised, and the hard shadow.
    pub outline: Color32,
    /// Behind the panels.
    pub desk: Color32,
    /// The three surfaces.
    pub panel: Color32,
    pub dense: Color32,
    pub bar: Color32,
    /// A panel's frame: its face, lit edge and shaded edge.
    pub frame: [Color32; 3],
    /// A button: lit edge, face, lip; and its face and lit edge under the pointer.
    pub key: [Color32; 3],
    pub key_hover: [Color32; 2],
    /// Something chosen: lit edge, face, lip.
    pub lit: [Color32; 3],
    /// The floor of a field, and the light along its lower edge.
    pub well: Color32,
    pub well_edge: Color32,
    pub accent: Color32,
    pub disabled: Color32,
    /// The text's three shades.
    pub plain_inks: [Color32; 3],
    /// The icons' tones: accent, success, danger, info, warning.
    pub tones: [Color32; 5],
    /// Dark ink on light panels.
    pub light: bool,
}

thread_local!(static SKIN: Cell<Option<Skin>> = const { Cell::new(None) });

/// The colours in force.
pub fn skin() -> Skin {
    SKIN.get().unwrap_or_else(|| {
        dress(Theme::nothing().clone());
        SKIN.get().expect("dress sets it")
    })
}

impl Skin {
    /// The edge of a tick box or a colour, clear of the board in every theme (3:1).
    pub fn box_edge(&self) -> Color32 {
        readable(self.key[0], self.plain_inks[0], &[self.panel, self.dense])
    }

    pub fn ids(&self) -> Ids {
        Ids { panel: self.panel, dense: self.dense, bar: self.bar, panel_r: super::PANEL_R, menu_r: super::MENU_R }
    }

    fn of(t: &Theme) -> Self {
        let r = &t.roles;
        let light = luminance(r.panel) > luminance(r.text);
        let outline = if light { mix(r.text, r.panel, 0.2) } else { mix(r.letterbox, r.shadow, 0.5) };
        // Darker outlines than the panels in every theme, black ones included.
        let outline =
            if !light && contrast(outline, r.panel) < 1.06 { mix(outline, Color32::BLACK, 0.45) } else { outline };
        // Clear of each other: the surfaces are told apart by their exact fill.
        let panel = r.panel;
        let dense = apart(r.timeline, &[panel]);
        let bar = apart(mix(r.panel, r.widget, 0.35), &[panel, dense]);
        // White or grey borders of a high-contrast theme would be loud four cells wide.
        let strong = contrast(r.border, r.panel) > 5.0;
        let face = if strong { mix(r.widget, r.border, 0.18) } else { mix(r.widget_hover, r.border, 0.5) };
        let glint = if light { Color32::WHITE } else { r.text };
        let edges = |face: Color32, up: f32, down: f32| {
            [mix(face, glint, if light { 0.75 } else { up }), face, mix(face, outline, if light { 0.28 } else { down })]
        };
        let frame = if strong { [r.border, face, mix(face, outline, 0.5)] } else { edges(face, 0.26, 0.5) };
        let key = edges(r.widget, 0.2, 0.62);
        let over = edges(r.widget_hover, 0.36, 0.62);
        let lit = t.accent_fill();
        Self {
            outline,
            desk: if light { mix(r.letterbox, outline, 0.12) } else { mix(r.letterbox, outline, 0.35) },
            panel,
            dense,
            bar,
            frame: [frame[1], frame[0], frame[2]],
            key,
            key_hover: [over[1], over[0]],
            lit: [mix(lit, r.accent, 0.45), lit, mix(lit, outline, if light { 0.22 } else { 0.5 })],
            well: r.field,
            well_edge: if strong { r.border } else { mix(r.border, glint, 0.12) },
            accent: r.accent,
            disabled: r.text_disabled,
            plain_inks: [r.text, r.text_secondary, r.text_hint],
            tones: [r.accent, r.success, r.danger, r.info, r.warning]
                .map(|c| readable(c, r.text, &[panel, bar, r.widget, r.widget_hover, r.lanes, r.field])),
            light,
        }
    }
}

/// `c`, or its nearest neighbour that is none of `taken`.
fn apart(c: Color32, taken: &[Color32]) -> Color32 {
    let mut c = c;
    while taken.contains(&c) {
        c = Color32::from_rgb(c.r(), c.g(), if c.b() > 127 { c.b() - 1 } else { c.b() + 1 });
    }
    c
}

/// `c` moved towards `ink` until it stands out on every one of `backs` (3:1).
fn readable(c: Color32, ink: Color32, backs: &[Color32]) -> Color32 {
    (0..=20)
        .map(|i| mix(c, ink, i as f32 / 20.0))
        .find(|c| backs.iter().all(|b| contrast(*c, *b) >= 3.0))
        .unwrap_or(ink)
}

/// `theme` as the look's widgets paint with it: the same colours, with the
/// code of `material` in the fills that become keys, wells and frames.
pub fn dress(theme: Theme) -> Theme {
    let skin = Skin::of(&theme);
    SKIN.set(Some(skin));
    let mut t = theme;
    let solid = |c: Color32| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), SOLID);
    let r: &mut Roles = &mut t.roles;
    r.raised = skin.panel;
    r.timeline = Color32::TRANSPARENT;
    r.widget = light(REST);
    r.widget_hover = light(HOVER);
    r.widget_active = light(PRESSED);
    r.field = shade(120);
    // Opaque fills are flat; anything the size of a control is one.
    t.accent_fill = solid(t.accent_fill);
    t.accent_pressed = t.accent_fill;
    t.primary = solid(t.primary);
    t.primary_hover = solid(t.primary_hover);
    t.danger_fill = solid(t.danger_fill);
    t
}

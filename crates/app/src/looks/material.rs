//! What a painted shape stands for, shared by the looks that turn the
//! finished frame into their own material (`aero`, `pixel`; `glass` has its
//! own copy tuned to its lenses).
//!
//! Widgets paint plain rectangles in the look's palette, and the palette
//! doubles as a code: translucent white is a raised control (stronger = more
//! lit), translucent black a well, any other translucent colour a tinted
//! control, and the two opaque panel fills a panel.

use super::palette::{HOVER, PRESSED, REST};
use egui::epaint::RectShape;
use egui::{Color32, CornerRadius, Margin, Vec2};

/// Controls narrower than this stay plain (rails, ticks, scroll bars).
pub const MIN_SIDE: f32 = 10.0;

/// The fills and radii that mark a look's panels.
pub struct Ids {
    pub panel: Color32,
    pub dense: Color32,
    /// A bar of a material of its own (the same as `dense`: none).
    pub bar: Color32,
    pub panel_r: u8,
    /// Menus and windows are filled `panel` with at least this radius.
    pub menu_r: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// A panel of the main window.
    Panel,
    /// The timeline.
    Dense,
    /// A bar of the main window, in a look where bars are no panels.
    Bar,
    /// A menu, popup or dialog.
    Floating,
    /// A raised control, 0 at rest to 1 pressed.
    Control { lit: f32 },
    /// A field or track, `depth` 0 to 1; a focused one has a coloured edge.
    Well { depth: f32, edge: Option<Color32> },
    /// A control filled with a colour (active toggles, primary buttons).
    Tint { colour: Color32, amount: f32 },
}

/// The kind of surface `r` stands for and how far it has faded in, or `None`
/// if it is drawn as it is.
pub fn classify(r: &RectShape, ids: &Ids) -> Option<(Kind, f32)> {
    if !super::may_be_surface(r) {
        return None;
    }
    let (a, nw) = (r.fill.a(), r.corner_radius.nw);
    if r.fill == ids.dense && nw == ids.panel_r {
        return Some((Kind::Dense, 1.0));
    }
    if r.fill == ids.bar && nw == ids.panel_r {
        return Some((Kind::Bar, 1.0));
    }
    if nw >= ids.menu_r && a > 0 && is_faded(r.fill, ids.panel) {
        let kind = if nw == ids.panel_r { Kind::Panel } else { Kind::Floating };
        return Some((kind, a as f32 / 255.0));
    }
    if r.rect.size().min_elem() < MIN_SIDE || a == 0 || a == 255 {
        return None;
    }
    let [cr, cg, cb, _] = r.fill.to_array();
    let (max, min) = (cr.max(cg).max(cb), cr.min(cg).min(cb));
    if max as f32 <= a as f32 * 0.08 {
        let s = r.stroke.color;
        let hue = s.r().max(s.g()).max(s.b()) - s.r().min(s.g()).min(s.b());
        let edge = (r.stroke.width > 0.0 && s.a() == 255 && hue > 24).then_some(s);
        return Some((Kind::Well { depth: a as f32 / 255.0, edge }, 1.0));
    }
    if (max - min) as f32 <= a as f32 * 0.08 {
        // Fading in from nothing: icon buttons, list rows.
        return Some((Kind::Control { lit: strength(a) }, (a as f32 / REST as f32).min(1.0)));
    }
    let c = |v: u8| ((v as f32 / a as f32).min(1.0) * 255.0).round() as u8;
    let amount = a as f32 / 255.0;
    Some((Kind::Tint { colour: Color32::from_rgb(c(cr), c(cg), c(cb)), amount }, (amount * 5.0).min(1.0)))
}

/// Whether egui painted `c` as a radio button. A slider's knob has the same
/// fill, but its outline is the text's colour instead of a faint edge.
pub fn is_radio(c: &egui::epaint::CircleShape) -> bool {
    c.radius >= 5.0 && c.fill.a() > 0 && c.fill.a() < 255 && c.stroke.width > 0.0 && c.stroke.color.a() < 255
}

/// How lit a control with fill alpha `a` is: 0 at rest, 1 pressed.
pub fn strength(a: u8) -> f32 {
    ((a as f32 - REST as f32).max(0.0) / (PRESSED - REST) as f32).min(1.0)
}

/// How lit a hovered control is.
pub fn hover() -> f32 {
    strength(HOVER)
}

/// `c` is the opaque `of`, faded by any amount.
fn is_faded(c: Color32, of: Color32) -> bool {
    let a = c.a() as f32 / 255.0;
    let near = |x: u8, y: u8| (x as f32 - y as f32 * a).abs() <= 1.6;
    near(c.r(), of.r()) && near(c.g(), of.g()) && near(c.b(), of.b())
}

/// Where the floating panels of the main window sit: `gap` between them and
/// `pad` inside.
pub fn frame(part: super::Part, flat: egui::Frame, ids: &Ids, gap: f32, pad: f32) -> egui::Frame {
    use super::Part;
    let (g, pad) = (gap.round() as i8, pad.round() as i8);
    let outer = |left, right, top, bottom| Margin { left, right, top, bottom };
    let panel = |fill, outer_margin, inner_margin| egui::Frame {
        fill,
        corner_radius: CornerRadius::same(ids.panel_r),
        outer_margin,
        inner_margin,
        ..egui::Frame::NONE
    };
    match part {
        Part::Top => {
            let end = if flat.inner_margin.right == 0 { 6 } else { pad };
            panel(ids.panel, outer(g, g, g, 0), Margin { left: pad, right: end, top: 0, bottom: 0 })
        }
        Part::Tools => panel(ids.panel, outer(g, g, 0, 0), Margin::symmetric(pad, 0)),
        Part::Timeline => panel(ids.dense, outer(g, g, g, 0), Margin { left: 7, right: 9, top: 7, bottom: 8 }),
        Part::Status => panel(ids.panel, outer(g, g, g, g), Margin::symmetric(pad, 0)),
        Part::Left => panel(ids.panel, outer(g, 0, g, g), Margin::same(pad)),
        Part::Right => panel(ids.panel, outer(0, g, g, g), Margin::same(pad)),
        Part::Centre(true) => panel(ids.panel, Margin::same(g), Margin::same(pad)),
        Part::Centre(false) => egui::Frame::NONE,
    }
}

/// The spacing, radii and flat fills a look with its own material wants from
/// egui; it draws edges and shadows itself.
pub fn style(style: &mut egui::Style, m: &super::Metrics, compact: bool, menu_r: u8, window_r: u8) {
    let s = &mut style.spacing;
    s.interact_size.y = if compact { m.control_h - 2.0 } else { m.control_h };
    if !compact {
        s.item_spacing = Vec2::new(7.0, 6.0);
        s.button_padding = Vec2::new(10.0, 4.0);
        s.window_margin = Margin::same(16);
    }
    s.menu_margin = Margin::symmetric(9, 8);
    // The fade is painted in the panel's flat fill, which these don't have.
    s.scroll.fade.strength = 0.0;
    let v = &mut style.visuals;
    v.window_corner_radius = CornerRadius::same(window_r);
    v.menu_corner_radius = CornerRadius::same(menu_r);
    v.window_shadow = egui::Shadow::NONE;
    v.popup_shadow = egui::Shadow::NONE;
    v.window_stroke = egui::Stroke::NONE;
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Rect;

    #[test]
    fn the_palette_is_a_code_for_surfaces() {
        let ids = Ids {
            panel: Color32::from_rgb(240, 220, 180),
            dense: Color32::from_rgb(1, 2, 3),
            bar: Color32::from_rgb(9, 8, 7),
            panel_r: 9,
            menu_r: 7,
        };
        let of = |fill, r: u8, size| {
            let rect = Rect::from_min_size(egui::Pos2::ZERO, size);
            classify(&RectShape::filled(rect, r, fill), &ids).map(|k| k.0)
        };
        let big = Vec2::splat(40.0);
        assert_eq!(of(ids.panel, 9, big), Some(Kind::Panel));
        assert_eq!(of(ids.panel.gamma_multiply(0.5), 7, big), Some(Kind::Floating));
        assert_eq!(of(ids.dense, 9, big), Some(Kind::Dense));
        assert_eq!(of(ids.bar, 9, big), Some(Kind::Bar));
        assert_eq!(of(super::super::palette::light(REST), 3, big), Some(Kind::Control { lit: 0.0 }));
        assert_eq!(of(super::super::palette::light(PRESSED), 3, big), Some(Kind::Control { lit: 1.0 }));
        assert!(matches!(of(super::super::palette::shade(90), 3, big), Some(Kind::Well { edge: None, .. })));
        assert!(matches!(of(Color32::from_rgba_unmultiplied(200, 20, 20, 200), 3, big), Some(Kind::Tint { .. })));
        // Opaque, square or slim shapes stay as painted.
        assert_eq!(of(Color32::RED, 3, big), None);
        assert_eq!(of(super::super::palette::light(REST), 0, big), None);
        assert_eq!(of(super::super::palette::light(REST), 3, Vec2::new(40.0, 4.0)), None);
    }
}

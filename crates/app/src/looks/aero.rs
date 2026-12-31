//! Frutiger Aero: bright, glassy and wet. A computed summer sky with bubbles
//! behind white gel panels, and shiny blue and green controls.
//!
//! Widgets paint plain shapes; [`State::finish`] turns those that stand for a
//! surface (`material::classify`) into shiny ones drawn by
//! `void_render::GlossRenderer`, in place, so the order of everything is kept.

use super::material::{self, Ids, Kind};
use super::{Metrics, Part, palette};
use eframe::egui_wgpu;
use egui::layers::ShapeIdx;
use egui::{Color32, CornerRadius, LayerId, Pos2, Rect, Shape, Vec2};
use std::cell::RefCell;
use void_render::{Gloss, GlossRenderer};

pub const PANEL_R: u8 = 12;
pub const MENU_R: u8 = 9;
pub const WINDOW_R: u8 = 14;
/// Clips and blocks on the timeline.
pub const CLIP_R: u8 = 5;

const IDS: Ids = Ids {
    panel: palette::AERO_PANEL,
    dense: palette::AERO_DENSE,
    bar: palette::AERO_DENSE,
    panel_r: PANEL_R,
    menu_r: MENU_R,
};
/// Share of a deep button lightened by its highlight: more would wash out its white label.
pub const DEEP_GLOSS: f32 = 0.09;

pub fn style(style: &mut egui::Style, compact: bool) {
    material::style(style, &Metrics::FRUTIGER_AERO, compact, MENU_R, WINDOW_R);
    style.spacing.icon_width = 15.0;
    style.visuals.selection.bg_fill = palette::AERO_LIT;
}

pub fn frame(part: Part, flat: egui::Frame) -> egui::Frame {
    let m = Metrics::FRUTIGER_AERO;
    material::frame(part, flat, &IDS, m.gap, m.pad)
}

// ---- Materials ---------------------------------------------------------------

fn rgba(c: Color32, a: f32) -> [f32; 4] {
    [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, a]
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const EDGE: Color32 = hex(0x1c5f92);
const SHADE: Color32 = hex(0x06304f);

/// Convert lengths given in points to pixels.
fn px(mut g: Gloss, k: f32) -> Gloss {
    for v in [&mut g.radius, &mut g.border_width, &mut g.shadow_soft, &mut g.shadow_y, &mut g.well] {
        *v *= k;
    }
    g
}

/// The panels of the main window: white gel, a band of light along the top.
fn panel(size: Vec2) -> Gloss {
    // The start screen is mostly empty: let the sky through.
    let clear = if size.x > 520.0 && size.y > 320.0 { 0.06 } else { 0.0 };
    let height = size.y;
    Gloss {
        radius: PANEL_R as f32,
        border_width: 1.0,
        opacity: 1.0,
        top: rgba(hex(0xf6fcff), 0.82 - clear),
        bottom: rgba(hex(0xe6f5fd), 0.76 - clear),
        border: rgba(EDGE, 0.55),
        gloss: 0.50,
        // The same band on every panel, half of a slim bar.
        gloss_to: (20.0 / height).min(0.46),
        rim: 0.95,
        shadow: rgba(SHADE, 0.34),
        shadow_soft: 7.0,
        shadow_y: 2.5,
        ..Default::default()
    }
}

/// Menus and dialogs: the same gel, almost solid (they cover other text).
fn floating(size: Vec2, radius: u8) -> Gloss {
    let height = size.y;
    Gloss {
        radius: radius as f32,
        top: rgba(hex(0xf8fdff), 0.985),
        bottom: rgba(hex(0xe3f3fb), 0.975),
        gloss_to: (30.0 / height).min(0.46),
        border: rgba(EDGE, 0.75),
        // Darker than the rest: over black footage a blue one would glow.
        shadow: rgba(hex(0x010a12), 0.42),
        shadow_soft: 16.0,
        shadow_y: 6.0,
        ..panel(size)
    }
}

/// A raised control, bluer and brighter as it lights up.
fn control(lit: f32) -> Gloss {
    let mix = |a: u32, b: u32| crate::theme::mix(hex(a), hex(b), lit.min(1.0));
    Gloss {
        border_width: 1.0,
        opacity: 1.0,
        top: rgba(mix(0xeef8fe, 0xcdeeff), 1.0),
        bottom: rgba(mix(0xa3cfe9, 0x6cc6f5), 1.0),
        border: rgba(mix(0x4d86ab, 0x1671b0), 0.95),
        gloss: 0.72,
        gloss_to: 0.46,
        rim: 0.85,
        pool: 0.35 + 0.35 * lit,
        shadow: rgba(SHADE, 0.22),
        shadow_soft: 2.0,
        shadow_y: 1.0,
        ..Default::default()
    }
}

/// A control filled with `colour`.
fn tint(colour: Color32) -> Gloss {
    let deep = crate::theme::contrast(colour, Color32::WHITE) > 3.0;
    let dark = crate::theme::mix(colour, Color32::BLACK, 0.42);
    let (top, bottom) = if deep {
        (crate::theme::mix(colour, Color32::BLACK, 0.06), colour)
    } else {
        (crate::theme::mix(colour, Color32::WHITE, 0.45), colour)
    };
    Gloss {
        top: rgba(top, 1.0),
        bottom: rgba(bottom, 1.0),
        border: rgba(dark, 1.0),
        gloss: if deep { DEEP_GLOSS } else { 0.45 },
        rim: if deep { 0.50 } else { 0.8 },
        pool: if deep { 0.55 } else { 0.6 },
        ..control(0.0)
    }
}

/// A field pressed into the gel: white, shaded from its top edge.
fn well(depth: f32, edge: Option<Color32>) -> Gloss {
    let floor = crate::theme::mix(Color32::WHITE, hex(0xb4d4e7), (depth * 1.4).min(1.0));
    Gloss {
        border_width: if edge.is_some() { 1.6 } else { 1.0 },
        opacity: 1.0,
        top: rgba(floor, 0.96),
        bottom: rgba(crate::theme::mix(floor, Color32::WHITE, 0.5), 0.96),
        border: edge.map_or(rgba(EDGE, 0.62), |c| rgba(c, 1.0)),
        well: 3.0,
        ..Default::default()
    }
}

// ---- Drawing -----------------------------------------------------------------

struct Backdrop;

impl egui_wgpu::CallbackTrait for Backdrop {
    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(g) = resources.get::<GlossRenderer>() {
            super::glass::whole_window(&info, pass);
            g.paint_sky(pass);
        }
    }
}

struct Surface(u32);

impl egui_wgpu::CallbackTrait for Surface {
    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(g) = resources.get::<GlossRenderer>() {
            super::glass::whole_window(&info, pass);
            g.paint(pass, self.0);
        }
    }
}

thread_local! {
    /// This frame's surfaces, in the order of their callbacks' indices.
    static SURFACES: RefCell<Vec<Gloss>> = const { RefCell::new(Vec::new()) };
}

/// Add `g` (lengths in points) over `rect` (global points) and return its
/// shape for the layer whose own coordinates put it at `local`.
fn surface(g: Gloss, rect: Rect, local: Rect, ppp: f32, scale: f32) -> Shape {
    let mut g = px(g, ppp * scale);
    g.border_width = g.border_width.max(1.0);
    g.rect = [rect.left(), rect.top(), rect.right(), rect.bottom()].map(|v| (v * ppp).round());
    let index = SURFACES.with_borrow_mut(|s| {
        s.push(g);
        s.len() as u32 - 1
    });
    Shape::Callback(egui_wgpu::Callback::new_paint_callback(local, Surface(index)))
}

/// The shine on a timeline clip or block painted under it, and its edge.
pub fn clip_light(painter: &egui::Painter, rect: Rect, hover: f32, selected: f32, edge: Color32) {
    let line = crate::theme::mix(SHADE, edge, selected);
    let g = Gloss {
        kind: Gloss::LIGHT,
        opacity: 1.0,
        radius: CLIP_R as f32,
        border_width: 1.0 + 1.2 * selected,
        border: rgba(line, 0.55 + 0.45 * selected),
        gloss: 0.12 + 0.08 * hover,
        gloss_to: 0.30,
        rim: 0.45 + 0.35 * hover,
        shadow: rgba(line, 0.45 * selected),
        shadow_soft: 3.0,
        ..Default::default()
    };
    painter.add(surface(g, rect, rect, painter.pixels_per_point(), 1.0));
}

/// The playhead's head: a drop of red gel; `lit` 0 to 1.
pub fn bead(painter: &egui::Painter, rect: Rect, colour: Color32, lit: f32) {
    let g = Gloss { radius: rect.size().min_elem() / 2.0, gloss: 0.45 + 0.2 * lit, pool: 0.5, ..tint(colour) };
    painter.add(surface(g, rect, rect, painter.pixels_per_point(), 1.0));
}

/// The end-of-frame pass over one layer.
struct Pass<'a> {
    ppp: f32,
    /// The layer's transform (a window popping in).
    scale: f32,
    offset: Vec2,
    pointer: Option<Pos2>,
    /// Main window only: the picture and the timeline's lanes.
    skip: &'a [Rect],
}

impl Pass<'_> {
    fn gloss(&self, g: Gloss, rect: Rect) -> Shape {
        let global = Rect::from_min_max(
            (rect.min.to_vec2() * self.scale + self.offset).to_pos2(),
            (rect.max.to_vec2() * self.scale + self.offset).to_pos2(),
        );
        surface(g, global, rect, self.ppp, self.scale)
    }

    /// A panel's shadow falls outside the area it was laid out in, so its clip opens up.
    fn entry(&self, s: &mut egui::epaint::ClippedShape, window: Rect) {
        if let Shape::Rect(r) = &s.shape
            && matches!(material::classify(r, &IDS), Some((Kind::Panel | Kind::Dense, _)))
        {
            s.clip_rect = window;
        }
        self.convert(&mut s.shape, s.clip_rect);
    }

    fn convert(&self, shape: &mut Shape, clip: Rect) {
        if self.skip.iter().any(|s| s.expand(0.5).contains_rect(clip)) {
            return;
        }
        match shape {
            Shape::Vec(list) => list.iter_mut().for_each(|s| self.convert(s, clip)),
            Shape::Rect(r) => {
                if !r.rect.expand(24.0).intersects(clip) {
                    return;
                }
                match material::classify(r, &IDS) {
                    Some((kind, opacity)) => {
                        // A tinted control fades with its fill (disabled, cross-fading).
                        let opacity =
                            if let Kind::Tint { amount, .. } = kind { (amount / 0.86).min(1.0) } else { opacity };
                        *shape = self.surface(r, kind, opacity);
                    }
                    // Outlines (the focus ring) follow the round controls.
                    None if r.fill.a() == 0 && r.stroke.width > 0.0 && r.corner_radius.nw > 0 => {
                        let round = control_radius(r.rect.size()).round() as u8;
                        r.corner_radius = CornerRadius::same(round.max(r.corner_radius.nw));
                    }
                    None => {}
                }
            }
            // A radio button (a knob's outline is the text colour): a round well.
            Shape::Circle(c) if material::is_radio(c) => {
                let g = Gloss { radius: c.radius, ..well(0.2, None) };
                *shape = self.gloss(g, Rect::from_center_size(c.center, Vec2::splat(2.0 * c.radius)));
            }
            // A slider's knob: a gel bead.
            Shape::Circle(c) if c.radius >= 5.0 && c.fill.a() > 0 && c.fill.a() < 255 && c.stroke.width > 0.0 => {
                let lit = material::strength(c.fill.a());
                let blue = crate::theme::mix(hex(0x58b9f2), hex(0x8fdcff), lit);
                let g = Gloss { radius: c.radius, ..tint(blue) };
                *shape = self.gloss(g, Rect::from_center_size(c.center, Vec2::splat(2.0 * c.radius)));
            }
            _ => {}
        }
    }

    fn surface(&self, r: &egui::epaint::RectShape, kind: Kind, opacity: f32) -> Shape {
        let size = r.rect.size();
        let mut g = match kind {
            Kind::Panel => panel(size),
            Kind::Dense | Kind::Bar => {
                Gloss { top: rgba(hex(0xeef8fd), 0.88), bottom: rgba(hex(0xdceffa), 0.86), gloss: 0.0, ..panel(size) }
            }
            Kind::Floating => floating(size, r.corner_radius.nw),
            Kind::Control { lit } => control(lit),
            Kind::Well { depth, edge } => well(depth, edge),
            Kind::Tint { colour, .. } => tint(colour),
        };
        if g.radius == 0.0 {
            g.radius = control_radius(size);
        }
        g.radius = g.radius.min(size.min_elem() / 2.0);
        g.opacity = opacity;
        let hovered = matches!(kind, Kind::Control { lit } if lit > 0.0) || matches!(kind, Kind::Tint { .. });
        if let Some(p) = self.pointer.filter(|p| hovered && r.rect.contains(*p)) {
            g.pointer = [p.x * self.ppp, p.y * self.ppp, 0.30, 24.0 * self.ppp];
        }
        self.gloss(g, r.rect)
    }
}

/// The radius of a control of size `s`: soft, not a capsule.
fn control_radius(s: Vec2) -> f32 {
    let short = s.min_elem();
    if short <= 20.0 && s.max_elem() < short * 1.3 {
        return 4.5; // A checkbox, not a radio button.
    }
    if short <= 16.0 { short / 2.0 } else { (short * 0.32).min(9.0) }
}

/// Frutiger Aero over the frames of one run.
#[derive(Default)]
pub struct State {
    ready: bool,
}

impl State {
    /// Make the renderer (the first frame of the look). `Err` = why this computer can't.
    pub fn prepare(&mut self, rs: &egui_wgpu::RenderState) -> Result<(), String> {
        if !self.ready {
            let made = GlossRenderer::try_new(&rs.device, rs.target_format).map_err(|e| {
                log::error!("frutiger aero: {e}");
                "the graphics driver refused its shaders".to_string()
            })?;
            rs.renderer.write().callback_resources.insert(made);
            self.ready = true;
        }
        Ok(())
    }

    /// Free everything (the look was switched off).
    pub fn stop(&mut self, rs: &egui_wgpu::RenderState) {
        if self.ready {
            rs.renderer.write().callback_resources.remove::<GlossRenderer>();
            SURFACES.with_borrow_mut(|s| *s = Vec::new());
            self.ready = false;
        }
    }

    /// Start of the frame: the sky behind everything.
    pub fn begin(&mut self, ctx: &egui::Context, rs: &egui_wgpu::RenderState) {
        SURFACES.with_borrow_mut(Vec::clear);
        let size = super::glass::window_px(ctx, rs);
        if let Some(g) = rs.renderer.write().callback_resources.get_mut::<GlossRenderer>() {
            g.prepare_sky(&rs.device, &rs.queue, size, ctx.pixels_per_point());
        }
        ctx.layer_painter(LayerId::background())
            .add(Shape::Callback(egui_wgpu::Callback::new_paint_callback(ctx.content_rect(), Backdrop)));
    }

    /// End of the frame: turn the painted surfaces into gel. `skip` = areas of
    /// the main window whose contents stay as painted.
    pub fn finish(&mut self, ctx: &egui::Context, rs: &egui_wgpu::RenderState, skip: &[Rect]) {
        let window = ctx.content_rect();
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        let mut layers: Vec<LayerId> =
            ctx.memory(|m| m.layer_ids().filter(|l| *l != LayerId::background()).collect::<Vec<_>>());
        layers.push(LayerId::background());
        for layer in layers {
            let t = ctx.layer_transform_to_global(layer).unwrap_or(egui::emath::TSTransform::IDENTITY);
            let skip = if layer == LayerId::background() { skip } else { &[] };
            let pass = Pass { ppp: ctx.pixels_per_point(), scale: t.scaling, offset: t.translation, pointer, skip };
            ctx.graphics_mut(|g| {
                let Some(list) = g.get_mut(layer) else { return };
                for i in 0..list.next_idx().0 {
                    list.mutate_shape(ShapeIdx(i), |s| pass.entry(s, window));
                }
            });
        }
        if let Some(g) = rs.renderer.write().callback_resources.get_mut::<GlossRenderer>() {
            SURFACES.with_borrow(|s| g.set_surfaces(&rs.device, &rs.queue, s));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::contrast;

    fn colour(c: [f32; 4]) -> Color32 {
        let v = |x: f32| (x * 255.0).round() as u8;
        Color32::from_rgb(v(c[0]), v(c[1]), v(c[2]))
    }

    /// `c` over the darkest thing behind a panel (deep sky and deep meadow).
    fn over_worst(c: [f32; 4]) -> [Color32; 2] {
        [hex(0x1a78cc), hex(0x2d7420)].map(|b| crate::theme::mix(b, colour(c), c[3]))
    }

    /// Dark text reads on every light surface at its darkest point.
    #[test]
    fn inks_read_on_every_surface() {
        let t = palette::frutiger_aero();
        let r = &t.roles;
        for (name, g) in [
            ("panel", panel(Vec2::new(250.0, 600.0))),
            ("start", panel(Vec2::splat(900.0))),
            ("menu", floating(Vec2::splat(200.0), MENU_R)),
            ("well", well(0.12, None)),
        ] {
            for bg in over_worst(g.bottom).into_iter().chain(over_worst(g.top)) {
                for (ink_name, ink) in
                    [("text", r.text), ("secondary", r.text_secondary), ("hint", r.text_hint), ("accent", r.accent)]
                {
                    let c = contrast(ink, bg);
                    assert!(c >= 4.5, "{ink_name} on {name} ({bg:?}): {c:.2}");
                }
            }
        }
        for lit in [0.0, material::hover(), 1.0] {
            assert!(contrast(r.text, colour(control(lit).bottom)) >= 4.5, "control {lit}");
        }
    }

    /// White labels read on the deep buttons, under their highlight too.
    #[test]
    fn labels_read_on_shiny_buttons() {
        let t = palette::frutiger_aero();
        for fill in [t.primary(), t.primary_hover, t.danger_fill()] {
            let [r, g, b, _] = fill.to_srgba_unmultiplied();
            let shiny = crate::theme::mix(Color32::from_rgb(r, g, b), Color32::WHITE, DEEP_GLOSS);
            let c = contrast(t.roles.on_fill, shiny);
            assert!(c >= 4.5, "{fill:?}: {c:.2}");
        }
        for k in crate::theme::ClipKind::ALL {
            assert!(contrast(t.roles.on_fill, t.clip_band(k)) >= 4.5, "{k:?}");
        }
    }
}

//! Liquid Glass: how the interface becomes glass.
//!
//! Widgets keep painting plain shapes. At the end of the frame
//! [`State::finish`] walks the frame's paint lists and turns those that stand
//! for a surface into live glass (`void_render::GlassRenderer`), in place, so
//! the order of everything is kept:
//!
//! | Shape (rounded rectangle) | Becomes |
//! |---|---|
//! | filled `palette::PANEL` with [`PANEL_R`], [`MENU_R`], [`WINDOW_R`] | a floating panel, menu or window |
//! | filled `palette::DENSE` | the timeline's denser glass |
//! | translucent white | a frosted control, stronger with its alpha (hover) |
//! | translucent black | a well pressed into the glass (fields, tracks) |
//! | any other translucent colour | tinted glass (active toggles, primary buttons) |
//!
//! Opaque shapes, text, icons and hairlines stay as they are, and nothing over
//! the video picture or inside the timeline's lanes is touched.
//!
//! Panels and their controls look through to the colour field; menus and
//! dialogs look through to the interface under them, which is drawn once more
//! into a texture while one is open.

use super::{Part, palette};
use eframe::egui_wgpu;
use egui::layers::ShapeIdx;
use egui::{Color32, CornerRadius, LayerId, Margin, Pos2, Rect, Shape, Vec2};
use std::cell::RefCell;
use std::time::{Duration, Instant};
use void_render::{Behind, Glass, GlassRenderer};

/// Corner radii, points. Each also tells the pass what the shape is.
pub const PANEL_R: u8 = 17;
pub const MENU_R: u8 = 13;
pub const WINDOW_R: u8 = 20;
/// Clips and blocks on the timeline.
pub const CLIP_R: u8 = 6;
/// The lightest a panel's body gets (luma), so its inks keep their contrast.
pub const PANEL_HI: f32 = 0.25;
/// Controls narrower than this stay plain (rails, ticks, scroll bars).
const MIN_SIDE: f32 = 10.0;

/// Time constant of each of the two easing stages of the field's colours.
const EASE_SECS: f32 = 0.55;
/// After the picture stops changing the field has settled in this time.
const SETTLE: Duration = Duration::from_millis(3600);
/// The field is redrawn at most this often: it moves far too slowly to need more.
const FIELD_STEP: Duration = Duration::from_millis(32);

/// Can this computer draw the look? (`Err` = why not.)
pub fn support(rs: &egui_wgpu::RenderState) -> Result<(), String> {
    // Diagnostics: see the fallback without a computer that needs it.
    if std::env::var_os("VOID_NO_GLASS").is_some_and(|v| v == "1") {
        return Err("it is switched off by VOID_NO_GLASS".into());
    }
    let half_float = rs.adapter.get_texture_format_features(wgpu::TextureFormat::Rgba16Float);
    void_render::glass_support(rs.adapter.get_info().device_type, half_float, rs.target_format)
}

/// egui's style: rounder, roomier, no strokes or shadows of its own.
pub fn style(style: &mut egui::Style, compact: bool) {
    let m = super::Metrics::LIQUID_GLASS;
    let s = &mut style.spacing;
    s.interact_size.y = if compact { m.control_h - 2.0 } else { m.control_h };
    if !compact {
        s.item_spacing = Vec2::new(7.0, 6.0);
        s.button_padding = Vec2::new(11.0, 4.0);
        s.window_margin = Margin::same(16);
    }
    s.menu_margin = Margin::symmetric(9, 8);
    s.icon_width = 16.0;
    s.scroll.bar_width = 5.0;
    // The fade is painted in the panel's flat fill, which glass doesn't have.
    s.scroll.fade.strength = 0.0;
    let v = &mut style.visuals;
    v.window_corner_radius = CornerRadius::same(WINDOW_R);
    v.menu_corner_radius = CornerRadius::same(MENU_R);
    v.window_shadow = egui::Shadow::NONE;
    v.popup_shadow = egui::Shadow::NONE;
    v.window_stroke = egui::Stroke::NONE;
    v.selection.bg_fill = palette::LIT;
}

/// The frame of a part of the main window: a floating panel with a gap round it.
pub fn frame(part: Part, flat: egui::Frame) -> egui::Frame {
    let m = super::Metrics::LIQUID_GLASS;
    let (g, pad) = (m.gap as i8, m.pad as i8);
    let outer = |left, right, top, bottom| Margin { left, right, top, bottom };
    let glass = |fill, outer_margin, inner_margin| egui::Frame {
        fill,
        corner_radius: CornerRadius::same(PANEL_R),
        outer_margin,
        inner_margin,
        ..egui::Frame::NONE
    };
    match part {
        Part::Top => {
            let end = if flat.inner_margin.right == 0 { 6 } else { pad };
            glass(palette::PANEL, outer(g, g, g, 0), Margin { left: pad, right: end, top: 0, bottom: 0 })
        }
        Part::Tools => glass(palette::PANEL, outer(g, g, 0, 0), Margin::symmetric(pad, 0)),
        Part::Timeline => glass(palette::DENSE, outer(g, g, g, 0), Margin { left: 2, right: 8, top: 4, bottom: 6 }),
        Part::Status => glass(palette::PANEL, outer(g, g, 7, 7), Margin::symmetric(pad, 0)),
        Part::Left => glass(palette::PANEL, outer(g, 0, g, g), Margin::same(pad)),
        Part::Right => glass(palette::PANEL, outer(0, g, g, g), Margin::same(pad)),
        Part::Centre(true) => glass(palette::PANEL, Margin::same(g), Margin::same(pad)),
        Part::Centre(false) => egui::Frame::NONE,
    }
}

// ---- Materials ---------------------------------------------------------------

/// Convert lengths given in points to pixels.
fn px(mut g: Glass, k: f32) -> Glass {
    for v in [
        &mut g.radius,
        &mut g.bend,
        &mut g.bend_depth,
        &mut g.outer,
        &mut g.outer_depth,
        &mut g.blur,
        &mut g.rim_width,
        &mut g.shadow_soft,
        &mut g.shadow_y,
        &mut g.shadow_spread,
    ] {
        *v *= k;
    }
    if g.kind == Glass::WELL {
        g.inner_shadow *= k;
    }
    g
}

/// The floating panels of the main window.
fn panel() -> Glass {
    Glass {
        radius: PANEL_R as f32,
        power: 2.5,
        bend: 78.0,
        bend_depth: 22.0,
        outer: 7.0,
        outer_depth: 4.0,
        dispersion: 0.17,
        blur: 9.0,
        saturation: 0.95,
        spill: 0.22,
        lo: 0.055,
        hi: PANEL_HI - 0.02,
        turn: 0.30,
        rim: 0.92,
        rim_width: 1.25,
        inner_shadow: 0.03,
        inner_glow: 0.06,
        base: [0.075, 0.095, 0.145, 0.22],
        shadow: 0.40,
        shadow_soft: 13.0,
        shadow_y: 5.0,
        ..Default::default()
    }
}

/// The timeline: the same glass over a nearly solid, dark body.
fn dense() -> Glass {
    Glass { base: [0.036, 0.047, 0.075, 0.80], hi: 0.20, inner_glow: 0.02, ..panel() }
}

/// Menus, dialogs and windows: thicker, over the interface itself.
fn floating(radius: u8) -> Glass {
    Glass {
        radius: radius as f32,
        bend: 90.0,
        bend_depth: 24.0,
        blur: 24.0,
        saturation: 1.1,
        lo: 0.075,
        hi: PANEL_HI - 0.03,
        base: [0.062, 0.080, 0.120, 0.34],
        rim: 0.95,
        shadow: 0.55,
        shadow_soft: 24.0,
        shadow_y: 10.0,
        ..panel()
    }
}

/// A raised control; `strength` 0 to 1 is how lit it is (rest, hover, press).
fn control(strength: f32) -> Glass {
    Glass {
        power: 2.2,
        bend: 26.0,
        bend_depth: 10.0,
        outer: 3.0,
        outer_depth: 2.5,
        dispersion: 0.20,
        blur: 2.5,
        saturation: 0.65,
        spill: 0.16,
        lo: 0.15 + 0.08 * strength,
        hi: 0.33 + 0.07 * strength,
        turn: 0.20,
        rim: 0.50 + 0.28 * strength,
        rim_width: 0.8,
        inner_shadow: 0.10,
        inner_glow: 0.10,
        shadow: 0.24,
        shadow_soft: 3.5,
        shadow_y: 1.5,
        ..Default::default()
    }
}

/// A well pressed into the glass, `depth` 0 to 1 dark.
fn well(depth: f32) -> Glass {
    Glass {
        kind: Glass::WELL,
        power: 2.2,
        tint: [0.0, 0.0, 0.0, depth],
        rim: 0.34,
        rim_width: 0.8,
        inner_shadow: 3.5,
        ..Default::default()
    }
}

/// The radius of a control of size `s`: a capsule up to a row's height.
fn control_radius(s: Vec2) -> f32 {
    let short = s.min_elem();
    if short <= 34.0 { short / 2.0 } else { 12.0 }
}

// ---- Drawing -----------------------------------------------------------------

/// Draws the colour field behind everything.
struct Backdrop;

impl egui_wgpu::CallbackTrait for Backdrop {
    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(g) = resources.get::<GlassRenderer>() {
            whole_window(&info, pass);
            g.paint_backdrop(pass);
        }
    }
}

/// Draws one surface.
struct Surface {
    index: u32,
    behind: Behind,
}

impl egui_wgpu::CallbackTrait for Surface {
    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(g) = resources.get::<GlassRenderer>() {
            whole_window(&info, pass);
            g.paint(pass, self.index, self.behind);
        }
    }
}

/// Surfaces are placed in window pixels.
pub(super) fn whole_window(info: &egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>) {
    pass.set_viewport(0.0, 0.0, info.screen_size_px[0] as f32, info.screen_size_px[1] as f32, 0.0, 1.0);
}

thread_local! {
    /// This frame's surfaces, in the order of their callbacks' indices.
    static SURFACES: RefCell<Vec<Glass>> = const { RefCell::new(Vec::new()) };
}

/// Add `g` (lengths in points) over `rect` (global points) and return its
/// shape for the layer whose own coordinates put it at `local`.
fn surface(g: Glass, rect: Rect, local: Rect, ppp: f32, scale: f32, behind: Behind) -> Shape {
    let mut g = px(g, ppp * scale);
    // Edges on whole pixels, like egui's own rectangles.
    g.rect = [rect.left(), rect.top(), rect.right(), rect.bottom()].map(|v| (v * ppp).round());
    let index = SURFACES.with_borrow_mut(|s| {
        s.push(g);
        s.len() as u32 - 1
    });
    Shape::Callback(egui_wgpu::Callback::new_paint_callback(local, Surface { index, behind }))
}

/// Light on a timeline clip or block painted under it: sheen, a rim, and a
/// halo of `colour` once `selected`. `hover` and `selected` are 0 to 1.
pub fn clip_light(painter: &egui::Painter, rect: Rect, hover: f32, selected: f32, colour: Color32) {
    let c = |v: u8| v as f32 / 255.0;
    let rgb = [c(colour.r()), c(colour.g()), c(colour.b())];
    let g = Glass {
        kind: Glass::OVERLAY,
        radius: CLIP_R as f32,
        power: 2.3,
        rim: 0.34 + 0.22 * hover + 0.30 * selected,
        rim_width: 0.8 + 0.3 * selected,
        inner_glow: 0.13 + 0.05 * hover + 0.05 * selected,
        inner_shadow: 0.20,
        tint: [rgb[0], rgb[1], rgb[2], 0.95 * selected],
        shadow: 0.55 * selected,
        shadow_soft: 6.0,
        shadow_rgb: [rgb[0], rgb[1], rgb[2], 1.0],
        ..Default::default()
    };
    painter.add(surface(g, rect, rect, painter.pixels_per_point(), 1.0, Behind::Field));
}

/// The playhead's line: a slim rod of clear glass round the exact column.
pub fn rod(painter: &egui::Painter, rect: Rect, lit: f32) {
    let g = Glass {
        radius: rect.width() / 2.0,
        bend: 40.0,
        bend_depth: rect.width() / 2.0,
        dispersion: 0.30,
        blur: 0.5,
        tint: [0.93, 0.98, 1.0, 0.30],
        opacity: 0.55 + 0.2 * lit,
        lo: 0.22,
        hi: 0.70,
        rim: 0.75,
        rim_width: 0.7,
        turn: 0.0,
        inner_shadow: 0.0,
        shadow: 0.35,
        shadow_soft: 3.0,
        shadow_y: 0.0,
        ..control(1.0)
    };
    painter.add(surface(g, rect, rect, painter.pixels_per_point(), 1.0, Behind::Field));
}

/// A drop of clear, bright glass (the playhead's head); `lit` 0 to 1.
pub fn bead(painter: &egui::Painter, rect: Rect, lit: f32) {
    let g = Glass {
        radius: rect.size().min_elem() / 2.0,
        tint: [0.93, 0.98, 1.0, 0.24 + 0.25 * lit],
        bend: 46.0,
        bend_depth: 8.0,
        dispersion: 0.28,
        blur: 0.5,
        lo: 0.38,
        hi: 0.92,
        rim: 1.0,
        rim_width: 1.1,
        inner_shadow: 0.0,
        shadow: 0.55,
        shadow_soft: 3.0 + 3.0 * lit,
        shadow_y: 1.0,
        ..control(1.0)
    };
    painter.add(surface(g, rect, rect, painter.pixels_per_point(), 1.0, Behind::Field));
}

/// Without a picture there is no colour to take up, so the glass itself goes
/// from cool to smoky: `idle` 1 = no picture, 0 = the look's own tints. The
/// lightness stays, so text on it reads the same.
fn smoky(mut g: Glass, idle: f32) -> Glass {
    // Warnings and errors keep their colour whatever is on screen.
    let cool = |c: &[f32; 4]| c[2] >= c[0];
    let grey = |c: &mut [f32; 4], share: f32| {
        let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        for (v, warm) in c.iter_mut().zip([1.05, 0.985, 1.0]) {
            *v += (l * warm - *v) * share * idle;
        }
    };
    if g.kind == Glass::LENS {
        if cool(&g.base) {
            grey(&mut g.base, 0.9);
        }
        if cool(&g.tint) {
            grey(&mut g.tint, 0.68);
        }
    }
    g
}

/// What the end-of-frame pass knows about the layer it is in.
struct Pass<'a> {
    /// How far the field has gone to its colours without a picture, 0 to 1.
    idle: f32,
    ppp: f32,
    /// The layer's transform (a window popping in).
    scale: f32,
    offset: Vec2,
    behind: Behind,
    pointer: Option<Pos2>,
    /// Main window only: the picture and the timeline's lanes.
    skip: &'a [Rect],
}

impl Pass<'_> {
    fn glass(&self, g: Glass, rect: Rect) -> Shape {
        let global = Rect::from_min_max(
            (rect.min.to_vec2() * self.scale + self.offset).to_pos2(),
            (rect.max.to_vec2() * self.scale + self.offset).to_pos2(),
        );
        surface(smoky(g, self.idle), global, rect, self.ppp, self.scale, self.behind)
    }

    /// Convert one entry of a paint list. A panel's shadow falls outside the
    /// area it was laid out in, so its clip opens up.
    fn entry(&self, s: &mut egui::epaint::ClippedShape, window: Rect) {
        let panel = |r: &egui::epaint::RectShape| {
            r.corner_radius.nw == PANEL_R && (r.fill == palette::PANEL || r.fill == palette::DENSE)
        };
        if matches!(&s.shape, Shape::Rect(r) if panel(r)) {
            s.clip_rect = window;
        }
        self.convert(&mut s.shape, s.clip_rect);
    }

    fn convert(&self, shape: &mut Shape, clip: Rect) {
        if self.behind == Behind::Field && self.skip.iter().any(|s| s.expand(0.5).contains_rect(clip)) {
            return;
        }
        match shape {
            Shape::Vec(list) => list.iter_mut().for_each(|s| self.convert(s, clip)),
            Shape::Rect(r) if super::may_be_surface(r) => {
                // Scrolled out of view: nothing to draw.
                if !r.rect.expand(24.0).intersects(clip) {
                    return;
                }
                if let Some(new) = self.rect(r) {
                    *shape = new;
                }
            }
            // A radio button (a knob's outline is the text colour): a round well.
            Shape::Circle(c) if super::material::is_radio(c) => {
                let g = Glass { radius: c.radius, power: 2.0, rim: 0.6, ..well(0.42) };
                let round = self.glass(g, Rect::from_center_size(c.center, Vec2::splat(2.0 * c.radius)));
                // The glass's own edge is too faint to find on a dark panel.
                let faded = (c.stroke.color.a() as f32 / palette::EDGE as f32).min(1.0);
                let edge = egui::Stroke::new(1.0, palette::WELL_EDGE.gamma_multiply(faded));
                *shape = Shape::Vec(vec![round, Shape::circle_stroke(c.center, c.radius - 0.5, edge)]);
            }
            Shape::Circle(c) if c.radius >= 5.0 && c.fill.a() > 0 && c.fill.a() < 255 && c.stroke.width > 0.0 => {
                // A slider's knob: a clear bead.
                let lit = strength(c.fill.a());
                let g = Glass {
                    radius: c.radius,
                    power: 2.0,
                    tint: [0.90, 0.97, 1.0, 0.42 + 0.3 * lit],
                    lo: 0.40,
                    hi: 0.80,
                    rim: 0.9,
                    inner_shadow: 0.0,
                    shadow: 0.45,
                    ..control(1.0)
                };
                *shape = self.glass(g, Rect::from_center_size(c.center, Vec2::splat(2.0 * c.radius)));
            }
            _ => {}
        }
    }

    fn rect(&self, r: &mut egui::epaint::RectShape) -> Option<Shape> {
        let (size, a) = (r.rect.size(), r.fill.a());
        let nw = r.corner_radius.nw;
        if r.fill == palette::DENSE && nw == PANEL_R {
            return Some(self.glass(dense(), r.rect));
        }
        if nw >= MENU_R && a > 0 && is_faded(r.fill, palette::PANEL) {
            let mut g = match (nw, self.behind) {
                (PANEL_R, _) => panel(),
                _ => floating(nw),
            };
            g.radius = g.radius.min(size.min_elem() / 2.0);
            // A slim bar is thinner glass: its two edges must not meet.
            let thin = (size.min_elem() / 56.0).min(1.0);
            (g.bend, g.bend_depth) = (g.bend * thin, g.bend_depth * thin);
            // Fades in and out with its contents.
            g.opacity = a as f32 / 255.0;
            return Some(self.glass(g, r.rect));
        }
        if size.min_elem() < MIN_SIDE {
            return None;
        }
        let radius = control_radius(size);
        if a == 0 || a == 255 {
            // Outlines (the focus ring) follow the round controls.
            if a == 0 && nw < MENU_R && r.stroke.width > 0.0 {
                r.corner_radius = CornerRadius::same(radius.round() as u8);
            }
            return None;
        }
        let [cr, cg, cb, _] = r.fill.to_array();
        let (max, min) = (cr.max(cg).max(cb), cr.min(cg).min(cb));
        // Un-premultiplied colour.
        let c = |v: u8| (v as f32 / a as f32).min(1.0);
        let mut g = if max as f32 <= a as f32 * 0.08 {
            let mut g = well(a as f32 / 255.0);
            // A coloured edge (a focused or dragged field) glows along the rim.
            let s = r.stroke.color;
            let hue = s.r().max(s.g()).max(s.b()) - s.r().min(s.g()).min(s.b());
            if r.stroke.width > 0.0 && hue > 24 {
                g.base = [s.r(), s.g(), s.b(), 230].map(|v| v as f32 / 255.0);
            }
            g
        } else if (max - min) as f32 <= a as f32 * 0.08 {
            let lit = strength(a);
            let mut g = control(lit);
            // Fading in from nothing (icon buttons, list rows).
            g.opacity = (a as f32 / palette::REST as f32).min(1.0);
            if let Some(p) = self.pointer.filter(|_| lit > 0.0) {
                g.pointer = [p.x * self.ppp, p.y * self.ppp, 0.8 * lit.min(0.6), 26.0 * self.ppp];
            }
            g
        } else {
            let amount = a as f32 / 255.0;
            let mut g = control(0.4);
            g.tint = [c(cr), c(cg), c(cb), amount.min(0.88)];
            g.opacity = (amount * 5.0).min(1.0);
            g.hi = 0.36;
            g.inner_glow = 0.07;
            g.rim = 0.80;
            if let Some(p) = self.pointer.filter(|p| r.rect.contains(*p)) {
                g.pointer = [p.x * self.ppp, p.y * self.ppp, 0.35, 30.0 * self.ppp];
            }
            g
        };
        g.radius = radius;
        Some(self.glass(g, r.rect))
    }
}

/// How lit a frosted control with fill alpha `a` is: 0 at rest, 1 pressed.
fn strength(a: u8) -> f32 {
    (a as f32 - palette::REST as f32).max(0.0) / (palette::PRESSED - palette::REST) as f32
}

/// `c` is the opaque `of`, faded by any amount.
fn is_faded(c: Color32, of: Color32) -> bool {
    let a = c.a() as f32 / 255.0;
    let near = |x: u8, y: u8| (x as f32 - y as f32 * a).abs() <= 1.6;
    near(c.r(), of.r()) && near(c.g(), of.g()) && near(c.b(), of.b())
}

/// Liquid Glass over the frames of one run.
#[derive(Default)]
pub struct State {
    /// The renderer is in egui's callback resources.
    ready: bool,
    /// Why it could not be made on this computer.
    pub failed: Option<String>,
    last_field: Option<Instant>,
    settled_at: Option<Instant>,
    phase: f32,
    had_picture: bool,
    /// How much of the field is the picture's: the two easing stages of the
    /// shader's mood, followed here for the tints.
    seen: [f32; 2],
    window: ([u32; 2], f32),
    /// Counters for benches: frames drawn, of those with a new field, and
    /// with the interface drawn again for a menu or dialog.
    pub frames: [u64; 3],
}

/// What [`State::begin`] needs to know about the frame.
pub struct Scene<'a> {
    /// The composited preview picture, if there is one.
    pub picture: Option<&'a wgpu::TextureView>,
    /// It was drawn again this frame.
    pub changed: bool,
    pub playing: bool,
    /// Reduce animations: the folds stand still.
    pub still: bool,
    /// Screenshots: go to the final colours at once.
    pub at_once: bool,
}

impl State {
    /// Make the renderer (the first frame of the look). `false` = this
    /// computer can't after all; [`Self::failed`] says why.
    pub fn prepare(&mut self, rs: &egui_wgpu::RenderState) -> bool {
        if !self.ready && self.failed.is_none() {
            match GlassRenderer::try_new(&rs.device, rs.target_format) {
                Ok(g) => {
                    rs.renderer.write().callback_resources.insert(g);
                    self.ready = true;
                }
                Err(e) => {
                    log::error!("liquid glass: {e}");
                    self.failed = Some("the graphics driver refused its shaders".into());
                }
            }
        }
        self.ready
    }

    /// Free everything (the look was switched off).
    pub fn stop(&mut self, rs: &egui_wgpu::RenderState) {
        if self.ready {
            rs.renderer.write().callback_resources.remove::<GlassRenderer>();
        }
        SURFACES.with_borrow_mut(|s| *s = Vec::new());
        *self = Self::default();
    }

    /// Start of the frame, before anything is painted: ease the field towards
    /// the picture if it is due, and paint it behind everything.
    pub fn begin(&mut self, ctx: &egui::Context, rs: &egui_wgpu::RenderState, scene: Scene) {
        SURFACES.with_borrow_mut(Vec::clear);
        let now = Instant::now();
        let ppp = ctx.pixels_per_point();
        let size = window_px(ctx, rs);
        let has_picture = scene.picture.is_some();
        if scene.changed || has_picture != self.had_picture || self.last_field.is_none() {
            self.settled_at = Some(now + SETTLE);
        }
        self.had_picture = has_picture;
        let resized = self.window != (size, ppp);
        let moving = self.settled_at.is_some_and(|t| now < t);
        let due = self.last_field.is_none_or(|t| now - t >= FIELD_STEP);
        self.frames[0] += 1;
        if resized || (moving && due) || (scene.at_once && scene.changed) {
            let dt = self.last_field.map_or(0.0, |t| (now - t).as_secs_f32().min(0.1));
            let k = if scene.at_once { 1.0 } else { 1.0 - (-dt / EASE_SECS).exp() };
            if scene.playing && !scene.still {
                self.phase += dt * 0.35;
            }
            let share = if self.last_field.is_none() { 1.0 } else { k };
            self.seen[0] += (has_picture as u8 as f32 - self.seen[0]) * share;
            self.seen[1] += (self.seen[0] - self.seen[1]) * share;
            let mut renderer = rs.renderer.write();
            if let Some(g) = renderer.callback_resources.get_mut::<GlassRenderer>() {
                let mut encoder = rs.device.create_command_encoder(&Default::default());
                g.update_field(&rs.device, &rs.queue, &mut encoder, scene.picture, size, ppp, k, self.phase);
                rs.queue.submit([encoder.finish()]);
            }
            self.last_field = Some(now);
            self.window = (size, ppp);
            self.frames[1] += 1;
        }
        if moving && !scene.playing {
            ctx.request_repaint_after(FIELD_STEP);
        }
        ctx.layer_painter(LayerId::background())
            .add(Shape::Callback(egui_wgpu::Callback::new_paint_callback(ctx.content_rect(), Backdrop)));
    }

    /// End of the frame, after everything is painted: turn its surfaces into
    /// glass and hand them to the GPU. `skip` = areas of the main window whose
    /// contents stay as painted.
    pub fn finish(&mut self, ctx: &egui::Context, rs: &egui_wgpu::RenderState, skip: &[Rect]) {
        let ppp = ctx.pixels_per_point();
        let window = ctx.content_rect();
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        let layers: Vec<LayerId> =
            ctx.memory(|m| m.layer_ids().filter(|l| *l != LayerId::background()).collect::<Vec<_>>());
        let idle = 1.0 - self.seen[1];
        let floating_from = SURFACES.with_borrow(Vec::len);
        let convert = |layer: LayerId, behind| {
            let t = ctx.layer_transform_to_global(layer).unwrap_or(egui::emath::TSTransform::IDENTITY);
            let pass = Pass { idle, ppp, scale: t.scaling, offset: t.translation, behind, pointer, skip };
            ctx.graphics_mut(|g| {
                let Some(list) = g.get_mut(layer) else { return };
                for i in 0..list.next_idx().0 {
                    list.mutate_shape(ShapeIdx(i), |s| pass.entry(s, window));
                }
            });
        };
        for layer in layers {
            convert(layer, Behind::Interface);
        }
        let floating = SURFACES.with_borrow(Vec::len) > floating_from;
        convert(LayerId::background(), Behind::Field);

        let mut renderer = rs.renderer.write();
        let Some(g) = renderer.callback_resources.get_mut::<GlassRenderer>() else { return };
        SURFACES.with_borrow(|s| g.set_surfaces(&rs.device, &rs.queue, s));
        if !floating {
            g.drop_interface();
            return;
        }
        // Something floats: draw the main window into a texture for it to
        // look through.
        self.frames[2] += 1;
        let size = window_px(ctx, rs);
        let target = g.interface_target(&rs.device, size).clone();
        let shapes = ctx.graphics(|g| {
            g.get(LayerId::background()).map(|l| l.all_entries().cloned().collect::<Vec<_>>()).unwrap_or_default()
        });
        let jobs = ctx.tessellate(shapes, ppp);
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: size, pixels_per_point: ppp };
        let mut encoder = rs.device.create_command_encoder(&Default::default());
        let mut commands = renderer.update_buffers(&rs.device, &rs.queue, &mut encoder, &jobs, &screen);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("interface behind glass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            renderer.render(&mut pass, &jobs, &screen);
        }
        if let Some(g) = renderer.callback_resources.get::<GlassRenderer>() {
            g.blur_interface(&mut encoder);
        }
        commands.push(encoder.finish());
        rs.queue.submit(commands);
    }
}

/// The window's size in pixels, never more than the graphics card can draw to:
/// before the first real frame egui assumes a window of 10000 points.
pub(super) fn window_px(ctx: &egui::Context, rs: &egui_wgpu::RenderState) -> [u32; 2] {
    let s = ctx.content_rect().size() * ctx.pixels_per_point();
    let most = rs.device.limits().max_texture_dimension_2d;
    [s.x, s.y].map(|v| (v.round().max(1.0) as u32).min(most))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn converted(fill: Color32, size: Vec2, radius: u8, clip: Rect, skip: &[Rect]) -> Option<Glass> {
        SURFACES.with_borrow_mut(Vec::clear);
        let pass =
            Pass { idle: 0.0, ppp: 2.0, scale: 1.0, offset: Vec2::ZERO, behind: Behind::Field, pointer: None, skip };
        let mut shape = Shape::rect_filled(Rect::from_min_size(Pos2::new(10.0, 10.0), size), radius, fill);
        pass.convert(&mut shape, clip);
        let got = SURFACES.with_borrow(|s| s.first().copied());
        assert_eq!(got.is_some(), matches!(shape, Shape::Callback(_)));
        got
    }

    /// Which shapes become which material (the table in the module docs).
    #[test]
    fn shapes_become_their_material() {
        let everywhere = Rect::from_min_size(Pos2::ZERO, Vec2::splat(500.0));
        let one = |fill, size, r| converted(fill, size, r, everywhere, &[]);
        let (row, big) = (Vec2::new(80.0, 26.0), Vec2::new(300.0, 200.0));
        let r = crate::looks::LookId::LiquidGlass.theme().unwrap();
        let g = one(palette::PANEL, big, PANEL_R).unwrap();
        assert_eq!((g.kind, g.opacity, g.radius), (Glass::LENS, 1.0, PANEL_R as f32 * 2.0));
        assert_eq!(g.rect, [20.0, 20.0, 620.0, 420.0], "physical pixels");
        assert!(one(palette::DENSE, big, PANEL_R).unwrap().base[3] > 0.7);
        // A menu halfway through its fade.
        let half = one(palette::PANEL.gamma_multiply(0.5), big, MENU_R).unwrap();
        assert!((half.opacity - 0.5).abs() < 0.01);
        // Controls: a capsule, brighter on hover; wells are dark; tints keep their hue.
        let (rest, hover) = (one(r.roles.widget, row, 3).unwrap(), one(r.roles.widget_hover, row, 3).unwrap());
        assert_eq!(rest.radius, 26.0);
        assert!(hover.hi > rest.hi && hover.rim > rest.rim);
        assert_eq!(one(r.roles.field, row, 3).unwrap().kind, Glass::WELL);
        let primary = one(r.primary(), row, 3).unwrap();
        assert!(primary.tint[2] > primary.tint[0] && primary.tint[3] > 0.7);
        // Plain things stay plain: opaque fills, square ones, thin rails.
        assert!(one(r.roles.accent, row, 3).is_none());
        assert!(one(r.roles.widget, row, 0).is_none());
        assert!(one(r.roles.widget, Vec2::new(80.0, 4.0), 2).is_none());
    }

    /// Without a picture the tints lose their blue but not their lightness; danger stays red.
    #[test]
    fn idle_glass_is_smoky() {
        let luma = |c: [f32; 4]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let spread = |c: [f32; 4]| c[2] - c[0];
        let blue = Glass { tint: [0.08, 0.42, 0.59, 0.8], ..control(0.4) };
        assert_eq!(smoky(blue, 0.0), blue);
        let idle = smoky(blue, 1.0);
        assert!(spread(idle.tint) < 0.4 * spread(blue.tint));
        assert!((luma(idle.tint) - luma(blue.tint)).abs() < 0.01);
        assert!(spread(smoky(panel(), 1.0).base).abs() < 0.2 * spread(panel().base));
        let red = Glass { tint: [0.7, 0.19, 0.26, 0.8], ..control(0.4) };
        assert_eq!(smoky(red, 1.0).tint, red.tint);
    }

    /// Nothing drawn inside the picture or the timeline's lanes is touched.
    #[test]
    fn protected_areas_are_left_alone() {
        let area = Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0));
        let widget = crate::looks::LookId::LiquidGlass.theme().unwrap().roles.widget;
        assert!(converted(widget, Vec2::new(80.0, 26.0), 3, area, &[area]).is_none());
        let wider = area.expand(50.0);
        assert!(converted(widget, Vec2::new(80.0, 26.0), 3, wider, &[area]).is_some());
    }
}

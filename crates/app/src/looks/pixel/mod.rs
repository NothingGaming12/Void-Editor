//! Cozy Pixel: a warm, chunky game menu on one pixel grid.
//!
//! **No mixels.** One art pixel ([`CELL`] points) is always a whole number of
//! physical pixels: [`scale_for`] picks it from the display's scale and the
//! interface scale, and the whole interface is zoomed to match (125 % uses
//! the same 2 px as 100 %, 150 % uses 3, 200 % uses 4). Widgets lay
//! themselves out as always, in fractions of a point; at the end of the frame
//! [`State::finish`] redraws every painted shape as whole art pixels, so
//! boxes, lines, curves, letters and icons share one grid whatever painted
//! them. Letters and icons are bitmaps drawn at whole multiples. egui's
//! edge smoothing is off.
//!
//! Pictures (the preview and thumbnails) are photographs, not interface: they
//! keep their own pixels.

pub mod draw;
pub mod font;
pub mod icons;

use super::material::{self, Ids, Kind};
use super::{Metrics, Part, palette};
use draw::{Cells, Grid, Sheet};
use egui::layers::ShapeIdx;
use egui::{Color32, ColorImage, LayerId, Mesh, Pos2, Rect, Shape, TextureHandle, TextureId, TextureOptions, Vec2};
use std::sync::Arc;

/// Points per art pixel.
pub const CELL: f32 = 1.6;
/// Radii only mark what a rectangle is (`material`); corners are cut by a cell.
pub const PANEL_R: u8 = 9;
pub const MENU_R: u8 = 7;
pub const WINDOW_R: u8 = 8;
pub const CLIP_R: u8 = 3;

const IDS: Ids = Ids { panel: palette::PIXEL_PANEL, dense: palette::PIXEL_DENSE, panel_r: PANEL_R, menu_r: MENU_R };

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Outlines, and the wood of the frames: light, body, dark.
pub const OUTLINE: Color32 = hex(0x4a2a17);
const WOOD: [Color32; 3] = [hex(0xe0a35c), hex(0xb8733a), hex(0x8a4f27)];
const NAIL: Color32 = hex(0xf6cf6b);

pub fn style(style: &mut egui::Style, compact: bool) {
    material::style(style, &Metrics::COZY_PIXEL, compact, MENU_R, WINDOW_R);
    let c = |n: f32| n * CELL;
    let s = &mut style.spacing;
    if !compact {
        s.item_spacing = Vec2::new(c(4.0), c(3.0));
        s.button_padding = Vec2::new(c(5.0), c(2.0));
    }
    // Clear of the wooden frame.
    s.window_margin = egui::Margin::same(16);
    s.menu_margin = egui::Margin::same(10);
    s.icon_width = c(10.0);
    s.slider_rail_height = c(4.0);
    s.scroll.bar_width = c(4.0);
    s.scroll.bar_inner_margin = c(2.0);
    let v = &mut style.visuals;
    v.selection.bg_fill = palette::PIXEL_LIT;
    // Ink on it (`looks::lit_ink`); also the edge of a focused field.
    v.selection.stroke.color = v.strong_text_color();
    v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.6 };
    v.text_options.subpixel_binning = false;
}

pub fn frame(part: Part, flat: egui::Frame) -> egui::Frame {
    let m = Metrics::COZY_PIXEL;
    material::frame(part, flat, &IDS, m.gap, m.pad)
}

/// Physical pixels per art pixel at a display and interface scale of
/// `scale`: two at 100 %, always whole. Half way goes to the smaller, which
/// leaves more room.
pub fn scale_for(scale: f32) -> u32 {
    ((scale * 2.0 - 0.5 - 1e-3).ceil() as u32).clamp(2, 12)
}

/// The grid of the current frame.
pub fn grid(ctx: &egui::Context) -> Grid {
    let ppp = ctx.pixels_per_point();
    Grid { cell: (ppp * CELL).round().max(1.0) / ppp }
}

// ---- The end-of-frame pass -----------------------------------------------------

struct Pass {
    grid: Grid,
    /// The preview picture: never touched.
    keep: Option<TextureId>,
}

impl Pass {
    fn entry(&self, s: &mut egui::epaint::ClippedShape, window: Rect) {
        let panel = matches!(&s.shape, Shape::Rect(r)
            if matches!(material::classify(r, &IDS), Some((Kind::Panel | Kind::Dense, _))));
        s.clip_rect = if panel {
            window
        } else if s.clip_rect.is_finite() {
            let c = s.clip_rect;
            let g = |v: f32| self.grid.snap(v);
            Rect::from_min_max(Pos2::new(g(c.min.x), g(c.min.y)), Pos2::new(g(c.max.x), g(c.max.y)))
        } else {
            s.clip_rect
        };
        // A control's own rounding may reach a cell past what it was clipped to.
        if let Shape::Rect(r) = &s.shape
            && !panel
            && s.clip_rect.expand(0.5 * self.grid.cell).contains_rect(r.rect)
        {
            s.clip_rect = s.clip_rect.union(self.grid.rect(self.grid.sized(r.rect)));
        }
        self.convert(&mut s.shape, s.clip_rect);
    }

    fn convert(&self, shape: &mut Shape, clip: Rect) {
        let g = self.grid;
        let new = match shape {
            Shape::Noop | Shape::Callback(_) => return,
            Shape::Vec(list) => return list.iter_mut().for_each(|s| self.convert(s, clip)),
            Shape::Text(t) => return self.text(t),
            Shape::Mesh(m) => return self.mesh(m),
            Shape::Rect(r) => {
                if r.brush.is_some() {
                    return;
                }
                // Scrolled out of view, or a soft shadow (panels bring a hard one).
                if r.blur_width > 0.0 || !r.rect.expand(24.0).intersects(clip) { Shape::Noop } else { self.rect(r) }
            }
            Shape::Circle(c) => {
                let mut s = Sheet::new(g, 1.0);
                if c.fill.a() > 0 && c.fill.a() < 255 && c.stroke.width > 0.0 && c.radius >= 5.0 {
                    // A radio button (sliders have square handles): a stepped disc.
                    let [body, light, _] = honey(material::strength(c.fill.a()));
                    s.disc(c.center, c.radius, OUTLINE);
                    s.disc(c.center, c.radius - g.cell, light);
                    s.disc(c.center, c.radius - 2.0 * g.cell, body);
                } else {
                    if c.stroke.width > 0.0 && c.stroke.color.a() > 0 {
                        s.disc(c.center, c.radius, c.stroke.color);
                        // The hole of an unfilled ring can't be cut out of a mesh: draw it as a path instead.
                        if c.fill.a() < 255 {
                            s = Sheet::new(g, 1.0);
                            ring(&mut s, c);
                        }
                    }
                    let inner = if c.stroke.width > 0.0 { c.radius - g.cell } else { c.radius };
                    if c.fill.a() > 0 && inner > 0.0 {
                        s.disc(c.center, inner, c.fill);
                    }
                }
                s.shape()
            }
            Shape::Ellipse(e) => {
                let points: Vec<Pos2> = (0..40)
                    .map(|i| {
                        let a = i as f32 / 40.0 * std::f32::consts::TAU;
                        e.center + Vec2::new(a.cos() * e.radius.x, a.sin() * e.radius.y)
                    })
                    .collect();
                self.path(&points, true, e.fill, e.stroke.width, e.stroke.color)
            }
            Shape::LineSegment { points, stroke } => {
                let mut s = Sheet::new(g, 1.0);
                s.line(points[0], points[1], g.width(stroke.width), stroke.color);
                s.shape()
            }
            Shape::Path(p) => self.path(&p.points, p.closed, p.fill, p.stroke.width, solid(&p.stroke.color)),
            Shape::Band(_) => return,
            Shape::QuadraticBezier(b) => {
                self.path(&b.flatten(Some(0.3)), b.closed, b.fill, b.stroke.width, solid(&b.stroke.color))
            }
            Shape::CubicBezier(b) => {
                self.path(&b.flatten(Some(0.3)), b.closed, b.fill, b.stroke.width, solid(&b.stroke.color))
            }
        };
        *shape = new;
    }

    fn path(&self, points: &[Pos2], closed: bool, fill: Color32, width: f32, stroke: Color32) -> Shape {
        let mut s = Sheet::new(self.grid, 1.0);
        s.polygon(points, fill);
        if width > 0.0 && stroke.a() > 0 {
            let w = self.grid.width(width);
            for p in points.windows(2) {
                s.line(p[0], p[1], w, stroke);
            }
            if closed && points.len() > 2 {
                s.line(points[points.len() - 1], points[0], w, stroke);
            }
        }
        s.shape()
    }

    fn rect(&self, r: &egui::epaint::RectShape) -> Shape {
        let g = self.grid;
        if let Some((kind, opacity)) = material::classify(r, &IDS) {
            let mut s = Sheet::new(g, opacity);
            let c = g.sized(r.rect);
            match kind {
                Kind::Panel => panel(&mut s, g.edges(r.rect), IDS.panel, false),
                Kind::Dense => panel(&mut s, g.edges(r.rect), IDS.dense, false),
                Kind::Floating => panel(&mut s, g.edges(r.rect), IDS.panel, true),
                Kind::Control { lit } => self.control(&mut s, c, lit),
                Kind::Well { depth, edge } => {
                    let floor = crate::theme::mix(hex(0xfff7df), hex(0xd9b985), (depth * 1.3).min(1.0));
                    s.button(c, edge.unwrap_or(hex(0x8a5a33)), floor, hex(0xd2ab74), floor);
                }
                Kind::Tint { colour, amount } => {
                    let body = crate::theme::mix(IDS.panel, colour, (amount * 1.1).min(1.0));
                    let light = crate::theme::mix(body, Color32::WHITE, 0.35);
                    let dark = crate::theme::mix(body, OUTLINE, 0.38);
                    s.button(c, OUTLINE, body, light, dark);
                }
            }
            return s.shape();
        }
        let mut s = Sheet::new(g, 1.0);
        let c = g.edges(r.rect);
        let rounded = r.corner_radius.nw > 0 && c.w() > 4 && c.h() > 4;
        if r.fill.a() > 0 {
            if rounded {
                s.fill(c.x0 + 1, c.y0, c.x1 - 1, c.y0 + 1, r.fill);
                s.fill(c.x0, c.y0 + 1, c.x1, c.y1 - 1, r.fill);
                // Square bottoms (a clip's label band) stay square.
                let n = (r.corner_radius.sw > 0) as i32;
                s.fill(c.x0 + n, c.y1 - 1, c.x1 - n, c.y1, r.fill);
            } else {
                s.cells(c, r.fill);
            }
        }
        if r.stroke.width > 0.0 && r.stroke.color.a() > 0 {
            s.ring(c, g.width(r.stroke.width), rounded, r.stroke.color);
        }
        s.shape()
    }

    /// A raised, honey-coloured control; pressed, its light and dark edges swap.
    fn control(&self, s: &mut Sheet, c: Cells, lit: f32) {
        let [body, light, dark] = honey(lit);
        let pressed = lit > (1.0 + material::hover()) / 2.0;
        let (light, dark) = if pressed { (dark, light) } else { (light, dark) };
        s.button(c, OUTLINE, body, light, dark);
    }

    /// Letters are whole art pixels already; put each row's on the grid.
    fn text(&self, t: &mut egui::epaint::TextShape) {
        if t.angle != 0.0 {
            return;
        }
        let g = self.grid;
        // How far a row must move for its first letter to sit on the grid.
        let off = |row: &egui::epaint::text::PlacedRow| {
            let v = row.visuals.mesh.vertices.get(row.visuals.glyph_vertex_range.start)?;
            let at = t.pos + row.pos.to_vec2() + v.pos.to_vec2();
            Some(Vec2::new(g.snap(at.x) - at.x, g.snap(at.y) - at.y))
        };
        let Some(first) = t.galley.rows.iter().find_map(off) else { return };
        let plain = |r: &egui::epaint::text::PlacedRow| {
            r.visuals.glyph_vertex_range.start == 0 && r.visuals.glyph_vertex_range.end == r.visuals.mesh.vertices.len()
        };
        if t.galley.rows.len() == 1 && plain(&t.galley.rows[0]) {
            t.pos += first;
            return;
        }
        let offsets: Vec<Vec2> = t.galley.rows.iter().map(|r| off(r).unwrap_or(first)).collect();
        // The whole on the grid as well: egui rounds it on its own when it draws.
        let origin = Pos2::new(g.snap(t.pos.x), g.snap(t.pos.y));
        let moved = t.pos - origin;
        t.pos = origin;
        for (row, by) in Arc::make_mut(&mut t.galley).rows.iter_mut().zip(offsets) {
            row.pos += by + moved;
            if !plain(row) {
                // Backgrounds, selections and underlines on the grid as well.
                let base = origin.to_vec2() + row.pos.to_vec2();
                let inner = Arc::make_mut(&mut row.row);
                let letters = inner.visuals.glyph_vertex_range.clone();
                for (i, v) in inner.visuals.mesh.vertices.iter_mut().enumerate() {
                    if !letters.contains(&i) {
                        v.pos = Pos2::new(g.snap(v.pos.x + base.x) - base.x, g.snap(v.pos.y + base.y) - base.y);
                    }
                }
            }
        }
    }

    fn mesh(&self, m: &mut Arc<Mesh>) {
        if Some(m.texture_id) == self.keep {
            return;
        }
        let g = self.grid;
        // Flat colour with slanted edges (a fade's wedge): cell by cell.
        let flat = m.texture_id == TextureId::default() && m.vertices.iter().all(|v| v.uv == egui::epaint::WHITE_UV);
        if flat && !m.indices.chunks(6).all(|i| is_box(m, i)) {
            let mut s = Sheet::new(g, 1.0);
            for tri in m.indices.as_chunks::<3>().0 {
                let at = [0, 1, 2].map(|k| m.vertices[tri[k] as usize]);
                s.polygon(&at.map(|v| v.pos), at[0].color);
            }
            *m = Arc::new(s.mesh());
            return;
        }
        let on = |v: f32| (v / g.cell - (v / g.cell).round()).abs() < 2e-3;
        if m.vertices.iter().all(|v| on(v.pos.x) && on(v.pos.y)) {
            return;
        }
        for v in &mut Arc::make_mut(m).vertices {
            v.pos = Pos2::new(g.snap(v.pos.x), g.snap(v.pos.y));
        }
    }
}

/// The edge of a clip or block: an outline, doubled in the accent once selected.
pub fn clip_edge(painter: &egui::Painter, rect: Rect, radius: egui::CornerRadius, colour: Color32, selected: f32) {
    let width = if selected > 0.5 { 2.0 * CELL } else { CELL };
    painter.rect_stroke(rect, radius, egui::Stroke::new(width, colour), egui::StrokeKind::Inside);
}

/// A colour button's face over egui's own, whose checkers follow no grid: the
/// colour, and on the left how much it lets through when it is not opaque.
pub fn swatch(painter: &egui::Painter, rect: Rect, [r, g, b, a]: [u8; 4]) {
    let grid = grid(painter.ctx());
    let c = grid.sized(rect);
    let mut s = Sheet::new(grid, painter.opacity());
    let solid = Color32::from_rgb(r, g, b);
    s.fill(c.x0, c.y0, c.x1, c.y1, OUTLINE);
    let c = c.shrink(1);
    s.fill(c.x0, c.y0, c.x1, c.y1, solid);
    if a < 255 {
        const SQUARE: i32 = 3;
        let half = c.x0 + c.w() / 2;
        for y in (c.y0..c.y1).step_by(SQUARE as usize) {
            for x in (c.x0..half).step_by(SQUARE as usize) {
                let light = ((x - c.x0) + (y - c.y0)) / SQUARE % 2 == 0;
                let under = if light { Color32::from_gray(190) } else { Color32::from_gray(110) };
                let seen = crate::theme::mix(under, solid, f32::from(a) / 255.0);
                s.fill(x, y, (x + SQUARE).min(half), (y + SQUARE).min(c.y1), seen);
            }
        }
    }
    painter.add(s.shape());
}

/// The wooden frame round the preview picture (painted before it).
pub fn picture_frame(painter: &egui::Painter, picture: Rect) {
    // The picture keeps its own size: the cells it only partly covers are frame.
    let c = grid(painter.ctx()).cell;
    let picture = Rect::from_min_max(
        Pos2::new((picture.left() / c + 1e-3).floor() * c, (picture.top() / c + 1e-3).floor() * c),
        Pos2::new((picture.right() / c - 1e-3).ceil() * c, (picture.bottom() / c - 1e-3).ceil() * c),
    );
    for (by, colour) in [(4.0, OUTLINE), (3.0, WOOD[0]), (2.0, WOOD[1]), (1.0, OUTLINE)] {
        painter.rect_filled(picture.expand(by * c), 0.0, colour);
    }
}

/// These six indices are the two halves of an upright rectangle.
fn is_box(m: &Mesh, indices: &[u32]) -> bool {
    if indices.len() != 6 {
        return false;
    }
    let p = |i: &u32| m.vertices[*i as usize].pos;
    let b = Rect::from_points(&indices.iter().map(p).collect::<Vec<_>>());
    let corner = |c: Pos2| indices.iter().any(|i| p(i).distance_sq(c) < 1e-4);
    [b.left_top(), b.right_top(), b.left_bottom(), b.right_bottom()].into_iter().all(corner)
        && indices.iter().all(|i| {
            let q = p(i);
            ((q.x - b.left()).abs() < 1e-2 || (q.x - b.right()).abs() < 1e-2)
                && ((q.y - b.top()).abs() < 1e-2 || (q.y - b.bottom()).abs() < 1e-2)
        })
}

fn solid(c: &egui::epaint::ColorMode) -> Color32 {
    match c {
        egui::epaint::ColorMode::Solid(c) => *c,
        egui::epaint::ColorMode::UV(_) => OUTLINE,
    }
}

/// Body, light and dark edge of a control, by how lit it is.
fn honey(lit: f32) -> [Color32; 3] {
    let hover = material::hover();
    let (rest, over, down) = (hex(0xeec27c), hex(0xfad999), hex(0xd89f56));
    let body = if lit <= hover {
        crate::theme::mix(rest, over, lit / hover)
    } else {
        crate::theme::mix(over, down, (lit - hover) / (1.0 - hover))
    };
    [body, crate::theme::mix(body, hex(0xfff6d8), 0.62), crate::theme::mix(body, OUTLINE, 0.34)]
}

/// The outline of an unfilled circle.
fn ring(s: &mut Sheet, c: &egui::epaint::CircleShape) {
    let n = ((c.radius * 3.0) as usize).clamp(12, 200);
    let at = |i: usize| {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        c.center + Vec2::new(a.cos(), a.sin()) * c.radius
    };
    for i in 0..n {
        s.line(at(i), at(i + 1), 1, c.stroke.color);
    }
}

/// A wooden frame with nails in its corners round `inside`; `floats` adds a hard shadow.
fn panel(s: &mut Sheet, c: Cells, inside: Color32, floats: bool) {
    let shade = Color32::from_black_alpha(if floats { 96 } else { 70 });
    let drop = if floats { 3 } else { 1 };
    s.fill(c.x0 + drop, c.y1, c.x1, c.y1 + drop, shade);
    s.fill(c.x1, c.y0 + drop, c.x1 + drop, c.y1 + drop, shade);
    s.ring(c, 1, true, OUTLINE);
    let w = c.shrink(1);
    s.ring(w, 2, false, WOOD[1]);
    s.fill(w.x0, w.y0, w.x1, w.y0 + 1, WOOD[0]);
    s.fill(w.x0, w.y0 + 1, w.x0 + 1, w.y1 - 1, WOOD[0]);
    s.fill(w.x0, w.y1 - 1, w.x1, w.y1, WOOD[2]);
    s.fill(w.x1 - 1, w.y0 + 1, w.x1, w.y1 - 1, WOOD[2]);
    let i = c.shrink(3);
    s.ring(i, 1, false, OUTLINE);
    let i = i.shrink(1);
    s.cells(i, inside);
    // Shade under the frame's top edge.
    s.fill(i.x0, i.y0, i.x1, i.y0 + 1, crate::theme::mix(inside, WOOD[1], 0.35));
    if c.w() > 24 && c.h() > 16 {
        for (x, y) in [(c.x0 + 1, c.y0 + 1), (c.x1 - 4, c.y0 + 1), (c.x0 + 1, c.y1 - 4), (c.x1 - 4, c.y1 - 4)] {
            s.fill(x, y, x + 3, y + 3, WOOD[2]);
            s.fill(x, y, x + 2, y + 2, NAIL);
        }
    }
}

/// The boards behind everything: a small tile, repeated.
fn boards() -> ColorImage {
    const W: usize = 64;
    const H: usize = 48;
    let (dark, base, light) = (hex(0x3a2418), hex(0x55371f), hex(0x5f3f25));
    let mut img = ColorImage::filled([W, H], base);
    for y in 0..H {
        let (board, row) = (y / 12, y % 12);
        for x in 0..W {
            // Boards are staggered; each has its own short lines of grain.
            let along = (x + board * 23) % W;
            let grain = (along * 7 + board * 13 + row * 29) % 97 < 9 && row % 3 == 1;
            img[(x, y)] = match (row, along) {
                (11, _) | (_, 0) => dark,
                (0, _) => light,
                (_, 2 | 62) if row == 3 || row == 8 => dark,
                _ if grain || (row % 3 == 1 && (along / 9 + board * 5 + row).is_multiple_of(5)) => hex(0x4c301b),
                _ => base,
            };
        }
    }
    img
}

/// Cozy Pixel over the frames of one run.
#[derive(Default)]
pub struct State {
    on: bool,
    /// The zoom the interface has in the other looks (Interface scale, or `--zoom`).
    plain_zoom: f32,
    boards: Option<TextureHandle>,
}

impl State {
    /// The look was chosen: bitmap letters, hard edges, and the zoom that
    /// makes an art pixel whole.
    pub fn start(&mut self, ctx: &egui::Context) {
        if !self.on {
            self.on = true;
            self.plain_zoom = ctx.zoom_factor();
            ctx.set_glyph_rasterizers(vec![font::rasterizer()]);
            ctx.tessellation_options_mut(|o| o.feathering = false);
        }
        self.keep_scale(ctx);
    }

    pub fn stop(&mut self, ctx: &egui::Context) {
        if self.on {
            self.on = false;
            self.boards = None;
            ctx.set_glyph_rasterizers(vec![]);
            ctx.tessellation_options_mut(|o| o.feathering = true);
            ctx.set_zoom_factor(self.plain_zoom);
        }
    }

    /// The interface scale changed in Preferences; `false` = not this look's business.
    pub fn set_plain_zoom(&mut self, zoom: f32) -> bool {
        self.plain_zoom = zoom;
        self.on
    }

    /// Once per frame: the window may have moved to a display with another scale.
    pub fn keep_scale(&mut self, ctx: &egui::Context) {
        let native = ctx.native_pixels_per_point().unwrap_or(1.0);
        let scale = scale_for(native * self.plain_zoom);
        font::set_scale(scale);
        let zoom = scale as f32 / CELL / native;
        if (ctx.zoom_factor() - zoom).abs() > 1e-4 {
            ctx.set_zoom_factor(zoom);
        }
    }

    /// Start of the frame: the boards behind everything.
    pub fn begin(&mut self, ctx: &egui::Context) {
        self.keep_scale(ctx);
        let options = TextureOptions { wrap_mode: egui::TextureWrapMode::Repeat, ..TextureOptions::NEAREST };
        let t = self.boards.get_or_insert_with(|| ctx.load_texture("void-pixel-boards", boards(), options));
        let g = grid(ctx);
        let size = t.size_vec2() * g.cell;
        let window = ctx.content_rect();
        let n = Vec2::new((window.width() / size.x).ceil(), (window.height() / size.y).ceil());
        let all = Rect::from_min_size(Pos2::ZERO, n * size);
        let uv = Rect::from_min_size(Pos2::ZERO, n);
        ctx.layer_painter(LayerId::background()).image(t.id(), all, uv, crate::theme::NO_TINT);
    }

    /// End of the frame: everything onto the grid. `keep` = the preview's texture.
    pub fn finish(&mut self, ctx: &egui::Context, keep: Option<TextureId>) {
        let window = ctx.content_rect();
        let pass = Pass { grid: grid(ctx), keep };
        let mut layers: Vec<LayerId> =
            ctx.memory(|m| m.layer_ids().filter(|l| *l != LayerId::background()).collect::<Vec<_>>());
        layers.push(LayerId::background());
        ctx.graphics_mut(|g| {
            for layer in layers {
                let Some(list) = g.get_mut(layer) else { continue };
                for i in 0..list.next_idx().0 {
                    list.mutate_shape(ShapeIdx(i), |s| pass.entry(s, window));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::contrast;

    #[test]
    fn an_art_pixel_is_whole_at_every_display_scale() {
        assert_eq!([1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0].map(scale_for), [2, 2, 3, 3, 4, 5, 6]);
        // Never so small that five-pixel letters can't be read.
        assert_eq!(scale_for(0.5), 2);
    }

    /// The rule itself, on real widgets at every display scale: nothing that
    /// reaches the screen has an edge between two art pixels.
    #[test]
    fn no_mixels() {
        super::super::set_current(super::super::LookId::CozyPixel);
        let theme = palette::cozy_pixel();
        for native in [1.0, 1.25, 1.5, 2.0] {
            let ctx = egui::Context::default();
            let mut state = State { on: true, plain_zoom: 1.0, boards: None };
            ctx.set_glyph_rasterizers(vec![font::rasterizer()]);
            ctx.tessellation_options_mut(|o| o.feathering = false);
            crate::style::install_fonts(&ctx);
            ctx.all_styles_mut(|s| super::style(s, false));
            let (mut value, mut on, mut text) = (0.3, true, String::from("a name"));
            let mut shapes = vec![];
            // The zoom reaches egui a frame later.
            for _ in 0..3 {
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(733.0, 611.0))),
                    ..Default::default()
                };
                input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(native);
                let mut out = ctx.run_ui(input, |ui| {
                    state.begin(&ctx);
                    ui.add_space(7.3);
                    ui.horizontal(|ui| {
                        ui.add_space(3.37);
                        let _ = crate::widgets::button(ui, "Import…");
                        let _ = crate::widgets::primary_button(ui, &theme, "Export");
                        ui.checkbox(&mut on, "Snap");
                        ui.radio_value(&mut on, true, "Whole track");
                        icons::paint(ui.painter(), Pos2::new(311.7, 20.3), crate::icons::Icon::ALL[0], Color32::RED);
                    });
                    ui.add(egui::Slider::new(&mut value, 0.0..=1.0));
                    ui.text_edit_singleline(&mut text);
                    ui.separator();
                    ui.set_max_width(150.0);
                    ui.label("Several lines of text, wrapped wherever the panel happens to end, é — ü.");
                    ui.heading("A heading");
                    let p = ui.painter();
                    let at = |x: f32, y: f32| Pos2::new(200.0 + x, 100.0 + y);
                    let line = egui::Stroke::new(1.3, Color32::RED);
                    p.line_segment([at(0.0, 0.0), at(61.0, 23.0)], line);
                    p.circle_stroke(at(30.0, 60.0), 11.0, line);
                    p.add(Shape::convex_polygon(
                        vec![at(0.0, 90.0), at(70.0, 97.0), at(9.0, 140.0)],
                        Color32::RED,
                        line,
                    ));
                    p.rect(
                        Rect::from_min_size(at(90.3, 0.7), Vec2::new(40.1, 33.3)),
                        3.0,
                        Color32::BLUE,
                        line,
                        egui::StrokeKind::Inside,
                    );
                    let mut wedge = Mesh::default();
                    for v in [at(100.0, 60.0), at(140.0, 60.0), at(100.0, 95.0)] {
                        wedge.colored_vertex(v, Color32::GREEN);
                    }
                    wedge.add_triangle(0, 1, 2);
                    p.add(Shape::mesh(wedge));
                    swatch(p, Rect::from_min_size(at(150.3, 3.7), Vec2::new(40.0, 21.0)), [200, 30, 90, 120]);
                    state.finish(&ctx, None);
                });
                out.textures_delta.clear();
                shapes = out.shapes;
            }
            let ppp = ctx.pixels_per_point();
            let cell = scale_for(native) as f32;
            assert!((ppp * CELL - cell).abs() < 1e-3, "an art pixel is {} px at {native}", ppp * CELL);
            let on_grid = |v: f32| (v * ppp / cell - (v * ppp / cell).round()).abs() < 0.02;
            let mut seen = 0;
            for p in ctx.tessellate(shapes, ppp) {
                for c in [p.clip_rect.min, p.clip_rect.max] {
                    let edge =
                        [733.0, 611.0].iter().any(|e| (c.x * ppp - e).abs() < 1.5 || (c.y * ppp - e).abs() < 1.5);
                    assert!(edge || (on_grid(c.x) && on_grid(c.y)), "clip {c:?} at {native}");
                }
                let egui::epaint::Primitive::Mesh(m) = p.primitive else { continue };
                for v in &m.vertices {
                    seen += 1;
                    assert!(on_grid(v.pos.x) && on_grid(v.pos.y), "{:?} (uv {:?}) at {native}", v.pos * ppp, v.uv);
                }
            }
            assert!(seen > 500, "{seen}");
        }
        super::super::set_current(super::super::LookId::Default);
    }

    #[test]
    fn inks_read_on_every_surface() {
        let t = palette::cozy_pixel();
        let r = &t.roles;
        for (name, bg) in [("panel", IDS.panel), ("dense", IDS.dense), ("lanes", r.lanes), ("control", hex(0xeec27c))] {
            for (ink_name, ink) in [("text", r.text), ("secondary", r.text_secondary)] {
                assert!(contrast(ink, bg) >= 4.5, "{ink_name} on {name}: {:.2}", contrast(ink, bg));
            }
        }
        assert!(contrast(r.text_hint, IDS.panel) >= 4.5, "{:.2}", contrast(r.text_hint, IDS.panel));
        assert!(contrast(r.accent, IDS.panel) >= 4.5, "{:.2}", contrast(r.accent, IDS.panel));
        for fill in [t.primary(), t.primary_hover(), t.danger_fill()] {
            let [r8, g8, b8, _] = fill.to_srgba_unmultiplied();
            let c = contrast(r.on_fill, Color32::from_rgb(r8, g8, b8));
            assert!(c >= 4.5, "{fill:?}: {c:.2}");
        }
        for k in crate::theme::ClipKind::ALL {
            assert!(contrast(r.on_fill, t.clip_band(k)) >= 4.5, "{k:?}");
        }
    }
}

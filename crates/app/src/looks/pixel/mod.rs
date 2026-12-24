//! Cozy Pixel: the menus of a game set in a forest cabin, on one pixel grid.
//!
//! Mossy boards in layered wooden frames, bars of solid planks, buttons like
//! wooden keys that go down when pressed, leaf green for what is chosen and
//! one warm accent (`palette::cabin` has every colour).
//!
//! **No mixels.** One art pixel ([`CELL`] points) is always a whole number of
//! physical pixels: [`scale_for`] picks it from the display's scale and the
//! interface scale (smaller when the window has no room for that, [`MIN_CELLS`]),
//! and the whole interface is zoomed to match (125 % uses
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
use super::palette::cabin;
use super::{Metrics, Part, palette};
use draw::{Cells, Grid, Sheet};
use egui::layers::ShapeIdx;
use egui::{Color32, ColorImage, LayerId, Mesh, Pos2, Rect, Shape, TextureHandle, TextureId, TextureOptions, Vec2};
use std::cell::Cell;
use std::sync::Arc;

/// Points per art pixel.
pub const CELL: f32 = 1.6;
/// Radii only mark what a rectangle is (`material`); corners are cut by a cell.
pub const PANEL_R: u8 = 9;
pub const MENU_R: u8 = 7;
pub const WINDOW_R: u8 = 8;
pub const CLIP_R: u8 = 3;

const IDS: Ids = Ids {
    panel: palette::PIXEL_PANEL,
    dense: palette::PIXEL_DENSE,
    bar: palette::PIXEL_BAR,
    panel_r: PANEL_R,
    menu_r: MENU_R,
};

use cabin::OUTLINE;

pub fn style(style: &mut egui::Style, compact: bool) {
    material::style(style, &Metrics::COZY_PIXEL, compact, MENU_R, WINDOW_R);
    let c = |n: f32| n * CELL;
    let s = &mut style.spacing;
    if !compact {
        s.item_spacing = Vec2::new(c(5.0), c(4.0));
        s.button_padding = Vec2::new(c(6.0), c(2.0));
    }
    // Clear of the wooden frame.
    s.window_margin = egui::Margin::same(16);
    s.menu_margin = egui::Margin::symmetric(16, 13);
    s.icon_width = c(12.0);
    s.icon_spacing = c(4.0);
    s.indent = c(14.0);
    s.slider_rail_height = c(4.0);
    s.scroll.bar_width = c(4.0);
    s.scroll.bar_inner_margin = c(2.0);
    let v = &mut style.visuals;
    v.selection.bg_fill = palette::PIXEL_LIT;
    // Ink on it (`looks::lit_ink`); also the edge of a focused field.
    v.selection.stroke.color = v.strong_text_color();
    v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.75 };
    v.text_options.subpixel_binning = false;
}

pub fn frame(part: Part, flat: egui::Frame) -> egui::Frame {
    let m = Metrics::COZY_PIXEL;
    let mut f = material::frame(part, flat, &IDS, m.gap, m.pad);
    match part {
        Part::Top | Part::Tools | Part::Status => f.fill = IDS.bar,
        // Clear of the frame, which is six cells thick.
        Part::Timeline => f.inner_margin = egui::Margin::same(11),
        _ => {}
    }
    f
}

/// Physical pixels per art pixel at a display and interface scale of
/// `scale`: two at 100 %, always whole. Half way goes to the smaller, which
/// leaves more room.
pub fn scale_for(scale: f32) -> u32 {
    ((scale * 2.0 - 0.5 - 1e-3).ceil() as u32).clamp(2, 12)
}

/// The least room the layout needs, in art pixels: the whole tool bar on one
/// line, and panels tall enough to use.
const MIN_CELLS: Vec2 = Vec2::new(840.0, 470.0);

/// [`scale_for`], but never so large that a window of `window` physical pixels
/// has less room than [`MIN_CELLS`]. Whole steps are coarse: 150 % on a 1080p
/// screen would push the tool bar's buttons over the time code.
fn scale_in(scale: f32, window: Vec2) -> u32 {
    let room = (window / MIN_CELLS).min_elem();
    scale_for(scale).min(room.clamp(2.0, 12.0) as u32)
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
    icons: Option<TextureId>,
    /// The last control painted: as laid out, as drawn, and whether it is down.
    last: Cell<Option<(Rect, Cells, bool)>>,
}

impl Pass {
    fn new(ctx: &egui::Context, keep: Option<TextureId>) -> Self {
        Self { grid: grid(ctx), keep, icons: icons::texture_id(ctx), last: Cell::new(None) }
    }

    /// Where the grid puts `at`, the corner of a letter or an icon. On a
    /// control it is rounded from the control's own corner, so every button
    /// holds its label at the same height, and goes down with it.
    fn place(&self, at: Pos2) -> Pos2 {
        let g = self.grid;
        if let Some((laid, drawn, down)) = self.last.get()
            && laid.expand(1.0).contains(at)
        {
            let x = drawn.x0 + g.line(at.x - laid.left());
            let y = drawn.y0 + g.line(at.y - laid.top()) + down as i32;
            return Pos2::new(x as f32 * g.cell, y as f32 * g.cell);
        }
        Pos2::new(g.snap(at.x), g.snap(at.y))
    }

    fn entry(&self, s: &mut egui::epaint::ClippedShape, window: Rect) {
        let panel = matches!(&s.shape, Shape::Rect(r)
            if matches!(material::classify(r, &IDS), Some((Kind::Panel | Kind::Dense | Kind::Bar, _))));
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
                if let Some(b) = &r.brush {
                    if Some(b.fill_texture_id) == self.icons {
                        r.rect = Rect::from_min_size(self.place(r.rect.min), r.rect.size());
                    }
                    return;
                }
                // Scrolled out of view, or a soft shadow (panels bring a hard one).
                if r.blur_width > 0.0 || !r.rect.expand(24.0).intersects(clip) { Shape::Noop } else { self.rect(r) }
            }
            Shape::Circle(c) => {
                let mut s = Sheet::new(g, 1.0);
                if c.fill.a() > 0 && c.fill.a() < 255 && c.stroke.width > 0.0 && c.radius >= 5.0 {
                    // A radio button (sliders have square handles): a stepped disc.
                    s.disc(c.center, c.radius, OUTLINE);
                    s.disc(c.center, c.radius - g.cell, cabin::WOOD_LIGHT);
                    s.disc(c.center, c.radius - 2.0 * g.cell, cabin::MOSS_SHADE);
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
            let mut down = false;
            match kind {
                Kind::Panel => framed(&mut s, g.edges(r.rect), IDS.panel, false),
                Kind::Dense => framed(&mut s, g.edges(r.rect), IDS.dense, false),
                Kind::Floating => framed(&mut s, g.edges(r.rect), IDS.panel, true),
                Kind::Bar => plank(&mut s, g.edges(r.rect)),
                Kind::Control { lit } => {
                    down = lit > (1.0 + material::hover()) / 2.0;
                    let over = if down { 0.0 } else { (lit / material::hover()).min(1.0) };
                    let face = crate::theme::mix(cabin::KEY, cabin::KEY_HOVER, over);
                    let light = crate::theme::mix(cabin::WOOD_LIGHT, cabin::AMBER, over);
                    key(&mut s, c, OUTLINE, [light, face, cabin::WOOD_SHADE], down);
                }
                Kind::Well { depth, edge } => {
                    let floor = crate::theme::mix(IDS.panel, cabin::MOSS_SHADE, (depth * 2.2).min(1.0));
                    well(&mut s, c, floor, edge == Some(cabin::AMBER));
                }
                Kind::Tint { colour, amount } => {
                    let solid = palette::PIXEL_LIT.to_srgba_unmultiplied();
                    let chosen = [(colour.r(), solid[0]), (colour.g(), solid[1]), (colour.b(), solid[2])]
                        .iter()
                        .all(|(a, b)| a.abs_diff(*b) < 8);
                    if chosen {
                        key(&mut s, c, cabin::AMBER, [cabin::LEAF_DEEP, cabin::LEAF_KEY, cabin::MOSS_DEEP], false);
                    } else {
                        let body = crate::theme::mix(IDS.panel, colour, (amount * 1.1).min(1.0));
                        let light = crate::theme::mix(body, cabin::CREAM, 0.38);
                        key(&mut s, c, OUTLINE, [light, body, crate::theme::mix(body, OUTLINE, 0.5)], false);
                    }
                }
            }
            if !matches!(kind, Kind::Panel | Kind::Dense | Kind::Floating | Kind::Bar) {
                self.last.set(Some((r.rect, c, down)));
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

    /// Letters are whole art pixels already; put each row's on the grid.
    fn text(&self, t: &mut egui::epaint::TextShape) {
        if t.angle != 0.0 {
            return;
        }
        let g = self.grid;
        let large = t.galley.job.sections.first().is_some_and(|s| s.format.font_id.size >= font::LARGE);
        let capitals = if large { 9.0 } else { 7.0 };
        // How far a row must move: its first letter to the grid, and its
        // capitals to the middle of its height, whatever its size (the row
        // is as tall as the ordinary fonts want it, and widgets centre that).
        let off = |row: &egui::epaint::text::PlacedRow| {
            let letter = row.glyphs.iter().find(|l| !l.uv_rect.is_nothing())?;
            let v = row.visuals.mesh.vertices.get(row.visuals.glyph_vertex_range.start)?;
            let top = t.pos.y + row.pos.y;
            let at = Pos2::new(t.pos.x + row.pos.x + v.pos.x, top + v.pos.y - letter.uv_rect.offset.y);
            let middle = top + row.size.y / 2.0;
            Some(self.place(Pos2::new(at.x, middle + (capitals - 1.0) / 2.0 * g.cell)) - at)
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
        // Lines of a paragraph evenly apart: a whole number of cells, not 9, then 10, then 9.
        let n = t.galley.rows.len();
        let pitch = if n > 1 {
            let h = t.galley.rows[n - 1].pos.y - t.galley.rows[0].pos.y;
            (h / (n - 1) as f32 / g.cell).round() * g.cell
        } else {
            0.0
        };
        let even = n > 2 && t.galley.rows.windows(2).all(|r| (r[1].pos.y - r[0].pos.y - pitch).abs() < 0.6 * g.cell);
        let offsets: Vec<Vec2> = offsets
            .iter()
            .enumerate()
            .map(|(i, by)| {
                if !even {
                    return *by;
                }
                let up = t.galley.rows[i].pos.y - t.galley.rows[0].pos.y;
                Vec2::new(by.x, first.y + pitch * i as f32 - up)
            })
            .collect();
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

/// The edge of a clip or block: an outline and a light and a dark rim inside
/// it, like every raised thing; doubled in the accent once selected.
pub fn clip_edge(painter: &egui::Painter, rect: Rect, colour: Color32, selected: f32) {
    let c = grid(painter.ctx()).cell;
    let ring = |r: Rect, width: f32, colour| {
        painter.rect_stroke(r, CLIP_R, egui::Stroke::new(width, colour), egui::StrokeKind::Inside);
    };
    if rect.width() > 6.0 * c {
        let i = rect.shrink(c);
        let shade = |r: Rect, colour| painter.rect_filled(r, 0.0, colour);
        shade(Rect::from_min_max(Pos2::new(i.left(), i.bottom() - 2.0 * c), i.max), Color32::from_black_alpha(80));
        shade(Rect::from_min_max(i.min, Pos2::new(i.left() + c, i.bottom() - 2.0 * c)), Color32::from_white_alpha(28));
        shade(Rect::from_min_max(i.min, Pos2::new(i.right(), i.top() + c)), Color32::from_white_alpha(60));
    }
    ring(rect, if selected > 0.5 { 2.0 * c } else { c }, colour);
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
    for (by, colour) in
        [(5.0, OUTLINE), (4.0, cabin::WOOD_LIGHT), (3.0, cabin::WOOD), (2.0, cabin::WOOD_SHADE), (1.0, OUTLINE)]
    {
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

/// A button: a face with a lit top edge, standing on a dark lip. `down`, it
/// has sunk by the lip and only its outline is left above. `[light, face, dark]`.
fn key(s: &mut Sheet, c: Cells, outline: Color32, [light, face, dark]: [Color32; 3], down: bool) {
    let c = if down { Cells { y0: c.y0 + 1, ..c } } else { c };
    s.ring(c, 1, true, outline);
    let i = c.shrink(1);
    s.cells(i, face);
    if i.h() < 5 || i.w() < 5 {
        return;
    }
    if down {
        // In its hole: shade falls on it from above.
        s.fill(i.x0, i.y0, i.x1, i.y0 + 1, dark);
        s.fill(i.x0, i.y0 + 1, i.x0 + 1, i.y1, dark);
    } else {
        let lip = if i.h() >= 10 { 2 } else { 1 };
        s.fill(i.x0, i.y0, i.x1, i.y0 + 1, light);
        s.fill(i.x0, i.y0 + 1, i.x0 + 1, i.y1 - lip, crate::theme::mix(face, light, 0.4));
        s.fill(i.x0, i.y1 - lip, i.x1, i.y1, dark);
    }
    if i.h() >= 10 {
        // Corners rounded by a second step.
        for (x, y) in [(i.x0, i.y0), (i.x1 - 1, i.y0), (i.x0, i.y1 - 1), (i.x1 - 1, i.y1 - 1)] {
            s.fill(x, y, x + 1, y + 1, outline);
        }
    }
}

/// A slot sunk into the board: shaded above, lit along its lower edge.
fn well(s: &mut Sheet, c: Cells, floor: Color32, focused: bool) {
    s.ring(c, 1, true, if focused { cabin::AMBER } else { OUTLINE });
    let i = c.shrink(1);
    s.cells(i, floor);
    if i.h() >= 5 && i.w() >= 5 {
        s.fill(i.x0, i.y0, i.x1, i.y0 + 1, crate::theme::mix(floor, OUTLINE, 0.6));
        if !focused {
            s.fill(c.x0 + 1, c.y1 - 1, c.x1 - 1, c.y1, cabin::MOSS_LIGHT);
        }
    }
}

/// A hard shadow `drop` cells down and right of `c`.
fn shadow(s: &mut Sheet, c: Cells, drop: i32) {
    let shade = Color32::from_black_alpha(110);
    s.fill(c.x0 + drop, c.y1, c.x1, c.y1 + drop, shade);
    s.fill(c.x1, c.y0 + drop, c.x1 + drop, c.y1 + drop, shade);
}

/// Short dashes of grain along a row of wood from `x0` to `x1`.
fn grain(s: &mut Sheet, x0: i32, x1: i32, y: i32, seed: i32, colour: Color32) {
    let mut x = x0 + 5 + (seed * 17).rem_euclid(23);
    while x < x1 - 4 {
        let long = 5 + (x * 7 + seed * 5).rem_euclid(9);
        s.fill(x, y, (x + long).min(x1 - 3), y + 1, colour);
        x += long + 19 + (x * 3 + seed).rem_euclid(17);
    }
}

/// A solid plank: the bars.
fn plank(s: &mut Sheet, c: Cells) {
    shadow(s, c, 1);
    s.ring(c, 1, true, OUTLINE);
    let i = c.shrink(1);
    s.cells(i, IDS.bar);
    let dark = crate::theme::mix(IDS.bar, cabin::WOOD_SHADE, 0.55);
    for (n, y) in (i.y0 + 4..i.y1 - 4).step_by(5).enumerate() {
        grain(s, i.x0, i.x1, y, n as i32 * 3 + 1, dark);
    }
    s.fill(i.x0, i.y0, i.x1, i.y0 + 1, cabin::WOOD_LIGHT);
    s.fill(i.x0, i.y0 + 1, i.x0 + 1, i.y1 - 2, cabin::WOOD);
    s.fill(i.x0, i.y1 - 2, i.x1, i.y1, cabin::WOOD_SHADE);
    corners(s, i);
}

/// The second step of an outline's rounded corners, inside it.
fn corners(s: &mut Sheet, i: Cells) {
    for (x, y) in [(i.x0, i.y0), (i.x1 - 1, i.y0), (i.x0, i.y1 - 1), (i.x1 - 1, i.y1 - 1)] {
        s.fill(x, y, x + 1, y + 1, OUTLINE);
    }
}

/// A mossy board in a wooden frame, six cells thick: outline, lit edge, two
/// of wood, shaded edge, outline. Brass plates hold its corners. One that
/// `floats` (menus, dialogs) throws a longer shadow and has a slimmer frame.
fn framed(s: &mut Sheet, c: Cells, inside: Color32, floats: bool) {
    let small = floats && (c.w() < 90 || c.h() < 60);
    shadow(s, c, if floats { 3 } else { 1 });
    s.ring(c, 1, true, OUTLINE);
    let w = c.shrink(1);
    let wide = if small { 2 } else { 4 };
    s.ring(w, wide, false, cabin::WOOD);
    if !small {
        let dark = crate::theme::mix(cabin::WOOD, cabin::WOOD_SHADE, 0.45);
        grain(s, w.x0 + 6, w.x1 - 6, w.y0 + 2, 2, dark);
        grain(s, w.x0 + 6, w.x1 - 6, w.y1 - 3, 5, dark);
    }
    s.fill(w.x0, w.y0, w.x1, w.y0 + 1, cabin::WOOD_LIGHT);
    s.fill(w.x0, w.y0 + 1, w.x0 + 1, w.y1 - 1, cabin::WOOD_LIGHT);
    s.fill(w.x0, w.y1 - 1, w.x1, w.y1, cabin::WOOD_SHADE);
    s.fill(w.x1 - 1, w.y0 + 1, w.x1, w.y1 - 1, cabin::WOOD_SHADE);
    // The edge towards the board is lit the other way round.
    let e = w.shrink(wide - 1);
    s.fill(e.x0, e.y0, e.x1, e.y0 + 1, cabin::WOOD_SHADE);
    s.fill(e.x0, e.y0, e.x0 + 1, e.y1, cabin::WOOD_SHADE);
    if !small {
        s.fill(e.x0 + 1, e.y1 - 1, e.x1, e.y1, cabin::WOOD_LIGHT);
        s.fill(e.x1 - 1, e.y0 + 1, e.x1, e.y1 - 1, cabin::WOOD_LIGHT);
    }
    let i = w.shrink(wide);
    s.ring(i, 1, false, OUTLINE);
    let i = i.shrink(1);
    s.cells(i, inside);
    s.fill(i.x0, i.y0, i.x1, i.y0 + 1, crate::theme::mix(inside, OUTLINE, 0.4));
    corners(s, w);
    if !small && c.w() > 40 && c.h() > 30 {
        const PLATE: i32 = 7;
        for (x, y) in [(c.x0, c.y0), (c.x1 - PLATE, c.y0), (c.x0, c.y1 - PLATE), (c.x1 - PLATE, c.y1 - PLATE)] {
            let p = Cells { x0: x, y0: y, x1: x + PLATE, y1: y + PLATE };
            s.ring(p, 1, true, OUTLINE);
            let p = p.shrink(1);
            s.cells(p, cabin::AMBER_DEEP);
            s.fill(p.x0, p.y0, p.x1, p.y0 + 1, cabin::AMBER);
            s.fill(p.x0, p.y1 - 1, p.x1, p.y1, cabin::WOOD);
            // The nail.
            s.fill(p.x0 + 2, p.y0 + 2, p.x0 + 3, p.y0 + 3, OUTLINE);
        }
    }
}

/// The boards behind everything: a small tile, repeated.
fn boards() -> ColorImage {
    const W: usize = 64;
    const H: usize = 48;
    let (dark, base, light) = (cabin::WALL_SEAM, cabin::WALL, cabin::WALL_LIGHT);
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
                _ if grain || (row % 3 == 1 && (along / 9 + board * 5 + row).is_multiple_of(5)) => cabin::WALL_GRAIN,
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
        let window = (ctx.content_rect().size() * ctx.pixels_per_point()).round();
        let scale = scale_in(native * self.plain_zoom, window);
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
        let pass = Pass::new(ctx, keep);
        let mut layers: Vec<LayerId> =
            ctx.memory(|m| m.layer_ids().filter(|l| *l != LayerId::background()).collect::<Vec<_>>());
        layers.push(LayerId::background());
        ctx.graphics_mut(|g| {
            for layer in layers {
                let Some(list) = g.get_mut(layer) else { continue };
                pass.last.set(None);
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

    #[test]
    fn a_small_window_gets_smaller_art_pixels() {
        let (hd, qhd, uhd) = (Vec2::new(1920.0, 1080.0), Vec2::new(2560.0, 1440.0), Vec2::new(3840.0, 2160.0));
        assert_eq!([1.0, 1.25, 1.5, 2.0].map(|s| scale_in(s, hd)), [2, 2, 2, 2]);
        assert_eq!([1.0, 1.25, 1.5, 2.0].map(|s| scale_in(s, qhd)), [2, 2, 3, 3]);
        assert_eq!([1.0, 1.25, 1.5, 2.0].map(|s| scale_in(s, uhd)), [2, 2, 3, 4]);
        // Never below two, however small the window.
        assert_eq!(scale_in(1.0, Vec2::splat(300.0)), 2);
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
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(3733.0, 2411.0))),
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
                        icons::paint(
                            ui.painter(),
                            Pos2::new(311.7, 20.3),
                            16.0,
                            crate::icons::Icon::ALL[0],
                            Color32::RED,
                        );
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
                        [3733.0, 2411.0].iter().any(|e| (c.x * ppp - e).abs() < 1.5 || (c.y * ppp - e).abs() < 1.5);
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
        for (name, bg) in
            [("panel", IDS.panel), ("dense", IDS.dense), ("lanes", r.lanes), ("bar", IDS.bar), ("key", cabin::KEY)]
        {
            for (ink_name, ink) in [("text", r.text), ("secondary", r.text_secondary)] {
                assert!(contrast(ink, bg) >= 4.5, "{ink_name} on {name}: {:.2}", contrast(ink, bg));
            }
        }
        assert!(contrast(r.text_hint, IDS.panel) >= 4.5, "{:.2}", contrast(r.text_hint, IDS.panel));
        assert!(contrast(r.accent, IDS.panel) >= 4.5, "{:.2}", contrast(r.accent, IDS.panel));
        assert!(contrast(r.text, cabin::KEY_HOVER) >= 4.5, "{:.2}", contrast(r.text, cabin::KEY_HOVER));
        assert!(contrast(r.text_hint, IDS.bar) >= 4.5, "{:.2}", contrast(r.text_hint, IDS.bar));
        for fill in [t.primary(), t.primary_hover(), t.danger_fill(), cabin::LEAF_KEY] {
            let [r8, g8, b8, _] = fill.to_srgba_unmultiplied();
            let c = contrast(r.on_fill, Color32::from_rgb(r8, g8, b8));
            assert!(c >= 4.5, "{fill:?}: {c:.2}");
        }
        for k in crate::theme::ClipKind::ALL {
            assert!(contrast(r.on_fill, t.clip_band(k)) >= 4.5, "{k:?}");
        }
    }
}

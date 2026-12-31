//! Cozy Pixel: the menus of a cozy game, on one pixel grid, in the colours of
//! the chosen theme.
//!
//! Panels in bevelled frames, buttons like keys that go down when pressed,
//! fields sunk into the board ([`skin`] makes every colour from the theme).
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
pub mod skin;

use super::material::{self, Kind};
use super::{Metrics, Part, palette};
use draw::{Cells, Grid, Sheet};
use egui::layers::ShapeIdx;
use egui::{Color32, LayerId, Mesh, Pos2, Rect, Shape, TextureId, Vec2};
use skin::{Skin, skin};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

/// Points per art pixel.
pub const CELL: f32 = 1.6;
/// Radii only mark what a rectangle is (`material`); corners are cut by a cell.
pub const PANEL_R: u8 = 9;
pub const MENU_R: u8 = 7;
pub const WINDOW_R: u8 = 8;
pub const CLIP_R: u8 = 3;

pub fn style(style: &mut egui::Style, compact: bool) {
    material::style(style, &Metrics::COZY_PIXEL, compact, MENU_R, WINDOW_R);
    let c = |n: f32| n * CELL;
    let s = &mut style.spacing;
    if !compact {
        s.item_spacing = Vec2::new(c(5.0), c(4.0));
        // Low enough that every button is just as high as the controls.
        s.button_padding = Vec2::new(c(6.0), c(1.0));
    }
    // Clear of the frame.
    s.window_margin = egui::Margin::same(16);
    s.menu_margin = egui::Margin::symmetric(16, 13);
    s.icon_width = c(12.0);
    s.icon_spacing = c(4.0);
    s.indent = c(14.0);
    s.slider_rail_height = c(4.0);
    s.scroll.bar_width = c(4.0);
    s.scroll.bar_inner_margin = c(2.0);
    let v = &mut style.visuals;
    v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.75 };
    v.text_options.subpixel_binning = false;
}

pub fn frame(part: Part, flat: egui::Frame) -> egui::Frame {
    let m = Metrics::COZY_PIXEL;
    let mut f = material::frame(part, flat, &skin().ids(), m.gap, m.pad);
    match part {
        Part::Top | Part::Tools | Part::Status => f.fill = skin().bar,
        // Clear of the frame.
        Part::Timeline => f.inner_margin = egui::Margin::same((FRAME as f32 * CELL).round() as i8),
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

thread_local!(static ZOOMED: Cell<f32> = const { Cell::new(CELL / 2.0) });

/// `h` points of the default look as points of this one, the same height on
/// screen, rounded down to whole art pixels.
pub fn like_default(h: f32) -> f32 {
    (h * ZOOMED.get() / CELL + 1e-3).floor().max(1.0) * CELL
}

/// The least room the layout needs, in art pixels: the whole tool bar on one
/// line, and panels tall enough to use.
const MIN_CELLS: Vec2 = Vec2::new(640.0, 360.0);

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
    skin: Skin,
    ids: material::Ids,
    /// The preview picture: never touched.
    keep: Option<TextureId>,
    icons: Option<TextureId>,
    /// The last two controls painted, newest first (a chosen segment and the
    /// row it is in): as laid out, as drawn, and whether it is down.
    last: Cell<[Option<(Rect, Cells, bool)>; 2]>,
    /// The last radio button painted: its middle and its square of cells (its dot comes next).
    radio: Cell<Option<(Pos2, Dot)>>,
    /// Lines of text on controls: the middle as laid out and what moved it (y).
    held: RefCell<Vec<(f32, f32)>>,
    /// Lines of text on nothing: the shape, the middle as laid out, what moved it.
    free: RefCell<Vec<(usize, f32, f32)>>,
}

impl Pass {
    fn new(ctx: &egui::Context, keep: Option<TextureId>) -> Self {
        let skin = skin();
        Self {
            grid: grid(ctx),
            skin,
            ids: skin.ids(),
            keep,
            icons: icons::texture_id(ctx),
            last: Cell::new([None; 2]),
            radio: Cell::new(None),
            held: RefCell::default(),
            free: RefCell::default(),
        }
    }

    /// The control `at` is on.
    fn on(&self, at: Pos2) -> Option<(Rect, Cells, bool)> {
        self.last.get().into_iter().flatten().find(|(laid, ..)| laid.expand(1.0).contains(at))
    }

    /// Where the grid puts `at`, the corner of a letter or an icon. On a
    /// control it is rounded from the control's own corner, so every button
    /// holds its label at the same height, and goes down with it.
    fn place(&self, at: Pos2) -> Pos2 {
        let g = self.grid;
        if let Some((laid, drawn, down)) = self.on(at) {
            let x = drawn.x0 + g.line(at.x - laid.left());
            let y = drawn.y0 + g.line(at.y - laid.top()) + down as i32;
            return Pos2::new(x as f32 * g.cell, y as f32 * g.cell);
        }
        Pos2::new(g.snap(at.x), g.snap(at.y))
    }

    fn entry(&self, s: &mut egui::epaint::ClippedShape, window: Rect, index: usize) {
        let panel = matches!(&s.shape, Shape::Rect(r)
            if matches!(self.classify(r), Some((Kind::Panel | Kind::Dense | Kind::Bar, _))));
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
        self.convert(&mut s.shape, s.clip_rect, index);
    }

    /// What `r` stands for. The theme's own accents may be any colour, grey
    /// too, so filled controls are told by their opacity ([`skin::SOLID`]).
    fn classify(&self, r: &egui::epaint::RectShape) -> Option<(Kind, f32)> {
        let a = r.fill.a();
        if (skin::SOLID - 12..255).contains(&a)
            && r.rect.size().min_elem() >= material::MIN_SIDE
            && super::may_be_surface(r)
            && r.corner_radius.nw < MENU_R
        {
            let [cr, cg, cb, _] = r.fill.to_srgba_unmultiplied();
            return Some((Kind::Tint { colour: Color32::from_rgb(cr, cg, cb), amount: 1.0 }, 1.0));
        }
        material::classify(r, &self.ids)
    }

    /// The code of a control on something too small to be one (a rail, a tick): its plain colour.
    fn plain(&self, c: Color32) -> Color32 {
        let k = &self.skin;
        match c {
            c if c == palette::light(palette::REST) => k.key[1],
            c if c == palette::light(palette::HOVER) => k.key_hover[0],
            c if c == palette::light(palette::PRESSED) => k.key_hover[1],
            c => c,
        }
    }

    fn convert(&self, shape: &mut Shape, clip: Rect, index: usize) {
        let (g, k) = (self.grid, &self.skin);
        let new = match shape {
            Shape::Noop | Shape::Callback(_) => return,
            Shape::Vec(list) => return list.iter_mut().for_each(|s| self.convert(s, clip, usize::MAX)),
            Shape::Text(t) => return self.text(t, index),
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
                    let (x, y, d) = g.round(c.center, c.radius);
                    s.disc_in((x, y, d), k.outline);
                    s.disc_in((x + 1, y + 1, d - 2), k.box_edge());
                    s.disc_in((x + 2, y + 2, d - 4), k.well);
                    self.radio.set(Some((c.center, (x, y, d))));
                } else if let Some((_, (x, y, d))) = self.radio.get().filter(|r| r.0 == c.center && c.radius < 5.0) {
                    // Its dot, in the very middle: as odd or as even as the button.
                    let dot = g.round(c.center, c.radius).2.max(2);
                    let dot = dot + (d - dot).rem_euclid(2);
                    s.disc_in((x + (d - dot) / 2, y + (d - dot) / 2, dot), self.plain(c.fill));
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
                        s.disc(c.center, inner, self.plain(c.fill));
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
        let (g, k) = (self.grid, &self.skin);
        if let Some((kind, opacity)) = self.classify(r) {
            let mut s = Sheet::new(g, opacity);
            let c = g.sized(r.rect);
            let mut down = false;
            match kind {
                Kind::Panel => framed(&mut s, k, g.edges(r.rect), k.panel, false),
                Kind::Dense => framed(&mut s, k, g.edges(r.rect), k.dense, false),
                Kind::Floating => framed(&mut s, k, g.edges(r.rect), k.panel, true),
                Kind::Bar => bar(&mut s, k, g.edges(r.rect)),
                Kind::Control { lit } => {
                    down = lit > (1.0 + material::hover()) / 2.0;
                    let over = if down { 0.0 } else { (lit / material::hover()).min(1.0) };
                    let [light, face, lip] = k.key;
                    let face = crate::theme::mix(face, k.key_hover[0], over);
                    let light = crate::theme::mix(light, k.key_hover[1], over);
                    key(&mut s, c, k.outline, [light, face, lip], down);
                }
                Kind::Well { depth, .. } => {
                    let floor = crate::theme::mix(k.panel, k.well, (depth * 2.2).min(1.0));
                    let focused = r.stroke.width > 0.0 && r.stroke.color == k.accent;
                    well(&mut s, k, c, floor, focused);
                }
                Kind::Tint { colour, amount } => {
                    let chosen = [(colour.r(), k.lit[1].r()), (colour.g(), k.lit[1].g()), (colour.b(), k.lit[1].b())]
                        .iter()
                        .all(|(a, b)| a.abs_diff(*b) < 6);
                    if chosen {
                        key(&mut s, c, k.accent, k.lit, false);
                    } else {
                        let body = crate::theme::mix(k.panel, colour, amount);
                        let light = crate::theme::mix(body, Color32::WHITE, 0.3);
                        key(&mut s, c, k.outline, [light, body, crate::theme::mix(body, k.outline, 0.5)], false);
                    }
                }
            }
            if !matches!(kind, Kind::Panel | Kind::Dense | Kind::Floating | Kind::Bar) {
                self.last.set([Some((r.rect, c, down)), self.last.get()[0]]);
            }
            return s.shape();
        }
        let mut s = Sheet::new(g, 1.0);
        let c = g.edges(r.rect);
        let rounded = r.corner_radius.nw > 0 && c.w() > 4 && c.h() > 4;
        let fill = self.plain(r.fill);
        if fill.a() > 0 {
            if rounded {
                s.fill(c.x0 + 1, c.y0, c.x1 - 1, c.y0 + 1, fill);
                s.fill(c.x0, c.y0 + 1, c.x1, c.y1 - 1, fill);
                // Square bottoms (a clip's label band) stay square.
                let n = (r.corner_radius.sw > 0) as i32;
                s.fill(c.x0 + n, c.y1 - 1, c.x1 - n, c.y1, fill);
            } else {
                s.cells(c, fill);
            }
        }
        if r.stroke.width > 0.0 && r.stroke.color.a() > 0 {
            s.ring(c, g.width(r.stroke.width), rounded, r.stroke.color);
        }
        s.shape()
    }

    /// Letters are whole art pixels already; put each row's on the grid.
    fn text(&self, t: &mut egui::epaint::TextShape, index: usize) {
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
            let to = Pos2::new(at.x, middle + (capitals - 1.0) / 2.0 * g.cell);
            let mut place = self.place(to);
            // A label in the middle of its control has as many cells above as
            // below it (or one more below), wherever the control sits.
            if let Some((laid, drawn, down)) = self.on(to)
                && (laid.center().y - middle).abs() < 1.2 * g.cell
                && drawn.h() < 24
            {
                let y = drawn.y0 + (drawn.h() - capitals as i32).div_euclid(2) + capitals as i32 + down as i32;
                place.y = y as f32 * g.cell;
            }
            Some(place - at)
        };
        let Some(first) = t.galley.rows.iter().find_map(off) else { return };
        let plain = |r: &egui::epaint::text::PlacedRow| {
            r.visuals.glyph_vertex_range.start == 0 && r.visuals.glyph_vertex_range.end == r.visuals.mesh.vertices.len()
        };
        if t.galley.rows.len() == 1 && plain(&t.galley.rows[0]) {
            let row = &t.galley.rows[0];
            let middle = t.pos.y + row.pos.y + row.size.y / 2.0;
            if self.on(Pos2::new(t.pos.x, middle)).is_some() {
                self.held.borrow_mut().push((middle, first.y));
            } else {
                self.free.borrow_mut().push((index, middle, first.y));
            }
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
    // A low block is all label: no room for rims.
    if rect.width() > 6.0 * c && rect.height() > 14.5 * c {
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
    s.fill(c.x0, c.y0, c.x1, c.y1, skin().outline);
    // Light inside the dark one: black shows on dark boards, white on light ones.
    let c = c.shrink(1);
    s.fill(c.x0, c.y0, c.x1, c.y1, skin().box_edge());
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

/// The frame round the preview picture (painted before it).
pub fn picture_frame(painter: &egui::Painter, picture: Rect) {
    // The picture keeps its own size: the cells it only partly covers are frame.
    let c = grid(painter.ctx()).cell;
    let picture = Rect::from_min_max(
        Pos2::new((picture.left() / c + 1e-3).floor() * c, (picture.top() / c + 1e-3).floor() * c),
        Pos2::new((picture.right() / c - 1e-3).ceil() * c, (picture.bottom() / c - 1e-3).ceil() * c),
    );
    let k = skin();
    for (by, colour) in [(4.0, k.outline), (3.0, k.frame[1]), (2.0, k.frame[0]), (1.0, k.outline)] {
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
        egui::epaint::ColorMode::UV(_) => skin().outline,
    }
}

/// The square of cells a dot fills: left, top and size.
type Dot = (i32, i32, i32);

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
fn well(s: &mut Sheet, k: &Skin, c: Cells, floor: Color32, focused: bool) {
    // A tick box has no text or value to give it away: its edge is light.
    let box_ = c.w() <= 14 && c.h() <= 14;
    let edge = if box_ { k.box_edge() } else { k.outline };
    s.ring(c, 1, true, if focused { k.accent } else { edge });
    let i = c.shrink(1);
    s.cells(i, floor);
    if i.h() >= 5 && i.w() >= 5 {
        s.fill(i.x0, i.y0, i.x1, i.y0 + 1, crate::theme::mix(floor, k.outline, if k.light { 0.2 } else { 0.6 }));
        if !focused && !box_ {
            s.fill(c.x0 + 1, c.y1 - 1, c.x1 - 1, c.y1, k.well_edge);
        }
    }
}

/// A hard shadow `drop` cells down and right of `c`.
fn shadow(s: &mut Sheet, c: Cells, drop: i32) {
    let shade = Color32::from_black_alpha(if skin().light { 60 } else { 110 });
    s.fill(c.x0 + drop, c.y1, c.x1, c.y1 + drop, shade);
    s.fill(c.x1, c.y0 + drop, c.x1 + drop, c.y1 + drop, shade);
}

/// A bar: a slim raised strip.
fn bar(s: &mut Sheet, k: &Skin, c: Cells) {
    let [_, light, dark] = k.frame;
    shadow(s, c, 1);
    s.ring(c, 1, true, k.outline);
    let i = c.shrink(1);
    s.cells(i, k.bar);
    s.fill(i.x0, i.y0, i.x1, i.y0 + 1, light);
    s.fill(i.x0, i.y0 + 1, i.x0 + 1, i.y1 - 1, crate::theme::mix(k.bar, light, 0.5));
    s.fill(i.x0, i.y1 - 1, i.x1, i.y1, dark);
    corners(s, k, i);
}

/// The second step of an outline's rounded corners, inside it.
fn corners(s: &mut Sheet, k: &Skin, i: Cells) {
    for (x, y) in [(i.x0, i.y0), (i.x1 - 1, i.y0), (i.x0, i.y1 - 1), (i.x1 - 1, i.y1 - 1)] {
        s.fill(x, y, x + 1, y + 1, k.outline);
    }
}

/// Thickness of a panel's frame, art pixels, and of a menu's.
const FRAME: i32 = 5;

/// A board in a bevelled frame: outline, lit edge, face, shaded edge,
/// outline, with a small stud in each corner. One that `floats` (menus,
/// dialogs) throws a longer shadow.
fn framed(s: &mut Sheet, k: &Skin, c: Cells, inside: Color32, floats: bool) {
    let small = floats && (c.w() < 90 || c.h() < 60);
    let [face, light, dark] = k.frame;
    shadow(s, c, if floats { 3 } else { 1 });
    s.ring(c, 1, true, k.outline);
    let w = c.shrink(1);
    let wide = if small { 1 } else { FRAME - 2 };
    s.ring(w, wide, false, face);
    s.fill(w.x0, w.y0, w.x1, w.y0 + 1, light);
    s.fill(w.x0, w.y0 + 1, w.x0 + 1, w.y1 - 1, light);
    s.fill(w.x0, w.y1 - 1, w.x1, w.y1, dark);
    s.fill(w.x1 - 1, w.y0 + 1, w.x1, w.y1 - 1, dark);
    if !small {
        // The edge towards the board is lit the other way round.
        let e = w.shrink(wide - 1);
        s.fill(e.x0, e.y0, e.x1, e.y0 + 1, dark);
        s.fill(e.x0, e.y0, e.x0 + 1, e.y1, dark);
        s.fill(e.x0 + 1, e.y1 - 1, e.x1, e.y1, light);
        s.fill(e.x1 - 1, e.y0 + 1, e.x1, e.y1 - 1, light);
    }
    let i = w.shrink(wide);
    s.ring(i, 1, false, k.outline);
    s.cells(i.shrink(1), inside);
    corners(s, k, w);
    if !small && c.w() > 40 && c.h() > 30 {
        const STUD: i32 = 5;
        for (x, y) in [(c.x0, c.y0), (c.x1 - STUD, c.y0), (c.x0, c.y1 - STUD), (c.x1 - STUD, c.y1 - STUD)] {
            let p = Cells { x0: x, y0: y, x1: x + STUD, y1: y + STUD };
            s.ring(p, 1, true, k.outline);
            let p = p.shrink(1);
            s.cells(p, crate::theme::mix(k.accent, k.outline, 0.25));
            s.fill(p.x0, p.y0, p.x1 - 1, p.y0 + 1, k.accent);
        }
    }
}

/// Cozy Pixel over the frames of one run.
#[derive(Default)]
pub struct State {
    on: bool,
    /// The zoom the interface has in the other looks (Interface scale, or `--zoom`).
    plain_zoom: f32,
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
        icons::set_plain_ppp(native * self.plain_zoom);
        ZOOMED.set(native * self.plain_zoom * CELL / scale as f32);
        let zoom = scale as f32 / CELL / native;
        if (ctx.zoom_factor() - zoom).abs() > 1e-4 {
            ctx.set_zoom_factor(zoom);
        }
    }

    /// Start of the frame: the desk behind the panels.
    pub fn begin(&mut self, ctx: &egui::Context) {
        self.keep_scale(ctx);
        ctx.layer_painter(LayerId::background()).rect_filled(ctx.content_rect(), 0.0, skin().desk);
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
                pass.last.set([None; 2]);
                for i in 0..list.next_idx().0 {
                    list.mutate_shape(ShapeIdx(i), |s| pass.entry(s, window, i));
                }
                // The label of a row on the same line as the values beside it.
                let held = pass.held.take();
                for (i, middle, moved) in pass.free.take() {
                    let beside = held.iter().find(|(m, _)| (m - middle).abs() < 1.6 * pass.grid.cell);
                    if let Some((m, by)) = beside
                        && i != usize::MAX
                    {
                        let cells = ((m + by - middle - moved) / pass.grid.cell).round();
                        list.mutate_shape(ShapeIdx(i), |s| {
                            if let Shape::Text(t) = &mut s.shape {
                                t.pos.y += cells * pass.grid.cell;
                            }
                        });
                    }
                }
            }
        });
    }
}

/// Tests: the scale of a large window on a display at `native`.
#[cfg(test)]
pub fn test_scale(state: &mut State, ctx: &egui::Context, native: f32) {
    state.plain_zoom = 1.0;
    let mut input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(3733.0, 2411.0))),
        ..Default::default()
    };
    input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(native);
    ctx.run_ui(input, |_| state.keep_scale(ctx)).textures_delta.clear();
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
        assert_eq!([1.0, 1.25, 1.5, 2.0].map(|s| scale_in(s, hd)), [2, 2, 3, 3]);
        assert_eq!([1.0, 1.25, 1.5, 2.0].map(|s| scale_in(s, qhd)), [2, 2, 3, 4]);
        assert_eq!([1.0, 1.25, 1.5, 2.0].map(|s| scale_in(s, uhd)), [2, 2, 3, 4]);
        // Never below two, however small the window.
        assert_eq!(scale_in(1.0, Vec2::splat(300.0)), 2);
    }

    /// The rule itself, on real widgets at every display scale: nothing that
    /// reaches the screen has an edge between two art pixels.
    #[test]
    fn no_mixels() {
        super::super::set_current(super::super::LookId::CozyPixel);
        let theme = skin::dress(crate::theme::Theme::nothing().clone());
        for native in [1.0, 1.25, 1.5, 2.0] {
            let ctx = egui::Context::default();
            let mut state = State { on: true, plain_zoom: 1.0 };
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

    /// Every theme that comes with the app reads on every surface of the look.
    #[test]
    fn inks_read_on_every_surface_in_every_theme() {
        for p in crate::themes::presets::all() {
            let id = p.id;
            let plain = p.theme.clone();
            let t = skin::dress(plain.clone());
            let (k, r) = (skin(), &t.roles);
            let surfaces = [
                ("panel", k.panel),
                ("dense", k.dense),
                ("lanes", r.lanes),
                ("bar", k.bar),
                ("key", k.key[1]),
                ("well", k.well),
                ("chosen", k.lit[1]),
            ];
            for (name, bg) in surfaces {
                for (ink_name, ink) in [("text", r.text), ("secondary", r.text_secondary)] {
                    let c = contrast(ink, bg);
                    assert!(c >= 4.5, "{id}: {ink_name} on {name}: {c:.2}");
                }
                // The icons' own colours, a graphic's 3:1.
                for tone in k.tones {
                    let c = contrast(tone, bg);
                    assert!(name == "chosen" || c >= 3.0, "{id}: tone {tone:?} on {name}: {c:.2}");
                }
            }
            for fill in [t.primary(), t.primary_hover(), t.danger_fill()] {
                let [r8, g8, b8, _] = fill.to_srgba_unmultiplied();
                let c = contrast(r.on_fill, Color32::from_rgb(r8, g8, b8));
                assert!(c >= 4.4, "{id}: {fill:?}: {c:.2}");
            }
            // The surfaces are told apart by their fills.
            assert!(k.panel != k.dense && k.panel != k.bar && k.dense != k.bar, "{id}");
            // The theme's own colours are the look's: nothing of its own.
            assert_eq!((r.accent, r.text, r.lanes), (plain.roles.accent, plain.roles.text, plain.roles.lanes), "{id}");
            assert_eq!(t.clip_band(crate::theme::ClipKind::Video), plain.clip_band(crate::theme::ClipKind::Video));
        }
    }
}

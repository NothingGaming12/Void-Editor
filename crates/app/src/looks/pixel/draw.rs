//! Drawing on the look's one pixel grid: every helper takes and fills whole
//! art pixels, so nothing can end up between two of them.

use egui::{Color32, Mesh, Pos2, Rect, Shape};

/// The grid: `cell` = points per art pixel (a whole number of physical pixels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub cell: f32,
}

/// A rectangle in art pixels (right and bottom are exclusive).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cells {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Cells {
    pub fn w(&self) -> i32 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> i32 {
        self.y1 - self.y0
    }
    pub fn shrink(&self, n: i32) -> Self {
        Self { x0: self.x0 + n, y0: self.y0 + n, x1: self.x1 - n, y1: self.y1 - n }
    }
}

impl Grid {
    /// The nearest grid line to `v` (points). Half cells go up, whatever the rounding error.
    pub fn line(&self, v: f32) -> i32 {
        (v / self.cell + 0.5 + 1e-3).floor() as i32
    }

    pub fn snap(&self, v: f32) -> f32 {
        self.line(v) as f32 * self.cell
    }

    /// The cells between the nearest grid lines: touching rectangles still touch. At least one cell.
    pub fn edges(&self, r: Rect) -> Cells {
        let axis = |lo: f32, hi: f32| {
            let (a, b) = (self.line(lo), self.line(hi));
            // Thinner than a cell: the cell its middle is in.
            if b > a {
                (a, b)
            } else {
                (
                    ((lo + hi) / 2.0 / self.cell + 1e-3).floor() as i32,
                    ((lo + hi) / 2.0 / self.cell + 1e-3).floor() as i32 + 1,
                )
            }
        };
        let ((x0, x1), (y0, y1)) = (axis(r.left(), r.right()), axis(r.top(), r.bottom()));
        Cells { x0, y0, x1, y1 }
    }

    /// `r` moved to the grid with its size rounded on its own: the same
    /// control is the same size wherever it sits.
    pub fn sized(&self, r: Rect) -> Cells {
        let (x0, y0) = (self.line(r.left()), self.line(r.top()));
        Cells { x0, y0, x1: x0 + self.line(r.width()).max(1), y1: y0 + self.line(r.height()).max(1) }
    }

    pub fn rect(&self, c: Cells) -> Rect {
        let p = |v: i32| v as f32 * self.cell;
        Rect::from_min_max(Pos2::new(p(c.x0), p(c.y0)), Pos2::new(p(c.x1), p(c.y1)))
    }

    /// Stroke width in cells.
    pub fn width(&self, w: f32) -> i32 {
        ((w / self.cell).round() as i32).max(1)
    }
}

/// Flat quads on the grid, collected into one mesh.
pub struct Sheet {
    grid: Grid,
    opacity: f32,
    mesh: Mesh,
}

impl Sheet {
    pub fn new(grid: Grid, opacity: f32) -> Self {
        Self { grid, opacity, mesh: Mesh::default() }
    }

    pub fn shape(self) -> Shape {
        if self.mesh.is_empty() { Shape::Noop } else { Shape::mesh(self.mesh) }
    }

    pub fn mesh(self) -> Mesh {
        self.mesh
    }

    pub fn fill(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: Color32) {
        if x1 > x0 && y1 > y0 && c.a() > 0 {
            let c = if self.opacity < 1.0 { c.gamma_multiply(self.opacity) } else { c };
            self.mesh.add_colored_rect(self.grid.rect(Cells { x0, y0, x1, y1 }), c);
        }
    }

    pub fn cells(&mut self, r: Cells, c: Color32) {
        self.fill(r.x0, r.y0, r.x1, r.y1, c);
    }

    /// A ring `w` cells wide just inside `r`; `notch` leaves its corner cells out.
    pub fn ring(&mut self, r: Cells, w: i32, notch: bool, c: Color32) {
        let w = w.min(r.w() / 2 + 1).min(r.h() / 2 + 1).max(1);
        let n = if notch && r.w() > 2 && r.h() > 2 { 1 } else { 0 };
        if r.w() <= 2 * w || r.h() <= 2 * w {
            return self.cells(r, c);
        }
        self.fill(r.x0 + n, r.y0, r.x1 - n, r.y0 + w, c);
        self.fill(r.x0 + n, r.y1 - w, r.x1 - n, r.y1, c);
        // Where a wide ring meets a notch the sides start under the top row.
        let (top, bottom) = (r.y0 + w, r.y1 - w);
        self.fill(r.x0, top, r.x0 + w, bottom, c);
        self.fill(r.x1 - w, top, r.x1, bottom, c);
        if n == 1 && w > 1 {
            for (x0, x1) in [(r.x0, r.x0 + 1), (r.x1 - 1, r.x1)] {
                self.fill(x0, r.y0 + 1, x1, top, c);
                self.fill(x0, bottom, x1, r.y1 - 1, c);
            }
        }
    }

    /// A chunky box: outline with cut corners, body, a light top and left
    /// edge and a dark bottom and right one.
    pub fn button(&mut self, r: Cells, outline: Color32, body: Color32, light: Color32, dark: Color32) {
        self.ring(r, 1, true, outline);
        let i = r.shrink(1);
        self.cells(i, body);
        if i.h() >= 5 && i.w() >= 5 {
            self.fill(i.x0, i.y0, i.x1, i.y0 + 1, light);
            self.fill(i.x0, i.y0 + 1, i.x0 + 1, i.y1 - 1, light);
            self.fill(i.x0, i.y1 - 1, i.x1, i.y1, dark);
            self.fill(i.x1 - 1, i.y0 + 1, i.x1, i.y1 - 1, dark);
        }
    }

    /// A line between two points, stepped like any pixel line, `w` cells thick.
    pub fn line(&mut self, a: Pos2, b: Pos2, w: i32, c: Color32) {
        let cell = |v: f32| (v / self.grid.cell + 1e-3).floor() as i32;
        let (mut x, mut y, x1, y1) = (cell(a.x), cell(a.y), cell(b.x), cell(b.y));
        let back = (w - 1) / 2;
        // Straight lines are one quad.
        if x == x1 || y == y1 {
            let (l, r, t, m) = (x.min(x1), x.max(x1), y.min(y1), y.max(y1));
            return self.fill(l - back, t - back, r - back + w, m - back + w, c);
        }
        // Far off-screen ends would walk forever.
        if (x1 - x).abs().max((y1 - y).abs()) > 20_000 {
            return;
        }
        let (dx, dy) = ((x1 - x).abs(), -(y1 - y).abs());
        let (sx, sy) = ((x1 - x).signum(), (y1 - y).signum());
        let mut err = dx + dy;
        loop {
            self.fill(x - back, y - back, x - back + w, y - back + w, c);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    /// The cells whose centre is inside the polygon (even-odd), run by run.
    pub fn polygon(&mut self, points: &[Pos2], c: Color32) {
        if points.len() < 3 || c.a() == 0 {
            return;
        }
        let p: Vec<(f32, f32)> = points.iter().map(|p| (p.x / self.grid.cell, p.y / self.grid.cell)).collect();
        let lo = p.iter().map(|p| p.1).fold(f32::INFINITY, f32::min).floor() as i32;
        let hi = p.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max).ceil() as i32;
        let mut cuts = vec![];
        for y in lo..hi.min(lo + 20_000) {
            let yc = y as f32 + 0.5;
            cuts.clear();
            for i in 0..p.len() {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                if (a.1 <= yc) != (b.1 <= yc) {
                    cuts.push(a.0 + (yc - a.1) / (b.1 - a.1) * (b.0 - a.0));
                }
            }
            cuts.sort_by(f32::total_cmp);
            for run in cuts.as_chunks::<2>().0 {
                self.fill((run[0] + 0.5).floor() as i32, y, (run[1] + 0.5).floor() as i32, y + 1, c);
            }
        }
    }

    /// A round dot of the cells within `radius` points of `center`.
    pub fn disc(&mut self, center: Pos2, radius: f32, c: Color32) {
        let r = radius / self.grid.cell;
        let d = ((r * 2.0).round() as i32).max(1);
        let (x0, y0) = (
            self.grid.line(center.x - d as f32 * self.grid.cell / 2.0),
            self.grid.line(center.y - d as f32 * self.grid.cell / 2.0),
        );
        for y in 0..d {
            let dy = y as f32 + 0.5 - d as f32 / 2.0;
            let half = ((d * d) as f32 / 4.0 + 0.3 - dy * dy).max(0.0).sqrt();
            let from = (d as f32 / 2.0 - half + 0.5).floor() as i32;
            self.fill(x0 + from, y0 + y, x0 + d - from, y0 + y + 1, c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: Grid = Grid { cell: 1.6 };

    #[test]
    fn everything_lands_on_the_grid() {
        let mut s = Sheet::new(G, 1.0);
        s.button(
            G.sized(Rect::from_min_size(Pos2::new(3.3, 7.7), egui::vec2(41.0, 22.4))),
            Color32::RED,
            Color32::RED,
            Color32::RED,
            Color32::RED,
        );
        s.line(Pos2::new(1.0, 2.0), Pos2::new(33.0, 17.0), 1, Color32::RED);
        s.disc(Pos2::new(20.3, 9.1), 6.0, Color32::RED);
        s.polygon(&[Pos2::new(0.0, 0.0), Pos2::new(11.0, 3.0), Pos2::new(5.0, 17.0)], Color32::RED);
        for v in &s.mesh.vertices {
            for c in [v.pos.x, v.pos.y] {
                assert!((c / G.cell - (c / G.cell).round()).abs() < 1e-3, "{:?}", v.pos);
            }
        }
    }

    #[test]
    fn neighbours_touch_and_hairlines_survive() {
        let a = G.edges(Rect::from_min_max(Pos2::ZERO, Pos2::new(10.0, 5.0)));
        let b = G.edges(Rect::from_min_max(Pos2::new(10.0, 0.0), Pos2::new(21.0, 5.0)));
        assert_eq!(a.x1, b.x0);
        let hair = G.edges(Rect::from_min_max(Pos2::new(8.05, 0.0), Pos2::new(8.85, 50.0)));
        assert_eq!(hair.w(), 1);
        // The same size anywhere.
        for x in 0..20 {
            let r = Rect::from_min_size(Pos2::new(x as f32 * 0.37, 0.0), egui::vec2(22.4, 22.4));
            assert_eq!((G.sized(r).w(), G.sized(r).h()), (14, 14));
        }
    }
}

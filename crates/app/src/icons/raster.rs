//! SVG icon to coverage mask at an exact physical pixel size.
//!
//! The icons are Phosphor's stroke sources (`crates/app/assets/icons`): a
//! 256-unit square, 16-unit round strokes. Four things make them crisp at
//! 14-36 physical pixels instead of soft:
//!
//! 1. **Exact size.** The mask is rendered at the size it is shown at, in
//!    physical pixels, and drawn 1:1 (never scaled by the GPU).
//! 2. **Whole-pixel strokes.** Strokes are drawn a whole number of physical
//!    pixels wide ([`stroke_px`]) instead of the design's 1/16 of the icon, so
//!    a straight stroke can cover whole pixel rows instead of 1.25 of them.
//! 3. **Hinting.** Every straight vertical or horizontal stem is moved (by at
//!    most half a pixel) so it lands exactly on pixel columns or rows: a
//!    stroke's centre on a pixel centre (odd widths) or edge (even widths), a
//!    fill's edge on a pixel edge. Points between stems are interpolated, as
//!    TrueType's autohinter does, so shapes keep their proportions ([`AxisMap`]).
//! 4. **Grid fitting.** Icons with no straight stems (curves, diagonals) are
//!    instead shifted as a whole by up to half a pixel, picking the shift that
//!    leaves the fewest partly covered pixels ([`blur`]). Whichever of 3 and 4
//!    is sharper wins. Curves and diagonals keep analytic anti-aliasing.
//!
//! Coverage is mapped to alpha with the same gamma as text
//! ([`crate::style::TEXT_GAMMA`]) so icon strokes and text stems look equally heavy.

use resvg::{tiny_skia, usvg};

/// The icons' design grid (units across).
pub const VIEWBOX: f32 = 256.0;
/// The icons' design stroke width (units).
pub const DESIGN_STROKE: f32 = 16.0;
/// The attribute every stroked icon spells its width with (checked by a test).
#[cfg(test)]
pub const STROKE_ATTR: &str = "stroke-width=\"16\"";
/// Grid-fit shifts tried per axis: -4/8 to +3/8 of a pixel.
const SHIFT_STEPS: i32 = 8;
/// A straight segment at least this long (units) is a stem worth hinting.
const MIN_STEM: f32 = 24.0;

/// Stroke width in whole physical pixels for an icon `size_px` pixels
/// square: the design weight (1/16 of the icon) rounded, at least 1. So 1 px
/// up to 23 px icons (14-18 at 1x and 1.25x, 14 at 1.5x) and 2 px from 24 px
/// (16-18 at 1.5x, everything at 2x).
pub fn stroke_px(size_px: u32) -> u32 {
    ((size_px as f32 * DESIGN_STROKE / VIEWBOX) + 1e-3).round().max(1.0) as u32
}

/// An icon's coverage mask.
#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    /// Width and height in physical pixels.
    pub size: u32,
    /// Alpha per pixel, row-major, 0-255 (after the text gamma).
    pub alpha: Vec<u8>,
    /// Whether stems were hinted (else the whole icon was only shifted).
    pub hinted: bool,
    /// The grid-fit shift that was applied, in pixels (with hinting: on axes without stems).
    pub shift: (f32, f32),
    /// Stroke width used, in physical pixels.
    pub stroke_px: u32,
}

/// How soft a coverage mask is: partial coverage (`4a(1-a)` per pixel: 0
/// for fully on or off, 1 at half) per unit of ink. 0 is perfectly
/// hard-edged; a mask of only half-covered pixels scores 2.
pub fn blur(coverage: &[f32]) -> f32 {
    let ink: f32 = coverage.iter().sum();
    if ink <= 0.0 {
        return 0.0;
    }
    coverage.iter().map(|&a| 4.0 * a * (1.0 - a)).sum::<f32>() / ink
}

/// One drawable path of an icon, in design units.
struct Shape {
    path: tiny_skia::Path,
    /// Stroked (with these caps and joins) or filled.
    stroke: Option<(tiny_skia::LineCap, tiny_skia::LineJoin)>,
}

/// The icon's paths (transforms applied, then moved by `offset` design
/// units), or `None` if the SVG does not parse.
fn shapes(svg: &str, offset: (f32, f32)) -> Option<Vec<Shape>> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &Default::default()).ok()?;
    let mut out = vec![];
    let nudge = tiny_skia::Transform::from_translate(offset.0, offset.1);
    fn walk(g: &usvg::Group, nudge: tiny_skia::Transform, out: &mut Vec<Shape>) {
        for node in g.children() {
            match node {
                usvg::Node::Group(g) => walk(g, nudge, out),
                usvg::Node::Path(p) if p.is_visible() => {
                    let Some(path) = p.data().clone().transform(p.abs_transform().post_concat(nudge)) else {
                        continue;
                    };
                    if p.fill().is_some() {
                        out.push(Shape { path: path.clone(), stroke: None });
                    }
                    if let Some(s) = p.stroke() {
                        let cap = match s.linecap() {
                            usvg::LineCap::Butt => tiny_skia::LineCap::Butt,
                            usvg::LineCap::Round => tiny_skia::LineCap::Round,
                            usvg::LineCap::Square => tiny_skia::LineCap::Square,
                        };
                        let join = match s.linejoin() {
                            usvg::LineJoin::Round => tiny_skia::LineJoin::Round,
                            usvg::LineJoin::Bevel => tiny_skia::LineJoin::Bevel,
                            _ => tiny_skia::LineJoin::Miter,
                        };
                        out.push(Shape { path, stroke: Some((cap, join)) });
                    }
                }
                _ => {}
            }
        }
    }
    walk(tree.root(), nudge, &mut out);
    Some(out)
}

/// A stem: a straight vertical (for x) or horizontal (for y) segment's
/// position in design units, and whether it is a stroke's centre line (else a fill's edge).
#[derive(Copy, Clone, Debug, PartialEq)]
struct Stem {
    at: f32,
    stroke: bool,
}

/// The stems of `shapes` on each axis: (x of vertical segments, y of horizontal ones).
fn stems(shapes: &[Shape]) -> (Vec<Stem>, Vec<Stem>) {
    let (mut xs, mut ys) = (vec![], vec![]);
    for s in shapes {
        let stroke = s.stroke.is_some();
        let (mut cur, mut start) = (tiny_skia::Point::zero(), tiny_skia::Point::zero());
        let mut line = |a: tiny_skia::Point, b: tiny_skia::Point| {
            if (a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() >= MIN_STEM {
                xs.push(Stem { at: a.x, stroke });
            } else if (a.y - b.y).abs() < 0.01 && (a.x - b.x).abs() >= MIN_STEM {
                ys.push(Stem { at: a.y, stroke });
            }
        };
        for seg in s.path.segments() {
            match seg {
                tiny_skia::PathSegment::MoveTo(p) => (cur, start) = (p, p),
                tiny_skia::PathSegment::LineTo(p) => {
                    line(cur, p);
                    cur = p;
                }
                tiny_skia::PathSegment::QuadTo(_, p) | tiny_skia::PathSegment::CubicTo(_, _, p) => cur = p,
                tiny_skia::PathSegment::Close => {
                    line(cur, start);
                    cur = start;
                }
            }
        }
    }
    (xs, ys)
}

/// A monotonic map from design units to pixels on one axis that puts each
/// stem on the pixel grid and interpolates linearly between stems (outside
/// them it keeps the plain scale, shifted with the nearest stem).
#[derive(Clone, Debug, PartialEq)]
pub struct AxisMap {
    from: Vec<f32>,
    to: Vec<f32>,
    scale: f32,
}

impl AxisMap {
    /// The plain scale, no hinting.
    fn plain(scale: f32) -> Self {
        Self { from: vec![], to: vec![], scale }
    }

    /// Hint `stems` at `scale` px per unit for strokes `stroke_px` wide.
    fn new(mut stems: Vec<Stem>, scale: f32, stroke_px: u32) -> Self {
        stems.sort_by(|a, b| a.at.total_cmp(&b.at));
        // One stem per position (a rectangle's edge shared by two paths, say);
        // a stroke wins over a fill there (an SVG `line` also has a default fill, of no area).
        stems.dedup_by(|b, a| {
            let same = (a.at - b.at).abs() < 2.0;
            if same {
                a.stroke |= b.stroke;
            }
            same
        });
        let odd = stroke_px % 2 == 1;
        let (mut from, mut to) = (vec![], vec![]);
        for s in stems {
            let v = s.at * scale;
            // A stroke's centre goes on a pixel centre (odd widths) or edge (even);
            // a fill's edge goes on a pixel edge.
            let t = if s.stroke && odd { (v - 0.5).round() + 0.5 } else { v.round() };
            if let (Some(&pf), Some(&pt)) = (from.last(), to.last()) {
                // Keep stems apart that were apart; never fold the map back.
                let gap = (s.at - pf) * scale;
                let t = if t <= pt && gap >= 0.75 { pt + 1.0 } else { t.max(pt) };
                from.push(s.at);
                to.push(t);
            } else {
                from.push(s.at);
                to.push(t);
            }
        }
        Self { from, to, scale }
    }

    /// `v` (units) in pixels.
    pub fn map(&self, v: f32) -> f32 {
        let n = self.from.len();
        if n == 0 {
            return v * self.scale;
        }
        if v <= self.from[0] {
            return self.to[0] + (v - self.from[0]) * self.scale;
        }
        if v >= self.from[n - 1] {
            return self.to[n - 1] + (v - self.from[n - 1]) * self.scale;
        }
        let i = self.from.partition_point(|&f| f <= v) - 1;
        let (f0, f1, t0, t1) = (self.from[i], self.from[i + 1], self.to[i], self.to[i + 1]);
        if f1 - f0 < 1e-6 { t0 } else { t0 + (v - f0) / (f1 - f0) * (t1 - t0) }
    }
}

/// `path` (units) through the axis maps, plus a shift, in pixels.
fn map_path(path: &tiny_skia::Path, mx: &AxisMap, my: &AxisMap, shift: (f32, f32)) -> Option<tiny_skia::Path> {
    let m = |p: tiny_skia::Point| (mx.map(p.x) + shift.0, my.map(p.y) + shift.1);
    let mut b = tiny_skia::PathBuilder::new();
    for seg in path.segments() {
        match seg {
            tiny_skia::PathSegment::MoveTo(p) => {
                let (x, y) = m(p);
                b.move_to(x, y)
            }
            tiny_skia::PathSegment::LineTo(p) => {
                let (x, y) = m(p);
                b.line_to(x, y)
            }
            tiny_skia::PathSegment::QuadTo(c, p) => {
                let ((cx, cy), (x, y)) = (m(c), m(p));
                b.quad_to(cx, cy, x, y)
            }
            tiny_skia::PathSegment::CubicTo(c1, c2, p) => {
                let ((ax, ay), (bx, by), (x, y)) = (m(c1), m(c2), m(p));
                b.cubic_to(ax, ay, bx, by, x, y)
            }
            tiny_skia::PathSegment::Close => b.close(),
        }
    }
    b.finish()
}

/// Coverage (0-1) of `shapes` drawn `size_px` square through the maps, shifted by `shift` pixels.
fn coverage(shapes: &[Shape], size_px: u32, stroke_px: u32, mx: &AxisMap, my: &AxisMap, shift: (f32, f32)) -> Vec<f32> {
    let Some(mut pixmap) = tiny_skia::Pixmap::new(size_px, size_px) else { return vec![] };
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(0, 0, 0, 255);
    paint.anti_alias = true;
    for s in shapes {
        let Some(path) = map_path(&s.path, mx, my, shift) else { continue };
        match s.stroke {
            Some((line_cap, line_join)) => {
                let stroke = tiny_skia::Stroke { width: stroke_px as f32, line_cap, line_join, ..Default::default() };
                pixmap.stroke_path(&path, &paint, &stroke, tiny_skia::Transform::identity(), None);
            }
            None => {
                pixmap.fill_path(&path, &paint, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None)
            }
        }
    }
    pixmap.pixels().iter().map(|p| p.alpha() as f32 / 255.0).collect()
}

/// The shift in `steps` that makes `measure` smallest; ties go to the
/// smallest shift, so an icon only moves when that makes it sharper.
fn best_shift(measure: impl Fn(f32) -> f32) -> f32 {
    let mut best = (0.0f32, measure(0.0));
    for k in -SHIFT_STEPS / 2..SHIFT_STEPS / 2 {
        let shift = k as f32 / SHIFT_STEPS as f32;
        if shift == 0.0 {
            continue;
        }
        let b = measure(shift);
        if b < best.1 - 1e-4 || (b < best.1 + 1e-4 && shift.abs() < best.0.abs()) {
            best = (shift, b);
        }
    }
    best.0
}

/// Rasterize icon source `svg` at `size_px` physical pixels square:
/// whole-pixel strokes, hinted or grid-fitted, text gamma. `None` if the
/// SVG does not parse (a test checks every bundled icon does).
#[cfg(test)]
pub fn rasterize(svg: &str, size_px: u32) -> Option<Mask> {
    rasterize_with(svg, (0.0, 0.0), size_px, true)
}

/// [`rasterize`], with the drawing moved by `offset` design units first
/// (optical centring, [`crate::icons::Icon::offset`]; hinting then snaps the
/// moved stems) and hinting and grid fitting on or off (`fit`; tests compare the two).
pub fn rasterize_with(svg: &str, offset: (f32, f32), size_px: u32, fit: bool) -> Option<Mask> {
    let size_px = size_px.clamp(1, 512);
    let stroke = stroke_px(size_px);
    let shapes = shapes(svg, offset)?;
    let scale = size_px as f32 / VIEWBOX;
    let plain = AxisMap::plain(scale);
    let (cov, hinted, shift) = if fit {
        // Hinted stems.
        let (xs, ys) = stems(&shapes);
        let (hx, hy) = (AxisMap::new(xs, scale, stroke), AxisMap::new(ys, scale, stroke));
        // An axis without stems is grid-fitted by shifting instead.
        let fit = |s: (f32, f32)| blur(&coverage(&shapes, size_px, stroke, &hx, &hy, s));
        let hdx = if hx.from.is_empty() { best_shift(|s| fit((s, 0.0))) } else { 0.0 };
        let hdy = if hy.from.is_empty() { best_shift(|s| fit((hdx, s))) } else { 0.0 };
        let hinted = coverage(&shapes, size_px, stroke, &hx, &hy, (hdx, hdy));
        // The whole icon shifted, axis by axis (a horizontal shift barely changes
        // how horizontal strokes land, so two 1-D searches do).
        let measure = |s: (f32, f32)| blur(&coverage(&shapes, size_px, stroke, &plain, &plain, s));
        let dx = best_shift(|s| measure((s, 0.0)));
        let dy = best_shift(|s| measure((dx, s)));
        let shifted = coverage(&shapes, size_px, stroke, &plain, &plain, (dx, dy));
        if blur(&hinted) <= blur(&shifted) { (hinted, true, (hdx, hdy)) } else { (shifted, false, (dx, dy)) }
    } else {
        (coverage(&shapes, size_px, stroke, &plain, &plain, (0.0, 0.0)), false, (0.0, 0.0))
    };
    let gamma = crate::style::TEXT_GAMMA;
    let alpha = cov.iter().map(|&c| (c.powf(gamma) * 255.0).round() as u8).collect();
    Some(Mask { size: size_px, alpha, hinted, shift, stroke_px: stroke })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256"><line x1="128" y1="40" x2="128" y2="216" fill="none" stroke="currentColor" stroke-linecap="round" stroke-width="16"/></svg>"#;
    /// Three vertical bars at 14 px land at 2.19, 7.0 and 11.8 px: no single shift puts them all on pixels.
    const BARS: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256"><line x1="40" y1="40" x2="40" y2="216" stroke="currentColor" stroke-width="16"/><line x1="128" y1="40" x2="128" y2="216" stroke="currentColor" stroke-width="16"/><line x1="216" y1="40" x2="216" y2="216" stroke="currentColor" stroke-width="16"/></svg>"#;

    #[test]
    fn stroke_widths_are_whole_pixels_near_the_design_weight() {
        let at = |pt: f32, scale: f32| stroke_px((pt * scale).round() as u32);
        for pt in [14.0, 16.0, 18.0] {
            assert_eq!(at(pt, 1.0), 1, "{pt} at 1x");
            assert_eq!(at(pt, 2.0), 2, "{pt} at 2x");
        }
        assert_eq!(at(16.0, 1.25), 1);
        assert_eq!(at(16.0, 1.5), 2);
        assert_eq!(stroke_px(1), 1);
        // Never more than half a pixel from the design weight (1/16 of the icon).
        for size in 10..=48 {
            let ideal = size as f32 / 16.0;
            assert!((stroke_px(size) as f32 - ideal).abs() <= 0.5 + 1e-3 || ideal < 1.0, "{size}");
        }
    }

    /// The middle half of `m`'s rows (clear of the round caps): each is
    /// exactly `per_row` fully covered pixels and nothing partial.
    fn crisp_rows(m: &Mask, per_row: usize) {
        let s = m.size as usize;
        for y in s / 4..s * 3 / 4 {
            let row = &m.alpha[y * s..(y + 1) * s];
            assert_eq!(row.iter().filter(|&&a| a == 255).count(), per_row, "row {y}: {row:?}");
            assert_eq!(row.iter().filter(|&&a| a > 0 && a < 255).count(), 0, "row {y}: {row:?}");
        }
    }

    /// A centred vertical bar at 16 px straddles two pixel columns unhinted
    /// (its 1 px stroke is centred on a pixel edge); hinted it covers one column fully.
    #[test]
    fn a_straight_stroke_lands_on_one_pixel_column() {
        let m = rasterize(BAR, 16).unwrap();
        assert_eq!(m.stroke_px, 1);
        crisp_rows(&m, 1);
        // At 2x a 2 px stroke on a pixel edge is already crisp.
        let m = rasterize(BAR, 32).unwrap();
        assert_eq!(m.stroke_px, 2);
        crisp_rows(&m, 2);
    }

    /// Stems at different sub-pixel phases are each put on the grid (no
    /// global shift can do that), moving none by more than half a pixel.
    #[test]
    fn hinting_aligns_every_stem() {
        for size in [14, 18, 20, 21, 27, 28, 36] {
            let m = rasterize(BARS, size).unwrap();
            assert!(m.hinted, "{size}");
            crisp_rows(&m, 3 * m.stroke_px as usize);
        }
        let map = AxisMap::new([40.0, 128.0, 216.0].map(|at| Stem { at, stroke: true }).to_vec(), 14.0 / VIEWBOX, 1);
        for at in [40.0f32, 128.0, 216.0] {
            let (plain, hinted) = (at * 14.0 / VIEWBOX, map.map(at));
            assert!((hinted - plain).abs() <= 0.5 + 1e-4 && (hinted - 0.5).fract().abs() < 1e-4, "{at}: {hinted}");
        }
        // Monotonic between and outside the stems.
        let mut last = f32::MIN;
        for v in 0..=256 {
            let x = map.map(v as f32);
            assert!(x >= last);
            last = x;
        }
    }

    #[test]
    fn blur_measures_partial_coverage() {
        assert_eq!(blur(&[0.0, 1.0, 1.0, 0.0]), 0.0);
        assert_eq!(blur(&[0.5, 0.5]), 2.0);
        assert_eq!(blur(&[]), 0.0);
    }

    #[test]
    fn bad_svg_is_none() {
        assert!(rasterize("<svg", 16).is_none());
    }
}

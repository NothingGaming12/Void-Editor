//! The look's lettering: bitmap glyphs, one bit per art pixel.
//!
//! Galmuri7 (7 pixel capitals) sets everything, Galmuri9 the large headings;
//! both are kept as the bitmaps they are (`assets/pixel/galmuri*.txt`) and
//! handed to egui as whole art pixels ([`rasterizer`]), never at another size.
//! A character neither has is taken from the interface's ordinary fonts and
//! reduced to the same grid. Only scripts none of them has (a Chinese file
//! name) are left to egui and the fonts of the system: being able to read the
//! name matters more than the grid.

use egui::epaint::text::{FontPriority, GlyphBitmap, GlyphRasterizer, GlyphRasterizerRequest, RasterizedGlyph};
use egui::{Color32, ColorImage, FontFamily, Vec2};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use ttf_parser::{Face, OutlineBuilder};

/// Physical pixels per art pixel, for the rasterizer (egui asks with sizes only).
static SCALE: AtomicU32 = AtomicU32::new(2);

pub fn set_scale(physical: u32) {
    SCALE.store(physical.max(1), Ordering::Relaxed);
}

/// Headings from this size (points) up are set in Galmuri9.
pub const LARGE: f32 = 15.5;

/// One glyph on the art grid.
#[derive(Clone, Debug, PartialEq)]
pub struct Bitmap {
    pub w: usize,
    pub h: usize,
    /// From the pen position to the bitmap's left column and, up from the baseline, its top row.
    pub left: i32,
    pub top: i32,
    pub advance: i32,
    pub bits: Vec<bool>,
}

/// A pixel font: its glyphs by character. One line each in its file: code
/// point, advance, left, top, width, then the rows as hexadecimal numbers.
type Glyphs = HashMap<char, Bitmap>;

fn parse(text: &str) -> Glyphs {
    let glyph = |line: &str| {
        let mut f = line.split(' ');
        let c = char::from_u32(u32::from_str_radix(f.next()?, 16).ok()?)?;
        let mut n = || f.next()?.parse::<i32>().ok();
        let (advance, left, top, w) = (n()?, n()?, n()?, n()? as usize);
        let rows: Vec<u32> = f.filter_map(|r| u32::from_str_radix(r, 16).ok()).collect();
        let bits = rows.iter().flat_map(|r| (0..w).rev().map(move |x| r >> x & 1 == 1)).collect();
        Some((c, Bitmap { w, h: rows.len(), left, top, advance, bits }))
    };
    let mut all: Glyphs = text.lines().filter_map(glyph).collect();
    // Its ellipsis floats at half height, as Korean sets it: three full stops instead.
    if let Some(dot) = all.get(&'.').cloned() {
        let w = 5;
        let bits = (0..w * dot.h).map(|i| i % w % 2 == 0).collect();
        all.insert('…', Bitmap { w, bits, advance: w as i32 + 1, ..dot });
    }
    all
}

/// An ordinary font, reduced to the grid by how much of each cell it covers.
struct Smooth {
    face: Face<'static>,
    /// Font units per art pixel.
    unit: f32,
}

struct Fonts {
    text: Glyphs,
    large: Glyphs,
    fallback: Vec<Smooth>,
}

fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(|| {
        let smooth = |bytes: &'static [u8]| {
            let face = Face::parse(bytes, 0).ok()?;
            // Capitals seven cells tall.
            let cap = face.capital_height().filter(|c| *c > 0).map_or(face.units_per_em() as f32 * 0.7, f32::from);
            Some(Smooth { unit: cap / 7.0, face })
        };
        // The interface's own fonts, for what the pixel fonts lack.
        let mut fallback: Vec<Smooth> =
            smooth(include_bytes!("../../../assets/fonts/Inter-Regular.ttf")).into_iter().collect();
        let builtin: &'static egui::FontDefinitions = Box::leak(Box::new(egui::FontDefinitions::default()));
        for name in &builtin.families[&FontFamily::Proportional] {
            if let Some(d) = builtin.font_data.get(name) {
                fallback.extend(smooth((*d.font).as_ref()));
            }
        }
        Fonts {
            text: parse(include_str!("../../../assets/pixel/galmuri7.txt")),
            large: parse(include_str!("../../../assets/pixel/galmuri9.txt")),
            fallback,
        }
    })
}

/// Outline contours in art pixels, curves flattened.
#[derive(Default)]
struct Contours {
    list: Vec<Vec<(f32, f32)>>,
    unit: f32,
}

impl Contours {
    fn push(&mut self, x: f32, y: f32) {
        let p = (x / self.unit, y / self.unit);
        if let Some(c) = self.list.last_mut() {
            c.push(p);
        }
    }
    fn at(&self) -> (f32, f32) {
        self.list.last().and_then(|c| c.last()).map_or((0.0, 0.0), |p| (p.0 * self.unit, p.1 * self.unit))
    }

    /// Whether the point is inside (non-zero winding).
    fn inside(&self, x: f32, y: f32) -> bool {
        let mut winding = 0;
        for c in &self.list {
            for i in 0..c.len() {
                let (a, b) = (c[i], c[(i + 1) % c.len()]);
                if (a.1 <= y) != (b.1 <= y) && a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0) > x {
                    winding += if b.1 > a.1 { 1 } else { -1 };
                }
            }
        }
        winding != 0
    }
}

impl OutlineBuilder for Contours {
    fn move_to(&mut self, x: f32, y: f32) {
        self.list.push(vec![]);
        self.push(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.push(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x0, y0) = self.at();
        for i in 1..=6 {
            let t = i as f32 / 6.0;
            let u = 1.0 - t;
            self.push(u * u * x0 + 2.0 * u * t * x1 + t * t * x, u * u * y0 + 2.0 * u * t * y1 + t * t * y);
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (x0, y0) = self.at();
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            let u = 1.0 - t;
            let at = |a: f32, b: f32, c: f32, d: f32| {
                u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
            };
            self.push(at(x0, x1, x2, x), at(y0, y1, y2, y));
        }
    }
    fn close(&mut self) {}
}

impl Smooth {
    fn glyph(&self, c: char) -> Option<Bitmap> {
        let id = self.face.glyph_index(c)?;
        let advance = (self.face.glyph_hor_advance(id)? as f32 / self.unit).round() as i32;
        let mut o = Contours { unit: self.unit, ..Default::default() };
        let Some(b) = self.face.outline_glyph(id, &mut o) else {
            return Some(Bitmap { w: 0, h: 0, left: 0, top: 0, advance, bits: vec![] });
        };
        let u = |v: i16| v as f32 / self.unit;
        let (x0, x1) = ((u(b.x_min) + 0.01).floor() as i32, (u(b.x_max) - 0.01).ceil() as i32);
        let (y0, y1) = ((u(b.y_min) + 0.01).floor() as i32, (u(b.y_max) - 0.01).ceil() as i32);
        let (w, h) = ((x1 - x0).clamp(0, 64) as usize, (y1 - y0).clamp(0, 64) as usize);
        let mut bits = Vec::with_capacity(w * h);
        for row in 0..h {
            for col in 0..w {
                let (x, y) = ((x0 + col as i32) as f32, (y1 - 1 - row as i32) as f32);
                let hit = |i: usize| o.inside(x + (i % 4) as f32 / 4.0 + 0.125, y + (i / 4) as f32 / 4.0 + 0.125);
                bits.push((0..16).filter(|i| hit(*i)).count() >= 7);
            }
        }
        // Rounded advances often let letters touch: leave a gap.
        Some(Bitmap { w, h, left: x0, top: y1, advance: advance.max(x1 + 1), bits })
    }
}

impl Bitmap {
    /// In a column `advance` wide (numbers line up in the timecode).
    fn in_column(mut self, advance: i32) -> Self {
        self.left += (advance - self.advance) / 2;
        self.advance = advance;
        self
    }

    /// Every stroke a pixel wider, the pixel fonts' own way to be bold; gaps
    /// of one pixel (in an m) stay open.
    fn bold(self) -> Self {
        if self.w == 0 {
            return self;
        }
        let w = self.w + 1;
        let on = |x: usize, y: usize| x < self.w && self.bits[y * self.w + x];
        let bits = (0..w * self.h)
            .map(|i| on(i % w, i / w) || (i % w > 0 && on(i % w - 1, i / w) && !on(i % w + 1, i / w)))
            .collect();
        Self { w, bits, advance: self.advance + 1, ..self }
    }
}

/// `c` as the look sets it: `size` in points only picks the face.
pub fn glyph(c: char, family: &FontFamily, size: f32) -> Option<Bitmap> {
    if c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{fe00}'..='\u{fe0f}') {
        return None;
    }
    let f = fonts();
    let large = size >= LARGE;
    let first = if large { &f.large } else { &f.text };
    let found = match first.get(&c).or_else(|| f.text.get(&c)) {
        Some(g) => g.clone(),
        None => f.fallback.iter().find_map(|s| s.glyph(c))?,
    };
    Some(match family {
        FontFamily::Monospace if c.is_ascii_digit() && !large => {
            let widest = ('0'..='9').filter_map(|d| f.text.get(&d)).map(|g| g.advance).max().unwrap_or(5);
            found.in_column(widest)
        }
        // Dots a pixel apart would run into a line.
        FontFamily::Name(n) if n.contains("bold") && c != '…' => found.bold(),
        _ => found,
    })
}

/// Answers egui for every character, before any font.
pub fn rasterizer() -> GlyphRasterizer {
    let draw = |q: &GlyphRasterizerRequest<'_>| {
        let k = SCALE.load(Ordering::Relaxed) as usize;
        // Points: the size asked for, in physical pixels, over the look's scale.
        let points = q.font_size_px / (k as f32 / super::CELL);
        let g = glyph(q.cluster.chars().next()?, q.family, points)?;
        let (w, h) = ((g.w * k).max(k), (g.h * k).max(k));
        let ink = |i: usize| {
            let (x, y) = (i % w / k, i / w / k);
            g.bits.get(y * g.w + x).is_some_and(|b| *b && x < g.w)
        };
        let pixels = (0..w * h).map(|i| if ink(i) { Color32::WHITE } else { Color32::TRANSPARENT }).collect();
        Some(RasterizedGlyph {
            bitmap: GlyphBitmap {
                image: ColorImage::new([w, h], pixels),
                offset_px: Vec2::new((g.left * k as i32) as f32, (-g.top * k as i32) as f32),
                is_color: false,
            },
            advance_px: (g.advance * k as i32) as f32,
        })
    };
    GlyphRasterizer::new("void-cozy-pixel", draw).with_priority(FontPriority::Highest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn art(c: char, size: f32) -> String {
        let g = glyph(c, &FontFamily::Proportional, size).unwrap();
        let row = |r: &[bool]| r.iter().map(|b| if *b { '#' } else { '.' }).collect::<String>();
        g.bits.chunks(g.w).map(row).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn letters_are_the_fonts_own_pixels() {
        assert_eq!(art('A', 12.5), ".##.\n#..#\n#..#\n####\n#..#\n#..#\n#..#");
        assert_eq!(art('…', 12.5), "#.#.#");
        assert_eq!(glyph('H', &FontFamily::Proportional, 20.0).unwrap().h, 9);
        let bold = glyph('I', &FontFamily::Name("semibold".into()), 12.5).unwrap();
        assert_eq!(bold.w, glyph('I', &FontFamily::Proportional, 12.5).unwrap().w + 1);
    }

    /// Everything the interface says has a glyph, in every face.
    #[test]
    fn every_character_of_the_interface_has_a_glyph() {
        for c in (' '..='~').chain("…·×−–—’“”°≈✓éüñßØÅčłАЖяあ".chars()) {
            for family in [FontFamily::Proportional, FontFamily::Monospace, FontFamily::Name("semibold".into())] {
                let g = glyph(c, &family, 12.5);
                // Scripts no bundled font has fall through to egui.
                assert!(g.is_some() || c == 'あ', "{c:?}");
                assert!(g.is_none_or(|g| g.advance > 0), "{c:?}");
            }
        }
    }

    #[test]
    fn digits_line_up() {
        let w: Vec<i32> = ('0'..='9').map(|c| glyph(c, &FontFamily::Monospace, 12.0).unwrap().advance).collect();
        assert!(w.iter().all(|a| *a == w[0]), "{w:?}");
    }
}

//! The look's icons: small coloured drawings (`assets/pixel/icons.txt`), one
//! letter per art pixel, each with its own outline.
//!
//! There are two drawings, never a rescaled one: up to 16 x 16 for bars, and
//! up to 10 x 10 (`Name.s`) for lists, fields and small buttons. Only a large
//! empty space shows the big one at twice its size.

use super::palette::cabin;
use crate::icons::Icon;
use egui::{Color32, ColorImage, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Width and height of the two drawings, art pixels.
pub const LARGE: usize = 16;
pub const SMALL: usize = 10;

type Art = Vec<Vec<Color32>>;

/// The colour of a letter in the file.
fn colour(letter: u8) -> Color32 {
    match letter {
        b'k' => cabin::OUTLINE,
        b'w' => cabin::CREAM,
        b'v' => cabin::CREAM_SHADE,
        b'y' => cabin::AMBER,
        b'Y' => cabin::AMBER_DEEP,
        b'r' => cabin::EMBER,
        b'R' => cabin::EMBER_DEEP,
        b'g' => cabin::LEAF,
        b'G' => cabin::LEAF_DEEP,
        b'b' => cabin::SKY,
        b'B' => cabin::SKY_DEEP,
        b'n' => cabin::WOOD_LIGHT,
        b'N' => cabin::WOOD,
        b's' => cabin::STEEL,
        b'S' => cabin::STEEL_DEEP,
        _ => Color32::TRANSPARENT,
    }
}

/// Every drawing by its name in [`Icon`], `.s` for the small one, outlined.
fn all() -> &'static HashMap<String, Art> {
    static ALL: OnceLock<HashMap<String, Art>> = OnceLock::new();
    ALL.get_or_init(|| parse(include_str!("../../../assets/pixel/icons.txt")))
}

fn parse(text: &str) -> HashMap<String, Art> {
    let mut out = HashMap::new();
    for block in text.split("\n\n").skip(1) {
        let mut lines = block.lines();
        let Some(name) = lines.next().and_then(|l| l.split(' ').next()) else { continue };
        let rows: Vec<&[u8]> = lines.map(str::as_bytes).collect();
        let side = if name.ends_with(".s") { SMALL } else { LARGE };
        // Centred: most leave a cell on each side for the outline.
        let margin = (side - rows.len().min(side)) / 2;
        let at = |x: usize, y: usize| {
            let c = rows.get(y.wrapping_sub(margin)).and_then(|r| r.get(x.wrapping_sub(margin)));
            c.copied().unwrap_or(b'.')
        };
        let inked = |x: usize, y: usize| !matches!(at(x, y), b'.' | b'k');
        let outlined = |x: usize, y: usize| {
            at(x, y) == b'.'
                && (inked(x.wrapping_sub(1), y) || inked(x + 1, y) || inked(x, y.wrapping_sub(1)) || inked(x, y + 1))
        };
        let cell = |x, y| if outlined(x, y) { cabin::OUTLINE } else { colour(at(x, y)) };
        out.insert(name.to_owned(), (0..side).map(|y| (0..side).map(|x| cell(x, y)).collect()).collect());
    }
    out
}

/// What a disabled icon looks like: its shape, hardly its colours.
fn dim(c: Color32) -> Color32 {
    if c.a() == 0 {
        return c;
    }
    let grey = ((c.r() as u32 * 3 + c.g() as u32 * 6 + c.b() as u32) / 10) as u8;
    crate::theme::mix(Color32::from_rgb(grey, grey, (grey as f32 * 0.8) as u8), cabin::MOSS_LIGHT, 0.55)
}

/// One column per icon; from the top the large drawings, the small ones, and both dimmed.
fn texture(ctx: &egui::Context) -> TextureHandle {
    let id = egui::Id::unique("void-pixel-icons");
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return t;
    }
    let mut image = ColorImage::filled([LARGE * Icon::ALL.len(), 4 * LARGE], Color32::TRANSPARENT);
    for (i, icon) in Icon::ALL.iter().enumerate() {
        for (row, name) in [format!("{icon:?}"), format!("{icon:?}.s")].iter().enumerate() {
            let Some(art) = all().get(name) else { continue };
            for (y, line) in art.iter().enumerate() {
                for (x, c) in line.iter().enumerate() {
                    image[(i * LARGE + x, row * LARGE + y)] = *c;
                    image[(i * LARGE + x, (row + 2) * LARGE + y)] = dim(*c);
                }
            }
        }
    }
    let t = ctx.load_texture("void-pixel-icons", image, TextureOptions::NEAREST);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

/// The icons' texture, once one was drawn.
pub fn texture_id(ctx: &egui::Context) -> Option<egui::TextureId> {
    ctx.data(|d| d.get_temp::<TextureHandle>(egui::Id::unique("void-pixel-icons"))).map(|t| t.id())
}

/// Draw `icon` centred on `center`, in the drawing that suits `size` points.
/// It keeps its own colours: `ink` only says how strong it is, and whether
/// it is disabled. The end of the frame puts it on the grid (`Pass::entry`).
pub fn paint(painter: &Painter, center: Pos2, size: f32, icon: Icon, ink: Color32) {
    let cell = super::grid(painter.ctx()).cell;
    let small = size <= crate::design::tokens::icon::SM && all().contains_key(&format!("{icon:?}.s"));
    let side = if small { SMALL } else { LARGE };
    let times = if size >= 2.0 * LARGE as f32 * cell { 2.0 } else { 1.0 };
    let rect = Rect::from_center_size(center, Vec2::splat(side as f32 * cell * times));
    if !painter.clip_rect().intersects(rect) || ink.a() == 0 {
        return;
    }
    let column = Icon::ALL.iter().position(|o| *o == icon).unwrap_or(0);
    let solid = ink.to_opaque();
    let off = super::palette::PIXEL_DISABLED;
    let disabled =
        [(solid.r(), off.r()), (solid.g(), off.g()), (solid.b(), off.b())].iter().all(|(a, b)| a.abs_diff(*b) < 6);
    let row = small as usize + 2 * disabled as usize;
    let n = Vec2::new((LARGE * Icon::ALL.len()) as f32, 4.0 * LARGE as f32);
    let min = Vec2::new((column * LARGE) as f32, (row * LARGE) as f32);
    let uv = Rect::from_min_max((min / n).to_pos2(), ((min + Vec2::splat(side as f32)) / n).to_pos2());
    let tint = Color32::from_white_alpha(ink.a());
    painter.image(texture(painter.ctx()).id(), rect, uv, tint);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_a_drawing() {
        for icon in Icon::ALL {
            let art = all().get(&format!("{icon:?}")).unwrap_or_else(|| panic!("{icon:?}"));
            let ink = art.iter().flatten().filter(|c| c.a() > 0).count();
            assert!(ink >= 30, "{icon:?} draws almost nothing");
        }
        for name in all().keys() {
            let plain = name.trim_end_matches(".s");
            assert!(Icon::ALL.iter().any(|i| format!("{i:?}") == plain), "{name} is no icon");
        }
    }

    /// The file is well formed, in the look's own few colours.
    #[test]
    fn drawings_are_square_and_use_the_palette() {
        for block in include_str!("../../../assets/pixel/icons.txt").split("\n\n").skip(1) {
            let (head, rows) = block.split_once('\n').unwrap();
            let rows: Vec<&str> = rows.lines().collect();
            assert!(rows.iter().all(|r| r.len() == rows.len()), "{head}");
            assert!(rows.len() <= if head.contains(".s ") { SMALL } else { LARGE }, "{head}");
            assert!(rows.iter().flat_map(|r| r.bytes()).all(|c| c == b'.' || colour(c).a() == 255), "{head}");
        }
    }
}

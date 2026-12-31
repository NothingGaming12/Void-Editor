//! The look's icons: small drawings (`assets/pixel/icons.txt`), one letter
//! per art pixel, each drawn twice, 8 x 8 and 10 x 10.
//!
//! An icon takes the drawing nearest to the size it has on screen in the
//! default look, and is never rescaled. Only a large empty space shows the
//! bigger one at a whole multiple.
//!
//! The body of an icon takes the ink it is asked for, like any icon; its
//! coloured parts take the theme's colours ([`super::skin::Skin::tones`]).

use crate::icons::Icon;
use egui::{Color32, ColorImage, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Width and height of the two drawings, art pixels.
pub const SMALL: usize = 8;
pub const LARGE: usize = 10;
const SIZES: [usize; 2] = [SMALL, LARGE];

/// The letters of the file: the body, then the tones in the order of `Skin::tones`.
const LETTERS: &[u8; 6] = b"#agrby";

/// Rows of letters.
type Art = Vec<&'static [u8]>;

thread_local!(static PLAIN_PPP: Cell<f32> = const { Cell::new(1.0) });

/// Physical pixels per point in the default look, on this display.
pub(super) fn set_plain_ppp(ppp: f32) {
    PLAIN_PPP.set(ppp);
}

/// Every drawing by name and size.
fn all() -> &'static HashMap<(String, usize), Art> {
    static ALL: OnceLock<HashMap<(String, usize), Art>> = OnceLock::new();
    ALL.get_or_init(|| {
        let blocks = include_str!("../../../assets/pixel/icons.txt").split("\n\n").skip(1);
        blocks
            .filter_map(|b| {
                let (head, rows) = b.split_once('\n')?;
                let (name, size) = head.split_once(' ')?;
                Some(((name.to_owned(), size.parse().ok()?), rows.lines().map(str::as_bytes).collect()))
            })
            .collect()
    })
}

fn drawing(icon: Icon, side: usize) -> Option<&'static Art> {
    all().get(&(format!("{icon:?}"), side))
}

/// For each icon and size, which letters it uses (a bit each).
fn used(column: usize, size: usize) -> u8 {
    static USED: OnceLock<Vec<[u8; 2]>> = OnceLock::new();
    USED.get_or_init(|| {
        let of = |icon: &Icon, side: usize| {
            let letters = drawing(*icon, side).into_iter().flat_map(|a| a.iter().flat_map(|r| r.iter()));
            letters.fold(0, |bits, c| bits | LETTERS.iter().position(|l| l == c).map_or(0, |i| 1 << i))
        };
        Icon::ALL.iter().map(|i| SIZES.map(|s| of(i, s))).collect()
    })[column][size]
}

/// One column per icon; one row per size and letter, in white.
fn texture(ctx: &egui::Context) -> TextureHandle {
    let id = egui::Id::unique("void-pixel-icons");
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return t;
    }
    let mut image = ColorImage::filled([LARGE * Icon::ALL.len(), 2 * LETTERS.len() * LARGE], Color32::TRANSPARENT);
    for (i, icon) in Icon::ALL.iter().enumerate() {
        for (s, side) in SIZES.into_iter().enumerate() {
            let Some(art) = drawing(*icon, side) else { continue };
            for (y, line) in art.iter().enumerate() {
                for (x, c) in line.iter().enumerate() {
                    if let Some(l) = LETTERS.iter().position(|l| l == c) {
                        image[(i * LARGE + x, (s * LETTERS.len() + l) * LARGE + y)] = crate::theme::NO_TINT;
                    }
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

/// Which drawing, and at how many times its size, stands for an icon that is
/// `wide` art pixels wide in the default look.
fn pick(wide: f32) -> (usize, f32) {
    match wide {
        w if w < 8.9 => (0, 1.0),
        w => (1, (w / LARGE as f32 + 0.25).floor().max(1.0)),
    }
}

/// Draw `icon` centred on `center`, as large as an icon of `size` points is
/// in the default look. In a plain ink its coloured parts show; an ink with
/// a meaning of its own (the accent, danger, disabled) colours all of it.
/// The end of the frame puts it on the grid (`Pass::entry`).
pub fn paint(painter: &Painter, center: Pos2, size: f32, icon: Icon, ink: Color32) {
    let ctx = painter.ctx();
    let cell = super::grid(ctx).cell;
    let (s, times) = pick(size * PLAIN_PPP.get() / (cell * ctx.pixels_per_point()));
    let side = SIZES[s] as f32;
    let rect = Rect::from_center_size(center, Vec2::splat(side * cell * times));
    if !painter.clip_rect().intersects(rect) || ink.a() == 0 {
        return;
    }
    let column = Icon::ALL.iter().position(|o| *o == icon).unwrap_or(0);
    let k = super::skin::skin();
    let toned = is_plain(ink, &k);
    let texture = texture(ctx).id();
    let n = Vec2::new((LARGE * Icon::ALL.len()) as f32, (2 * LETTERS.len() * LARGE) as f32);
    let bits = used(column, s);
    for l in (0..LETTERS.len()).filter(|l| bits & (1 << l) != 0) {
        let min = Vec2::new((column * LARGE) as f32, ((s * LETTERS.len() + l) * LARGE) as f32);
        let uv = Rect::from_min_max((min / n).to_pos2(), ((min + Vec2::splat(side)) / n).to_pos2());
        let colour = match l {
            0 => ink,
            _ if !toned => ink,
            l => k.tones[l - 1].gamma_multiply(ink.a() as f32 / 255.0),
        };
        painter.image(texture, rect, uv, colour);
    }
}

/// Whether `ink` is the text's colour or a dimmer shade of it, not a colour that says something.
fn is_plain(ink: Color32, k: &super::skin::Skin) -> bool {
    let [r, g, b, _] = ink.to_srgba_unmultiplied();
    let near = |c: Color32, d: u8| r.abs_diff(c.r()) <= d && g.abs_diff(c.g()) <= d && b.abs_diff(c.b()) <= d;
    !near(k.disabled, 5) && k.plain_inks.iter().any(|c| near(*c, 6)) || {
        // Half way between two of them (fading in under the pointer).
        let [a, c] = [k.plain_inks[0], k.plain_inks[1]];
        let between = |v: u8, x: u8, y: u8| v >= x.min(y).saturating_sub(4) && v <= x.max(y).saturating_add(4);
        between(r, a.r(), c.r()) && between(g, a.g(), c.g()) && between(b, a.b(), c.b())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every icon is drawn at both sizes, whole and in the file's letters only.
    #[test]
    fn every_icon_has_both_drawings() {
        for icon in Icon::ALL {
            for side in SIZES {
                let name = format!("{icon:?}");
                let art = drawing(*icon, side).unwrap_or_else(|| panic!("{name} {side}"));
                assert!(art.len() == side && art.iter().all(|r| r.len() == side), "{name} {side}");
                let ink = art.iter().flat_map(|r| r.iter()).filter(|c| **c != b'.').count();
                assert!(ink >= 6, "{name} {side} draws almost nothing");
                assert!(art.iter().flat_map(|r| r.iter()).all(|c| *c == b'.' || LETTERS.contains(c)), "{name} {side}");
            }
        }
        assert_eq!(all().len(), 2 * Icon::ALL.len(), "a drawing without an icon");
    }

    /// As large on screen as the default look's icons, to a cell; never a fraction of a drawing.
    #[test]
    fn icons_are_as_large_as_the_default_looks() {
        use crate::design::tokens::icon::{LG, MD, SM};
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let cell = super::super::scale_for(scale) as f32;
            for size in [SM, MD, LG] {
                let want = size * scale;
                let (s, times) = pick(want / cell);
                let px = SIZES[s] as f32 * times * cell;
                assert!((px - want).abs() <= 1.5 * cell, "{size} pt at {scale}: {px} px, not {want}");
                assert_eq!(times, 1.0);
            }
        }
    }
}

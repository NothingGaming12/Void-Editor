//! The look's icons: 12 x 12 bitmaps (`assets/pixel/icons.txt`), one texel
//! per art pixel, drawn with nearest sampling on the grid.

use crate::icons::Icon;
use egui::{Color32, ColorImage, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Width and height, art pixels.
pub const SIZE: usize = 12;
type Art = [[bool; SIZE]; SIZE];

/// Every icon by its name in [`Icon`].
fn all() -> &'static HashMap<String, Art> {
    static ALL: OnceLock<HashMap<String, Art>> = OnceLock::new();
    ALL.get_or_init(|| parse(include_str!("../../../assets/pixel/icons.txt")))
}

fn parse(text: &str) -> HashMap<String, Art> {
    let mut out = HashMap::new();
    let mut lines = text.lines().filter(|l| !l.is_empty() && !l.starts_with("# "));
    while let Some(head) = lines.next() {
        let mut art: Art = Default::default();
        for row in &mut art {
            for (cell, c) in row.iter_mut().zip(lines.next().unwrap_or_default().bytes()) {
                *cell = c == b'#';
            }
        }
        out.insert(head.split(' ').next().unwrap_or_default().to_owned(), art);
    }
    out
}

fn texture(ctx: &egui::Context) -> TextureHandle {
    let id = egui::Id::unique("void-pixel-icons");
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return t;
    }
    let mut image = ColorImage::filled([SIZE * Icon::ALL.len(), SIZE], Color32::TRANSPARENT);
    for (i, icon) in Icon::ALL.iter().enumerate() {
        let Some(art) = all().get(&format!("{icon:?}")) else { continue };
        for (y, row) in art.iter().enumerate() {
            for (x, on) in row.iter().enumerate() {
                if *on {
                    image[(i * SIZE + x, y)] = Color32::WHITE;
                }
            }
        }
    }
    let t = ctx.load_texture("void-pixel-icons", image, TextureOptions::NEAREST);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

/// Draw `icon` centred on `center`, at the look's one size.
pub fn paint(painter: &Painter, center: Pos2, icon: Icon, color: Color32) {
    let grid = super::grid(painter.ctx());
    let side = SIZE as f32 * grid.cell;
    let min = center - Vec2::splat(side / 2.0);
    let rect = Rect::from_min_size(Pos2::new(grid.snap(min.x), grid.snap(min.y)), Vec2::splat(side));
    if !painter.clip_rect().intersects(rect) {
        return;
    }
    let i = Icon::ALL.iter().position(|o| *o == icon).unwrap_or(0) as f32;
    let n = Icon::ALL.len() as f32;
    let uv = Rect::from_min_max(Pos2::new(i / n, 0.0), Pos2::new((i + 1.0) / n, 1.0));
    painter.image(texture(painter.ctx()).id(), rect, uv, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_a_drawing() {
        for icon in Icon::ALL {
            let art = all().get(&format!("{icon:?}")).unwrap_or_else(|| panic!("{icon:?}"));
            let ink = art.iter().flatten().filter(|b| **b).count();
            assert!(ink >= 6, "{icon:?} draws almost nothing");
        }
        assert_eq!(all().len(), Icon::ALL.len(), "a drawing without an icon");
    }
}

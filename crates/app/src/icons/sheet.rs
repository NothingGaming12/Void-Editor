//! `void-editor --icon-sheet OUT.png [--sheet-zoom N]`: every icon at 14, 16
//! and 18 pt at 1x (top row of each cell) and 2x (bottom row), on the panel
//! colour in the secondary text colour, then a state strip (normal, hover,
//! pressed, disabled, selected) at 16 pt 1x, all enlarged `N` times (default
//! 4) with nearest-neighbour so single pixels can be judged. Built from the
//! same masks the app draws, blended like egui blends (gamma space).
//!
//! Icons are laid out row-major in [`Icon::ALL`] order, [`COLUMNS`] per row.

use super::{Icon, raster};
use crate::theme::Theme;
use egui::Color32;
use std::path::Path;

/// Icons per row of the sheet.
pub const COLUMNS: usize = 11;
const SIZES: [f32; 3] = [14.0, 16.0, 18.0];
const PAD: usize = 6;

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<Color32>,
}

impl Canvas {
    fn new(w: usize, h: usize, bg: Color32) -> Self {
        Self { w, h, px: vec![bg; w * h] }
    }

    /// Blend `mask` (top-left at `x`, `y`) in `ink`, like egui: premultiplied, in gamma space.
    fn draw(&mut self, mask: &raster::Mask, x: usize, y: usize, ink: Color32) {
        let s = mask.size as usize;
        for my in 0..s {
            for mx in 0..s {
                let (cx, cy) = (x + mx, y + my);
                if cx >= self.w || cy >= self.h {
                    continue;
                }
                let a = mask.alpha[my * s + mx] as f32 / 255.0;
                let dst = &mut self.px[cy * self.w + cx];
                let mix = |i: u8, d: u8| (i as f32 * a + d as f32 * (1.0 - a)).round() as u8;
                *dst = Color32::from_rgb(mix(ink.r(), dst.r()), mix(ink.g(), dst.g()), mix(ink.b(), dst.b()));
            }
        }
    }

    fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, c: Color32) {
        for yy in y..(y + h).min(self.h) {
            for xx in x..(x + w).min(self.w) {
                self.px[yy * self.w + xx] = c;
            }
        }
    }
}

/// Render the sheet and write it as a PNG.
pub fn write(theme: &Theme, out: &Path, zoom: usize) -> anyhow::Result<()> {
    let r = &theme.roles;
    let row1: usize = SIZES.iter().map(|s| *s as usize + PAD).sum();
    let row2: usize = SIZES.iter().map(|s| 2 * *s as usize + PAD).sum();
    let cell_w = row1.max(row2) + PAD;
    let cell_h = 18 + 36 + 3 * PAD;
    let rows = Icon::ALL.len().div_ceil(COLUMNS);
    let states_h = 22 + 2 * PAD;
    let (w, h) = (COLUMNS * cell_w + PAD, rows * cell_h + PAD + states_h);
    let mut c = Canvas::new(w, h, r.panel);
    for (i, &icon) in Icon::ALL.iter().enumerate() {
        let (cx, cy) = (PAD + (i % COLUMNS) * cell_w, PAD + (i / COLUMNS) * cell_h);
        let mut x = cx;
        for s in SIZES {
            let m = raster::rasterize(icon.svg(), s as u32).ok_or_else(|| anyhow::anyhow!("{icon:?}"))?;
            c.draw(&m, x, cy + (18 - s as usize) / 2, r.text_secondary);
            x += s as usize + PAD;
        }
        let mut x = cx;
        for s in SIZES {
            let m = raster::rasterize(icon.svg(), 2 * s as u32).ok_or_else(|| anyhow::anyhow!("{icon:?}"))?;
            c.draw(&m, x, cy + 18 + PAD + (36 - 2 * s as usize), r.text_secondary);
            x += 2 * s as usize + PAD;
        }
    }
    // States, as the tool bar draws them: normal, hover, pressed, disabled, selected, selected + hover.
    let y = rows * cell_h + PAD;
    let states: [(Option<Color32>, Color32); 6] = [
        (None, r.text_secondary),
        (Some(r.widget_hover), r.text),
        (Some(r.widget_active), r.text),
        (None, r.text_disabled),
        (Some(theme.accent_fill()), r.accent),
        (Some(theme.accent_fill()), r.accent_hover),
    ];
    let mut x = PAD;
    for icon in [Icon::Split, Icon::Snap, Icon::Play] {
        for (fill, ink) in states {
            if let Some(f) = fill {
                c.fill(x, y + PAD, 22, 22, f);
            }
            let m = raster::rasterize(icon.svg(), 16).ok_or_else(|| anyhow::anyhow!("{icon:?}"))?;
            c.draw(&m, x + 3, y + PAD + 3, ink);
            x += 22 + 4;
        }
        x += PAD * 2;
    }
    // Enlarge with nearest-neighbour and write.
    let zoom = zoom.max(1);
    let mut pixmap = resvg::tiny_skia::Pixmap::new((w * zoom) as u32, (h * zoom) as u32)
        .ok_or_else(|| anyhow::anyhow!("sheet too large"))?;
    let data = pixmap.data_mut();
    for y in 0..h * zoom {
        for x in 0..w * zoom {
            let p = c.px[(y / zoom) * w + x / zoom];
            let i = (y * w * zoom + x) * 4;
            data[i..i + 4].copy_from_slice(&[p.r(), p.g(), p.b(), 255]);
        }
    }
    pixmap.save_png(out)?;
    Ok(())
}

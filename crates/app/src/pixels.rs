//! Pixel-grid helpers: egui works in points, the screen in physical pixels
//! (`pixels_per_point`, fractional on scaled monitors). Shapes whose edges
//! fall between pixels are anti-aliased across two of them and look soft, so
//! small UI marks (icons, handles) are snapped to whole physical pixels here.

use egui::{Pos2, Rect, Vec2};

/// `v` (points) rounded to the nearest whole physical pixel.
pub fn round(v: f32, ppp: f32) -> f32 {
    (v * ppp).round() / ppp
}

/// `rect` with every edge on a physical pixel boundary, keeping its size
/// (rounded to whole pixels, at least one) and its centre as close as possible.
pub fn snap_rect(rect: Rect, ppp: f32) -> Rect {
    let size = Vec2::new(((rect.width() * ppp).round().max(1.0)) / ppp, ((rect.height() * ppp).round().max(1.0)) / ppp);
    let min = rect.center() - size / 2.0;
    Rect::from_min_size(Pos2::new(round(min.x, ppp), round(min.y, ppp)), size)
}

/// A square of `size` points centred on `center`, on whole physical pixels.
pub fn square(center: Pos2, size: f32, ppp: f32) -> Rect {
    snap_rect(Rect::from_center_size(center, Vec2::splat(size)), ppp)
}

/// Snap the centre line of a stroke `width_px` physical pixels wide so both
/// its edges land on pixel boundaries: odd widths sit on pixel centres, even
/// widths on pixel edges. `v` and the result are in points.
pub fn stroke_center(v: f32, width_px: f32, ppp: f32) -> f32 {
    let half = width_px / 2.0;
    (((v * ppp) - half).round() + half) / ppp
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_grid(v: f32, ppp: f32) -> bool {
        ((v * ppp) - (v * ppp).round()).abs() < 1e-3
    }

    #[test]
    fn rects_land_on_physical_pixels_at_any_scale() {
        for ppp in [1.0, 1.25, 1.5, 2.0] {
            for x in [10.0, 10.3, 10.5, 10.77] {
                let r = snap_rect(Rect::from_min_size(Pos2::new(x, x * 2.0), Vec2::new(14.08, 13.6)), ppp);
                for v in [r.left(), r.right(), r.top(), r.bottom()] {
                    assert!(on_grid(v, ppp), "ppp {ppp} x {x}: {r:?}");
                }
                assert!((r.center().x - (x + 7.04)).abs() <= 0.5 / ppp + 1e-3);
            }
        }
    }

    #[test]
    fn stroke_edges_land_on_pixel_boundaries() {
        for ppp in [1.0, 1.25, 1.5] {
            for w in [1.0, 2.0, 3.0] {
                for v in [3.0, 3.2, 3.5, 3.9] {
                    let c = stroke_center(v, w, ppp);
                    assert!(on_grid(c - w / 2.0 / ppp, ppp), "ppp {ppp} w {w} v {v}: {c}");
                    assert!((c - v).abs() <= 0.5 / ppp + 1e-3);
                }
            }
        }
    }
}

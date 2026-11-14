//! Small vector icons drawn with the painter (no icon font: every glyph is
//! guaranteed to render, unlike emoji/symbol code points the bundled fonts
//! may lack). One style for the whole set: a unit square, one stroke width,
//! one colour, round joins from the tessellator.

use egui::{Color32, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2};

// An icon set: some glyphs are only drawn by the icon gallery test until a button uses them.
#[allow(dead_code)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Icon {
    // Transport
    Play,
    Pause,
    StepBack,
    StepForward,
    PrevEdit,
    NextEdit,
    // Timeline tools
    Split,
    RippleDelete,
    Trash,
    Zoom,
    Blur,
    Shake,
    Transition,
    Text,
    Shape,
    Speech,
    Captions,
    Bleep,
    /// Remove silence: a waveform with a gap cut out.
    Silence,
    // Toggles
    Snap,
    Guides,
    /// Audio (a speaker).
    Audio,
    Proxy,
    // General
    Import,
    Export,
    Folder,
    Plus,
    Close,
    ChevronDown,
    Undo,
    Redo,
    Reset,
    Eyedropper,
    Warning,
    Check,
    Keyboard,
    Video,
    Image,
    Fit,
}

/// Every icon (tests, and a quick way to eyeball the set).
#[cfg(test)]
pub const ALL: &[Icon] = &[
    Icon::Play,
    Icon::Pause,
    Icon::StepBack,
    Icon::StepForward,
    Icon::PrevEdit,
    Icon::NextEdit,
    Icon::Split,
    Icon::RippleDelete,
    Icon::Trash,
    Icon::Zoom,
    Icon::Blur,
    Icon::Shake,
    Icon::Transition,
    Icon::Text,
    Icon::Shape,
    Icon::Speech,
    Icon::Captions,
    Icon::Bleep,
    Icon::Silence,
    Icon::Snap,
    Icon::Guides,
    Icon::Audio,
    Icon::Proxy,
    Icon::Import,
    Icon::Export,
    Icon::Folder,
    Icon::Plus,
    Icon::Close,
    Icon::ChevronDown,
    Icon::Undo,
    Icon::Redo,
    Icon::Reset,
    Icon::Eyedropper,
    Icon::Warning,
    Icon::Check,
    Icon::Keyboard,
    Icon::Video,
    Icon::Image,
    Icon::Fit,
];

/// Draw `icon` filling `rect` (square-ish) in `color`.
///
/// Drawn on the physical pixel grid so icons are crisp at any
/// `pixels_per_point`: the square is snapped to whole pixels, the stroke is a
/// whole number of pixels wide, straight lines sit where both their edges fall
/// on pixel boundaries and filled shapes have their corners on pixel corners.
/// Without this a 1.4 px stroke at a fractional position covered two or three
/// pixels at partial strength and every icon looked soft.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let ppp = painter.pixels_per_point();
    let size = rect.width().min(rect.height());
    let r = crate::pixels::snap_rect(Rect::from_center_size(rect.center(), Vec2::splat(size)), ppp);
    let s = r.width();
    let w_px = stroke_width_px(s, ppp);
    let stroke = Stroke::new(w_px / ppp, color);
    // Unit-square point, unsnapped (curves) and snapped for a stroke (straight lines) or a fill.
    let raw = |x: f32, y: f32| Pos2::new(r.left() + x * s, r.top() + y * s);
    let on_stroke = |x: f32, y: f32| {
        let q = raw(x, y);
        Pos2::new(crate::pixels::stroke_center(q.x, w_px, ppp), crate::pixels::stroke_center(q.y, w_px, ppp))
    };
    let on_grid = |x: f32, y: f32| {
        let q = raw(x, y);
        Pos2::new(crate::pixels::round(q.x, ppp), crate::pixels::round(q.y, ppp))
    };
    // A smooth polyline (not snapped point by point, which would make it jagged).
    let curve = |pts: &[(f32, f32)]| {
        painter.add(Shape::line(pts.iter().map(|&(x, y)| raw(x, y)).collect(), stroke));
    };
    let line = |pts: &[(f32, f32)]| {
        painter.add(Shape::line(pts.iter().map(|&(x, y)| on_stroke(x, y)).collect(), stroke));
    };
    let closed = |pts: &[(f32, f32)]| {
        painter.add(Shape::closed_line(pts.iter().map(|&(x, y)| on_stroke(x, y)).collect(), stroke));
    };
    let fill = |pts: &[(f32, f32)]| {
        painter.add(Shape::convex_polygon(pts.iter().map(|&(x, y)| on_grid(x, y)).collect(), color, Stroke::NONE));
    };
    // Radius in whole pixels, so a ring's outermost rows and columns are crisp too.
    let px_radius = |radius: f32| ((radius * s * ppp).round().max(1.0)) / ppp;
    // An arc of a circle at (cx, cy), angles in turns (0 = right, 0.25 = down).
    let arc = |cx: f32, cy: f32, radius: f32, from: f32, to: f32| {
        let c = on_stroke(cx, cy);
        let rad = px_radius(radius);
        let n = 16;
        let pts = (0..=n)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / n as f32) * std::f32::consts::TAU;
                Pos2::new(c.x + rad * a.cos(), c.y + rad * a.sin())
            })
            .collect();
        painter.add(Shape::line(pts, stroke));
    };
    let ring = |cx: f32, cy: f32, radius: f32| painter.circle_stroke(on_stroke(cx, cy), px_radius(radius), stroke);
    let dot = |cx: f32, cy: f32, radius: f32| painter.circle_filled(raw(cx, cy), radius * s, color);
    match icon {
        Icon::Play => fill(&[(0.26, 0.14), (0.84, 0.5), (0.26, 0.86)]),
        Icon::Pause => {
            fill(&[(0.22, 0.16), (0.42, 0.16), (0.42, 0.84), (0.22, 0.84)]);
            fill(&[(0.58, 0.16), (0.78, 0.16), (0.78, 0.84), (0.58, 0.84)]);
        }
        Icon::StepBack => {
            line(&[(0.22, 0.2), (0.22, 0.8)]);
            fill(&[(0.8, 0.2), (0.34, 0.5), (0.8, 0.8)]);
        }
        Icon::StepForward => {
            line(&[(0.78, 0.2), (0.78, 0.8)]);
            fill(&[(0.2, 0.2), (0.66, 0.5), (0.2, 0.8)]);
        }
        Icon::PrevEdit => {
            line(&[(0.48, 0.22), (0.2, 0.5), (0.48, 0.78)]);
            line(&[(0.8, 0.22), (0.52, 0.5), (0.8, 0.78)]);
        }
        Icon::NextEdit => {
            line(&[(0.2, 0.22), (0.48, 0.5), (0.2, 0.78)]);
            line(&[(0.52, 0.22), (0.8, 0.5), (0.52, 0.78)]);
        }
        Icon::Split => {
            // Scissors: two finger rings, two blades crossing.
            ring(0.24, 0.26, 0.12);
            ring(0.24, 0.74, 0.12);
            line(&[(0.34, 0.33), (0.86, 0.76)]);
            line(&[(0.34, 0.67), (0.86, 0.24)]);
        }
        Icon::RippleDelete => {
            // A bar, and an arrow closing the gap towards it.
            line(&[(0.16, 0.18), (0.16, 0.82)]);
            line(&[(0.3, 0.5), (0.86, 0.5)]);
            line(&[(0.5, 0.3), (0.3, 0.5), (0.5, 0.7)]);
        }
        Icon::Trash => {
            // Lid with a handle, a tapered can, two ribs.
            line(&[(0.15, 0.25), (0.85, 0.25)]);
            line(&[(0.4, 0.25), (0.42, 0.13), (0.58, 0.13), (0.6, 0.25)]);
            line(&[(0.24, 0.32), (0.3, 0.88), (0.7, 0.88), (0.76, 0.32)]);
            line(&[(0.43, 0.42), (0.44, 0.76)]);
            line(&[(0.57, 0.42), (0.56, 0.76)]);
        }
        Icon::Zoom => {
            ring(0.42, 0.42, 0.27);
            line(&[(0.62, 0.62), (0.86, 0.86)]);
            line(&[(0.3, 0.42), (0.54, 0.42)]);
            line(&[(0.42, 0.3), (0.42, 0.54)]);
        }
        Icon::Blur => {
            // A droplet.
            arc(0.5, 0.58, 0.27, -0.08, 0.58);
            line(&[(0.24, 0.5), (0.5, 0.12), (0.76, 0.5)]);
        }
        Icon::Shake => {
            // A frame with motion lines either side.
            closed(&[(0.3, 0.26), (0.7, 0.26), (0.7, 0.74), (0.3, 0.74)]);
            line(&[(0.16, 0.34), (0.16, 0.66)]);
            line(&[(0.84, 0.34), (0.84, 0.66)]);
        }
        Icon::Transition => {
            // Two frames meeting on a diagonal.
            closed(&[(0.14, 0.24), (0.86, 0.24), (0.86, 0.76), (0.14, 0.76)]);
            line(&[(0.36, 0.76), (0.64, 0.24)]);
        }
        Icon::Text => {
            line(&[(0.2, 0.3), (0.2, 0.18), (0.8, 0.18), (0.8, 0.3)]);
            line(&[(0.5, 0.18), (0.5, 0.84)]);
            line(&[(0.38, 0.84), (0.62, 0.84)]);
        }
        Icon::Shape => {
            // A box with an arrow pointing at it.
            closed(&[(0.14, 0.4), (0.62, 0.4), (0.62, 0.86), (0.14, 0.86)]);
            line(&[(0.5, 0.52), (0.86, 0.16)]);
            line(&[(0.6, 0.16), (0.86, 0.16), (0.86, 0.42)]);
        }
        Icon::Speech => {
            // A speech bubble with a tail.
            closed(&[(0.14, 0.18), (0.86, 0.18), (0.86, 0.66), (0.48, 0.66), (0.28, 0.86), (0.28, 0.66), (0.14, 0.66)]);
        }
        Icon::Captions => {
            // A frame with two caption lines at the bottom.
            closed(&[(0.12, 0.2), (0.88, 0.2), (0.88, 0.8), (0.12, 0.8)]);
            line(&[(0.26, 0.5), (0.56, 0.5)]);
            line(&[(0.26, 0.65), (0.74, 0.65)]);
        }
        Icon::Silence => {
            // Two bursts of waveform with a gap between them.
            line(&[(0.14, 0.38), (0.14, 0.62)]);
            line(&[(0.26, 0.24), (0.26, 0.76)]);
            line(&[(0.38, 0.4), (0.38, 0.6)]);
            line(&[(0.62, 0.4), (0.62, 0.6)]);
            line(&[(0.74, 0.24), (0.74, 0.76)]);
            line(&[(0.86, 0.38), (0.86, 0.62)]);
        }
        Icon::Bleep => {
            // One period of a sine wave.
            let pts: Vec<(f32, f32)> = (0..=16)
                .map(|i| {
                    let x = i as f32 / 16.0;
                    (0.12 + 0.76 * x, 0.5 - 0.3 * (x * std::f32::consts::TAU).sin())
                })
                .collect();
            curve(&pts);
        }
        Icon::Guides => {
            // A frame with a centre cross and a corner: smart guides.
            closed(&[(0.14, 0.2), (0.86, 0.2), (0.86, 0.8), (0.14, 0.8)]);
            line(&[(0.5, 0.2), (0.5, 0.8)]);
            line(&[(0.14, 0.5), (0.86, 0.5)]);
        }
        Icon::Snap => {
            // A horseshoe magnet, poles up.
            arc(0.5, 0.52, 0.3, 0.0, 0.5);
            line(&[(0.2, 0.52), (0.2, 0.16)]);
            line(&[(0.8, 0.52), (0.8, 0.16)]);
            line(&[(0.1, 0.3), (0.3, 0.3)]);
            line(&[(0.7, 0.3), (0.9, 0.3)]);
        }
        Icon::Audio => {
            // Speaker body and two sound waves.
            fill(&[(0.12, 0.38), (0.3, 0.38), (0.5, 0.2), (0.5, 0.8), (0.3, 0.62), (0.12, 0.62)]);
            arc(0.5, 0.5, 0.18, -0.12, 0.12);
            arc(0.5, 0.5, 0.32, -0.12, 0.12);
        }
        Icon::Proxy => {
            // A small frame standing in for a large one.
            closed(&[(0.12, 0.16), (0.88, 0.16), (0.88, 0.7), (0.12, 0.7)]);
            fill(&[(0.3, 0.48), (0.7, 0.48), (0.7, 0.88), (0.3, 0.88)]);
        }
        Icon::Import => {
            line(&[(0.5, 0.12), (0.5, 0.6)]);
            line(&[(0.3, 0.42), (0.5, 0.62), (0.7, 0.42)]);
            line(&[(0.14, 0.62), (0.14, 0.86), (0.86, 0.86), (0.86, 0.62)]);
        }
        Icon::Export => {
            line(&[(0.5, 0.62), (0.5, 0.14)]);
            line(&[(0.3, 0.32), (0.5, 0.12), (0.7, 0.32)]);
            line(&[(0.14, 0.62), (0.14, 0.86), (0.86, 0.86), (0.86, 0.62)]);
        }
        Icon::Folder => {
            closed(&[(0.12, 0.22), (0.4, 0.22), (0.5, 0.34), (0.88, 0.34), (0.88, 0.8), (0.12, 0.8)]);
        }
        Icon::Plus => {
            line(&[(0.5, 0.18), (0.5, 0.82)]);
            line(&[(0.18, 0.5), (0.82, 0.5)]);
        }
        Icon::Close => {
            line(&[(0.22, 0.22), (0.78, 0.78)]);
            line(&[(0.78, 0.22), (0.22, 0.78)]);
        }
        Icon::ChevronDown => line(&[(0.24, 0.38), (0.5, 0.64), (0.76, 0.38)]),
        Icon::Undo => {
            arc(0.52, 0.56, 0.28, 0.6, 1.2);
            line(&[(0.16, 0.2), (0.22, 0.44), (0.46, 0.38)]);
        }
        Icon::Redo => {
            arc(0.48, 0.56, 0.28, 0.9, 0.3);
            line(&[(0.84, 0.2), (0.78, 0.44), (0.54, 0.38)]);
        }
        Icon::Reset => {
            // Most of a circle with an arrow head.
            arc(0.5, 0.52, 0.3, -0.2, 0.62);
            line(&[(0.5, 0.1), (0.68, 0.24), (0.52, 0.4)]);
        }
        Icon::Eyedropper => {
            line(&[(0.14, 0.86), (0.2, 0.66), (0.56, 0.3)]);
            line(&[(0.14, 0.86), (0.34, 0.8), (0.7, 0.44)]);
            line(&[(0.5, 0.24), (0.76, 0.5)]);
            dot(0.74, 0.26, 0.14);
        }
        Icon::Warning => {
            closed(&[(0.5, 0.14), (0.9, 0.84), (0.1, 0.84)]);
            line(&[(0.5, 0.4), (0.5, 0.6)]);
            dot(0.5, 0.72, 0.045);
        }
        Icon::Check => line(&[(0.18, 0.52), (0.4, 0.74), (0.82, 0.26)]),
        Icon::Keyboard => {
            closed(&[(0.08, 0.26), (0.92, 0.26), (0.92, 0.74), (0.08, 0.74)]);
            for x in [0.26, 0.42, 0.58, 0.74] {
                dot(x, 0.42, 0.04);
            }
            line(&[(0.3, 0.6), (0.7, 0.6)]);
        }
        Icon::Video => {
            // A frame with a play triangle.
            closed(&[(0.12, 0.2), (0.88, 0.2), (0.88, 0.8), (0.12, 0.8)]);
            fill(&[(0.42, 0.36), (0.66, 0.5), (0.42, 0.64)]);
        }
        Icon::Image => {
            closed(&[(0.12, 0.2), (0.88, 0.2), (0.88, 0.8), (0.12, 0.8)]);
            line(&[(0.16, 0.74), (0.4, 0.48), (0.56, 0.64), (0.68, 0.54), (0.84, 0.72)]);
            dot(0.68, 0.36, 0.05);
        }
        Icon::Fit => {
            // Arrows out to both sides between two bars.
            line(&[(0.12, 0.2), (0.12, 0.8)]);
            line(&[(0.88, 0.2), (0.88, 0.8)]);
            line(&[(0.26, 0.5), (0.74, 0.5)]);
            line(&[(0.38, 0.38), (0.26, 0.5), (0.38, 0.62)]);
            line(&[(0.62, 0.38), (0.74, 0.5), (0.62, 0.62)]);
        }
    }
}

/// Stroke width in whole physical pixels for an icon `size` points square:
/// about an eleventh of the icon (1 px for the 14 px toolbar icons at scale 1,
/// 2 px at 1.25x to 2x), never thinner than one pixel. 2 px at scale 1 was
/// compared on screenshots and filled in the small shapes (captions, trash).
pub fn stroke_width_px(size: f32, ppp: f32) -> f32 {
    (size * ppp / 11.0).round().max(1.0)
}

/// A small frameless icon button: highlights on hover, `hover` colours the icon then.
pub fn button(ui: &mut Ui, icon: Icon, size: f32, color: Color32, hover: Color32, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.painter().rect_filled(rect, crate::style::RADIUS, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    paint(ui.painter(), rect.shrink(size * 0.18), icon, if hovered { hover } else { color });
    resp.on_hover_text(tooltip)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shapes `paint` adds for `icon` at `rect` with `zoom` x scale.
    fn shapes(icon: Icon, rect: Rect, zoom: f32) -> (Vec<egui::epaint::ClippedShape>, f32) {
        let ctx = egui::Context::default();
        ctx.set_zoom_factor(zoom);
        let mut result = (vec![], 0.0);
        for _ in 0..2 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                let painter = ui.painter().clone();
                let layer = painter.layer_id();
                let before = ui.ctx().graphics(|g| g.get(layer).map_or(0, |l| l.all_entries().count()));
                paint(&painter, rect, icon, Color32::WHITE);
                let added = ui.ctx().graphics(|g| {
                    g.get(layer).map(|l| l.all_entries().skip(before).cloned().collect()).unwrap_or_default()
                });
                result = (added, painter.pixels_per_point());
            });
            out.textures_delta.clear();
        }
        result
    }

    fn px(v: f32, ppp: f32) -> f32 {
        v * ppp
    }

    fn whole(v: f32) -> bool {
        (v - v.round()).abs() < 0.01
    }

    /// At scale 1 and fractional scales, straight strokes are a whole number of
    /// pixels wide with both edges on pixel boundaries, and fills have their
    /// corners on pixel corners, wherever the button lands.
    #[test]
    fn icons_are_pixel_aligned_at_any_scale() {
        for zoom in [1.0, 1.25, 1.5] {
            for origin in [40.0, 40.3, 40.6] {
                let rect = Rect::from_min_size(Pos2::new(origin, origin + 0.45), Vec2::splat(14.0));
                // Plus: one vertical and one horizontal stroke.
                let (plus, ppp) = shapes(Icon::Plus, rect, zoom);
                assert!((ppp - zoom).abs() < 1e-4);
                assert_eq!(plus.len(), 2);
                for s in &plus {
                    let egui::Shape::Path(path) = &s.shape else { panic!("{:?}", s.shape) };
                    let w = px(path.stroke.width, ppp);
                    assert!(whole(w) && w >= 1.0, "zoom {zoom}: stroke {w} px");
                    let [a, b] = [path.points[0], path.points[1]];
                    let across = if (a.x - b.x).abs() < 1e-4 { a.x } else { a.y };
                    assert!(
                        whole(px(across, ppp) - w / 2.0),
                        "zoom {zoom} origin {origin}: edge at {}",
                        px(across, ppp) - w / 2.0
                    );
                }
                // Pause: two filled bars.
                let (pause, ppp) = shapes(Icon::Pause, rect, zoom);
                for s in &pause {
                    let egui::Shape::Path(path) = &s.shape else { panic!("{:?}", s.shape) };
                    for p in &path.points {
                        assert!(whole(px(p.x, ppp)) && whole(px(p.y, ppp)), "zoom {zoom}: fill corner {p:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn stroke_width_follows_icon_size_and_scale() {
        assert_eq!(stroke_width_px(14.0, 1.0), 1.0);
        assert_eq!(stroke_width_px(14.0, 1.25), 2.0);
        assert_eq!(stroke_width_px(14.0, 2.0), 3.0);
        assert_eq!(stroke_width_px(8.0, 1.0), 1.0);
        assert_eq!(stroke_width_px(1.0, 1.0), 1.0);
    }

    /// Every icon draws something, and stays inside its square (plus the stroke).
    #[test]
    fn every_icon_draws_inside_its_square() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            for &icon in ALL {
                let rect = Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::splat(16.0));
                let painter = ui.painter().clone();
                let layer = painter.layer_id();
                let before = ui.ctx().graphics(|g| g.get(layer).map_or(0, |l| l.all_entries().count()));
                paint(&painter, rect, icon, Color32::WHITE);
                let shapes: Vec<_> = ui.ctx().graphics(|g| {
                    g.get(layer).map(|l| l.all_entries().skip(before).cloned().collect()).unwrap_or_default()
                });
                assert!(!shapes.is_empty(), "{icon:?} draws nothing");
                for s in shapes {
                    let b = s.shape.visual_bounding_rect();
                    assert!(rect.expand(2.0).contains_rect(b), "{icon:?} leaves its square: {b:?}");
                }
            }
        });
        out.textures_delta.clear(); // no renderer in tests
    }
}

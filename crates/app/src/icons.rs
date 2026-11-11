//! Small vector icons drawn with the painter (no icon font: every glyph is
//! guaranteed to render, unlike emoji/symbol code points the bundled fonts
//! may lack). One style for the whole set: a unit square, one stroke width,
//! one colour, round joins from the tessellator.

use egui::{Color32, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2};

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
    Transition,
    Text,
    Speech,
    Captions,
    Bleep,
    // Toggles
    Snap,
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
    Icon::Transition,
    Icon::Text,
    Icon::Speech,
    Icon::Captions,
    Icon::Bleep,
    Icon::Snap,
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
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width().min(rect.height());
    let r = Rect::from_center_size(rect.center(), Vec2::splat(s));
    let p = |x: f32, y: f32| Pos2::new(r.left() + x * s, r.top() + y * s);
    let stroke = Stroke::new((s / 10.0).max(1.3), color);
    let line = |pts: &[(f32, f32)]| {
        painter.add(Shape::line(pts.iter().map(|&(x, y)| p(x, y)).collect(), stroke));
    };
    let closed = |pts: &[(f32, f32)]| {
        painter.add(Shape::closed_line(pts.iter().map(|&(x, y)| p(x, y)).collect(), stroke));
    };
    let fill = |pts: &[(f32, f32)]| {
        painter.add(Shape::convex_polygon(pts.iter().map(|&(x, y)| p(x, y)).collect(), color, Stroke::NONE));
    };
    // An arc of a circle at (cx, cy), angles in turns (0 = right, 0.25 = down).
    let arc = |cx: f32, cy: f32, radius: f32, from: f32, to: f32| {
        let n = 12;
        let pts = (0..=n)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / n as f32) * std::f32::consts::TAU;
                p(cx + radius * a.cos(), cy + radius * a.sin())
            })
            .collect();
        painter.add(Shape::line(pts, stroke));
    };
    let ring = |cx: f32, cy: f32, radius: f32| painter.circle_stroke(p(cx, cy), radius * s, stroke);
    let dot = |cx: f32, cy: f32, radius: f32| painter.circle_filled(p(cx, cy), radius * s, color);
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
        Icon::Bleep => {
            // One period of a sine wave.
            let pts: Vec<(f32, f32)> = (0..=16)
                .map(|i| {
                    let x = i as f32 / 16.0;
                    (0.12 + 0.76 * x, 0.5 - 0.3 * (x * std::f32::consts::TAU).sin())
                })
                .collect();
            line(&pts);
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

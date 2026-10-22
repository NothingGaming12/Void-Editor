//! Small vector icons drawn with the painter (no icon font: every glyph is
//! guaranteed to render, unlike emoji/symbol code points the bundled fonts
//! may lack).

use egui::{Color32, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Icon {
    Trash,
    /// Leave / close (a door with an arrow).
    Exit,
    /// Audio (a speaker).
    Audio,
}

/// Draw `icon` filling `rect` (square-ish) in `color`.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width().min(rect.height());
    let r = Rect::from_center_size(rect.center(), Vec2::splat(s));
    let p = |x: f32, y: f32| Pos2::new(r.left() + x * s, r.top() + y * s);
    let stroke = Stroke::new((s / 11.0).max(1.2), color);
    match icon {
        Icon::Trash => {
            // Lid with a handle, a tapered can, two ribs.
            painter.line_segment([p(0.15, 0.25), p(0.85, 0.25)], stroke);
            painter.line_segment([p(0.4, 0.25), p(0.42, 0.13)], stroke);
            painter.line_segment([p(0.42, 0.13), p(0.58, 0.13)], stroke);
            painter.line_segment([p(0.58, 0.13), p(0.6, 0.25)], stroke);
            painter.add(Shape::line(vec![p(0.24, 0.32), p(0.3, 0.88), p(0.7, 0.88), p(0.76, 0.32)], stroke));
            painter.line_segment([p(0.43, 0.42), p(0.44, 0.76)], stroke);
            painter.line_segment([p(0.57, 0.42), p(0.56, 0.76)], stroke);
        }
        Icon::Exit => {
            // Door frame open on the right, arrow pointing out to the left.
            painter.add(Shape::line(
                vec![p(0.55, 0.22), p(0.55, 0.12), p(0.88, 0.12), p(0.88, 0.88), p(0.55, 0.88), p(0.55, 0.78)],
                stroke,
            ));
            painter.line_segment([p(0.68, 0.5), p(0.14, 0.5)], stroke);
            painter.line_segment([p(0.14, 0.5), p(0.32, 0.32)], stroke);
            painter.line_segment([p(0.14, 0.5), p(0.32, 0.68)], stroke);
        }
        Icon::Audio => {
            // Speaker body and two sound waves.
            painter.add(Shape::convex_polygon(
                vec![p(0.12, 0.38), p(0.3, 0.38), p(0.5, 0.2), p(0.5, 0.8), p(0.3, 0.62), p(0.12, 0.62)],
                color,
                Stroke::NONE,
            ));
            let arc = |radius: f32| {
                let c = p(0.5, 0.5);
                (0..=8)
                    .map(|i| {
                        let a = -0.75 + 1.5 * i as f32 / 8.0;
                        Pos2::new(c.x + radius * s * a.cos(), c.y + radius * s * a.sin())
                    })
                    .collect::<Vec<_>>()
            };
            painter.add(Shape::line(arc(0.18), stroke));
            painter.add(Shape::line(arc(0.32), stroke));
        }
    }
}

/// A small frameless icon button: highlights on hover, `danger` colours it on hover.
pub fn button(ui: &mut Ui, icon: Icon, size: f32, color: Color32, hover: Color32, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.painter().rect_filled(rect, 3.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    paint(ui.painter(), rect.shrink(size * 0.15), icon, if hovered { hover } else { color });
    resp.on_hover_text(tooltip)
}

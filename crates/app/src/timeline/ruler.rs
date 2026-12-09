//! Drawing the ruler (ticks and time labels) and the markers on it.

use super::*;

impl TimelineView {
    pub(super) fn draw_ruler(&self, painter: &egui::Painter, theme: &Theme, ruler: Rect, project: &Project) {
        let r = &theme.roles;
        painter.rect_filled(ruler, 0.0, r.panel);
        let fps = project.frame_rate.as_f64();
        // Smallest "nice" major step at least 90 px apart.
        let frame = 1.0 / fps;
        let candidates = [
            frame,
            2.0 * frame,
            5.0 * frame,
            10.0 * frame,
            0.5,
            1.0,
            2.0,
            5.0,
            10.0,
            15.0,
            30.0,
            60.0,
            120.0,
            300.0,
            600.0,
            900.0,
            1800.0,
            3600.0,
        ];
        let major = candidates.iter().copied().find(|s| s * self.px_per_sec as f64 >= 90.0).unwrap_or(3600.0);
        let minor = major / if major * self.px_per_sec as f64 >= 200.0 { 10.0 } else { 5.0 };
        let start = (self.scroll / minor).floor() as i64;
        let end = ((self.scroll + (ruler.width() / self.px_per_sec) as f64) / minor).ceil() as i64;
        let per_major = (major / minor).round() as i64;
        for i in start..=end {
            let secs = i as f64 * minor;
            let x = ruler.left() + ((secs - self.scroll) * self.px_per_sec as f64) as f32;
            if x < ruler.left() {
                continue;
            }
            let is_major = i % per_major == 0;
            let (h, color) = if is_major { (10.0, r.tick_major) } else { (4.0, r.tick_minor) };
            painter.line_segment(
                [Pos2::new(x, ruler.bottom() - h), Pos2::new(x, ruler.bottom())],
                Stroke::new(1.0, color),
            );
            if is_major {
                painter.text(
                    Pos2::new(x + 4.0, ruler.top() + 3.0),
                    Align2::LEFT_TOP,
                    ruler_label(secs, major < 1.0, fps),
                    crate::style::mono(crate::style::TEXT_MICRO),
                    r.text_hint,
                );
            }
        }
        painter.line_segment([ruler.left_bottom(), ruler.right_bottom()], Stroke::new(1.0, r.border_subtle));
    }

    /// Markers: a mauve tick with a small flag at the bottom of the ruler, and
    /// the name (when there is one) after it, cut off where the next marker starts.
    pub(super) fn draw_markers(&self, painter: &egui::Painter, theme: &Theme, ruler: Rect, project: &Project) {
        let r = &theme.roles;
        let painter = painter.with_clip_rect(ruler);
        let x_of = |t: Time| ruler.left() + ((t.as_seconds() - self.scroll) * self.px_per_sec as f64) as f32;
        let font = crate::style::mono(crate::style::TEXT_MICRO);
        for (i, m) in project.markers.iter().enumerate() {
            let x = x_of(m.time);
            let next_x = project.markers.get(i + 1).map_or(f32::INFINITY, |n| x_of(n.time));
            if x > ruler.right() || next_x < ruler.left() {
                continue;
            }
            let (top, bottom) = (ruler.bottom() - 12.0, ruler.bottom());
            painter.line_segment([Pos2::new(x, top), Pos2::new(x, bottom)], Stroke::new(2.0, r.accent));
            let flag = vec![Pos2::new(x, top), Pos2::new(x + 6.0, top + 3.0), Pos2::new(x, top + 6.0)];
            painter.add(egui::Shape::convex_polygon(flag, r.accent, Stroke::NONE));
            if m.name.is_empty() {
                continue;
            }
            let room = next_x - x - 12.0;
            let mut name = m.name.clone();
            let mut galley = painter.layout_no_wrap(name.clone(), font.clone(), r.accent_hover);
            while galley.size().x > room && name.pop().is_some() {
                galley = painter.layout_no_wrap(name.clone(), font.clone(), r.accent_hover);
            }
            if name.is_empty() {
                continue;
            }
            let pos = Pos2::new(x + 9.0, top - 1.0);
            painter.rect_filled(Rect::from_min_size(pos, galley.size()).expand2(egui::vec2(2.0, 0.0)), 1.0, r.panel);
            painter.galley(pos, galley, r.accent_hover);
        }
    }
}

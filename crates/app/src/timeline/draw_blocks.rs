//! Drawing the boxes on the lanes: zoom, shake and blur blocks, transitions
//! and fades from / to black.

use super::*;

impl TimelineView {
    /// A fade box: the picture's opacity ramp drawn as a diagonal, and its
    /// name when there's room.
    pub(super) fn draw_edge_fade(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        lanes: Rect,
        rect: Rect,
        edge: Edge,
        selected: bool,
    ) {
        let r = &theme.roles;
        if rect.right() < lanes.left() || rect.left() > lanes.right() {
            return;
        }
        let radius = CornerRadius::same(3);
        let color = theme.clip_color(ClipKind::Transition);
        painter.rect_filled(rect, radius, crate::theme::mix(r.lanes, color, 0.55));
        // Opacity rises from the left at a fade in, falls to the right at a fade out.
        let (from, to, corner) = match edge {
            Edge::Start => (rect.left_bottom(), rect.right_top(), rect.right_bottom()),
            Edge::End => (rect.left_top(), rect.right_bottom(), rect.left_bottom()),
        };
        painter.add(egui::Shape::convex_polygon(
            vec![from, to, corner],
            crate::theme::with_alpha(color, 0.55),
            Stroke::NONE,
        ));
        painter.line_segment([from, to], Stroke::new(1.0, color));
        if rect.width() > 84.0 {
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).text(
                Pos2::new(rect.left().max(lanes.left()) + 5.0, rect.top() + 2.0),
                Align2::LEFT_TOP,
                if edge == Edge::Start { "Fade in" } else { "Fade out" },
                FontId::proportional(10.5),
                r.text,
            );
        }
        let (width, stroke) = if selected { (2.0, r.accent) } else { (1.0, color) };
        painter.rect_stroke(rect, radius, Stroke::new(width, stroke), StrokeKind::Inside);
    }

    /// A transition: a box across its cut with the blend drawn as a diagonal
    /// (outgoing above it, incoming below), and its name when there's room.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_transition(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        lanes: Rect,
        row: Rect,
        t: &void_core::PlacedTransition,
        kind: TrackKind,
        selected: bool,
    ) {
        let r = &theme.roles;
        let rect = self.transition_rect(lanes, row, t);
        if rect.right() < lanes.left() || rect.left() > lanes.right() {
            return;
        }
        let radius = CornerRadius::same(3);
        let color = theme.clip_color(ClipKind::Transition);
        painter.rect_filled(rect, radius, crate::theme::mix(r.lanes, color, 0.55));
        // The incoming clip's share grows from nothing to everything.
        painter.add(egui::Shape::convex_polygon(
            vec![rect.left_bottom(), rect.right_top(), rect.right_bottom()],
            crate::theme::with_alpha(color, 0.55),
            Stroke::NONE,
        ));
        painter.line_segment([rect.left_bottom(), rect.right_top()], Stroke::new(1.0, color));
        if rect.width() > 84.0 {
            let label = if kind == TrackKind::Audio { "Crossfade" } else { t.transition.kind.label() };
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).text(
                Pos2::new(rect.left().max(lanes.left()) + 5.0, rect.top() + 2.0),
                Align2::LEFT_TOP,
                label,
                FontId::proportional(10.5),
                r.text,
            );
        }
        let (width, stroke) = if selected { (2.0, r.accent) } else { (1.0, color) };
        painter.rect_stroke(rect, radius, Stroke::new(width, stroke), StrokeKind::Inside);
    }

    pub(super) fn draw_zoom_block(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        lanes: Rect,
        lane: Rect,
        z: &void_core::ZoomBlock,
        selected: bool,
    ) {
        let r = &theme.roles;
        let (x0, x1) = (self.x(lanes, z.start), self.x(lanes, z.end()));
        if x1 < lanes.left() || x0 > lanes.right() {
            return;
        }
        let rect =
            Rect::from_min_max(Pos2::new(x0, lane.top() + 1.0), Pos2::new(x1.max(x0 + 1.0), lane.bottom() - 1.0));
        let radius = CornerRadius::same(3);
        painter.rect_filled(rect, radius, theme.clip_fill(ClipKind::Zoom));
        // The zoom curve: how far in the picture is across the block.
        let steps = ((rect.width() / 3.0).ceil() as usize).clamp(2, 400);
        let curve: Vec<Pos2> = (0..=steps)
            .map(|i| {
                let t = z.start + Time((z.duration.0 as f64 * i as f64 / steps as f64) as i64);
                let e = z.progress(t.min(z.end() - Time(1)));
                Pos2::new(
                    rect.left() + rect.width() * i as f32 / steps as f32,
                    rect.bottom() - 2.0 - e * (rect.height() - 6.0),
                )
            })
            .collect();
        painter.add(egui::Shape::line(
            curve,
            Stroke::new(1.5, crate::theme::with_alpha(theme.clip_color(ClipKind::Zoom), 0.9)),
        ));
        painter.rect_filled(
            Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.top() + 2.0)),
            CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 },
            theme.clip_color(ClipKind::Zoom),
        );
        if rect.width() > 36.0 {
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).text(
                Pos2::new(rect.left().max(lanes.left()) + 5.0, rect.top() + 3.0),
                Align2::LEFT_TOP,
                match &z.motion {
                    None => format!("{:.1}×", z.amount),
                    Some(void_core::FocusMotion::Glide { .. }) => format!("{:.1}× · glide", z.amount),
                    Some(void_core::FocusMotion::Path(_)) => format!("{:.1}× · path", z.amount),
                },
                FontId::proportional(11.0),
                r.text,
            );
        }
        let (width, color) = if selected { (2.0, r.accent) } else { (1.0, r.clip_border) };
        painter.rect_stroke(rect, radius, Stroke::new(width, color), StrokeKind::Inside);
    }

    pub(super) fn draw_shake_block(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        lanes: Rect,
        lane: Rect,
        z: &void_core::ShakeBlock,
        selected: bool,
    ) {
        let r = &theme.roles;
        let (x0, x1) = (self.x(lanes, z.start), self.x(lanes, z.end()));
        if x1 < lanes.left() || x0 > lanes.right() {
            return;
        }
        let rect =
            Rect::from_min_max(Pos2::new(x0, lane.top() + 1.0), Pos2::new(x1.max(x0 + 1.0), lane.bottom() - 1.0));
        let radius = CornerRadius::same(3);
        painter.rect_filled(rect, radius, theme.clip_fill(ClipKind::Shake));
        // The shake itself: its horizontal motion, scaled to the row, inside
        // the decay envelope.
        let steps = ((rect.width() / 2.0).ceil() as usize).clamp(2, 600);
        let mid = rect.center().y + 1.0;
        let amp = (rect.height() - 6.0) * 0.5;
        let wave: Vec<Pos2> = (0..=steps)
            .map(|i| {
                let t = z.start + Time((z.duration.0 as f64 * i as f64 / steps as f64) as i64);
                let x = z.view(t.min(z.end() - Time(1)), 16.0 / 9.0).map_or(0.0, |v| v.x);
                let y = (x / void_core::shake::MAX_SHAKE_OFFSET).clamp(-1.0, 1.0) * amp;
                Pos2::new(rect.left() + rect.width() * i as f32 / steps as f32, mid - y)
            })
            .collect();
        painter.add(egui::Shape::line(
            wave,
            Stroke::new(1.2, crate::theme::with_alpha(theme.clip_color(ClipKind::Shake), 0.9)),
        ));
        painter.rect_filled(
            Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.top() + 2.0)),
            CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 },
            theme.clip_color(ClipKind::Shake),
        );
        if rect.width() > 44.0 {
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).text(
                Pos2::new(rect.left().max(lanes.left()) + 5.0, rect.center().y),
                Align2::LEFT_CENTER,
                format!("Shake {:.0}%", z.amount * 100.0),
                FontId::proportional(crate::style::TEXT_MICRO),
                r.text,
            );
        }
        let (width, color) = if selected { (2.0, r.accent) } else { (1.0, r.clip_border) };
        painter.rect_stroke(rect, radius, Stroke::new(width, color), StrokeKind::Inside);
    }

    pub(super) fn draw_blur_block(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        lanes: Rect,
        lane: Rect,
        b: &void_core::BlurBlock,
        selected: bool,
    ) {
        let r = &theme.roles;
        let (x0, x1) = (self.x(lanes, b.start), self.x(lanes, b.end()));
        if x1 < lanes.left() || x0 > lanes.right() {
            return;
        }
        let rect =
            Rect::from_min_max(Pos2::new(x0, lane.top() + 1.0), Pos2::new(x1.max(x0 + 1.0), lane.bottom() - 1.0));
        let radius = CornerRadius::same(3);
        painter.rect_filled(rect, radius, theme.clip_fill(ClipKind::Blur));
        painter.rect_filled(
            Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.top() + 2.0)),
            CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 },
            theme.clip_color(ClipKind::Blur),
        );
        if rect.width() > 36.0 {
            let kind = match b.kind {
                void_core::BlurKind::Gaussian => "Blur",
                void_core::BlurKind::Mosaic => "Mosaic",
                void_core::BlurKind::BlackBox => "Black box",
            };
            let label = if b.regions.len() > 1 { format!("{kind} x{}", b.regions.len()) } else { kind.to_string() };
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).text(
                Pos2::new(rect.left().max(lanes.left()) + 5.0, rect.top() + 4.0),
                Align2::LEFT_TOP,
                label,
                FontId::proportional(11.0),
                r.text,
            );
        }
        let (width, color) = if selected { (2.0, r.accent) } else { (1.0, r.clip_border) };
        painter.rect_stroke(rect, radius, Stroke::new(width, color), StrokeKind::Inside);
    }
}

//! Drawing the boxes on the lanes: zoom, shake and blur blocks, transitions
//! and fades from / to black. Every box follows the clip recipe of
//! [`look::paint`]: a deep body of its kind's colour, the kind's stripe on
//! top (the accent while selected), a label that reads on it, and an outline that
//! lights on hover.

use super::*;

impl TimelineView {
    /// A box's rectangle on lane `lane` from `x0` to `x1`, edges on whole pixels.
    fn box_rect(painter: &egui::Painter, lane: Rect, x0: f32, x1: f32) -> Rect {
        // The pixel look needs the whole lane for seven pixel letters in their outline.
        let lane = if crate::looks::is_pixel() { lane.expand2(Vec2::new(0.0, 1.0)) } else { lane };
        look::crisp_x(
            Rect::from_min_max(Pos2::new(x0, lane.top() + 1.0), Pos2::new(x1.max(x0 + 1.0), lane.bottom() - 1.0)),
            painter.pixels_per_point(),
        )
    }

    /// A box's label, light and elided, at `y` (top) from the box's left edge (or the lanes' left edge).
    #[allow(clippy::too_many_arguments)]
    fn box_label(
        painter: &egui::Painter,
        lanes: Rect,
        rect: Rect,
        y: f32,
        text: String,
        look: &look::Paint,
        min_w: f32,
    ) {
        let x = rect.left().max(lanes.left()) + 5.0;
        let room = rect.right().min(lanes.right()) - x - 3.0;
        if room < min_w {
            return;
        }
        let font = FontId::proportional(crate::style::TEXT_MICRO);
        let galley = look::label_galley(painter, text, font, look.line, room);
        // Pixel letters are centred: a line cut off by the outline shows at once.
        let y = if crate::looks::is_pixel() { rect.center().y - galley.size().y / 2.0 } else { y };
        let y = crate::pixels::round(y, painter.pixels_per_point());
        painter.with_clip_rect(rect.intersect(painter.clip_rect())).galley(Pos2::new(x, y), galley, look.line);
    }

    /// A fade box: the picture's opacity ramp drawn as a diagonal, and its
    /// name when there's room.
    pub(super) fn draw_edge_fade(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        lanes: Rect,
        (rect, clip): (Rect, ClipId),
        edge: Edge,
        selected: bool,
    ) {
        if rect.right() < lanes.left() || rect.left() > lanes.right() {
            return;
        }
        let rect = look::crisp_x(rect, painter.pixels_per_point());
        let hover = (self.hovered.fade_box == Some((clip, edge))) as u8 as f32;
        let look = look::paint(theme, ClipKind::Transition, hover, self.motion.selected_of(clip, selected), false);
        painter.rect_filled(rect, look::radius(), look.body);
        // Opacity rises from the left at a fade in, falls to the right at a fade out.
        let (from, to, corner) = match edge {
            Edge::Start => (rect.left_bottom(), rect.right_top(), rect.right_bottom()),
            Edge::End => (rect.left_top(), rect.right_bottom(), rect.left_bottom()),
        };
        painter.add(egui::Shape::convex_polygon(
            vec![from, to, corner],
            crate::theme::with_alpha(look.ink, 0.28),
            Stroke::new(1.0, crate::theme::with_alpha(look.ink, 0.8)),
        ));
        if rect.width() > 84.0 {
            let name = if edge == Edge::Start { "Fade in" } else { "Fade out" };
            Self::box_label(painter, lanes, rect, rect.top() + 2.0, name.into(), &look, 30.0);
        }
        look::finish(painter, rect, look::radius(), &look);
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
        let rect = self.transition_rect(lanes, row, t);
        if rect.right() < lanes.left() || rect.left() > lanes.right() {
            return;
        }
        let rect = look::crisp_x(rect, painter.pixels_per_point());
        let id = t.transition.id;
        let look = look::paint(
            theme,
            ClipKind::Transition,
            self.motion.hover_of(id),
            self.motion.selected_of(id, selected),
            false,
        );
        painter.rect_filled(rect, look::radius(), look.body);
        // The incoming clip's share grows from nothing to everything.
        painter.add(egui::Shape::convex_polygon(
            vec![rect.left_bottom(), rect.right_top(), rect.right_bottom()],
            crate::theme::with_alpha(look.ink, 0.28),
            Stroke::new(1.0, crate::theme::with_alpha(look.ink, 0.8)),
        ));
        if rect.width() > 84.0 {
            let label = if kind == TrackKind::Audio { "Crossfade" } else { t.transition.kind.label() };
            Self::box_label(painter, lanes, rect, rect.top() + 2.0, label.into(), &look, 30.0);
        }
        look::finish(painter, rect, look::radius(), &look);
        self.block_edge(painter, rect, id, theme);
    }

    /// The trim edge of block `id` under the pointer.
    fn block_edge(&self, painter: &egui::Painter, rect: Rect, id: ClipId, theme: &Theme) {
        if let Some((h, edge)) = self.hovered.edge
            && h == id
        {
            look::edge_handle(painter, rect, edge, theme.roles.text);
        }
    }

    /// A block's body, stripe and (hovered, selected) paint; returns the rect and paint.
    #[allow(clippy::too_many_arguments)]
    fn block_box(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        lane: Rect,
        (start, end): (Time, Time),
        lanes: Rect,
        id: ClipId,
        kind: ClipKind,
        selected: bool,
    ) -> Option<(Rect, look::Paint)> {
        let (x0, x1) = (self.x(lanes, start), self.x(lanes, end));
        if x1 < lanes.left() || x0 > lanes.right() {
            return None;
        }
        let rect = Self::box_rect(painter, lane, x0, x1);
        let look = look::paint(theme, kind, self.motion.hover_of(id), self.motion.selected_of(id, selected), false);
        painter.rect_filled(rect, look::radius(), look.body);
        look::header(painter, rect, 0.0, &look);
        Some((rect, look))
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
        let Some((rect, look)) =
            self.block_box(painter, theme, lane, (z.start, z.end()), lanes, z.id, ClipKind::Zoom, selected)
        else {
            return;
        };
        // The zoom curve: how far in the picture is across the block.
        let steps = ((rect.width() / 3.0).ceil() as usize).clamp(2, 400);
        // Clear of the block's outline, and above the label at its top.
        let cell = crate::looks::pixel::CELL;
        let (foot, head) = if crate::looks::is_pixel() { (1.5 * cell, 3.0 * cell) } else { (3.0, 9.0) };
        let curve: Vec<Pos2> = (0..=steps)
            .map(|i| {
                let t = z.start + Time((z.duration.0 as f64 * i as f64 / steps as f64) as i64);
                let e = z.progress(t.min(z.end() - Time(1)));
                Pos2::new(
                    rect.left() + rect.width() * i as f32 / steps as f32,
                    rect.bottom() - foot - e * (rect.height() - head),
                )
            })
            .collect();
        let painter = &inside_block(painter, rect);
        painter.add(egui::Shape::line(curve, Stroke::new(1.25, crate::theme::with_alpha(look.ink, 0.85))));
        let label = match &z.motion {
            None => format!("{:.1}×", z.amount),
            Some(void_core::FocusMotion::Glide { .. }) => format!("{:.1}× · glide", z.amount),
            Some(void_core::FocusMotion::Path(_)) => format!("{:.1}× · path", z.amount),
        };
        // On the plateau, after the ramp in, under the curve's top: the
        // curve never runs through the text.
        let ramp_in = (z.ease_in.as_seconds() as f32 * self.px_per_sec).min(rect.width() / 2.0);
        let after = Rect::from_min_max(Pos2::new(rect.left() + ramp_in, rect.top()), rect.max);
        let y = rect.top() + 6.0 + (rect.height() - 6.0 - crate::style::TEXT_MICRO * 1.3) / 2.0;
        let after = if crate::looks::is_pixel() { after.with_min_y(after.top() + cell) } else { after };
        Self::box_label(painter, lanes, after, y, label, &look, 22.0);
        look::finish(painter, rect, look::radius(), &look);
        self.block_edge(painter, rect, z.id, theme);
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
        let Some((rect, look)) =
            self.block_box(painter, theme, lane, (z.start, z.end()), lanes, z.id, ClipKind::Shake, selected)
        else {
            return;
        };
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
        let painter = &inside_block(painter, rect);
        painter.add(egui::Shape::line(wave, Stroke::new(1.0, crate::theme::with_alpha(look.ink, 0.85))));
        // Seven pixel letters don't fit a shake lane.
        if rect.width() > 44.0 && !crate::looks::is_pixel() {
            let y = rect.center().y + 1.0 - crate::style::TEXT_MICRO * 0.65;
            Self::box_label(painter, lanes, rect, y, format!("Shake {:.0}%", z.amount * 100.0), &look, 30.0);
        }
        look::finish(painter, rect, look::radius(), &look);
        self.block_edge(painter, rect, z.id, theme);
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
        let Some((rect, look)) =
            self.block_box(painter, theme, lane, (b.start, b.end()), lanes, b.id, ClipKind::Blur, selected)
        else {
            return;
        };
        let kind = match b.kind {
            void_core::BlurKind::Gaussian => "Blur",
            void_core::BlurKind::Mosaic => "Mosaic",
            void_core::BlurKind::BlackBox => "Black box",
        };
        let label = if b.regions.len() > 1 { format!("{kind} x{}", b.regions.len()) } else { kind.to_string() };
        Self::box_label(painter, lanes, rect, rect.top() + 3.0, label, &look, 28.0);
        look::finish(painter, rect, look::radius(), &look);
        self.block_edge(painter, rect, b.id, theme);
    }
}

/// The painter for a curve in the block `rect`. The looks' wider lines would
/// reach past the block's edge, so they are cut there.
fn inside_block(painter: &egui::Painter, rect: Rect) -> egui::Painter {
    if crate::looks::is_own() { painter.with_clip_rect(painter.clip_rect().intersect(rect)) } else { painter.clone() }
}

//! Drawing the ruler (ticks and time labels) and the markers on it, and
//! what the pointer hovers there (the playhead's head, a marker).

use super::look::{hline, vline};
use super::*;
use crate::design::tokens::dur;

/// Height of the band at the bottom of the ruler that holds the markers
/// (time labels sit above it).
fn marker_band() -> f32 {
    if crate::looks::is_pixel() { 9.0 * crate::looks::pixel::CELL } else { 12.0 }
}
/// Width of a marker's flag.
const FLAG_W: f32 = 7.0;
/// How close (px) the pointer must be to the playhead's x on the ruler to light its head.
const PLAYHEAD_HOVER_PX: f32 = 7.0;

impl TimelineView {
    pub(super) fn draw_ruler(&self, painter: &egui::Painter, theme: &Theme, ruler: Rect, project: &Project) {
        let r = &theme.roles;
        painter.rect_filled(ruler, 0.0, r.ruler);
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
        let font = crate::style::mono(crate::style::TEXT_MICRO);
        let top = if crate::looks::is_pixel() { 0.0 } else { 2.0 };
        // Clear of the playhead's head when it stands on the tick.
        let label_x = if crate::looks::is_glass() { 11.0 } else { 8.0 };
        for i in start..=end {
            let secs = i as f64 * minor;
            let x = ruler.left() + ((secs - self.scroll) * self.px_per_sec as f64) as f32;
            if x < ruler.left() {
                continue;
            }
            let is_major = i % per_major == 0;
            // Major ticks run up to the labels; minor ticks are short marks
            // in the marker band, so the labels stay on a clean row.
            let (h, color) = if is_major { (marker_band(), r.tick_major) } else { (4.0, r.tick_minor) };
            vline(painter, x, ruler.bottom() - h, ruler.bottom(), 1.0, color);
            if is_major {
                painter.text(
                    Pos2::new(x + label_x, ruler.top() + top),
                    Align2::LEFT_TOP,
                    ruler_label(secs, major < 1.0, fps),
                    font.clone(),
                    r.text_hint,
                );
            }
        }
        hline(painter, ruler.left(), ruler.right(), ruler.bottom() - 0.5, r.border_subtle);
    }

    /// Markers: a flag at the bottom of the ruler with the name after it
    /// (cut off where the next marker starts) on the ruler's colour, so
    /// ticks never run through it. The hovered marker's name lights up (its
    /// line through the tracks is [`Self::marker_hover_line`]).
    pub(super) fn draw_markers(&self, painter: &egui::Painter, theme: &Theme, area: Areas, project: &Project) {
        let r = &theme.roles;
        let ruler = area.ruler;
        let clipped = painter.with_clip_rect(ruler);
        let x_of = |t: Time| ruler.left() + ((t.as_seconds() - self.scroll) * self.px_per_sec as f64) as f32;
        let font = FontId::proportional(crate::style::TEXT_MICRO);
        let ppp = painter.pixels_per_point();
        let (hovered, fade) = (self.motion.marker.0, self.motion.tween(&self.motion.marker.1, dur::MOVE));
        for (i, m) in project.markers.iter().enumerate() {
            let x = x_of(m.time);
            let next_x = project.markers.get(i + 1).map_or(f32::INFINITY, |n| x_of(n.time));
            if x > ruler.right() || next_x < ruler.left() {
                continue;
            }
            let lit = if hovered == Some(i) { fade } else { 0.0 };
            let color = crate::theme::mix(r.marker, r.text, lit);
            let c = crate::pixels::stroke_center(x, 1.0, ppp);
            let top = ruler.bottom() - marker_band();
            // A flag: a square top with a point on the line.
            let flag = vec![
                Pos2::new(c - 0.5 / ppp, top),
                Pos2::new(c + FLAG_W, top),
                Pos2::new(c + FLAG_W, top + 5.0),
                Pos2::new(c + 2.0, top + 8.0),
                Pos2::new(c - 0.5 / ppp, top + 8.0),
            ];
            clipped.add(egui::Shape::convex_polygon(flag, color, Stroke::NONE));
            vline(&clipped, x, top, ruler.bottom(), 1.0, color);
            if m.name.is_empty() {
                continue;
            }
            let room = next_x - x - FLAG_W - 8.0;
            if room < 12.0 {
                continue;
            }
            let label = crate::theme::mix(r.text_secondary, r.text, lit);
            let galley = super::look::label_galley(&clipped, m.name.clone(), font.clone(), label, room);
            let pos = Pos2::new(c + FLAG_W + 3.0, ruler.bottom() - galley.size().y - 0.5);
            clipped.rect_filled(Rect::from_min_size(pos, galley.size()).expand2(egui::vec2(2.0, 0.0)), 0.0, r.ruler);
            clipped.galley(pos, galley, label);
        }
    }

    /// The hovered marker's line down through the tracks (drawn over the rows).
    pub(super) fn marker_hover_line(&self, painter: &egui::Painter, theme: &Theme, area: Areas, project: &Project) {
        let (Some(i), fade) = (self.motion.marker.0, self.motion.tween(&self.motion.marker.1, dur::MOVE)) else {
            return;
        };
        if let Some(m) = project.markers.get(i).filter(|_| fade > 0.0) {
            let x = self.x(area.lanes, m.time);
            if x >= area.lanes.left() && x <= area.lanes.right() {
                let color = crate::theme::with_alpha(theme.roles.marker, 0.45 * fade);
                vline(painter, x, area.body.top(), area.body.bottom(), 1.0, color);
            }
        }
    }

    /// What the pointer hovers on the ruler: the playhead's head, a marker.
    pub(super) fn ruler_hover(&mut self, ctx: &egui::Context, cx: &FrameCtx, hover: Option<Pos2>) {
        let ruler = cx.area.ruler;
        let now = self.motion.now();
        let on_ruler = hover.filter(|p| ruler.contains(*p) && matches!(self.drag, Drag::None));
        let px = self.x(cx.area.lanes, cx.playhead);
        let head = on_ruler.is_some_and(|p| (p.x - px).abs() <= PLAYHEAD_HOVER_PX);
        // Scrubbing holds the head lit.
        let scrubbing = matches!(self.drag, Drag::Scrub);
        self.motion.playhead.set((head || scrubbing) as u8 as f32, now, dur::MOVE);
        let marker = on_ruler.filter(|p| p.y >= ruler.bottom() - marker_band() - 2.0).and_then(|p| {
            cx.base.markers.iter().position(|m| {
                let x = self.x(cx.area.lanes, m.time);
                p.x >= x - 2.0 && p.x <= x + FLAG_W + 2.0
            })
        });
        let (old, tween) = &mut self.motion.marker;
        match marker {
            Some(_) if marker != *old => {
                *old = marker;
                *tween = look::Tween::at(0.0);
                tween.set(1.0, now, dur::MOVE);
            }
            Some(_) => tween.set(1.0, now, dur::MOVE),
            None => tween.set(0.0, now, dur::MOVE),
        }
        let dropping = egui::DragAndDrop::has_any_payload(ctx) && hover.is_some_and(|p| cx.area.lanes.contains(p));
        self.motion.drop.set(dropping as u8 as f32, now, dur::MOVE);
    }
}

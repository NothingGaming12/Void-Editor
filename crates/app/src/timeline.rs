//! Timeline widget: ruler, track headers, lanes, clips with filmstrip
//! thumbnails, zoom lane, playhead; zoom/pan and mouse scrubbing.
//!
//! Mouse: drag on the ruler or empty lane space to scrub · click a clip to
//! select · wheel pans · Ctrl+wheel zooms at the cursor · Shift+wheel scrolls
//! tracks · middle-drag pans.

use crate::theme::{ClipKind, Theme};
use crate::thumbs::ThumbCache;
use egui::{Align2, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use void_core::{Clip, ClipId, Project, SourceId, StreamRef, Time, Track, TrackKind};
use void_engine::Player;

const HEADER_W: f32 = 88.0;
const RULER_H: f32 = 26.0;
const ZOOM_LANE_H: f32 = 18.0;
const VIDEO_H: f32 = 62.0;
const AUDIO_H: f32 = 44.0;
const ROW_GAP: f32 = 2.0;
const LABEL_H: f32 = 15.0;
const MIN_PX_PER_SEC: f32 = 0.05;
const MAX_PX_PER_SEC: f32 = 4000.0;

/// Something the timeline asks the app to do.
pub enum TimelineAction {
    /// A media-list item was dropped at this timeline time.
    PlaceSource(SourceId, Time),
}

pub struct TimelineView {
    /// Horizontal zoom.
    pub px_per_sec: f32,
    /// Seconds at the left edge of the lanes.
    pub scroll: f64,
    /// Vertical scroll of the track rows, pixels.
    pub scroll_y: f32,
    scrubbing: bool,
    lanes_width: f32,
    /// Fit this duration into view once the lane width is known.
    fit_request: Option<Time>,
}

impl Default for TimelineView {
    fn default() -> Self {
        Self { px_per_sec: 20.0, scroll: 0.0, scroll_y: 0.0, scrubbing: false, lanes_width: 800.0, fit_request: None }
    }
}

/// One drawn row.
enum Row<'a> {
    Zoom,
    Track(&'a Track),
}

impl TimelineView {
    fn x(&self, lanes: Rect, t: Time) -> f32 {
        lanes.left() + ((t.as_seconds() - self.scroll) * self.px_per_sec as f64) as f32
    }

    fn time_at(&self, lanes: Rect, x: f32) -> Time {
        Time::from_seconds(self.scroll + ((x - lanes.left()) / self.px_per_sec) as f64)
    }

    /// Zoom by `factor` keeping timeline position under `anchor_x` fixed.
    fn zoom_at(&mut self, lanes: Rect, anchor_x: f32, factor: f32) {
        let anchor = self.time_at(lanes, anchor_x).as_seconds();
        self.px_per_sec = (self.px_per_sec * factor).clamp(MIN_PX_PER_SEC, MAX_PX_PER_SEC);
        self.scroll = (anchor - ((anchor_x - lanes.left()) / self.px_per_sec) as f64).max(0.0);
    }

    /// Zoom around the playhead (keyboard `=` / `-`).
    pub fn zoom_keyboard(&mut self, factor: f32, playhead: Time) {
        let lanes = Rect::from_min_size(Pos2::ZERO, Vec2::new(self.lanes_width, 1.0));
        let x = self.x(lanes, playhead).clamp(0.0, self.lanes_width);
        self.zoom_at(lanes, x, factor);
    }

    /// Fit `duration` into view on the next frame (when the width is known).
    pub fn request_fit(&mut self, duration: Time) {
        self.fit_request = Some(duration);
    }

    /// Fit the whole project into view (`\`).
    pub fn fit(&mut self, duration: Time) {
        let secs = duration.as_seconds().max(1.0) * 1.05;
        self.px_per_sec = (self.lanes_width / secs as f32).clamp(MIN_PX_PER_SEC, MAX_PX_PER_SEC);
        self.scroll = 0.0;
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        theme: &Theme,
        project: &Project,
        player: &mut Player,
        selection: &mut Option<ClipId>,
        thumbs: &ThumbCache,
    ) -> Option<TimelineAction> {
        let r = &theme.roles;
        let full = ui.available_rect_before_wrap();
        // Claim the space so the (resizable) panel keeps its size.
        ui.allocate_rect(full, Sense::hover());
        let painter = ui.painter_at(full);
        painter.rect_filled(full, 0.0, r.panel);

        let lanes_x = full.left() + HEADER_W;
        self.lanes_width = (full.right() - lanes_x).max(1.0);
        if let Some(d) = self.fit_request.take() {
            self.fit(d);
        }
        let ruler = Rect::from_min_max(Pos2::new(lanes_x, full.top()), Pos2::new(full.right(), full.top() + RULER_H));
        let body = Rect::from_min_max(Pos2::new(full.left(), ruler.bottom()), full.max);
        let lanes = Rect::from_min_max(Pos2::new(lanes_x, body.top()), body.max);

        let rows: Vec<Row> = std::iter::once(Row::Zoom)
            .chain(project.tracks_of(TrackKind::Video).rev().map(Row::Track))
            .chain(project.tracks_of(TrackKind::Audio).map(Row::Track))
            .collect();
        let row_h = |row: &Row| match row {
            Row::Zoom => ZOOM_LANE_H,
            Row::Track(t) if t.kind == TrackKind::Video => VIDEO_H,
            Row::Track(_) => AUDIO_H,
        };
        let content_h: f32 = rows.iter().map(|r| row_h(r) + ROW_GAP).sum();
        self.scroll_y = self.scroll_y.clamp(0.0, (content_h - body.height()).max(0.0));

        // ---- Input ------------------------------------------------------------
        let resp = ui.interact(full, ui.scope_id().with("timeline"), Sense::click_and_drag());
        let hover = resp.hover_pos();
        let (scroll_delta, zoom_delta, modifiers) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers));
        if let Some(pos) = hover.filter(|p| lanes.union(ruler).contains(*p)) {
            if modifiers.command && scroll_delta.y != 0.0 {
                self.zoom_at(lanes, pos.x, (scroll_delta.y / 200.0).exp());
            } else if zoom_delta != 1.0 {
                self.zoom_at(lanes, pos.x, zoom_delta);
            } else if modifiers.shift {
                self.scroll_y -= scroll_delta.y + scroll_delta.x;
            } else {
                let dx = if scroll_delta.x != 0.0 { scroll_delta.x } else { scroll_delta.y };
                self.scroll = (self.scroll - (dx / self.px_per_sec) as f64).max(0.0);
            }
        }
        if resp.dragged_by(egui::PointerButton::Middle) {
            self.scroll = (self.scroll - (resp.drag_delta().x / self.px_per_sec) as f64).max(0.0);
            self.scroll_y -= resp.drag_delta().y;
        }

        // Which clip (if any) is under the pointer.
        let mut y = body.top() - self.scroll_y;
        let mut row_rects = Vec::with_capacity(rows.len());
        for row in &rows {
            let h = row_h(row);
            row_rects.push(Rect::from_min_max(Pos2::new(full.left(), y), Pos2::new(full.right(), y + h)));
            y += h + ROW_GAP;
        }
        let clip_under = |p: Pos2| -> Option<ClipId> {
            if !lanes.contains(p) {
                return None;
            }
            let t = self.time_at(lanes, p.x);
            rows.iter().zip(&row_rects).find_map(|(row, rect)| match row {
                Row::Track(tr) if rect.contains(p) => tr.clip_at(t).map(|c| c.id),
                _ => None,
            })
        };

        let press = resp.interact_pointer_pos();
        if (resp.drag_started_by(egui::PointerButton::Primary) || resp.clicked())
            && let Some(p) = press {
                match clip_under(p) {
                    Some(id) if !ruler.contains(p) => {
                        *selection = Some(id);
                        self.scrubbing = false;
                    }
                    _ if lanes.union(ruler).contains(p)
                        && (resp.clicked() || resp.drag_started()) => {
                            if !ruler.contains(p) {
                                *selection = None;
                            }
                            player.pause();
                            self.scrubbing = true;
                        }
                    _ => {}
                }
            }
        if self.scrubbing {
            if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                player.seek(self.time_at(lanes, p.x).max(Time::ZERO));
            }
            if !resp.dragged() {
                self.scrubbing = false;
            }
        }

        // Keep the playhead in view while playing (page-style).
        let playhead = player.position();
        if player.is_playing() {
            let x = self.x(lanes, playhead);
            if x > lanes.right() - 20.0 || x < lanes.left() {
                self.scroll = playhead.as_seconds() - 0.1 * (lanes.width() / self.px_per_sec) as f64;
            }
        }

        // ---- Drawing ------------------------------------------------------------
        self.draw_ruler(&painter, theme, ruler, project);
        let rows_painter = painter.with_clip_rect(body);
        // Gaps between rows show `letterbox`, separating tracks.
        rows_painter.rect_filled(body, 0.0, r.letterbox);
        for (row, rect) in rows.iter().zip(&row_rects) {
            if rect.bottom() < body.top() || rect.top() > body.bottom() {
                continue;
            }
            let header = Rect::from_min_max(rect.min, Pos2::new(lanes_x, rect.bottom()));
            let lane = Rect::from_min_max(Pos2::new(lanes_x, rect.top()), rect.max);
            rows_painter.rect_filled(header, 0.0, r.panel);
            rows_painter.rect_filled(lane, 0.0, r.lanes);
            let (name, color) = match row {
                Row::Zoom => ("Zoom".to_string(), r.text_hint),
                Row::Track(t) => (t.name.clone(), r.text_secondary),
            };
            rows_painter.text(
                header.left_center() + Vec2::new(10.0, 0.0),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(if matches!(row, Row::Zoom) { 11.0 } else { 13.0 }),
                color,
            );
            if let Row::Track(track) = row {
                let lane_painter = rows_painter.with_clip_rect(lane.intersect(body));
                for clip in &track.clips {
                    self.draw_clip(&lane_painter, theme, project, lanes, lane, track, clip, *selection == Some(clip.id), thumbs);
                }
            }
        }
        painter.line_segment([Pos2::new(lanes_x, body.top()), Pos2::new(lanes_x, body.bottom())], Stroke::new(1.0, r.border));

        // Drop target for media-list items.
        let mut action = None;
        if let Some(src) = resp.dnd_hover_payload::<SourceId>()
            && let Some(p) = hover.filter(|p| lanes.contains(*p)) {
                let t = self.snap(project, self.time_at(lanes, p.x));
                let x = self.x(lanes, t);
                painter.line_segment([Pos2::new(x, body.top()), Pos2::new(x, body.bottom())], Stroke::new(2.0, r.warning));
                if let Some(s) = project.source(*src) {
                    painter.text(Pos2::new(x + 6.0, body.top() + 4.0), Align2::LEFT_TOP, &s.name, FontId::proportional(12.0), r.text);
                }
            }
        if let Some(src) = resp.dnd_release_payload::<SourceId>()
            && let Some(p) = hover.filter(|p| lanes.contains(*p)) {
                action = Some(TimelineAction::PlaceSource(*src, self.snap(project, self.time_at(lanes, p.x))));
            }

        // Playhead on top of everything.
        let x = self.x(lanes, playhead);
        if x >= lanes.left() && x <= lanes.right() {
            painter.line_segment([Pos2::new(x, ruler.top()), Pos2::new(x, body.bottom())], Stroke::new(1.5, r.accent));
            let head = vec![Pos2::new(x - 6.0, ruler.top()), Pos2::new(x + 6.0, ruler.top()), Pos2::new(x, ruler.top() + 9.0)];
            painter.add(egui::Shape::convex_polygon(head, r.accent, Stroke::NONE));
        }
        action
    }

    /// Snap to whole timeline frames, and to clip edges / zero within 8 px.
    fn snap(&self, project: &Project, t: Time) -> Time {
        let fps = project.frame_rate;
        let t = Time::from_frame(t.to_frame(fps).max(0), fps);
        let tolerance = Time::from_seconds((8.0 / self.px_per_sec) as f64);
        std::iter::once(Time::ZERO)
            .chain(project.tracks.iter().flat_map(|tr| tr.clips.iter().flat_map(|c| [c.start, c.end()])))
            .filter(|e| (*e - t).0.abs() <= tolerance.0)
            .min_by_key(|e| (*e - t).0.abs())
            .unwrap_or(t)
    }

    fn draw_ruler(&self, painter: &egui::Painter, theme: &Theme, ruler: Rect, project: &Project) {
        let r = &theme.roles;
        painter.rect_filled(ruler, 0.0, r.widget);
        let fps = project.frame_rate.as_f64();
        // Smallest "nice" major step at least 90 px apart.
        let frame = 1.0 / fps;
        let candidates = [
            frame, 2.0 * frame, 5.0 * frame, 10.0 * frame, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0,
            600.0, 900.0, 1800.0, 3600.0,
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
            painter.line_segment([Pos2::new(x, ruler.bottom() - h), Pos2::new(x, ruler.bottom())], Stroke::new(1.0, color));
            if is_major {
                painter.text(
                    Pos2::new(x + 4.0, ruler.top() + 3.0),
                    Align2::LEFT_TOP,
                    ruler_label(secs, major < 1.0, fps),
                    FontId::monospace(10.5),
                    r.text_hint,
                );
            }
        }
        painter.line_segment([ruler.left_bottom(), ruler.right_bottom()], Stroke::new(1.0, r.border));
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_clip(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        project: &Project,
        lanes: Rect,
        lane: Rect,
        track: &Track,
        clip: &Clip,
        selected: bool,
        thumbs: &ThumbCache,
    ) {
        let r = &theme.roles;
        let (x0, x1) = (self.x(lanes, clip.start), self.x(lanes, clip.end()));
        if x1 < lanes.left() || x0 > lanes.right() {
            return;
        }
        let rect = Rect::from_min_max(Pos2::new(x0, lane.top() + 1.0), Pos2::new(x1.max(x0 + 1.0), lane.bottom() - 1.0));
        let kind = match track.kind {
            TrackKind::Video => ClipKind::Video,
            TrackKind::Audio => ClipKind::Audio,
        };
        let radius = CornerRadius::same(3);
        painter.rect_filled(rect, radius, theme.clip_fill(kind));

        let source = project.source(clip.source);
        // Filmstrip: thumbnails tiled across the clip body below the label.
        if kind == ClipKind::Video && rect.width() > 24.0
            && let Some(source) = source {
                let body = Rect::from_min_max(Pos2::new(rect.left(), rect.top() + LABEL_H), rect.max - Vec2::new(0.0, 1.0));
                let tile_w = body.height() * 16.0 / 9.0;
                let visible = body.intersect(lanes);
                let first = ((visible.left() - body.left()) / tile_w).floor().max(0.0) as i64;
                let last = ((visible.right() - body.left()) / tile_w).ceil() as i64;
                let thumb_painter = painter.with_clip_rect(body.intersect(painter.clip_rect()));
                for i in first..last {
                    let tx = body.left() + i as f32 * tile_w;
                    let at = clip.source_time(self.time_at(lanes, tx + tile_w / 2.0).min(clip.end()));
                    if let Some(tex) = thumbs.nearest(source.id, at) {
                        let tile = Rect::from_min_size(Pos2::new(tx, body.top()), Vec2::new(tile_w, body.height()));
                        thumb_painter.image(tex, tile, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), crate::theme::NO_TINT);
                    }
                }
            }

        // Top stripe + label.
        let stripe = Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.top() + 2.0));
        painter.rect_filled(stripe, CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, theme.clip_color(kind));
        if rect.width() > 30.0 {
            let label = match (source, clip.stream) {
                (Some(s), StreamRef::Audio(i)) => {
                    let title = s.audio.iter().position(|a| a.stream == i).map(|n| format!(" · audio {}", n + 1));
                    format!("{}{}", s.name, title.unwrap_or_default())
                }
                (Some(s), _) => s.name.clone(),
                (None, _) => "missing".into(),
            };
            let text_pos = Pos2::new(rect.left().max(lanes.left()) + 5.0, rect.top() + 2.0);
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).text(text_pos, Align2::LEFT_TOP, label, FontId::proportional(11.5), r.text);
        }
        let (width, color) = if selected { (2.0, r.accent) } else { (1.0, r.clip_border) };
        painter.rect_stroke(rect, radius, Stroke::new(width, color), StrokeKind::Inside);
    }
}

/// Ruler label: `m:ss` / `h:mm:ss`, with `:ff` frames when zoomed in below 1 s.
fn ruler_label(secs: f64, show_frames: bool, fps: f64) -> String {
    let total = secs.max(0.0);
    let s = total.floor() as u64;
    let (h, m, sec) = (s / 3600, s / 60 % 60, s % 60);
    let base = if h > 0 { format!("{h}:{m:02}:{sec:02}") } else { format!("{m}:{sec:02}") };
    if show_frames {
        let f = ((total - s as f64) * fps).round() as u64;
        format!("{base}:{f:02}")
    } else {
        base
    }
}

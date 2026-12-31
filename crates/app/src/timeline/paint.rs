//! Painting one frame of the timeline: the ruler and markers, every row
//! (headers, lanes with their clips, blocks, transitions and fades), the
//! gesture's hints (refused positions, selection box, snap line), the in/out
//! range, silence ghosts and the playhead. Rows are drawn from the live
//! preview while a gesture runs; hints are placed on the committed layout.

use super::*;

impl TimelineView {
    /// The ruler, markers and every row on screen, drawn from `project` laid
    /// out as `layout`; returns what a track header asked for.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_rows(
        &self,
        ui: &mut egui::Ui,
        cx: &FrameCtx,
        painter: &egui::Painter,
        project: &Project,
        layout: &[RowLayout],
        selection: &BTreeSet<ClipId>,
        thumbs: &ThumbCache,
        waveforms: &void_engine::WaveformCache,
    ) -> Option<TimelineAction> {
        let theme = cx.theme;
        let r = &theme.roles;
        let Areas { ruler, body, lanes, .. } = cx.area;
        let lanes_x = lanes.left();
        let mut action = None;
        let audio_tracks: Vec<_> = project.tracks_of(TrackKind::Audio).collect();
        let heard = void_audio::mix::audible(&audio_tracks.iter().map(|t| (t.mute, t.solo)).collect::<Vec<_>>());
        let audible: Vec<TrackId> = project
            .tracks_of(TrackKind::Video)
            .map(|t| t.id)
            .chain(audio_tracks.iter().zip(&heard).filter(|(_, h)| **h).map(|(t, _)| t.id))
            .collect();
        self.draw_ruler(painter, theme, ruler, project);
        let _ = ruler;
        self.draw_markers(painter, theme, cx.area, project);
        let rows_painter = painter.with_clip_rect(body);
        // Every transition, found once for all rows.
        let transitions = project.transitions();
        // Gaps between rows show `timeline`, separating tracks; the header
        // column runs on to the bottom under the last row.
        rows_painter.rect_filled(body, 0.0, r.timeline);
        if let Some(last) = layout.last().filter(|l| l.rect.bottom() < body.bottom()) {
            let below =
                Rect::from_min_max(Pos2::new(body.left(), last.rect.bottom()), Pos2::new(lanes_x, body.bottom()));
            rows_painter.rect_filled(below, 0.0, r.track_header);
        }
        let empty = project.tracks.iter().all(|t| t.clips.is_empty());
        for row in layout {
            let rect = row.rect;
            if rect.bottom() < body.top() || rect.top() > body.bottom() {
                continue;
            }
            let header = Rect::from_min_max(rect.min, Pos2::new(lanes_x, rect.bottom()));
            let lane = Rect::from_min_max(Pos2::new(lanes_x, rect.top()), rect.max);
            let track = row.track.and_then(|id| project.track(id));
            // A row growing in (or out) is drawn clipped to its height.
            let rows_painter = rows_painter.with_clip_rect(rect.intersect(body));
            if let Some(a) = self.row_header(ui, cx, project, &rows_painter, row, track, header, lane) {
                action = Some(a);
            }
            if track.is_none() && row.blur {
                let lane_painter = rows_painter.with_clip_rect(lane.intersect(body));
                if project.blurs.is_empty() {
                    lane_painter.text(
                        Pos2::new(lane.left() + crate::style::S8, lane.top() + zoom_lane_h() / 2.0),
                        Align2::LEFT_CENTER,
                        "Blur lane · B adds a blur block",
                        FontId::proportional(crate::style::TEXT_SMALL),
                        r.text_hint,
                    );
                }
                // Sub-lanes read like tracks: a gap line between them.
                for i in 1..project.blur_lanes() {
                    let y = blur_lane_rect(lane, i).top();
                    look::hline(&lane_painter, lane.left(), lane.right(), y, r.border_subtle);
                }
                for b in &project.blurs {
                    let sub = blur_lane_rect(lane, b.lane);
                    self.draw_blur_block(&lane_painter, theme, lanes, sub, b, selection.contains(&b.id));
                }
            } else if track.is_none() && row.shake {
                let lane_painter = rows_painter.with_clip_rect(lane.intersect(body));
                for z in &project.shakes {
                    self.draw_shake_block(&lane_painter, theme, lanes, lane, z, selection.contains(&z.id));
                }
            } else if track.is_none() {
                let lane_painter = rows_painter.with_clip_rect(lane.intersect(body));
                if project.zooms.is_empty() {
                    lane_painter.text(
                        Pos2::new(lane.left() + crate::style::S8, lane.top() + zoom_lane_h() / 2.0),
                        Align2::LEFT_CENTER,
                        "Zoom lane · Z adds a zoom block",
                        FontId::proportional(crate::style::TEXT_SMALL),
                        r.text_hint,
                    );
                }
                for z in &project.zooms {
                    self.draw_zoom_block(&lane_painter, theme, lanes, lane, z, selection.contains(&z.id));
                }
            }
            if let Some(track) = track {
                let lane_painter = rows_painter.with_clip_rect(lane.intersect(body));
                // The empty state: where to start, on V1.
                if empty && project.tracks_of(TrackKind::Video).next().is_some_and(|v1| v1.id == track.id) {
                    lane_painter.text(
                        Pos2::new(lane.left() + crate::style::S8, lane.center().y),
                        Align2::LEFT_CENTER,
                        "Drag clips here from the media list, or double-click one to append it",
                        FontId::proportional(crate::style::TEXT_SMALL),
                        r.text_hint,
                    );
                }
                for clip in &track.clips {
                    self.draw_clip(
                        &lane_painter,
                        theme,
                        project,
                        lanes,
                        lane,
                        track,
                        clip,
                        selection.contains(&clip.id),
                        thumbs,
                        waveforms,
                        audible.contains(&track.id),
                    );
                }
                for t in transitions.iter().filter(|t| t.track == track.id) {
                    let selected = selection.contains(&t.transition.id);
                    self.draw_transition(&lane_painter, theme, lanes, lane, t, track.kind, selected);
                }
                if track.kind == TrackKind::Video {
                    for clip in track.clips.iter().filter(|c| !c.is_synthetic()) {
                        for edge in [Edge::Start, Edge::End] {
                            if let Some(rect) = self.edge_fade_rect(lanes, lane, clip, edge) {
                                let selected = selection.contains(&clip.id);
                                self.draw_edge_fade(&lane_painter, theme, lanes, (rect, clip.id), edge, selected);
                            }
                        }
                    }
                }
            }
        }
        action
    }

    /// What the gesture in progress shows over the rows (on the committed
    /// layout), then the header divider, the in/out range and the ghosts of
    /// the Remove silence dialog.
    pub(super) fn paint_overlays(&self, cx: &FrameCtx, painter: &egui::Painter, live: &LiveGesture) {
        let (theme, base, base_layout) = (cx.theme, cx.base, cx.layout);
        let r = &theme.roles;
        let Areas { ruler, body, lanes, .. } = cx.area;
        let lanes_x = lanes.left();
        let rows_painter = painter.with_clip_rect(body);
        if let Some(ghosts) = &live.invalid_ghost {
            for &(row, s, e) in ghosts {
                let Some(l) = base_layout.get(row) else { continue };
                let rect = Rect::from_min_max(
                    Pos2::new(self.x(lanes, s), l.rect.top() + 1.0),
                    Pos2::new(self.x(lanes, e), l.rect.bottom() - 1.0),
                );
                let fill = crate::theme::with_alpha(r.danger, 0.10);
                rows_painter.rect_filled(rect, look::radius(), fill);
                rows_painter.rect_stroke(rect, look::radius(), Stroke::new(1.5, r.danger), StrokeKind::Inside);
            }
        }
        if let Some((s, e, blur, shake, lane)) = live.invalid_zoom
            && let Some(l) = base_layout.iter().find(|l| l.track.is_none() && l.blur == blur && l.shake == shake)
        {
            let row = if blur { blur_lane_rect(l.rect, lane) } else { l.rect };
            let rect = Rect::from_min_max(
                Pos2::new(self.x(lanes, s), row.top() + 1.0),
                Pos2::new(self.x(lanes, e), row.bottom() - 1.0),
            );
            let fill = crate::theme::with_alpha(r.danger, 0.10);
            rows_painter.rect_filled(rect, look::radius(), fill);
            rows_painter.rect_stroke(rect, look::radius(), Stroke::new(1.5, r.danger), StrokeKind::Inside);
        }
        if let Some(rect) = live.select_box {
            let rect = crate::pixels::snap_rect(rect.intersect(body), painter.pixels_per_point());
            rows_painter.rect_filled(rect, 0.0, crate::theme::with_alpha(r.selection, theme.selection_alpha * 0.4));
            rows_painter.rect_stroke(rect, 0.0, Stroke::new(1.0, r.selection), StrokeKind::Inside);
        }
        self.marker_hover_line(painter, theme, cx.area, base);
        if let Some(t) = live.snap_line {
            // Through the ruler too, so the snapped time reads against the ticks.
            look::vline(painter, self.x(lanes, t), ruler.top(), body.bottom(), 1.0, r.warning);
        }
        if !crate::looks::is_own() {
            look::vline(painter, lanes_x - 0.5, body.top(), body.bottom(), 1.0, r.border_subtle);
        }

        // In/out marks: shaded range over ruler and lanes, with edge lines.
        if base.in_point.is_some() || base.out_point.is_some() {
            let a = base.in_point.unwrap_or(Time::ZERO);
            let b = base.out_point.unwrap_or(base.duration());
            let (xa, xb) = (self.x(lanes, a).max(lanes.left()), self.x(lanes, b).min(lanes.right()));
            if xb > xa {
                let fill = theme.selection_fill();
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(xa, ruler.top()), Pos2::new(xb, ruler.bottom())),
                    0.0,
                    fill,
                );
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(xa, body.top()), Pos2::new(xb, body.bottom())),
                    0.0,
                    crate::theme::with_alpha(r.selection, theme.selection_alpha * 0.3),
                );
            }
            for (t, set) in [(a, base.in_point.is_some()), (b, base.out_point.is_some())] {
                let x = self.x(lanes, t);
                if set && x >= lanes.left() && x <= lanes.right() {
                    // Full strength in the ruler, faint over the tracks (a
                    // strong line there reads as a second playhead).
                    look::vline(
                        painter,
                        x,
                        ruler.top(),
                        ruler.bottom(),
                        1.0,
                        crate::theme::with_alpha(r.selection, 0.8),
                    );
                    look::vline(
                        painter,
                        x,
                        body.top(),
                        body.bottom(),
                        1.0,
                        crate::theme::with_alpha(r.selection, 0.25),
                    );
                }
            }
        }

        // Ghost regions: what the Remove silence dialog would cut.
        for &(a, b) in &self.ghosts {
            let (xa, xb) = (self.x(lanes, a).max(lanes.left()), self.x(lanes, b).min(lanes.right()));
            if xb < xa {
                continue;
            }
            let w = (xb - xa).max(1.0);
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(xa, body.top()), Vec2::new(w, body.height())),
                0.0,
                crate::theme::with_alpha(r.danger, 0.28),
            );
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(xa, ruler.top()), Vec2::new(w, ruler.height())),
                0.0,
                crate::theme::with_alpha(r.danger, 0.55),
            );
            for x in [xa, xa + w] {
                look::vline(painter, x, body.top(), body.bottom(), 1.0, crate::theme::with_alpha(r.danger, 0.8));
            }
        }
    }

    /// The playhead, on top of everything: a 1 px accent line on a whole
    /// pixel column and a head in the ruler that lights while hovered or
    /// scrubbing.
    pub(super) fn paint_playhead(&self, cx: &FrameCtx, painter: &egui::Painter) {
        let r = &cx.theme.roles;
        let Areas { ruler, body, lanes, .. } = cx.area;
        let x = self.x(lanes, cx.playhead);
        if x < lanes.left() || x > lanes.right() {
            return;
        }
        let ppp = painter.pixels_per_point();
        let lit = self.motion.tween(&self.motion.playhead, crate::design::tokens::dur::MOVE);
        let color = crate::theme::mix(r.playhead, cx.theme.playhead_hover(), lit);
        if lit > 0.0 {
            // A soft halo while the head is hovered.
            look::vline(painter, x, ruler.top(), body.bottom(), 3.0, crate::theme::with_alpha(r.playhead, 0.22 * lit));
        }
        if crate::looks::is_glass() {
            let c = crate::pixels::stroke_center(x, 1.0, ppp);
            // As many whole pixels on either side of the line.
            let half = ((3.0 * ppp).round() + 0.5) / ppp;
            let rod = Rect::from_x_y_ranges(c - half..=c + half, ruler.top() + 8.0..=body.bottom());
            crate::looks::glass::rod(painter, rod, lit);
        }
        look::vline(painter, x, ruler.top(), body.bottom(), 1.0, color);
        if crate::looks::is_own() && !crate::looks::is_pixel() {
            // A drop on the line instead of the tab.
            let c = crate::pixels::stroke_center(x, 1.0, ppp);
            let glass = if crate::looks::is_glass() { 4.0 } else { 0.0 };
            let w = 11.0 + glass + 1.5 * lit;
            let size = Vec2::new(w, 16.0 + glass / 2.0 + lit);
            let drop = Rect::from_min_size(Pos2::new(c - w / 2.0, ruler.top() + 0.5), size);
            if crate::looks::is_glass() {
                crate::looks::glass::bead(painter, drop, lit);
            } else {
                crate::looks::aero::bead(painter, drop, color, lit);
            }
            return;
        }
        // A tab with a point, sitting in the ruler, centred on the line's pixel column.
        let c = crate::pixels::stroke_center(x, 1.0, ppp);
        let (half, top) = (5.5, ruler.top());
        let head = vec![
            Pos2::new(c - half, top),
            Pos2::new(c + half, top),
            Pos2::new(c + half, top + 7.0),
            Pos2::new(c, top + 12.0),
            Pos2::new(c - half, top + 7.0),
        ];
        painter.add(egui::Shape::convex_polygon(head, color, Stroke::NONE));
    }
}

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
        self.draw_markers(painter, theme, ruler, project);
        let rows_painter = painter.with_clip_rect(body);
        // Every transition, found once for all rows.
        let transitions = project.transitions();
        // Gaps between rows show `letterbox`, separating tracks.
        rows_painter.rect_filled(body, 0.0, r.letterbox);
        for row in layout {
            let rect = row.rect;
            if rect.bottom() < body.top() || rect.top() > body.bottom() {
                continue;
            }
            let header = Rect::from_min_max(rect.min, Pos2::new(lanes_x, rect.bottom()));
            let lane = Rect::from_min_max(Pos2::new(lanes_x, rect.top()), rect.max);
            let track = row.track.and_then(|id| project.track(id));
            if let Some(a) = self.row_header(ui, cx, project, &rows_painter, row, track, header, lane) {
                action = Some(a);
            }
            if track.is_none() && row.blur {
                let lane_painter = rows_painter.with_clip_rect(lane.intersect(body));
                if project.blurs.is_empty() {
                    lane_painter.text(
                        lane.left_center() + Vec2::new(8.0, 0.0),
                        Align2::LEFT_CENTER,
                        "Blur lane · B adds a blur block",
                        FontId::proportional(crate::style::TEXT_SMALL),
                        r.text_disabled,
                    );
                }
                // Sub-lanes read like tracks: a gap line between them.
                for i in 1..project.blur_lanes() {
                    let y = blur_lane_rect(lane, i).top();
                    lane_painter.line_segment(
                        [Pos2::new(lane.left(), y), Pos2::new(lane.right(), y)],
                        Stroke::new(1.0, r.letterbox),
                    );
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
                        lane.left_center() + Vec2::new(8.0, 0.0),
                        Align2::LEFT_CENTER,
                        "Zoom lane · Z adds a zoom block",
                        FontId::proportional(crate::style::TEXT_SMALL),
                        r.text_disabled,
                    );
                }
                for z in &project.zooms {
                    self.draw_zoom_block(&lane_painter, theme, lanes, lane, z, selection.contains(&z.id));
                }
            }
            if let Some(track) = track {
                let lane_painter = rows_painter.with_clip_rect(lane.intersect(body));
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
                                self.draw_edge_fade(
                                    &lane_painter,
                                    theme,
                                    lanes,
                                    rect,
                                    edge,
                                    selection.contains(&clip.id),
                                );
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
                rows_painter.rect_stroke(rect, CornerRadius::same(3), Stroke::new(2.0, r.danger), StrokeKind::Inside);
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
            rows_painter.rect_stroke(rect, CornerRadius::same(3), Stroke::new(2.0, r.danger), StrokeKind::Inside);
        }
        if let Some(rect) = live.select_box {
            let rect = rect.intersect(body);
            rows_painter.rect_filled(rect, 0.0, crate::theme::with_alpha(r.accent, theme.selection_alpha * 0.5));
            rows_painter.rect_stroke(rect, 0.0, Stroke::new(1.0, r.accent), StrokeKind::Inside);
        }
        if let Some(t) = live.snap_line {
            let x = self.x(lanes, t);
            painter.line_segment([Pos2::new(x, body.top()), Pos2::new(x, body.bottom())], Stroke::new(1.0, r.warning));
        }
        painter.line_segment(
            [Pos2::new(lanes_x, body.top()), Pos2::new(lanes_x, body.bottom())],
            Stroke::new(1.0, r.border_subtle),
        );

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
                    crate::theme::with_alpha(r.accent, theme.selection_alpha * 0.35),
                );
            }
            for (t, set) in [(a, base.in_point.is_some()), (b, base.out_point.is_some())] {
                let x = self.x(lanes, t);
                if set && x >= lanes.left() && x <= lanes.right() {
                    painter.line_segment(
                        [Pos2::new(x, ruler.top()), Pos2::new(x, body.bottom())],
                        Stroke::new(1.0, r.accent_hover),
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
                painter.line_segment(
                    [Pos2::new(x, body.top()), Pos2::new(x, body.bottom())],
                    Stroke::new(1.0, crate::theme::with_alpha(r.danger, 0.8)),
                );
            }
        }
    }

    /// The playhead, on top of everything.
    pub(super) fn paint_playhead(&self, cx: &FrameCtx, painter: &egui::Painter) {
        let r = &cx.theme.roles;
        let Areas { ruler, body, lanes, .. } = cx.area;
        let playhead = cx.playhead;
        // Playhead on top of everything.
        let x = self.x(lanes, playhead);
        if x >= lanes.left() && x <= lanes.right() {
            painter.line_segment([Pos2::new(x, ruler.top()), Pos2::new(x, body.bottom())], Stroke::new(1.0, r.accent));
            // A tab with a point, sitting in the ruler.
            let top = ruler.top();
            let head = vec![
                Pos2::new(x - 5.0, top),
                Pos2::new(x + 5.0, top),
                Pos2::new(x + 5.0, top + 6.0),
                Pos2::new(x, top + 11.0),
                Pos2::new(x - 5.0, top + 6.0),
            ];
            painter.add(egui::Shape::convex_polygon(head, r.accent, Stroke::NONE));
        }
    }
}

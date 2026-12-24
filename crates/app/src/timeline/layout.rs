//! Layout and coordinate maths: time <-> x, zoom about a point, the row
//! rectangles (effect lanes, then tracks), blur sub-lanes, the boxes of
//! transitions and fades, and track offsets for a vertical move.

use super::*;

/// The timeline's screen areas in one frame.
#[derive(Clone, Copy)]
pub(super) struct Areas {
    /// The ruler, above the lanes (not over the headers).
    pub(super) ruler: Rect,
    /// Headers and lanes, under the ruler.
    pub(super) body: Rect,
    /// The lanes: the body right of the headers.
    pub(super) lanes: Rect,
}

/// Height of a transition's box, a band along the bottom of its track row
/// (the cut above it still trims as usual).
pub(super) fn transition_band(row: Rect) -> Rect {
    let h = (row.height() * 0.4).clamp(14.0, 24.0);
    Rect::from_min_max(Pos2::new(row.left(), row.bottom() - 1.0 - h), Pos2::new(row.right(), row.bottom() - 1.0))
}

pub(super) struct RowLayout {
    /// `None` = the zoom lane, or the blur or shake lane when `blur` or
    /// `shake` is set.
    pub(super) track: Option<TrackId>,
    /// The blur lane (under the zoom lane): one row holding every sub-lane,
    /// [`blur_lane_h`] each.
    pub(super) blur: bool,
    /// The shake lane (under the blur lane).
    pub(super) shake: bool,
    pub(super) rect: Rect,
}

impl RowLayout {
    /// The kind of block a lane row (no track) holds.
    pub(super) fn kind(&self) -> void_core::BlockKind {
        use void_core::BlockKind;
        if self.blur {
            BlockKind::Blur
        } else if self.shake {
            BlockKind::Shake
        } else {
            BlockKind::Zoom
        }
    }
}

/// The rectangle of sub-lane `lane` within the blur row `row`.
pub(super) fn blur_lane_rect(row: Rect, lane: u32) -> Rect {
    let top = row.top() + lane as f32 * blur_lane_h();
    Rect::from_min_max(Pos2::new(row.left(), top), Pos2::new(row.right(), top + blur_lane_h()))
}

/// The sub-lane a blur block dragged to height `y` goes to, with `count`
/// sub-lanes in use: the one under the pointer, or a new one (`count`) once
/// the pointer is clearly below the last.
pub(super) fn blur_lane_at(row: Rect, y: f32, count: u32) -> u32 {
    let last = count.saturating_sub(1);
    if count > 0 && y > row.top() + (count as f32 + 0.5) * blur_lane_h() {
        return count.min(void_core::MAX_BLUR_LANES - 1);
    }
    (((y - row.top()) / blur_lane_h()).floor().max(0.0) as u32).min(last)
}

impl TimelineView {
    /// The screen areas of a widget filling `full`; also records the lane
    /// width (for keyboard zoom and fitting) and applies a pending fit.
    pub(super) fn areas(&mut self, full: Rect) -> Areas {
        let lanes_x = full.left() + header_w();
        self.lanes_width = (full.right() - lanes_x).max(1.0);
        if let Some(d) = self.fit_request.take() {
            self.fit(d);
        }
        let ruler = Rect::from_min_max(Pos2::new(lanes_x, full.top()), Pos2::new(full.right(), full.top() + ruler_h()));
        let body = Rect::from_min_max(Pos2::new(full.left(), ruler.bottom()), full.max);
        let lanes = Rect::from_min_max(Pos2::new(lanes_x, body.top()), body.max);
        Areas { ruler, body, lanes }
    }

    pub(super) fn x(&self, lanes: Rect, t: Time) -> f32 {
        lanes.left() + ((t.as_seconds() - self.scroll) * self.px_per_sec as f64) as f32
    }

    pub(super) fn time_at(&self, lanes: Rect, x: f32) -> Time {
        Time::from_seconds(self.scroll + ((x - lanes.left()) / self.px_per_sec) as f64)
    }

    /// Zoom by `factor` keeping timeline position under `anchor_x` fixed.
    pub(super) fn zoom_at(&mut self, lanes: Rect, anchor_x: f32, factor: f32) {
        let anchor = self.time_at(lanes, anchor_x).as_seconds();
        self.px_per_sec = (self.px_per_sec * factor).clamp(MIN_PX_PER_SEC, MAX_PX_PER_SEC);
        self.scroll = (anchor - ((anchor_x - lanes.left()) / self.px_per_sec) as f64).max(0.0);
    }

    /// Row rectangles, top to bottom: zoom lane, blur lane (as tall as its
    /// sub-lanes), shake lane (only while the project has a shake block, so
    /// it takes no height otherwise), Vn..V1, A1..An.
    pub(super) fn layout(&mut self, project: &Project, body: Rect) -> Vec<RowLayout> {
        let (rows, content_h) = self.rows(project, body);
        self.scroll_y = self.scroll_y.clamp(0.0, (content_h - body.height()).max(0.0));
        rows
    }

    /// [`Self::layout`] without clamping the vertical scroll: the rows and
    /// the height of all of them (with gaps).
    pub(super) fn rows(&self, project: &Project, body: Rect) -> (Vec<RowLayout>, f32) {
        // Heights ease when rows appear or change (see `look::RowMotion`;
        // exact during and right after a gesture).
        let m = &self.row_motion;
        let blur_h = m.blur_h(blur_lane_h() * project.blur_lanes().max(1) as f32);
        let shake_h = m.shake_h(if project.shakes.is_empty() { 0.0 } else { shake_lane_h() });
        // (track, blur lane, shake lane, height)
        let shake_lane = (shake_h > 0.5).then_some((None, false, true, shake_h));
        let tracks = [Some((None, false, false, zoom_lane_h())), Some((None, true, false, blur_h)), shake_lane]
            .into_iter()
            .flatten()
            .chain(
                project
                    .tracks_of(TrackKind::Video)
                    .rev()
                    .map(|t| (Some(t.id), false, false, self.track_h(t.kind) * m.track_f(t.id))),
            )
            .chain(
                project
                    .tracks_of(TrackKind::Audio)
                    .map(|t| (Some(t.id), false, false, self.track_h(t.kind) * m.track_f(t.id))),
            );
        let mut rows = vec![];
        let mut y = body.top() - self.scroll_y;
        for (track, blur, shake, h) in tracks {
            rows.push(RowLayout {
                track,
                blur,
                shake,
                rect: Rect::from_min_max(Pos2::new(body.left(), y), Pos2::new(body.right(), y + h)),
            });
            y += h + row_gap().min(h);
        }
        (rows, y + self.scroll_y - body.top())
    }

    /// Screenshots: the point at time `t` in the middle of the row of
    /// `track` (`None` = the zoom lane) of a timeline drawn in `full`.
    pub(crate) fn shot_point(&self, project: &Project, full: Rect, track: Option<TrackId>, t: Time) -> Option<Pos2> {
        let lanes_x = full.left() + header_w();
        let body = Rect::from_min_max(Pos2::new(full.left(), full.top() + ruler_h()), full.max);
        let lanes = Rect::from_min_max(Pos2::new(lanes_x, body.top()), body.max);
        let (rows, _) = self.rows(project, body);
        let row = rows.iter().find(|r| r.track == track && !r.blur && !r.shake)?;
        Some(Pos2::new(self.x(lanes, t), row.rect.center().y))
    }

    /// The box of a fade from or to black at `edge` of video clip `clip`, in
    /// the band along the bottom of its row (`None` without a fade).
    pub(super) fn edge_fade_rect(&self, lanes: Rect, row: Rect, clip: &void_core::Clip, edge: Edge) -> Option<Rect> {
        let len = match edge {
            Edge::Start => clip.fade_in,
            Edge::End => clip.fade_out,
        };
        if len <= Time::ZERO {
            return None;
        }
        let band = transition_band(row);
        let (mut x0, mut x1) = match edge {
            Edge::Start => (self.x(lanes, clip.start), self.x(lanes, clip.start + len)),
            Edge::End => (self.x(lanes, clip.end() - len), self.x(lanes, clip.end())),
        };
        if x1 - x0 < TRANSITION_MIN_PX {
            match edge {
                Edge::Start => x1 = x0 + TRANSITION_MIN_PX,
                Edge::End => x0 = x1 - TRANSITION_MIN_PX,
            }
        }
        Some(Rect::from_min_max(Pos2::new(x0, band.top()), Pos2::new(x1, band.bottom())))
    }

    /// A transition's box on screen: across its cut, at least
    /// [`TRANSITION_MIN_PX`] wide, in the band at the bottom of its row.
    pub(super) fn transition_rect(&self, lanes: Rect, row: Rect, t: &void_core::PlacedTransition) -> Rect {
        let band = transition_band(row);
        let (mut x0, mut x1) = (self.x(lanes, t.start()), self.x(lanes, t.end()));
        if x1 - x0 < TRANSITION_MIN_PX {
            let mid = self.x(lanes, t.cut);
            (x0, x1) = (mid - TRANSITION_MIN_PX / 2.0, mid + TRANSITION_MIN_PX / 2.0);
        }
        Rect::from_min_max(Pos2::new(x0, band.top()), Pos2::new(x1, band.bottom()))
    }

    /// Track offsets for a vertical move: `(video, audio)`, positive = away from V1/A1.
    pub(super) fn track_deltas(
        &self,
        project: &Project,
        layout: &[RowLayout],
        p: Pos2,
        grab_row: usize,
        kind: TrackKind,
    ) -> (i32, i32) {
        let videos = project.tracks_of(TrackKind::Video).count() as i32;
        // The effect lanes (zoom, blur, shake when shown) sit above the tracks.
        let lanes = layout.iter().take_while(|l| l.track.is_none()).count() as i32;
        // Row under the pointer; above everything counts as "one more track up".
        let row =
            layout.iter().position(|l| p.y < l.rect.bottom() + row_gap()).map_or(layout.len() as i32, |r| r as i32);
        let row = if p.y < layout.first().map_or(0.0, |l| l.rect.top()) { -1 } else { row };
        match kind {
            // Video rows are lanes..lanes + videos (top = Vn); any lane row
            // above them is "one more track up" (index `videos`).
            TrackKind::Video => {
                let idx = |r: i32| videos - (r - lanes + 1).clamp(0, videos);
                (idx(row) - idx(grab_row as i32), 0)
            }
            // Audio rows follow (A1 first); anything below the last is "one
            // more track down" (index `audios`).
            TrackKind::Audio => {
                let audios = project.tracks_of(TrackKind::Audio).count() as i32;
                let idx = |r: i32| (r - lanes - videos).clamp(0, audios);
                (0, idx(row) - idx(grab_row as i32))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heights(view: &TimelineView, project: &Project) -> Vec<f32> {
        let body = Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 300.0));
        view.rows(project, body).0.iter().map(|r| r.rect.height()).collect()
    }

    /// The track height changes the tracks only, within its limits; at its
    /// default the rows are the design system's.
    #[test]
    fn tracks_take_the_chosen_height() {
        let project = Project::default();
        let mut view = TimelineView::default();
        let normal = heights(&view, &project);
        let (lanes, tracks) = normal.split_at(2);
        assert_eq!(lanes, [24.0, 22.0]);
        assert!(tracks.iter().all(|h| [62.0, 44.0].contains(h)), "{tracks:?}");
        view.scroll_y = 100.0;
        view.set_track_height(0.1);
        assert_eq!(view.track_height(), 0.4);
        assert_eq!(view.scroll_y, 40.0, "the rows in view stay");
        let low = heights(&view, &project);
        assert_eq!(low[..2], *lanes);
        assert!(low[2..].iter().all(|h| (24.0..25.0).contains(h)), "{low:?}");
        view.set_track_height(f32::NAN);
        assert_eq!(heights(&view, &project), normal);
        // The commands walk every step and stop at the ends.
        let mut seen = vec![];
        view.set_track_height(0.4);
        while view.next_track_height(true) != view.track_height() {
            view.set_track_height(view.next_track_height(true));
            seen.push(view.track_height());
        }
        assert_eq!(seen, HEIGHT_STEPS[1..]);
        assert_eq!(view.next_track_height(false), 1.6);
    }

    /// The pixel look's rows are never taller on screen than the default look's.
    #[test]
    fn pixel_rows_are_no_taller_than_the_default_looks() {
        for (scale, plain) in [(2.0, 1.0), (2.0, 1.25), (3.0, 1.5), (4.0, 2.0)] {
            let ctx = egui::Context::default();
            let mut state = crate::looks::pixel::State::default();
            crate::looks::pixel::test_scale(&mut state, &ctx, plain);
            let zoom = scale / crate::looks::pixel::CELL;
            for h in [16.0, 22.0, 24.0, 44.0, 62.0, 124.0] {
                let px = crate::looks::pixel::like_default(h) * zoom;
                assert!(px <= h * plain + 0.01 && px > h * plain - scale, "{h} at {plain}: {px}");
                assert!((px / scale - (px / scale).round()).abs() < 1e-3, "whole art pixels");
            }
        }
    }
}

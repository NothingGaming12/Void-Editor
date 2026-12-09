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
    /// [`BLUR_LANE_H`] each.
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
    let top = row.top() + lane as f32 * BLUR_LANE_H;
    Rect::from_min_max(Pos2::new(row.left(), top), Pos2::new(row.right(), top + BLUR_LANE_H))
}

/// The sub-lane a blur block dragged to height `y` goes to, with `count`
/// sub-lanes in use: the one under the pointer, or a new one (`count`) once
/// the pointer is clearly below the last.
pub(super) fn blur_lane_at(row: Rect, y: f32, count: u32) -> u32 {
    let last = count.saturating_sub(1);
    if count > 0 && y > row.top() + (count as f32 + 0.5) * BLUR_LANE_H {
        return count.min(void_core::MAX_BLUR_LANES - 1);
    }
    (((y - row.top()) / BLUR_LANE_H).floor().max(0.0) as u32).min(last)
}

impl TimelineView {
    /// The screen areas of a widget filling `full`; also records the lane
    /// width (for keyboard zoom and fitting) and applies a pending fit.
    pub(super) fn areas(&mut self, full: Rect) -> Areas {
        let lanes_x = full.left() + HEADER_W;
        self.lanes_width = (full.right() - lanes_x).max(1.0);
        if let Some(d) = self.fit_request.take() {
            self.fit(d);
        }
        let ruler = Rect::from_min_max(Pos2::new(lanes_x, full.top()), Pos2::new(full.right(), full.top() + RULER_H));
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
        let blur_h = BLUR_LANE_H * project.blur_lanes().max(1) as f32;
        // (track, blur lane, shake lane, height)
        let shake_lane = (!project.shakes.is_empty()).then_some((None, false, true, SHAKE_LANE_H));
        let tracks = [Some((None, false, false, ZOOM_LANE_H)), Some((None, true, false, blur_h)), shake_lane]
            .into_iter()
            .flatten()
            .chain(project.tracks_of(TrackKind::Video).rev().map(|t| (Some(t.id), false, false, VIDEO_H)))
            .chain(project.tracks_of(TrackKind::Audio).map(|t| (Some(t.id), false, false, AUDIO_H)));
        let mut rows = vec![];
        let mut y = body.top() - self.scroll_y;
        for (track, blur, shake, h) in tracks {
            rows.push(RowLayout {
                track,
                blur,
                shake,
                rect: Rect::from_min_max(Pos2::new(body.left(), y), Pos2::new(body.right(), y + h)),
            });
            y += h + ROW_GAP;
        }
        let content_h = y + self.scroll_y - body.top();
        self.scroll_y = self.scroll_y.clamp(0.0, (content_h - body.height()).max(0.0));
        rows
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
        let row = layout.iter().position(|l| p.y < l.rect.bottom() + ROW_GAP).map_or(layout.len() as i32, |r| r as i32);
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

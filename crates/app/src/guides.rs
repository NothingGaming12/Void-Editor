//! Smart guides: snapping on the preview while dragging a layer, its crop
//! edges, a zoom focus rectangle or a blur region.
//!
//! Targets (canvas fractions, both axes): the frame's edges, its centre, a
//! safe-margin inset ([`SAFE_MARGIN`], 5 %), the thirds, and the edges and
//! centres of the other layers on screen. A moving feature (an edge or the
//! centre of what is dragged) within [`SNAP_PX`] *screen* pixels of a target
//! jumps onto it, so the threshold is the same at any preview size or zoom;
//! the target it landed on is drawn as a thin accent line ([`paint`]).
//!
//! Everything here is pure maths on canvas fractions (unit-tested); the
//! callers turn a snap into the same edit an unsnapped drag would make, so a
//! snap only changes the stored value by the snap itself. Snapping is off
//! when the toolbar toggle (`settings.smart_guides`) is off or Alt is held
//! ([`Snapper::new`] gets `enabled = false`).

use egui::{Pos2, Rect, Stroke, Vec2};

/// Snap distance, screen pixels.
pub const SNAP_PX: f32 = 6.0;
/// Safe-margin inset, fraction of the frame on each side.
pub const SAFE_MARGIN: f32 = 0.05;
/// A feature this close (screen pixels) to a target counts as on it (drawn).
const ON_LINE_PX: f32 = 0.5;
/// Snap distance of the transform fields' drag handles, fraction of the
/// frame (they have no screen geometry; 0.75 % is about 1.5 px of drag).
pub const FIELD_SNAP: f32 = 0.0075;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Vertical lines (x positions).
    X,
    /// Horizontal lines (y positions).
    Y,
}

/// What a guide line is: decides its label and, on a tie, which one wins
/// (earlier variants first).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Centre,
    Edge,
    Safe,
    Third,
    Layer,
}

/// A guide line at `pos` (canvas fraction) across the frame.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Line {
    pub axis: Axis,
    pub pos: f32,
    pub kind: Kind,
}

/// Where things snap to, per axis.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Targets {
    pub x: Vec<(f32, Kind)>,
    pub y: Vec<(f32, Kind)>,
}

impl Targets {
    /// The frame's own guides: centre, edges, safe margin and thirds.
    pub fn frame() -> Self {
        let one = [
            (0.5, Kind::Centre),
            (0.0, Kind::Edge),
            (1.0, Kind::Edge),
            (SAFE_MARGIN, Kind::Safe),
            (1.0 - SAFE_MARGIN, Kind::Safe),
            (1.0 / 3.0, Kind::Third),
            (2.0 / 3.0, Kind::Third),
        ];
        Self { x: one.to_vec(), y: one.to_vec() }
    }

    /// Adds another layer's edges and centre (`[x, y, w, h]`, canvas fractions).
    pub fn with_layer(mut self, r: [f32; 4]) -> Self {
        for (axis, (start, len)) in [(&mut self.x, (r[0], r[2])), (&mut self.y, (r[1], r[3]))] {
            axis.extend([start, start + len / 2.0, start + len].map(|v| (v, Kind::Layer)));
        }
        self
    }

    fn axis(&self, axis: Axis) -> &[(f32, Kind)] {
        match axis {
            Axis::X => &self.x,
            Axis::Y => &self.y,
        }
    }
}

/// The left / centre / right (or top / centre / bottom) of a rectangle.
fn features(r: [f32; 4], axis: Axis) -> [f32; 3] {
    let (s, l) = match axis {
        Axis::X => (r[0], r[2]),
        Axis::Y => (r[1], r[3]),
    };
    [s, s + l / 2.0, s + l]
}

/// Snapping for one drag: the targets, the threshold in canvas fractions
/// (from [`SNAP_PX`] at the size the canvas is drawn) and whether it is on.
#[derive(Clone, Debug)]
pub struct Snapper {
    targets: Targets,
    /// Threshold per axis, canvas fractions.
    threshold: [f32; 2],
    enabled: bool,
}

impl Snapper {
    /// `canvas` is where the whole canvas lies on screen (the virtual canvas
    /// under a zoom), so the threshold is [`SNAP_PX`] screen pixels.
    pub fn new(targets: Targets, canvas: Rect, enabled: bool) -> Self {
        let threshold = [SNAP_PX / canvas.width().max(1.0), SNAP_PX / canvas.height().max(1.0)];
        Self { targets, threshold, enabled }
    }

    /// A snapper with a threshold given in canvas fractions (the transform fields).
    pub fn with_threshold(targets: Targets, threshold: f32, enabled: bool) -> Self {
        Self { targets, threshold: [threshold; 2], enabled }
    }

    fn threshold(&self, axis: Axis) -> f32 {
        self.threshold[axis as usize]
    }

    /// The shift that puts the nearest of `features` on a target within the
    /// threshold (0 when none is, or snapping is off).
    pub fn shift(&self, axis: Axis, features: &[f32]) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        let mut best: Option<(f32, Kind, f32)> = None;
        for &f in features {
            for &(t, kind) in self.targets.axis(axis) {
                let d = t - f;
                if d.abs() > self.threshold(axis) {
                    continue;
                }
                let better = match best {
                    None => true,
                    Some((bd, bk, _)) => d.abs() < bd - 1e-6 || ((d.abs() - bd).abs() <= 1e-6 && kind < bk),
                };
                if better {
                    best = Some((d.abs(), kind, d));
                }
            }
        }
        best.map_or(0.0, |b| b.2)
    }

    /// The shift `[dx, dy]` that snaps a rectangle being moved.
    pub fn snap_rect(&self, r: [f32; 4]) -> [f32; 2] {
        [self.shift(Axis::X, &features(r, Axis::X)), self.shift(Axis::Y, &features(r, Axis::Y))]
    }

    /// A point (a dragged corner) snapped on both axes.
    pub fn snap_point(&self, p: [f32; 2]) -> [f32; 2] {
        [p[0] + self.shift(Axis::X, &[p[0]]), p[1] + self.shift(Axis::Y, &[p[1]])]
    }

    /// The factor that snaps a rectangle being scaled about `center`: the
    /// edge nearest a target (screen distance) lands on it. `r` is the
    /// rectangle at the unsnapped scale; the result multiplies its size
    /// about `center` (1 = no snap). Edges through the centre can't move and
    /// are ignored.
    pub fn snap_scale(&self, center: [f32; 2], r: [f32; 4]) -> f32 {
        if !self.enabled {
            return 1.0;
        }
        let mut best: Option<(f32, f32)> = None;
        for axis in [Axis::X, Axis::Y] {
            let c = center[axis as usize];
            let [a, _, b] = features(r, axis);
            for e in [a, b] {
                let arm = e - c;
                if arm.abs() < 1e-4 {
                    continue;
                }
                for &(t, _) in self.targets.axis(axis) {
                    let d = (t - e).abs();
                    let k = (t - c) / arm;
                    // In threshold units, so the axes compare as screen pixels.
                    let score = d / self.threshold(axis);
                    if score <= 1.0 && k > 0.0 && best.is_none_or(|(s, _)| score < s) {
                        best = Some((score, k));
                    }
                }
            }
        }
        best.map_or(1.0, |b| b.1)
    }

    /// The guide lines a rectangle sits on (to draw while snapped).
    pub fn lines(&self, r: [f32; 4]) -> Vec<Line> {
        self.lines_on(Axis::X, &features(r, Axis::X))
            .into_iter()
            .chain(self.lines_on(Axis::Y, &features(r, Axis::Y)))
            .collect()
    }

    /// The guide lines `features` on one axis sit on: at most one per
    /// position, the frame's own kinds before layers.
    pub fn lines_on(&self, axis: Axis, features: &[f32]) -> Vec<Line> {
        if !self.enabled {
            return vec![];
        }
        let eps = self.threshold(axis) * ON_LINE_PX / SNAP_PX;
        let mut out: Vec<Line> = vec![];
        for &f in features {
            let hit = self.targets.axis(axis).iter().filter(|(t, _)| (t - f).abs() <= eps).min_by(|a, b| a.1.cmp(&b.1));
            if let Some(&(pos, kind)) = hit
                && !out.iter().any(|l| (l.pos - pos).abs() <= eps)
            {
                out.push(Line { axis, pos, kind });
            }
        }
        out
    }
}

/// The label drawn next to a guide: what it is and, where it says
/// something, its distance from the frame's top / left edge in project
/// pixels. Edges need none.
pub fn label(line: &Line, canvas_px: [u32; 2]) -> Option<String> {
    let size = match line.axis {
        Axis::X => canvas_px[0],
        Axis::Y => canvas_px[1],
    } as f32;
    let px = (line.pos * size).round() as i64;
    let name = match line.kind {
        Kind::Edge => return None,
        Kind::Centre => "centre",
        Kind::Safe => "safe 5%",
        Kind::Third if line.pos < 0.5 => "1/3",
        Kind::Third => "2/3",
        Kind::Layer => "layer",
    };
    Some(format!("{name} · {px} px"))
}

/// Draws `lines` over the preview: `screen` is the visible preview, `canvas`
/// where the whole canvas lies (the virtual canvas under a zoom).
pub fn paint(
    ui: &egui::Ui,
    theme: &crate::theme::Theme,
    screen: Rect,
    canvas: Rect,
    lines: &[Line],
    canvas_px: [u32; 2],
) {
    if lines.is_empty() {
        return;
    }
    let painter = ui.painter_at(screen);
    let (primary, on_primary) = (theme.primary(), theme.roles.on_fill);
    let ppp = ui.ctx().pixels_per_point();
    let stroke = Stroke::new(1.0 / ppp, theme.overlay.accent);
    let font = egui::FontId::proportional(crate::style::TEXT_MICRO);
    for l in lines {
        let (a, b, anchor) = match l.axis {
            Axis::X => {
                let x = crate::pixels::stroke_center(canvas.left() + l.pos * canvas.width(), 1.0, ppp);
                (Pos2::new(x, screen.top()), Pos2::new(x, screen.bottom()), Pos2::new(x + 4.0, screen.top() + 4.0))
            }
            Axis::Y => {
                let y = crate::pixels::stroke_center(canvas.top() + l.pos * canvas.height(), 1.0, ppp);
                (Pos2::new(screen.left(), y), Pos2::new(screen.right(), y), Pos2::new(screen.left() + 4.0, y + 3.0))
            }
        };
        if !screen.expand(1.0).contains(a.lerp(b, 0.5)) {
            continue;
        }
        painter.line_segment([a, b], stroke);
        if let Some(text) = label(l, canvas_px) {
            let galley = painter.layout_no_wrap(text, font.clone(), on_primary);
            let r = Rect::from_min_size(anchor, galley.size()).expand2(Vec2::new(3.0, 1.0));
            painter.rect_filled(r, 2.0, primary);
            painter.galley(anchor, galley, on_primary);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 960×540 preview: 6 px = 0.625 % across, 1.11 % down.
    fn canvas() -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::new(960.0, 540.0))
    }

    #[test]
    fn frame_targets_cover_centre_edges_safe_margin_and_thirds() {
        let t = Targets::frame();
        for v in [0.0, 0.05, 1.0 / 3.0, 0.5, 2.0 / 3.0, 0.95, 1.0] {
            assert!(t.x.iter().any(|(x, _)| (x - v).abs() < 1e-6), "{v}");
            assert!(t.y.iter().any(|(y, _)| (y - v).abs() < 1e-6), "{v}");
        }
        let t = t.with_layer([0.1, 0.2, 0.4, 0.2]);
        for v in [0.1, 0.3, 0.5] {
            assert!(t.x.iter().any(|&(x, k)| (x - v).abs() < 1e-6 && k == Kind::Layer), "{v}");
        }
        for v in [0.2, 0.3, 0.4] {
            assert!(t.y.iter().any(|&(y, k)| (y - v).abs() < 1e-6 && k == Kind::Layer), "{v}");
        }
    }

    #[test]
    fn a_moved_rectangle_snaps_its_centre_or_edges_within_the_threshold_only() {
        let s = Snapper::new(Targets::frame(), canvas(), true);
        // 0.3 wide, centre 5 px right of the frame centre: snaps back.
        let r = [0.35 + 5.0 / 960.0, 0.2, 0.3, 0.3];
        let [dx, _] = s.snap_rect(r);
        assert!((dx + 5.0 / 960.0).abs() < 1e-6, "{dx}");
        assert_eq!(s.lines([r[0] + dx, 0.2, 0.3, 0.3])[0], Line { axis: Axis::X, pos: 0.5, kind: Kind::Centre });
        // 7 px away: no snap.
        assert_eq!(s.snap_rect([0.35 + 7.0 / 960.0, 0.21, 0.3, 0.3])[0], 0.0);
        // Left edge 3 px inside the safe margin: lands on it.
        let [dx, _] = s.snap_rect([0.05 + 3.0 / 960.0, 0.4, 0.2, 0.2]);
        assert!((dx + 3.0 / 960.0).abs() < 1e-6);
        // Vertical: bottom 4 px under the lower third.
        let [_, dy] = s.snap_rect([0.4, 2.0 / 3.0 - 0.25 + 4.0 / 540.0, 0.2, 0.25]);
        assert!((dy + 4.0 / 540.0).abs() < 1e-6, "{dy}");
    }

    #[test]
    fn the_threshold_is_screen_pixels_at_the_current_zoom() {
        // A 2× zoom draws the canvas twice as big: the same 5 px is half the fraction.
        let zoomed = Rect::from_min_size(Pos2::new(-960.0, -540.0), Vec2::new(1920.0, 1080.0));
        let s = Snapper::new(Targets::frame(), zoomed, true);
        let off = 5.0 / 1920.0;
        assert!((s.shift(Axis::X, &[0.5 + off]) + off).abs() < 1e-6);
        // 5 px at the unzoomed size is 10 px zoomed: too far.
        assert_eq!(s.shift(Axis::X, &[0.5 + 5.0 / 960.0]), 0.0);
    }

    #[test]
    fn alt_or_the_toggle_turns_snapping_off() {
        let s = Snapper::new(Targets::frame(), canvas(), false);
        assert_eq!(s.snap_rect([0.351, 0.351, 0.3, 0.3]), [0.0, 0.0]);
        assert_eq!(s.snap_point([0.499, 0.501]), [0.499, 0.501]);
        assert_eq!(s.snap_scale([0.5, 0.5], [0.049, 0.049, 0.902, 0.902]), 1.0);
        assert!(s.lines([0.0, 0.0, 1.0, 1.0]).is_empty());
    }

    #[test]
    fn nearest_target_wins_and_frame_guides_beat_layers_on_a_tie() {
        let t = Targets::frame().with_layer([0.5, 0.1, 0.2, 0.2]);
        let s = Snapper::new(t, canvas(), true);
        // The layer's left edge is at the frame centre: the centre kind is drawn.
        let lines = s.lines_on(Axis::X, &[0.5]);
        assert_eq!(lines, vec![Line { axis: Axis::X, pos: 0.5, kind: Kind::Centre }]);
        // The layer's centre (0.6) is nearer than the frame centre.
        let dx = s.shift(Axis::X, &[0.597]);
        assert!((dx - 0.003).abs() < 1e-6, "{dx}");
    }

    #[test]
    fn snapped_points_and_other_layers() {
        let s = Snapper::new(Targets::frame().with_layer([0.6, 0.6, 0.3, 0.3]), canvas(), true);
        let p = s.snap_point([0.9 - 2.0 / 960.0, 0.3]);
        assert!((p[0] - 0.9).abs() < 1e-6 && p[1] == 0.3, "{p:?}");
        assert_eq!(s.lines_on(Axis::X, &[p[0]])[0].kind, Kind::Layer);
    }

    #[test]
    fn scaling_snaps_the_nearest_edge_about_the_centre() {
        let s = Snapper::new(Targets::frame(), canvas(), true);
        // Centred, 0.894 wide: the edges are 2.5 px from the safe margin.
        let w = 0.9 - 5.0 / 960.0;
        let k = s.snap_scale([0.5, 0.5], [0.5 - w / 2.0, 0.4, w, 0.2]);
        assert!(((0.5 - w / 2.0 * k) - 0.05).abs() < 1e-5, "{k}");
        // Nothing near: unchanged.
        assert_eq!(s.snap_scale([0.5, 0.5], [0.3, 0.42, 0.4, 0.16]), 1.0);
        // An off-centre picture: its right edge (2 px short) lands on the right third.
        let e = 2.0 / 3.0 - 0.002;
        let k = s.snap_scale([0.2, 0.2], [0.1, 0.1, e - 0.1, 0.2]);
        assert!((0.2 + (e - 0.2) * k - 2.0 / 3.0).abs() < 1e-5, "{k}");
    }

    #[test]
    fn labels_name_the_guide_and_its_distance() {
        let l = |pos, kind| Line { axis: Axis::X, pos, kind };
        assert_eq!(label(&l(0.5, Kind::Centre), [1920, 1080]).unwrap(), "centre · 960 px");
        assert_eq!(label(&l(0.05, Kind::Safe), [1920, 1080]).unwrap(), "safe 5% · 96 px");
        assert_eq!(label(&l(2.0 / 3.0, Kind::Third), [1920, 1080]).unwrap(), "2/3 · 1280 px");
        assert_eq!(label(&l(0.0, Kind::Edge), [1920, 1080]), None);
        let y = Line { axis: Axis::Y, pos: 1.0 / 3.0, kind: Kind::Third };
        assert_eq!(label(&y, [1080, 1920]).unwrap(), "1/3 · 640 px");
    }
}

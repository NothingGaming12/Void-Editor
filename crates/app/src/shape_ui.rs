//! Shapes on the preview: pick, move and resize them directly.
//!
//! Click a shape's outline (or its fill) to select it; the selected shapes at
//! the playhead get a bounding box. Drag inside to move (all selected shapes
//! together), drag a corner or an edge handle of a box to resize it, drag
//! the end points of a line or arrow. Every drag snaps to the same smart
//! guides as the other on-canvas tools (Alt skips them) and is applied live,
//! one undo step per gesture (`EditorApp::apply_live`).
//!
//! The maths is pure ([`dragged`], [`hit`], [`grips`]) and unit-tested.

use crate::app::EditorApp;
use crate::guides::{Axis, Line, Snapper};
use crate::preview_handles::Side;
use egui::{CursorIcon, Pos2, Rect, Stroke, StrokeKind, Vec2};
use void_core::{ClipId, Project, ShapeClip, ShapeKind, Time, TrackKind};

/// Handle size and grab distance (screen px).
const HANDLE: f32 = 8.0;
const GRAB: f32 = 11.0;
/// Smallest side of a box (canvas fractions).
const MIN_SIDE: f32 = void_core::MIN_SHAPE_SIDE;

/// What a drag grabbed.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Grip {
    /// The shape itself (and the other selected shapes): move.
    Move,
    /// The start point of a line or arrow.
    A,
    /// The end point (the arrowhead).
    B,
    /// A corner of a box: 0 top left, 1 top right, 2 bottom left, 3 bottom right.
    Corner(u8),
    /// The middle of a box's edge.
    Edge(Side),
}

/// A shape drag in progress.
#[derive(Clone, Debug)]
pub struct ShapeDrag {
    pub grip: Grip,
    /// The shape the grip belongs to (the one resized).
    pub primary: ClipId,
    /// Every dragged shape with its points when the drag started.
    pub starts: Vec<(ClipId, [f32; 2], [f32; 2])>,
    pub start_pointer: Pos2,
}

/// New points for each dragged shape.
pub type Points = Vec<(ClipId, [f32; 2], [f32; 2])>;

fn frac(p: Pos2, canvas: Rect) -> [f32; 2] {
    [(p.x - canvas.left()) / canvas.width(), (p.y - canvas.top()) / canvas.height()]
}

fn screen(p: [f32; 2], canvas: Rect) -> Pos2 {
    canvas.min + Vec2::new(p[0] * canvas.width(), p[1] * canvas.height())
}

/// The box `[x0, y0, x1, y1]` holding both points.
fn extent(a: [f32; 2], b: [f32; 2]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]
}

/// The screen rectangle holding a shape's points.
pub fn screen_bounds(s: &ShapeClip, canvas: Rect) -> Rect {
    Rect::from_two_pos(screen(s.a, canvas), screen(s.b, canvas))
}

/// Where the handles of `s` sit (screen): the two ends of a line, or the
/// four corners and four edge middles of a box.
pub fn grips(s: &ShapeClip, canvas: Rect) -> Vec<(Grip, Pos2)> {
    if s.kind.is_line() {
        return vec![(Grip::A, screen(s.a, canvas)), (Grip::B, screen(s.b, canvas))];
    }
    let r = screen_bounds(s, canvas);
    let mut v = vec![
        (Grip::Corner(0), r.left_top()),
        (Grip::Corner(1), r.right_top()),
        (Grip::Corner(2), r.left_bottom()),
        (Grip::Corner(3), r.right_bottom()),
    ];
    for side in Side::ALL {
        let p = match side {
            Side::Left => r.left_center(),
            Side::Top => r.center_top(),
            Side::Right => r.right_center(),
            Side::Bottom => r.center_bottom(),
        };
        v.push((Grip::Edge(side), p));
    }
    v
}

/// The handle of `s` within grabbing distance of `p`.
pub fn grip_at(s: &ShapeClip, canvas: Rect, p: Pos2) -> Option<Grip> {
    grips(s, canvas).into_iter().find(|(_, g)| g.distance(p) <= GRAB).map(|(g, _)| g)
}

/// How far from an outline a click still grabs a box (screen px, beyond half
/// the stroke), and the least reach either side of a line or arrow.
const OUTLINE_TOL: f32 = 12.0;
const LINE_TOL: f32 = 10.0;
/// Slack at the edge of a filled shape.
const FILL_TOL: f32 = 4.0;

/// Signed distance (screen px, negative inside) from the real shape of a box.
fn box_distance(s: &ShapeClip, canvas: Rect, p: Pos2) -> f32 {
    let r = screen_bounds(s, canvas);
    let half = (r.size() / 2.0).max(Vec2::splat(1.0));
    if s.kind == ShapeKind::Ellipse {
        return (((p - r.center()) / half).length() - 1.0) * half.min_elem();
    }
    let radius = if s.kind.has_radius() { s.style.radius * half.min_elem() } else { 0.0 };
    let q = (p - r.center()).abs() - half + Vec2::splat(radius);
    q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0) - radius
}

/// Whether a click at `p` grabs the shape, in the shape's own screen space
/// (`canvas` is where the whole canvas is drawn, `canvas_px` the project size,
/// so tolerances follow any preview zoom and any aspect ratio):
/// - lines and arrows: within 10 px of the line (more for a thick one), and
///   the arrowheads count;
/// - filled boxes: anywhere inside the real shape (an ellipse's box corners
///   don't count), and a highlight box inside or on its border, never in the
///   dimmed area outside;
/// - hollow boxes (no fill or a transparent one): near the outline with a
///   generous tolerance, and anywhere inside only while `selected`.
pub fn hit(s: &ShapeClip, canvas: Rect, canvas_px: [u32; 2], p: Pos2, selected: bool) -> bool {
    // Screen pixels per project pixel.
    let k = canvas.height() / canvas_px[1].max(1) as f32;
    let stroke = s.style.outline_width * k;
    if s.kind.is_line() {
        let (a, b) = (screen(s.a, canvas), screen(s.b, canvas));
        let reach = LINE_TOL.max(stroke * 0.5 + 4.0);
        let near = |u: Pos2, v: Pos2, reach: f32| {
            let uv = v - u;
            let h = ((p - u).dot(uv) / uv.length_sq().max(1e-6)).clamp(0.0, 1.0);
            (u + uv * h).distance(p) <= reach
        };
        if near(a, b, reach) {
            return true;
        }
        if s.kind == ShapeKind::Arrow {
            // The head is wider than the shaft: its axis within its half width.
            let len = (b - a).length();
            let dir = (b - a) / len.max(1e-6);
            let hl = ((stroke * 3.5).max(14.0 * k)).min(len * 0.45);
            let reach = reach.max(hl * 0.55 + 4.0);
            return near(b - dir * hl, b, reach) || (s.style.both_ends && near(a, a + dir * hl, reach));
        }
        return false;
    }
    let sd = box_distance(s, canvas, p);
    let filled = (s.kind.has_fill() && s.style.fill[3] > 0) || s.kind == ShapeKind::Highlight;
    if filled || selected {
        sd <= if filled { FILL_TOL } else { OUTLINE_TOL + stroke * 0.5 }
    } else {
        sd.abs() <= OUTLINE_TOL + stroke * 0.5
    }
}

/// The topmost shape under `p` among those on screen at `t` (the selected
/// ones also count inside their bodies).
pub fn pick(
    project: &Project,
    t: Time,
    canvas: Rect,
    p: Pos2,
    selection: &std::collections::BTreeSet<ClipId>,
) -> Option<ClipId> {
    let canvas_px = [project.width, project.height];
    project
        .tracks_of(TrackKind::Video)
        .rev()
        .filter_map(|tr| tr.clip_at(t))
        .filter_map(|c| Some((c.id, c.shape.as_ref()?)))
        .find(|(id, s)| hit(s, canvas, canvas_px, p, selection.contains(id)))
        .map(|(id, _)| id)
}

/// The selected shapes on screen at `t`.
pub fn selected_at(project: &Project, selection: &std::collections::BTreeSet<ClipId>, t: Time) -> Vec<ClipId> {
    project
        .tracks_of(TrackKind::Video)
        .filter_map(|tr| tr.clip_at(t))
        .filter(|c| c.is_shape() && selection.contains(&c.id))
        .map(|c| c.id)
        .collect()
}

/// New points for the dragged shapes with the pointer at `p`, snapped to
/// `snap`'s guides, and the guide lines the result sits on.
pub fn dragged(d: &ShapeDrag, p: Pos2, canvas: Rect, snap: &Snapper) -> (Points, Vec<Line>) {
    let n = frac(p, canvas);
    let primary = d.starts.iter().find(|s| s.0 == d.primary).or(d.starts.first());
    let Some(&(_, pa, pb)) = primary else { return (vec![], vec![]) };
    match d.grip {
        Grip::Move => {
            let delta = frac(p, canvas);
            let origin = frac(d.start_pointer, canvas);
            let (mut dx, mut dy) = (delta[0] - origin[0], delta[1] - origin[1]);
            // Snap the group's box.
            let union = d.starts.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |u, (_, a, b)| {
                let e = extent(*a, *b);
                [u[0].min(e[0]), u[1].min(e[1]), u[2].max(e[2]), u[3].max(e[3])]
            });
            let moved = [union[0] + dx, union[1] + dy, union[2] - union[0], union[3] - union[1]];
            let [sx, sy] = snap.snap_rect(moved);
            dx += sx;
            dy += sy;
            let lines = snap.lines([union[0] + dx, union[1] + dy, union[2] - union[0], union[3] - union[1]]);
            let pts = d.starts.iter().map(|&(id, a, b)| (id, [a[0] + dx, a[1] + dy], [b[0] + dx, b[1] + dy])).collect();
            (pts, lines)
        }
        Grip::A | Grip::B => {
            let q = snap.snap_point(n);
            let (a, b) = if d.grip == Grip::A { (q, pb) } else { (pa, q) };
            let rect = [q[0], q[1], 0.0, 0.0];
            (vec![(d.primary, a, b)], snap.lines(rect))
        }
        Grip::Corner(i) => {
            let e = extent(pa, pb);
            // The corner opposite the grabbed one stays put.
            let fixed = [if i % 2 == 0 { e[2] } else { e[0] }, if i < 2 { e[3] } else { e[1] }];
            let q = snap.snap_point(n);
            let q = [
                if q[0] >= fixed[0] { q[0].max(fixed[0] + MIN_SIDE) } else { q[0].min(fixed[0] - MIN_SIDE) },
                if q[1] >= fixed[1] { q[1].max(fixed[1] + MIN_SIDE) } else { q[1].min(fixed[1] - MIN_SIDE) },
            ];
            let lines = snap.lines_on(Axis::X, &[q[0]]).into_iter().chain(snap.lines_on(Axis::Y, &[q[1]])).collect();
            (vec![(d.primary, fixed, q)], lines)
        }
        Grip::Edge(side) => {
            let mut e = extent(pa, pb);
            let (axis, v, slot, opposite) = match side {
                Side::Left => (Axis::X, n[0], 0, 2),
                Side::Right => (Axis::X, n[0], 2, 0),
                Side::Top => (Axis::Y, n[1], 1, 3),
                Side::Bottom => (Axis::Y, n[1], 3, 1),
            };
            let v = v + snap.shift(axis, &[v]);
            let sign = if slot < 2 { -1.0 } else { 1.0 };
            e[slot] = if sign < 0.0 { v.min(e[opposite] - MIN_SIDE) } else { v.max(e[opposite] + MIN_SIDE) };
            let lines = snap.lines_on(axis, &[e[slot]]);
            (vec![(d.primary, [e[0], e[1]], [e[2], e[3]])], lines)
        }
    }
}

/// Handle shape interaction for the selected shapes and draw them. Called
/// from `preview_handles::show` once it knows which response owns the
/// pointer: returns `true` when the pointer press at `press` started or is
/// continuing a shape drag (the layer code then leaves it alone).
pub fn interact(
    app: &mut EditorApp,
    ui: &egui::Ui,
    resp: &egui::Response,
    canvas: Rect,
    t: Time,
    project: &Project,
) -> bool {
    let selected = selected_at(project, &app.selection, t);
    let single = (selected.len() == 1).then(|| selected[0]);
    let shape_of = |id: ClipId| project.clip(id).and_then(|(_, c)| c.shape.clone());
    let grip_under = |p: Pos2| single.and_then(shape_of).and_then(|s| grip_at(&s, canvas, p));

    // Cursor feedback.
    if app.tools.shape_drag.is_none()
        && let Some(p) = resp.hover_pos()
    {
        let icon = match grip_under(p) {
            Some(Grip::Corner(0 | 3)) => Some(CursorIcon::ResizeNwSe),
            Some(Grip::Corner(_)) => Some(CursorIcon::ResizeNeSw),
            Some(Grip::Edge(s)) if s.horizontal() => Some(CursorIcon::ResizeHorizontal),
            Some(Grip::Edge(_)) => Some(CursorIcon::ResizeVertical),
            Some(_) => Some(CursorIcon::Crosshair),
            None if pick(project, t, canvas, p, &app.selection).is_some() => Some(CursorIcon::Move),
            None => None,
        };
        if let Some(i) = icon {
            ui.ctx().set_cursor_icon(i);
        }
    }

    if resp.drag_started()
        && let Some(p) = resp.interact_pointer_pos()
    {
        let target = match (grip_under(p), pick(project, t, canvas, p, &app.selection)) {
            (Some(g), _) => single.map(|id| (id, g)),
            (None, Some(id)) => {
                if !app.selection.contains(&id) {
                    app.selection = [id].into_iter().collect();
                }
                Some((id, Grip::Move))
            }
            _ => None,
        };
        if let Some((primary, grip)) = target {
            let ids = if grip == Grip::Move { selected_at(project, &app.selection, t) } else { vec![primary] };
            let starts = ids.iter().filter_map(|id| Some((*id, shape_of(*id)?.a, shape_of(*id)?.b))).collect();
            app.tools.shape_drag = Some(ShapeDrag { grip, primary, starts, start_pointer: p });
        }
    }

    let mut active = app.tools.shape_drag.is_some();
    if let Some(d) = app.tools.shape_drag.clone()
        && let Some(p) = resp.interact_pointer_pos().or(resp.hover_pos())
    {
        let done = resp.drag_stopped() || !ui.input(|i| i.pointer.any_down());
        let snap = Snapper::new(
            crate::preview_handles::guide_targets(app, project, t, Some(d.primary)),
            canvas,
            crate::preview_handles::guides_on(&app.settings, ui),
        );
        let (points, lines) = dragged(&d, p, canvas, &snap);
        let mut edited = app.project.clone();
        for (id, a, b) in points {
            if let Some(mut s) = shape_of(id) {
                (s.a, s.b) = (a, b);
                edited.set_shape(id, s);
            }
        }
        if d.grip == Grip::Move {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }
        let label = if d.grip == Grip::Move { "Move shape" } else { "Resize shape" };
        app.apply_live(label, edited, done);
        app.tools.guide_lines = if done { vec![] } else { lines };
        if done {
            app.tools.shape_drag = None;
            active = false;
        }
    }
    active
}

/// Draw the bounding boxes and handles of the selected shapes at `t`.
pub fn paint(app: &EditorApp, ui: &egui::Ui, screen_rect: Rect, canvas: Rect, t: Time) {
    let project = &app.project;
    let selected = selected_at(project, &app.selection, t);
    let roles = &app.theme.overlay;
    let painter = ui.painter_at(screen_rect.expand(HANDLE));
    for id in &selected {
        let Some(s) = project.clip(*id).and_then(|(_, c)| c.shape.as_ref()) else { continue };
        let r = screen_bounds(s, canvas);
        if !s.kind.is_line() {
            painter.rect_stroke(r, 0.0, Stroke::new(1.5, roles.accent), StrokeKind::Middle);
        } else {
            painter.line_segment([screen(s.a, canvas), screen(s.b, canvas)], Stroke::new(1.0, roles.accent));
        }
        if selected.len() == 1 {
            for (_, p) in grips(s, canvas) {
                let h = Rect::from_center_size(p, Vec2::splat(HANDLE));
                painter.rect_filled(h, 1.0, roles.accent);
                painter.rect_stroke(h, 1.0, Stroke::new(1.0, roles.letterbox), StrokeKind::Outside);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{ShapeStyle, Time};

    fn canvas() -> Rect {
        Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(1000.0, 500.0))
    }

    fn snap_off() -> Snapper {
        Snapper::new(crate::guides::Targets::frame(), canvas(), false)
    }

    fn at(f: [f32; 2]) -> Pos2 {
        screen(f, canvas())
    }

    fn drag(grip: Grip, a: [f32; 2], b: [f32; 2], from: [f32; 2]) -> ShapeDrag {
        ShapeDrag { grip, primary: 7, starts: vec![(7, a, b), (8, [0.0, 0.0], [0.1, 0.1])], start_pointer: at(from) }
    }

    #[test]
    fn move_shifts_every_dragged_shape_by_the_pointer() {
        let d = drag(Grip::Move, [0.4, 0.4], [0.6, 0.6], [0.5, 0.5]);
        let (pts, _) = dragged(&d, at([0.55, 0.45]), canvas(), &snap_off());
        assert_eq!(pts.len(), 2);
        let (_, a, b) = pts[0];
        assert!((a[0] - 0.45).abs() < 1e-5 && (a[1] - 0.35).abs() < 1e-5, "{a:?}");
        assert!((b[0] - 0.65).abs() < 1e-5 && (b[1] - 0.55).abs() < 1e-5, "{b:?}");
        assert!((pts[1].1[0] - 0.05).abs() < 1e-5, "the other shape moves by the same amount");
    }

    #[test]
    fn corners_and_edges_resize_a_box_and_keep_the_opposite_side() {
        let d = drag(Grip::Corner(3), [0.4, 0.4], [0.6, 0.6], [0.6, 0.6]);
        let (pts, _) = dragged(&d, at([0.8, 0.9]), canvas(), &snap_off());
        let e = extent(pts[0].1, pts[0].2);
        assert!((e[0] - 0.4).abs() < 1e-5 && (e[1] - 0.4).abs() < 1e-5);
        assert!((e[2] - 0.8).abs() < 1e-5 && (e[3] - 0.9).abs() < 1e-5);
        // Dragging a corner past its opposite flips the box but never collapses it.
        let (pts, _) = dragged(&d, at([0.4, 0.4]), canvas(), &snap_off());
        let e = extent(pts[0].1, pts[0].2);
        assert!(e[2] - e[0] >= MIN_SIDE - 1e-6 && e[3] - e[1] >= MIN_SIDE - 1e-6);
        // An edge moves one side only.
        let d = drag(Grip::Edge(Side::Left), [0.4, 0.4], [0.6, 0.6], [0.4, 0.5]);
        let (pts, _) = dragged(&d, at([0.25, 0.9]), canvas(), &snap_off());
        let e = extent(pts[0].1, pts[0].2);
        assert!((e[0] - 0.25).abs() < 1e-5 && (e[1] - 0.4).abs() < 1e-5 && (e[2] - 0.6).abs() < 1e-5);
        let (pts, _) = dragged(&d, at([0.9, 0.5]), canvas(), &snap_off());
        let e = extent(pts[0].1, pts[0].2);
        assert!(e[2] - e[0] >= MIN_SIDE - 1e-6, "an edge stops before the opposite one");
    }

    #[test]
    fn line_ends_move_one_point() {
        let d = drag(Grip::B, [0.2, 0.5], [0.8, 0.5], [0.8, 0.5]);
        let (pts, _) = dragged(&d, at([0.7, 0.2]), canvas(), &snap_off());
        assert_eq!(pts.len(), 1);
        assert_eq!(pts[0].1, [0.2, 0.5]);
        assert!((pts[0].2[0] - 0.7).abs() < 1e-5 && (pts[0].2[1] - 0.2).abs() < 1e-5);
    }

    #[test]
    fn dragging_snaps_to_the_frame_unless_guides_are_off() {
        let on = Snapper::new(crate::guides::Targets::frame(), canvas(), true);
        // A box whose centre ends 2 px from the frame centre snaps onto it.
        let d = drag(Grip::Move, [0.4, 0.4], [0.6, 0.6], [0.5, 0.5]);
        let p = at([0.5, 0.5]) + Vec2::new(2.0, 2.0);
        let (pts, lines) = dragged(&d, p, canvas(), &on);
        let cx = (pts[0].1[0] + pts[0].2[0]) / 2.0;
        assert!((cx - 0.5).abs() < 1e-4, "{cx}");
        assert!(!lines.is_empty());
        let (pts, lines) = dragged(&d, p, canvas(), &snap_off());
        assert!((pts[0].1[0] - 0.4).abs() > 1e-4 && lines.is_empty());
    }

    fn shape(kind: ShapeKind, fill: bool) -> ShapeClip {
        let mut s = ShapeClip::new(kind);
        if fill {
            s.style = ShapeStyle { fill: [255, 0, 0, 128], ..s.style };
        }
        s
    }

    const PX: [u32; 2] = [1920, 1080];

    fn hit_at(s: &ShapeClip, f: [f32; 2], selected: bool) -> bool {
        hit(s, canvas(), PX, at(f), selected)
    }

    #[test]
    fn filled_shapes_are_grabbed_anywhere_inside_their_real_shape() {
        let filled = shape(ShapeKind::Rectangle, true);
        assert!(hit_at(&filled, [0.5, 0.5], false) && hit_at(&filled, [0.36, 0.36], false));
        assert!(!hit_at(&filled, [0.2, 0.2], false) && !hit_at(&filled, [0.8, 0.5], false));
        let ell = shape(ShapeKind::Ellipse, true);
        assert!(hit_at(&ell, [0.5, 0.5], false) && hit_at(&ell, [0.5, 0.36], false));
        assert!(!hit_at(&ell, [0.36, 0.36], false), "the corner of an ellipse's box is not the ellipse");
        let mut round = shape(ShapeKind::RoundedRect, true);
        round.style.radius = 1.0;
        assert!(!hit_at(&round, [0.351, 0.351], false), "a rounded corner is cut off");
        assert!(hit_at(&round, [0.5, 0.36], false));
        // A transparent fill counts as hollow.
        let mut clear = shape(ShapeKind::Rectangle, true);
        clear.style.fill[3] = 0;
        assert!(!hit_at(&clear, [0.5, 0.5], false));
    }

    #[test]
    fn hollow_shapes_grab_on_the_outline_and_inside_only_when_selected() {
        let hollow = shape(ShapeKind::Rectangle, false);
        let edge = at([0.35, 0.5]);
        for dx in [-11.0, 0.0, 11.0] {
            assert!(hit(&hollow, canvas(), PX, edge + Vec2::new(dx, 0.0), false), "{dx}");
        }
        assert!(!hit(&hollow, canvas(), PX, edge + Vec2::new(-40.0, 0.0), false), "far outside");
        assert!(!hit_at(&hollow, [0.5, 0.5], false), "inside an unselected hollow box falls through");
        assert!(hit_at(&hollow, [0.5, 0.5], true), "but not once it is selected");
        assert!(!hit_at(&hollow, [0.1, 0.1], true), "outside is never part of it");
        let ell = shape(ShapeKind::Ellipse, false);
        assert!(hit_at(&ell, [0.5, 0.35], false) && !hit_at(&ell, [0.5, 0.5], false));
        assert!(hit_at(&ell, [0.5, 0.5], true));
        assert!(!hit_at(&ell, [0.36, 0.36], true), "the corner of an ellipse's box, even selected");
    }

    #[test]
    fn highlight_boxes_grab_by_border_and_inside_never_the_dimmed_area() {
        let hl = shape(ShapeKind::Highlight, false);
        assert!(hit_at(&hl, [0.5, 0.5], false) && hit_at(&hl, [0.35, 0.5], false));
        assert!(!hit_at(&hl, [0.1, 0.1], true) && !hit_at(&hl, [0.9, 0.5], true));
    }

    #[test]
    fn lines_have_at_least_ten_pixels_either_side_and_the_head_counts() {
        let mut l = shape(ShapeKind::Line, false);
        l.style.outline_width = 1.0;
        let mid = at([0.5, 0.5]);
        for dy in [-10.0, 9.0] {
            assert!(hit(&l, canvas(), PX, mid + Vec2::new(0.0, dy), false), "{dy}");
        }
        assert!(!hit(&l, canvas(), PX, mid + Vec2::new(0.0, 16.0), false));
        assert!(!hit_at(&l, [0.9, 0.5], false), "past the end");
        // The same at another preview size and zoom: pixels, not fractions.
        let small = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(200.0, 100.0));
        assert!(hit(&l, small, PX, small.min + Vec2::new(100.0, 59.0), false));
        let zoomed = Rect::from_min_size(Pos2::new(-3000.0, -1500.0), Vec2::new(8000.0, 4000.0));
        assert!(hit(&l, zoomed, PX, zoomed.min + Vec2::new(4000.0, 2009.0), false));
        assert!(!hit(&l, zoomed, PX, zoomed.min + Vec2::new(4000.0, 2030.0), false));
        // The arrowhead is wider than the shaft: a point beside the head hits the arrow, not the line.
        let mut a = shape(ShapeKind::Arrow, false);
        a.style.outline_width = 12.0;
        let mut plain = a.clone();
        plain.kind = ShapeKind::Line;
        let beside_head = at([0.69, 0.5]) + Vec2::new(0.0, 12.0);
        assert!(hit(&a, canvas(), PX, beside_head, false));
        assert!(!hit(&plain, canvas(), PX, beside_head, false));
    }

    #[test]
    fn vertical_projects_use_their_own_aspect() {
        // A 1080x1920 project drawn 270 px wide: the preview is 270 x 480.
        let c = Rect::from_min_size(Pos2::ZERO, Vec2::new(270.0, 480.0));
        let mut l = shape(ShapeKind::Line, false);
        l.style.outline_width = 1.0;
        let mid = c.min + Vec2::new(135.0, 240.0);
        assert!(hit(&l, c, [1080, 1920], mid + Vec2::new(0.0, 9.0), false));
        assert!(!hit(&l, c, [1080, 1920], mid + Vec2::new(0.0, 20.0), false));
        let f = shape(ShapeKind::Ellipse, true);
        assert!(hit(&f, c, [1080, 1920], mid, false));
        assert!(!hit(&f, c, [1080, 1920], c.min + Vec2::new(0.36 * 270.0, 0.36 * 480.0), false));
    }

    #[test]
    fn the_topmost_overlapping_shape_wins_and_selected_hollow_ones_count_inside() {
        use void_core::{Project, Rational};
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let t = Time::ZERO;
        let secs = Time::from_seconds(2.0);
        let low = p.add_shape(shape(ShapeKind::Rectangle, true), t, secs, 1);
        let high = p.add_shape(shape(ShapeKind::Ellipse, true), t, secs, 1);
        let none = std::collections::BTreeSet::new();
        assert_eq!(pick(&p, t, canvas(), at([0.5, 0.5]), &none), Some(high));
        // In the rectangle's corner the ellipse has nothing: the rectangle is picked.
        assert_eq!(pick(&p, t, canvas(), at([0.36, 0.36]), &none), Some(low));
        assert_eq!(pick(&p, t, canvas(), at([0.1, 0.1]), &none), None);
        // A hollow shape on top lets clicks through unless it is selected.
        let hollow = p.add_shape(shape(ShapeKind::Rectangle, false), t, secs, 1);
        assert_eq!(pick(&p, t, canvas(), at([0.5, 0.5]), &none), Some(high));
        let sel = [hollow].into_iter().collect();
        assert_eq!(pick(&p, t, canvas(), at([0.5, 0.5]), &sel), Some(hollow));
        assert_eq!(pick(&p, Time::from_seconds(3.0), canvas(), at([0.5, 0.5]), &none), None, "outside the clip's time");
    }

    #[test]
    fn handles_beat_the_body_of_the_selected_shape() {
        let b = shape(ShapeKind::Rectangle, true);
        // A corner handle sits on the body's edge: the grip is found first.
        let corner = at([0.65, 0.65]);
        assert_eq!(grip_at(&b, canvas(), corner), Some(Grip::Corner(3)));
        assert!(hit(&b, canvas(), PX, corner, true), "the body is there too: interact asks for the grip first");
        // A hollow selected box: the middle of an edge is a handle, the interior is body.
        let h = shape(ShapeKind::Rectangle, false);
        assert_eq!(grip_at(&h, canvas(), at([0.5, 0.35])), Some(Grip::Edge(Side::Top)));
        assert_eq!(grip_at(&h, canvas(), at([0.5, 0.5])), None);
        assert!(hit(&h, canvas(), PX, at([0.5, 0.5]), true));
    }

    #[test]
    fn handles_are_the_two_ends_of_a_line_and_eight_on_a_box() {
        let c = canvas();
        assert_eq!(grips(&shape(ShapeKind::Line, false), c).len(), 2);
        assert_eq!(grips(&shape(ShapeKind::RoundedRect, false), c).len(), 8);
        let b = shape(ShapeKind::Rectangle, false);
        assert_eq!(grip_at(&b, c, at([0.65, 0.65])), Some(Grip::Corner(3)));
        assert_eq!(grip_at(&b, c, at([0.5, 0.35])), Some(Grip::Edge(Side::Top)));
        assert_eq!(grip_at(&b, c, at([0.5, 0.5])), None);
        let _ = Time::ZERO;
    }
}

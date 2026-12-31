//! Move, resize and crop video/image layers on the preview.
//!
//! Click a picture to select the topmost layer under the pointer. The
//! selected layer (at the playhead) gets an outline with corner handles and,
//! for video and images, crop handles in the middle of each edge: drag
//! inside to move it, drag a corner to scale it about its centre, drag an
//! edge handle to crop that edge (the rest of the picture stays put; the
//! uncropped frame is outlined while dragging). Each drag is applied live and
//! becomes one undo step (`EditorApp::apply_live`).
//!
//! Smart guides (`guides`): moves, resizes and crops snap to the frame's
//! centre, edges, safe margin and thirds and to the other layers on screen
//! ([`snapped`]); Alt or the toolbar toggle turns that off.

use crate::app::EditorApp;
use crate::guides::{Axis, Line, Snapper, Targets};
use egui::{CursorIcon, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use std::collections::HashMap;
use void_core::{ClipId, Crop, Project, Time, TrackKind, Transform};

/// Corner handle size and grab distance (screen px).
const HANDLE: f32 = 7.0;
const GRAB: f32 = 10.0;
/// Crop handles: bars along the edge (long side, short side; screen px).
const CROP_HANDLE: [f32; 2] = [14.0, 5.0];

/// An edge of a layer's picture (crop handles).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Top,
    Right,
    Bottom,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Left, Side::Top, Side::Right, Side::Bottom];

    /// Where this edge's handle sits on a rectangle: the edge's midpoint.
    fn handle(self, r: Rect) -> Pos2 {
        match self {
            Side::Left => r.left_center(),
            Side::Top => r.center_top(),
            Side::Right => r.right_center(),
            Side::Bottom => r.center_bottom(),
        }
    }

    pub fn horizontal(self) -> bool {
        matches!(self, Side::Left | Side::Right)
    }
}

#[derive(Copy, Clone, Debug)]
pub enum DragMode {
    Move,
    /// Scale about the layer's centre (screen position).
    Scale {
        center: Pos2,
    },
    /// Crop one edge. `full` is the whole (uncropped) picture on screen,
    /// which a crop never moves.
    Crop {
        side: Side,
        full: Rect,
    },
}

#[derive(Copy, Clone, Debug)]
pub struct TransformDrag {
    clip: ClipId,
    mode: DragMode,
    start: Transform,
    start_crop: Crop,
    start_pointer: Pos2,
    /// The visible (cropped) picture and the whole picture when the drag
    /// started, canvas fractions (what smart guides snap).
    start_rect: [f32; 4],
    full: [f32; 4],
}

/// The drawn picture of a text clip: text has no source to measure, so its
/// rectangle comes from this.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct TextPlace {
    /// Canvas pixels.
    size: [f32; 2],
    /// How far it is drawn from its own position (canvas heights): texts that
    /// would cover each other are moved apart (`void_core::unstack`).
    shift: f32,
}

/// The pictures of the text clips on screen, by clip.
pub type TextSizes = HashMap<ClipId, TextPlace>;

/// The screen rectangle of a clip's visible picture (crop taken off) in a
/// preview drawn at `canvas`.
pub fn screen_rect(project: &Project, clip: ClipId, canvas: Rect, texts: &TextSizes) -> Option<Rect> {
    let (_, c) = project.clip(clip)?;
    let r = full_rect(project, clip, texts)?;
    Some(to_screen(c.crop.of_rect(r), canvas))
}

/// The screen rectangle of a clip's whole picture, ignoring its crop.
pub fn full_screen_rect(project: &Project, clip: ClipId, canvas: Rect, texts: &TextSizes) -> Option<Rect> {
    Some(to_screen(full_rect(project, clip, texts)?, canvas))
}

/// Where a clip's whole picture sits in the canvas (normalised rect).
fn full_rect(project: &Project, clip: ClipId, texts: &TextSizes) -> Option<[f32; 4]> {
    let (_, c) = project.clip(clip)?;
    let canvas_px = [project.width, project.height];
    Some(if c.is_text() {
        let place = texts.get(&clip)?;
        let drawn = Transform { y: c.transform.y + place.shift, ..c.transform };
        void_render::native_rect(place.size, canvas_px, &drawn)
    } else {
        let v = project.source(c.source)?.video.as_ref()?;
        void_render::placed_rect([v.width, v.height], canvas_px, &c.transform)
    })
}

fn to_screen(r: [f32; 4], canvas: Rect) -> Rect {
    Rect::from_min_size(
        canvas.min + Vec2::new(r[0] * canvas.width(), r[1] * canvas.height()),
        Vec2::new(r[2] * canvas.width(), r[3] * canvas.height()),
    )
}

/// A screen rectangle as canvas fractions `[x, y, w, h]`.
pub fn to_frac(r: Rect, canvas: Rect) -> [f32; 4] {
    [
        (r.left() - canvas.left()) / canvas.width(),
        (r.top() - canvas.top()) / canvas.height(),
        r.width() / canvas.width(),
        r.height() / canvas.height(),
    ]
}

/// Smart-guide targets at `t`: the frame's guides plus the visible picture
/// of every layer on screen except `except` (the one being dragged).
pub fn guide_targets(app: &EditorApp, project: &Project, t: Time, except: Option<ClipId>) -> Targets {
    let texts = text_sizes(&app.player, project, t);
    let unit = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0));
    visible_at(project, t)
        .into_iter()
        .filter(|id| Some(*id) != except)
        .filter_map(|id| screen_rect(project, id, unit, &texts))
        .fold(Targets::frame(), |acc, r| acc.with_layer(to_frac(r, unit)))
}

/// Whether smart guides snap this frame: on in the settings and Alt not held.
pub fn guides_on(settings: &crate::settings::Settings, ui: &egui::Ui) -> bool {
    settings.smart_guides && !ui.input(|i| i.modifiers.alt)
}

/// Video/image clips visible at `t`, top layer first.
fn visible_at(project: &Project, t: Time) -> Vec<ClipId> {
    project.tracks_of(TrackKind::Video).rev().filter_map(|tr| tr.clip_at(t)).map(|c| c.id).collect()
}

/// Where the text clips visible at `t` are drawn.
fn text_sizes(player: &void_engine::Player, project: &Project, t: Time) -> TextSizes {
    let shifts = player.text_shifts();
    let place = |id| {
        let shift = shifts.iter().find(|(c, _)| *c == id).map_or(0.0, |(_, s)| *s);
        Some((id, TextPlace { size: player.text_size(id)?, shift }))
    };
    visible_at(project, t).into_iter().filter_map(place).collect()
}

/// The selected layer at the playhead (topmost if several are selected).
fn selected_layer(project: &Project, selection: &std::collections::BTreeSet<ClipId>, t: Time) -> Option<ClipId> {
    visible_at(project, t).into_iter().find(|id| selection.contains(id))
}

/// Where the whole canvas lies on screen when the preview shows only `view`
/// (a window of the canvas, normalised) in `screen`.
pub fn virtual_canvas(screen: Rect, view: Option<[f32; 4]>) -> Rect {
    let Some(v) = view else { return screen };
    let size = Vec2::new(screen.width() / v[2], screen.height() / v[3]);
    Rect::from_min_size(screen.min - Vec2::new(v[0] * size.x, v[1] * size.y), size)
}

/// The transform after dragging to `p` (screen) on a preview drawn at `canvas`.
fn dragged(d: &TransformDrag, p: Pos2, canvas: Rect) -> Transform {
    let mut t = d.start;
    match d.mode {
        DragMode::Move => {
            let delta = p - d.start_pointer;
            t.x = d.start.x + delta.x / canvas.width();
            t.y = d.start.y + delta.y / canvas.height();
        }
        DragMode::Scale { center } => {
            let from = d.start_pointer.distance(center).max(1.0);
            t.scale = d.start.scale * p.distance(center) / from;
        }
        DragMode::Crop { .. } => {}
    }
    t.clamped()
}

/// The crop after dragging an edge handle to `p` (screen): the edge follows
/// the pointer by the distance it moved, as a fraction of the whole picture,
/// and stops before it meets the opposite edge. Other modes keep the crop.
fn cropped(d: &TransformDrag, p: Pos2) -> Crop {
    let DragMode::Crop { side, full } = d.mode else { return d.start_crop };
    let mut c = d.start_crop;
    let delta = p - d.start_pointer;
    let (dx, dy) = (delta.x / full.width().max(1.0), delta.y / full.height().max(1.0));
    let max = 1.0 - Crop::MIN_VISIBLE;
    match side {
        Side::Left => c.left = (c.left + dx).clamp(0.0, max - c.right),
        Side::Right => c.right = (c.right - dx).clamp(0.0, max - c.left),
        Side::Top => c.top = (c.top + dy).clamp(0.0, max - c.bottom),
        Side::Bottom => c.bottom = (c.bottom - dy).clamp(0.0, max - c.top),
    }
    c.clamped()
}

fn shifted(r: [f32; 4], dx: f32, dy: f32) -> [f32; 4] {
    [r[0] + dx, r[1] + dy, r[2], r[3]]
}

fn scaled(r: [f32; 4], c: [f32; 2], k: f32) -> [f32; 4] {
    [c[0] + (r[0] - c[0]) * k, c[1] + (r[1] - c[1]) * k, r[2] * k, r[3] * k]
}

/// [`dragged`] and [`cropped`] with smart guides: a move snaps the visible
/// picture's edges and centre, a resize the edge nearest a guide (about the
/// whole picture's centre), a crop the edge being cut. Returns the
/// transform, the crop and the guide lines the result sits on. With the
/// snapper off this is exactly the unsnapped drag.
pub fn snapped(d: &TransformDrag, p: Pos2, canvas: Rect, snap: &Snapper) -> (Transform, Crop, Vec<Line>) {
    let mut t = dragged(d, p, canvas);
    let mut c = cropped(d, p);
    let lines = match d.mode {
        DragMode::Move => {
            let r = shifted(d.start_rect, t.x - d.start.x, t.y - d.start.y);
            let [dx, dy] = snap.snap_rect(r);
            t = Transform { x: t.x + dx, y: t.y + dy, ..t }.clamped();
            snap.lines(shifted(d.start_rect, t.x - d.start.x, t.y - d.start.y))
        }
        DragMode::Scale { .. } => {
            let center = [d.full[0] + d.full[2] / 2.0, d.full[1] + d.full[3] / 2.0];
            let k0 = t.scale / d.start.scale.max(1e-6);
            let k = snap.snap_scale(center, scaled(d.start_rect, center, k0));
            t = Transform { scale: t.scale * k, ..t }.clamped();
            let r = scaled(d.start_rect, center, t.scale / d.start.scale.max(1e-6));
            let mut lines = snap.lines_on(Axis::X, &[r[0], r[0] + r[2]]);
            lines.extend(snap.lines_on(Axis::Y, &[r[1], r[1] + r[3]]));
            lines
        }
        DragMode::Crop { side, .. } => {
            let f = d.full;
            let (axis, edge, size) = match side {
                Side::Left => (Axis::X, f[0] + c.left * f[2], f[2]),
                Side::Right => (Axis::X, f[0] + (1.0 - c.right) * f[2], f[2]),
                Side::Top => (Axis::Y, f[1] + c.top * f[3], f[3]),
                Side::Bottom => (Axis::Y, f[1] + (1.0 - c.bottom) * f[3], f[3]),
            };
            let step = snap.shift(axis, &[edge]) / size.max(1e-6);
            let max = 1.0 - Crop::MIN_VISIBLE;
            match side {
                Side::Left => c.left = (c.left + step).clamp(0.0, max - c.right),
                Side::Right => c.right = (c.right - step).clamp(0.0, max - c.left),
                Side::Top => c.top = (c.top + step).clamp(0.0, max - c.bottom),
                Side::Bottom => c.bottom = (c.bottom - step).clamp(0.0, max - c.top),
            }
            c = c.clamped();
            let edge = match side {
                Side::Left => f[0] + c.left * f[2],
                Side::Right => f[0] + (1.0 - c.right) * f[2],
                Side::Top => f[1] + c.top * f[3],
                Side::Bottom => f[1] + (1.0 - c.bottom) * f[3],
            };
            snap.lines_on(axis, &[edge])
        }
    };
    (t, c, lines)
}

/// The transform fields' drag handles with smart guides: when the X (`axes[0]`)
/// or Y field is being dragged, the visible picture `r` (at transform `t`,
/// canvas fractions) snaps its edges and centre on that axis. Typed values
/// never get here, so they are kept exactly.
pub fn snap_fields(snap: &Snapper, t: Transform, r: [f32; 4], axes: [bool; 2]) -> Transform {
    let [dx, dy] = snap.snap_rect(r);
    let dx = if axes[0] { dx } else { 0.0 };
    let dy = if axes[1] { dy } else { 0.0 };
    Transform { x: t.x + dx, y: t.y + dy, ..t }.clamped()
}

/// The visible picture of `clip` (canvas fractions) in `project` at the playhead.
pub fn visible_frac(player: &void_engine::Player, project: &Project, clip: ClipId) -> Option<[f32; 4]> {
    let texts = text_sizes(player, project, player.picture_time());
    let unit = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0));
    screen_rect(project, clip, unit, &texts).map(|r| to_frac(r, unit))
}

/// Colour picking: click the preview to key out the colour under the pointer
/// (Esc cancels). The click is serviced by the app, which reads the picture.
fn eyedropper(tools: &mut crate::state::Tools, theme: &crate::theme::Theme, ui: &mut egui::Ui, screen: Rect) {
    let resp = ui.interact(screen, ui.scope_id().with("preview-eyedropper"), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
    }
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        tools.eyedropper = None;
        return;
    }
    if resp.clicked()
        && let Some(p) = resp.interact_pointer_pos()
    {
        tools.pick_request = Some([(p.x - screen.left()) / screen.width(), (p.y - screen.top()) / screen.height()]);
    }
    let painter = ui.painter_at(screen);
    let roles = &theme.overlay;
    let galley = painter.layout_no_wrap(
        "Click the colour to key out (Esc cancels)".to_string(),
        egui::FontId::proportional(11.0),
        roles.text,
    );
    let pos = screen.left_bottom() + Vec2::new(8.0, -galley.size().y - 8.0);
    painter.rect_filled(
        Rect::from_min_size(pos, galley.size()).expand(3.0),
        3.0,
        crate::theme::with_alpha(roles.letterbox, 0.7),
    );
    painter.galley(pos, galley, roles.text);
}

/// Handle interaction and draw handles over the preview picture `canvas`.
pub fn show(app: &mut EditorApp, ui: &mut egui::Ui, screen: Rect) {
    // Recording a camera take: the pointer is the focus.
    if app.tools.camera.is_some() {
        crate::camera_ui::overlay(app, ui, screen);
        return;
    }
    // The countdown before a take: the focus follows the pointer, unrecorded.
    if app.tools.countdown.is_some() {
        crate::camera_ui::countdown_overlay(app, ui, screen);
        return;
    }
    // A selected zoom block turns the paused preview into the focus editor.
    if crate::zoom_ui::editing(app) {
        crate::zoom_ui::focus_marker(app, ui, screen);
        return;
    }
    if app.tools.eyedropper.is_some() {
        eyedropper(&mut app.tools, &app.theme, ui, screen);
        return;
    }
    // A selected blur block turns the paused preview into the region editor.
    if crate::blur_ui::editing(app) {
        crate::blur_ui::show(app, ui, screen);
        return;
    }
    let t = app.player.picture_time();
    let project = app.player.project().clone();
    let resp = ui.interact(screen, ui.scope_id().with("preview-layers"), Sense::click_and_drag());
    // While a zoom is on screen, the picture shows only part of the canvas:
    // do the layer maths on the whole canvas laid out so that part fills `screen`.
    let canvas = virtual_canvas(screen, app.zoom_view());
    // Captions are drawn outside the zoom: theirs is the picture itself.
    let frame_time = app.zoom_time();
    let canvas_of = |project: &Project, id: ClipId| {
        let outside = project.clip(id).is_some_and(|(_, c)| project.outside_zoom(c, frame_time));
        if outside { screen } else { canvas }
    };
    let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
    let selected = selected_layer(&app.project, &app.selection, t);
    let texts = text_sizes(&app.player, &project, t);
    let sel_rect = selected.and_then(|id| screen_rect(&project, id, canvas_of(&project, id), &texts));
    let sel_full = selected.and_then(|id| full_screen_rect(&project, id, canvas_of(&project, id), &texts));
    // Text has no crop: its picture is only as big as the words.
    let croppable =
        selected.and_then(|id| project.clip(id)).is_some_and(|(_, c)| c.stream == void_core::StreamRef::Video);
    let corner_at = |p: Pos2| {
        sel_rect.and_then(|r| {
            [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()]
                .into_iter()
                .position(|c| c.distance(p) <= GRAB)
        })
    };
    let side_at = |p: Pos2| {
        let r = sel_rect.filter(|_| croppable)?;
        Side::ALL.into_iter().find(|s| s.handle(r).distance(p) <= GRAB)
    };

    // Cursor feedback.
    if app.tools.transform_drag.is_none()
        && let Some(p) = resp.hover_pos()
    {
        match (corner_at(p), side_at(p)) {
            (Some(0 | 3), _) => ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe),
            (Some(_), _) => ui.ctx().set_cursor_icon(CursorIcon::ResizeNeSw),
            (None, Some(s)) if s.horizontal() => ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal),
            (None, Some(_)) => ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical),
            (None, None) if sel_rect.is_some_and(|r| r.contains(p)) => ui.ctx().set_cursor_icon(CursorIcon::Grab),
            (None, None) => {}
        }
    }

    // Pick the topmost layer under the pointer. Shapes are drawn over the
    // footage (under text), so they are tried first.
    let selection = app.selection.clone();
    let pick = |p: Pos2| {
        crate::shape_ui::pick(&project, t, canvas, p, &selection).or_else(|| {
            visible_at(&project, t)
                .into_iter()
                .find(|id| screen_rect(&project, *id, canvas_of(&project, *id), &texts).is_some_and(|r| r.contains(p)))
        })
    };

    // Shapes have their own handles and drags; while one is being dragged
    // (or a drag starts on one) the layer code below stays out of it.
    let shape_active = crate::shape_ui::interact(app, ui, &resp, canvas, t, &project);
    crate::shape_ui::paint(app, ui, screen, canvas, t);

    if resp.clicked()
        && let Some(p) = pointer
    {
        match pick(p) {
            // A click on an already selected shape keeps the selection.
            Some(id) if app.selection.contains(&id) && project.clip(id).is_some_and(|(_, c)| c.is_shape()) => {}
            Some(id) => app.selection = project.with_links(&[id]).into_iter().collect(),
            None => app.selection.clear(),
        }
    }

    if !shape_active
        && resp.drag_started()
        && let Some(p) = resp.interact_pointer_pos()
    {
        // Scaling is about the whole picture's centre (the transform's), not the cropped part's.
        let target = match (selected, corner_at(p), side_at(p)) {
            (Some(id), Some(_), _) => Some((id, DragMode::Scale { center: sel_full.unwrap().center() })),
            (Some(id), None, Some(side)) => Some((id, DragMode::Crop { side, full: sel_full.unwrap() })),
            (Some(id), None, None) if sel_rect.is_some_and(|r| r.contains(p)) => Some((id, DragMode::Move)),
            _ => pick(p).map(|id| {
                app.selection = project.with_links(&[id]).into_iter().collect();
                (id, DragMode::Move)
            }),
        };
        if let Some((clip, mode)) = target
            && let Some((_, c)) = project.clip(clip)
            && (c.stream == void_core::StreamRef::Video || c.is_text())
        {
            let unit = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0));
            let (Some(start_rect), Some(full)) =
                (screen_rect(&project, clip, unit, &texts), full_screen_rect(&project, clip, unit, &texts))
            else {
                return;
            };
            // A text drawn away from its own place is dragged from where it is seen.
            let shift = texts.get(&clip).map_or(0.0, |p| p.shift);
            app.tools.transform_drag = Some(TransformDrag {
                clip,
                mode,
                start: Transform { y: c.transform.y + shift, ..c.transform },
                start_crop: c.crop,
                start_pointer: p,
                start_rect: to_frac(start_rect, unit),
                full: to_frac(full, unit),
            });
        }
    }

    if let Some(d) = app.tools.transform_drag
        && let Some(p) = resp.interact_pointer_pos().or(pointer)
    {
        let done = resp.drag_stopped() || !ui.input(|i| i.pointer.any_down());
        let canvas = canvas_of(&project, d.clip);
        let snap = Snapper::new(guide_targets(app, &project, t, Some(d.clip)), canvas, guides_on(&app.settings, ui));
        let (transform, crop, lines) = snapped(&d, p, canvas, &snap);
        let mut edited = (*project).clone();
        let label = match d.mode {
            DragMode::Move => {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                edited.set_transform(d.clip, transform);
                "Move layer"
            }
            DragMode::Scale { .. } => {
                edited.set_transform(d.clip, transform);
                "Resize layer"
            }
            DragMode::Crop { side, .. } => {
                let icon = if side.horizontal() { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical };
                ui.ctx().set_cursor_icon(icon);
                edited.set_crop(&[d.clip], crop);
                "Crop layer"
            }
        };
        app.apply_live(label, edited, done);
        app.tools.guide_lines = if done { vec![] } else { lines };
        if done {
            app.tools.transform_drag = None;
        }
    }

    // Outline and handles for the selected layer (after any change this frame).
    let project = app.player.project().clone();
    let texts = text_sizes(&app.player, &project, t);
    let sel = selected_layer(&app.project, &app.selection, t);
    if let Some(r) = sel.and_then(|id| screen_rect(&project, id, canvas_of(&project, id), &texts)) {
        let roles = &app.theme.overlay;
        let painter = ui.painter_at(screen.expand(HANDLE));
        // While cropping, the whole picture is outlined faintly: the crop's limits.
        if let Some(d) = app.tools.transform_drag
            && matches!(d.mode, DragMode::Crop { .. })
            && let Some(full) = full_screen_rect(&project, d.clip, canvas_of(&project, d.clip), &texts)
        {
            painter.rect_stroke(full, 0.0, Stroke::new(1.0, roles.text_disabled), StrokeKind::Middle);
        }
        painter.rect_stroke(r, 0.0, Stroke::new(1.5, roles.accent), StrokeKind::Middle);
        let handle = |h: Rect| {
            painter.rect_filled(h, 1.0, roles.accent);
            painter.rect_stroke(h, 1.0, Stroke::new(1.0, roles.letterbox), StrokeKind::Outside);
        };
        for c in [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()] {
            handle(Rect::from_center_size(c, Vec2::splat(HANDLE)));
        }
        if sel.and_then(|id| project.clip(id)).is_some_and(|(_, c)| c.stream == void_core::StreamRef::Video) {
            for s in Side::ALL {
                let [long, short] = CROP_HANDLE;
                let size = if s.horizontal() { Vec2::new(short, long) } else { Vec2::new(long, short) };
                handle(Rect::from_center_size(s.handle(r), size));
            }
        }
    }
    if app.tools.transform_drag.is_none() {
        app.tools.guide_lines.clear();
    }
    let canvas_px = [project.width, project.height];
    crate::guides::paint(ui, &app.theme, screen, canvas, &app.tools.guide_lines, canvas_px);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoomed_preview_maps_layers_through_the_window() {
        let screen = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(800.0, 450.0));
        assert_eq!(virtual_canvas(screen, None), screen);
        // Zoomed 2× on the lower right quarter: the whole canvas is twice the
        // size and starts up and left of the screen rect.
        let c = virtual_canvas(screen, Some([0.5, 0.5, 0.5, 0.5]));
        assert_eq!(c.size(), Vec2::new(1600.0, 900.0));
        assert_eq!(c.min, Pos2::new(10.0 - 800.0, 20.0 - 450.0));
        // The window's corner lands on the screen's corner.
        assert_eq!(c.min + Vec2::new(0.5 * c.width(), 0.5 * c.height()), screen.min);
    }

    fn project_with_image() -> (Project, ClipId) {
        let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
        let src = p.add_source(void_core::Source {
            id: 0,
            path: "/x/logo.png".into(),
            name: "logo.png".into(),
            duration: Time::from_seconds(5.0),
            video: Some(void_core::SourceVideo {
                width: 1000,
                height: 1000,
                frame_rate: void_core::Rational::new(25, 1),
                codec: "png".into(),
                bit_rate: 0,
                kind: void_core::VideoKind::Still,
            }),
            audio: vec![],
            fingerprint: None,
        });
        let id = p.append_source(src)[0];
        (p, id)
    }

    #[test]
    fn image_layer_screen_rect_and_drags() {
        let (mut p, id) = project_with_image();
        // A 960×540 preview: the square image is 540 px, centred.
        let canvas = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(960.0, 540.0));
        let r = screen_rect(&p, id, canvas, &TextSizes::new()).unwrap();
        assert!((r.width() - 540.0).abs() < 0.01 && (r.center().x - 580.0).abs() < 0.01, "{r:?}");
        // Drag inside by (+96, −54) px: moves 10% right, 10% up.
        let d = TransformDrag {
            clip: id,
            mode: DragMode::Move,
            start: Transform::IDENTITY,
            start_crop: Crop::NONE,
            start_pointer: r.center(),
            start_rect: [0.0; 4],
            full: [0.0; 4],
        };
        let t = dragged(&d, r.center() + Vec2::new(96.0, -54.0), canvas);
        assert!((t.x - 0.1).abs() < 1e-5 && (t.y + 0.1).abs() < 1e-5 && t.scale == 1.0, "{t:?}");
        // Drag a corner halfway to the centre: half size.
        let d = TransformDrag {
            clip: id,
            mode: DragMode::Scale { center: r.center() },
            start: t,
            start_crop: Crop::NONE,
            start_pointer: r.right_bottom(),
            start_rect: [0.0; 4],
            full: [0.0; 4],
        };
        let t2 = dragged(&d, r.center() + (r.right_bottom() - r.center()) * 0.5, canvas);
        assert!((t2.scale - 0.5).abs() < 1e-5 && t2.x == t.x, "{t2:?}");
        // The new rect follows: half the size, still centred where it was moved.
        p.set_transform(id, t2);
        let r2 = screen_rect(&p, id, canvas, &TextSizes::new()).unwrap();
        assert!((r2.width() - 270.0).abs() < 0.01 && (r2.center().x - (580.0 + 96.0)).abs() < 0.01, "{r2:?}");
        // Extreme drags stay within limits.
        let t3 = dragged(&d, r.center(), canvas);
        assert_eq!(t3.scale, Transform::MIN_SCALE);
    }

    #[test]
    fn text_layer_screen_rect_and_drag() {
        let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
        let id = p.add_text(void_core::TextClip::new("Hello"), Time::ZERO, Time::from_seconds(4.0), 0);
        let canvas = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(960.0, 540.0));
        // Until the picture is drawn there's nothing to grab.
        assert!(screen_rect(&p, id, canvas, &TextSizes::new()).is_none());
        // A 400×100 picture (canvas px) is drawn 1:1 (not fitted), centred: 200×50 on a half-size preview.
        let sizes: TextSizes = [(id, TextPlace { size: [400.0, 100.0], shift: 0.0 })].into();
        let r = screen_rect(&p, id, canvas, &sizes).unwrap();
        // Drawn above another caption: the box is where the words are.
        let lifted: TextSizes = [(id, TextPlace { size: [400.0, 100.0], shift: -0.1 })].into();
        let up = screen_rect(&p, id, canvas, &lifted).unwrap();
        assert!((up.center().y - (270.0 - 54.0)).abs() < 0.01 && up.size() == r.size(), "{up:?}");
        assert!((r.width() - 200.0).abs() < 0.01 && (r.height() - 50.0).abs() < 0.01, "{r:?}");
        assert!((r.center().x - 480.0).abs() < 0.01 && (r.center().y - 270.0).abs() < 0.01);
        // Dragging moves the transform like any layer; the rect follows.
        let d = TransformDrag {
            clip: id,
            mode: DragMode::Move,
            start: Transform::IDENTITY,
            start_crop: Crop::NONE,
            start_pointer: r.center(),
            start_rect: [0.0; 4],
            full: [0.0; 4],
        };
        let t = dragged(&d, r.center() + Vec2::new(96.0, 54.0), canvas);
        assert!((t.x - 0.1).abs() < 1e-5 && (t.y - 0.1).abs() < 1e-5);
        p.set_transform(id, t);
        let moved = screen_rect(&p, id, canvas, &sizes).unwrap();
        assert!((moved.center().x - 576.0).abs() < 0.01 && (moved.center().y - 324.0).abs() < 0.01);
        // Scaling by dragging a corner scales the picture about its centre.
        let d = TransformDrag {
            clip: id,
            mode: DragMode::Scale { center: moved.center() },
            start: t,
            start_crop: Crop::NONE,
            start_pointer: moved.right_bottom(),
            start_rect: [0.0; 4],
            full: [0.0; 4],
        };
        let t2 = dragged(&d, moved.center() + (moved.right_bottom() - moved.center()) * 2.0, canvas);
        p.set_transform(id, t2);
        let big = screen_rect(&p, id, canvas, &sizes).unwrap();
        assert!((big.width() - 400.0).abs() < 0.01 && (big.center().x - 576.0).abs() < 0.01, "{big:?}");
        // Text is picked like any layer.
        assert_eq!(visible_at(&p, Time::from_seconds(1.0)), vec![id]);
    }

    #[test]
    fn crop_handles_cut_edges_and_leave_the_picture_in_place() {
        let (mut p, id) = project_with_image();
        let canvas = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(960.0, 540.0));
        let full = screen_rect(&p, id, canvas, &TextSizes::new()).unwrap();
        assert_eq!(full_screen_rect(&p, id, canvas, &TextSizes::new()), Some(full));
        // The left handle sits mid-edge; dragging it 135 px right (a quarter of
        // the 540 px picture) crops 25 % off the left.
        assert_eq!(Side::Left.handle(full), full.left_center());
        let grab = Side::Left.handle(full) + Vec2::new(3.0, 0.0);
        let d = TransformDrag {
            clip: id,
            mode: DragMode::Crop { side: Side::Left, full },
            start: Transform::IDENTITY,
            start_crop: Crop::NONE,
            start_pointer: grab,
            start_rect: [0.0; 4],
            full: [0.0; 4],
        };
        let c = cropped(&d, grab + Vec2::new(135.0, 40.0));
        assert!((c.left - 0.25).abs() < 1e-5 && c.top == 0.0 && c.right == 0.0, "{c:?}");
        assert_eq!(dragged(&d, grab + Vec2::new(135.0, 0.0), canvas), Transform::IDENTITY, "no move");
        // Past the opposite edge it stops with 1 % of the frame left.
        let d2 = TransformDrag { start_crop: Crop { right: 0.5, ..Crop::NONE }, ..d };
        let c2 = cropped(&d2, grab + Vec2::new(2000.0, 0.0));
        assert!((c2.left - (0.5 - Crop::MIN_VISIBLE)).abs() < 1e-5, "{c2:?}");
        // Bottom: dragging up crops from the bottom; dragging out uncrops.
        let bottom = TransformDrag { mode: DragMode::Crop { side: Side::Bottom, full }, ..d };
        assert!((cropped(&bottom, grab - Vec2::new(0.0, 54.0)).bottom - 0.1).abs() < 1e-5);
        assert_eq!(cropped(&bottom, grab + Vec2::new(0.0, 300.0)).bottom, 0.0);
        // The visible rect shrinks; the whole picture stays where it was.
        p.set_crop(&[id], c);
        let vis = screen_rect(&p, id, canvas, &TextSizes::new()).unwrap();
        assert!((vis.left() - (full.left() + 135.0)).abs() < 0.01 && vis.right() == full.right(), "{vis:?}");
        assert_eq!(full_screen_rect(&p, id, canvas, &TextSizes::new()), Some(full));
        // Picking ignores the cut part.
        let t = Time::from_seconds(1.0);
        assert!(visible_at(&p, t).contains(&id));
        assert!(!vis.contains(full.left_center() + Vec2::new(10.0, 0.0)));
    }

    #[test]
    fn topmost_visible_layer_first() {
        let (mut p, id) = project_with_image();
        let src = p.clip(id).unwrap().1.source;
        p.add_track(TrackKind::Video);
        let over = p.place_source_at(src, Time::ZERO, 1)[0];
        assert_eq!(visible_at(&p, Time::from_seconds(1.0)), vec![over, id]);
    }

    /// A drag of the centred square image on a 960×540 preview, with the
    /// rectangles smart guides need (as `show` fills them in).
    fn guided_drag(p: &Project, id: ClipId, mode: DragMode, start_pointer: Pos2) -> TransformDrag {
        let unit = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0));
        let (_, c) = p.clip(id).unwrap();
        TransformDrag {
            clip: id,
            mode,
            start: c.transform,
            start_crop: c.crop,
            start_pointer,
            start_rect: to_frac(screen_rect(p, id, unit, &TextSizes::new()).unwrap(), unit),
            full: to_frac(full_screen_rect(p, id, unit, &TextSizes::new()).unwrap(), unit),
        }
    }

    #[test]
    fn moving_a_layer_snaps_to_guides_and_alt_skips_them() {
        let (p, id) = project_with_image();
        let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(960.0, 540.0));
        let d = guided_drag(&p, id, DragMode::Move, Pos2::new(480.0, 270.0));
        let on = Snapper::new(Targets::frame(), canvas, true);
        // The 540 px square spans 210..750. Moved 100 px right its left edge
        // (310) is 10 px from the third (320): no snap; at 108 px (318) it snaps.
        let (t, _, lines) = snapped(&d, Pos2::new(480.0 + 100.0, 270.0), canvas, &on);
        assert!((t.x - 100.0 / 960.0).abs() < 1e-5 && lines.iter().all(|l| l.axis == Axis::Y), "{t:?} {lines:?}");
        let (t, _, lines) = snapped(&d, Pos2::new(480.0 + 108.0, 270.0), canvas, &on);
        assert!((t.x - 110.0 / 960.0).abs() < 1e-5, "left edge on the third: {t:?}");
        assert!(lines.iter().any(|l| l.axis == Axis::X && l.kind == crate::guides::Kind::Third), "{lines:?}");
        // Back near the middle (3 px off): the centre snaps to the frame centre.
        let (t, _, _) = snapped(&d, Pos2::new(483.0, 268.0), canvas, &on);
        assert!(t.x.abs() < 1e-6 && t.y.abs() < 1e-6, "{t:?}");
        // Alt (or the toggle off): exactly the plain drag.
        let off = Snapper::new(Targets::frame(), canvas, false);
        let (t, c, lines) = snapped(&d, Pos2::new(483.0, 268.0), canvas, &off);
        assert_eq!(t, dragged(&d, Pos2::new(483.0, 268.0), canvas));
        assert_eq!(c, Crop::NONE);
        assert!(lines.is_empty());
        // Another layer's edge is a target too.
        let other = Snapper::new(Targets::frame().with_layer([0.7, 0.0, 0.2, 0.2]), canvas, true);
        let (t, _, lines) = snapped(&d, Pos2::new(480.0 + 2.0 + (0.7 * 960.0 - 750.0), 270.0), canvas, &other);
        assert!((750.0 / 960.0 + t.x - 0.7).abs() < 1e-5, "{t:?}");
        assert!(lines.iter().any(|l| l.kind == crate::guides::Kind::Layer));
    }

    #[test]
    fn resizing_and_cropping_snap_the_moving_edge_only() {
        let (mut p, id) = project_with_image();
        let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(960.0, 540.0));
        let on = Snapper::new(Targets::frame(), canvas, true);
        // Scale the 540 px square (centred) from its corner: at 0.98 its
        // bottom sits 5.4 px above the frame bottom, so it snaps to scale 1.
        let corner = Pos2::new(750.0, 540.0);
        let d = guided_drag(&p, id, DragMode::Scale { center: Pos2::new(480.0, 270.0) }, corner);
        let pull = Pos2::new(480.0, 270.0) + (corner - Pos2::new(480.0, 270.0)) * 0.99;
        let (t, _, lines) = snapped(&d, pull, canvas, &on);
        assert!((t.scale - 1.0).abs() < 1e-4, "{t:?}");
        assert!(lines.iter().any(|l| l.kind == crate::guides::Kind::Edge));
        assert_eq!((t.x, t.y), (0.0, 0.0), "the centre never moves");
        // Shrunk a lot: the edges land on the safe margin (y: 0.05..0.95 = 0.9 of the height).
        let pull = Pos2::new(480.0, 270.0) + (corner - Pos2::new(480.0, 270.0)) * 0.905;
        let (t, _, _) = snapped(&d, pull, canvas, &on);
        assert!((t.scale - 0.9).abs() < 1e-4, "{t:?}");
        // Crop: the left edge at 210 + 108 = 318 px snaps to the third (320 px).
        p.set_transform(id, Transform::IDENTITY);
        let full = Rect::from_min_size(Pos2::new(210.0, 0.0), Vec2::new(540.0, 540.0));
        let grab = full.left_center();
        let d = guided_drag(&p, id, DragMode::Crop { side: Side::Left, full }, grab);
        let (t, c, lines) = snapped(&d, grab + Vec2::new(108.0, 0.0), canvas, &on);
        assert!(((210.0 + c.left * 540.0) - 320.0).abs() < 1e-3, "{c:?}");
        assert_eq!(t, Transform::IDENTITY, "a crop never moves the picture");
        assert_eq!(lines.len(), 1);
        // Alt: the unsnapped crop.
        let off = Snapper::new(Targets::frame(), canvas, false);
        assert_eq!(
            snapped(&d, grab + Vec2::new(108.0, 0.0), canvas, &off).1,
            cropped(&d, grab + Vec2::new(108.0, 0.0))
        );
    }

    #[test]
    fn field_drags_snap_only_the_dragged_axis() {
        let snap = Snapper::with_threshold(Targets::frame(), crate::guides::FIELD_SNAP, true);
        let t = Transform { x: 0.004, y: 0.003, ..Transform::IDENTITY };
        let r = [0.25 + 0.004, 0.25 + 0.003, 0.5, 0.5];
        let x_only = snap_fields(&snap, t, r, [true, false]);
        assert!(x_only.x.abs() < 1e-6 && x_only.y == 0.003, "{x_only:?}");
        let both = snap_fields(&snap, t, r, [true, true]);
        assert!(both.x.abs() < 1e-6 && both.y.abs() < 1e-6);
        // Too far for the field threshold: kept.
        let far = Transform { x: 0.02, ..Transform::IDENTITY };
        assert_eq!(snap_fields(&snap, far, [0.27, 0.25, 0.5, 0.5], [true, true]).x, 0.02);
    }
}

//! The blur lane's editing UI outside the timeline: the region shapes on the
//! preview and the properties panel of a selected blur block.
//!
//! A block's id lives in the same selection set as clip ids (one counter, so
//! they never collide). While a block is selected and the player is paused,
//! the preview draws the block's regions over the picture:
//! - drag inside a region to move it, a corner of the active region to resize it,
//! - drag anywhere else to draw a new region (same shape as the active one),
//! - click a region to make it the active one.
//!
//! Regions are canvas fractions, so they follow the picture under a zoom.
//! The effect itself shows wherever the playhead is inside the block.

use crate::app::EditorApp;
use egui::{CursorIcon, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use std::collections::BTreeSet;
use void_core::{BlurBlock, BlurKind, BlurRegion, BlurShape, ClipId, MIN_SHAPE_SIDE, Project};

/// Corner handle size and grab distance (screen px).
const HANDLE: f32 = 8.0;
const GRAB: f32 = 11.0;
/// Pointer travel (screen px) that turns a click into a drawn region.
const MIN_DRAW_PX: f32 = 4.0;
/// Undo label of every region / property change (merges per gesture).
const LABEL: &str = "Edit blur";

/// The selected blur block: a selected id that is a block, when no clip is
/// selected (a mixed selection shows the clip's properties).
pub fn selected<'a>(project: &'a Project, selection: &BTreeSet<ClipId>) -> Option<&'a BlurBlock> {
    if selection.iter().any(|id| project.clip(*id).is_some()) {
        return None;
    }
    selection.iter().find_map(|id| project.blur(*id))
}

/// Whether the preview is currently the blur region editor (a block is
/// selected and playback is paused).
pub fn editing(app: &EditorApp) -> bool {
    !app.player.is_playing() && selected(&app.project, &app.selection).is_some()
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum RegionMode {
    /// Move the region; `start` is where it was (canvas fractions).
    Move { start: [f32; 4] },
    /// Resize: the opposite corner stays at `fixed`.
    Corner { fixed: [f32; 2] },
    /// Draw a new region from this point.
    Draw { origin: [f32; 2] },
}

#[derive(Copy, Clone, Debug)]
pub struct RegionDrag {
    pub id: ClipId,
    /// Index of the region being edited (for `Draw`: the index it will get).
    pub region: usize,
    pub mode: RegionMode,
    pub start_pointer: Pos2,
}

fn frac(p: Pos2, canvas: Rect) -> [f32; 2] {
    [(p.x - canvas.left()) / canvas.width(), (p.y - canvas.top()) / canvas.height()]
}

/// The region rectangle (canvas fractions) after dragging to `p` on a canvas
/// drawn at `canvas`, at least [`MIN_SHAPE_SIDE`] wide and inside the frame.
pub fn dragged(d: &RegionDrag, p: Pos2, canvas: Rect) -> [f32; 4] {
    let n = frac(p, canvas).map(|v| v.clamp(0.0, 1.0));
    let between = |a: [f32; 2], b: [f32; 2]| {
        let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
        [x, y, (a[0] - b[0]).abs().max(MIN_SHAPE_SIDE), (a[1] - b[1]).abs().max(MIN_SHAPE_SIDE)]
    };
    match d.mode {
        RegionMode::Move { start } => {
            let delta = p - d.start_pointer;
            [
                (start[0] + delta.x / canvas.width()).clamp(0.0, 1.0 - start[2]),
                (start[1] + delta.y / canvas.height()).clamp(0.0, 1.0 - start[3]),
                start[2],
                start[3],
            ]
        }
        RegionMode::Corner { fixed } => between(fixed, n),
        RegionMode::Draw { origin } => between(origin, n),
    }
}

/// [`dragged`] with smart guides: a moved region snaps its edges and centre,
/// a corner or a drawn region snaps the pointer. Returns the rectangle and
/// the guide lines it sits on.
pub fn snapped(
    d: &RegionDrag,
    p: Pos2,
    canvas: Rect,
    snap: &crate::guides::Snapper,
) -> ([f32; 4], Vec<crate::guides::Line>) {
    let r = match d.mode {
        RegionMode::Move { .. } => {
            let r = dragged(d, p, canvas);
            let [dx, dy] = snap.snap_rect(r);
            [(r[0] + dx).clamp(0.0, 1.0 - r[2]), (r[1] + dy).clamp(0.0, 1.0 - r[3]), r[2], r[3]]
        }
        RegionMode::Corner { .. } | RegionMode::Draw { .. } => {
            let n = snap.snap_point(frac(p, canvas));
            dragged(d, canvas.min + Vec2::new(n[0] * canvas.width(), n[1] * canvas.height()), canvas)
        }
    };
    (r, snap.lines(r))
}

fn screen_rect(region: &BlurRegion, canvas: Rect) -> Rect {
    let r = region.rect;
    Rect::from_min_size(
        canvas.min + Vec2::new(r[0] * canvas.width(), r[1] * canvas.height()),
        Vec2::new(r[2] * canvas.width(), r[3] * canvas.height()),
    )
}

/// Whether `p` is inside the region's shape (an ellipse excludes its box corners).
fn contains(region: &BlurRegion, canvas: Rect, p: Pos2) -> bool {
    let r = screen_rect(region, canvas);
    match region.shape {
        BlurShape::Rectangle => r.contains(p),
        BlurShape::Ellipse => {
            let d = (p - r.center()) / (r.size() / 2.0).max(Vec2::splat(1.0));
            d.length_sq() <= 1.0
        }
    }
}

fn corners(r: Rect) -> [Pos2; 4] {
    [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()]
}

/// Handle region interaction and draw the regions over the preview picture.
/// `screen` is where the preview shows the canvas (or the zoom window of it,
/// see `canvas` below). Call only while [`editing`].
pub fn show(app: &mut EditorApp, ui: &mut egui::Ui, screen: Rect) {
    let Some(block) = selected(&app.project, &app.selection).cloned() else { return };
    // The picture may show only a zoom window of the canvas: lay out the
    // whole canvas so that window fills `screen`.
    let canvas = crate::preview_handles::virtual_canvas(screen, app.zoom_view());
    let resp = ui.interact(screen, ui.scope_id().with("blur-regions"), Sense::click_and_drag());
    app.tools.blur_region = app.tools.blur_region.min(block.regions.len() - 1);
    let active = app.tools.blur_region;
    let active_rect = screen_rect(&block.regions[active], canvas);
    let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
    let corner_at = |p: Pos2| corners(active_rect).iter().position(|c| c.distance(p) <= GRAB);
    let region_at = |p: Pos2| block.regions.iter().rposition(|r| contains(r, canvas, p));

    if app.tools.blur_drag.is_none()
        && let Some(p) = resp.hover_pos()
    {
        match corner_at(p) {
            Some(0 | 3) => ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe),
            Some(_) => ui.ctx().set_cursor_icon(CursorIcon::ResizeNeSw),
            None if region_at(p).is_some() => ui.ctx().set_cursor_icon(CursorIcon::Grab),
            None => ui.ctx().set_cursor_icon(CursorIcon::Crosshair),
        }
    }

    if resp.drag_started()
        && let Some(p) = ui.input(|i| i.pointer.press_origin())
    {
        let drag = |region, mode| RegionDrag { id: block.id, region, mode, start_pointer: p };
        app.tools.blur_drag = Some(if let Some(c) = corner_at(p) {
            let r = block.regions[active].rect;
            let fixed = match c {
                0 => [r[0] + r[2], r[1] + r[3]],
                1 => [r[0], r[1] + r[3]],
                2 => [r[0] + r[2], r[1]],
                _ => [r[0], r[1]],
            };
            drag(active, RegionMode::Corner { fixed })
        } else if let Some(i) = region_at(p) {
            app.tools.blur_region = i;
            drag(i, RegionMode::Move { start: block.regions[i].rect })
        } else {
            let snap = crate::guides::Snapper::new(
                crate::preview_handles::guide_targets(app, app.player.project(), app.player.picture_time(), None),
                canvas,
                crate::preview_handles::guides_on(&app.settings, ui),
            );
            let origin = snap.snap_point(frac(p, canvas)).map(|v| v.clamp(0.0, 1.0));
            drag(block.regions.len(), RegionMode::Draw { origin })
        });
    }

    if let Some(d) = app.tools.blur_drag
        && d.id == block.id
        && let Some(p) = pointer
    {
        let done = resp.drag_stopped() || !ui.input(|i| i.pointer.any_down());
        // A drawn region that never grew is a click, not a region.
        let drew = !matches!(d.mode, RegionMode::Draw { .. }) || p.distance(d.start_pointer) >= MIN_DRAW_PX;
        if drew {
            let snap = crate::guides::Snapper::new(
                crate::preview_handles::guide_targets(app, app.player.project(), app.player.picture_time(), None),
                canvas,
                crate::preview_handles::guides_on(&app.settings, ui),
            );
            let (rect, lines) = snapped(&d, p, canvas, &snap);
            app.tools.guide_lines = if done { vec![] } else { lines };
            let mut params = block.clone();
            if matches!(d.mode, RegionMode::Draw { .. }) {
                params.regions.truncate(d.region);
                params.regions.push(BlurRegion { shape: block.regions[active].shape, rect });
                app.tools.blur_region = d.region;
            } else if let Some(r) = params.regions.get_mut(d.region) {
                r.rect = rect;
            }
            let mut project = app.project.clone();
            project.set_blur(block.id, &params);
            app.apply_live(LABEL, project, done);
            if matches!(d.mode, RegionMode::Move { .. }) {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
        }
        if done {
            app.tools.blur_drag = None;
            app.tools.guide_lines.clear();
        }
    } else if resp.clicked()
        && let Some(p) = resp.interact_pointer_pos()
        && let Some(i) = region_at(p)
    {
        app.tools.blur_region = i;
    }

    // Draw from the block as it is now (after this frame's edits).
    let Some(block) = selected(&app.project, &app.selection).cloned() else { return };
    // Over the picture: the fixed overlay colours (themes never dim or wash it out).
    let roles = &app.theme.overlay;
    let painter = ui.painter_at(screen.expand(HANDLE));
    let color = roles.clip_blur;
    let active = app.tools.blur_region.min(block.regions.len() - 1);
    for (i, region) in block.regions.iter().enumerate() {
        let r = screen_rect(region, canvas);
        let on = i == active;
        let stroke =
            Stroke::new(if on { 2.0 } else { 1.0 }, if on { color } else { crate::theme::with_alpha(color, 0.7) });
        match region.shape {
            BlurShape::Rectangle => {
                painter.rect_filled(r, 0.0, crate::theme::with_alpha(color, 0.12));
                painter.rect_stroke(r, 0.0, stroke, StrokeKind::Middle);
            }
            BlurShape::Ellipse => {
                painter.add(egui::Shape::ellipse_filled(
                    r.center(),
                    r.size() / 2.0,
                    crate::theme::with_alpha(color, 0.12),
                ));
                painter.add(egui::Shape::ellipse_stroke(r.center(), r.size() / 2.0, stroke));
                if on {
                    painter.rect_stroke(
                        r,
                        0.0,
                        Stroke::new(1.0, crate::theme::with_alpha(color, 0.45)),
                        StrokeKind::Middle,
                    );
                }
            }
        }
        if on {
            for c in corners(r) {
                let h = Rect::from_center_size(c, Vec2::splat(HANDLE));
                painter.rect_filled(h, 1.0, color);
                painter.rect_stroke(h, 1.0, Stroke::new(1.0, roles.letterbox), StrokeKind::Outside);
            }
        }
    }
    // Say so when the effect isn't on screen because the playhead is outside the block.
    let t = app.player.picture_time();
    if !block.contains(t) {
        let galley = painter.layout_no_wrap(
            "Playhead is outside this blur block: move it inside to see the effect".to_string(),
            egui::FontId::proportional(11.0),
            roles.text,
        );
        let pos = screen.left_bottom() + Vec2::new(8.0, -galley.size().y - 8.0);
        painter.add(crate::looks::real_colour(
            Rect::from_min_size(pos, galley.size()).expand(3.0),
            3.0,
            crate::theme::with_alpha(roles.letterbox, 0.7),
        ));
        painter.galley(pos, galley, roles.text);
    }
    if app.tools.blur_drag.is_none() {
        app.tools.guide_lines.clear();
    }
    let canvas_px = [app.project.width, app.project.height];
    crate::guides::paint(ui, &app.theme, screen, canvas, &app.tools.guide_lines, canvas_px);
}

/// A labelled row, controls right-aligned.
fn row<R>(ui: &mut egui::Ui, label: &str, hint: egui::Color32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        crate::widgets::row_label(ui, label, hint);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add).inner
    })
    .inner
}

/// Properties of the selected blur block. Strength changes apply live and
/// each gesture is one undo step; the rest are single edits.
pub fn properties(app: &mut EditorApp, ui: &mut egui::Ui, block: &BlurBlock) {
    let r = app.theme.roles.clone();
    ui.label(RichText::new("Blur").color(r.text).font(crate::style::semibold(crate::style::TEXT_BODY)));
    ui.add_space(4.0);
    for (k, v) in
        [("Start", block.start.to_string()), ("End", block.end().to_string()), ("Duration", block.duration.to_string())]
    {
        row(ui, k, r.text_hint, |ui| ui.label(RichText::new(v).color(r.text)));
    }
    ui.add_space(6.0);

    let id = block.id;
    let mut kind = block.kind;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Type").color(r.text_hint));
        crate::widgets::segmented_tips(
            ui,
            &app.theme.clone(),
            &mut kind,
            &[(BlurKind::Gaussian, "Gaussian"), (BlurKind::Mosaic, "Mosaic"), (BlurKind::BlackBox, "Black box")],
            &["A smooth blur", "Pixelate into flat squares", "Cover the region with solid black"],
        );
    });
    if kind != block.kind {
        let mut params = block.clone();
        params.kind = kind;
        app.edit("Blur type", |p| p.set_blur(id, &params));
    }

    // A black box has no strength.
    if block.kind != BlurKind::BlackBox {
        let mut strength = block.strength * 100.0;
        let resp = row(ui, "Strength", r.text_hint, |ui| {
            crate::widgets::field(
                ui,
                egui::DragValue::new(&mut strength).range(0.0..=100.0).speed(0.5).fixed_decimals(0).suffix(" %"),
            )
            .on_hover_text("Blur radius, or the size of the mosaic squares")
        });
        if resp.changed() {
            let mut params = block.clone();
            params.strength = strength / 100.0;
            let mut p = app.project.clone();
            p.set_blur(id, &params);
            app.apply_live(LABEL, p, false);
        } else if !resp.dragged() && !resp.has_focus() && !ui.input(|i| i.pointer.any_down()) {
            app.finish_live(LABEL);
        }
    }

    let mut blur_text = block.blur_text;
    crate::widgets::checkbox(ui, &mut blur_text, "Blur text too").on_hover_text(
        "Off: captions on top of the picture stay sharp, drawn over the blur. On: this block blurs them as well",
    );
    if blur_text != block.blur_text {
        let mut params = block.clone();
        params.blur_text = blur_text;
        app.edit("Blur text", |p| p.set_blur(id, &params));
    }
    let lanes = app.project.blur_lanes();
    if lanes > 1 {
        row(ui, "Lane", r.text_hint, |ui| {
            ui.label(RichText::new(format!("{} of {lanes}", block.lane + 1)).color(r.text))
                .on_hover_text("Overlapping blur blocks are applied top lane first; drag a block up or down to reorder")
        });
    }

    ui.add_space(8.0);
    ui.label(RichText::new("Regions").color(r.text_hint));
    let active = app.tools.blur_region.min(block.regions.len() - 1);
    let mut remove = None;
    let mut shape_change = None;
    for (i, region) in block.regions.iter().enumerate() {
        ui.horizontal(|ui| {
            if ui
                .selectable_label(i == active, format!("{}", i + 1))
                .on_hover_text("Edit this region on the preview")
                .clicked()
            {
                app.tools.blur_region = i;
            }
            let mut shape = region.shape;
            crate::widgets::segmented(
                ui,
                &app.theme.clone(),
                &mut shape,
                &[(BlurShape::Rectangle, "Rectangle"), (BlurShape::Ellipse, "Ellipse")],
            );
            if shape != region.shape {
                shape_change = Some((i, shape));
            }
            if block.regions.len() > 1
                && crate::icons::button(ui, crate::icons::Icon::Close, 18.0, r.text_hint, r.text, "Remove this region")
                    .clicked()
            {
                remove = Some(i);
            }
        });
    }
    if let Some((i, shape)) = shape_change {
        let mut params = block.clone();
        params.regions[i].shape = shape;
        app.tools.blur_region = i;
        app.edit("Blur shape", |p| p.set_blur(id, &params));
    }
    if let Some(i) = remove {
        let mut params = block.clone();
        params.regions.remove(i);
        app.tools.blur_region = i.saturating_sub(1);
        app.edit("Remove blur region", |p| p.set_blur(id, &params));
    }
    if ui
        .small_button("Add region")
        .on_hover_text("Another shape blurred at the same time, with the same type and strength")
        .clicked()
    {
        let mut params = block.clone();
        params.regions.push(BlurRegion::centred(block.regions[active].shape));
        app.tools.blur_region = params.regions.len() - 1;
        app.edit("Add blur region", |p| p.set_blur(id, &params));
    }
    ui.add_space(6.0);
    ui.label(
        RichText::new(
            "Drag a region on the preview to move it, a corner to resize, or draw a new one. Delete removes the block.",
        )
        .size(crate::style::TEXT_MICRO)
        .color(r.text_disabled),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas() -> Rect {
        Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(400.0, 200.0))
    }

    fn drag(mode: RegionMode, start: Pos2) -> RegionDrag {
        RegionDrag { id: 1, region: 0, mode, start_pointer: start }
    }

    #[test]
    fn moving_keeps_the_region_inside_the_frame() {
        let start = [0.4, 0.4, 0.2, 0.2];
        let d = drag(RegionMode::Move { start }, Pos2::new(300.0, 150.0));
        let r = dragged(&d, Pos2::new(340.0, 170.0), canvas());
        assert!((r[0] - 0.5).abs() < 1e-5 && (r[1] - 0.5).abs() < 1e-5 && r[2] == 0.2 && r[3] == 0.2, "{r:?}");
        let r = dragged(&d, Pos2::new(900.0, 900.0), canvas());
        assert!((r[0] - 0.8).abs() < 1e-5 && (r[1] - 0.8).abs() < 1e-5, "stops at the edge: {r:?}");
    }

    #[test]
    fn corner_resize_keeps_the_opposite_corner() {
        // Dragging the bottom right corner of [0.2, 0.2, 0.2, 0.2]: top left fixed.
        let d = drag(RegionMode::Corner { fixed: [0.2, 0.2] }, Pos2::new(220.0, 90.0));
        let r = dragged(&d, Pos2::new(300.0, 150.0), canvas());
        assert!((r[0] - 0.2).abs() < 1e-5 && (r[1] - 0.2).abs() < 1e-5, "{r:?}");
        assert!((r[2] - 0.3).abs() < 1e-5 && (r[3] - 0.3).abs() < 1e-5, "{r:?}");
        // Dragged past the fixed corner: the rectangle flips instead of going negative.
        let r = dragged(&d, Pos2::new(120.0, 60.0), canvas());
        assert!(r[2] > 0.0 && r[3] > 0.0 && r[0] < 0.2 && r[1] < 0.2, "{r:?}");
    }

    #[test]
    fn drawing_a_region_spans_origin_to_pointer() {
        let d = drag(RegionMode::Draw { origin: [0.5, 0.5] }, Pos2::new(300.0, 150.0));
        let r = dragged(&d, Pos2::new(200.0, 100.0), canvas());
        assert!((r[0] - 0.25).abs() < 1e-5 && (r[1] - 0.25).abs() < 1e-5, "up and left: {r:?}");
        assert!((r[2] - 0.25).abs() < 1e-5 && (r[3] - 0.25).abs() < 1e-5, "{r:?}");
        let r = dragged(&d, Pos2::new(300.0, 150.0), canvas());
        assert_eq!((r[2], r[3]), (MIN_SHAPE_SIDE, MIN_SHAPE_SIDE), "never empty");
    }

    #[test]
    fn ellipses_exclude_their_box_corners() {
        let region = BlurRegion { shape: BlurShape::Ellipse, rect: [0.0, 0.0, 1.0, 1.0] };
        let c = canvas();
        assert!(contains(&region, c, c.center()));
        assert!(!contains(&region, c, c.left_top() + Vec2::splat(2.0)));
        let boxy = BlurRegion { shape: BlurShape::Rectangle, ..region };
        assert!(contains(&boxy, c, c.left_top() + Vec2::splat(2.0)));
    }

    #[test]
    fn regions_snap_to_guides_and_other_layers_unless_alt_is_held() {
        use crate::guides::{Snapper, Targets};
        // 400×200 canvas: 6 px = 0.015 across, 0.03 down.
        let start = [0.4, 0.4, 0.2, 0.2];
        let d = drag(RegionMode::Move { start }, Pos2::new(300.0, 150.0));
        let on = Snapper::new(Targets::frame(), canvas(), true);
        // 2 px right of centred: back on the centre.
        let (r, lines) = snapped(&d, Pos2::new(302.0, 150.0), canvas(), &on);
        assert!((r[0] - 0.4).abs() < 1e-5, "{r:?}");
        assert!(lines.iter().any(|l| l.kind == crate::guides::Kind::Centre));
        let off = Snapper::new(Targets::frame(), canvas(), false);
        assert_eq!(
            snapped(&d, Pos2::new(302.0, 150.0), canvas(), &off).0,
            dragged(&d, Pos2::new(302.0, 150.0), canvas())
        );
        // A corner near another layer's edge lands on it.
        let layer = Snapper::new(Targets::frame().with_layer([0.72, 0.1, 0.2, 0.2]), canvas(), true);
        let d = drag(RegionMode::Corner { fixed: [0.4, 0.4] }, Pos2::new(340.0, 130.0));
        let (r, _) = snapped(&d, Pos2::new(100.0 + 0.72 * 400.0 - 3.0, 145.0), canvas(), &layer);
        assert!((r[0] + r[2] - 0.72).abs() < 1e-5, "{r:?}");
    }
}

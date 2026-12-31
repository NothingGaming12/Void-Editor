//! The zoom lane's editing UI outside the timeline: the properties panel for
//! a selected zoom block and the focus marker on the preview.
//!
//! A block's id lives in the same selection set as clip ids (ids come from
//! one counter, so they never collide). While a block is selected and the
//! player is paused, the preview shows the *unzoomed* frame with the block's
//! focus rectangle (the part of the frame it zooms to) drawn over it:
//! - drag inside the rectangle to move the focus,
//! - drag a corner to change the amount (the rectangle's size),
//! - drag anywhere else to draw a new rectangle (focus and amount at once),
//! - click to put the focus on that point.
//!
//! "Edit focus on the unzoomed frame" in the panel turns that off to review
//! the zoomed result instead. Playing always shows the result.
//!
//! Camera follow (`docs/camera-follow-design.md`): the panel's *Focus* switch
//! picks a fixed focus, a glide from a start point (A) to an end point (B), or
//! the recorded path (`camera_ui` records one). A glide shows both
//! rectangles; a path shows its line, and dragging its rectangle nudges the
//! whole path (offset). Smoothing, offset and movement scale are fields.

use crate::app::EditorApp;
use egui::{CursorIcon, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use std::collections::BTreeSet;
use void_core::{ClipId, FocusMotion, MAX_ZOOM_AMOUNT, MIN_ZOOM_AMOUNT, Project, Time, ZoomBlock};

/// Corner handle size and grab distance (screen px).
const HANDLE: f32 = 8.0;
const GRAB: f32 = 11.0;
/// Pointer travel (screen px) that turns a click into a drag.
const MIN_DRAW_PX: f32 = 4.0;
/// Undo label of every focus / property change (merges per gesture).
const LABEL: &str = "Edit zoom";

/// The selected zoom block: a selected id that is a block, when no clip is
/// selected (a mixed selection shows the clip's properties).
pub fn selected<'a>(project: &'a Project, selection: &BTreeSet<ClipId>) -> Option<&'a ZoomBlock> {
    if selection.iter().any(|id| project.clip(*id).is_some()) {
        return None;
    }
    selection.iter().find_map(|id| project.zoom(*id))
}

/// Where a new zoom block goes (`Z`): over the marked in/out range if there
/// is one, else over the span of the selected clips, else
/// [`void_core::DEFAULT_ZOOM_SECONDS`] from the playhead `at`. Returns the
/// start, the length and what decided it (for the status line).
pub fn new_block_range(project: &Project, selection: &BTreeSet<ClipId>, at: Time) -> (Time, Time, &'static str) {
    if let Some((a, b)) = project.marked_range() {
        return (a, b - a, "the marked range");
    }
    let clips: Vec<_> = selection.iter().filter_map(|id| project.clip(*id)).collect();
    if let (Some(start), Some(end)) =
        (clips.iter().map(|(_, c)| c.start).min(), clips.iter().map(|(_, c)| c.end()).max())
    {
        return (start, end - start, "the selected clips");
    }
    (at, Time::from_seconds(void_core::DEFAULT_ZOOM_SECONDS), "the playhead")
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum FocusMode {
    /// Move the rectangle; `center` is where it was (frame fractions).
    Move { center: [f32; 2] },
    /// Resize about the rectangle's centre.
    Corner { center: [f32; 2] },
    /// Draw a new rectangle from this corner (frame fractions).
    Draw { origin: [f32; 2] },
}

/// What a focus drag on the preview changes.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Target {
    /// The fixed focus (a block without motion).
    Focus,
    /// A recorded path's offset; the offset when the drag started.
    Offset([f32; 2]),
    /// A glide's start or end point.
    GlideFrom,
    GlideTo,
    /// Only the amount (drawing a rectangle over a recorded path).
    Amount,
}

#[derive(Copy, Clone, Debug)]
pub struct FocusDrag {
    pub id: ClipId,
    pub mode: FocusMode,
    pub target: Target,
    pub start_pointer: Pos2,
}

/// The block after a focus edit on `target` (pure; clamped by `set_zoom`).
pub fn edited(block: &ZoomBlock, target: Target, mode: FocusMode, edit: FocusEdit) -> ZoomBlock {
    let mut b = block.clone();
    if let Some(a) = edit.amount {
        b.amount = a;
    }
    let Some(f) = edit.focus else { return b };
    match (target, &mut b.motion) {
        (Target::Focus, _) => b.focus = f,
        (Target::Offset(start), Some(FocusMotion::Path(p))) => {
            if let FocusMode::Move { center } = mode {
                p.offset = [start[0] + f[0] - center[0], start[1] + f[1] - center[1]];
            }
        }
        (Target::GlideFrom, Some(FocusMotion::Glide { from, .. })) => *from = f,
        (Target::GlideTo, Some(FocusMotion::Glide { to, .. })) => *to = f,
        _ => {}
    }
    b
}

/// The glide end a click or a drawn rectangle sets at `t`: the start point
/// in the first half of the block, the end point in the second.
pub fn glide_end_at(block: &ZoomBlock, t: Time) -> Target {
    if t < block.start + Time(block.duration.0 / 2) { Target::GlideFrom } else { Target::GlideTo }
}

/// What a focus drag sets: a focus point, and for resizing / drawing an amount too.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FocusEdit {
    pub focus: Option<[f32; 2]>,
    pub amount: Option<f32>,
}

fn frac(p: Pos2, canvas: Rect) -> [f32; 2] {
    [(p.x - canvas.left()) / canvas.width(), (p.y - canvas.top()) / canvas.height()]
}

/// Focus / amount after dragging to `p` on a preview drawn at `canvas`.
pub fn dragged(d: &FocusDrag, p: Pos2, canvas: Rect) -> FocusEdit {
    let n = frac(p, canvas);
    match d.mode {
        FocusMode::Move { center } => {
            let delta = p - d.start_pointer;
            FocusEdit {
                focus: Some([
                    (center[0] + delta.x / canvas.width()).clamp(0.0, 1.0),
                    (center[1] + delta.y / canvas.height()).clamp(0.0, 1.0),
                ]),
                amount: None,
            }
        }
        FocusMode::Corner { center } => {
            let half = (n[0] - center[0]).abs().max((n[1] - center[1]).abs()).max(1e-3);
            FocusEdit { focus: None, amount: Some((0.5 / half).clamp(MIN_ZOOM_AMOUNT, MAX_ZOOM_AMOUNT)) }
        }
        FocusMode::Draw { origin } => {
            let (dx, dy) = (n[0] - origin[0], n[1] - origin[1]);
            let side = dx.abs().max(dy.abs());
            let rect = [
                if dx < 0.0 { origin[0] - side } else { origin[0] },
                if dy < 0.0 { origin[1] - side } else { origin[1] },
                side,
                side,
            ];
            let (focus, amount) = ZoomBlock::from_rect(rect);
            FocusEdit { focus: Some([focus[0].clamp(0.0, 1.0), focus[1].clamp(0.0, 1.0)]), amount: Some(amount) }
        }
    }
}

/// [`dragged`] with smart guides: a moved rectangle snaps its edges and
/// centre, a corner or a drawn rectangle snaps the pointer. Returns the edit
/// and the guide lines the rectangle sits on.
pub fn snapped(
    block: &ZoomBlock,
    d: &FocusDrag,
    p: Pos2,
    canvas: Rect,
    snap: &crate::guides::Snapper,
) -> (FocusEdit, Vec<crate::guides::Line>) {
    let to_frac = |r: Rect| crate::preview_handles::to_frac(r, canvas);
    let rect_of = |edit: &FocusEdit, focus: [f32; 2]| {
        let z = ZoomBlock { amount: edit.amount.unwrap_or(block.amount), ..block.clone() };
        to_frac(screen_rect(&z, focus, canvas))
    };
    let mut edit = match d.mode {
        FocusMode::Move { .. } => dragged(d, p, canvas),
        FocusMode::Corner { .. } | FocusMode::Draw { .. } => {
            let n = snap.snap_point(frac(p, canvas));
            dragged(d, canvas.min + Vec2::new(n[0] * canvas.width(), n[1] * canvas.height()), canvas)
        }
    };
    if let (FocusMode::Move { .. }, Some(f)) = (d.mode, edit.focus) {
        let [dx, dy] = snap.snap_rect(rect_of(&edit, f));
        edit.focus = Some([(f[0] + dx).clamp(0.0, 1.0), (f[1] + dy).clamp(0.0, 1.0)]);
    }
    // Where the rectangle ends up: the edited focus, or (amount only) the
    // rectangle the corner was dragged from.
    let focus = edit.focus.unwrap_or(match d.mode {
        FocusMode::Corner { center } | FocusMode::Move { center } => center,
        FocusMode::Draw { origin } => origin,
    });
    (edit, snap.lines(rect_of(&edit, focus)))
}

/// The full-zoom rectangle around `focus` on a preview drawn at `canvas`.
fn screen_rect(z: &ZoomBlock, focus: [f32; 2], canvas: Rect) -> Rect {
    let r = ZoomBlock { focus, motion: None, ..z.clone() }.focus_rect();
    Rect::from_min_size(
        canvas.min + Vec2::new(r[0] * canvas.width(), r[1] * canvas.height()),
        Vec2::new(r[2] * canvas.width(), r[3] * canvas.height()),
    )
}

/// Whether the preview is currently the zoom focus editor (a block is
/// selected, playback is paused, no camera take is recording and the
/// unzoomed view is on).
pub fn editing(app: &EditorApp) -> bool {
    app.tools.zoom_edit_view
        && app.tools.camera.is_none()
        && app.tools.countdown.is_none()
        && !app.player.is_playing()
        && selected(&app.project, &app.selection).is_some()
}

/// The rectangles a block shows on the preview at `t`, with what dragging
/// inside each one changes: the focus rectangle (fixed focus, or the path's
/// position now), or a glide's start and end (the one nearer in time first).
fn handles(block: &ZoomBlock, t: Time, canvas: Rect) -> Vec<(Rect, Target)> {
    match &block.motion {
        None => vec![(screen_rect(block, block.focus, canvas), Target::Focus)],
        Some(FocusMotion::Path(p)) => vec![(screen_rect(block, block.focus_at(t), canvas), Target::Offset(p.offset))],
        Some(FocusMotion::Glide { from, to }) => {
            let (a, b) = (screen_rect(block, *from, canvas), screen_rect(block, *to, canvas));
            if glide_end_at(block, t) == Target::GlideFrom {
                vec![(a, Target::GlideFrom), (b, Target::GlideTo)]
            } else {
                vec![(b, Target::GlideTo), (a, Target::GlideFrom)]
            }
        }
    }
}

/// Handle focus interaction and draw the focus marker over the unzoomed
/// preview picture `canvas`. Call only while [`editing`].
///
/// - Fixed focus: drag the rectangle to move it, a corner for the amount,
///   draw a new one, click to put the focus there.
/// - Recorded path: the rectangle is where the path is now; dragging it
///   nudges the whole path (offset), a corner or a drawn rectangle sets the
///   amount. The path is drawn as a line.
/// - Glide: two rectangles, A (start) and B (end); drag either, a corner for
///   the amount; a click or a drawn rectangle sets the end nearer in time.
pub fn focus_marker(app: &mut EditorApp, ui: &mut egui::Ui, canvas: Rect) {
    let Some(block) = selected(&app.project, &app.selection).cloned() else { return };
    let t = app.zoom_time();
    let resp = ui.interact(canvas, ui.scope_id().with("zoom-focus"), Sense::click_and_drag());
    let rects = handles(&block, t, canvas);
    let corner_of = |p: Pos2| {
        rects.iter().find_map(|(r, tg)| {
            [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()]
                .iter()
                .position(|c| c.distance(p) <= GRAB)
                .map(|i| (i, *r, *tg))
        })
    };
    let inside = |p: Pos2| rects.iter().find(|(r, _)| r.contains(p)).copied();
    let pointer = resp.interact_pointer_pos().or(resp.hover_pos());

    if app.tools.zoom_drag.is_none()
        && let Some(p) = resp.hover_pos()
    {
        match corner_of(p) {
            Some((0 | 3, ..)) => ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe),
            Some(_) => ui.ctx().set_cursor_icon(CursorIcon::ResizeNeSw),
            None if inside(p).is_some() => ui.ctx().set_cursor_icon(CursorIcon::Grab),
            None => ui.ctx().set_cursor_icon(CursorIcon::Crosshair),
        }
    }

    if resp.drag_started()
        && let Some(p) = ui.input(|i| i.pointer.press_origin())
    {
        let (mode, target) = if let Some((_, r, tg)) = corner_of(p) {
            (FocusMode::Corner { center: frac(r.center(), canvas) }, tg)
        } else if let Some((r, tg)) = inside(p) {
            (FocusMode::Move { center: frac(r.center(), canvas) }, tg)
        } else {
            let tg = match &block.motion {
                None => Target::Focus,
                Some(FocusMotion::Path(_)) => Target::Amount,
                Some(FocusMotion::Glide { .. }) => glide_end_at(&block, t),
            };
            let snap = crate::guides::Snapper::new(
                crate::preview_handles::guide_targets(app, app.player.project(), app.player.picture_time(), None),
                canvas,
                crate::preview_handles::guides_on(&app.settings, ui),
            );
            (FocusMode::Draw { origin: snap.snap_point(frac(p, canvas)) }, tg)
        };
        app.tools.zoom_drag = Some(FocusDrag { id: block.id, mode, target, start_pointer: p });
    }

    let mut project = app.project.clone();
    if let Some(d) = app.tools.zoom_drag
        && d.id == block.id
        && let Some(p) = pointer
    {
        let done = resp.drag_stopped() || !ui.input(|i| i.pointer.any_down());
        // A drawn rectangle that never grew is a click (handled below), not a zoom.
        let drew = !matches!(d.mode, FocusMode::Draw { .. }) || p.distance(d.start_pointer) >= MIN_DRAW_PX;
        if drew {
            let snap = crate::guides::Snapper::new(
                crate::preview_handles::guide_targets(app, app.player.project(), app.player.picture_time(), None),
                canvas,
                crate::preview_handles::guides_on(&app.settings, ui),
            );
            let (edit, lines) = snapped(&block, &d, p, canvas, &snap);
            app.tools.guide_lines = if done { vec![] } else { lines };
            let params = edited(&block, d.target, d.mode, edit);
            project.set_zoom(block.id, &params);
            app.apply_live(LABEL, project.clone(), done);
            if matches!(d.mode, FocusMode::Move { .. }) {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
        }
        if done {
            app.tools.zoom_drag = None;
            app.tools.guide_lines.clear();
        }
    } else if resp.clicked()
        && let Some(p) = resp.interact_pointer_pos()
    {
        let n = frac(p, canvas);
        let target = match &block.motion {
            None => Some(Target::Focus),
            Some(FocusMotion::Path(_)) => None, // a stray click must not nudge a recorded path
            Some(FocusMotion::Glide { .. }) => Some(glide_end_at(&block, t)),
        };
        if let Some(target) = target {
            let edit = FocusEdit { focus: Some([n[0].clamp(0.0, 1.0), n[1].clamp(0.0, 1.0)]), amount: None };
            project.set_zoom(block.id, &edited(&block, target, FocusMode::Draw { origin: n }, edit));
            app.apply_live(LABEL, project.clone(), true);
        }
    }

    // Draw from the block as it is now (after this frame's edits).
    let Some(block) = selected(&app.project, &app.selection).cloned() else { return };
    let rects = handles(&block, t, canvas);
    let roles = &app.theme.overlay;
    let painter = ui.painter_at(canvas.expand(HANDLE));
    let dim = crate::theme::with_alpha(roles.letterbox, 0.55);
    let to_screen = |f: [f32; 2]| canvas.min + Vec2::new(f[0] * canvas.width(), f[1] * canvas.height());
    // Dim what the zoom leaves out (around the first, most relevant rectangle).
    let rect = rects[0].0;
    for r in [
        Rect::from_min_max(canvas.min, Pos2::new(canvas.right(), rect.top())),
        Rect::from_min_max(Pos2::new(canvas.left(), rect.bottom()), canvas.max),
        Rect::from_min_max(Pos2::new(canvas.left(), rect.top()), Pos2::new(rect.left(), rect.bottom())),
        Rect::from_min_max(Pos2::new(rect.right(), rect.top()), Pos2::new(canvas.right(), rect.bottom())),
    ] {
        painter.rect_filled(r, 0.0, dim);
    }
    if block.motion.is_some() {
        // Where the camera goes over the whole block.
        let trace: Vec<Pos2> = block.focus_trace(160).into_iter().map(to_screen).collect();
        painter.add(egui::Shape::line(trace, Stroke::new(1.5, crate::theme::with_alpha(roles.clip_zoom, 0.8))));
    }
    for (i, (rect, target)) in rects.iter().enumerate() {
        let color = crate::theme::with_alpha(roles.clip_zoom, if i == 0 { 1.0 } else { 0.6 });
        painter.rect_stroke(*rect, 0.0, Stroke::new(1.5, color), StrokeKind::Middle);
        let center = rect.center();
        let tick = Stroke::new(1.0, color);
        painter.line_segment([center - Vec2::new(5.0, 0.0), center + Vec2::new(5.0, 0.0)], tick);
        painter.line_segment([center - Vec2::new(0.0, 5.0), center + Vec2::new(0.0, 5.0)], tick);
        for c in [rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()] {
            let h = Rect::from_center_size(c, Vec2::splat(HANDLE));
            painter.rect_filled(h, 1.0, color);
            painter.rect_stroke(h, 1.0, Stroke::new(1.0, roles.letterbox), StrokeKind::Outside);
        }
        let label = match target {
            Target::GlideFrom => format!("A  {:.2}×", block.amount),
            Target::GlideTo => format!("B  {:.2}×", block.amount),
            Target::Offset(_) => format!("{:.2}×  path", block.amount),
            _ => format!("{:.2}×", block.amount),
        };
        let galley = painter.layout_no_wrap(label, egui::FontId::proportional(11.0), roles.text);
        let pos = rect.left_top() + Vec2::new(4.0, 4.0);
        let chip = Rect::from_min_size(pos, galley.size()).expand(3.0);
        painter.add(crate::looks::real_colour(chip, 3.0, dim));
        painter.galley(pos, galley, roles.text);
    }
    if app.tools.zoom_drag.is_none() {
        app.tools.guide_lines.clear();
    }
    let canvas_px = [app.project.width, app.project.height];
    crate::guides::paint(ui, &app.theme, canvas, canvas, &app.tools.guide_lines, canvas_px);
}

/// How a block's focus moves, as the properties' mode switch shows it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Fixed,
    Glide,
    Path,
}

pub fn mode_of(block: &ZoomBlock) -> Mode {
    match block.motion {
        None => Mode::Fixed,
        Some(FocusMotion::Glide { .. }) => Mode::Glide,
        Some(FocusMotion::Path(_)) => Mode::Path,
    }
}

/// The block switched to a fixed focus or a glide, starting from where the
/// camera is: fixed keeps the focus at `t`; a glide starts and ends where the
/// motion did (spread out sideways from a fixed focus, so A and B don't sit
/// on top of each other).
pub fn with_mode(block: &ZoomBlock, mode: Mode, t: Time) -> ZoomBlock {
    let mut b = block.clone();
    match mode {
        Mode::Fixed => {
            b.focus = block.focus_at(t);
            b.motion = None;
        }
        Mode::Glide => {
            let (mut from, mut to) = (block.focus_at(block.start), block.focus_at(block.end() - Time(1)));
            if (from[0] - to[0]).abs() + (from[1] - to[1]).abs() < 0.02 {
                from = [(from[0] - 0.15).clamp(0.0, 1.0), from[1]];
                to = [(to[0] + 0.15).clamp(0.0, 1.0), to[1]];
            }
            b.motion = Some(FocusMotion::Glide { from, to });
        }
        Mode::Path => {}
    }
    b
}

/// The camera section's head: the focus mode switch. Returns whether the
/// mode changed (an undo step already made; the rest of the panel waits a frame).
fn mode_switch(app: &mut EditorApp, ui: &mut egui::Ui, block: &ZoomBlock) -> bool {
    let theme = app.theme.clone();
    crate::widgets::section(ui, &theme, "Camera follow");
    let mode = mode_of(block);
    let mut pick = mode;
    let mut options = vec![(Mode::Fixed, "Fixed"), (Mode::Glide, "Start to end")];
    if mode == Mode::Path {
        options.push((Mode::Path, "Recorded"));
    }
    ui.horizontal(|ui| {
        crate::widgets::row_label(ui, "Focus", theme.roles.text_hint);
        crate::widgets::segmented(ui, &theme, &mut pick, &options);
    });
    if pick == mode {
        return false;
    }
    let (id, params) = (block.id, with_mode(block, pick, app.zoom_time()));
    app.edit("Camera mode", |p| p.set_zoom(id, &params));
    true
}

/// Live recording: the speed switch and the Record camera button.
fn record_controls(app: &mut EditorApp, ui: &mut egui::Ui) {
    let theme = app.theme.clone();
    ui.add_space(crate::style::S6);
    let mut rate = app.settings.camera_rate;
    ui.horizontal(|ui| {
        crate::widgets::row_label(ui, "Record at", theme.roles.text_hint);
        crate::widgets::segmented(ui, &theme, &mut rate, &[(100, "100%"), (50, "50%"), (25, "25%")]);
    });
    if rate != app.settings.camera_rate {
        app.settings.camera_rate = rate;
        app.settings.save();
    }
    let mut countdown = crate::camera_ui::valid_countdown(app.settings.camera_countdown);
    ui.horizontal(|ui| {
        crate::widgets::row_label(ui, "Countdown", theme.roles.text_hint);
        crate::widgets::segmented(ui, &theme, &mut countdown, &[(0, "None"), (3, "3 s"), (5, "5 s"), (10, "10 s")]);
    });
    if countdown != app.settings.camera_countdown {
        app.settings.camera_countdown = countdown;
        app.settings.save();
    }
    let key = app.keymap.bindings(crate::keymap::Action::RecordCamera).first().map(|b| b.label());
    let label = if app.tools.countdown.is_some() {
        "Cancel countdown".to_string()
    } else {
        match key {
            Some(k) => format!("Record camera ({k} starts at once)"),
            None => "Record camera".to_string(),
        }
    };
    if crate::widgets::primary_button(ui, &theme, &label)
        .on_hover_text(
            "Counts down (see Countdown) with the playhead at the start, so you can put the camera on the subject, \
             then plays the block (only the in/out part when the marks sit inside it) while the focus follows the \
             mouse on the preview. Click again or press Esc to cancel the countdown. The R key skips the countdown: \
             hold it and release to stop, or press it again. 50% and 25% play slower and silent, for fast action.",
        )
        .clicked()
    {
        crate::camera_ui::start_countdown(app);
    }
    crate::widgets::hint(
        ui,
        &theme,
        "Slower speeds make fast action easier to follow; the path is smoothed afterwards.",
    );
}

/// A labelled row, controls right-aligned.
fn row<R>(ui: &mut egui::Ui, label: &str, hint: egui::Color32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        crate::widgets::row_label(ui, label, hint);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add).inner
    })
    .inner
}

/// Properties of the selected zoom block. Changes apply live and each
/// gesture is one undo step.
pub fn properties(app: &mut EditorApp, ui: &mut egui::Ui, block: &ZoomBlock) {
    let r = app.theme.roles.clone();
    let project = app.player.project().clone();
    ui.label(RichText::new("Zoom").color(r.text).font(crate::style::semibold(crate::style::TEXT_BODY)));
    ui.add_space(4.0);
    for (k, v) in
        [("Start", block.start.to_string()), ("End", block.end().to_string()), ("Duration", block.duration.to_string())]
    {
        row(ui, k, r.text_hint, |ui| ui.label(RichText::new(v).color(r.text)));
    }
    ui.add_space(6.0);

    let mut params = block.clone();
    let mut change: Option<bool> = None; // Some(done)
    let mut note = |resp: &egui::Response| {
        if resp.changed() || resp.drag_stopped() || resp.lost_focus() {
            change = Some(!resp.dragged() && !resp.has_focus());
        }
    };
    row(ui, "Amount", r.text_hint, |ui| {
        let resp = crate::widgets::field(
            ui,
            egui::DragValue::new(&mut params.amount)
                .range(MIN_ZOOM_AMOUNT..=MAX_ZOOM_AMOUNT)
                .speed(0.01)
                .fixed_decimals(2)
                .suffix("×"),
        );
        note(
            &resp.on_hover_text("How far it zooms in (1× to 4×). Also: drag a corner of the rectangle on the preview."),
        );
    });
    let secs = |t: Time| t.as_seconds() as f32;
    let (mut ease_in, mut ease_out) = (secs(block.ease_in), secs(block.ease_out));
    let total = secs(block.duration);
    row(ui, "Ease in", r.text_hint, |ui| {
        let resp = crate::widgets::field(
            ui,
            egui::DragValue::new(&mut ease_in)
                .range(0.0..=(total - ease_out).max(0.0))
                .speed(0.02)
                .fixed_decimals(2)
                .suffix(" s"),
        );
        note(&resp.on_hover_text("Time to reach full zoom (a smooth curve)"));
    });
    row(ui, "Ease out", r.text_hint, |ui| {
        let resp = crate::widgets::field(
            ui,
            egui::DragValue::new(&mut ease_out)
                .range(0.0..=(total - ease_in).max(0.0))
                .speed(0.02)
                .fixed_decimals(2)
                .suffix(" s"),
        );
        note(&resp.on_hover_text("Time to zoom back out (a smooth curve)"));
    });
    params.ease_in = Time::from_seconds(ease_in as f64);
    params.ease_out = Time::from_seconds(ease_out as f64);

    if mode_switch(app, ui, block) {
        return;
    }
    let pct = |ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>| {
        crate::widgets::field(ui, egui::DragValue::new(v).range(range).speed(0.25).fixed_decimals(1).suffix(" %"))
    };
    match &mut params.motion {
        None => {
            let mut focus = [block.focus[0] * 100.0, block.focus[1] * 100.0];
            for (i, label) in ["Focus X", "Focus Y"].into_iter().enumerate() {
                row(ui, label, r.text_hint, |ui| {
                    note(
                        &pct(ui, &mut focus[i], 0.0..=100.0)
                            .on_hover_text("What the zoom centres on, as a position in the frame"),
                    );
                });
            }
            params.focus = [focus[0] / 100.0, focus[1] / 100.0];
        }
        Some(FocusMotion::Glide { from, to }) => {
            for (end, label, tip) in [
                (from, "Start", "Where the camera looks when the zoom has eased in (A on the preview)"),
                (to, "End", "Where it has moved to when the zoom starts to ease out (B on the preview)"),
            ] {
                let mut v = [end[0] * 100.0, end[1] * 100.0];
                for (i, axis) in ["X", "Y"].into_iter().enumerate() {
                    row(ui, &format!("{label} {axis}"), r.text_hint, |ui| {
                        note(&pct(ui, &mut v[i], 0.0..=100.0).on_hover_text(tip))
                    });
                }
                *end = [v[0] / 100.0, v[1] / 100.0];
            }
        }
        Some(FocusMotion::Path(path)) => {
            let mut smooth = path.smoothing * 100.0;
            row(ui, "Smoothing", r.text_hint, |ui| {
                note(&pct(ui, &mut smooth, 0.0..=100.0).on_hover_text(
                    "How much the recorded path is smoothed (0 = exactly as recorded). Works without recording again.",
                ));
            });
            path.smoothing = smooth / 100.0;
            let mut off = [path.offset[0] * 100.0, path.offset[1] * 100.0];
            for (i, label) in ["Offset X", "Offset Y"].into_iter().enumerate() {
                row(ui, label, r.text_hint, |ui| {
                    note(
                        &pct(ui, &mut off[i], -100.0..=100.0)
                            .on_hover_text("Nudge the whole path. Also: drag the rectangle on the preview."),
                    );
                });
            }
            path.offset = [off[0] / 100.0, off[1] / 100.0];
            let mut scale = path.scale * 100.0;
            row(ui, "Movement", r.text_hint, |ui| {
                note(&pct(ui, &mut scale, 0.0..=void_core::camera::MAX_PATH_SCALE * 100.0).on_hover_text(
                    "How far the camera moves, about the path's centre: 100 % as recorded, 50 % half as far, 0 % stands still",
                ));
            });
            path.scale = scale / 100.0;
        }
    }

    if let Some(done) = change {
        let mut p = (*project).clone();
        p.set_zoom(block.id, &params);
        app.apply_live(LABEL, p, done);
    }

    ui.horizontal(|ui| match &block.motion {
        None => {
            if crate::widgets::add_button_enabled(
                ui,
                block.focus != [0.5, 0.5],
                egui::Button::new("Centre focus").small(),
            )
            .clicked()
            {
                let id = block.id;
                let mut params = block.clone();
                params.focus = [0.5, 0.5];
                app.edit("Centre zoom focus", |p| p.set_zoom(id, &params));
            }
        }
        Some(FocusMotion::Glide { from, to }) => {
            if crate::widgets::button(ui, "Swap start and end").clicked() {
                let id = block.id;
                let params = ZoomBlock { motion: Some(FocusMotion::Glide { from: *to, to: *from }), ..block.clone() };
                app.edit("Swap camera start and end", |p| p.set_zoom(id, &params));
            }
        }
        Some(FocusMotion::Path(path)) => {
            if crate::widgets::add_button_enabled(
                ui,
                path.offset != [0.0, 0.0] || path.scale != 1.0,
                egui::Button::new("Reset nudge").small(),
            )
            .clicked()
            {
                let id = block.id;
                let mut path = path.clone();
                path.offset = [0.0, 0.0];
                path.scale = 1.0;
                let params = ZoomBlock { motion: Some(FocusMotion::Path(path)), ..block.clone() };
                app.edit("Reset camera nudge", |p| p.set_zoom(id, &params));
            }
        }
    });

    let mut zoom_captions = block.zoom_captions;
    crate::widgets::checkbox(ui, &mut zoom_captions, "Zoom captions too").on_hover_text(
        "Off: captions stay where they are while the picture zooms. On: they zoom with it. Other text always zooms",
    );
    if zoom_captions != block.zoom_captions {
        let params = ZoomBlock { zoom_captions, ..block.clone() };
        app.edit("Zoom captions", |p| p.set_zoom(params.id, &params));
    }

    record_controls(app, ui);
    ui.add_space(6.0);
    let resp = crate::widgets::checkbox(
        ui,
        &mut app.tools.zoom_edit_view,
        RichText::new("Edit focus on the unzoomed frame").color(r.text),
    )
    .on_hover_text(
        "On: the preview shows the whole frame with the focus rectangle while paused. Off: it shows the zoomed result.",
    );
    if resp.changed() {
        app.tools.zoom_drag = None;
    }
    ui.label(
        RichText::new(match &block.motion {
            None => "Drag the rectangle on the preview to move the focus, a corner to change the amount, or draw a new one. Delete removes the block.",
            Some(FocusMotion::Glide { .. }) => "Drag A or B on the preview to place the start and end, a corner to change the amount; a click moves the end nearer the playhead.",
            Some(FocusMotion::Path(_)) => "Drag the rectangle on the preview to nudge the whole path, a corner to change the amount. Mark in/out inside the block and record to redo just that part.",
        })
            .size(crate::style::TEXT_MICRO)
            .color(r.text_disabled),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas() -> Rect {
        Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(800.0, 450.0))
    }

    fn at(f: [f32; 2]) -> Pos2 {
        let c = canvas();
        c.min + Vec2::new(f[0] * c.width(), f[1] * c.height())
    }

    #[test]
    fn new_block_range_prefers_marks_then_selection_then_default() {
        let mut p = Project::default();
        let src = p.add_source(void_core::Source {
            id: 0,
            path: "x.mp4".into(),
            name: "x".into(),
            duration: Time::from_seconds(20.0),
            video: None,
            audio: vec![void_core::SourceAudio { stream: 1, channels: 2, sample_rate: 48000, title: None }],
            fingerprint: None,
        });
        let ids = p.append_source(src);
        let none = BTreeSet::new();
        let at = Time::from_seconds(5.0);
        // Nothing selected, no marks: the default length at the playhead.
        let (s, l, _) = new_block_range(&p, &none, at);
        assert_eq!((s, l), (at, Time::from_seconds(void_core::DEFAULT_ZOOM_SECONDS)));
        // Selected clips: their span.
        let sel: BTreeSet<ClipId> = ids.iter().copied().collect();
        let (s, l, what) = new_block_range(&p, &sel, at);
        assert_eq!((s, l, what), (Time::ZERO, Time::from_seconds(20.0), "the selected clips"));
        // Marks beat the selection.
        p.in_point = Some(Time::from_seconds(2.0));
        p.out_point = Some(Time::from_seconds(4.0));
        let (s, l, what) = new_block_range(&p, &sel, at);
        assert_eq!((s, l, what), (Time::from_seconds(2.0), Time::from_seconds(2.0), "the marked range"));
    }

    #[test]
    fn moving_the_rectangle_moves_the_focus() {
        let d = FocusDrag {
            id: 1,
            mode: FocusMode::Move { center: [0.5, 0.5] },
            target: Target::Focus,
            start_pointer: at([0.5, 0.5]),
        };
        let e = dragged(&d, at([0.7, 0.4]), canvas());
        let f = e.focus.unwrap();
        assert!((f[0] - 0.7).abs() < 1e-5 && (f[1] - 0.4).abs() < 1e-5);
        assert_eq!(e.amount, None);
        // Dragged past the frame: clamped to it.
        assert_eq!(dragged(&d, at([2.0, -1.0]), canvas()).focus, Some([1.0, 0.0]));
    }

    #[test]
    fn dragging_a_corner_changes_the_amount() {
        // Rectangle centred at the middle; the pointer a quarter of the frame
        // from the centre = a half-size window = 2×.
        let d = FocusDrag {
            id: 1,
            mode: FocusMode::Corner { center: [0.5, 0.5] },
            target: Target::Focus,
            start_pointer: at([0.75, 0.75]),
        };
        let e = dragged(&d, at([0.75, 0.75]), canvas());
        assert!((e.amount.unwrap() - 2.0).abs() < 1e-5);
        assert_eq!(e.focus, None);
        assert_eq!(dragged(&d, at([0.55, 0.5]), canvas()).amount, Some(MAX_ZOOM_AMOUNT));
        assert_eq!(dragged(&d, at([3.0, 3.0]), canvas()).amount, Some(MIN_ZOOM_AMOUNT));
    }

    #[test]
    fn drawing_a_rectangle_sets_focus_and_amount() {
        let d = FocusDrag {
            id: 1,
            mode: FocusMode::Draw { origin: [0.2, 0.2] },
            target: Target::Focus,
            start_pointer: at([0.2, 0.2]),
        };
        let e = dragged(&d, at([0.7, 0.4]), canvas());
        let f = e.focus.unwrap();
        // Larger side 0.5 → 2×, a square (in frame fractions) centred on (0.45, 0.45).
        assert!((e.amount.unwrap() - 2.0).abs() < 1e-5);
        assert!((f[0] - 0.45).abs() < 1e-5 && (f[1] - 0.45).abs() < 1e-5, "{f:?}");
        // Drawing up and to the left works too.
        let d = FocusDrag {
            id: 1,
            mode: FocusMode::Draw { origin: [0.8, 0.8] },
            target: Target::Focus,
            start_pointer: at([0.8, 0.8]),
        };
        let f = dragged(&d, at([0.4, 0.7]), canvas()).focus.unwrap();
        assert!((f[0] - 0.6).abs() < 1e-5 && (f[1] - 0.6).abs() < 1e-5, "{f:?}");
    }

    fn path_block() -> ZoomBlock {
        let mut b = ZoomBlock::new(1, Time::from_seconds(10.0), Time::from_seconds(4.0));
        let fps = void_core::Rational::new(30, 1);
        let mut rec = void_core::Recorder::new((b.start, b.end()), fps);
        for n in 0..120 {
            rec.sample(b.start + Time::from_frame(n, fps), [0.3 + n as f32 / 400.0, 0.5]);
        }
        b.apply_take((b.start, b.end()), rec.samples(), fps);
        b
    }

    #[test]
    fn dragging_a_path_nudges_its_offset_and_clicks_leave_it_alone() {
        let b = path_block();
        let t = b.start + Time::from_seconds(2.0);
        let before = b.focus_at(t);
        let mode = FocusMode::Move { center: [0.5, 0.5] };
        let e = FocusEdit { focus: Some([0.6, 0.45]), amount: None };
        let moved = edited(&b, Target::Offset([0.0, 0.0]), mode, e);
        let after = moved.focus_at(t);
        assert!((after[0] - before[0] - 0.1).abs() < 1e-4 && (after[1] - before[1] + 0.05).abs() < 1e-4);
        // A drawn rectangle over a path changes only the amount.
        let drawn = edited(
            &b,
            Target::Amount,
            FocusMode::Draw { origin: [0.1, 0.1] },
            FocusEdit { focus: Some([0.9, 0.9]), amount: Some(3.0) },
        );
        assert_eq!(drawn.amount, 3.0);
        assert_eq!(drawn.motion, b.motion);
    }

    #[test]
    fn glide_ends_are_placed_by_the_playhead_half_and_modes_switch_without_jumps() {
        let b = ZoomBlock::new(1, Time::from_seconds(10.0), Time::from_seconds(4.0));
        let g = with_mode(&b, Mode::Glide, b.start);
        let Some(FocusMotion::Glide { from, to }) = g.motion else { panic!() };
        assert!(from[0] < to[0], "a fixed focus spreads into two points");
        assert_eq!(glide_end_at(&g, Time::from_seconds(11.0)), Target::GlideFrom);
        assert_eq!(glide_end_at(&g, Time::from_seconds(13.0)), Target::GlideTo);
        let e = FocusEdit { focus: Some([0.9, 0.1]), amount: None };
        let moved = edited(&g, Target::GlideTo, FocusMode::Draw { origin: [0.0, 0.0] }, e);
        assert_eq!(moved.motion, Some(FocusMotion::Glide { from, to: [0.9, 0.1] }));
        // Back to fixed: the focus is where the camera was at the playhead.
        let p = path_block();
        let t = p.start + Time::from_seconds(1.0);
        let f = with_mode(&p, Mode::Fixed, t);
        assert!(f.motion.is_none());
        assert_eq!(f.focus, p.focus_at(t));
        assert_eq!(mode_of(&p), Mode::Path);
        assert_eq!(mode_of(&f), Mode::Fixed);
    }

    #[test]
    fn focus_rectangles_snap_to_guides_unless_alt_is_held() {
        use crate::guides::{Snapper, Targets};
        // 2× zoom: the rectangle is half the frame (400×225 on this canvas).
        let mut b = ZoomBlock::new(1, Time::ZERO, Time::from_seconds(3.0));
        b.amount = 2.0;
        b.focus = [0.5, 0.5];
        let on = Snapper::new(Targets::frame(), canvas(), true);
        // Moved so its centre is 4 px right of the frame centre: snaps back.
        let d = FocusDrag {
            id: 1,
            mode: FocusMode::Move { center: [0.5, 0.5] },
            target: Target::Focus,
            start_pointer: at([0.5, 0.5]),
        };
        let p = at([0.5, 0.5]) + Vec2::new(4.0, 0.0);
        let (e, lines) = snapped(&b, &d, p, canvas(), &on);
        assert!((e.focus.unwrap()[0] - 0.5).abs() < 1e-5, "{e:?}");
        assert!(!lines.is_empty());
        let off = Snapper::new(Targets::frame(), canvas(), false);
        let (e, lines) = snapped(&b, &d, p, canvas(), &off);
        assert_eq!(e, dragged(&d, p, canvas()));
        assert!(lines.is_empty());
        // Drawing: the pointer 3 px off the right third lands on it.
        let d = FocusDrag {
            id: 1,
            mode: FocusMode::Draw { origin: [0.1, 0.1] },
            target: Target::Focus,
            start_pointer: at([0.1, 0.1]),
        };
        let p = at([2.0 / 3.0, 2.0 / 3.0]) + Vec2::new(3.0, -2.0);
        let (e, _) = snapped(&b, &d, p, canvas(), &on);
        let exact = dragged(&d, at([2.0 / 3.0, 2.0 / 3.0]), canvas());
        assert!((e.amount.unwrap() - exact.amount.unwrap()).abs() < 1e-4, "{e:?} {exact:?}");
    }
}

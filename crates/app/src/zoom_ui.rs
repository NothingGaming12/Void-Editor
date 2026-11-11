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

use crate::app::EditorApp;
use egui::{CursorIcon, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use std::collections::BTreeSet;
use void_core::{ClipId, MAX_ZOOM_AMOUNT, MIN_ZOOM_AMOUNT, Project, Time, ZoomBlock};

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

#[derive(Copy, Clone, Debug)]
pub struct FocusDrag {
    pub id: ClipId,
    pub mode: FocusMode,
    pub start_pointer: Pos2,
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

fn screen_rect(z: &ZoomBlock, canvas: Rect) -> Rect {
    let r = z.focus_rect();
    Rect::from_min_size(
        canvas.min + Vec2::new(r[0] * canvas.width(), r[1] * canvas.height()),
        Vec2::new(r[2] * canvas.width(), r[3] * canvas.height()),
    )
}

/// Whether the preview is currently the zoom focus editor (a block is
/// selected, playback is paused and the unzoomed view is on).
pub fn editing(app: &EditorApp) -> bool {
    app.zoom_edit_view && !app.player.is_playing() && selected(&app.project, &app.selection).is_some()
}

/// Handle focus interaction and draw the focus marker over the unzoomed
/// preview picture `canvas`. Call only while [`editing`].
pub fn focus_marker(app: &mut EditorApp, ui: &mut egui::Ui, canvas: Rect) {
    let Some(block) = selected(&app.project, &app.selection).cloned() else { return };
    let resp = ui.interact(canvas, ui.scope_id().with("zoom-focus"), Sense::click_and_drag());
    let rect = screen_rect(&block, canvas);
    let corners = [rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()];
    let pointer = resp.interact_pointer_pos().or(resp.hover_pos());

    if app.zoom_drag.is_none()
        && let Some(p) = resp.hover_pos()
    {
        match corners.iter().position(|c| c.distance(p) <= GRAB) {
            Some(0 | 3) => ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe),
            Some(_) => ui.ctx().set_cursor_icon(CursorIcon::ResizeNeSw),
            None if rect.contains(p) => ui.ctx().set_cursor_icon(CursorIcon::Grab),
            None => ui.ctx().set_cursor_icon(CursorIcon::Crosshair),
        }
    }

    if resp.drag_started()
        && let Some(p) = ui.input(|i| i.pointer.press_origin())
    {
        let center = frac(rect.center(), canvas);
        let mode = if corners.iter().any(|c| c.distance(p) <= GRAB) {
            FocusMode::Corner { center }
        } else if rect.contains(p) {
            FocusMode::Move { center }
        } else {
            FocusMode::Draw { origin: frac(p, canvas) }
        };
        app.zoom_drag = Some(FocusDrag { id: block.id, mode, start_pointer: p });
    }

    let mut project = app.project.clone();
    if let Some(d) = app.zoom_drag
        && d.id == block.id
        && let Some(p) = pointer
    {
        let done = resp.drag_stopped() || !ui.input(|i| i.pointer.any_down());
        // A drawn rectangle that never grew is a click (handled below), not a zoom.
        let drew = !matches!(d.mode, FocusMode::Draw { .. }) || p.distance(d.start_pointer) >= MIN_DRAW_PX;
        if drew {
            let edit = dragged(&d, p, canvas);
            let mut params = block.clone();
            params.focus = edit.focus.unwrap_or(params.focus);
            params.amount = edit.amount.unwrap_or(params.amount);
            project.set_zoom(block.id, &params);
            app.apply_live(LABEL, project.clone(), done);
            if matches!(d.mode, FocusMode::Move { .. }) {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
        }
        if done {
            app.zoom_drag = None;
        }
    } else if resp.clicked()
        && let Some(p) = resp.interact_pointer_pos()
    {
        let n = frac(p, canvas);
        let mut params = block.clone();
        params.focus = [n[0].clamp(0.0, 1.0), n[1].clamp(0.0, 1.0)];
        project.set_zoom(block.id, &params);
        app.apply_live(LABEL, project.clone(), true);
    }

    // Draw from the block as it is now (after this frame's edits).
    let Some(block) = selected(&app.project, &app.selection).cloned() else { return };
    let rect = screen_rect(&block, canvas);
    let roles = &app.theme.roles;
    let painter = ui.painter_at(canvas.expand(HANDLE));
    // Dim what the zoom leaves out.
    let dim = crate::theme::with_alpha(roles.letterbox, 0.55);
    for r in [
        Rect::from_min_max(canvas.min, Pos2::new(canvas.right(), rect.top())),
        Rect::from_min_max(Pos2::new(canvas.left(), rect.bottom()), canvas.max),
        Rect::from_min_max(Pos2::new(canvas.left(), rect.top()), Pos2::new(rect.left(), rect.bottom())),
        Rect::from_min_max(Pos2::new(rect.right(), rect.top()), Pos2::new(canvas.right(), rect.bottom())),
    ] {
        painter.rect_filled(r, 0.0, dim);
    }
    painter.rect_stroke(rect, 0.0, Stroke::new(1.5, roles.clip_zoom), StrokeKind::Middle);
    let center = rect.center();
    let tick = Stroke::new(1.0, roles.clip_zoom);
    painter.line_segment([center - Vec2::new(5.0, 0.0), center + Vec2::new(5.0, 0.0)], tick);
    painter.line_segment([center - Vec2::new(0.0, 5.0), center + Vec2::new(0.0, 5.0)], tick);
    for c in [rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()] {
        let h = Rect::from_center_size(c, Vec2::splat(HANDLE));
        painter.rect_filled(h, 1.0, roles.clip_zoom);
        painter.rect_stroke(h, 1.0, Stroke::new(1.0, roles.letterbox), StrokeKind::Outside);
    }
    let label = format!("{:.2}×", block.amount);
    let galley = painter.layout_no_wrap(label, egui::FontId::proportional(11.0), roles.text);
    let pos = rect.left_top() + Vec2::new(4.0, 4.0);
    painter.rect_filled(Rect::from_min_size(pos, galley.size()).expand(3.0), 3.0, dim);
    painter.galley(pos, galley, roles.text);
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

    let mut focus = [block.focus[0] * 100.0, block.focus[1] * 100.0];
    for (i, label) in ["Focus X", "Focus Y"].into_iter().enumerate() {
        row(ui, label, r.text_hint, |ui| {
            let resp = crate::widgets::field(
                ui,
                egui::DragValue::new(&mut focus[i]).range(0.0..=100.0).speed(0.25).fixed_decimals(1).suffix(" %"),
            );
            note(&resp.on_hover_text("What the zoom centres on, as a position in the frame"));
        });
    }
    params.focus = [focus[0] / 100.0, focus[1] / 100.0];

    if let Some(done) = change {
        let mut p = (*project).clone();
        p.set_zoom(block.id, &params);
        app.apply_live(LABEL, p, done);
    }

    ui.horizontal(|ui| {
        if ui.add_enabled(block.focus != [0.5, 0.5], egui::Button::new("Centre focus").small()).clicked() {
            let id = block.id;
            let mut params = block.clone();
            params.focus = [0.5, 0.5];
            app.edit("Centre zoom focus", |p| p.set_zoom(id, &params));
        }
    });
    ui.add_space(6.0);
    let resp = ui
        .checkbox(&mut app.zoom_edit_view, RichText::new("Edit focus on the unzoomed frame").color(r.text))
        .on_hover_text("On: the preview shows the whole frame with the focus rectangle while paused. Off: it shows the zoomed result.");
    if resp.changed() {
        app.zoom_drag = None;
    }
    ui.label(
        RichText::new("Drag the rectangle on the preview to move the focus, a corner to change the amount, or draw a new one. Delete removes the block.")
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
        let d = FocusDrag { id: 1, mode: FocusMode::Move { center: [0.5, 0.5] }, start_pointer: at([0.5, 0.5]) };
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
        let d = FocusDrag { id: 1, mode: FocusMode::Corner { center: [0.5, 0.5] }, start_pointer: at([0.75, 0.75]) };
        let e = dragged(&d, at([0.75, 0.75]), canvas());
        assert!((e.amount.unwrap() - 2.0).abs() < 1e-5);
        assert_eq!(e.focus, None);
        assert_eq!(dragged(&d, at([0.55, 0.5]), canvas()).amount, Some(MAX_ZOOM_AMOUNT));
        assert_eq!(dragged(&d, at([3.0, 3.0]), canvas()).amount, Some(MIN_ZOOM_AMOUNT));
    }

    #[test]
    fn drawing_a_rectangle_sets_focus_and_amount() {
        let d = FocusDrag { id: 1, mode: FocusMode::Draw { origin: [0.2, 0.2] }, start_pointer: at([0.2, 0.2]) };
        let e = dragged(&d, at([0.7, 0.4]), canvas());
        let f = e.focus.unwrap();
        // Larger side 0.5 → 2×, a square (in frame fractions) centred on (0.45, 0.45).
        assert!((e.amount.unwrap() - 2.0).abs() < 1e-5);
        assert!((f[0] - 0.45).abs() < 1e-5 && (f[1] - 0.45).abs() < 1e-5, "{f:?}");
        // Drawing up and to the left works too.
        let d = FocusDrag { id: 1, mode: FocusMode::Draw { origin: [0.8, 0.8] }, start_pointer: at([0.8, 0.8]) };
        let f = dragged(&d, at([0.4, 0.7]), canvas()).focus.unwrap();
        assert!((f[0] - 0.6).abs() < 1e-5 && (f[1] - 0.6).abs() < 1e-5, "{f:?}");
    }
}

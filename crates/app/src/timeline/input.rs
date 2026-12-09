//! Pointer input: reading it once per frame, navigation (wheel pans,
//! Ctrl+wheel or pinch zooms at the cursor, Shift+wheel scrolls tracks,
//! middle-drag pans), the resize cursor over grabbable edges, and keeping
//! the playhead in view while playing.

use super::*;

/// This frame's pointer input on the timeline.
pub(super) struct Input {
    /// The whole widget's response (clicks, drags, context menu, drops).
    pub(super) resp: egui::Response,
    /// The pointer, while it is over the widget.
    pub(super) hover: Option<Pos2>,
    pub(super) modifiers: egui::Modifiers,
    /// The pointer wherever it is (a drag may leave the widget).
    pub(super) pointer: Option<Pos2>,
    scroll_delta: Vec2,
    zoom_delta: f32,
}

impl Input {
    /// Claims the whole widget `full` for clicks and drags and reads the input.
    pub(super) fn read(ui: &mut egui::Ui, full: Rect) -> Self {
        let resp = ui.interact(full, ui.scope_id().with("timeline"), Sense::click_and_drag());
        let hover = resp.hover_pos();
        let (scroll_delta, zoom_delta, modifiers, pointer) =
            ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers, i.pointer.interact_pos()));
        Self { resp, hover, modifiers, pointer, scroll_delta, zoom_delta }
    }
}

impl TimelineView {
    /// Wheel, pinch and middle-drag navigation.
    pub(super) fn navigate(&mut self, input: &Input, area: Areas) {
        let Areas { ruler, lanes, .. } = area;
        let (resp, hover, modifiers) = (&input.resp, input.hover, input.modifiers);
        let (scroll_delta, zoom_delta) = (input.scroll_delta, input.zoom_delta);
        if let Some(pos) = hover.filter(|p| lanes.union(ruler).contains(*p)) {
            if modifiers.command && scroll_delta.y != 0.0 {
                self.zoom_at(lanes, pos.x, (scroll_delta.y / 200.0).exp());
            } else if zoom_delta != 1.0 {
                self.zoom_at(lanes, pos.x, zoom_delta);
            } else if modifiers.shift {
                self.scroll_y -= scroll_delta.y + scroll_delta.x;
            } else {
                let dx = if scroll_delta.x != 0.0 { scroll_delta.x } else { scroll_delta.y };
                self.scroll = (self.scroll - (dx / self.px_per_sec) as f64).max(0.0);
            }
        }
        if resp.dragged_by(egui::PointerButton::Middle) {
            self.scroll = (self.scroll - (resp.drag_delta().x / self.px_per_sec) as f64).max(0.0);
            self.scroll_y -= resp.drag_delta().y;
        }
    }

    /// The resize cursor while hovering a grabbable edge (no gesture running).
    pub(super) fn hover_cursor(&self, ui: &egui::Ui, cx: &FrameCtx, hover: Option<Pos2>) {
        let (base, base_layout, lanes) = (cx.base, cx.layout, cx.area.lanes);
        if let Some(p) = hover.filter(|_| matches!(self.drag, Drag::None))
            && let Some(Hit { edge, fade, .. }) = self.hit(base, base_layout, lanes, p)
            && (edge.is_some() || fade.is_some())
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if let Some(p) = hover.filter(|_| matches!(self.drag, Drag::None))
            && let Some((_, Some(_), _)) = self.lane_hit(base, base_layout, lanes, p)
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }

        if let Some(p) = hover.filter(|_| matches!(self.drag, Drag::None))
            && (matches!(self.transition_hit(base, base_layout, lanes, p), Some((_, Some(_))))
                || self.edge_fade_hit(base, base_layout, lanes, p, true).is_some())
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
    }

    /// Keeps the playhead in view while playing (page-style).
    pub(super) fn follow_playhead(&mut self, player: &Player, cx: &FrameCtx) {
        let (lanes, playhead) = (cx.area.lanes, cx.playhead);
        if player.is_playing() {
            let x = self.x(lanes, playhead);
            if x > lanes.right() - 20.0 || x < lanes.left() {
                self.scroll = playhead.as_seconds() - 0.1 * (lanes.width() / self.px_per_sec) as f64;
            }
        }
    }
}

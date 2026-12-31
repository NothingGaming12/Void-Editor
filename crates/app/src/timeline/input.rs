//! Pointer input: reading it once per frame, navigation (wheel pans,
//! Ctrl+wheel or pinch zooms at the cursor, Shift+wheel scrolls tracks,
//! middle-drag pans), the resize cursor over grabbable edges, and keeping
//! the playhead in view while playing; what is under the pointer (for the
//! hover fades).

use super::*;

/// This frame's pointer input on the timeline.
/// What is under the pointer while no gesture runs (drawn lit).
#[derive(Clone, Copy, Default)]
pub(super) struct Hovered {
    /// A clip, block or transition.
    pub(super) item: Option<ClipId>,
    /// A trim edge of it (a handle is drawn there).
    pub(super) edge: Option<(ClipId, Edge)>,
    /// A fade handle of an audio or text clip.
    pub(super) fade_handle: Option<(ClipId, Edge)>,
    /// A fade from / to black box.
    pub(super) fade_box: Option<(ClipId, Edge)>,
}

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
    /// Wheel, pinch and middle-drag navigation; Alt+wheel sets the track height.
    pub(super) fn navigate(&mut self, input: &Input, area: Areas) {
        let Areas { ruler, lanes, .. } = area;
        let (resp, hover, modifiers) = (&input.resp, input.hover, input.modifiers);
        let (scroll_delta, zoom_delta) = (input.scroll_delta, input.zoom_delta);
        let moved = scroll_delta != Vec2::ZERO || zoom_delta != 1.0 || resp.dragged_by(egui::PointerButton::Middle);
        if moved && hover.is_some_and(|p| lanes.union(ruler).contains(p)) {
            // Direct input wins over an eased zoom: it stops where it is.
            self.zoom_motion = None;
        }
        if let Some(pos) = hover.filter(|p| lanes.union(ruler).contains(*p)) {
            if modifiers.alt && !modifiers.command && scroll_delta != Vec2::ZERO {
                // Alt turns the wheel sideways on some systems.
                let by = scroll_delta.y + scroll_delta.x;
                self.set_track_height(self.track_height * (by / 400.0).exp());
            } else if modifiers.command && scroll_delta.y != 0.0 {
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

    /// The resize cursor while hovering a grabbable edge (no gesture
    /// running), and what is under the pointer for the hover fades (from
    /// the same hit tests).
    pub(super) fn hover_cursor(&mut self, ui: &egui::Ui, cx: &FrameCtx, hover: Option<Pos2>) {
        let (base, base_layout, lanes) = (cx.base, cx.layout, cx.area.lanes);
        let mut hovered = Hovered::default();
        if let Some(p) = hover.filter(|_| matches!(self.drag, Drag::None)) {
            let hit = self.hit(base, base_layout, lanes, p);
            let lane = self.lane_hit(base, base_layout, lanes, p);
            let transition = self.transition_hit(base, base_layout, lanes, p);
            let fade_box = self.edge_fade_hit(base, base_layout, lanes, p, false);
            let fade_inner = fade_box.and_then(|_| self.edge_fade_hit(base, base_layout, lanes, p, true));
            let resize = hit.as_ref().is_some_and(|h| h.edge.is_some() || h.fade.is_some())
                || lane.is_some_and(|(_, e, _)| e.is_some())
                || transition.as_ref().is_some_and(|(_, e)| e.is_some())
                || fade_inner.is_some();
            if resize {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            // The item a press would take, roughly in `press`'s order.
            if let Some((t, edge)) = transition {
                hovered.item = Some(t.transition.id);
                hovered.edge = edge.map(|e| (t.transition.id, e));
            } else if let Some(f) = fade_box {
                hovered.fade_box = Some(f);
            } else if let Some(h) = hit {
                hovered.item = Some(h.clip);
                hovered.edge = h.edge.map(|e| (h.clip, e));
                hovered.fade_handle = h.fade.map(|e| (h.clip, e));
            } else if let Some((id, edge, _)) = lane {
                hovered.item = Some(id);
                hovered.edge = edge.map(|e| (id, e));
            }
        }
        self.motion.set_hover(hovered.item);
        self.hovered = hovered;
    }

    /// Keeps the playhead in view while playing (page-style).
    pub(super) fn follow_playhead(&mut self, player: &Player, cx: &FrameCtx) {
        let (lanes, playhead) = (cx.area.lanes, cx.playhead);
        if player.is_playing() {
            let x = self.x(lanes, playhead);
            if x > lanes.right() - 20.0 || x < lanes.left() {
                self.zoom_motion = None;
                self.scroll = playhead.as_seconds() - 0.1 * (lanes.width() / self.px_per_sec) as f64;
            }
        }
    }
}

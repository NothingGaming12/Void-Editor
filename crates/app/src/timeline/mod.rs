//! Timeline widget: ruler, track headers, lanes, clips with filmstrip
//! thumbnails, zoom lane, playhead; zoom/pan and mouse scrubbing.
//!
//! Mouse: drag on the ruler or empty lane space to scrub · click a clip to
//! select (Shift/Ctrl adds) · drag a clip to move it (Alt: ignore links) ·
//! drag an edge to trim (Ctrl: ripple) · wheel pans · Ctrl+wheel zooms at the
//! cursor · Shift+wheel scrolls tracks · middle-drag pans. Gestures preview
//! live and become one undoable edit on release.

use crate::theme::{ClipKind, Theme};
use crate::thumbs::ThumbCache;
use egui::{Align2, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use std::collections::BTreeSet;
use void_core::{Clip, ClipId, Edge, Project, SourceId, StreamRef, Time, Track, TrackId, TrackKind};
use void_engine::Player;

mod clip;
mod draw_blocks;
mod drop;
mod gesture;
mod header;
mod hit;
mod layout;
mod paint;
mod ruler;
mod snap;
mod waveform;

use gesture::*;
use hit::*;
use layout::*;
use waveform::*;

const HEADER_W: f32 = 132.0;
const RULER_H: f32 = 26.0;
const ZOOM_LANE_H: f32 = 24.0;
const BLUR_LANE_H: f32 = 22.0;
/// The shake lane is a slim strip: shakes are used rarely, and the lane is
/// only there while the project has one.
const SHAKE_LANE_H: f32 = 16.0;
const VIDEO_H: f32 = 62.0;
const AUDIO_H: f32 = 44.0;
const ROW_GAP: f32 = 2.0;
const LABEL_H: f32 = 15.0;
const MIN_PX_PER_SEC: f32 = 0.05;
const MAX_PX_PER_SEC: f32 = 4000.0;

const EDGE_PX: f32 = 6.0;
const SNAP_PX: f32 = 8.0;

/// Something the timeline asks the app to do.
pub enum TimelineAction {
    /// A media-list item was dropped at this timeline time; its video goes on
    /// the first free video track at or above the given index (the row it
    /// was dropped on).
    PlaceSource(SourceId, Time, usize),
    /// A sound-library file dropped at a time, onto the audio track with this index or above.
    PlaceSound(std::path::PathBuf, Time, usize),
    /// "+ Video" / "+ Audio" in the corner header.
    AddTrack(TrackKind),
    /// Right-click a track header → Delete track.
    DeleteTrack(TrackId),
    /// A finished gesture produced this edited project (label for undo).
    Edit(&'static str, Project),
    /// A continuous edit (e.g. dragging a volume): apply live; `done` ends it
    /// and makes it one undo step.
    Live { label: &'static str, project: Project, done: bool },
}

/// Fade handle grab distance (px).
const FADE_HANDLE: f32 = 7.0;
/// Drawn size of a fade handle (px): the size of the other small square
/// handles, kept small so short clips (bleeps) aren't covered by them.
const FADE_HANDLE_DRAW: f32 = 5.0;

/// The mouse gesture in progress.
enum Drag {
    None,
    Scrub,
    Move {
        ids: Vec<ClipId>,
        grab: Time,
        row: usize,
        kind: TrackKind,
    },
    Trim {
        clip: ClipId,
        edge: Edge,
        ripple: bool,
    },
    Fade {
        clip: ClipId,
        edge: Edge,
    },
    /// A zoom or shake block (ids share the clip id space): move it along its
    /// lane (both are one row whose blocks never overlap).
    /// `group` = every selected zoom/blur block when the grabbed one is part of
    /// a selection of several (they all move), else just `id`.
    ZoomMove {
        id: ClipId,
        grab: Time,
        group: Vec<ClipId>,
    },
    /// An edge of a zoom block; with a `group`, that edge of every block in it
    /// moves by the same amount.
    ZoomTrim {
        id: ClipId,
        edge: Edge,
        group: Vec<ClipId>,
    },
    /// A blur block (ids share the clip id space): move it along the blur
    /// lane, and up or down between its sub-lanes (alone only: a group keeps
    /// its sub-lanes).
    BlurMove {
        id: ClipId,
        grab: Time,
        group: Vec<ClipId>,
    },
    BlurTrim {
        id: ClipId,
        edge: Edge,
        group: Vec<ClipId>,
    },
    /// A selection box dragged from empty space in the zoom or blur lane:
    /// selects every block it touches (`keep` = the selection before it, kept
    /// with Shift / Ctrl).
    BoxSelect {
        from: Pos2,
        keep: Vec<ClipId>,
    },
    /// An end of a transition's box: its length, symmetric about the cut
    /// (`ids` = the transition and those of linked clips on the same cut).
    Transition {
        ids: Vec<void_core::TransitionId>,
        cut: Time,
    },
    /// The inner end of a fade box at a video clip's free edge: its length
    /// (the linked audio's fade follows).
    EdgeFade {
        clip: ClipId,
        edge: Edge,
    },
}

/// Narrowest a transition's box is drawn (and grabbed), however short it is.
const TRANSITION_MIN_PX: f32 = 14.0;

/// What a right-click on the timeline was on.
#[derive(Copy, Clone)]
enum CutMenu {
    /// A cut that can take a transition (its incoming clip).
    Cut(ClipId),
    Transition(void_core::TransitionId),
    /// A free edge of a video clip: fade from or to black.
    Edge(ClipId, Edge),
}

pub struct TimelineView {
    /// Horizontal zoom.
    pub px_per_sec: f32,
    /// Seconds at the left edge of the lanes.
    pub scroll: f64,
    /// Vertical scroll of the track rows, pixels.
    pub scroll_y: f32,
    drag: Drag,
    lanes_width: f32,
    /// Fit this duration into view once the lane width is known.
    fit_request: Option<Time>,
    /// Sources whose media is missing: their clips are drawn as offline.
    pub offline: Vec<void_core::SourceId>,
    /// Reversed clips whose render isn't ready yet.
    pub reverse_pending: std::collections::BTreeSet<void_core::ClipId>,
    /// Ranges the Remove silence dialog would cut, drawn as ghost regions.
    pub ghosts: Vec<(Time, Time)>,
    /// Length of a transition added from the right-click menu (the app's setting).
    pub transition_length: Time,
    /// Length of a new fade from / to black (the cut menu on a free edge).
    pub fade_length: Time,
    /// Target of the open right-click menu.
    menu: Option<CutMenu>,
    /// Waveform meshes of the audio clips on screen, reused while nothing
    /// they depend on changes (see [`WaveKey`]).
    wave_cache: std::cell::RefCell<std::collections::HashMap<void_core::ClipId, (WaveKey, std::sync::Arc<egui::Mesh>)>>,
}

/// What every step of one frame reads: the committed project and its
/// layout (gestures are hit-tested against these), the screen areas, the
/// playhead and whether snapping is on.
struct FrameCtx<'a> {
    theme: &'a Theme,
    base: &'a Project,
    layout: &'a [RowLayout],
    area: Areas,
    playhead: Time,
    snapping: bool,
}

impl Default for TimelineView {
    fn default() -> Self {
        Self {
            px_per_sec: 20.0,
            scroll: 0.0,
            scroll_y: 0.0,
            drag: Drag::None,
            transition_length: Time::from_seconds(void_core::DEFAULT_TRANSITION_SECONDS),
            fade_length: Time::from_seconds(void_core::DEFAULT_TRANSITION_SECONDS),
            menu: None,
            lanes_width: 800.0,
            fit_request: None,
            offline: vec![],
            reverse_pending: Default::default(),
            ghosts: vec![],
            wave_cache: Default::default(),
        }
    }
}

impl TimelineView {
    /// Zoom around the playhead (keyboard `=` / `-`).
    pub fn zoom_keyboard(&mut self, factor: f32, playhead: Time) {
        let lanes = Rect::from_min_size(Pos2::ZERO, Vec2::new(self.lanes_width, 1.0));
        let x = self.x(lanes, playhead).clamp(0.0, self.lanes_width);
        self.zoom_at(lanes, x, factor);
    }

    /// Fit `duration` into view on the next frame (when the width is known).
    pub fn request_fit(&mut self, duration: Time) {
        self.fit_request = Some(duration);
    }

    /// Fit the whole project into view (`\`).
    pub fn fit(&mut self, duration: Time) {
        let secs = duration.as_seconds().max(1.0) * 1.05;
        self.px_per_sec = (self.lanes_width / secs as f32).clamp(MIN_PX_PER_SEC, MAX_PX_PER_SEC);
        self.scroll = 0.0;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        theme: &Theme,
        base: &Project,
        player: &mut Player,
        selection: &mut BTreeSet<ClipId>,
        thumbs: &ThumbCache,
        waveforms: &void_engine::WaveformCache,
        snapping: bool,
    ) -> Option<TimelineAction> {
        let r = &theme.roles;
        let full = ui.available_rect_before_wrap();
        // Claim the space so the (resizable) panel keeps its size.
        ui.allocate_rect(full, Sense::hover());
        let painter = ui.painter_at(full);
        painter.rect_filled(full, 0.0, r.panel);

        let lanes_x = full.left() + HEADER_W;
        self.lanes_width = (full.right() - lanes_x).max(1.0);
        if let Some(d) = self.fit_request.take() {
            self.fit(d);
        }
        let ruler = Rect::from_min_max(Pos2::new(lanes_x, full.top()), Pos2::new(full.right(), full.top() + RULER_H));
        let body = Rect::from_min_max(Pos2::new(full.left(), ruler.bottom()), full.max);
        let lanes = Rect::from_min_max(Pos2::new(lanes_x, body.top()), body.max);

        // ---- Navigation input ---------------------------------------------------
        let resp = ui.interact(full, ui.scope_id().with("timeline"), Sense::click_and_drag());
        let hover = resp.hover_pos();
        let (scroll_delta, zoom_delta, modifiers, pointer) =
            ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers, i.pointer.interact_pos()));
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

        // ---- Edit gestures (hit-tested against the committed project) ----------
        let base_layout = self.layout(base, body);
        let playhead = player.position();
        let area = Areas { ruler, body, lanes };
        let cx = FrameCtx { theme, base, layout: &base_layout, area, playhead, snapping };
        let mut action = None;
        let primary_started = resp.drag_started_by(egui::PointerButton::Primary);

        if let Some(p) = hover.filter(|_| matches!(self.drag, Drag::None))
            && let Some(Hit { edge, fade, .. }) = self.hit(base, &base_layout, lanes, p)
            && (edge.is_some() || fade.is_some())
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if let Some(p) = hover.filter(|_| matches!(self.drag, Drag::None))
            && let Some((_, Some(_), _)) = self.lane_hit(base, &base_layout, lanes, p)
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }

        if let Some(p) = hover.filter(|_| matches!(self.drag, Drag::None))
            && (matches!(self.transition_hit(base, &base_layout, lanes, p), Some((_, Some(_))))
                || self.edge_fade_hit(base, &base_layout, lanes, p, true).is_some())
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }

        // Right-click a cut or a transition: add, change or remove one.
        if resp.secondary_clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            self.menu = match self.transition_hit(base, &base_layout, lanes, p) {
                Some((t, _)) => Some(CutMenu::Transition(t.transition.id)),
                None if self.edge_fade_hit(base, &base_layout, lanes, p, false).is_some() => self
                    .edge_fade_hit(base, &base_layout, lanes, p, false)
                    .map(|(clip, edge)| CutMenu::Edge(clip, edge)),
                None => self.hit(base, &base_layout, lanes, p).and_then(|h| {
                    let edge = h.edge?;
                    if base.edge_is_free(h.clip, edge) {
                        return Some(CutMenu::Edge(h.clip, edge));
                    }
                    let cut = match edge {
                        Edge::Start => h.clip,
                        // The clip starting where this one ends.
                        Edge::End => {
                            let (track, c) = base.clip(h.clip)?;
                            track.clips.iter().find(|n| n.start == c.end())?.id
                        }
                    };
                    base.cut_before(cut).map(|_| CutMenu::Cut(cut))
                }),
            };
        }
        if let Some(target) = self.menu {
            let length = self.transition_length;
            let fade_length = self.fade_length;
            resp.context_menu(|ui| {
                if let CutMenu::Edge(clip, edge) = target {
                    // A free edge: fade from black at the start, to black at the end.
                    let (label, current) = match (edge, base.clip(clip)) {
                        (Edge::Start, Some((_, c))) => ("Fade in from black", c.fade_in),
                        (Edge::End, Some((_, c))) => ("Fade out to black", c.fade_out),
                        _ => return,
                    };
                    let on = current > Time::ZERO;
                    if ui.selectable_label(on, label).clicked() {
                        let mut edited = base.clone();
                        if edited.set_edge_fade(clip, edge, fade_length, true) {
                            *selection = base.with_links(&[clip]).into_iter().collect();
                            action = Some(TimelineAction::Edit("Add fade", edited));
                        }
                        ui.close();
                    }
                    if on {
                        ui.separator();
                        if ui.button(RichText::new("Remove").color(r.danger)).clicked() {
                            let mut edited = base.clone();
                            if edited.set_edge_fade(clip, edge, Time::ZERO, true) {
                                action = Some(TimelineAction::Edit("Remove fade", edited));
                            }
                            ui.close();
                        }
                    }
                    return;
                }
                let (ids, current) = match target {
                    CutMenu::Cut(_) | CutMenu::Edge(..) => (vec![], None),
                    CutMenu::Transition(id) => {
                        (base.with_linked_transitions(&[id]), base.transition(id).map(|t| t.transition))
                    }
                };
                ui.label(
                    RichText::new(if current.is_some() { "Transition" } else { "Add transition" }).color(r.text_hint),
                );
                for kind in void_core::TransitionKind::ALL {
                    let on = current.is_some_and(|t| t.kind == kind);
                    if ui.selectable_label(on, kind.label()).clicked() {
                        let mut edited = base.clone();
                        let changed = match (target, current) {
                            (CutMenu::Edge(..), _) => false,
                            (CutMenu::Cut(clip), _) => {
                                let added = edited.add_transition(clip, kind, length, true);
                                *selection = added.iter().copied().collect();
                                !added.is_empty()
                            }
                            (_, Some(t)) => edited.set_transition(&ids, kind, t.duration),
                            _ => false,
                        };
                        if changed {
                            let label = if current.is_some() { "Transition type" } else { "Add transition" };
                            action = Some(TimelineAction::Edit(label, edited));
                        }
                        ui.close();
                    }
                }
                if current.is_some() {
                    ui.separator();
                    if ui.button(RichText::new("Remove").color(r.danger)).clicked() {
                        let mut edited = base.clone();
                        if edited.remove_transitions(&ids) {
                            action = Some(TimelineAction::Edit("Remove transition", edited));
                        }
                        ui.close();
                    }
                }
            });
        }

        // Hit-test where the button went down, not where the drag was recognised.
        if primary_started && let Some(p) = ui.input(|i| i.pointer.press_origin()) {
            let hit = if ruler.contains(p) { None } else { self.hit(base, &base_layout, lanes, p) };
            let zoom = if ruler.contains(p) { None } else { self.lane_hit(base, &base_layout, lanes, p) };
            let transition = if ruler.contains(p) { None } else { self.transition_hit(base, &base_layout, lanes, p) };
            let fade = if ruler.contains(p) || transition.is_some() {
                None
            } else {
                self.edge_fade_hit(base, &base_layout, lanes, p, true)
            };
            match hit {
                _ if transition.is_some() => {
                    // Its box: select it (with the linked audio's crossfade);
                    // an end drags the length.
                    let (t, edge) = transition.unwrap();
                    let id = t.transition.id;
                    let ids = if modifiers.alt { vec![id] } else { base.with_linked_transitions(&[id]) };
                    *selection = ids.iter().copied().collect();
                    if edge.is_some() {
                        self.drag = Drag::Transition { ids, cut: t.cut };
                    }
                }
                _ if fade.is_some() => {
                    let (clip, edge) = fade.unwrap();
                    *selection = base.with_links(&[clip]).into_iter().collect();
                    self.drag = Drag::EdgeFade { clip, edge };
                }
                _ if zoom.is_some() => {
                    let (id, edge, blur) = zoom.unwrap();
                    // Pressing a selected block keeps the selection (it moves
                    // or resizes with it); Shift / Ctrl add the block to it.
                    if modifiers.shift || modifiers.command {
                        selection.insert(id);
                    } else if !selection.contains(&id) {
                        *selection = [id].into_iter().collect();
                    }
                    let group = block_group(base, selection, id);
                    let grab = self.time_at(lanes, p.x);
                    self.drag = match (edge, blur) {
                        (Some(edge), false) => Drag::ZoomTrim { id, edge, group },
                        (None, false) => Drag::ZoomMove { id, grab, group },
                        (Some(edge), true) => Drag::BlurTrim { id, edge, group },
                        (None, true) => Drag::BlurMove { id, grab, group },
                    };
                }
                Some(Hit { clip, fade: Some(edge), .. }) => {
                    *selection = [clip].into_iter().collect();
                    self.drag = Drag::Fade { clip, edge };
                }
                Some(Hit { clip, edge: Some(edge), .. }) => {
                    *selection = base.with_ramps(&base.with_links(&[clip])).into_iter().collect();
                    self.drag = Drag::Trim { clip, edge, ripple: modifiers.command };
                }
                Some(Hit { clip, row, .. }) => {
                    let group = if modifiers.alt { vec![clip] } else { base.with_ramps(&base.with_links(&[clip])) };
                    if !selection.contains(&clip) {
                        if !(modifiers.shift || modifiers.command) {
                            selection.clear();
                        }
                        selection.extend(group);
                    }
                    let kind = base.clip(clip).map(|(t, _)| t.kind).unwrap_or(TrackKind::Video);
                    let ids: Vec<ClipId> = if modifiers.alt {
                        vec![clip]
                    } else {
                        base.with_links(&selection.iter().copied().collect::<Vec<_>>())
                    };
                    self.drag = Drag::Move { ids, grab: self.time_at(lanes, p.x), row, kind };
                }
                None if lanes.contains(p) && base_layout.iter().any(|l| l.track.is_none() && l.rect.contains(p)) => {
                    // Empty space in the zoom or blur lane: a selection box.
                    let additive = modifiers.shift || modifiers.command;
                    let keep = if additive { selection.iter().copied().collect() } else { vec![] };
                    if !additive {
                        selection.clear();
                    }
                    self.drag = Drag::BoxSelect { from: p, keep };
                }
                None if lanes.union(ruler).contains(p) => {
                    if lanes.contains(p) && !modifiers.shift {
                        selection.clear();
                    }
                    player.pause();
                    self.drag = Drag::Scrub;
                }
                None => {}
            }
        } else if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let hit = if ruler.contains(p) { None } else { self.hit(base, &base_layout, lanes, p) };
            let zoom = if ruler.contains(p) { None } else { self.lane_hit(base, &base_layout, lanes, p) };
            let transition = if ruler.contains(p) { None } else { self.transition_hit(base, &base_layout, lanes, p) };
            match hit {
                _ if transition.is_some() => {
                    let id = transition.unwrap().0.transition.id;
                    let ids = if modifiers.alt { vec![id] } else { base.with_linked_transitions(&[id]) };
                    if modifiers.shift || modifiers.command {
                        let had = selection.contains(&id);
                        for id in ids {
                            if had {
                                selection.remove(&id);
                            } else {
                                selection.insert(id);
                            }
                        }
                    } else {
                        *selection = ids.into_iter().collect();
                    }
                }
                _ if zoom.is_some() => {
                    let id = zoom.unwrap().0;
                    if modifiers.shift || modifiers.command {
                        if !selection.remove(&id) {
                            selection.insert(id);
                        }
                    } else {
                        *selection = [id].into_iter().collect();
                    }
                }
                Some(Hit { clip, .. }) => {
                    let group = if modifiers.alt { vec![clip] } else { base.with_ramps(&base.with_links(&[clip])) };
                    if modifiers.shift || modifiers.command {
                        if selection.contains(&clip) {
                            for id in group {
                                selection.remove(&id);
                            }
                        } else {
                            selection.extend(group);
                        }
                    } else {
                        *selection = group.into_iter().collect();
                    }
                }
                None if lanes.union(ruler).contains(p) => {
                    if lanes.contains(p) && !modifiers.shift {
                        selection.clear();
                    }
                    player.pause();
                    player.seek(self.time_at(lanes, p.x).max(Time::ZERO));
                }
                None => {}
            }
        }

        // Live preview of the gesture.
        let mut live = LiveGesture::default();
        let released = !resp.dragged_by(egui::PointerButton::Primary) && !primary_started;
        match &self.drag {
            Drag::None => {}
            Drag::Scrub => {
                if let Some(p) = pointer {
                    player.seek(self.time_at(lanes, p.x).max(Time::ZERO));
                }
            }
            Drag::Trim { clip, edge, ripple } => {
                if let (Some(p), Some((_, c))) = (pointer, base.clip(*clip)) {
                    let group = base.with_links(&[*clip]);
                    let (t, snapped) = self.snap(base, self.time_at(lanes, p.x), &group, playhead, snapping);
                    live.snap_line = snapped;
                    let mut edited = base.clone();
                    let _ = c;
                    edited.trim(*clip, *edge, t, *ripple);
                    live.preview = Some(edited);
                }
            }
            Drag::Fade { clip, edge } => {
                if let (Some(p), Some((_, c))) = (pointer, base.clip(*clip)) {
                    let fps = base.frame_rate;
                    let t = self.time_at(lanes, p.x);
                    let len = match edge {
                        Edge::Start => t - c.start,
                        Edge::End => c.end() - t,
                    };
                    let len = Time::from_frame(len.to_frame(fps).max(0), fps);
                    let mut edited = base.clone();
                    edited.set_fade(*clip, *edge, len);
                    live.preview = Some(edited);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
            }
            Drag::EdgeFade { clip, edge } => {
                if let (Some(p), Some((_, c))) = (pointer, base.clip(*clip)) {
                    let fps = base.frame_rate;
                    let group = base.with_links(&[*clip]);
                    let (t, snapped) = self.snap(base, self.time_at(lanes, p.x), &group, playhead, snapping);
                    live.snap_line = snapped;
                    let len = match edge {
                        Edge::Start => t - c.start,
                        Edge::End => c.end() - t,
                    };
                    let len = Time::from_frame(len.to_frame(fps).max(1), fps);
                    let mut edited = base.clone();
                    edited.set_edge_fade(*clip, *edge, len, true);
                    live.preview = Some(edited);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
            }
            Drag::Transition { ids, cut } => {
                if let Some(p) = pointer
                    && let Some(t) = ids.first().and_then(|id| base.transition(*id))
                {
                    // The pointer's distance from the cut is half the length;
                    // both ends sit that far from it, so snapping the half to
                    // the distance of any edit point (clip edges, the playhead,
                    // other transitions' ends) aligns whichever end is nearest.
                    let fps = base.frame_rate;
                    let mut half = Time((self.time_at(lanes, p.x) - *cut).0.abs());
                    if snapping {
                        let tol = Time::from_seconds((SNAP_PX / self.px_per_sec) as f64);
                        let frame = Time::from_frame(1, fps);
                        let best = self
                            .snap_targets(base, ids, playhead)
                            .into_iter()
                            .map(|e| (e, Time((e - *cut).0.abs())))
                            .filter(|(_, d)| *d >= frame && (*d - half).0.abs() <= tol.0)
                            .min_by_key(|(_, d)| (*d - half).0.abs());
                        if let Some((e, d)) = best {
                            half = d;
                            live.snap_line = Some(e);
                        }
                    }
                    let half = Time::from_frame(half.to_frame(fps).max(1), fps);
                    let mut edited = base.clone();
                    edited.set_transition(ids, t.transition.kind, Time(half.0 * 2));
                    live.preview = Some(edited);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
            }
            Drag::ZoomTrim { id, edge, group } | Drag::BlurTrim { id, edge, group } if group.len() > 1 => {
                // Every selected block's edge moves by the grabbed one's amount.
                let at = block_span(base, *id);
                if let (Some(p), Some((start, end))) = (pointer, at) {
                    let (t, snapped) = self.snap(base, self.time_at(lanes, p.x), group, playhead, snapping);
                    live.snap_line = snapped;
                    let from = if *edge == Edge::Start { start } else { end };
                    let mut edited = base.clone();
                    edited.trim_blocks(group, *edge, t - from);
                    live.preview = Some(edited);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
            }
            Drag::ZoomMove { id, grab, group } | Drag::BlurMove { id, grab, group } if group.len() > 1 => {
                let span = block_span(base, *id);
                if let (Some(p), Some(span)) = (pointer, span) {
                    let raw = self.time_at(lanes, p.x) - *grab;
                    let (delta, snapped) = self.snap_move(base, group, span, raw, playhead, snapping);
                    live.snap_line = snapped;
                    let mut edited = base.clone();
                    // Moves the whole way when it fits, else up against the
                    // nearest block in the way.
                    if edited.move_blocks(group, delta) {
                        live.preview = Some(edited);
                    }
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
            }
            Drag::BoxSelect { from, keep } => {
                if let Some(p) = pointer {
                    let rect = Rect::from_two_pos(*from, p);
                    live.select_box = Some(rect);
                    *selection = keep.iter().copied().collect();
                    selection.extend(self.blocks_in_rect(base, &base_layout, lanes, rect));
                }
            }
            Drag::ZoomTrim { id, edge, .. } | Drag::BlurTrim { id, edge, .. } => {
                if let Some(p) = pointer {
                    let (t, snapped) = self.snap(base, self.time_at(lanes, p.x), &[*id], playhead, snapping);
                    live.snap_line = snapped;
                    let mut edited = base.clone();
                    edited.trim_block(*id, *edge, t);
                    live.preview = Some(edited);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
            }
            Drag::ZoomMove { id, grab, .. } | Drag::BlurMove { id, grab, .. } => {
                let blur = matches!(self.drag, Drag::BlurMove { .. });
                let span = block_span(base, *id);
                let shake = base.shake(*id).is_some();
                if let (Some(p), Some((start, end))) = (pointer, span) {
                    let raw = self.time_at(lanes, p.x) - *grab;
                    let (delta, snapped) = self.snap_move(base, &[*id], (start, end), raw, playhead, snapping);
                    live.snap_line = snapped;
                    let mut edited = base.clone();
                    // A blur block also follows the pointer between sub-lanes.
                    let from = base.blur(*id).map_or(0, |b| b.lane);
                    let lane = base_layout
                        .iter()
                        .find(|l| blur && l.blur)
                        .map_or(from, |l| blur_lane_at(l.rect, p.y, base.blur_lanes()));
                    if edited.move_block(*id, delta, lane) {
                        live.preview = Some(edited);
                    } else if delta != Time::ZERO || (lane != from && lane < base.blur_lanes()) {
                        // Overlaps another block (or goes before zero): show it in the danger colour.
                        live.invalid_zoom = Some((start + delta, end + delta, blur, shake, lane));
                    }
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
            }
            Drag::Move { ids, grab, row, kind } => {
                if let Some(p) = pointer {
                    let fps = base.frame_rate;
                    let raw = self.time_at(lanes, p.x) - *grab;
                    let mut delta = Time::from_frame(raw.to_frame(fps), fps);
                    // Snap whichever moving edge lands closest to a snap point.
                    if snapping {
                        let tol = Time::from_seconds((SNAP_PX / self.px_per_sec) as f64);
                        let targets = self.snap_targets(base, ids, playhead);
                        let mut best: Option<(Time, Time)> = None;
                        for id in ids {
                            let Some((_, c)) = base.clip(*id) else { continue };
                            for e in [c.start + delta, c.end() + delta] {
                                for &t in &targets {
                                    let d = t - e;
                                    if d.0.abs() <= tol.0 && best.is_none_or(|(bd, _)| d.0.abs() < bd.0.abs()) {
                                        best = Some((d, t));
                                    }
                                }
                            }
                        }
                        if let Some((d, t)) = best {
                            delta += d;
                            live.snap_line = Some(t);
                        }
                    }
                    let (vt, at) = self.track_deltas(base, &base_layout, p, *row, *kind);
                    let mut edited = base.clone();
                    if edited.move_clips(ids, delta, vt, at) {
                        live.preview = Some(edited);
                    } else {
                        // Show where it would go, in the danger colour.
                        live.invalid_ghost = Some(
                            ids.iter()
                                .filter_map(|id| base.clip(*id))
                                .filter_map(|(t, c)| {
                                    let row = base_layout.iter().position(|l| l.track == Some(t.id))?;
                                    Some((row, c.start + delta, c.end() + delta))
                                })
                                .collect(),
                        );
                    }
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
            }
        }
        if released && !matches!(self.drag, Drag::None) {
            let label = match &self.drag {
                Drag::Trim { ripple: true, .. } => Some("Ripple trim"),
                Drag::Trim { .. } => Some("Trim"),
                Drag::Move { .. } => Some("Move"),
                Drag::Fade { .. } => Some("Fade"),
                Drag::ZoomMove { group, .. } | Drag::BlurMove { group, .. } if group.len() > 1 => Some("Move blocks"),
                Drag::ZoomTrim { group, .. } | Drag::BlurTrim { group, .. } if group.len() > 1 => Some("Resize blocks"),
                Drag::ZoomMove { id, .. } if base.shake(*id).is_some() => Some("Move shake"),
                Drag::ZoomTrim { id, .. } if base.shake(*id).is_some() => Some("Resize shake"),
                Drag::ZoomMove { .. } => Some("Move zoom"),
                Drag::ZoomTrim { .. } => Some("Resize zoom"),
                Drag::BlurMove { .. } => Some("Move blur"),
                Drag::BlurTrim { .. } => Some("Resize blur"),
                Drag::Transition { .. } => Some("Transition length"),
                Drag::EdgeFade { .. } => Some("Fade length"),
                _ => None,
            };
            if let (Some(label), Some(edited)) = (label, live.preview.take()) {
                action = Some(TimelineAction::Edit(label, edited));
            }
            self.drag = Drag::None;
        }

        // Keep the playhead in view while playing (page-style).
        if player.is_playing() {
            let x = self.x(lanes, playhead);
            if x > lanes.right() - 20.0 || x < lanes.left() {
                self.scroll = playhead.as_seconds() - 0.1 * (lanes.width() / self.px_per_sec) as f64;
            }
        }

        // ---- Drawing (the preview while a gesture is live) ----------------------
        let project = live.preview.as_ref().unwrap_or(base);
        let layout = self.layout(project, body);
        if let Some(a) = self.paint_rows(ui, &cx, &painter, project, &layout, selection, thumbs, waveforms) {
            action = Some(a);
        }
        self.paint_overlays(&cx, &painter, &live);
        if let Some(a) = self.drop_targets(&cx, &resp, &painter, &layout, hover) {
            action = Some(a);
        }
        self.paint_playhead(&cx, &painter);
        action
    }
}

/// Ruler label: `m:ss` / `h:mm:ss`, with `:ff` frames when zoomed in below 1 s.
pub(crate) fn ruler_label(secs: f64, show_frames: bool, fps: f64) -> String {
    let total = secs.max(0.0);
    let s = total.floor() as u64;
    let (h, m, sec) = (s / 3600, s / 60 % 60, s % 60);
    let base = if h > 0 { format!("{h}:{m:02}:{sec:02}") } else { format!("{m}:{sec:02}") };
    if show_frames {
        let f = ((total - s as f64) * fps).round() as u64;
        format!("{base}:{f:02}")
    } else {
        base
    }
}

#[cfg(test)]
mod gesture_tests;

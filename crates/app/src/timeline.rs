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

/// Waveforms show the top this-many dB of level.
const WAVEFORM_RANGE_DB: f32 = 48.0;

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

/// Height of a transition's box, a band along the bottom of its track row
/// (the cut above it still trims as usual).
fn transition_band(row: Rect) -> Rect {
    let h = (row.height() * 0.4).clamp(14.0, 24.0);
    Rect::from_min_max(Pos2::new(row.left(), row.bottom() - 1.0 - h), Pos2::new(row.right(), row.bottom() - 1.0))
}

/// Start and end of the zoom, blur or shake block `id`.
fn block_span(project: &Project, id: ClipId) -> Option<(Time, Time)> {
    project.block_span(id).map(|s| (s.start, s.end))
}

/// The blocks a drag on block `id` acts on: every selected zoom/blur block
/// when `id` is one of several selected, else `id` alone.
fn block_group(project: &Project, selection: &BTreeSet<ClipId>, id: ClipId) -> Vec<ClipId> {
    let mut group = project.blocks_in(selection.iter().copied());
    if !group.contains(&id) {
        group = vec![id];
    }
    group.sort();
    group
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

struct RowLayout {
    /// `None` = the zoom lane, or the blur or shake lane when `blur` or
    /// `shake` is set.
    track: Option<TrackId>,
    /// The blur lane (under the zoom lane): one row holding every sub-lane,
    /// [`BLUR_LANE_H`] each.
    blur: bool,
    /// The shake lane (under the blur lane).
    shake: bool,
    rect: Rect,
}

impl RowLayout {
    /// The kind of block a lane row (no track) holds.
    fn kind(&self) -> void_core::BlockKind {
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
fn blur_lane_rect(row: Rect, lane: u32) -> Rect {
    let top = row.top() + lane as f32 * BLUR_LANE_H;
    Rect::from_min_max(Pos2::new(row.left(), top), Pos2::new(row.right(), top + BLUR_LANE_H))
}

/// The sub-lane a blur block dragged to height `y` goes to, with `count`
/// sub-lanes in use: the one under the pointer, or a new one (`count`) once
/// the pointer is clearly below the last.
fn blur_lane_at(row: Rect, y: f32, count: u32) -> u32 {
    let last = count.saturating_sub(1);
    if count > 0 && y > row.top() + (count as f32 + 0.5) * BLUR_LANE_H {
        return count.min(void_core::MAX_BLUR_LANES - 1);
    }
    (((y - row.top()) / BLUR_LANE_H).floor().max(0.0) as u32).min(last)
}

/// Whether `edge` of `clip` is a cut inside a speed ramp (a piece carries on
/// from or into a neighbour; see `Project::continues`).
fn ramp_inner(track: &Track, clip: &Clip, edge: Edge) -> bool {
    clip.ramp.is_some()
        && track.clips.iter().any(|o| match edge {
            Edge::Start => Project::continues(o, clip),
            Edge::End => Project::continues(clip, o),
        })
}

struct Hit {
    clip: ClipId,
    edge: Option<Edge>,
    /// A fade handle (audio clips) rather than a trim edge.
    fade: Option<Edge>,
    row: usize,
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

/// Everything a clip's waveform mesh is computed from. While it is equal the
/// cached mesh is drawn again: during playback the view stands still, so the
/// per-column peak lookups happen once, not on every frame.
#[derive(Clone, Copy, PartialEq, Eq)]
struct WaveKey {
    /// The peak data (replaced by a new allocation as generation progresses).
    peaks: usize,
    peaks_len: u64,
    /// First and last column, vertical centre and half height (bit patterns).
    columns: [u32; 4],
    /// Source time of the first column and the step per column (bit patterns).
    time: [u64; 2],
    color: [u8; 4],
}

/// Most cached waveform meshes; past it the cache starts over (the clips on
/// screen are rebuilt on the next frame).
const WAVE_CACHE_MAX: usize = 512;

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
    fn x(&self, lanes: Rect, t: Time) -> f32 {
        lanes.left() + ((t.as_seconds() - self.scroll) * self.px_per_sec as f64) as f32
    }

    fn time_at(&self, lanes: Rect, x: f32) -> Time {
        Time::from_seconds(self.scroll + ((x - lanes.left()) / self.px_per_sec) as f64)
    }

    /// Zoom by `factor` keeping timeline position under `anchor_x` fixed.
    fn zoom_at(&mut self, lanes: Rect, anchor_x: f32, factor: f32) {
        let anchor = self.time_at(lanes, anchor_x).as_seconds();
        self.px_per_sec = (self.px_per_sec * factor).clamp(MIN_PX_PER_SEC, MAX_PX_PER_SEC);
        self.scroll = (anchor - ((anchor_x - lanes.left()) / self.px_per_sec) as f64).max(0.0);
    }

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
        let mut preview: Option<Project> = None;
        let mut invalid_ghost: Option<Vec<(usize, Time, Time)>> = None;
        // (start, end, blur lane?, sub-lane) of a refused zoom or blur block move.
        // (start, end, blur lane, shake lane, blur sub-lane)
        let mut invalid_zoom: Option<(Time, Time, bool, bool, u32)> = None;
        let mut snap_line: Option<Time> = None;
        let mut select_box: Option<Rect> = None;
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
                    snap_line = snapped;
                    let mut edited = base.clone();
                    let _ = c;
                    edited.trim(*clip, *edge, t, *ripple);
                    preview = Some(edited);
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
                    preview = Some(edited);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
            }
            Drag::EdgeFade { clip, edge } => {
                if let (Some(p), Some((_, c))) = (pointer, base.clip(*clip)) {
                    let fps = base.frame_rate;
                    let group = base.with_links(&[*clip]);
                    let (t, snapped) = self.snap(base, self.time_at(lanes, p.x), &group, playhead, snapping);
                    snap_line = snapped;
                    let len = match edge {
                        Edge::Start => t - c.start,
                        Edge::End => c.end() - t,
                    };
                    let len = Time::from_frame(len.to_frame(fps).max(1), fps);
                    let mut edited = base.clone();
                    edited.set_edge_fade(*clip, *edge, len, true);
                    preview = Some(edited);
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
                            snap_line = Some(e);
                        }
                    }
                    let half = Time::from_frame(half.to_frame(fps).max(1), fps);
                    let mut edited = base.clone();
                    edited.set_transition(ids, t.transition.kind, Time(half.0 * 2));
                    preview = Some(edited);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
            }
            Drag::ZoomTrim { id, edge, group } | Drag::BlurTrim { id, edge, group } if group.len() > 1 => {
                // Every selected block's edge moves by the grabbed one's amount.
                let at = block_span(base, *id);
                if let (Some(p), Some((start, end))) = (pointer, at) {
                    let (t, snapped) = self.snap(base, self.time_at(lanes, p.x), group, playhead, snapping);
                    snap_line = snapped;
                    let from = if *edge == Edge::Start { start } else { end };
                    let mut edited = base.clone();
                    edited.trim_blocks(group, *edge, t - from);
                    preview = Some(edited);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
            }
            Drag::ZoomMove { id, grab, group } | Drag::BlurMove { id, grab, group } if group.len() > 1 => {
                let span = block_span(base, *id);
                if let (Some(p), Some(span)) = (pointer, span) {
                    let raw = self.time_at(lanes, p.x) - *grab;
                    let (delta, snapped) = self.snap_move(base, group, span, raw, playhead, snapping);
                    snap_line = snapped;
                    let mut edited = base.clone();
                    // Moves the whole way when it fits, else up against the
                    // nearest block in the way.
                    if edited.move_blocks(group, delta) {
                        preview = Some(edited);
                    }
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
            }
            Drag::BoxSelect { from, keep } => {
                if let Some(p) = pointer {
                    let rect = Rect::from_two_pos(*from, p);
                    select_box = Some(rect);
                    *selection = keep.iter().copied().collect();
                    selection.extend(self.blocks_in_rect(base, &base_layout, lanes, rect));
                }
            }
            Drag::ZoomTrim { id, edge, .. } | Drag::BlurTrim { id, edge, .. } => {
                if let Some(p) = pointer {
                    let (t, snapped) = self.snap(base, self.time_at(lanes, p.x), &[*id], playhead, snapping);
                    snap_line = snapped;
                    let mut edited = base.clone();
                    edited.trim_block(*id, *edge, t);
                    preview = Some(edited);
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
                    snap_line = snapped;
                    let mut edited = base.clone();
                    // A blur block also follows the pointer between sub-lanes.
                    let from = base.blur(*id).map_or(0, |b| b.lane);
                    let lane = base_layout
                        .iter()
                        .find(|l| blur && l.blur)
                        .map_or(from, |l| blur_lane_at(l.rect, p.y, base.blur_lanes()));
                    if edited.move_block(*id, delta, lane) {
                        preview = Some(edited);
                    } else if delta != Time::ZERO || (lane != from && lane < base.blur_lanes()) {
                        // Overlaps another block (or goes before zero): show it in the danger colour.
                        invalid_zoom = Some((start + delta, end + delta, blur, shake, lane));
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
                            snap_line = Some(t);
                        }
                    }
                    let (vt, at) = self.track_deltas(base, &base_layout, p, *row, *kind);
                    let mut edited = base.clone();
                    if edited.move_clips(ids, delta, vt, at) {
                        preview = Some(edited);
                    } else {
                        // Show where it would go, in the danger colour.
                        invalid_ghost = Some(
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
            if let (Some(label), Some(edited)) = (label, preview.take()) {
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
        let project = preview.as_ref().unwrap_or(base);
        let layout = self.layout(project, body);
        let audio_tracks: Vec<_> = project.tracks_of(TrackKind::Audio).collect();
        let heard = void_audio::mix::audible(&audio_tracks.iter().map(|t| (t.mute, t.solo)).collect::<Vec<_>>());
        let audible: Vec<TrackId> = project
            .tracks_of(TrackKind::Video)
            .map(|t| t.id)
            .chain(audio_tracks.iter().zip(&heard).filter(|(_, h)| **h).map(|(t, _)| t.id))
            .collect();
        self.draw_ruler(&painter, theme, ruler, project);
        self.draw_markers(&painter, theme, ruler, project);
        let rows_painter = painter.with_clip_rect(body);
        // Every transition, found once for all rows.
        let transitions = project.transitions();
        // Gaps between rows show `letterbox`, separating tracks.
        rows_painter.rect_filled(body, 0.0, r.letterbox);
        for row in &layout {
            let rect = row.rect;
            if rect.bottom() < body.top() || rect.top() > body.bottom() {
                continue;
            }
            let header = Rect::from_min_max(rect.min, Pos2::new(lanes_x, rect.bottom()));
            let lane = Rect::from_min_max(Pos2::new(lanes_x, rect.top()), rect.max);
            let track = row.track.and_then(|id| project.track(id));
            rows_painter.rect_filled(header, 0.0, r.panel);
            // Effect lanes (zoom, blur) sit on the panel colour; tracks on `lanes`.
            rows_painter.rect_filled(lane, 0.0, if track.is_some() { r.lanes } else { r.panel });
            // A strip in the track type's colour down the header's left edge.
            if let Some(t) = track {
                let kind = if t.kind == TrackKind::Audio { ClipKind::Audio } else { ClipKind::Video };
                let strip = Rect::from_min_max(header.min, Pos2::new(header.left() + 3.0, header.bottom()));
                rows_painter.rect_filled(strip, 0.0, crate::theme::mix(r.panel, theme.clip_color(kind), 0.7));
            }
            let (name, color) = match track {
                // The zoom lane's header holds the add-track buttons.
                None if row.blur => ("Blur".to_string(), r.text_hint),
                None if row.shake => ("Shake".to_string(), r.text_hint),
                None => (String::new(), r.text_hint),
                Some(t) => (t.name.clone(), r.text_secondary),
            };
            let is_audio = track.is_some_and(|t| t.kind == TrackKind::Audio);
            let name_pos = if is_audio {
                header.left_top() + Vec2::new(10.0, 4.0)
            } else {
                header.left_center() + Vec2::new(10.0, 0.0)
            };
            rows_painter.text(
                name_pos,
                if is_audio { Align2::LEFT_TOP } else { Align2::LEFT_CENTER },
                name,
                if track.is_none() {
                    FontId::proportional(crate::style::TEXT_SMALL)
                } else {
                    crate::style::semibold(crate::style::TEXT_BODY)
                },
                color,
            );
            // Right-click a header: delete the track (the last of a kind stays).
            if let Some(t) = track
                && body.contains_rect(header)
            {
                let resp = ui.interact(header, ui.scope_id().with(("track-header", t.id)), Sense::click());
                let last = project.tracks_of(t.kind).count() <= 1;
                resp.context_menu(|ui| {
                    let label = format!("Delete track {}", t.name);
                    let item = ui.add_enabled(!last, egui::Button::new(RichText::new(label).color(r.danger)));
                    if item.clicked() {
                        action = Some(TimelineAction::DeleteTrack(t.id));
                        ui.close();
                    }
                    if last {
                        item.on_disabled_hover_text("A project keeps at least one track of each kind");
                    }
                });
            }
            // The corner header (zoom lane row): add tracks.
            if track.is_none() && !row.blur && !row.shake && body.contains_rect(header) {
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(header.shrink2(Vec2::new(4.0, 2.0)))
                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                );
                child.spacing_mut().button_padding = Vec2::new(4.0, 0.0);
                if child.small_button("+ Audio").on_hover_text("Add an audio track").clicked() {
                    action = Some(TimelineAction::AddTrack(TrackKind::Audio));
                }
                if child.small_button("+ Video").on_hover_text("Add a video track (overlays go above V1)").clicked() {
                    action = Some(TimelineAction::AddTrack(TrackKind::Video));
                }
            }
            // Audio track controls (only when the row is fully visible).
            if let Some(t) = track.filter(|t| t.kind == TrackKind::Audio)
                && body.contains_rect(header)
                && let Some(a) = self.track_controls(ui, theme, base, t, header)
            {
                action = Some(a);
            }
            if track.is_none() && row.blur {
                let lane_painter = rows_painter.with_clip_rect(lane.intersect(body));
                if project.blurs.is_empty() {
                    lane_painter.text(
                        lane.left_center() + Vec2::new(8.0, 0.0),
                        Align2::LEFT_CENTER,
                        "Blur lane · B adds a blur block",
                        FontId::proportional(crate::style::TEXT_SMALL),
                        r.text_disabled,
                    );
                }
                // Sub-lanes read like tracks: a gap line between them.
                for i in 1..project.blur_lanes() {
                    let y = blur_lane_rect(lane, i).top();
                    lane_painter.line_segment(
                        [Pos2::new(lane.left(), y), Pos2::new(lane.right(), y)],
                        Stroke::new(1.0, r.letterbox),
                    );
                }
                for b in &project.blurs {
                    let sub = blur_lane_rect(lane, b.lane);
                    self.draw_blur_block(&lane_painter, theme, lanes, sub, b, selection.contains(&b.id));
                }
            } else if track.is_none() && row.shake {
                let lane_painter = rows_painter.with_clip_rect(lane.intersect(body));
                for z in &project.shakes {
                    self.draw_shake_block(&lane_painter, theme, lanes, lane, z, selection.contains(&z.id));
                }
            } else if track.is_none() {
                let lane_painter = rows_painter.with_clip_rect(lane.intersect(body));
                if project.zooms.is_empty() {
                    lane_painter.text(
                        lane.left_center() + Vec2::new(8.0, 0.0),
                        Align2::LEFT_CENTER,
                        "Zoom lane · Z adds a zoom block",
                        FontId::proportional(crate::style::TEXT_SMALL),
                        r.text_disabled,
                    );
                }
                for z in &project.zooms {
                    self.draw_zoom_block(&lane_painter, theme, lanes, lane, z, selection.contains(&z.id));
                }
            }
            if let Some(track) = track {
                let lane_painter = rows_painter.with_clip_rect(lane.intersect(body));
                for clip in &track.clips {
                    self.draw_clip(
                        &lane_painter,
                        theme,
                        project,
                        lanes,
                        lane,
                        track,
                        clip,
                        selection.contains(&clip.id),
                        thumbs,
                        waveforms,
                        audible.contains(&track.id),
                    );
                }
                for t in transitions.iter().filter(|t| t.track == track.id) {
                    let selected = selection.contains(&t.transition.id);
                    self.draw_transition(&lane_painter, theme, lanes, lane, t, track.kind, selected);
                }
                if track.kind == TrackKind::Video {
                    for clip in track.clips.iter().filter(|c| !c.is_synthetic()) {
                        for edge in [Edge::Start, Edge::End] {
                            if let Some(rect) = self.edge_fade_rect(lanes, lane, clip, edge) {
                                self.draw_edge_fade(
                                    &lane_painter,
                                    theme,
                                    lanes,
                                    rect,
                                    edge,
                                    selection.contains(&clip.id),
                                );
                            }
                        }
                    }
                }
            }
        }
        if let Some(ghosts) = invalid_ghost {
            for (row, s, e) in ghosts {
                let Some(l) = base_layout.get(row) else { continue };
                let rect = Rect::from_min_max(
                    Pos2::new(self.x(lanes, s), l.rect.top() + 1.0),
                    Pos2::new(self.x(lanes, e), l.rect.bottom() - 1.0),
                );
                rows_painter.rect_stroke(rect, CornerRadius::same(3), Stroke::new(2.0, r.danger), StrokeKind::Inside);
            }
        }
        if let Some((s, e, blur, shake, lane)) = invalid_zoom
            && let Some(l) = base_layout.iter().find(|l| l.track.is_none() && l.blur == blur && l.shake == shake)
        {
            let row = if blur { blur_lane_rect(l.rect, lane) } else { l.rect };
            let rect = Rect::from_min_max(
                Pos2::new(self.x(lanes, s), row.top() + 1.0),
                Pos2::new(self.x(lanes, e), row.bottom() - 1.0),
            );
            rows_painter.rect_stroke(rect, CornerRadius::same(3), Stroke::new(2.0, r.danger), StrokeKind::Inside);
        }
        if let Some(rect) = select_box {
            let rect = rect.intersect(body);
            rows_painter.rect_filled(rect, 0.0, crate::theme::with_alpha(r.accent, theme.selection_alpha * 0.5));
            rows_painter.rect_stroke(rect, 0.0, Stroke::new(1.0, r.accent), StrokeKind::Inside);
        }
        if let Some(t) = snap_line {
            let x = self.x(lanes, t);
            painter.line_segment([Pos2::new(x, body.top()), Pos2::new(x, body.bottom())], Stroke::new(1.0, r.warning));
        }
        painter.line_segment(
            [Pos2::new(lanes_x, body.top()), Pos2::new(lanes_x, body.bottom())],
            Stroke::new(1.0, r.border_subtle),
        );

        // In/out marks: shaded range over ruler and lanes, with edge lines.
        if base.in_point.is_some() || base.out_point.is_some() {
            let a = base.in_point.unwrap_or(Time::ZERO);
            let b = base.out_point.unwrap_or(base.duration());
            let (xa, xb) = (self.x(lanes, a).max(lanes.left()), self.x(lanes, b).min(lanes.right()));
            if xb > xa {
                let fill = theme.selection_fill();
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(xa, ruler.top()), Pos2::new(xb, ruler.bottom())),
                    0.0,
                    fill,
                );
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(xa, body.top()), Pos2::new(xb, body.bottom())),
                    0.0,
                    crate::theme::with_alpha(r.accent, theme.selection_alpha * 0.35),
                );
            }
            for (t, set) in [(a, base.in_point.is_some()), (b, base.out_point.is_some())] {
                let x = self.x(lanes, t);
                if set && x >= lanes.left() && x <= lanes.right() {
                    painter.line_segment(
                        [Pos2::new(x, ruler.top()), Pos2::new(x, body.bottom())],
                        Stroke::new(1.0, r.accent_hover),
                    );
                }
            }
        }

        // Ghost regions: what the Remove silence dialog would cut.
        for &(a, b) in &self.ghosts {
            let (xa, xb) = (self.x(lanes, a).max(lanes.left()), self.x(lanes, b).min(lanes.right()));
            if xb < xa {
                continue;
            }
            let w = (xb - xa).max(1.0);
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(xa, body.top()), Vec2::new(w, body.height())),
                0.0,
                crate::theme::with_alpha(r.danger, 0.28),
            );
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(xa, ruler.top()), Vec2::new(w, ruler.height())),
                0.0,
                crate::theme::with_alpha(r.danger, 0.55),
            );
            for x in [xa, xa + w] {
                painter.line_segment(
                    [Pos2::new(x, body.top()), Pos2::new(x, body.bottom())],
                    Stroke::new(1.0, crate::theme::with_alpha(r.danger, 0.8)),
                );
            }
        }

        // Drop target for media-list items.
        if let Some(src) = resp.dnd_hover_payload::<SourceId>()
            && let Some(p) = hover.filter(|p| lanes.contains(*p))
        {
            let (t, _) = self.snap(base, self.time_at(lanes, p.x), &[], playhead, snapping);
            let x = self.x(lanes, t);
            painter.line_segment([Pos2::new(x, body.top()), Pos2::new(x, body.bottom())], Stroke::new(2.0, r.warning));
            if let Some(s) = base.source(*src) {
                painter.text(
                    Pos2::new(x + 6.0, body.top() + 4.0),
                    Align2::LEFT_TOP,
                    &s.name,
                    FontId::proportional(12.0),
                    r.text,
                );
            }
        }
        if let Some(snd) = resp.dnd_hover_payload::<crate::sounds_ui::SoundDrag>()
            && let Some(p) = hover.filter(|p| lanes.contains(*p))
        {
            let (t, _) = self.snap(base, self.time_at(lanes, p.x), &[], playhead, snapping);
            let x = self.x(lanes, t);
            painter.line_segment([Pos2::new(x, body.top()), Pos2::new(x, body.bottom())], Stroke::new(2.0, r.warning));
            if let Some(name) = snd.0.file_name() {
                painter.text(
                    Pos2::new(x + 6.0, body.top() + 4.0),
                    Align2::LEFT_TOP,
                    name.to_string_lossy(),
                    FontId::proportional(12.0),
                    r.text,
                );
            }
        }
        if let Some(snd) = resp.dnd_release_payload::<crate::sounds_ui::SoundDrag>()
            && let Some(p) = hover.filter(|p| lanes.contains(*p))
        {
            let (t, _) = self.snap(base, self.time_at(lanes, p.x), &[], playhead, snapping);
            let audio_min = layout
                .iter()
                .find(|row| row.rect.contains(p))
                .and_then(|row| row.track)
                .and_then(|id| base.tracks_of(TrackKind::Audio).position(|t| t.id == id))
                .unwrap_or(0);
            action = Some(TimelineAction::PlaceSound(snd.0.clone(), t, audio_min));
        }
        if let Some(src) = resp.dnd_release_payload::<SourceId>()
            && let Some(p) = hover.filter(|p| lanes.contains(*p))
        {
            let (t, _) = self.snap(base, self.time_at(lanes, p.x), &[], playhead, snapping);
            // Dropped on a video row: that track or one above (an overlay).
            let video_min = layout
                .iter()
                .find(|row| row.rect.contains(p))
                .and_then(|row| row.track)
                .and_then(|id| base.tracks_of(TrackKind::Video).position(|t| t.id == id))
                .unwrap_or(0);
            action = Some(TimelineAction::PlaceSource(*src, t, video_min));
        }

        // Playhead on top of everything.
        let x = self.x(lanes, playhead);
        if x >= lanes.left() && x <= lanes.right() {
            painter.line_segment([Pos2::new(x, ruler.top()), Pos2::new(x, body.bottom())], Stroke::new(1.0, r.accent));
            // A tab with a point, sitting in the ruler.
            let top = ruler.top();
            let head = vec![
                Pos2::new(x - 5.0, top),
                Pos2::new(x + 5.0, top),
                Pos2::new(x + 5.0, top + 6.0),
                Pos2::new(x, top + 11.0),
                Pos2::new(x - 5.0, top + 6.0),
            ];
            painter.add(egui::Shape::convex_polygon(head, r.accent, Stroke::NONE));
        }
        action
    }

    /// Row rectangles, top to bottom: zoom lane, blur lane (as tall as its
    /// sub-lanes), shake lane (only while the project has a shake block, so
    /// it takes no height otherwise), Vn..V1, A1..An.
    fn layout(&mut self, project: &Project, body: Rect) -> Vec<RowLayout> {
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

    /// Clip (and edge, if within grabbing distance) under `p`.
    fn hit(&self, project: &Project, layout: &[RowLayout], lanes: Rect, p: Pos2) -> Option<Hit> {
        if !lanes.contains(p) {
            return None;
        }
        let (row, l) = layout.iter().enumerate().find(|(_, l)| l.rect.contains(p))?;
        let track = project.track(l.track?)?;
        let t = self.time_at(lanes, p.x);
        let tol = Time::from_seconds((EDGE_PX / self.px_per_sec) as f64);
        // Fade handles (audio and text clips, top strip) take priority over trim edges.
        if p.y <= l.rect.top() + LABEL_H {
            for c in track.clips.iter().filter(|c| track.kind == TrackKind::Audio || c.is_text()) {
                let (x0, x1) = (self.x(lanes, c.start), self.x(lanes, c.end()));
                if x1 - x0 < 4.0 * FADE_HANDLE {
                    continue;
                }
                let hx_in = x0 + (c.fade_in.as_seconds() as f32 * self.px_per_sec).max(FADE_HANDLE);
                let hx_out = x1 - (c.fade_out.as_seconds() as f32 * self.px_per_sec).max(FADE_HANDLE);
                if (p.x - hx_in).abs() <= FADE_HANDLE && !ramp_inner(track, c, Edge::Start) {
                    return Some(Hit { clip: c.id, edge: None, fade: Some(Edge::Start), row });
                }
                if (p.x - hx_out).abs() <= FADE_HANDLE && !ramp_inner(track, c, Edge::End) {
                    return Some(Hit { clip: c.id, edge: None, fade: Some(Edge::End), row });
                }
            }
        }
        // Edges first (a hit just outside the clip still grabs its edge).
        for c in &track.clips {
            let (x0, x1) = (self.x(lanes, c.start), self.x(lanes, c.end()));
            if x1 - x0 < 3.0 * EDGE_PX {
                continue;
            }
            // The cuts inside a speed ramp are not edit points: trimming
            // there would break the ramp up.
            if (p.x - x0).abs() <= EDGE_PX && !ramp_inner(track, c, Edge::Start) {
                return Some(Hit { clip: c.id, edge: Some(Edge::Start), fade: None, row });
            }
            if (p.x - x1).abs() <= EDGE_PX && !ramp_inner(track, c, Edge::End) {
                return Some(Hit { clip: c.id, edge: Some(Edge::End), fade: None, row });
            }
        }
        let _ = tol;
        track.clip_at(t).map(|c| Hit { clip: c.id, edge: None, fade: None, row })
    }

    /// The box of a fade from or to black at `edge` of video clip `clip`, in
    /// the band along the bottom of its row (`None` without a fade).
    fn edge_fade_rect(&self, lanes: Rect, row: Rect, clip: &void_core::Clip, edge: Edge) -> Option<Rect> {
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

    /// The fade box under `p`: its clip and edge. With `inner_only` just the
    /// end away from the clip's edge (the handle that sets the length; all of
    /// a narrow box), else anywhere on the box.
    fn edge_fade_hit(
        &self,
        project: &Project,
        layout: &[RowLayout],
        lanes: Rect,
        p: Pos2,
        inner_only: bool,
    ) -> Option<(ClipId, Edge)> {
        if !lanes.contains(p) {
            return None;
        }
        let row = layout.iter().find(|l| l.track.is_some() && l.rect.contains(p))?;
        let track = project.track(row.track?)?;
        if track.kind != TrackKind::Video {
            return None;
        }
        track.clips.iter().filter(|c| !c.is_synthetic()).find_map(|c| {
            [Edge::Start, Edge::End].into_iter().find_map(|edge| {
                let rect = self.edge_fade_rect(lanes, row.rect, c, edge)?.expand2(Vec2::new(EDGE_PX / 2.0, 0.0));
                if !rect.contains(p) {
                    return None;
                }
                let inner = match edge {
                    Edge::Start => rect.right() - p.x <= EDGE_PX * 1.5,
                    Edge::End => p.x - rect.left() <= EDGE_PX * 1.5,
                };
                (!inner_only || inner || rect.width() < 4.0 * EDGE_PX).then_some((c.id, edge))
            })
        })
    }

    /// A fade box: the picture's opacity ramp drawn as a diagonal, and its
    /// name when there's room.
    fn draw_edge_fade(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        lanes: Rect,
        rect: Rect,
        edge: Edge,
        selected: bool,
    ) {
        let r = &theme.roles;
        if rect.right() < lanes.left() || rect.left() > lanes.right() {
            return;
        }
        let radius = CornerRadius::same(3);
        let color = theme.clip_color(ClipKind::Transition);
        painter.rect_filled(rect, radius, crate::theme::mix(r.lanes, color, 0.55));
        // Opacity rises from the left at a fade in, falls to the right at a fade out.
        let (from, to, corner) = match edge {
            Edge::Start => (rect.left_bottom(), rect.right_top(), rect.right_bottom()),
            Edge::End => (rect.left_top(), rect.right_bottom(), rect.left_bottom()),
        };
        painter.add(egui::Shape::convex_polygon(
            vec![from, to, corner],
            crate::theme::with_alpha(color, 0.55),
            Stroke::NONE,
        ));
        painter.line_segment([from, to], Stroke::new(1.0, color));
        if rect.width() > 84.0 {
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).text(
                Pos2::new(rect.left().max(lanes.left()) + 5.0, rect.top() + 2.0),
                Align2::LEFT_TOP,
                if edge == Edge::Start { "Fade in" } else { "Fade out" },
                FontId::proportional(10.5),
                r.text,
            );
        }
        let (width, stroke) = if selected { (2.0, r.accent) } else { (1.0, color) };
        painter.rect_stroke(rect, radius, Stroke::new(width, stroke), StrokeKind::Inside);
    }

    /// A transition's box on screen: across its cut, at least
    /// [`TRANSITION_MIN_PX`] wide, in the band at the bottom of its row.
    fn transition_rect(&self, lanes: Rect, row: Rect, t: &void_core::PlacedTransition) -> Rect {
        let band = transition_band(row);
        let (mut x0, mut x1) = (self.x(lanes, t.start()), self.x(lanes, t.end()));
        if x1 - x0 < TRANSITION_MIN_PX {
            let mid = self.x(lanes, t.cut);
            (x0, x1) = (mid - TRANSITION_MIN_PX / 2.0, mid + TRANSITION_MIN_PX / 2.0);
        }
        Rect::from_min_max(Pos2::new(x0, band.top()), Pos2::new(x1, band.bottom()))
    }

    /// The transition whose box is under `p`, and the end of the box if `p`
    /// is within grabbing distance of one (a narrow box is all ends: the
    /// half the pointer is in).
    fn transition_hit(
        &self,
        project: &Project,
        layout: &[RowLayout],
        lanes: Rect,
        p: Pos2,
    ) -> Option<(void_core::PlacedTransition, Option<Edge>)> {
        if !lanes.contains(p) {
            return None;
        }
        let row = layout.iter().find(|l| l.track.is_some() && l.rect.contains(p))?;
        let track = row.track?;
        project.transitions().into_iter().filter(|t| t.track == track).find_map(|t| {
            let rect = self.transition_rect(lanes, row.rect, &t).expand2(Vec2::new(EDGE_PX / 2.0, 0.0));
            if !rect.contains(p) {
                return None;
            }
            let edge = if rect.width() < 4.0 * EDGE_PX {
                Some(if p.x < rect.center().x { Edge::Start } else { Edge::End })
            } else if p.x - rect.left() <= EDGE_PX * 1.5 {
                Some(Edge::Start)
            } else if rect.right() - p.x <= EDGE_PX * 1.5 {
                Some(Edge::End)
            } else {
                None
            };
            Some((t, edge))
        })
    }

    /// A transition: a box across its cut with the blend drawn as a diagonal
    /// (outgoing above it, incoming below), and its name when there's room.
    #[allow(clippy::too_many_arguments)]
    fn draw_transition(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        lanes: Rect,
        row: Rect,
        t: &void_core::PlacedTransition,
        kind: TrackKind,
        selected: bool,
    ) {
        let r = &theme.roles;
        let rect = self.transition_rect(lanes, row, t);
        if rect.right() < lanes.left() || rect.left() > lanes.right() {
            return;
        }
        let radius = CornerRadius::same(3);
        let color = theme.clip_color(ClipKind::Transition);
        painter.rect_filled(rect, radius, crate::theme::mix(r.lanes, color, 0.55));
        // The incoming clip's share grows from nothing to everything.
        painter.add(egui::Shape::convex_polygon(
            vec![rect.left_bottom(), rect.right_top(), rect.right_bottom()],
            crate::theme::with_alpha(color, 0.55),
            Stroke::NONE,
        ));
        painter.line_segment([rect.left_bottom(), rect.right_top()], Stroke::new(1.0, color));
        if rect.width() > 84.0 {
            let label = if kind == TrackKind::Audio { "Crossfade" } else { t.transition.kind.label() };
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).text(
                Pos2::new(rect.left().max(lanes.left()) + 5.0, rect.top() + 2.0),
                Align2::LEFT_TOP,
                label,
                FontId::proportional(10.5),
                r.text,
            );
        }
        let (width, stroke) = if selected { (2.0, r.accent) } else { (1.0, color) };
        painter.rect_stroke(rect, radius, Stroke::new(width, stroke), StrokeKind::Inside);
    }

    /// The zoom, blur or shake block (and edge, if within grabbing distance)
    /// under `p` on its lane (the rows without a track); the flag is `true`
    /// for a blur block (zoom and shake blocks share their drags).
    fn lane_hit(
        &self,
        project: &Project,
        layout: &[RowLayout],
        lanes: Rect,
        p: Pos2,
    ) -> Option<(ClipId, Option<Edge>, bool)> {
        if !lanes.contains(p) {
            return None;
        }
        let row = layout.iter().find(|l| l.track.is_none() && l.rect.contains(p))?;
        // Blur rows: only the sub-lane under the pointer.
        let lane = if row.blur { ((p.y - row.rect.top()) / BLUR_LANE_H).floor().max(0.0) as u32 } else { 0 };
        let spans = project.block_spans().filter(|b| b.kind == row.kind() && b.lane == lane);
        for void_core::BlockSpan { id, start, end, .. } in spans {
            let (x0, x1) = (self.x(lanes, start), self.x(lanes, end));
            if x1 - x0 >= 3.0 * EDGE_PX {
                if (p.x - x0).abs() <= EDGE_PX {
                    return Some((id, Some(Edge::Start), row.blur));
                }
                if (p.x - x1).abs() <= EDGE_PX {
                    return Some((id, Some(Edge::End), row.blur));
                }
            }
            if p.x >= x0 && p.x <= x1 {
                return Some((id, None, row.blur));
            }
        }
        None
    }

    /// Zoom, blur and shake blocks whose drawn rectangles touch `rect` (a selection box).
    fn blocks_in_rect(&self, project: &Project, layout: &[RowLayout], lanes: Rect, rect: Rect) -> Vec<ClipId> {
        let mut found = vec![];
        let span = |start: Time, end: Time, row: Rect| {
            Rect::from_min_max(Pos2::new(self.x(lanes, start), row.top()), Pos2::new(self.x(lanes, end), row.bottom()))
        };
        for l in layout.iter().filter(|l| l.track.is_none()) {
            for b in project.block_spans().filter(|b| b.kind == l.kind()) {
                let row = if l.blur { blur_lane_rect(l.rect, b.lane) } else { l.rect };
                if span(b.start, b.end, row).intersects(rect) {
                    found.push(b.id);
                }
            }
        }
        found
    }

    /// A move of the span `(start, end)` by `raw`, quantised to frames and
    /// snapped (if enabled) so whichever edge lands closest to a snap point
    /// sits on it. Returns the delta and the snap point used.
    fn snap_move(
        &self,
        project: &Project,
        exclude: &[ClipId],
        (start, end): (Time, Time),
        raw: Time,
        playhead: Time,
        snapping: bool,
    ) -> (Time, Option<Time>) {
        let fps = project.frame_rate;
        let mut delta = Time::from_frame(raw.to_frame(fps), fps);
        let mut snapped = None;
        if snapping {
            let tol = Time::from_seconds((SNAP_PX / self.px_per_sec) as f64);
            let targets = self.snap_targets(project, exclude, playhead);
            let mut best: Option<(Time, Time)> = None;
            for e in [start + delta, end + delta] {
                for &t in &targets {
                    let d = t - e;
                    if d.0.abs() <= tol.0 && best.is_none_or(|(bd, _)| d.0.abs() < bd.0.abs()) {
                        best = Some((d, t));
                    }
                }
            }
            if let Some((d, t)) = best {
                delta += d;
                snapped = Some(t);
            }
        }
        (delta, snapped)
    }

    fn draw_zoom_block(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        lanes: Rect,
        lane: Rect,
        z: &void_core::ZoomBlock,
        selected: bool,
    ) {
        let r = &theme.roles;
        let (x0, x1) = (self.x(lanes, z.start), self.x(lanes, z.end()));
        if x1 < lanes.left() || x0 > lanes.right() {
            return;
        }
        let rect =
            Rect::from_min_max(Pos2::new(x0, lane.top() + 1.0), Pos2::new(x1.max(x0 + 1.0), lane.bottom() - 1.0));
        let radius = CornerRadius::same(3);
        painter.rect_filled(rect, radius, theme.clip_fill(ClipKind::Zoom));
        // The zoom curve: how far in the picture is across the block.
        let steps = ((rect.width() / 3.0).ceil() as usize).clamp(2, 400);
        let curve: Vec<Pos2> = (0..=steps)
            .map(|i| {
                let t = z.start + Time((z.duration.0 as f64 * i as f64 / steps as f64) as i64);
                let e = z.progress(t.min(z.end() - Time(1)));
                Pos2::new(
                    rect.left() + rect.width() * i as f32 / steps as f32,
                    rect.bottom() - 2.0 - e * (rect.height() - 6.0),
                )
            })
            .collect();
        painter.add(egui::Shape::line(
            curve,
            Stroke::new(1.5, crate::theme::with_alpha(theme.clip_color(ClipKind::Zoom), 0.9)),
        ));
        painter.rect_filled(
            Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.top() + 2.0)),
            CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 },
            theme.clip_color(ClipKind::Zoom),
        );
        if rect.width() > 36.0 {
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).text(
                Pos2::new(rect.left().max(lanes.left()) + 5.0, rect.top() + 3.0),
                Align2::LEFT_TOP,
                match &z.motion {
                    None => format!("{:.1}×", z.amount),
                    Some(void_core::FocusMotion::Glide { .. }) => format!("{:.1}× · glide", z.amount),
                    Some(void_core::FocusMotion::Path(_)) => format!("{:.1}× · path", z.amount),
                },
                FontId::proportional(11.0),
                r.text,
            );
        }
        let (width, color) = if selected { (2.0, r.accent) } else { (1.0, r.clip_border) };
        painter.rect_stroke(rect, radius, Stroke::new(width, color), StrokeKind::Inside);
    }

    fn draw_shake_block(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        lanes: Rect,
        lane: Rect,
        z: &void_core::ShakeBlock,
        selected: bool,
    ) {
        let r = &theme.roles;
        let (x0, x1) = (self.x(lanes, z.start), self.x(lanes, z.end()));
        if x1 < lanes.left() || x0 > lanes.right() {
            return;
        }
        let rect =
            Rect::from_min_max(Pos2::new(x0, lane.top() + 1.0), Pos2::new(x1.max(x0 + 1.0), lane.bottom() - 1.0));
        let radius = CornerRadius::same(3);
        painter.rect_filled(rect, radius, theme.clip_fill(ClipKind::Shake));
        // The shake itself: its horizontal motion, scaled to the row, inside
        // the decay envelope.
        let steps = ((rect.width() / 2.0).ceil() as usize).clamp(2, 600);
        let mid = rect.center().y + 1.0;
        let amp = (rect.height() - 6.0) * 0.5;
        let wave: Vec<Pos2> = (0..=steps)
            .map(|i| {
                let t = z.start + Time((z.duration.0 as f64 * i as f64 / steps as f64) as i64);
                let x = z.view(t.min(z.end() - Time(1)), 16.0 / 9.0).map_or(0.0, |v| v.x);
                let y = (x / void_core::shake::MAX_SHAKE_OFFSET).clamp(-1.0, 1.0) * amp;
                Pos2::new(rect.left() + rect.width() * i as f32 / steps as f32, mid - y)
            })
            .collect();
        painter.add(egui::Shape::line(
            wave,
            Stroke::new(1.2, crate::theme::with_alpha(theme.clip_color(ClipKind::Shake), 0.9)),
        ));
        painter.rect_filled(
            Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.top() + 2.0)),
            CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 },
            theme.clip_color(ClipKind::Shake),
        );
        if rect.width() > 44.0 {
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).text(
                Pos2::new(rect.left().max(lanes.left()) + 5.0, rect.center().y),
                Align2::LEFT_CENTER,
                format!("Shake {:.0}%", z.amount * 100.0),
                FontId::proportional(crate::style::TEXT_MICRO),
                r.text,
            );
        }
        let (width, color) = if selected { (2.0, r.accent) } else { (1.0, r.clip_border) };
        painter.rect_stroke(rect, radius, Stroke::new(width, color), StrokeKind::Inside);
    }

    fn draw_blur_block(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        lanes: Rect,
        lane: Rect,
        b: &void_core::BlurBlock,
        selected: bool,
    ) {
        let r = &theme.roles;
        let (x0, x1) = (self.x(lanes, b.start), self.x(lanes, b.end()));
        if x1 < lanes.left() || x0 > lanes.right() {
            return;
        }
        let rect =
            Rect::from_min_max(Pos2::new(x0, lane.top() + 1.0), Pos2::new(x1.max(x0 + 1.0), lane.bottom() - 1.0));
        let radius = CornerRadius::same(3);
        painter.rect_filled(rect, radius, theme.clip_fill(ClipKind::Blur));
        painter.rect_filled(
            Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.top() + 2.0)),
            CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 },
            theme.clip_color(ClipKind::Blur),
        );
        if rect.width() > 36.0 {
            let kind = match b.kind {
                void_core::BlurKind::Gaussian => "Blur",
                void_core::BlurKind::Mosaic => "Mosaic",
                void_core::BlurKind::BlackBox => "Black box",
            };
            let label = if b.regions.len() > 1 { format!("{kind} x{}", b.regions.len()) } else { kind.to_string() };
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).text(
                Pos2::new(rect.left().max(lanes.left()) + 5.0, rect.top() + 4.0),
                Align2::LEFT_TOP,
                label,
                FontId::proportional(11.0),
                r.text,
            );
        }
        let (width, color) = if selected { (2.0, r.accent) } else { (1.0, r.clip_border) };
        painter.rect_stroke(rect, radius, Stroke::new(width, color), StrokeKind::Inside);
    }

    /// Track offsets for a vertical move: `(video, audio)`, positive = away from V1/A1.
    fn track_deltas(
        &self,
        project: &Project,
        layout: &[RowLayout],
        p: Pos2,
        grab_row: usize,
        kind: TrackKind,
    ) -> (i32, i32) {
        let videos = project.tracks_of(TrackKind::Video).count() as i32;
        // Row under the pointer; above everything counts as "one more track up".
        let row = layout.iter().position(|l| p.y < l.rect.bottom() + ROW_GAP).map_or(layout.len() as i32, |r| r as i32);
        let row = if p.y < layout.first().map_or(0.0, |l| l.rect.top()) { -1 } else { row };
        match kind {
            // Video rows are 1..=videos (top = Vn); index from V1 = videos - row.
            TrackKind::Video => {
                let idx = |r: i32| (videos - r.clamp(0, videos)).max(0);
                (idx(row) - idx(grab_row as i32), 0)
            }
            TrackKind::Audio => {
                let audios = project.tracks_of(TrackKind::Audio).count() as i32;
                let idx = |r: i32| (r - 1 - videos).clamp(0, audios);
                (0, idx(row) - idx(grab_row as i32))
            }
        }
    }

    /// Snap points: clip edges (except `exclude`'s), the playhead and zero.
    fn snap_targets(&self, project: &Project, exclude: &[ClipId], playhead: Time) -> Vec<Time> {
        let mut v: Vec<Time> = project
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .filter(|c| !exclude.contains(&c.id))
            .flat_map(|c| [c.start, c.end()])
            .collect();
        // Transition boxes' ends, and the inner ends of video fades.
        v.extend(
            project
                .transitions()
                .iter()
                .filter(|t| !exclude.contains(&t.transition.id))
                .flat_map(|t| [t.start(), t.end()]),
        );
        v.extend(
            project
                .tracks_of(TrackKind::Video)
                .flat_map(|t| &t.clips)
                .filter(|c| !c.is_synthetic() && !exclude.contains(&c.id))
                .flat_map(|c| {
                    [
                        (c.fade_in > Time::ZERO).then(|| c.start + c.fade_in),
                        (c.fade_out > Time::ZERO).then(|| c.end() - c.fade_out),
                    ]
                })
                .flatten(),
        );
        v.extend(project.block_spans().filter(|b| !exclude.contains(&b.id)).flat_map(|b| [b.start, b.end]));
        v.push(playhead);
        v.push(Time::ZERO);
        v
    }

    /// Quantise to a timeline frame and (if enabled) snap within a few pixels.
    /// Returns the time and the snap point used, if any.
    fn snap(
        &self,
        project: &Project,
        t: Time,
        exclude: &[ClipId],
        playhead: Time,
        snapping: bool,
    ) -> (Time, Option<Time>) {
        let fps = project.frame_rate;
        let t = Time::from_frame(t.to_frame(fps).max(0), fps);
        if !snapping {
            return (t, None);
        }
        let tol = Time::from_seconds((SNAP_PX / self.px_per_sec) as f64);
        match self
            .snap_targets(project, exclude, playhead)
            .into_iter()
            .filter(|e| (*e - t).0.abs() <= tol.0)
            .min_by_key(|e| (*e - t).0.abs())
        {
            Some(e) => (e, Some(e)),
            None => (t, None),
        }
    }

    fn draw_ruler(&self, painter: &egui::Painter, theme: &Theme, ruler: Rect, project: &Project) {
        let r = &theme.roles;
        painter.rect_filled(ruler, 0.0, r.panel);
        let fps = project.frame_rate.as_f64();
        // Smallest "nice" major step at least 90 px apart.
        let frame = 1.0 / fps;
        let candidates = [
            frame,
            2.0 * frame,
            5.0 * frame,
            10.0 * frame,
            0.5,
            1.0,
            2.0,
            5.0,
            10.0,
            15.0,
            30.0,
            60.0,
            120.0,
            300.0,
            600.0,
            900.0,
            1800.0,
            3600.0,
        ];
        let major = candidates.iter().copied().find(|s| s * self.px_per_sec as f64 >= 90.0).unwrap_or(3600.0);
        let minor = major / if major * self.px_per_sec as f64 >= 200.0 { 10.0 } else { 5.0 };
        let start = (self.scroll / minor).floor() as i64;
        let end = ((self.scroll + (ruler.width() / self.px_per_sec) as f64) / minor).ceil() as i64;
        let per_major = (major / minor).round() as i64;
        for i in start..=end {
            let secs = i as f64 * minor;
            let x = ruler.left() + ((secs - self.scroll) * self.px_per_sec as f64) as f32;
            if x < ruler.left() {
                continue;
            }
            let is_major = i % per_major == 0;
            let (h, color) = if is_major { (10.0, r.tick_major) } else { (4.0, r.tick_minor) };
            painter.line_segment(
                [Pos2::new(x, ruler.bottom() - h), Pos2::new(x, ruler.bottom())],
                Stroke::new(1.0, color),
            );
            if is_major {
                painter.text(
                    Pos2::new(x + 4.0, ruler.top() + 3.0),
                    Align2::LEFT_TOP,
                    ruler_label(secs, major < 1.0, fps),
                    crate::style::mono(crate::style::TEXT_MICRO),
                    r.text_hint,
                );
            }
        }
        painter.line_segment([ruler.left_bottom(), ruler.right_bottom()], Stroke::new(1.0, r.border_subtle));
    }

    /// Markers: a mauve tick with a small flag at the bottom of the ruler, and
    /// the name (when there is one) after it, cut off where the next marker starts.
    fn draw_markers(&self, painter: &egui::Painter, theme: &Theme, ruler: Rect, project: &Project) {
        let r = &theme.roles;
        let painter = painter.with_clip_rect(ruler);
        let x_of = |t: Time| ruler.left() + ((t.as_seconds() - self.scroll) * self.px_per_sec as f64) as f32;
        let font = crate::style::mono(crate::style::TEXT_MICRO);
        for (i, m) in project.markers.iter().enumerate() {
            let x = x_of(m.time);
            let next_x = project.markers.get(i + 1).map_or(f32::INFINITY, |n| x_of(n.time));
            if x > ruler.right() || next_x < ruler.left() {
                continue;
            }
            let (top, bottom) = (ruler.bottom() - 12.0, ruler.bottom());
            painter.line_segment([Pos2::new(x, top), Pos2::new(x, bottom)], Stroke::new(2.0, r.accent));
            let flag = vec![Pos2::new(x, top), Pos2::new(x + 6.0, top + 3.0), Pos2::new(x, top + 6.0)];
            painter.add(egui::Shape::convex_polygon(flag, r.accent, Stroke::NONE));
            if m.name.is_empty() {
                continue;
            }
            let room = next_x - x - 12.0;
            let mut name = m.name.clone();
            let mut galley = painter.layout_no_wrap(name.clone(), font.clone(), r.accent_hover);
            while galley.size().x > room && name.pop().is_some() {
                galley = painter.layout_no_wrap(name.clone(), font.clone(), r.accent_hover);
            }
            if name.is_empty() {
                continue;
            }
            let pos = Pos2::new(x + 9.0, top - 1.0);
            painter.rect_filled(Rect::from_min_size(pos, galley.size()).expand2(egui::vec2(2.0, 0.0)), 1.0, r.panel);
            painter.galley(pos, galley, r.accent_hover);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_clip(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        project: &Project,
        lanes: Rect,
        lane: Rect,
        track: &Track,
        clip: &Clip,
        selected: bool,
        thumbs: &ThumbCache,
        waveforms: &void_engine::WaveformCache,
        audible: bool,
    ) {
        let r = &theme.roles;
        let (x0, x1) = (self.x(lanes, clip.start), self.x(lanes, clip.end()));
        if x1 < lanes.left() || x0 > lanes.right() {
            return;
        }
        let rect =
            Rect::from_min_max(Pos2::new(x0, lane.top() + 1.0), Pos2::new(x1.max(x0 + 1.0), lane.bottom() - 1.0));
        let kind = match track.kind {
            TrackKind::Video if clip.is_text() => ClipKind::Text,
            TrackKind::Video if clip.is_shape() => ClipKind::Shape,
            TrackKind::Video => ClipKind::Video,
            TrackKind::Audio => ClipKind::Audio,
        };
        // A speed ramp's pieces draw as one clip: square inner corners, one
        // label, outline and speed curve over the whole run (see `draw_ramp`).
        let ramp = clip.ramp.map(|_| (!ramp_inner(track, clip, Edge::Start), !ramp_inner(track, clip, Edge::End)));
        let radius = match ramp {
            None => CornerRadius::same(3),
            Some((first, last)) => {
                let (l, r) = (if first { 3 } else { 0 }, if last { 3 } else { 0 });
                CornerRadius { nw: l, sw: l, ne: r, se: r }
            }
        };
        painter.rect_filled(rect, radius, theme.clip_fill(kind));
        // Left edge of the run the tiles line up with (the clip, or the ramp).
        let run_left = match clip.ramp {
            Some(id) => track.clips.iter().find(|c| c.ramp == Some(id)).map_or(rect.left(), |c| self.x(lanes, c.start)),
            None => rect.left(),
        };

        let source = project.source(clip.source);
        // Filmstrip: thumbnails tiled across the clip body below the label.
        if kind == ClipKind::Video
            && rect.width() > 24.0
            && let Some(source) = source
        {
            let body = Rect::from_min_max(Pos2::new(rect.left(), rect.top() + LABEL_H), rect.max - Vec2::new(0.0, 1.0));
            let tile_w = body.height() * 16.0 / 9.0;
            let visible = body.intersect(lanes);
            let first = ((visible.left() - run_left) / tile_w).floor().max(0.0) as i64;
            let last = ((visible.right() - run_left) / tile_w).ceil() as i64;
            let thumb_painter = painter.with_clip_rect(body.intersect(painter.clip_rect()));
            for i in first..last {
                let tx = run_left + i as f32 * tile_w;
                let centre = self.time_at(lanes, tx + tile_w / 2.0);
                // Across a ramp, each tile shows the piece under its centre.
                let shown = if clip.ramp.is_some() { track.clip_at(centre).unwrap_or(clip) } else { clip };
                let at = shown.source_time(centre.clamp(shown.start, shown.end()));
                if let Some(tex) = thumbs.nearest(source.id, at) {
                    let tile = Rect::from_min_size(Pos2::new(tx, body.top()), Vec2::new(tile_w, body.height()));
                    thumb_painter.image(
                        tex,
                        tile,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        crate::theme::NO_TINT,
                    );
                }
            }
        }

        // Waveform: one vertical line per pixel column, mirrored around the middle.
        if let (ClipKind::Audio, Some(source), StreamRef::Audio(stream)) = (kind, source, clip.stream)
            && let Some(peaks) = waveforms.get(source.id, stream)
        {
            let body = Rect::from_min_max(Pos2::new(rect.left(), rect.top() + LABEL_H), rect.max - Vec2::new(0.0, 2.0));
            let visible = body.intersect(lanes).intersect(painter.clip_rect());
            let mid = body.center().y;
            let half = body.height() / 2.0;
            let color = crate::theme::with_alpha(theme.clip_color(kind), if audible { 0.85 } else { 0.35 });
            // Source seconds per pixel: a sped-up clip packs more source in.
            let secs_per_px = clip.speed.as_f64() / self.px_per_sec as f64;
            // Source time is linear in x within a clip: convert the first
            // column exactly, then step (down for a reversed clip).
            let first = visible.left().floor();
            let start = clip.source_time(self.time_at(lanes, first)).as_seconds();
            let step = if clip.reverse { -secs_per_px } else { secs_per_px };
            let key = WaveKey {
                peaks: std::sync::Arc::as_ptr(&peaks) as usize,
                peaks_len: peaks.duration_secs().to_bits(),
                columns: [first.to_bits(), visible.right().to_bits(), mid.to_bits(), half.to_bits()],
                time: [start.to_bits(), step.to_bits()],
                color: color.to_array(),
            };
            let mut cache = self.wave_cache.borrow_mut();
            let mesh = match cache.get(&clip.id) {
                Some((k, mesh)) if *k == key => mesh.clone(),
                _ => {
                    let mut mesh = egui::Mesh::default();
                    let end = peaks.duration_secs();
                    let mut x = first;
                    let mut t0 = start;
                    while x < visible.right() {
                        if t0 > end {
                            break;
                        }
                        // dB scale over the top 48 dB: quiet dialogue and game audio stay
                        // readable (linear amplitude would draw them as a flat line).
                        // A reversed clip walks the source downwards: this column
                        // covers the source just below `t0`.
                        let (a, b) = if clip.reverse { (t0 - secs_per_px, t0) } else { (t0, t0 + secs_per_px) };
                        let v = peaks.peak(a.max(0.0), b);
                        let frac =
                            ((void_audio::mix::gain_to_db(v) + WAVEFORM_RANGE_DB) / WAVEFORM_RANGE_DB).clamp(0.0, 1.0);
                        if frac > 0.0 {
                            let h = (frac * half).max(0.5);
                            // One pixel column, as a quad.
                            mesh.add_colored_rect(
                                Rect::from_min_max(Pos2::new(x, mid - h), Pos2::new(x + 1.0, mid + h)),
                                color,
                            );
                        }
                        x += 1.0;
                        t0 += step;
                    }
                    let mesh = std::sync::Arc::new(mesh);
                    if cache.len() >= WAVE_CACHE_MAX {
                        cache.clear();
                    }
                    cache.insert(clip.id, (key, mesh.clone()));
                    mesh
                }
            };
            drop(cache);
            if !mesh.is_empty() {
                painter.add(egui::Shape::mesh(mesh));
            }
        }

        // Label strip across the top, in the clip's colour (the accent's
        // lighter shade while selected).
        let strip = Rect::from_min_max(rect.min, Pos2::new(rect.right(), (rect.top() + LABEL_H).min(rect.bottom())));
        let strip_color =
            if selected { r.accent_hover } else { crate::theme::mix(r.lanes, theme.clip_color(kind), 0.68) };
        painter.rect_filled(strip, CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, strip_color);

        // Fades (audio, text): shade the faded part above the gain curve
        // (equal-power for audio, linear for text opacity), and draw the
        // handles used to drag them.
        if matches!(kind, ClipKind::Audio | ClipKind::Text) && rect.width() > 4.0 * FADE_HANDLE {
            let shade = crate::theme::with_alpha(r.letterbox, 0.55);
            let curve = Stroke::new(1.0, crate::theme::with_alpha(r.text, 0.7));
            let top = rect.top() + 2.0;
            let fade_px = |len: Time| (len.as_seconds() as f32 * self.px_per_sec).min(rect.width());
            for (len, from_left) in [(clip.fade_in, true), (clip.fade_out, false)] {
                let w = fade_px(len);
                if w < 1.0 {
                    continue;
                }
                let steps = (w / 3.0).ceil().max(2.0) as usize;
                let pt = |i: usize| {
                    let u = i as f32 / steps as f32; // 0..1 across the fade
                    let g = if kind == ClipKind::Text { u } else { (u * std::f32::consts::FRAC_PI_2).sin() };
                    let x = if from_left { rect.left() + u * w } else { rect.right() - u * w };
                    Pos2::new(x, rect.bottom() - g * (rect.bottom() - top))
                };
                let line: Vec<Pos2> = (0..=steps).map(pt).collect();
                // Shade between the curve and the top edge.
                for pair in line.windows(2) {
                    let poly = vec![pair[0], pair[1], Pos2::new(pair[1].x, top), Pos2::new(pair[0].x, top)];
                    painter.add(egui::Shape::convex_polygon(poly, shade, Stroke::NONE));
                }
                painter.add(egui::Shape::line(line, curve));
            }
            let (first, last) = ramp.unwrap_or((true, true));
            for (x, active, outer) in [
                (rect.left() + fade_px(clip.fade_in).max(FADE_HANDLE), clip.fade_in > Time::ZERO, first),
                (rect.right() - fade_px(clip.fade_out).max(FADE_HANDLE), clip.fade_out > Time::ZERO, last),
            ] {
                if !outer {
                    continue;
                }
                let ppp = painter.pixels_per_point();
                let handle = crate::pixels::square(Pos2::new(x, top + 4.0), FADE_HANDLE_DRAW, ppp);
                painter.rect_filled(handle, 0.0, if active { r.text } else { r.widget_active });
            }
        }

        // The label, dark on the strip (a ramp's is drawn once, over the run).
        if rect.width() > 30.0 && ramp.is_none() {
            let label = match (source, clip.stream) {
                (_, StreamRef::Shape) => clip.shape.as_ref().map_or("Shape", |s| s.kind.label()).to_string(),
                (_, StreamRef::Text) => {
                    match clip.text.as_ref().and_then(|t| t.text.lines().find(|l| !l.trim().is_empty())) {
                        Some(line) => line.trim().to_string(),
                        None => "Text".into(),
                    }
                }
                (Some(s), StreamRef::Audio(i)) => {
                    let title = s.audio.iter().position(|a| a.stream == i).map(|n| format!(" · audio {}", n + 1));
                    format!("{}{}", s.name, title.unwrap_or_default())
                }
                (Some(s), _) => s.name.clone(),
                (None, _) => "missing".into(),
            };
            let label = if clip.gain_db.abs() >= 0.05 { format!("{label}  {:+.1} dB", clip.gain_db) } else { label };
            let label = match (clip.speed.is_normal(), clip.keep_pitch || kind == ClipKind::Video) {
                (true, _) => label,
                (false, true) => format!("{label}  {}", clip.speed.label()),
                (false, false) => format!("{label}  {} · resampled", clip.speed.label()),
            };
            let label = match (clip.reverse, self.reverse_pending.contains(&clip.id)) {
                (false, _) => label,
                (true, false) => format!("{label}  reversed"),
                (true, true) => format!("{label}  reversed · preparing"),
            };
            // Clips with fade handles in their top corners start the label after the handle.
            let inset =
                if matches!(kind, ClipKind::Audio | ClipKind::Text) { 2.0 * FADE_HANDLE_DRAW + 3.0 } else { 5.0 };
            let text_pos = Pos2::new(rect.left().max(lanes.left()) + inset, rect.top() + LABEL_H / 2.0);
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).text(
                text_pos,
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(crate::style::TEXT_MICRO),
                r.on_accent,
            );
        }
        // Muted / not soloed: dim the whole clip.
        if !audible {
            painter.rect_filled(rect, radius, crate::theme::with_alpha(r.lanes, 0.55));
        }
        // Media missing: the clip stays, marked offline until relinked.
        let offline = self.offline.contains(&clip.source);
        if offline {
            painter.rect_filled(rect, radius, crate::theme::with_alpha(r.danger, 0.25));
            if rect.width() > 50.0 {
                painter.text(
                    rect.left_bottom() + Vec2::new(5.0, -3.0),
                    Align2::LEFT_BOTTOM,
                    "offline",
                    FontId::proportional(11.0),
                    r.danger,
                );
            }
        }
        let (width, color) = if selected {
            (1.5, r.accent)
        } else if offline {
            (1.0, r.danger)
        } else {
            (1.0, r.clip_border)
        };
        match ramp {
            None => {
                painter.rect_stroke(rect, radius, Stroke::new(width, color), StrokeKind::Inside);
            }
            // The last piece (drawn after the others) draws the run's
            // outline, label and curve.
            Some((_, true)) => self.draw_ramp(painter, theme, project, lanes, lane, track, clip, kind, (width, color)),
            Some(_) => {}
        }
    }

    /// A speed ramp over its pieces on one track: one outline, the label
    /// with the preset, and the speed curve (piece speeds on a log scale,
    /// normal speed dashed).
    #[allow(clippy::too_many_arguments)]
    fn draw_ramp(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        project: &Project,
        lanes: Rect,
        lane: Rect,
        track: &Track,
        last: &Clip,
        kind: ClipKind,
        (width, color): (f32, egui::Color32),
    ) {
        let r = &theme.roles;
        let Some(id) = last.ramp else { return };
        let mut pieces: Vec<&Clip> = vec![last];
        let mut at = track.clips.iter().position(|c| c.id == last.id).unwrap_or(0);
        while at > 0 && Project::continues(&track.clips[at - 1], pieces[pieces.len() - 1]) {
            at -= 1;
            pieces.push(&track.clips[at]);
        }
        pieces.reverse();
        let first = pieces[0];
        let (x0, x1) = (self.x(lanes, first.start), self.x(lanes, last.end()));
        let rect =
            Rect::from_min_max(Pos2::new(x0, lane.top() + 1.0), Pos2::new(x1.max(x0 + 1.0), lane.bottom() - 1.0));
        let clipped = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
        // The curve, in the body below the label strip.
        let body =
            Rect::from_min_max(Pos2::new(rect.left(), rect.top() + LABEL_H + 3.0), rect.max - Vec2::new(0.0, 3.0));
        let ramp = project.ramp(id);
        let base = ramp.map_or(1.0, |r| r.base.as_f64());
        let speeds = pieces.iter().map(|c| c.speed.as_f64()).chain([base]);
        let (lo, hi) = speeds.fold((f64::MAX, f64::MIN), |(a, b), s| (a.min(s), b.max(s)));
        let (lo, hi) = (lo.ln(), hi.ln().max(lo.ln() + 1e-6));
        let y = |s: f64| body.bottom() - ((s.ln() - lo) / (hi - lo)) as f32 * body.height();
        if body.height() > 6.0 && x1 - x0 > 12.0 {
            let faint = Stroke::new(1.0, crate::theme::with_alpha(r.text, 0.35));
            let yb = y(base);
            let mut x = rect.left();
            while x < rect.right() {
                clipped.line_segment([Pos2::new(x, yb), Pos2::new((x + 4.0).min(rect.right()), yb)], faint);
                x += 8.0;
            }
            let pts: Vec<Pos2> = pieces
                .iter()
                .flat_map(|c| {
                    let (a, b) = (self.x(lanes, c.start), self.x(lanes, c.end()));
                    [Pos2::new(a, y(c.speed.as_f64())), Pos2::new(b, y(c.speed.as_f64()))]
                })
                .filter(|p| p.x >= lanes.left() - 50.0 && p.x <= lanes.right() + 50.0)
                .collect();
            if pts.len() >= 2 {
                clipped.add(egui::Shape::line(pts, Stroke::new(1.5, crate::theme::with_alpha(r.text, 0.85))));
            }
        }
        if rect.width() > 30.0 {
            let name = project.source(first.source).map_or("missing".to_string(), |s| match first.stream {
                StreamRef::Audio(i) => {
                    let n = s.audio.iter().position(|a| a.stream == i).map_or(0, |n| n + 1);
                    format!("{} · audio {n}", s.name)
                }
                _ => s.name.clone(),
            });
            let what = ramp.map_or("Speed ramp".to_string(), |r| {
                format!("{} {}", r.params.preset.label(), r.params.target.label())
            });
            let inset = if kind == ClipKind::Audio { 2.0 * FADE_HANDLE_DRAW + 3.0 } else { 5.0 };
            clipped.text(
                Pos2::new(rect.left().max(lanes.left()) + inset, rect.top() + LABEL_H / 2.0),
                Align2::LEFT_CENTER,
                format!("{name}  {what}"),
                FontId::proportional(crate::style::TEXT_MICRO),
                r.on_accent,
            );
        }
        painter.rect_stroke(rect, CornerRadius::same(3), Stroke::new(width, color), StrokeKind::Inside);
    }

    /// Mute / solo toggles and a volume control in an audio track's header.
    fn track_controls(
        &self,
        ui: &mut egui::Ui,
        theme: &Theme,
        base: &Project,
        track: &Track,
        header: Rect,
    ) -> Option<TimelineAction> {
        let r = &theme.roles;
        let mut action = None;
        let y = header.top() + 22.0;
        let toggle = |ui: &mut egui::Ui, x: f32, label: &str, on: bool, on_color: egui::Color32, id: &str| {
            let rect = Rect::from_min_size(Pos2::new(header.left() + x, y), Vec2::new(20.0, 16.0));
            let resp = ui.interact(rect, ui.scope_id().with((track.id, id)), Sense::click());
            let fill = if on {
                on_color
            } else if resp.hovered() {
                r.widget_hover
            } else {
                r.widget
            };
            ui.painter().rect_filled(rect, crate::style::RADIUS_SMALL, fill);
            let text = if on { r.on_accent } else { r.text_secondary };
            let font = crate::style::semibold(crate::style::TEXT_MICRO);
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, font, text);
            resp
        };
        let mute = toggle(ui, 10.0, "M", track.mute, r.danger, "mute").on_hover_text("Mute track");
        if mute.clicked() {
            let mut p = base.clone();
            p.set_track_mute(track.id, !track.mute);
            action = Some(TimelineAction::Edit(if track.mute { "Unmute track" } else { "Mute track" }, p));
        }
        let solo = toggle(ui, 34.0, "S", track.solo, r.warning, "solo").on_hover_text("Solo track");
        if solo.clicked() {
            let mut p = base.clone();
            p.set_track_solo(track.id, !track.solo);
            action = Some(TimelineAction::Edit(if track.solo { "Unsolo track" } else { "Solo track" }, p));
        }
        let mut db = track.volume_db;
        let vol_rect = Rect::from_min_size(Pos2::new(header.left() + 58.0, y), Vec2::new(header.width() - 64.0, 16.0));
        // Drawn as a field well, like every number field.
        let idle = ui.visuals().widgets.inactive;
        ui.visuals_mut().widgets.inactive.weak_bg_fill = r.field;
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, r.border_subtle);
        let resp = ui
            .put(
                vol_rect,
                egui::DragValue::new(&mut db)
                    .range(void_core::edit::MIN_GAIN_DB..=void_core::edit::MAX_GAIN_DB)
                    .speed(0.25)
                    .fixed_decimals(1)
                    .suffix(" dB"),
            )
            .on_hover_text("Track volume (drag; −60 dB = silent)");
        ui.visuals_mut().widgets.inactive = idle;
        if resp.changed() || resp.drag_stopped() || resp.lost_focus() {
            let mut p = base.clone();
            p.set_track_volume(track.id, db);
            let done = !resp.dragged() && !resp.has_focus();
            action = Some(TimelineAction::Live { label: "Track volume", project: p, done });
        }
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

/// Gesture tests: drive the real widget with synthetic pointer input (no
/// window, no GPU) and check the edits it produces.
#[cfg(test)]
mod gesture_tests {
    use super::*;
    use void_core::{BlurKind, Rational, Source, SourceVideo};

    const W: f32 = 1200.0;
    const H: f32 = 400.0;
    // Layout: ruler 0..26, zoom lane 26..50, blur lane 52..74, V1 76..138, A1 140..184; with a shake block the
    // shake lane is 76..92 and the rows below move down by 18;
    // lanes from x = HEADER_W.
    const V1_Y: f32 = 101.0;
    const ZOOM_Y: f32 = 38.0;
    const BLUR_Y: f32 = 63.0;
    const SHAKE_Y: f32 = 84.0;
    const PX_PER_SEC: f32 = 50.0;

    fn x_at(secs: f32) -> f32 {
        HEADER_W + secs * PX_PER_SEC
    }

    struct Harness {
        ctx: egui::Context,
        view: TimelineView,
        project: Project,
        player: Player,
        selection: BTreeSet<ClipId>,
        thumbs: ThumbCache,
        waveforms: void_engine::WaveformCache,
        theme: Theme,
        time: f64,
    }

    impl Harness {
        /// Two back-to-back 10 s video clips on V1 (no audio, nothing decoded).
        fn new() -> Self {
            let mut project = Project::default();
            let src = project.add_source(Source {
                id: 0,
                path: "/nonexistent.mp4".into(),
                name: "a".into(),
                duration: Time::from_seconds(30.0),
                video: Some(SourceVideo {
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::new(60, 1),
                    codec: "h264".into(),
                    bit_rate: 0,
                    kind: Default::default(),
                }),
                audio: vec![void_core::SourceAudio { stream: 1, channels: 2, sample_rate: 48000, title: None }],
                fingerprint: None,
            });
            for _ in 0..2 {
                let ids = project.append_source(src);
                project.trim(
                    ids[0],
                    Edge::End,
                    project.clip(ids[0]).unwrap().1.start + Time::from_seconds(10.0),
                    false,
                );
            }
            let mut player = Player::new(void_media::HwAccel::Software, || {}).unwrap();
            player.set_project(std::sync::Arc::new(project.clone()));
            let view = TimelineView { px_per_sec: PX_PER_SEC, ..Default::default() };
            Self {
                ctx: egui::Context::default(),
                view,
                project,
                player,
                selection: BTreeSet::new(),
                thumbs: ThumbCache::default(),
                waveforms: void_engine::WaveformCache::new(|| {}),
                theme: Theme::load(),
                time: 0.0,
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>, modifiers: egui::Modifiers) -> Option<TimelineAction> {
            self.time += 1.0 / 60.0;
            let mut all = vec![egui::Event::ModifiersChanged(modifiers)];
            all.extend(events);
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(W, H))),
                time: Some(self.time),
                events: all,
                ..Default::default()
            };
            let mut action = None;
            let project = self.project.clone();
            let mut out = self.ctx.run_ui(raw, |ui| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                    action = self.view.show(
                        ui,
                        &self.theme,
                        &project,
                        &mut self.player,
                        &mut self.selection,
                        &self.thumbs,
                        &self.waveforms,
                        true,
                    );
                });
            });
            out.textures_delta.clear(); // no renderer here
            action
        }

        /// Press at `from`, drag in steps to `to`, release. Returns the last action.
        fn drag(&mut self, from: Pos2, to: Pos2, modifiers: egui::Modifiers) -> Option<TimelineAction> {
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            };
            self.frame(vec![egui::Event::PointerMoved(from)], modifiers);
            self.frame(vec![button(from, true)], modifiers);
            let mut last = None;
            for i in 1..=8 {
                let p = from + (to - from) * (i as f32 / 8.0);
                last = self.frame(vec![egui::Event::PointerMoved(p)], modifiers).or(last);
            }
            last = self.frame(vec![button(to, false)], modifiers).or(last);
            last.or_else(|| self.frame(vec![], modifiers))
        }

        fn click(&mut self, at: Pos2, modifiers: egui::Modifiers) {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            };
            for events in [vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![]] {
                let a = self.frame(events, modifiers);
                self.apply(a);
            }
        }

        fn apply(&mut self, action: Option<TimelineAction>) -> &'static str {
            match action {
                Some(TimelineAction::Edit(label, p)) => {
                    self.project = p;
                    label
                }
                Some(TimelineAction::Live { label, project, .. }) => {
                    self.project = project;
                    label
                }
                Some(TimelineAction::PlaceSource(..)) => "place",
                Some(TimelineAction::PlaceSound(..)) => "place sound",
                Some(TimelineAction::AddTrack(..)) => "add track",
                Some(TimelineAction::DeleteTrack(..)) => "delete track",
                None => "none",
            }
        }

        /// `(start, duration)` in seconds of the blur blocks.
        fn blurs(&self) -> Vec<(f64, f64)> {
            self.project.blurs.iter().map(|b| (b.start.as_seconds(), b.duration.as_seconds())).collect()
        }

        /// `(start, duration)` in seconds of the zoom blocks.
        fn zooms(&self) -> Vec<(f64, f64)> {
            self.project.zooms.iter().map(|z| (z.start.as_seconds(), z.duration.as_seconds())).collect()
        }

        fn v1(&self) -> Vec<(f64, f64)> {
            self.project
                .tracks_of(TrackKind::Video)
                .next()
                .unwrap()
                .clips
                .iter()
                .map(|c| (c.start.as_seconds(), c.duration.as_seconds()))
                .collect()
        }
    }

    fn pos(secs: f32, y: f32) -> Pos2 {
        Pos2::new(x_at(secs), y)
    }

    #[test]
    fn transitions_select_resize_and_leave_the_cut_trimmable() {
        // The box is a band along the bottom of the row (V1: y 113..137).
        const BAND_Y: f32 = 125.0;
        let secs = Time::from_seconds;
        let mut h = Harness::new();
        let v1: Vec<ClipId> =
            h.project.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
        let ids = h.project.add_transition(v1[1], void_core::TransitionKind::CrossDissolve, secs(1.0), true);
        assert_eq!(ids.len(), 2, "the picture's transition and the linked audio's crossfade");
        h.player.set_project(std::sync::Arc::new(h.project.clone()));
        let lengths = |h: &Harness| {
            h.project.transitions().iter().map(|t| t.transition.duration.as_seconds()).collect::<Vec<_>>()
        };

        // A click in the box selects it with its linked crossfade; Alt, it alone.
        h.click(pos(10.0, BAND_Y), egui::Modifiers::NONE);
        assert_eq!(h.selection, ids.iter().copied().collect());
        h.click(pos(10.0, BAND_Y), egui::Modifiers::ALT);
        assert_eq!(h.selection, [ids[0]].into_iter().collect());
        // Outside the band the click is on the clip as before.
        h.click(pos(10.2, V1_Y), egui::Modifiers::NONE);
        assert!(h.selection.contains(&v1[1]) && !h.selection.contains(&ids[0]));

        // Drag the right end out to 12 s: 2 s each side of the cut, on both.
        let a = h.drag(pos(10.5, BAND_Y) - Vec2::new(2.0, 0.0), pos(12.0, BAND_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Transition length");
        assert_eq!(lengths(&h), vec![4.0, 4.0]);
        assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)], "the clips don't move");
        // Drag the left end in to a quarter second before the cut.
        let a = h.drag(pos(8.0, BAND_Y) + Vec2::new(2.0, 0.0), pos(9.75, BAND_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Transition length");
        assert_eq!(lengths(&h), vec![0.5, 0.5]);
        // Past what the clips have room for: stops at the limit (10 s clips).
        let a = h.drag(pos(10.25, BAND_Y) - Vec2::new(2.0, 0.0), pos(22.0, BAND_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Transition length");
        assert_eq!(lengths(&h), vec![void_core::MAX_TRANSITION_SECONDS; 2]);
        h.project.set_transition(&ids, void_core::TransitionKind::CrossDissolve, secs(1.0));

        // Above the band the cut still trims; opening a gap drops the transition.
        let a = h.drag(pos(10.0, V1_Y) - Vec2::new(3.0, 0.0), pos(8.0, V1_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Trim");
        assert_eq!(h.v1(), vec![(0.0, 8.0), (10.0, 10.0)]);
        assert!(h.project.transitions().is_empty());
    }

    #[test]
    fn fades_from_black_resize_with_snapping_and_the_cut_stays_trimmable() {
        const BAND_Y: f32 = 125.0;
        let secs = Time::from_seconds;
        let mut h = Harness::new();
        let v1: Vec<ClipId> =
            h.project.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
        let audio = h.project.with_links(&[v1[0]]).into_iter().find(|&id| id != v1[0]).unwrap();
        // The cut between the clips has no free edge; the outer ones do.
        assert!(!h.project.set_edge_fade(v1[1], Edge::Start, secs(1.0), true));
        assert!(h.project.set_edge_fade(v1[0], Edge::Start, secs(1.0), true));
        assert!(h.project.set_edge_fade(v1[1], Edge::End, secs(1.0), true));
        h.player.set_project(std::sync::Arc::new(h.project.clone()));
        let fade_in = |h: &Harness| h.project.clip(v1[0]).unwrap().1.fade_in.as_seconds();

        // Drag the inner end of the fade-in box from 1 s to 3.5 s (nothing to snap to there).
        let a = h.drag(pos(1.0, BAND_Y) - Vec2::new(2.0, 0.0), pos(3.5, BAND_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Fade length");
        assert!((fade_in(&h) - 3.5).abs() < 0.02, "{}", fade_in(&h));
        assert_eq!(h.project.clip(audio).unwrap().1.fade_in, h.project.clip(v1[0]).unwrap().1.fade_in, "audio follows");
        assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)], "the clips don't move");
        // The playhead is a snap point: the fade-out's inner end dragged to 15.1 s lands on 15 s.
        h.player.seek(secs(15.0));
        let a = h.drag(pos(19.0, BAND_Y) + Vec2::new(2.0, 0.0), pos(15.1, BAND_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Fade length");
        let out = h.project.clip(v1[1]).unwrap().1.fade_out.as_seconds();
        assert!((out - 5.0).abs() < 0.02, "snapped to the playhead: {out}");
        // Past the clip's length it stops at what the clip has room for.
        let a = h.drag(pos(15.0, BAND_Y) - Vec2::new(2.0, 0.0), pos(5.0, BAND_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Fade length");
        assert!((h.project.clip(v1[1]).unwrap().1.fade_out.as_seconds() - 10.0).abs() < 0.02);
        // Above the band the clip's start still trims, and the box doesn't block the clip body.
        h.click(pos(5.0, V1_Y), egui::Modifiers::NONE);
        assert!(h.selection.contains(&v1[0]));
        // Resizing never touches the transitions or the clips of other tracks.
        assert!(h.project.transitions().is_empty());
    }

    #[test]
    fn a_click_selects_the_whole_ramp_and_its_inner_cuts_do_not_trim() {
        let mut h = Harness::new();
        let v1: Vec<ClipId> =
            h.project.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
        let params = void_core::RampParams {
            ramp_seconds: 1.0,
            hold_seconds: 2.0,
            target: void_core::Speed::from_f64(0.5),
            ..void_core::RampParams::preset(void_core::RampPreset::SlowDip)
        };
        let id =
            h.project.add_ramp(v1[0], params, Time::from_seconds(5.0), Time::ZERO, Time::from_seconds(10.0)).unwrap();
        h.player.set_project(std::sync::Arc::new(h.project.clone()));
        let all: BTreeSet<ClipId> =
            h.project.ramp_pieces(id).iter().flat_map(|(_, v)| v.iter().map(|c| c.id)).collect();
        assert!(all.len() > 20, "pieces on V1 and A1");
        let hold = h.project.tracks[0].clips.iter().find(|c| c.speed == params.target).unwrap().clone();
        let (h0, h1) = (hold.start.as_seconds() as f32, hold.end().as_seconds() as f32);
        // A click in the hold selects every piece of the ramp, picture and sound.
        h.click(pos((h0 + h1) / 2.0, V1_Y), egui::Modifiers::NONE);
        assert_eq!(h.selection, all);
        // The hold's edges are cuts inside the ramp: dragging there is no trim.
        let a = h.drag(pos(h1, V1_Y), pos(h1 - 0.5, V1_Y), egui::Modifiers::NONE);
        assert_ne!(h.apply(a), "Trim");
        assert!(h.project.ramp(id).is_some(), "the ramp is still whole");
        // The ramp's outer end still trims, and the ramp stays.
        let end = h.project.ramp_pieces(id)[0].1.last().unwrap().end().as_seconds() as f32;
        let a = h.drag(pos(end, V1_Y), pos(end - 1.0, V1_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Trim");
        assert!(h.project.ramp(id).is_some());
    }

    #[test]
    fn transition_ends_snap_to_edit_points() {
        const BAND_Y: f32 = 125.0;
        let secs = Time::from_seconds;
        let mut h = Harness::new();
        let v1: Vec<ClipId> =
            h.project.tracks_of(TrackKind::Video).next().unwrap().clips.iter().map(|c| c.id).collect();
        let ids = h.project.add_transition(v1[1], void_core::TransitionKind::CrossDissolve, secs(1.0), true);
        h.player.set_project(std::sync::Arc::new(h.project.clone()));
        let length = |h: &Harness| h.project.transition(ids[0]).unwrap().transition.duration.as_seconds();
        // The playhead at 7 s is 3 s from the cut: the right end dragged to 13.04 s snaps
        // the half to exactly 3 s (6 s in all).
        h.player.seek(secs(7.0));
        let a = h.drag(pos(10.5, BAND_Y) - Vec2::new(2.0, 0.0), pos(13.04, BAND_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Transition length");
        assert!((length(&h) - 6.0).abs() < 0.001, "{}", length(&h));
        // Away from any edit point the length follows the pointer to the frame.
        let a = h.drag(pos(13.0, BAND_Y) - Vec2::new(2.0, 0.0), pos(14.3, BAND_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Transition length");
        assert!((length(&h) - 8.6).abs() < 0.001, "{}", length(&h));
    }

    #[test]
    fn drag_end_edge_trims() {
        let mut h = Harness::new();
        let a = h.drag(pos(10.0, V1_Y) - Vec2::new(3.0, 0.0), pos(8.0, V1_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Trim");
        assert_eq!(h.v1(), vec![(0.0, 8.0), (10.0, 10.0)]);
    }

    #[test]
    fn ctrl_drag_edge_ripple_trims() {
        let mut h = Harness::new();
        let a = h.drag(pos(10.0, V1_Y) - Vec2::new(3.0, 0.0), pos(8.0, V1_Y), egui::Modifiers::COMMAND);
        assert_eq!(h.apply(a), "Ripple trim");
        assert_eq!(h.v1(), vec![(0.0, 8.0), (8.0, 10.0)]);
    }

    #[test]
    fn drag_body_moves_and_snaps() {
        let mut h = Harness::new();
        // Move clip 2 right by ~2 s.
        let a = h.drag(pos(15.0, V1_Y), pos(17.0, V1_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Move");
        assert_eq!(h.v1(), vec![(0.0, 10.0), (12.0, 10.0)]);
        // Drag it back to within a few px of clip 1's end: snaps exactly onto it.
        let a = h.drag(pos(15.0, V1_Y), pos(13.0 + 0.06, V1_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Move");
        assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)]);
    }

    #[test]
    fn overlapping_move_is_rejected() {
        let mut h = Harness::new();
        let a = h.drag(pos(5.0, V1_Y), pos(7.0, V1_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "none");
        assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)]);
    }

    #[test]
    fn drag_up_moves_to_new_track() {
        let mut h = Harness::new();
        // Drop over the zoom lane (above V1): one track up → V2 is created.
        let a = h.drag(pos(5.0, V1_Y), pos(5.0, 35.0), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Move");
        assert_eq!(h.project.tracks_of(TrackKind::Video).count(), 2);
        assert_eq!(h.v1(), vec![(10.0, 10.0)]);
    }

    // A1 row: 110..154. Audio clip top = 111; fade handles sit ~4 px below it.
    const A1_HANDLE_Y: f32 = 141.0;

    #[test]
    fn drag_fade_handle_sets_fade_on_that_clip() {
        let mut h = Harness::new();
        let audio_clip = h.project.tracks_of(TrackKind::Audio).next().unwrap().clips[1].id;
        let a = h.drag(Pos2::new(x_at(10.0) + FADE_HANDLE, A1_HANDLE_Y), pos(12.0, A1_HANDLE_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Fade");
        let c = h.project.clip(audio_clip).unwrap().1;
        assert!((c.fade_in.as_seconds() - 2.0).abs() < 0.05, "fade-in {}", c.fade_in);
        assert_eq!(c.start, Time::from_seconds(10.0), "clip didn't move");
        let video = h.project.tracks_of(TrackKind::Video).next().unwrap().clips[1].clone();
        assert_eq!(video.fade_in, Time::ZERO, "linked video untouched");
    }

    #[test]
    fn header_mute_toggle() {
        let mut h = Harness::new();
        // A1 header: M button at x 10..30, y 156..172.
        h.click(Pos2::new(20.0, 164.0), egui::Modifiers::NONE);
        let a1 = h.project.tracks_of(TrackKind::Audio).next().unwrap().id;
        assert!(h.project.track(a1).unwrap().mute, "track muted");
    }

    #[test]
    fn clicks_select_and_seek() {
        let mut h = Harness::new();
        h.click(pos(5.0, V1_Y), egui::Modifiers::NONE);
        assert_eq!(h.selection.len(), 2, "clip + its linked audio");
        h.click(pos(15.0, V1_Y), egui::Modifiers::SHIFT);
        assert_eq!(h.selection.len(), 4, "shift-click adds the second pair");
        h.click(pos(5.0, V1_Y), egui::Modifiers::ALT);
        assert_eq!(h.selection.len(), 1, "Alt-click selects just that clip");
        // Click on empty lane space (below the tracks): deselects and moves the playhead.
        h.click(pos(4.0, 228.0), egui::Modifiers::NONE);
        assert!(h.selection.is_empty());
        assert!((h.player.position().as_seconds() - 4.0).abs() < 0.05, "playhead at {}", h.player.position());
    }

    #[test]
    fn shake_blocks_select_move_resize_and_join_a_block_selection() {
        let secs = Time::from_seconds;
        let mut h = Harness::new();
        let id = h.project.add_shake(secs(4.0), secs(4.0)).unwrap();
        let other = h.project.add_shake(secs(14.0), secs(2.0)).unwrap();
        let shakes = |h: &Harness| {
            h.project.shakes.iter().map(|z| (z.start.as_seconds(), z.duration.as_seconds())).collect::<Vec<_>>()
        };
        h.click(pos(6.0, SHAKE_Y), egui::Modifiers::NONE);
        assert_eq!(h.selection, [id].into_iter().collect());
        let a = h.drag(pos(6.0, SHAKE_Y), pos(8.0, SHAKE_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Move shake");
        assert_eq!(shakes(&h), vec![(6.0, 4.0), (14.0, 2.0)]);
        // Into the neighbour: refused.
        let a = h.drag(pos(8.0, SHAKE_Y), pos(14.0, SHAKE_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "none");
        assert_eq!(shakes(&h), vec![(6.0, 4.0), (14.0, 2.0)]);
        // The end edge resizes, stopping at the neighbour.
        let a = h.drag(pos(10.0, SHAKE_Y) + Vec2::new(2.0, 0.0), pos(20.0, SHAKE_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Resize shake");
        assert_eq!(shakes(&h), vec![(6.0, 8.0), (14.0, 2.0)]);
        // A box from the zoom lane down into the shake lane selects a zoom
        // block and both shakes; dragging one moves them all together.
        let zoom = h.project.add_zoom(secs(6.0), secs(2.0)).unwrap();
        let act = h.drag(pos(5.0, ZOOM_Y), pos(17.0, SHAKE_Y), egui::Modifiers::NONE);
        assert!(act.is_none());
        assert_eq!(h.selection, [id, other, zoom].into_iter().collect());
        let a = h.drag(pos(15.0, SHAKE_Y), pos(16.0, SHAKE_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Move blocks");
        assert_eq!(shakes(&h), vec![(7.0, 8.0), (15.0, 2.0)]);
        assert_eq!(h.zooms(), vec![(7.0, 2.0)]);
        assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)], "clips are untouched");
    }

    #[test]
    fn the_shake_lane_exists_only_while_there_is_a_shake_and_is_slim() {
        let secs = Time::from_seconds;
        let body = Rect::from_min_size(Pos2::new(0.0, 26.0), Vec2::new(W, H));
        let mut h = Harness::new();
        let rows = |h: &mut Harness| h.view.layout(&h.project, body);
        let without = rows(&mut h);
        assert!(without.iter().all(|l| !l.shake), "hidden without shake blocks");
        let v1_y = without.iter().find(|l| l.track.is_some()).unwrap().rect.top();
        assert!((v1_y - (body.top() + ZOOM_LANE_H + BLUR_LANE_H + 2.0 * ROW_GAP)).abs() < 0.01, "takes no height");
        // Adding one (what J does) shows a lane slimmer than the zoom and blur lanes.
        let id = h.project.add_shake(secs(4.0), secs(1.0)).unwrap();
        let with = rows(&mut h);
        let lane = with.iter().find(|l| l.shake).expect("shown with a shake");
        assert!(lane.rect.height() < BLUR_LANE_H && lane.rect.height() < ZOOM_LANE_H);
        let v1_with = with.iter().find(|l| l.track.is_some()).unwrap().rect.top();
        assert!((v1_with - v1_y - (SHAKE_LANE_H + ROW_GAP)).abs() < 0.01);
        // Deleting the last one hides it again, and everything below returns.
        h.project.delete_shakes(&[id]);
        let back = rows(&mut h);
        assert!(back.iter().all(|l| !l.shake));
        assert_eq!(back.iter().find(|l| l.track.is_some()).unwrap().rect.top(), v1_y);
    }

    /// The same gestures on a zoom, a blur and a shake block (the shared
    /// block code): select, move, a refused move, both edges; one undo step
    /// per gesture, and undo/redo walk back and forth through every state.
    #[test]
    fn every_block_kind_takes_the_same_gestures_with_one_undo_step_each() {
        use void_core::BlockKind;
        let secs = Time::from_seconds;
        let none = egui::Modifiers::NONE;
        for (kind, y, noun) in
            [(BlockKind::Zoom, ZOOM_Y, "zoom"), (BlockKind::Blur, BLUR_Y, "blur"), (BlockKind::Shake, SHAKE_Y, "shake")]
        {
            let mut h = Harness::new();
            let add = |p: &mut Project, start: f64, len: f64| match kind {
                BlockKind::Zoom => p.add_zoom(secs(start), secs(len)),
                BlockKind::Blur => p.add_blur(secs(start), secs(len)),
                BlockKind::Shake => p.add_shake(secs(start), secs(len)),
            };
            let id = add(&mut h.project, 4.0, 4.0).unwrap();
            add(&mut h.project, 14.0, 2.0).unwrap();
            let span = |h: &Harness| {
                let s = h.project.block_span(id).unwrap();
                (s.start.as_seconds(), s.end.as_seconds())
            };
            h.click(pos(6.0, y), none);
            assert_eq!(h.selection, [id].into_iter().collect(), "{noun}");

            let mut history = crate::history::History::default();
            let mut states = vec![h.project.clone()];
            let gestures = [
                (pos(6.0, y), pos(8.0, y), format!("Move {noun}"), (6.0, 10.0)),
                (pos(10.0, y) + Vec2::new(2.0, 0.0), pos(12.0, y), format!("Resize {noun}"), (6.0, 12.0)),
                (pos(6.0, y) - Vec2::new(2.0, 0.0), pos(5.0, y), format!("Resize {noun}"), (5.0, 12.0)),
            ];
            for (from, to, label, want) in gestures {
                let before = h.project.clone();
                let a = h.drag(from, to, none);
                assert_eq!(h.apply(a), label);
                assert_eq!(span(&h), want, "{label}");
                history.push(label, before);
                states.push(h.project.clone());
            }
            // Into the neighbour: refused, nothing to undo.
            let a = h.drag(pos(8.0, y), pos(15.0, y), none);
            assert_eq!(h.apply(a), "none", "{noun}");
            // Delete (the app's Delete action): one more step.
            let before = h.project.clone();
            assert!(h.project.delete_blocks(&[id]));
            history.push("Delete", before);
            states.push(h.project.clone());

            for want in states.iter().rev().skip(1) {
                h.project = history.undo(&h.project).expect("an undo step").1;
                assert_eq!(&h.project, want, "{noun}");
            }
            assert!(history.undo(&h.project).is_none());
            for want in states.iter().skip(1) {
                h.project = history.redo(&h.project).expect("a redo step").1;
                assert_eq!(&h.project, want, "{noun}");
            }
        }
    }

    #[test]
    fn zoom_blocks_select_move_and_resize() {
        let mut h = Harness::new();
        let id = h.project.add_zoom(Time::from_seconds(4.0), Time::from_seconds(4.0)).unwrap();
        h.project.add_zoom(Time::from_seconds(14.0), Time::from_seconds(2.0)).unwrap();
        // Click selects the block (and only it).
        h.click(pos(6.0, ZOOM_Y), egui::Modifiers::NONE);
        assert_eq!(h.selection, [id].into_iter().collect());
        // Drag the body: moves along the lane.
        let a = h.drag(pos(6.0, ZOOM_Y), pos(8.0, ZOOM_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Move zoom");
        assert_eq!(h.zooms(), vec![(6.0, 4.0), (14.0, 2.0)]);
        // Moving into the neighbour is refused: the move is not applied.
        let a = h.drag(pos(8.0, ZOOM_Y), pos(14.0, ZOOM_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "none");
        assert_eq!(h.zooms(), vec![(6.0, 4.0), (14.0, 2.0)]);
        // Drag the end edge: resizes, stopping at the neighbour.
        let a = h.drag(pos(10.0, ZOOM_Y) + Vec2::new(2.0, 0.0), pos(12.0, ZOOM_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Resize zoom");
        assert_eq!(h.zooms(), vec![(6.0, 6.0), (14.0, 2.0)]);
        // The start edge too.
        let a = h.drag(pos(6.0, ZOOM_Y) - Vec2::new(2.0, 0.0), pos(5.0, ZOOM_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Resize zoom");
        assert_eq!(h.zooms(), vec![(5.0, 7.0), (14.0, 2.0)]);
        // Clips are untouched.
        assert_eq!(h.v1(), vec![(0.0, 10.0), (10.0, 10.0)]);
    }

    #[test]
    fn clicking_empty_zoom_lane_seeks_and_deselects() {
        let mut h = Harness::new();
        let id = h.project.add_zoom(Time::from_seconds(4.0), Time::from_seconds(2.0)).unwrap();
        h.selection = [id].into_iter().collect();
        h.click(pos(12.0, ZOOM_Y), egui::Modifiers::NONE);
        assert!(h.selection.is_empty());
    }

    #[test]
    fn blur_blocks_select_move_and_resize() {
        let mut h = Harness::new();
        let id = h.project.add_blur(Time::from_seconds(4.0), Time::from_seconds(4.0)).unwrap();
        h.project.add_blur(Time::from_seconds(14.0), Time::from_seconds(2.0)).unwrap();
        // Click selects the block, not the clip under the lane.
        h.click(pos(6.0, BLUR_Y), egui::Modifiers::NONE);
        assert!(h.selection.contains(&id) && h.selection.len() == 1);
        // Drag moves it by whole frames, snapped to nothing here.
        let a = h.drag(pos(6.0, BLUR_Y), pos(8.0, BLUR_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Move blur");
        assert_eq!(h.blurs(), vec![(6.0, 4.0), (14.0, 2.0)]);
        // Into the neighbour: refused (nothing applied).
        let a = h.drag(pos(8.0, BLUR_Y), pos(14.0, BLUR_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "none");
        assert_eq!(h.blurs(), vec![(6.0, 4.0), (14.0, 2.0)]);
        // End edge, then start edge.
        let a = h.drag(pos(10.0, BLUR_Y) + Vec2::new(2.0, 0.0), pos(12.0, BLUR_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Resize blur");
        assert_eq!(h.blurs(), vec![(6.0, 6.0), (14.0, 2.0)]);
        let a = h.drag(pos(6.0, BLUR_Y) - Vec2::new(2.0, 0.0), pos(5.0, BLUR_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(a), "Resize blur");
        assert_eq!(h.blurs(), vec![(5.0, 7.0), (14.0, 2.0)]);
        // The zoom lane above it is untouched.
        assert!(h.project.zooms.is_empty());
    }

    #[test]
    fn clicking_empty_blur_lane_seeks_and_deselects() {
        let mut h = Harness::new();
        let id = h.project.add_blur(Time::from_seconds(4.0), Time::from_seconds(2.0)).unwrap();
        h.selection.insert(id);
        h.click(pos(12.0, BLUR_Y), egui::Modifiers::NONE);
        assert!(h.selection.is_empty());
    }
    #[test]
    fn overlapping_blur_blocks_stack_and_drag_between_lanes() {
        // Two sub-lanes: blur row 52..96 (lane 0: 52..74, lane 1: 74..96), V1 below.
        const LANE_1: f32 = 85.0;
        let mut h = Harness::new();
        let a = h.project.add_blur(Time::from_seconds(4.0), Time::from_seconds(4.0)).unwrap();
        let b = h.project.add_blur(Time::from_seconds(6.0), Time::from_seconds(4.0)).unwrap();
        let lanes = |h: &Harness| (h.project.blur(a).unwrap().lane, h.project.blur(b).unwrap().lane);
        let spans = |h: &Harness| [a, b].map(|id| h.project.blur(id).map(|b| b.start.as_seconds()).unwrap());
        assert_eq!(lanes(&h), (0, 1));
        // Each block is picked in its own sub-lane.
        h.click(pos(7.0, LANE_1), egui::Modifiers::NONE);
        assert_eq!(h.selection.iter().copied().collect::<Vec<_>>(), vec![b]);
        h.click(pos(7.0, BLUR_Y), egui::Modifiers::NONE);
        assert_eq!(h.selection.iter().copied().collect::<Vec<_>>(), vec![a]);
        h.click(pos(9.0, BLUR_Y), egui::Modifiers::NONE);
        assert!(h.selection.is_empty(), "lane 0 is empty at 9 s");
        // Up into free room in lane 0: the emptied lane closes.
        let act = h.drag(pos(9.0, LANE_1), pos(13.0, BLUR_Y), egui::Modifiers::NONE);
        assert_eq!(h.apply(act), "Move blur");
        assert_eq!((lanes(&h), spans(&h)), ((0, 0), [4.0, 10.0]));
        // Along the lane onto the other block: refused.
        let act = h.drag(pos(11.0, BLUR_Y), pos(7.0, BLUR_Y), egui::Modifiers::NONE);
        assert!(act.is_none());
        // Below the last sub-lane: a new one, so the blocks can overlap.
        let act = h.drag(pos(11.0, BLUR_Y), pos(7.0, 100.0), egui::Modifiers::NONE);
        assert_eq!(h.apply(act), "Move blur");
        assert_eq!((lanes(&h), spans(&h)), ((0, 1), [4.0, 6.0]));
        // Straight up onto the other block: refused.
        let act = h.drag(pos(9.0, LANE_1), pos(9.0, BLUR_Y), egui::Modifiers::NONE);
        assert!(act.is_none());
        // The top block dragged below the other: the order swaps.
        let act = h.drag(pos(5.0, BLUR_Y), pos(5.0, 115.0), egui::Modifiers::NONE);
        assert_eq!(h.apply(act), "Move blur");
        assert_eq!((lanes(&h), spans(&h)), ((1, 0), [4.0, 6.0]));
        // Edges resize within the block's own lane, past the other block.
        let act = h.drag(pos(8.0, LANE_1) - Vec2::new(2.0, 0.0), pos(12.0, LANE_1), egui::Modifiers::NONE);
        assert_eq!(h.apply(act), "Resize blur");
        assert_eq!(h.project.blur(a).unwrap().end(), Time::from_seconds(12.0));
        assert_eq!(h.project.blur(b).unwrap().end(), Time::from_seconds(10.0));
    }

    /// Several blocks selected (a box across the three blur sub-lanes, or
    /// Shift-click) move and resize together, one undo step per gesture, and
    /// a resize stops where the first of them would run into a neighbour.
    #[test]
    fn selected_blocks_move_and_resize_together() {
        // Three sub-lanes: blur row 52..118 (lanes at 63, 85, 107), V1 below.
        const LANES: [f32; 3] = [63.0, 85.0, 107.0];
        let secs = Time::from_seconds;
        let mut h = Harness::new();
        let ids: Vec<ClipId> = (0..3).map(|_| h.project.add_blur(secs(2.0), secs(4.0)).unwrap()).collect();
        for (id, kind) in ids.iter().zip([BlurKind::Gaussian, BlurKind::Mosaic, BlurKind::BlackBox]) {
            let mut b = h.project.blur(*id).unwrap().clone();
            b.kind = kind;
            h.project.set_blur(*id, &b);
        }
        let all: BTreeSet<ClipId> = ids.iter().copied().collect();
        let spans = |h: &Harness| {
            ids.iter()
                .map(|id| {
                    let b = h.project.blur(*id).unwrap();
                    (b.lane, b.start.as_seconds(), b.end().as_seconds())
                })
                .collect::<Vec<_>>()
        };

        // A box from empty zoom-lane space down across the sub-lanes selects all three.
        let act = h.drag(pos(1.0, ZOOM_Y), pos(3.0, LANES[2]), egui::Modifiers::NONE);
        assert!(act.is_none(), "selecting is not an edit");
        assert_eq!(h.selection, all);

        // Dragging one body moves all of them, each in its own sub-lane: one step.
        let act = h.drag(pos(4.0, LANES[1]), pos(6.0, LANES[1]), egui::Modifiers::NONE);
        assert_eq!(h.apply(act), "Move blocks");
        assert_eq!(spans(&h), vec![(0, 4.0, 8.0), (1, 4.0, 8.0), (2, 4.0, 8.0)]);
        assert_eq!(h.selection, all, "the selection survives the move");

        // Dragging one end edge resizes them all by the same amount.
        let act = h.drag(pos(8.0, LANES[0]) - Vec2::new(2.0, 0.0), pos(9.0, LANES[0]), egui::Modifiers::NONE);
        assert_eq!(h.apply(act), "Resize blocks");
        assert_eq!(spans(&h), vec![(0, 4.0, 9.0), (1, 4.0, 9.0), (2, 4.0, 9.0)]);

        // Shift-click builds a selection too; clicking without Shift starts over.
        h.click(pos(6.0, LANES[0]), egui::Modifiers::NONE);
        assert_eq!(h.selection.len(), 1);
        h.click(pos(6.0, LANES[2]), egui::Modifiers::SHIFT);
        assert_eq!(h.selection, [ids[0], ids[2]].into_iter().collect());

        // An unselected block at 10 s in the top sub-lane: growing the ends of
        // the top two by 3 s stops at 10 for both; the unselected bottom one
        // is left alone.
        let other = h.project.add_blur(secs(10.0), secs(2.0)).unwrap();
        assert_eq!(h.project.blur(other).unwrap().lane, 0);
        h.click(pos(6.0, LANES[0]), egui::Modifiers::NONE);
        h.click(pos(6.0, LANES[1]), egui::Modifiers::SHIFT);
        let act = h.drag(pos(9.0, LANES[1]) - Vec2::new(2.0, 0.0), pos(12.0, LANES[1]), egui::Modifiers::NONE);
        assert_eq!(h.apply(act), "Resize blocks");
        assert_eq!(spans(&h), vec![(0, 4.0, 10.0), (1, 4.0, 10.0), (2, 4.0, 9.0)]);
    }
}

//! Timeline widget: ruler, track headers, lanes, clips with filmstrip
//! thumbnails, zoom lane, playhead; zoom/pan and mouse scrubbing.
//!
//! Mouse: drag on the ruler or empty lane space to scrub · click a clip to
//! select (Shift/Ctrl adds) · drag a clip to move it (Alt: ignore links) ·
//! drag an edge to trim (Ctrl: ripple) · wheel pans · Ctrl+wheel zooms at the
//! cursor · Shift+wheel scrolls tracks · middle-drag pans. Gestures preview
//! live and become one undoable edit on release.
//!
//! [`TimelineView::show`] runs one frame in a fixed order (egui behaviour
//! depends on it): screen areas, navigation input, the hover cursor, the
//! right-click menu, press or click (hit-tested against the committed
//! project), the live update of the drag in progress, release, then painting
//! (rows from the live preview, the gesture's hints, drops, the playhead).
//!
//! Modules: `layout` (coordinates, rows, boxes), `hit` (what is under the
//! pointer), `snap`, `input` (input, navigation, cursor), `menu` (right-click
//! menu), `gesture` (drag state, press, click, release), `drag` (one live
//! handler per gesture), `paint` (rows, hints, playhead), `header` (track
//! headers and controls), `clip` (clips and ramps), `waveform`, `draw_blocks`
//! (blocks, transitions, fades), `ruler` (ruler and markers), `drop` (drag
//! and drop from the media list and sounds).

use crate::theme::{ClipKind, Theme};
use crate::thumbs::ThumbCache;
use egui::{Align2, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use std::collections::BTreeSet;
use void_core::{Clip, ClipId, Edge, Project, SourceId, StreamRef, Time, Track, TrackId, TrackKind};
use void_engine::Player;

mod clip;
mod drag;
mod draw_blocks;
mod drop;
mod gesture;
mod header;
mod hit;
mod input;
mod layout;
mod look;
mod menu;
mod paint;
mod ruler;
mod snap;
mod waveform;

use gesture::*;
use hit::*;
use input::*;
use layout::*;
use menu::*;
use waveform::*;

const HEADER_W: f32 = 132.0;
/// The headers' width in the current look (the pixel letters are wider).
fn header_w() -> f32 {
    if crate::looks::is_pixel() { 95.0 * crate::looks::pixel::CELL } else { HEADER_W }
}
/// Left padding of the track names in the headers.
const HEADER_PAD: f32 = 10.0;
fn ruler_h() -> f32 {
    // Two rows of seven pixel letters.
    if crate::looks::is_pixel() {
        19.0 * crate::looks::pixel::CELL
    } else if crate::looks::is_own() {
        // Its letters are a little larger.
        30.0
    } else {
        26.0
    }
}
/// `h` points of the default look, as tall on screen in the look in force
/// (the pixel look zooms the interface, and rounds down to its own pixels).
fn same_height(h: f32) -> f32 {
    if crate::looks::is_pixel() { crate::looks::pixel::like_default(h) } else { h }
}
fn zoom_lane_h() -> f32 {
    same_height(24.0)
}
fn blur_lane_h() -> f32 {
    same_height(22.0)
}
/// The shake lane is a slim strip: shakes are used rarely, and the lane is
/// only there while the project has one.
fn shake_lane_h() -> f32 {
    same_height(16.0)
}
/// Heights of a video and an audio track at the default track height.
const VIDEO_H: f32 = 62.0;
const AUDIO_H: f32 = 44.0;
/// The least an audio track needs for its controls.
const AUDIO_MIN_H: f32 = 24.0;
/// The track heights to choose from, times the default.
pub const TRACK_HEIGHTS: std::ops::RangeInclusive<f32> = 0.4..=2.0;
/// The steps of the Taller / Shorter tracks commands.
const HEIGHT_STEPS: [f32; 8] = [0.4, 0.5, 0.65, 0.8, 1.0, 1.25, 1.6, 2.0];
fn row_gap() -> f32 {
    same_height(2.0)
}
/// The label strip along a clip's top.
fn label_h() -> f32 {
    if crate::looks::is_pixel() { 10.0 * crate::looks::pixel::CELL } else { 15.0 }
}
/// Narrowest room (px) a clip or block label is elided into; below it only
/// labels that fit whole are drawn (an ellipsis after one letter reads as noise).
const MIN_ELIDED_LABEL: f32 = 34.0;
/// Clips narrower than this (px) draw no outline unless selected.
const NARROW_CLIP_PX: f32 = 4.0;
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

/// Narrowest a transition's box is drawn (and grabbed), however short it is.
const TRANSITION_MIN_PX: f32 = 14.0;

pub struct TimelineView {
    /// Horizontal zoom.
    pub px_per_sec: f32,
    /// Seconds at the left edge of the lanes.
    pub scroll: f64,
    /// Vertical scroll of the track rows, pixels.
    pub scroll_y: f32,
    /// Height of the tracks, times the default (see [`Self::set_track_height`]).
    track_height: f32,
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
    /// Hover and selection fades, playhead / marker / drop hover.
    motion: look::Motion,
    /// Rows growing or shrinking.
    row_motion: look::RowMotion,
    /// An eased keyboard zoom or zoom to fit in progress.
    zoom_motion: Option<look::ZoomMotion>,
    /// A gesture ran last frame (rows jump rather than animate the frame after a drag).
    was_dragging: bool,
    /// What is under the pointer this frame.
    hovered: Hovered,
    /// Where the lanes were last drawn (a look leaves what is in them as painted).
    pub(crate) lanes_rect: Rect,
    /// Tests: what each frame of a gesture produced.
    #[cfg(test)]
    trace: Vec<LiveTrace>,
    /// Tests: the project each frame drew its rows from.
    #[cfg(test)]
    drawn: Vec<Project>,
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
            track_height: 1.0,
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
            motion: Default::default(),
            row_motion: Default::default(),
            zoom_motion: None,
            was_dragging: false,
            hovered: Default::default(),
            lanes_rect: Rect::NOTHING,
            #[cfg(test)]
            trace: vec![],
            #[cfg(test)]
            drawn: vec![],
        }
    }
}

impl TimelineView {
    /// Height of the tracks, times the default.
    pub fn track_height(&self) -> f32 {
        self.track_height
    }

    /// Make the tracks `height` times as high as the default (within
    /// [`TRACK_HEIGHTS`]); the rows in view stay in view.
    pub fn set_track_height(&mut self, height: f32) {
        let height = if height.is_finite() { height } else { 1.0 };
        let height = height.clamp(*TRACK_HEIGHTS.start(), *TRACK_HEIGHTS.end());
        if height != self.track_height {
            self.scroll_y *= height / self.track_height;
            self.track_height = height;
        }
    }

    /// The next step up (or down) from the track height now.
    pub fn next_track_height(&self, taller: bool) -> f32 {
        let now = self.track_height;
        let next = if taller {
            HEIGHT_STEPS.iter().find(|s| **s > now + 0.01)
        } else {
            HEIGHT_STEPS.iter().rev().find(|s| **s < now - 0.01)
        };
        next.copied().unwrap_or(now)
    }

    /// Height of a video or audio track's row, points.
    fn track_h(&self, kind: TrackKind) -> f32 {
        same_height(match kind {
            TrackKind::Video => VIDEO_H * self.track_height,
            TrackKind::Audio => (AUDIO_H * self.track_height).max(AUDIO_MIN_H),
        })
    }

    /// Zoom around the playhead (keyboard `=` / `-`), eased over
    /// `dur::MOVE` with the playhead kept in place.
    pub fn zoom_keyboard(&mut self, factor: f32, playhead: Time) {
        let now = (self.px_per_sec, self.scroll);
        // Repeated presses build on where the last one is going.
        let running = self.zoom_motion.take();
        if let Some(z) = running {
            (self.px_per_sec, self.scroll) = z.to;
        }
        let lanes = Rect::from_min_size(Pos2::ZERO, Vec2::new(self.lanes_width, 1.0));
        let x = self.x(lanes, playhead).clamp(0.0, self.lanes_width);
        let anchor = (self.time_at(lanes, x).as_seconds(), x);
        self.zoom_at(lanes, x, factor);
        self.ease_view_from(now, if running.is_none() { Some(anchor) } else { None });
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

    /// [`Self::fit`], eased (the Zoom to fit command).
    pub fn fit_smooth(&mut self, duration: Time) {
        let now = (self.px_per_sec, self.scroll);
        self.zoom_motion = None;
        self.fit(duration);
        self.ease_view_from(now, None);
    }

    /// The view is already at its new zoom and scroll: show it easing there
    /// from `from` (`anchor`: a time kept at the same x on the way).
    fn ease_view_from(&mut self, from: (f32, f64), anchor: Option<(f64, f32)>) {
        let to = (self.px_per_sec, self.scroll);
        if to != from {
            self.zoom_motion = Some(look::ZoomMotion { from, to, anchor, start: None });
            (self.px_per_sec, self.scroll) = from;
        }
    }

    /// Draws the timeline and handles its input for one frame; `base` is
    /// the committed project (a gesture's live preview is drawn instead of it
    /// while one runs). Returns what the app should do, if anything.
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
        let full = ui.available_rect_before_wrap();
        // Claim the space so the (resizable) panel keeps its size.
        ui.allocate_rect(full, Sense::hover());
        let painter = ui.painter_at(full);
        let own = crate::looks::is_own();
        if !own {
            painter.rect_filled(full, 0.0, theme.roles.panel);
        }
        self.motion.begin(ui.ctx());
        let now = self.motion.now();
        if let Some(mut z) = self.zoom_motion {
            let (view, done) = if self.motion.reduce() { (z.to, true) } else { z.step(now) };
            (self.px_per_sec, self.scroll) = view;
            self.zoom_motion = (!done).then_some(z);
            if !done {
                self.motion.mark_busy();
            }
        }
        let dragging = !matches!(self.drag, Drag::None);
        let jump = dragging || self.was_dragging || self.motion.reduce();
        self.row_motion.update(base, now, jump);
        if self.row_motion.moving() {
            self.motion.mark_busy();
        }
        let area = self.areas(full);
        self.lanes_rect = area.lanes;

        // ---- Navigation input ---------------------------------------------------
        let input = Input::read(ui, full);
        self.navigate(&input, area);

        // ---- Edit gestures (hit-tested against the committed project) ----------
        let base_layout = self.layout(base, area.body);
        let playhead = player.position();
        let cx = FrameCtx { theme, base, layout: &base_layout, area, playhead, snapping };
        let mut action = None;
        let primary_started = input.resp.drag_started_by(egui::PointerButton::Primary);
        self.hover_cursor(ui, &cx, input.hover);
        self.ruler_hover(ui.ctx(), &cx, input.hover);
        if let Some(a) = self.cut_menu(&cx, &input.resp, selection) {
            action = Some(a);
        }
        // Hit-test where the button went down, not where the drag was recognised.
        if primary_started && let Some(p) = ui.input(|i| i.pointer.press_origin()) {
            self.press(&cx, p, input.modifiers, player, selection);
        } else if input.resp.clicked()
            && let Some(p) = input.resp.interact_pointer_pos()
        {
            self.click(&cx, p, input.modifiers, player, selection);
        }

        // Live preview of the gesture.
        let released = !input.resp.dragged_by(egui::PointerButton::Primary) && !primary_started;
        let mut live = self.drag_update(ui, &cx, input.pointer, player, selection);
        #[cfg(test)]
        if !matches!(self.drag, Drag::None) {
            self.trace.push(LiveTrace::of(&live));
        }
        if released && let Some(a) = self.release(base, &mut live) {
            action = Some(a);
        }
        self.follow_playhead(player, &cx);

        // ---- Drawing (the preview while a gesture is live) ----------------------
        // On the release frame `live.preview` still holds the result (the
        // action carries a copy): drawing `base` here showed the item at its
        // old place for a frame, until the edit landed.
        let project = live.preview.as_ref().unwrap_or(base);
        #[cfg(test)]
        self.drawn.push(project.clone());
        self.motion.set_selection(selection);
        let layout = self.layout(project, area.body);
        if let Some(a) = self.paint_rows(ui, &cx, &painter, project, &layout, selection, thumbs, waveforms) {
            action = Some(a);
        }
        self.paint_overlays(&cx, &painter, &live);
        if let Some(a) = self.drop_targets(&cx, &input.resp, &painter, &layout, input.hover) {
            action = Some(a);
        }
        self.paint_playhead(&cx, &painter);
        let corner = Rect::from_min_max(full.min, area.ruler.left_bottom());
        self.height_control(ui, theme, corner);
        self.was_dragging = dragging || !matches!(self.drag, Drag::None);
        if action.is_some() {
            self.row_motion.edited(now);
        }
        self.motion.end(ui.ctx());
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

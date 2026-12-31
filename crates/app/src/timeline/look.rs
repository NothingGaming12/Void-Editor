//! The timeline's look (docs/design-system.md, section 15): the colours of a
//! clip or block in each state, pixel snapping for crisp edges and
//! hairlines, and the timeline's own motion (hover and selection fades, rows
//! growing and shrinking, eased keyboard zoom, playhead / marker / drop
//! hover). Motion is UI state only, stepped with the frame's time, and asks
//! for repaints only while something moves.

use super::*;
use crate::design::tokens::{Easing, dur};
use crate::theme::mix;
use egui::Color32;

/// How far a clip or block's body mixes towards its kind's colour lives in
/// the theme (`clip_fill_mix`); these are the rest of the recipe.
/// The label band's share of the kind colour (a touch brighter than the body).
const STRIPE_H: f32 = 2.0;
/// How much a selected clip's body leans towards the accent.
const SELECTED_BODY_MIX: f32 = 0.16;
/// How much hover lifts a body towards `text`.
const HOVER_BODY_MIX: f32 = 0.08;
/// Muted / not soloed clips mix this far back into the lanes.
const DIM_MIX: f32 = 0.55;

/// Colours of one clip or block, already blended for its hover, selection
/// and muted state (so a state costs no extra shape).
#[derive(Clone, Copy)]
pub(super) struct Paint {
    pub(super) body: Color32,
    /// The label band across the top (light text reads on it at 4.5:1).
    pub(super) band: Color32,
    /// The full-colour stripe along the top (the accent while selected).
    pub(super) stripe: Color32,
    pub(super) label: Color32,
    /// Lines over the body: fade and speed curves.
    pub(super) line: Color32,
    pub(super) border: Color32,
    pub(super) border_w: f32,
    /// The kind's own colour (curves, waveforms), dimmed with the clip.
    pub(super) ink: Color32,
    /// The states it was mixed for, and the colour of a selected clip's halo.
    pub(super) hover: f32,
    pub(super) selected: f32,
    pub(super) halo: Color32,
}

/// The paint of a clip or block of `kind`: `hover` and `selected` are 0..1
/// (faded), `dim` is set for muted or not-soloed audio.
pub(super) fn paint(theme: &Theme, kind: ClipKind, hover: f32, selected: f32, dim: bool) -> Paint {
    let r = &theme.roles;
    let kind_color = theme.clip_color(kind);
    let mut body = theme.clip_fill(kind);
    body = mix(body, r.text, HOVER_BODY_MIX * hover);
    body = mix(body, r.selection, SELECTED_BODY_MIX * selected);
    // Selected: the band takes the accent's deep fill (light text keeps 5:1 on it).
    let mut band = mix(theme.clip_band(kind), r.text, HOVER_BODY_MIX * hover);
    band = mix(band, theme.primary(), selected);
    let mut stripe = mix(kind_color, r.selection, selected);
    let mut label = r.on_fill;
    let idle_border = mix(r.clip_border, r.clip_hover, hover);
    let mut border = mix(idle_border, r.selection, selected);
    let mut ink = kind_color;
    if dim {
        body = mix(body, r.lanes, DIM_MIX);
        band = mix(band, r.lanes, DIM_MIX);
        stripe = mix(stripe, r.lanes, DIM_MIX);
        // A dimmed band is pale on a light theme: dark text reads on it, not light.
        let dim = if theme.black_and_white { 0.0 } else { 0.35 };
        label = if theme.light { r.text } else { mix(label, r.lanes, dim) };
        border = mix(border, r.lanes, 0.4);
        ink = mix(ink, r.lanes, DIM_MIX);
    }
    // Lines drawn over the body (fades, speed curves): the label's ink, or
    // dark on the pale body of a light theme.
    let line = if theme.light { r.text } else { label };
    let border_w = 1.0 + (theme.selection_width - 1.0) * selected;
    Paint { body, band, stripe, label, line, border, border_w, ink, hover, selected, halo: r.selection }
}

/// The top of a clip or block: the kind's stripe and the label band under
/// it, `band_h` tall in all, as one mesh (one shape).
pub(super) fn header(painter: &egui::Painter, rect: Rect, band_h: f32, look: &Paint) {
    let ppp = painter.pixels_per_point();
    if crate::looks::is_pixel() && band_h <= 0.0 {
        return;
    }
    if crate::looks::is_own() {
        // One band with the clip's round top corners; `finish` lights its edge.
        let bottom = crate::pixels::round((rect.top() + band_h).min(rect.bottom()), ppp);
        let r = radius().nw.min((rect.width() / 2.0) as u8);
        let round = CornerRadius { nw: r, ne: r, sw: 0, se: 0 };
        // A selected clip's band is the accent: not a button for that.
        painter.add(crate::looks::real_colour(rect.with_max_y(bottom), round, look.band));
        return;
    }
    let s = stripe(rect, ppp);
    let bottom = crate::pixels::round((rect.top() + band_h).min(rect.bottom()), ppp);
    let mut mesh = egui::Mesh::default();
    mesh.add_colored_rect(s, look.stripe);
    if bottom > s.bottom() {
        mesh.add_colored_rect(
            Rect::from_min_max(Pos2::new(rect.left(), s.bottom()), Pos2::new(rect.right(), bottom)),
            look.band,
        );
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// `rect` with its left and right edges on whole physical pixels (clips and
/// blocks: a soft, anti-aliased edge every few pixels looks blurry). Drawing
/// only; hit-testing keeps the exact times.
pub(super) fn crisp_x(rect: Rect, ppp: f32) -> Rect {
    let (l, r) = (crate::pixels::round(rect.left(), ppp), crate::pixels::round(rect.right(), ppp));
    Rect::from_min_max(Pos2::new(l, rect.top()), Pos2::new(r.max(l + 1.0 / ppp), rect.bottom()))
}

/// A vertical hairline `width_px` physical pixels wide at `x`, from `y0` to
/// `y1`, both edges on pixel boundaries (one quad, no anti-aliased smear).
pub(super) fn vline(painter: &egui::Painter, x: f32, y0: f32, y1: f32, width_px: f32, color: Color32) {
    let ppp = painter.pixels_per_point();
    let c = crate::pixels::stroke_center(x, width_px, ppp);
    let half = width_px / ppp / 2.0;
    painter.rect_filled(Rect::from_min_max(Pos2::new(c - half, y0), Pos2::new(c + half, y1)), 0.0, color);
}

/// A horizontal hairline (see [`vline`]).
pub(super) fn hline(painter: &egui::Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    let ppp = painter.pixels_per_point();
    let c = crate::pixels::stroke_center(y, 1.0, ppp);
    let half = 0.5 / ppp;
    painter.rect_filled(Rect::from_min_max(Pos2::new(x0, c - half), Pos2::new(x1, c + half)), 0.0, color);
}

/// The trim edge under the pointer: a 2 px bar just inside `edge` of `rect`.
pub(super) fn edge_handle(painter: &egui::Painter, rect: Rect, edge: Edge, color: Color32) {
    let ppp = painter.pixels_per_point();
    let w = crate::pixels::round(2.0, ppp).max(1.0 / ppp);
    let (x0, x1) = match edge {
        Edge::Start => (rect.left() + 1.0 / ppp, rect.left() + 1.0 / ppp + w),
        Edge::End => (rect.right() - 1.0 / ppp - w, rect.right() - 1.0 / ppp),
    };
    let bar = Rect::from_min_max(Pos2::new(x0, rect.top() + 3.0), Pos2::new(x1, rect.bottom() - 3.0));
    painter.rect_filled(bar, 0.0, color);
}

/// The stripe along the top of a clip or block's `rect`.
pub(super) fn stripe(rect: Rect, ppp: f32) -> Rect {
    let h = crate::pixels::round(STRIPE_H, ppp).max(1.0 / ppp);
    Rect::from_min_max(rect.min, Pos2::new(rect.right(), (rect.top() + h).min(rect.bottom())))
}

/// A label that fits in `max_w`: elided with an ellipsis rather than cut
/// through a letter. One galley, cached by egui like any text.
pub(super) fn label_galley(
    painter: &egui::Painter,
    text: String,
    font: FontId,
    color: Color32,
    max_w: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(0.0));
    painter.layout_job(job)
}

/// The edge of a clip or block, drawn last: an outline in the state's colour,
/// or the look's own light on its rim.
pub(super) fn finish(painter: &egui::Painter, rect: Rect, radius: CornerRadius, look: &Paint) {
    use crate::looks::LookId;
    match crate::looks::current() {
        LookId::LiquidGlass if rect.width() >= 10.0 => {
            crate::looks::glass::clip_light(painter, rect, look.hover, look.selected, look.halo);
        }
        LookId::FrutigerAero if rect.width() >= 10.0 => {
            crate::looks::aero::clip_light(painter, rect, look.hover, look.selected, look.halo);
        }
        LookId::CozyPixel => crate::looks::pixel::clip_edge(painter, rect, look.border, look.selected),
        _ => {
            painter.rect_stroke(rect, radius, Stroke::new(look.border_w, look.border), StrokeKind::Inside);
        }
    }
}

/// The corner radius of clips and blocks.
pub(super) fn radius() -> CornerRadius {
    if let Some(r) = crate::looks::clip_radius() {
        return CornerRadius::same(r);
    }
    crate::design::tokens::radius::corners(crate::design::tokens::radius::XS)
}

/// A value easing from `from` to `to` since `start` (timeline motion).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Tween {
    from: f32,
    pub(super) to: f32,
    start: f64,
}

impl Tween {
    /// Settled at `v`.
    pub(super) fn at(v: f32) -> Self {
        Self { from: v, to: v, start: f64::NEG_INFINITY }
    }

    pub(super) fn value(&self, now: f64, duration: f32) -> f32 {
        let f = ((now - self.start) as f32 / duration).clamp(0.0, 1.0);
        if f >= 1.0 { self.to } else { self.from + (self.to - self.from) * Easing::STANDARD.at(f) }
    }

    pub(super) fn moving(&self, now: f64, duration: f32) -> bool {
        now - self.start < duration as f64 && self.from != self.to
    }

    /// Head for `target` from wherever the value is now.
    pub(super) fn set(&mut self, target: f32, now: f64, duration: f32) {
        if target != self.to {
            *self = Self { from: self.value(now, duration), to: target, start: now };
        }
    }
}

/// Rows that grow or shrink (the shake lane appearing, a blur sub-lane
/// added, a new track): their animated heights. Changes made during a
/// gesture, on the frame after it, or with Reduce animations jump, so a
/// released drag never shows a row at an old height.
#[derive(Default)]
pub(super) struct RowMotion {
    init: bool,
    pub(super) shake: Tween,
    pub(super) blur: Tween,
    /// Tracks of the last frame, and when new ones appeared.
    known: Vec<TrackId>,
    grow: Vec<(TrackId, f64)>,
    now: f64,
    /// When the timeline last handed out an edit: the rows it changes land
    /// a frame or more later and must jump too (a release never animates
    /// rows under the pointer). Cleared once a change arrives, or after 1 s.
    edit_at: Option<f64>,
}

impl RowMotion {
    /// The project's rows this frame; `jump` = no animation (a gesture is
    /// live or just ended, Reduce animations, a bench run).
    pub(super) fn update(&mut self, project: &Project, now: f64, jump: bool) {
        self.now = now;
        let shake = if project.shakes.is_empty() { 0.0 } else { shake_lane_h() };
        let blur = blur_lane_h() * project.blur_lanes().max(1) as f32;
        let same_tracks = self.known.len() == project.tracks.len()
            && self.known.iter().zip(project.tracks.iter()).all(|(a, t)| *a == t.id);
        let changed = !same_tracks || shake != self.shake.to || blur != self.blur.to;
        let after_edit = self.edit_at.is_some_and(|at| now - at < 1.0);
        if changed || !after_edit {
            self.edit_at = None;
        }
        if !self.init || jump || (changed && after_edit) {
            self.init = true;
            self.shake = Tween::at(shake);
            self.blur = Tween::at(blur);
            self.grow.clear();
        } else {
            self.shake.set(shake, now, dur::MAX);
            self.blur.set(blur, now, dur::MAX);
            if !same_tracks {
                for t in project.tracks.iter().filter(|t| !self.known.contains(&t.id)) {
                    self.grow.push((t.id, now));
                }
            }
        }
        if !same_tracks {
            self.known = project.tracks.iter().map(|t| t.id).collect();
        }
        self.grow.retain(|(_, since)| now - since < dur::MAX as f64);
    }

    /// The timeline returned an edit this frame (see `edit_at`).
    pub(super) fn edited(&mut self, now: f64) {
        self.edit_at = Some(now);
    }

    /// Height of the shake lane for a project whose lane is `target` high.
    pub(super) fn shake_h(&self, target: f32) -> f32 {
        if self.shake.to == target { self.shake.value(self.now, dur::MAX) } else { target }
    }

    pub(super) fn blur_h(&self, target: f32) -> f32 {
        if self.blur.to == target { self.blur.value(self.now, dur::MAX) } else { target }
    }

    /// 0..1: how far a new track has grown in (1 for every other track).
    pub(super) fn track_f(&self, id: TrackId) -> f32 {
        self.grow
            .iter()
            .find(|(t, _)| *t == id)
            .map_or(1.0, |(_, since)| Easing::STANDARD.at(((self.now - since) as f32 / dur::MAX).clamp(0.0, 1.0)))
    }

    pub(super) fn moving(&self) -> bool {
        !self.grow.is_empty() || self.shake.moving(self.now, dur::MAX) || self.blur.moving(self.now, dur::MAX)
    }
}

/// An eased change of zoom and scroll (keyboard zoom, zoom to fit):
/// `anchor` = a time kept at the same x (the playhead), else the scroll
/// eases too. Wheel, pinch or middle-drag input cancels it where it is.
#[derive(Clone, Copy)]
pub(super) struct ZoomMotion {
    pub(super) from: (f32, f64),
    pub(super) to: (f32, f64),
    pub(super) anchor: Option<(f64, f32)>,
    /// Set on the first frame it is stepped (the command has no clock).
    pub(super) start: Option<f64>,
}

impl ZoomMotion {
    /// `(px_per_sec, scroll)` at `now`, and whether it is done.
    pub(super) fn step(&mut self, now: f64) -> ((f32, f64), bool) {
        let start = *self.start.get_or_insert(now);
        let f = ((now - start) as f32 / dur::MOVE).clamp(0.0, 1.0);
        if f >= 1.0 {
            return (self.to, true);
        }
        let e = Easing::STANDARD.at(f);
        let px = (self.from.0.ln() + (self.to.0.ln() - self.from.0.ln()) * e).exp();
        let scroll = match self.anchor {
            Some((t, x_off)) => (t - (x_off / px) as f64).max(0.0),
            None => self.from.1 + (self.to.1 - self.from.1) * e as f64,
        };
        ((px, scroll), false)
    }
}

/// Hover and selection fades of clips, blocks and transitions, and the
/// smaller hovers (playhead, marker, drop line).
#[derive(Default)]
pub(super) struct Motion {
    now: f64,
    reduce: bool,
    /// The item under the pointer and since when.
    hover: Option<(ClipId, f64)>,
    /// The item the pointer left, when, and how lit it was then.
    unhover: Option<(ClipId, f64, f32)>,
    sel_last: BTreeSet<ClipId>,
    sel_from: BTreeSet<ClipId>,
    sel_since: f64,
    sel_init: bool,
    pub(super) playhead: Tween,
    /// The marker under the pointer (index) and its fade.
    pub(super) marker: (Option<usize>, Tween),
    pub(super) drop: Tween,
    /// Set by reads that are still moving; the frame asks for a repaint.
    busy: std::cell::Cell<bool>,
}

impl Motion {
    pub(super) fn begin(&mut self, ctx: &egui::Context) {
        self.now = ctx.input(|i| i.time);
        self.reduce = crate::design::effects(ctx).reduce_motion;
        self.busy.set(false);
    }

    pub(super) fn now(&self) -> f64 {
        self.now
    }

    pub(super) fn reduce(&self) -> bool {
        self.reduce
    }

    fn eased(&self, since: f64, duration: f32) -> f32 {
        if self.reduce {
            return 1.0;
        }
        let f = ((self.now - since) as f32 / duration).clamp(0.0, 1.0);
        if f < 1.0 {
            self.busy.set(true);
        }
        Easing::STANDARD.at(f)
    }

    /// A tween's value now (jumps with Reduce animations); marks the frame busy while it moves.
    pub(super) fn tween(&self, t: &Tween, duration: f32) -> f32 {
        if self.reduce {
            return t.to;
        }
        if t.moving(self.now, duration) {
            self.busy.set(true);
        }
        t.value(self.now, duration)
    }

    /// The item under the pointer this frame (`None` while a gesture runs).
    pub(super) fn set_hover(&mut self, id: Option<ClipId>) {
        if self.hover.map(|(h, _)| h) == id {
            return;
        }
        if let Some((old, _)) = self.hover {
            let lit = self.hover_of(old);
            self.unhover = Some((old, self.now, lit));
        }
        self.hover = id.map(|id| (id, self.now));
    }

    /// 0..1: how hovered item `id` looks.
    pub(super) fn hover_of(&self, id: ClipId) -> f32 {
        match (self.hover, self.unhover) {
            (Some((h, since)), _) if h == id => self.eased(since, dur::MOVE),
            (_, Some((u, since, lit))) if u == id => lit * (1.0 - self.eased(since, dur::MOVE)),
            _ => 0.0,
        }
    }

    /// Note the selection this frame is drawn with (allocates only when it changed).
    pub(super) fn set_selection(&mut self, selection: &BTreeSet<ClipId>) {
        if !self.sel_init {
            self.sel_init = true;
            self.sel_last = selection.clone();
            self.sel_from = selection.clone();
            self.sel_since = f64::NEG_INFINITY;
        } else if *selection != self.sel_last {
            self.sel_from = std::mem::replace(&mut self.sel_last, selection.clone());
            self.sel_since = self.now;
        }
    }

    /// 0..1: how selected item `id` looks (fading in or out after a change).
    pub(super) fn selected_of(&self, id: ClipId, selected: bool) -> f32 {
        if self.sel_from.contains(&id) == selected {
            return selected as u8 as f32;
        }
        let f = self.eased(self.sel_since, dur::MOVE);
        if selected { f } else { 1.0 - f }
    }

    /// Ask for the next frame if anything read this frame is still moving.
    pub(super) fn end(&self, ctx: &egui::Context) {
        if self.busy.get() {
            ctx.request_repaint();
        }
    }

    pub(super) fn mark_busy(&self) {
        self.busy.set(true);
    }
}

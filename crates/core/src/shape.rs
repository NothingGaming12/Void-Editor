//! Shapes and callouts: vector shapes drawn over the video, for highlighting
//! things in tutorials and gameplay.
//!
//! A shape is an ordinary clip on a video track with `stream == Shape`, no
//! file and any length (like a text clip, so it is selected, copied, split,
//! trimmed and moved like every other block). Its geometry is two points in
//! **canvas fractions**: the corners of a box, or the ends of a line/arrow.
//! Lengths (outline width, radius, shadow) are in project-frame pixels, as
//! for text. In and Out presets reuse the text mechanism
//! ([`Clip::fold_anims`]); no keyframes.
//!
//! [`Clip::shape_at`] is the one function the preview and the export call: it
//! folds the presets in and returns what to draw at that instant.

use crate::project::{Clip, ClipId, Project, StreamRef, TrackKind};
use crate::text::{AnimKind, Rgba, TextAnim};
use crate::time::Time;
use serde::{Deserialize, Serialize};

/// Length of a new shape clip.
pub const DEFAULT_SHAPE_SECONDS: f64 = 4.0;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShapeKind {
    #[default]
    Rectangle,
    RoundedRect,
    Ellipse,
    Line,
    /// A line with an arrowhead at the end (and optionally at the start).
    Arrow,
    /// A box that dims everything outside it (spotlight).
    Highlight,
}

impl ShapeKind {
    pub const ALL: [ShapeKind; 6] = [
        ShapeKind::Rectangle,
        ShapeKind::RoundedRect,
        ShapeKind::Ellipse,
        ShapeKind::Line,
        ShapeKind::Arrow,
        ShapeKind::Highlight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ShapeKind::Rectangle => "Rectangle",
            ShapeKind::RoundedRect => "Rounded rectangle",
            ShapeKind::Ellipse => "Ellipse",
            ShapeKind::Line => "Line",
            ShapeKind::Arrow => "Arrow",
            ShapeKind::Highlight => "Highlight box",
        }
    }

    /// Lines and arrows have two end points; the others a box.
    pub fn is_line(self) -> bool {
        matches!(self, ShapeKind::Line | ShapeKind::Arrow)
    }

    /// Whether the corner radius applies.
    pub fn has_radius(self) -> bool {
        matches!(self, ShapeKind::RoundedRect | ShapeKind::Highlight)
    }

    /// Whether the fill colour applies (lines have none; a highlight dims).
    pub fn has_fill(self) -> bool {
        matches!(self, ShapeKind::Rectangle | ShapeKind::RoundedRect | ShapeKind::Ellipse)
    }
}

/// A drop shadow behind a shape.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShapeShadow {
    /// Offset in pixels (+x right, +y down).
    pub dx: f32,
    pub dy: f32,
    /// Softness in pixels.
    pub blur: f32,
    pub color: Rgba,
}

impl Default for ShapeShadow {
    fn default() -> Self {
        Self { dx: 4.0, dy: 6.0, blur: 10.0, color: [0, 0, 0, 160] }
    }
}

/// How a shape looks. Every field has a default, so any file can leave some out.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShapeStyle {
    /// Fill colour with alpha (alpha 0 = none).
    pub fill: Rgba,
    /// Outline colour with alpha; for lines and arrows, the stroke itself.
    pub outline: Rgba,
    /// Outline thickness in pixels (0 = none).
    pub outline_width: f32,
    /// Corner radius as a fraction of the shorter half-side (0 sharp, 1 a pill).
    pub radius: f32,
    pub shadow: Option<ShapeShadow>,
    /// Arrows: a head at the start too.
    pub both_ends: bool,
    /// Highlight box: how dark everything outside is (0 nothing, 1 black).
    pub dim: f32,
}

impl ShapeStyle {
    pub const MAX_WIDTH: f32 = 400.0;

    pub fn clamped(mut self) -> Self {
        let fin = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        self.outline_width = fin(self.outline_width, 0.0, Self::MAX_WIDTH, 6.0);
        self.radius = fin(self.radius, 0.0, 1.0, 0.25);
        self.dim = fin(self.dim, 0.0, 1.0, 0.6);
        self.shadow = self.shadow.map(|s| ShapeShadow {
            dx: fin(s.dx, -400.0, 400.0, 0.0),
            dy: fin(s.dy, -400.0, 400.0, 0.0),
            blur: fin(s.blur, 0.0, 200.0, 0.0),
            color: s.color,
        });
        self
    }
}

impl Default for ShapeStyle {
    fn default() -> Self {
        Self {
            fill: [0, 0, 0, 0],
            outline: [255, 59, 48, 255],
            outline_width: 6.0,
            radius: 0.25,
            shadow: None,
            both_ends: false,
            dim: 0.6,
        }
    }
}

/// The content of a shape clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShapeClip {
    pub kind: ShapeKind,
    /// Box corner or line start, in canvas fractions (0..1 = the frame).
    pub a: [f32; 2],
    /// The opposite corner or the line end (the arrowhead).
    pub b: [f32; 2],
    #[serde(default)]
    pub style: ShapeStyle,
    #[serde(default, skip_serializing_if = "TextAnim::is_none")]
    pub anim_in: TextAnim,
    #[serde(default, skip_serializing_if = "TextAnim::is_none")]
    pub anim_out: TextAnim,
}

impl ShapeClip {
    /// A new shape of `kind` in the middle of the frame.
    pub fn new(kind: ShapeKind) -> Self {
        let (a, b) = if kind.is_line() { ([0.3, 0.5], [0.7, 0.5]) } else { ([0.35, 0.35], [0.65, 0.65]) };
        let mut style = ShapeStyle::default();
        match kind {
            ShapeKind::RoundedRect => style.radius = 0.3,
            ShapeKind::Highlight => style.outline_width = 3.0,
            _ => {}
        }
        Self { kind, a, b, style, anim_in: TextAnim::NONE, anim_out: TextAnim::NONE }
    }

    /// Points within a sane range (hand-edited files), style clamped.
    pub fn clamped(mut self) -> Self {
        for p in [&mut self.a, &mut self.b] {
            for v in p.iter_mut() {
                *v = if v.is_finite() { v.clamp(-2.0, 3.0) } else { 0.5 };
            }
        }
        self.style = self.style.clamped();
        self.anim_in = self.anim_in.clamped();
        self.anim_out = self.anim_out.clamped();
        self
    }

    /// The box `[x, y, w, h]` (normalised: positive size) holding both points.
    pub fn bounds(&self) -> [f32; 4] {
        let (x0, x1) = (self.a[0].min(self.b[0]), self.a[0].max(self.b[0]));
        let (y0, y1) = (self.a[1].min(self.b[1]), self.a[1].max(self.b[1]));
        [x0, y0, x1 - x0, y1 - y0]
    }
}

/// A named, saved look (`settings.toml`): kind, style and presets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShapeStylePreset {
    pub name: String,
    pub kind: ShapeKind,
    #[serde(default)]
    pub style: ShapeStyle,
    #[serde(default)]
    pub anim_in: TextAnim,
    #[serde(default)]
    pub anim_out: TextAnim,
}

impl ShapeStylePreset {
    pub fn from_shape(name: &str, s: &ShapeClip) -> Self {
        Self { name: name.into(), kind: s.kind, style: s.style, anim_in: s.anim_in, anim_out: s.anim_out }
    }

    /// `shape` with this look (the geometry stays; a change between line and
    /// box kinds keeps the points, which both kinds understand).
    pub fn apply(&self, shape: &ShapeClip) -> ShapeClip {
        ShapeClip {
            kind: self.kind,
            style: self.style.clamped(),
            anim_in: self.anim_in,
            anim_out: self.anim_out,
            ..shape.clone()
        }
    }
}

/// What to draw for one shape at one instant.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ShapeDraw {
    pub kind: ShapeKind,
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub style: ShapeStyle,
    /// Clip opacity times the presets' and fades'.
    pub opacity: f32,
    /// Draw progress of a wipe preset: 1 = fully drawn.
    pub reveal: f32,
}

impl Clip {
    /// A shape clip (no file, any length).
    pub fn is_shape(&self) -> bool {
        self.stream == StreamRef::Shape
    }

    /// A clip with no source file: text or a shape.
    pub fn is_synthetic(&self) -> bool {
        matches!(self.stream, StreamRef::Text | StreamRef::Shape)
    }

    /// What a shape clip draws at timeline time `t` (`None` for other clips),
    /// with the In/Out presets folded in: slides offset it, pop scales it
    /// about its centre, fade changes the opacity and wipe the draw progress.
    pub fn shape_at(&self, t: Time) -> Option<ShapeDraw> {
        let shape = self.shape.as_ref().filter(|_| self.is_shape())?;
        let crate::text::Folded { transform: tr, reveal, .. } = self.fold_anims(shape.anim_in, shape.anim_out, t);
        let c = [(shape.a[0] + shape.b[0]) / 2.0, (shape.a[1] + shape.b[1]) / 2.0];
        let place = |p: [f32; 2]| [c[0] + (p[0] - c[0]) * tr.scale + tr.x, c[1] + (p[1] - c[1]) * tr.scale + tr.y];
        let mut style = shape.style;
        // Widths shrink with a pop so the whole shape scales.
        style.outline_width *= tr.scale.max(0.0);
        Some(ShapeDraw {
            kind: shape.kind,
            a: place(shape.a),
            b: place(shape.b),
            style,
            opacity: (tr.opacity * self.fade_opacity(t)).clamp(0.0, 1.0),
            reveal: reveal.clamp(0.0, 1.0),
        })
    }
}

impl Project {
    /// Replace a shape clip's content (clamped). Returns whether it changed;
    /// `false` for clips that aren't shapes.
    pub fn set_shape(&mut self, id: ClipId, shape: ShapeClip) -> bool {
        let shape = shape.clamped();
        let Some(c) = self.clip_mut(id).filter(|c| c.is_shape()) else { return false };
        let changed = c.shape.as_ref() != Some(&shape);
        c.shape = Some(shape);
        changed
    }

    /// Edit every shape among `ids` with `f`, each from its own content (how
    /// a multi-selection changes one field on all of them). Returns whether
    /// anything changed.
    pub fn update_shapes(&mut self, ids: &[ClipId], f: impl Fn(&mut ShapeClip)) -> bool {
        let mut changed = false;
        for t in &mut self.tracks {
            for c in t.clips.iter_mut().filter(|c| c.is_shape() && ids.contains(&c.id)) {
                if let Some(s) = c.shape.as_mut() {
                    let mut n = s.clone();
                    f(&mut n);
                    let n = n.clamped();
                    changed |= *s != n;
                    *s = n;
                }
            }
        }
        changed
    }

    /// Add a shape clip at `at` on the first video track with room at or
    /// above the `video_min`-th (pass 1 to keep V1 for footage), creating
    /// tracks as needed.
    pub fn add_shape(&mut self, shape: ShapeClip, at: Time, duration: Time, video_min: usize) -> ClipId {
        let track = self.free_track(TrackKind::Video, video_min, at, at + duration);
        let id = self.insert_clip(track, crate::project::NO_SOURCE, StreamRef::Shape, at, duration, None);
        if let Some(c) = self.clip_mut(id) {
            c.shape = Some(shape.clamped());
        }
        id
    }

    /// Place copies of `clips` (text and shape clips) so the earliest starts
    /// at `at`, each on the first track with room at or above its own track
    /// (a new one if needed), unlinked, with new ids. Returns the new ids.
    /// Other clips are skipped.
    pub fn paste_synthetic(&mut self, clips: &[(usize, Clip)], at: Time) -> Vec<ClipId> {
        let Some(first) = clips.iter().filter(|(_, c)| c.is_synthetic()).map(|(_, c)| c.start).min() else {
            return vec![];
        };
        let mut out = vec![];
        for (video_index, c) in clips.iter().filter(|(_, c)| c.is_synthetic()) {
            let start = (at + (c.start - first)).max(Time::ZERO);
            let track = self.free_track(TrackKind::Video, *video_index, start, start + c.duration);
            let id = self.insert_clip(track, c.source, c.stream, start, c.duration, None);
            if let Some(n) = self.clip_mut(id) {
                n.text = c.text.clone().map(|mut t| {
                    t.caption_set = 0;
                    t
                });
                n.shape = c.shape.clone();
                n.transform = c.transform;
                n.fade_in = c.fade_in;
                n.fade_out = c.fade_out;
                n.source_in = c.source_in;
            }
            out.push(id);
        }
        out
    }

    /// The shapes on screen at `t`, bottom track first (so later ones are
    /// drawn over earlier ones).
    pub fn shapes_at(&self, t: Time) -> Vec<ShapeDraw> {
        self.tracks_of(TrackKind::Video)
            .filter_map(|tr| tr.clip_at(t))
            .filter_map(|c| c.shape_at(t))
            .filter(|d| d.opacity > 0.0)
            .collect()
    }

    /// The index among video tracks of the track holding clip `id`.
    pub fn video_index_of(&self, id: ClipId) -> Option<usize> {
        self.tracks_of(TrackKind::Video).position(|t| t.clips.iter().any(|c| c.id == id))
    }
}

impl Project {
    #[cfg(test)]
    fn shape_at_any(&self, t: Time) -> bool {
        !self.shapes_at(t).is_empty()
    }
}

impl AnimKind {
    /// Whether a shape can use this preset.
    pub fn for_shapes(self) -> bool {
        Self::SHAPES.contains(&self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Rational;

    fn t(s: f64) -> Time {
        Time::from_seconds(s)
    }

    fn project(shape: ShapeClip) -> (Project, ClipId) {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let id = p.add_shape(shape, t(1.0), t(4.0), 1);
        (p, id)
    }

    fn at(p: &Project, id: ClipId, s: f64) -> ShapeDraw {
        p.clip(id).unwrap().1.shape_at(t(s)).unwrap()
    }

    #[test]
    fn a_shape_is_a_clip_on_an_overlay_track_with_no_file() {
        let (p, id) = project(ShapeClip::new(ShapeKind::Ellipse));
        let (track, c) = p.clip(id).unwrap();
        assert!(c.is_shape() && c.is_synthetic() && !c.is_text());
        assert_eq!(c.source, crate::project::NO_SOURCE);
        assert_eq!(p.tracks_of(TrackKind::Video).position(|t| t.id == track.id), Some(1));
        assert!(p.is_still(c));
        assert!(c.shape_at(t(0.5)).is_some() && c.text_at(t(1.0)).is_none());
    }

    #[test]
    fn nothing_is_drawn_without_shapes_or_outside_them() {
        let p = Project::new(Rational::new(60, 1), 1920, 1080);
        assert!(p.shapes_at(t(1.0)).is_empty());
        let (p, _) = project(ShapeClip::new(ShapeKind::Rectangle));
        assert!(p.shapes_at(t(0.5)).is_empty());
        assert_eq!(p.shapes_at(t(2.0)).len(), 1);
        assert!(p.shapes_at(t(5.0)).is_empty(), "the end is exclusive");
    }

    #[test]
    fn no_animation_is_the_plain_shape() {
        let s = ShapeClip::new(ShapeKind::Rectangle);
        let (p, id) = project(s.clone());
        let d = at(&p, id, 1.0);
        assert_eq!((d.a, d.b, d.opacity, d.reveal), (s.a, s.b, 1.0, 1.0));
        assert_eq!(d.style, s.style);
    }

    #[test]
    fn fade_pop_and_slide_presets() {
        let s = ShapeClip {
            anim_in: TextAnim::new(AnimKind::Fade),
            anim_out: TextAnim::new(AnimKind::Pop),
            ..ShapeClip::new(ShapeKind::Rectangle)
        };
        let (p, id) = project(s);
        assert_eq!(at(&p, id, 1.0).opacity, 0.0);
        assert!((at(&p, id, 1.125).opacity - 0.5).abs() < 1e-3);
        assert_eq!(at(&p, id, 3.0).opacity, 1.0);
        // Pop out scales about the centre: the centre stays put.
        let end = at(&p, id, 5.0 - 1e-3);
        assert!(end.b[0] - end.a[0] < 0.05, "shrinks to nothing");
        let mid = [(end.a[0] + end.b[0]) / 2.0, (end.a[1] + end.b[1]) / 2.0];
        assert!((mid[0] - 0.5).abs() < 1e-3 && (mid[1] - 0.5).abs() < 1e-3);
        // Slide up arrives from below and lands at rest.
        let s = ShapeClip { anim_in: TextAnim::new(AnimKind::SlideUp), ..ShapeClip::new(ShapeKind::Ellipse) };
        let (p, id) = project(s.clone());
        assert!(at(&p, id, 1.0).a[1] > s.a[1], "starts below");
        assert_eq!(at(&p, id, 1.3).a, s.a);
    }

    #[test]
    fn wipe_draws_in_and_undraws_out() {
        let s = ShapeClip {
            anim_in: TextAnim { kind: AnimKind::Wipe, seconds: 1.0, ..TextAnim::NONE },
            anim_out: TextAnim { kind: AnimKind::Wipe, seconds: 1.0, ..TextAnim::NONE },
            ..ShapeClip::new(ShapeKind::Arrow)
        };
        let (p, id) = project(s);
        assert_eq!(at(&p, id, 1.0).reveal, 0.0);
        let mid = at(&p, id, 1.5).reveal;
        assert!(mid > 0.4 && mid < 0.6, "{mid}");
        assert_eq!(at(&p, id, 3.0).reveal, 1.0);
        assert!(at(&p, id, 4.5).reveal < 0.6 && at(&p, id, 4.5).reveal > 0.4);
        assert!(at(&p, id, 5.0 - 1e-3).reveal < 0.01);
    }

    #[test]
    fn presets_share_a_short_clip() {
        let s = ShapeClip {
            anim_in: TextAnim { kind: AnimKind::Fade, seconds: 5.0, ..TextAnim::NONE },
            anim_out: TextAnim { kind: AnimKind::Fade, seconds: 5.0, ..TextAnim::NONE },
            ..ShapeClip::new(ShapeKind::Rectangle)
        };
        let (p, id) = project(s);
        assert!((at(&p, id, 3.0).opacity - 1.0).abs() < 1e-3, "full at the meeting point");
    }

    #[test]
    fn styles_and_points_are_clamped() {
        let s = ShapeStyle { outline_width: -3.0, radius: f32::NAN, dim: 9.0, ..Default::default() }.clamped();
        assert_eq!((s.outline_width, s.radius, s.dim), (0.0, 0.25, 1.0));
        let c = ShapeClip { a: [f32::NAN, 99.0], ..ShapeClip::new(ShapeKind::Line) }.clamped();
        assert_eq!(c.a, [0.5, 3.0]);
    }

    #[test]
    fn multi_edit_changes_one_field_on_each_shape() {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let a = p.add_shape(ShapeClip::new(ShapeKind::Rectangle), t(0.0), t(2.0), 1);
        let b = p.add_shape(ShapeClip::new(ShapeKind::Ellipse), t(0.0), t(2.0), 1);
        assert!(p.set_shape(b, ShapeClip { a: [0.1, 0.1], ..ShapeClip::new(ShapeKind::Ellipse) }));
        assert!(p.update_shapes(&[a, b], |s| s.style.outline_width = 12.0));
        let (sa, sb) = (p.clip(a).unwrap().1.shape.clone().unwrap(), p.clip(b).unwrap().1.shape.clone().unwrap());
        assert_eq!((sa.style.outline_width, sb.style.outline_width), (12.0, 12.0));
        assert_eq!((sa.kind, sb.kind, sb.a), (ShapeKind::Rectangle, ShapeKind::Ellipse, [0.1, 0.1]));
        assert!(!p.update_shapes(&[a, b], |s| s.style.outline_width = 12.0), "no change reports false");
    }

    #[test]
    fn paste_places_copies_keeping_relative_offsets_and_tracks() {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let a = p.add_shape(ShapeClip::new(ShapeKind::Rectangle), t(1.0), t(2.0), 1);
        let b = p.add_shape(ShapeClip::new(ShapeKind::Arrow), t(2.0), t(2.0), 1);
        let copied: Vec<_> =
            [a, b].iter().map(|id| (p.video_index_of(*id).unwrap(), p.clip(*id).unwrap().1.clone())).collect();
        let new = p.paste_synthetic(&copied, t(10.0));
        assert_eq!(new.len(), 2);
        let starts: Vec<_> = new.iter().map(|id| p.clip(*id).unwrap().1.start).collect();
        assert_eq!(starts, vec![t(10.0), t(11.0)]);
        assert!(new.iter().all(|id| *id != a && *id != b));
        assert_eq!(p.clip(new[1]).unwrap().1.shape.as_ref().unwrap().kind, ShapeKind::Arrow);
        // Pasting over the originals goes to a free track instead of overlapping.
        let again = p.paste_synthetic(&copied, t(1.0));
        assert_ne!(p.clip(again[0]).unwrap().0.id, p.clip(a).unwrap().0.id);
    }

    #[test]
    fn presets_apply_a_look_and_keep_the_geometry() {
        let src = ShapeClip {
            style: ShapeStyle { outline_width: 20.0, ..Default::default() },
            anim_in: TextAnim::new(AnimKind::Pop),
            ..ShapeClip::new(ShapeKind::Ellipse)
        };
        let preset = ShapeStylePreset::from_shape("Loud", &src);
        let target = ShapeClip { a: [0.1, 0.2], b: [0.3, 0.4], ..ShapeClip::new(ShapeKind::Arrow) };
        let out = preset.apply(&target);
        assert_eq!((out.kind, out.style.outline_width, out.anim_in.kind), (ShapeKind::Ellipse, 20.0, AnimKind::Pop));
        assert_eq!((out.a, out.b), (target.a, target.b));
    }

    #[test]
    fn shapes_split_trim_and_move_like_other_blocks() {
        use crate::edit::Edge;
        let s = ShapeClip {
            anim_in: TextAnim::new(AnimKind::Fade),
            anim_out: TextAnim::new(AnimKind::Pop),
            ..ShapeClip::new(ShapeKind::Rectangle)
        };
        let (mut p, id) = project(s);
        // Split: the first half keeps the In, the second the Out.
        let right = p.split(&[id], t(3.0))[0];
        let (l, r) = (p.clip(id).unwrap().1, p.clip(right).unwrap().1);
        assert_eq!((l.start, l.end(), r.start, r.end()), (t(1.0), t(3.0), t(3.0), t(5.0)));
        assert_eq!(l.shape.as_ref().unwrap().anim_in.kind, AnimKind::Fade);
        assert!(l.shape.as_ref().unwrap().anim_out.is_none());
        assert!(r.shape.as_ref().unwrap().anim_in.is_none());
        assert_eq!(r.shape.as_ref().unwrap().anim_out.kind, AnimKind::Pop);
        // Trims have no source limit: the end grows past any file length.
        p.trim(right, Edge::End, t(500.0), false);
        assert_eq!(p.clip(right).unwrap().1.end(), t(500.0));
        // The head can be trimmed in too, and the shape still draws.
        p.trim(right, Edge::Start, t(10.0), false);
        assert!(p.shape_at_any(t(11.0)));
        // Move keeps everything, on its own track.
        assert!(p.move_clips(&[id], t(5.0), 0, 0));
        assert_eq!(p.clip(id).unwrap().1.start, t(6.0));
        // No transition, no colour grade, no speed for shapes.
        assert!(!p.set_color(&[id], Some(crate::ColorGrade { exposure: 1.0, ..Default::default() })));
        assert!(p.clip(id).unwrap().1.color.is_none());
    }
}

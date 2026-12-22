//! Text clips: what to write and how it looks.
//!
//! A text clip lives on a video track like any other clip (it composites by
//! track order) but has no source file: its picture is rasterized from this
//! description by the `void-text` crate, identically for the preview and the
//! export. Lengths are in project-frame pixels (a 1080p project: 72 px is a
//! 72 px tall line), so a text keeps its look when the project is exported
//! at another size. Colours are straight (non-premultiplied) sRGB RGBA.

use crate::file::Fnv64;
use crate::project::{Clip, Transform};
use crate::time::Time;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// Straight sRGB RGBA, 0–255.
pub type Rgba = [u8; 4];

/// Font used for new text.
pub const DEFAULT_FONT: &str = "JetBrains Mono";

/// Finest a text picture is drawn, in picture pixels per canvas pixel times
/// the output scale (see [`text_detail`]).
pub const MAX_TEXT_DETAIL: f32 = 8.0;

/// How many times finer than the canvas a text clip shown at transform
/// `scale` is rasterized, so scaled-up text stays sharp instead of a small
/// picture stretched by the compositor: 1 up to 100 %, else the scale rounded
/// up to a quarter (a live drag of the Scale field reuses pictures instead of
/// drawing one per value), at most [`MAX_TEXT_DETAIL`]. Taken from the clip's
/// own transform, not an animated one, so an animation reuses one picture.
pub fn text_detail(scale: f32) -> f32 {
    if !scale.is_finite() || scale <= 1.0 {
        return 1.0;
    }
    ((scale * 4.0).ceil() / 4.0).min(MAX_TEXT_DETAIL)
}

/// Length of a new text clip.
pub const DEFAULT_TEXT_SECONDS: f64 = 4.0;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

/// How a text clip looks. Every field has a default, so older files and
/// hand-written ones can leave any out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    /// Font family name (as installed; falls back to the default font when missing).
    pub family: String,
    /// Font size in project-frame pixels.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: Rgba,
    /// Outline thickness in pixels (0 = none), drawn outside the letters.
    pub outline_width: f32,
    pub outline_color: Rgba,
    /// Drop shadow distance in pixels (0 = none, whatever the blur), towards the bottom right.
    pub shadow_distance: f32,
    pub shadow_blur: f32,
    pub shadow_color: Rgba,
    /// Background box behind the text (alpha 0 = none).
    pub box_color: Rgba,
    pub box_padding: f32,
    pub box_radius: f32,
    pub align: TextAlign,
    /// Lines wrap at this fraction of the frame width.
    pub max_width: f32,
    /// Word-by-word highlight (needs the clip's word timings; ignored without).
    pub highlight: Highlight,
    /// Colour of highlighted words.
    pub highlight_color: Rgba,
    /// Words appear one by one as they are spoken (needs the clip's word
    /// timings; without them the whole text shows).
    #[serde(default, skip_serializing_if = "is_false")]
    pub word_reveal: bool,
}

/// How spoken words are picked out in a caption.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Highlight {
    /// Plain text.
    #[default]
    Off,
    /// Only the word being spoken takes the highlight colour.
    Word,
    /// Karaoke: every word spoken so far is filled with the highlight colour.
    Fill,
}

impl TextStyle {
    pub const MIN_SIZE: f32 = 4.0;
    pub const MAX_SIZE: f32 = 1200.0;
    pub const MAX_LENGTH: f32 = 400.0;

    /// Whether the outline is drawn (the Outline tick): a width and a visible colour.
    pub fn outline_on(&self) -> bool {
        self.outline_width > 0.0 && self.outline_color[3] > 0
    }

    /// Whether the drop shadow is drawn (the Shadow tick): a distance and a
    /// visible colour. The blur alone does not switch it on: every new text
    /// keeps a default blur (6) for when the shadow is ticked, and drawing
    /// it at distance 0 showed a dark halo with the tick off.
    pub fn shadow_on(&self) -> bool {
        self.shadow_distance > 0.0 && self.shadow_color[3] > 0
    }

    /// Whether the background box is drawn (the Box tick): a visible colour.
    pub fn box_on(&self) -> bool {
        self.box_color[3] > 0
    }

    /// Values within the ranges the rasterizer supports (hand-edited files).
    pub fn clamped(mut self) -> Self {
        let fin = |x: f32, lo: f32, hi: f32, d: f32| if x.is_finite() { x.clamp(lo, hi) } else { d };
        self.size = fin(self.size, Self::MIN_SIZE, Self::MAX_SIZE, 72.0);
        self.outline_width = fin(self.outline_width, 0.0, Self::MAX_LENGTH, 0.0);
        self.shadow_distance = fin(self.shadow_distance, 0.0, Self::MAX_LENGTH, 0.0);
        self.shadow_blur = fin(self.shadow_blur, 0.0, Self::MAX_LENGTH, 0.0);
        self.box_padding = fin(self.box_padding, 0.0, Self::MAX_LENGTH, 0.0);
        self.box_radius = fin(self.box_radius, 0.0, Self::MAX_LENGTH, 0.0);
        self.max_width = fin(self.max_width, 0.05, 4.0, 0.9);
        self
    }
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            family: DEFAULT_FONT.into(),
            size: 72.0,
            bold: false,
            italic: false,
            color: [255, 255, 255, 255],
            outline_width: 4.0,
            outline_color: [0, 0, 0, 255],
            shadow_distance: 0.0,
            shadow_blur: 6.0,
            shadow_color: [0, 0, 0, 160],
            box_color: [0, 0, 0, 0],
            box_padding: 16.0,
            box_radius: 12.0,
            align: TextAlign::Center,
            max_width: 0.9,
            highlight: Highlight::Off,
            highlight_color: [193, 134, 249, 255],
            word_reveal: false,
        }
    }
}

/// The content of a text clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextClip {
    pub text: String,
    #[serde(default)]
    pub style: TextStyle,
    /// The generated-caption set this clip belongs to (0 = an ordinary text
    /// clip): clips of one set are added, restyled and removed together
    /// ([`crate::Project::add_caption_set`]). Not part of the picture.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub caption_set: u64,
    /// How the text arrives at the start of the clip.
    #[serde(default, skip_serializing_if = "TextAnim::is_none")]
    pub anim_in: TextAnim,
    /// How the text leaves at the end of the clip.
    #[serde(default, skip_serializing_if = "TextAnim::is_none")]
    pub anim_out: TextAnim,
    /// Movement that repeats for as long as the text is shown.
    #[serde(default, skip_serializing_if = "TextLoop::is_none")]
    pub emphasis: TextLoop,
    /// Per-word timings of a generated caption (empty: phrase level only).
    /// Times are in *clip time*: `Clip::source_in` plus the time into the
    /// clip, which the edit operations keep right through splits, trims and
    /// moves (see [`Clip::text_at`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<CaptionWord>,
    /// What is drawn at one instant (typewriter reveal, highlight, blur).
    /// Never saved: [`Clip::text_at`] fills it in for each frame.
    #[serde(skip)]
    pub fx: TextFx,
}

/// One spoken word of a caption: where it sits in the text and when it is said.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptionWord {
    /// Byte range of the word in `TextClip::text`.
    pub from: u32,
    pub to: u32,
    /// When it starts and ends, in clip time (see `TextClip::words`).
    pub start: Time,
    pub end: Time,
}

/// An animation preset for the start or end of a text clip.
/// Stored by name ([`AnimKind::id`]), which never changes once released.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum AnimKind {
    #[default]
    None,
    Fade,
    /// Scales up with a slight overshoot.
    Pop,
    /// Moves towards the left (in: from the right; out: away to the left).
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    /// Letters appear one by one (in) or disappear from the end (out).
    Typewriter,
    BlurIn,
    /// Shapes only: a line or arrow draws itself from start to end, a box
    /// outlines itself (the same `reveal` progress the typewriter uses).
    Wipe,
    /// Grows to its size without an overshoot.
    Scale,
    /// Springs to its size and settles.
    Bounce,
    /// Flickers in with torn slices and split colours (text only).
    Glitch,
    /// Words appear one by one (in) or disappear from the end (out), evenly
    /// over the length. Captions can follow the voice instead
    /// ([`TextStyle::word_reveal`]).
    Words,
    /// From a later version (its name): the text just shows.
    Unknown(&'static str),
}

crate::open_enum::open_enum_serde!(AnimKind);

impl AnimKind {
    /// The presets a shape offers (the text-only ones left out, `Wipe` in).
    pub const SHAPES: [AnimKind; 10] = [
        AnimKind::None,
        AnimKind::Fade,
        AnimKind::Pop,
        AnimKind::Bounce,
        AnimKind::Scale,
        AnimKind::SlideLeft,
        AnimKind::SlideRight,
        AnimKind::SlideUp,
        AnimKind::SlideDown,
        AnimKind::Wipe,
    ];

    /// The presets of text clips.
    pub const ALL: [AnimKind; 13] = [
        AnimKind::None,
        AnimKind::Fade,
        AnimKind::Pop,
        AnimKind::Bounce,
        AnimKind::Scale,
        AnimKind::SlideLeft,
        AnimKind::SlideRight,
        AnimKind::SlideUp,
        AnimKind::SlideDown,
        AnimKind::Typewriter,
        AnimKind::Words,
        AnimKind::BlurIn,
        AnimKind::Glitch,
    ];

    /// The name in project files.
    pub fn id(self) -> &'static str {
        match self {
            AnimKind::None => "None",
            AnimKind::Fade => "Fade",
            AnimKind::Pop => "Pop",
            AnimKind::SlideLeft => "SlideLeft",
            AnimKind::SlideRight => "SlideRight",
            AnimKind::SlideUp => "SlideUp",
            AnimKind::SlideDown => "SlideDown",
            AnimKind::Typewriter => "Typewriter",
            AnimKind::BlurIn => "BlurIn",
            AnimKind::Wipe => "Wipe",
            AnimKind::Scale => "Scale",
            AnimKind::Bounce => "Bounce",
            AnimKind::Glitch => "Glitch",
            AnimKind::Words => "Words",
            AnimKind::Unknown(name) => name,
        }
    }

    /// The preset with this [`AnimKind::id`], if this build has it.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().chain([AnimKind::Wipe]).find(|k| k.id() == id)
    }

    /// Whether [`TextAnim::distance`] applies.
    pub fn is_slide(self) -> bool {
        matches!(self, Self::SlideLeft | Self::SlideRight | Self::SlideUp | Self::SlideDown)
    }

    /// A good length for a new animation of this kind, seconds.
    pub fn default_seconds(self) -> f32 {
        match self {
            AnimKind::Bounce => 0.5,
            AnimKind::Glitch => 0.4,
            AnimKind::Words => 0.8,
            _ => TextAnim::DEFAULT_SECONDS,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AnimKind::None => "None",
            AnimKind::Fade => "Fade",
            AnimKind::Pop => "Pop",
            AnimKind::SlideLeft => "Slide left",
            AnimKind::SlideRight => "Slide right",
            AnimKind::SlideUp => "Slide up",
            AnimKind::SlideDown => "Slide down",
            AnimKind::Typewriter => "Typewriter",
            AnimKind::BlurIn => "Blur",
            AnimKind::Wipe => "Wipe draw",
            AnimKind::Scale => "Scale",
            AnimKind::Bounce => "Bounce",
            AnimKind::Glitch => "Glitch",
            AnimKind::Words => "Word by word",
            AnimKind::Unknown(_) => "Unavailable animation",
        }
    }
}

/// An animation preset and its length.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextAnim {
    pub kind: AnimKind,
    /// Length in seconds.
    pub seconds: f32,
    /// How far a slide travels, as a fraction of the frame.
    #[serde(skip_serializing_if = "is_default_distance")]
    pub distance: f32,
}

fn is_default_distance(v: &f32) -> bool {
    *v == TextAnim::DEFAULT_DISTANCE
}

impl TextAnim {
    pub const DEFAULT_SECONDS: f32 = 0.25;
    pub const MAX_SECONDS: f32 = 5.0;
    pub const DEFAULT_DISTANCE: f32 = 0.15;
    /// Shortest and longest slide (1 = the whole frame).
    pub const DISTANCE: [f32; 2] = [0.02, 1.0];
    pub const NONE: TextAnim =
        TextAnim { kind: AnimKind::None, seconds: Self::DEFAULT_SECONDS, distance: Self::DEFAULT_DISTANCE };

    pub fn new(kind: AnimKind) -> Self {
        Self { kind, seconds: kind.default_seconds(), ..Self::NONE }
    }

    /// Change the kind; a length nobody changed becomes the new kind's default.
    pub fn set_kind(&mut self, kind: AnimKind) {
        if self.seconds == self.kind.default_seconds() {
            self.seconds = kind.default_seconds();
        }
        self.kind = kind;
    }

    pub fn is_none(&self) -> bool {
        self.kind == AnimKind::None
    }

    /// Length within the supported range (hand-edited files).
    pub fn clamped(mut self) -> Self {
        self.seconds = if self.seconds.is_finite() { self.seconds.clamp(0.05, Self::MAX_SECONDS) } else { 0.25 };
        let [near, far] = Self::DISTANCE;
        self.distance = if self.distance.is_finite() { self.distance.clamp(near, far) } else { Self::DEFAULT_DISTANCE };
        self
    }
}

impl Default for TextAnim {
    fn default() -> Self {
        Self::NONE
    }
}

/// A movement that repeats while a text is shown. Stored by name.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum LoopKind {
    #[default]
    None,
    /// Trembles about its place.
    Shake,
    /// Grows and shrinks.
    Pulse,
    /// Hops up and lands.
    Bounce,
    /// Bursts of flicker, torn slices and split colours.
    Glitch,
    /// From a later version (its name): the text stays still.
    Unknown(&'static str),
}

crate::open_enum::open_enum_serde!(LoopKind);

impl LoopKind {
    pub const ALL: [LoopKind; 5] = [Self::None, Self::Shake, Self::Pulse, Self::Bounce, Self::Glitch];

    /// The name in project files.
    pub fn id(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Shake => "Shake",
            Self::Pulse => "Pulse",
            Self::Bounce => "Bounce",
            Self::Glitch => "Glitch",
            Self::Unknown(name) => name,
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown(_) => "Unavailable emphasis",
            known => known.id(),
        }
    }

    /// Repeats per second of a new one.
    pub fn default_hz(self) -> f32 {
        match self {
            Self::Shake => 10.0,
            Self::Pulse | Self::Bounce => 1.5,
            _ => 1.0,
        }
    }
}

/// A repeating movement ([`LoopKind`]), how strong and how fast.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextLoop {
    pub kind: LoopKind,
    /// 0…1.
    pub amount: f32,
    /// Repeats per second.
    pub hz: f32,
}

impl TextLoop {
    pub const DEFAULT_AMOUNT: f32 = 0.5;
    /// Slowest and fastest, repeats per second.
    pub const HZ: [f32; 2] = [0.1, 30.0];
    pub const NONE: TextLoop = TextLoop { kind: LoopKind::None, amount: Self::DEFAULT_AMOUNT, hz: 1.0 };

    pub fn new(kind: LoopKind) -> Self {
        Self { kind, amount: Self::DEFAULT_AMOUNT, hz: kind.default_hz() }
    }

    pub fn is_none(&self) -> bool {
        self.kind == LoopKind::None
    }

    /// Values within the supported range (hand-edited files).
    pub fn clamped(self) -> Self {
        let fin = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        Self {
            amount: fin(self.amount, 0.0, 1.0, Self::DEFAULT_AMOUNT),
            hz: fin(self.hz, Self::HZ[0], Self::HZ[1], self.kind.default_hz()),
            ..self
        }
    }

    /// Fold the movement `s` seconds into the clip into `tr`; returns how
    /// glitched the picture is (0…1). The same `s` always gives the same.
    fn apply(self, s: f64, tr: &mut Transform) -> f32 {
        let TextLoop { kind, amount, hz } = self.clamped();
        let turns = s * hz as f64;
        match kind {
            LoopKind::None | LoopKind::Unknown(_) => {}
            LoopKind::Shake => {
                tr.x += 0.014 * amount * crate::shake::noise(1, 0, turns);
                tr.y += 0.025 * amount * crate::shake::noise(1, 1, turns);
            }
            LoopKind::Pulse => {
                tr.scale *= 1.0 + 0.3 * amount * (0.5 - 0.5 * (turns * std::f64::consts::TAU).cos()) as f32;
            }
            LoopKind::Bounce => {
                // A hop is a parabola: quick at the ground, slow at the top.
                let p = turns.rem_euclid(1.0) as f32;
                tr.y -= 0.16 * amount * 4.0 * p * (1.0 - p);
            }
            LoopKind::Glitch => {
                // One burst per turn, each with its own length.
                let (turn, p) = (turns.floor(), turns.rem_euclid(1.0) as f32);
                if p < 0.3 + 0.3 * unit(turn as i64, 5) {
                    return amount;
                }
            }
        }
        0.0
    }
}

impl Default for TextLoop {
    fn default() -> Self {
        Self::NONE
    }
}

/// Changes of a glitch's pattern per second.
const GLITCH_HZ: f64 = 15.0;

/// A random value in 0…1 for a step, always the same one.
fn unit(step: i64, salt: i64) -> f32 {
    crate::fx::seed_of(step.wrapping_mul(1_000_003).wrapping_add(salt)) as f32 / (1u32 << 24) as f32
}

/// The per-frame look of a text clip that changes the *picture* (as opposed
/// to its placement and opacity, which ride on the transform).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct TextFx {
    /// Only the text before this byte offset is drawn (typewriter).
    pub reveal: Option<u32>,
    /// Byte range drawn in the highlight colour.
    pub highlight: Option<(u32, u32)>,
    /// Blur level 0 (sharp) to [`TextFx::MAX_BLUR`].
    pub blur: u8,
}

impl TextFx {
    pub const MAX_BLUR: u8 = 4;
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !v
}

impl TextClip {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: TextStyle::default(),
            caption_set: 0,
            anim_in: TextAnim::NONE,
            anim_out: TextAnim::NONE,
            emphasis: TextLoop::NONE,
            words: vec![],
            fx: TextFx::default(),
        }
    }

    /// Stable identity of everything that affects the rasterized picture
    /// (not the clip's position, opacity or fades): the cache key.
    pub fn picture_key(&self) -> u64 {
        let mut h = Fnv64::new();
        // Clips of a caption set look like any other clip with this text and
        // style; animation presets and word timings choose *which* picture is
        // drawn (through `fx`), not what one looks like.
        let picture = TextClip {
            caption_set: 0,
            anim_in: TextAnim::NONE,
            anim_out: TextAnim::NONE,
            emphasis: TextLoop::NONE,
            words: vec![],
            fx: TextFx::default(),
            ..self.clone()
        };
        h.write(ron::to_string(&picture).unwrap_or_default().as_bytes());
        h.write(format!("{:?}", self.fx).as_bytes());
        h.finish()
    }
}

/// What an animation does at progress `p` (0 = not arrived, 1 = at rest).
#[derive(Copy, Clone, Debug, PartialEq)]
struct Look {
    opacity: f32,
    scale: f32,
    /// Offset in frame fractions while arriving; negated when leaving.
    dx: f32,
    dy: f32,
    /// Fraction of the letters drawn.
    reveal: f32,
    /// Fraction of the words drawn.
    words: f32,
    blur: u8,
    /// How torn and split the picture is, 0…1.
    glitch: f32,
}

const AT_REST: Look =
    Look { opacity: 1.0, scale: 1.0, dx: 0.0, dy: 0.0, reveal: 1.0, words: 1.0, blur: 0, glitch: 0.0 };

/// What [`Clip::fold_anims`] works out for one frame.
pub(crate) struct Folded {
    /// The clip's transform with offset, scale and opacity folded in.
    pub transform: Transform,
    /// Draw progress of the typewriter or a shape's wipe, 1 = all.
    pub reveal: f32,
    /// Fraction of the words shown.
    pub words: f32,
    pub blur: u8,
    pub glitch: f32,
}

/// Ease-out with a slight overshoot (1 at p = 1, peaks near 1.06).
fn ease_out_back(p: f32) -> f32 {
    const C1: f32 = 1.2;
    let q = p - 1.0;
    1.0 + (C1 + 1.0) * q * q * q + C1 * q * q
}

fn ease_out_cubic(p: f32) -> f32 {
    1.0 - (1.0 - p).powi(3)
}

/// Ease-out that swings past 1 twice, a little less each time.
fn ease_out_bounce(p: f32) -> f32 {
    1.0 - (-5.0 * p).exp() * (1.0 - p) * (3.0 * std::f32::consts::PI * p).cos()
}

fn look(anim: &TextAnim, p: f32) -> Look {
    let p = p.clamp(0.0, 1.0);
    let slide = |mx: f32, my: f32| {
        let away = 1.0 - ease_out_cubic(p);
        // Motion direction (mx, my): it starts a distance back along it.
        Look { dx: -mx * anim.distance * away, dy: -my * anim.distance * away, opacity: (p * 2.5).min(1.0), ..AT_REST }
    };
    match anim.kind {
        AnimKind::None | AnimKind::Unknown(_) => AT_REST,
        AnimKind::Fade => Look { opacity: p * p * (3.0 - 2.0 * p), ..AT_REST },
        AnimKind::Pop => Look { scale: ease_out_back(p).max(0.0), opacity: (p * 4.0).min(1.0), ..AT_REST },
        AnimKind::SlideLeft => slide(-1.0, 0.0),
        AnimKind::SlideRight => slide(1.0, 0.0),
        AnimKind::SlideUp => slide(0.0, -1.0),
        AnimKind::SlideDown => slide(0.0, 1.0),
        AnimKind::Scale => Look { scale: ease_out_cubic(p), opacity: (p * 4.0).min(1.0), ..AT_REST },
        AnimKind::Bounce => Look { scale: ease_out_bounce(p).max(0.0), opacity: (p * 6.0).min(1.0), ..AT_REST },
        AnimKind::Glitch => Look { glitch: 1.0 - 0.7 * p, opacity: (p * 5.0).min(1.0), ..AT_REST },
        AnimKind::Words => Look { words: p, ..AT_REST },
        AnimKind::Typewriter | AnimKind::Wipe => Look { reveal: p, ..AT_REST },
        AnimKind::BlurIn => Look { opacity: p, blur: ((1.0 - p) * TextFx::MAX_BLUR as f32).round() as u8, ..AT_REST },
    }
}

impl TextClip {
    /// Whether every word timing points at a real word of the text.
    pub fn has_word_timing(&self) -> bool {
        !self.words.is_empty()
            && self
                .words
                .iter()
                .all(|w| w.from < w.to && self.text.get(w.from as usize..w.to as usize).is_some() && w.start <= w.end)
    }

    /// The highlighted byte range for clip time `at`, per the style.
    fn highlight_at(&self, at: Time) -> Option<(u32, u32)> {
        if self.style.highlight == Highlight::Off || !self.has_word_timing() {
            return None;
        }
        let w = self.words.iter().rev().find(|w| w.start <= at)?;
        Some(match self.style.highlight {
            Highlight::Word => (w.from, w.to),
            _ => (0, w.to),
        })
    }

    /// Where the text ends while words appear as they are spoken: up to the
    /// word after the last one started at clip time `at` (`None` = all of it).
    fn spoken_until(&self, at: Time) -> Option<u32> {
        if !self.style.word_reveal || !self.has_word_timing() {
            return None;
        }
        match self.words.iter().rposition(|w| w.start <= at) {
            None => Some(0),
            Some(i) => self.words.get(i + 1).map(|w| w.from),
        }
    }

    /// Byte offsets where the words of the text start.
    fn word_starts(&self) -> impl Iterator<Item = u32> + '_ {
        let mut gap = true;
        self.text.char_indices().filter_map(move |(i, c)| {
            let starts = gap && !c.is_whitespace();
            gap = c.is_whitespace();
            starts.then_some(i as u32)
        })
    }

    /// Where the text ends with a fraction `p` (below 1) of its words shown:
    /// the first word is there at once, the last one just before the end.
    fn words_until(&self, p: f32) -> Option<u32> {
        let shown = (p * self.word_starts().count() as f32) as usize + 1;
        self.word_starts().nth(shown)
    }

    /// Whether the picture is ever drawn torn and split ([`Clip::text_effects`]).
    pub fn can_glitch(&self) -> bool {
        self.anim_in.kind == AnimKind::Glitch
            || self.anim_out.kind == AnimKind::Glitch
            || self.emphasis.kind == LoopKind::Glitch
    }

    /// Whether the text needs more than its one plain picture.
    pub fn has_variants(&self) -> bool {
        !self.anim_in.is_none()
            || !self.anim_out.is_none()
            || self.style.highlight != Highlight::Off
            || self.style.word_reveal
    }

    /// Every distinct picture the animation and highlight can ask for, so the
    /// preview can draw them ahead of the playhead. Typewriter reveals are
    /// one per letter; highlights one per word; blur one per level.
    pub fn variants(&self) -> Vec<TextClip> {
        let mut fx: Vec<TextFx> = vec![];
        for a in [self.anim_in, self.anim_out] {
            match a.kind {
                AnimKind::Typewriter => {
                    fx.extend(
                        self.text
                            .char_indices()
                            .skip(1)
                            .map(|(i, _)| TextFx { reveal: Some(i as u32), ..Default::default() }),
                    );
                }
                AnimKind::Words => {
                    fx.extend(self.word_starts().skip(1).map(|i| TextFx { reveal: Some(i), ..Default::default() }))
                }
                AnimKind::BlurIn => fx.extend((1..=TextFx::MAX_BLUR).map(|blur| TextFx { blur, ..Default::default() })),
                _ => {}
            }
        }
        if (self.style.highlight != Highlight::Off || self.style.word_reveal) && self.has_word_timing() {
            for w in &self.words {
                fx.push(TextFx {
                    reveal: self.spoken_until(w.start),
                    highlight: self.highlight_at(w.start),
                    ..Default::default()
                });
            }
        }
        fx.retain(|f| *f != TextFx::default());
        fx.sort_by_key(|f| (f.reveal, f.highlight, f.blur));
        fx.dedup();
        fx.into_iter().map(|fx| TextClip { fx, words: vec![], ..self.clone() }).collect()
    }
}

impl Clip {
    /// The clip's transform at `t` with the In and Out presets folded in
    /// (offset, scale, opacity) and what they do to the picture. Presets share the clip: if both don't fit, each gets its
    /// share. Text and shapes use the same mechanism.
    pub(crate) fn fold_anims(&self, ain: TextAnim, aout: TextAnim, t: Time) -> Folded {
        let mut tr = self.transform;
        let dur = self.duration.0.max(1) as f64;
        let (ain, aout) = (ain.clamped(), aout.clamped());
        let (len_in, len_out) = (
            if ain.is_none() { 0.0 } else { Time::from_seconds(ain.seconds as f64).0 as f64 },
            if aout.is_none() { 0.0 } else { Time::from_seconds(aout.seconds as f64).0 as f64 },
        );
        let k = if len_in + len_out > dur { dur / (len_in + len_out) } else { 1.0 };
        let (len_in, len_out) = (len_in * k, len_out * k);
        let into = (t - self.start).0 as f64;
        let left = (self.end() - t).0 as f64;
        let mut reveal = 1.0f32;
        let (mut words, mut blur, mut glitch) = (1.0f32, 0u8, 0.0f32);
        let mut apply = |l: Look, sign: f32| {
            tr.x += sign * l.dx;
            tr.y += sign * l.dy;
            tr.scale *= l.scale;
            tr.opacity *= l.opacity;
            reveal = reveal.min(l.reveal);
            words = words.min(l.words);
            blur = blur.max(l.blur);
            glitch = glitch.max(l.glitch);
        };
        if len_in > 0.0 && into < len_in {
            apply(look(&ain, (into / len_in) as f32), 1.0);
        }
        if len_out > 0.0 && left < len_out {
            // Leaving mirrors arriving: the same curve run backwards, moving on.
            apply(look(&aout, (left / len_out) as f32), -1.0);
        }
        Folded { transform: tr, reveal, words, blur, glitch }
    }

    /// Seconds into the text at timeline time `t`, on the clock the word
    /// timings use, so a repeating movement runs on through a split.
    fn text_seconds(&self, t: Time) -> f64 {
        (self.source_in + (t - self.start)).as_seconds()
    }

    /// The transform and how glitched the picture is at `t`: the In and Out
    /// presets, then the emphasis.
    fn text_motion(&self, text: &TextClip, t: Time) -> Folded {
        let mut f = self.fold_anims(text.anim_in, text.anim_out, t);
        if !text.emphasis.is_none() {
            f.glitch = f.glitch.max(text.emphasis.apply(self.text_seconds(t), &mut f.transform));
        }
        if f.glitch > 0.0 && unit((self.text_seconds(t) * GLITCH_HZ) as i64, 3) > 0.68 {
            f.transform.opacity *= 1.0 - 0.75 * f.glitch; // flicker
        }
        f
    }

    /// The passes over a text clip's picture at `t` (a glitch), drawn like a
    /// clip's effect stack. `None` almost always: such a layer takes the
    /// plain path.
    pub fn text_effects(&self, t: Time) -> Option<crate::EffectChain> {
        let text = self.text.as_ref().filter(|x| self.is_text() && x.can_glitch())?;
        let amount = self.text_motion(text, t).glitch;
        if amount <= 0.0 {
            return None;
        }
        let mut chain = crate::EffectChain::default();
        chain.push(crate::EffectOp::Glitch { amount, step: (self.text_seconds(t) * GLITCH_HZ).max(0.0) as u32 });
        Some(chain)
    }

    /// What a text clip shows at timeline time `t` (`None` for other clips):
    /// the text to draw, with any typewriter or word reveal, word highlight or
    /// blur level for this instant, and the transform with the animation presets
    /// and the emphasis folded in (offset, scale, opacity). The clip's own fades are *not*
    /// included; callers multiply those in as for any layer.
    ///
    /// This is the one function the preview and the export call, so both draw
    /// the same pictures. Animations that only move, scale or fade the picture
    /// reuse one rasterized bitmap; typewriter, highlight and blur choose among
    /// a few (see [`TextClip::variants`]).
    pub fn text_at(&self, t: Time) -> Option<(Cow<'_, TextClip>, Transform)> {
        let text = self.text.as_ref().filter(|_| self.is_text())?;
        let Folded { transform: tr, reveal, words, blur, .. } = self.text_motion(text, t);
        let mut fx = TextFx { blur, ..TextFx::default() };
        if reveal < 1.0 {
            let n = text.text.chars().count();
            let shown = (reveal * n as f32).floor() as usize;
            fx.reveal = text.text.char_indices().nth(shown).map(|(i, _)| i as u32);
        }
        let at = self.source_in + (t - self.start);
        fx.highlight = text.highlight_at(at);
        // Whichever stops earliest: letters, words, or the voice.
        let words = if words < 1.0 { text.words_until(words) } else { None };
        fx.reveal = [fx.reveal, words, text.spoken_until(at)].into_iter().flatten().min();
        if fx == TextFx::default() {
            return Some((Cow::Borrowed(text), tr));
        }
        Some((Cow::Owned(TextClip { fx, words: vec![], ..text.clone() }), tr))
    }
}

impl Default for TextClip {
    fn default() -> Self {
        Self::new("Text")
    }
}

/// One text picture on screen, for [`unstack`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct TextBox {
    /// Where it is drawn (the clip's transform with its animations folded in).
    pub transform: Transform,
    /// The picture's size in canvas pixels.
    pub size: [f32; 2],
    /// A generated caption (`TextClip::caption_set != 0`).
    pub caption: bool,
}

impl TextBox {
    /// The normalised canvas rectangle `[x, y, w, h]` (as `void_render::native_rect`).
    fn rect(&self, canvas: [u32; 2]) -> [f32; 4] {
        let t = &self.transform;
        let w = self.size[0] / canvas[0].max(1) as f32 * t.scale;
        let h = self.size[1] / canvas[1].max(1) as f32 * t.scale;
        [0.5 + t.x - w / 2.0, 0.5 + t.y - h / 2.0, w, h]
    }
}

/// Two text pictures this close (canvas fractions) are "at the same place".
pub const SAME_PLACE: f32 = 0.02;

/// Keep text pictures that are on screen together from being drawn on top of
/// each other. `boxes` are bottom layer first; a box that overlaps one below
/// it is moved up until it sits just above (or, with no room above, just
/// below) everything it overlapped. Only boxes stacked by accident move: two
/// generated captions (one caption track per speaker), or two texts placed at
/// the same spot. Text a user deliberately overlaps elsewhere stays put.
///
/// Pure, and called by both the preview (`Player::layers`) and the export, so
/// the two agree.
pub fn unstack(boxes: &mut [TextBox], canvas: [u32; 2]) {
    let stacked = |a: &TextBox, b: &TextBox| {
        (a.caption && b.caption)
            || ((a.transform.x - b.transform.x).abs() < SAME_PLACE
                && (a.transform.y - b.transform.y).abs() < SAME_PLACE)
    };
    let hits =
        |a: [f32; 4], b: [f32; 4]| a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3];
    for i in 1..boxes.len() {
        let (placed, rest) = boxes.split_at_mut(i);
        let me = &mut rest[0];
        let blockers: Vec<[f32; 4]> = placed
            .iter()
            .filter(|b| stacked(b, me))
            .map(|b| b.rect(canvas))
            .filter(|r| hits(*r, me.rect(canvas)))
            .collect();
        if blockers.is_empty() {
            continue;
        }
        let h = me.rect(canvas)[3];
        // Above everything it overlapped, if that stays on the canvas.
        let top = blockers.iter().map(|r| r[1]).fold(f32::MAX, f32::min);
        let mut y = top - h / 2.0 - 0.5;
        if top - h < 0.0 {
            let bottom = blockers.iter().map(|r| r[1] + r[3]).fold(f32::MIN, f32::max);
            y = bottom + h / 2.0 - 0.5;
        }
        // Then clear of any other picture it now lands on (a third caption).
        for _ in 0..placed.len() {
            me.transform.y = y;
            let r = me.rect(canvas);
            let Some(b) = placed.iter().filter(|b| stacked(b, me)).map(|b| b.rect(canvas)).find(|b| hits(*b, r)) else {
                break;
            };
            y = b[1] - h / 2.0 - 0.5;
        }
        me.transform.y = y;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caption(y: f32, w: f32, h: f32) -> TextBox {
        TextBox { transform: Transform { y, ..Transform::IDENTITY }, size: [w, h], caption: true }
    }

    #[test]
    fn two_captions_on_screen_together_are_not_drawn_on_top_of_each_other() {
        let canvas = [1920, 1080];
        // Two caption tracks (one per speaker), same style and place.
        let mut b = [caption(0.32, 800.0, 90.0), caption(0.32, 500.0, 90.0)];
        unstack(&mut b, canvas);
        let (r0, r1) = (b[0].rect(canvas), b[1].rect(canvas));
        assert_eq!(b[0].transform.y, 0.32, "the lower track keeps its place");
        assert!(r1[1] + r1[3] <= r0[1] + 1e-6, "the upper one sits above: {r0:?} {r1:?}");
        assert!((r1[1] + r1[3] - r0[1]).abs() < 1e-4, "just above, not far away");
        // A third goes above both.
        let mut b = [caption(0.32, 800.0, 90.0), caption(0.32, 500.0, 90.0), caption(0.32, 300.0, 90.0)];
        unstack(&mut b, canvas);
        let rs: Vec<_> = b.iter().map(|b| b.rect(canvas)).collect();
        for i in 0..3 {
            for j in i + 1..3 {
                let (a, c) = (rs[i], rs[j]);
                assert!(a[1] >= c[1] + c[3] - 1e-4 || c[1] >= a[1] + a[3] - 1e-4, "{rs:?}");
            }
        }
    }

    #[test]
    fn unstacking_leaves_separate_and_deliberate_text_alone() {
        let canvas = [1920, 1080];
        // Not overlapping: nothing moves.
        let mut b = [caption(0.32, 800.0, 90.0), caption(-0.3, 800.0, 90.0)];
        unstack(&mut b, canvas);
        assert_eq!((b[0].transform.y, b[1].transform.y), (0.32, -0.3));
        // A title partly over a caption, placed on purpose: nothing moves.
        let title =
            TextBox { transform: Transform { y: 0.2, ..Transform::IDENTITY }, size: [1600.0, 400.0], caption: false };
        let mut b = [caption(0.32, 800.0, 90.0), title];
        unstack(&mut b, canvas);
        assert_eq!(b[1].transform.y, 0.2);
        // Two plain texts at the same spot do move; one at the top edge goes below.
        let at =
            |y| TextBox { transform: Transform { y, ..Transform::IDENTITY }, size: [400.0, 100.0], caption: false };
        let mut b = [at(-0.45), at(-0.45)];
        unstack(&mut b, canvas);
        assert!(b[1].transform.y > -0.45 && b[1].rect(canvas)[1] >= 0.0, "{b:?}");
    }

    #[test]
    fn text_detail_follows_scale_up_in_quarters_and_is_capped() {
        assert_eq!(text_detail(0.5), 1.0, "shrunk text: drawn at canvas size");
        assert_eq!(text_detail(1.0), 1.0);
        assert_eq!(text_detail(1.1), 1.25);
        assert_eq!(text_detail(2.0), 2.0);
        assert_eq!(text_detail(3.6), 3.75);
        assert_eq!(text_detail(10.0), MAX_TEXT_DETAIL);
        assert_eq!(text_detail(f32::NAN), 1.0);
        // Never coarser than the scale it is shown at (up to the cap).
        for s in (100..=800).map(|i| i as f32 / 100.0) {
            assert!(text_detail(s) >= s && text_detail(s) - s < 0.25, "{s}");
        }
    }

    #[test]
    fn picture_key_follows_content_and_style() {
        let a = TextClip::new("hello");
        let mut b = a.clone();
        assert_eq!(a.picture_key(), b.picture_key());
        b.style.color = [255, 0, 0, 255];
        assert_ne!(a.picture_key(), b.picture_key());
        b = a.clone();
        b.text.push('!');
        assert_ne!(a.picture_key(), b.picture_key());
    }

    #[test]
    fn clamping_survives_nonsense() {
        let s = TextStyle { size: f32::NAN, outline_width: -3.0, max_width: 99.0, ..Default::default() }.clamped();
        assert_eq!((s.size, s.outline_width, s.max_width), (72.0, 0.0, 4.0));
    }
}

#[cfg(test)]
mod anim_tests {
    use super::*;
    use crate::edit::Edge;
    use crate::project::Project;
    use crate::time::Rational;

    fn t(s: f64) -> Time {
        Time::from_seconds(s)
    }

    /// A 4 s text clip at 1 s on V2 with the given presets.
    fn project(text: &str, ain: TextAnim, aout: TextAnim) -> (Project, crate::project::ClipId) {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let id = p.add_text(TextClip { anim_in: ain, anim_out: aout, ..TextClip::new(text) }, t(1.0), t(4.0), 1);
        (p, id)
    }

    fn at(p: &Project, id: crate::project::ClipId, s: f64) -> (TextClip, Transform) {
        let (c, tr) = p.clip(id).unwrap().1.text_at(t(s)).unwrap();
        (c.into_owned(), tr)
    }

    #[test]
    fn no_animation_is_the_plain_clip_and_costs_nothing() {
        let (p, id) = project("hi", TextAnim::NONE, TextAnim::NONE);
        let clip = p.clip(id).unwrap().1;
        let (c, tr) = clip.text_at(t(1.0)).unwrap();
        assert!(matches!(c, Cow::Borrowed(_)), "no copy of the text");
        assert_eq!(tr, clip.transform);
    }

    #[test]
    fn fade_and_pop_ride_on_the_transform() {
        let (p, id) = project("hi", TextAnim::new(AnimKind::Fade), TextAnim::new(AnimKind::Pop));
        // In: opacity ramps over 0.25 s, then rests at 1.
        assert_eq!(at(&p, id, 1.0).1.opacity, 0.0);
        let mid = at(&p, id, 1.125).1.opacity;
        assert!((mid - 0.5).abs() < 1e-3, "{mid}");
        assert_eq!(at(&p, id, 1.25).1.opacity, 1.0);
        assert_eq!(at(&p, id, 3.0).1, Transform::IDENTITY);
        // The picture is the same bitmap throughout (only the transform moves).
        assert_eq!(at(&p, id, 1.1).0.picture_key(), at(&p, id, 3.0).0.picture_key());
        // Out: pop scales with a slight overshoot, then to nothing.
        let peak = (0..=100).map(|i| at(&p, id, 4.75 + i as f64 * 0.0025).1.scale).fold(0.0f32, f32::max);
        assert!(peak > 1.02 && peak < 1.2, "overshoot {peak}");
        assert!(at(&p, id, 5.0 - 1e-3).1.scale < 0.1);
    }

    fn sign(v: f32) -> f32 {
        if v.abs() < 1e-6 { 0.0 } else { v.signum() }
    }

    #[test]
    fn slides_move_in_their_direction_and_land_at_rest() {
        for (kind, dx, dy) in [
            (AnimKind::SlideLeft, -1.0f32, 0.0f32),
            (AnimKind::SlideRight, 1.0, 0.0),
            (AnimKind::SlideUp, 0.0, -1.0),
            (AnimKind::SlideDown, 0.0, 1.0),
        ] {
            let (p, id) = project("hi", TextAnim::new(kind), TextAnim::new(kind));
            let start = at(&p, id, 1.0).1;
            // Arrives from the side it is heading away from...
            assert_eq!((sign(start.x), sign(start.y)), (-dx, -dy), "{kind:?}");
            assert_eq!(at(&p, id, 1.25).1.x, 0.0);
            // ...and leaves the way it is heading.
            let end = at(&p, id, 5.0 - 1e-3).1;
            assert_eq!((sign(end.x), sign(end.y)), (dx, dy), "{kind:?}");
            assert!(at(&p, id, 1.0).1.opacity < 0.05);
        }
    }

    #[test]
    fn names_are_stable_and_later_ones_are_kept() {
        for k in AnimKind::ALL.into_iter().chain(AnimKind::SHAPES) {
            assert_eq!((AnimKind::from_id(k.id()), k.id().to_owned()), (Some(k), format!("{k:?}")));
        }
        for k in LoopKind::ALL {
            assert_eq!((LoopKind::from_id(k.id()), k.id().to_owned()), (Some(k), format!("{k:?}")));
        }
        let mut c = TextClip::new("hi there");
        c.anim_in = TextAnim { kind: AnimKind::Unknown("Explode"), seconds: 1.0, distance: 0.3 };
        c.emphasis = TextLoop::new(LoopKind::Unknown("Wobble"));
        let text = ron::to_string(&c).unwrap();
        let back: TextClip = ron::from_str(&text).unwrap();
        assert_eq!((back.anim_in, back.emphasis, &back), (c.anim_in, c.emphasis, &c));
        // Skipped: the text just shows.
        let (p, id) = project("hi", c.anim_in, TextAnim::NONE);
        assert_eq!(at(&p, id, 1.1), (p.clip(id).unwrap().1.text.clone().unwrap(), Transform::IDENTITY));
        // Text without the new options writes none of them.
        let plain =
            ron::to_string(&TextClip { anim_in: TextAnim::new(AnimKind::SlideUp), ..TextClip::new("a") }).unwrap();
        for new in ["emphasis", ",distance", "word_reveal"] {
            assert!(!plain.contains(new), "{plain}");
        }
    }

    #[test]
    fn every_preset_ends_at_rest_and_scales_as_described() {
        for kind in AnimKind::ALL.into_iter().chain(AnimKind::SHAPES) {
            let end = look(&TextAnim::new(kind), 1.0);
            assert_eq!(Look { glitch: 0.0, ..end }, AT_REST, "{kind:?}");
        }
        let peak = |kind| (0..=200).map(|i| look(&TextAnim::new(kind), i as f32 / 200.0).scale).fold(0.0, f32::max);
        assert_eq!(peak(AnimKind::Scale), 1.0, "no overshoot");
        assert!(peak(AnimKind::Bounce) > peak(AnimKind::Pop) && peak(AnimKind::Bounce) < 1.2);
        let far = TextAnim { distance: 0.5, ..TextAnim::new(AnimKind::SlideUp) };
        assert_eq!(look(&far, 0.0).dy, 0.5);
        assert_eq!(TextAnim { distance: f32::NAN, ..far }.clamped().distance, TextAnim::DEFAULT_DISTANCE);
        assert_eq!(TextAnim { distance: 9.0, ..far }.clamped().distance, 1.0);
    }

    #[test]
    fn picking_a_kind_keeps_a_length_you_chose() {
        let mut a = TextAnim::NONE;
        a.set_kind(AnimKind::Bounce);
        assert_eq!(a.seconds, 0.5);
        a.set_kind(AnimKind::Fade);
        assert_eq!(a.seconds, TextAnim::DEFAULT_SECONDS);
        a.seconds = 1.2;
        a.set_kind(AnimKind::Glitch);
        assert_eq!(a.seconds, 1.2);
    }

    #[test]
    fn words_appear_one_by_one() {
        let words = TextAnim { kind: AnimKind::Words, seconds: 0.9, ..TextAnim::NONE };
        let (p, id) = project("one  two\nthree", words, words);
        let shown = |s: f64| at(&p, id, s).0.fx.reveal;
        assert_eq!(
            [shown(1.0), shown(1.29), shown(1.31), shown(1.61), shown(1.9)],
            [Some(5), Some(5), Some(9), None, None]
        );
        // Out: they go from the end.
        assert_eq!([shown(4.0), shown(4.5), shown(4.95)], [None, Some(9), Some(5)]);
        let ahead: Vec<_> =
            p.clip(id).unwrap().1.text.as_ref().unwrap().variants().iter().map(|v| v.fx.reveal).collect();
        assert_eq!(ahead, [Some(5), Some(9)]);
        assert_eq!(TextClip::new("   ").words_until(0.0), None, "blank text");
    }

    /// "so we go" with its words at 0, 1 and 2 s.
    fn spoken(style: TextStyle) -> TextClip {
        let word = |from, to, s: f64| CaptionWord { from, to, start: t(s), end: t(s + 0.5) };
        TextClip { style, words: vec![word(0, 2, 0.0), word(3, 5, 1.0), word(6, 8, 2.0)], ..TextClip::new("so we go") }
    }

    #[test]
    fn captions_show_words_as_spoken_and_whole_without_timings() {
        let style = TextStyle { word_reveal: true, highlight: Highlight::Word, ..Default::default() };
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let id = p.add_text(spoken(style), t(1.0), t(4.0), 1);
        let fx = |p: &Project, id, s| at(p, id, s).0.fx;
        assert_eq!((fx(&p, id, 1.5).reveal, fx(&p, id, 1.5).highlight), (Some(3), Some((0, 2))));
        assert_eq!((fx(&p, id, 2.5).reveal, fx(&p, id, 2.5).highlight), (Some(6), Some((3, 5))));
        assert_eq!((fx(&p, id, 3.5).reveal, fx(&p, id, 3.5).highlight), (None, Some((6, 8))));
        // The preview draws exactly those pictures ahead.
        let ahead: Vec<TextFx> = p.clip(id).unwrap().1.text.as_ref().unwrap().variants().iter().map(|v| v.fx).collect();
        for s in [1.0, 1.5, 2.5, 3.5] {
            assert!(ahead.contains(&fx(&p, id, s)), "{s}");
        }
        // Split in the middle: the second half goes on where the first stopped.
        p.split(&[id], t(2.5));
        let second = p.tracks.iter().flat_map(|t| &t.clips).find(|c| c.start == t(2.5)).unwrap().id;
        assert_eq!(fx(&p, second, 2.6).reveal, Some(6));
        // No timings: the whole line, no highlight.
        let none = TextClip { words: vec![], ..spoken(p.clip(id).unwrap().1.text.as_ref().unwrap().style.clone()) };
        let id = p.add_text(none, t(10.0), t(4.0), 1);
        assert_eq!(fx(&p, id, 10.5), TextFx::default());
    }

    #[test]
    fn emphasis_moves_the_same_picture_and_repeats_exactly() {
        for kind in [LoopKind::Shake, LoopKind::Pulse, LoopKind::Bounce, LoopKind::Glitch] {
            let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
            let text = TextClip { emphasis: TextLoop::new(kind), ..TextClip::new("hi") };
            let id = p.add_text(text, t(1.0), t(4.0), 1);
            let clip = p.clip(id).unwrap().1;
            let frames: Vec<Transform> = (0..240).map(|i| at(&p, id, 1.0 + i as f64 / 60.0).1).collect();
            assert!(frames.iter().any(|f| *f != Transform::IDENTITY), "{kind:?} does something");
            for f in &frames {
                assert!(f.x.abs() <= 0.02 && f.y.abs() <= 0.1 && (1.0..=1.2).contains(&f.scale), "{kind:?}: {f:?}");
            }
            assert_eq!(frames[37], at(&p, id, 1.0 + 37.0 / 60.0).1);
            assert!(matches!(clip.text_at(t(2.3)).unwrap().0, Cow::Borrowed(_)), "{kind:?}: one picture");
            let torn = (0..240).filter(|i| clip.text_effects(t(1.0 + *i as f64 / 60.0)).is_some()).count();
            assert_eq!((torn > 60, torn > 0), (kind == LoopKind::Glitch, kind == LoopKind::Glitch), "{torn}");
            assert!(torn < 200, "bursts, not all the time");
        }
        let wild = TextLoop { kind: LoopKind::Shake, amount: 7.0, hz: f32::INFINITY }.clamped();
        assert_eq!((wild.amount, wild.hz), (1.0, LoopKind::Shake.default_hz()));
    }

    #[test]
    fn a_glitch_in_ends_on_the_plain_path() {
        let (p, id) = project("hi", TextAnim::new(AnimKind::Glitch), TextAnim::NONE);
        let clip = p.clip(id).unwrap().1;
        assert!(clip.text_effects(t(1.1)).is_some());
        assert_eq!(clip.text_effects(t(1.45)), None, "at rest");
        assert_eq!(at(&p, id, 1.45).1, Transform::IDENTITY);
    }

    #[test]
    fn typewriter_reveals_letters_one_by_one_and_removes_them_from_the_end() {
        let (p, id) =
            project("hello", TextAnim { kind: AnimKind::Typewriter, seconds: 1.0, ..TextAnim::NONE }, TextAnim::NONE);
        let shown = |s: f64| at(&p, id, s).0.fx.reveal;
        assert_eq!(shown(1.0), Some(0));
        assert_eq!(shown(1.25), Some(1));
        assert_eq!(shown(1.5), Some(2));
        assert_eq!(shown(1.99), Some(4));
        assert_eq!(shown(2.0), None, "all there");
        let (p, id) =
            project("hello", TextAnim::NONE, TextAnim { kind: AnimKind::Typewriter, seconds: 1.0, ..TextAnim::NONE });
        assert_eq!(at(&p, id, 4.0).0.fx.reveal, None);
        assert_eq!(at(&p, id, 4.5).0.fx.reveal, Some(2));
        // Multi-byte letters are never cut in the middle.
        let (p, id) =
            project("héllo", TextAnim { kind: AnimKind::Typewriter, seconds: 1.0, ..TextAnim::NONE }, TextAnim::NONE);
        let r = at(&p, id, 1.5).0.fx.reveal.unwrap() as usize;
        assert!(p.clip(id).unwrap().1.text.as_ref().unwrap().text.is_char_boundary(r));
        // Variants cover every reveal the animation can ask for.
        let base = p.clip(id).unwrap().1.text.clone().unwrap();
        let keys: Vec<_> = base.variants().iter().map(TextClip::picture_key).collect();
        for s in [1.0, 1.25, 1.5, 1.75] {
            assert!(keys.contains(&at(&p, id, s).0.picture_key()) || at(&p, id, s).0.fx.reveal == Some(0));
        }
    }

    #[test]
    fn blur_in_uses_a_few_levels_and_fades_in() {
        let (p, id) =
            project("hi", TextAnim { kind: AnimKind::BlurIn, seconds: 1.0, ..TextAnim::NONE }, TextAnim::NONE);
        let levels: Vec<u8> = (0..=20).map(|i| at(&p, id, 1.0 + i as f64 * 0.05).0.fx.blur).collect();
        assert_eq!(levels[0], TextFx::MAX_BLUR);
        assert_eq!(*levels.last().unwrap(), 0);
        assert!(levels.windows(2).all(|w| w[0] >= w[1]), "monotone: {levels:?}");
        assert!(at(&p, id, 1.0).1.opacity < 0.01 && at(&p, id, 1.5).1.opacity > 0.4);
    }

    #[test]
    fn presets_that_do_not_fit_share_the_clip() {
        // 0.4 s clip with 1 s in and 1 s out: each gets half, nothing overlaps.
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let clip = TextClip {
            anim_in: TextAnim { kind: AnimKind::Fade, seconds: 1.0, ..TextAnim::NONE },
            anim_out: TextAnim { kind: AnimKind::Fade, seconds: 1.0, ..TextAnim::NONE },
            ..TextClip::new("hi")
        };
        let id = p.add_text(clip, t(0.0), t(0.4), 1);
        let o = |s: f64| p.clip(id).unwrap().1.text_at(t(s)).unwrap().1.opacity;
        assert_eq!(o(0.0), 0.0);
        assert!((o(0.2) - 1.0).abs() < 1e-3, "full where the two meet: {}", o(0.2));
        assert!(o(0.39) < 0.1);
    }

    #[test]
    fn animations_compose_with_the_clip_transform_and_fades() {
        let (mut p, id) = project("hi", TextAnim::new(AnimKind::Pop), TextAnim::NONE);
        let c = p.tracks.iter_mut().flat_map(|t| &mut t.clips).find(|c| c.id == id).unwrap();
        c.transform = Transform { x: 0.1, y: 0.3, scale: 2.0, opacity: 0.5 };
        c.fade_in = t(1.0);
        let clip = p.clip(id).unwrap().1;
        let rest = clip.text_at(t(2.0)).unwrap().1;
        assert_eq!(rest, clip.transform, "at rest the preset is invisible");
        let early = clip.text_at(t(1.05)).unwrap().1;
        assert!(early.scale < 2.0 && early.opacity < 0.5, "{early:?}");
        assert_eq!((early.x, early.y), (0.1, 0.3));
        // The clip's own fade is applied by the caller, on top.
        assert!(clip.fade_opacity(t(1.05)) < 0.1);
    }

    #[test]
    fn highlight_follows_the_spoken_word_and_fills_for_karaoke() {
        let word = |from, to, a: f64, b: f64| CaptionWord { from, to, start: t(a), end: t(b) };
        let words = vec![word(0, 5, 0.0, 0.5), word(6, 9, 0.6, 1.0), word(10, 15, 1.2, 2.0)];
        let mk = |h| TextClip {
            words: words.clone(),
            style: TextStyle { highlight: h, ..Default::default() },
            ..TextClip::new("hello big world")
        };
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let id = p.add_text(mk(Highlight::Word), t(10.0), t(3.0), 1);
        let hl = |p: &Project, s: f64| p.clip(id).unwrap().1.text_at(t(s)).unwrap().0.fx.highlight;
        assert_eq!(hl(&p, 10.0), Some((0, 5)));
        assert_eq!(hl(&p, 10.7), Some((6, 9)));
        assert_eq!(hl(&p, 11.1), Some((6, 9)), "the last word stays lit through a pause");
        assert_eq!(hl(&p, 12.5), Some((10, 15)));
        let id2 = p.add_text(mk(Highlight::Fill), t(20.0), t(3.0), 1);
        let hl2 = |s: f64| p.clip(id2).unwrap().1.text_at(t(s)).unwrap().0.fx.highlight;
        assert_eq!(hl2(20.0), Some((0, 5)));
        assert_eq!(hl2(20.7), Some((0, 9)));
        assert_eq!(hl2(22.5), Some((0, 15)));
        // Without timings (or with stale ones) the text just stays plain.
        let mut plain = mk(Highlight::Word);
        plain.words.clear();
        assert!(!plain.has_word_timing());
        let id3 = p.add_text(plain, t(30.0), t(3.0), 1);
        assert_eq!(p.clip(id3).unwrap().1.text_at(t(30.5)).unwrap().0.fx, TextFx::default());
        let mut stale = mk(Highlight::Word);
        stale.text = "hi".into();
        assert!(!stale.has_word_timing());
    }

    #[test]
    fn splits_keep_the_in_on_the_first_half_and_the_out_on_the_second() {
        let (mut p, id) = project("hi", TextAnim::new(AnimKind::Pop), TextAnim::new(AnimKind::Fade));
        let right = p.split(&[id], t(3.0))[0];
        let a = p.clip(id).unwrap().1.text.clone().unwrap();
        let b = p.clip(right).unwrap().1.text.clone().unwrap();
        assert_eq!((a.anim_in.kind, a.anim_out.kind), (AnimKind::Pop, AnimKind::None));
        assert_eq!((b.anim_in.kind, b.anim_out.kind), (AnimKind::None, AnimKind::Fade));
    }

    #[test]
    fn word_timings_follow_splits_trims_and_moves() {
        let word = |from, to, a: f64, b: f64| CaptionWord { from, to, start: t(a), end: t(b) };
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let clip = TextClip {
            words: vec![word(0, 5, 0.0, 0.5), word(6, 9, 1.0, 1.5), word(10, 15, 2.0, 2.5)],
            style: TextStyle { highlight: Highlight::Word, ..Default::default() },
            ..TextClip::new("hello big world")
        };
        let id = p.add_text(clip, t(10.0), t(3.0), 1);
        let lit = |p: &Project, id, s: f64| p.clip(id).unwrap().1.text_at(t(s)).unwrap().0.fx.highlight;
        // Split at 11.5 s: the right half still lights "world" at 12.2 s, "big" at 11.6 s.
        let right = p.split(&[id], t(11.5))[0];
        assert_eq!(lit(&p, right, 11.6), Some((6, 9)));
        assert_eq!(lit(&p, right, 12.2), Some((10, 15)));
        // Trimming the head keeps the words where they are in time; so does
        // growing it back (the anchor goes below zero for a text clip).
        let before = lit(&p, right, 12.2);
        p.trim(right, Edge::Start, t(12.0), false);
        assert_eq!(p.clip(right).unwrap().1.start, t(12.0));
        assert_eq!(lit(&p, right, 12.2), before);
        p.trim(right, Edge::Start, t(11.5), false);
        assert_eq!(p.clip(right).unwrap().1.start, t(11.5));
        assert_eq!(lit(&p, right, 12.2), before);
        // Moving the clip carries the words with it.
        p.move_clips(&[right], t(5.0), 0, 0);
        assert_eq!(lit(&p, right, 17.2), before);
    }
}

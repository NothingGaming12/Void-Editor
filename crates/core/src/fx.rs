//! The effect stack of a video clip: any number of effects, applied to the
//! clip's own picture from top to bottom.
//!
//! Every effect is described by one row of [`EFFECTS`]: a stable text id
//! (what a project file stores), the menu it is listed in and its parameters
//! with their ranges and defaults. The properties panel, clamping, *Reset*
//! and the tests are all driven by that table, so adding an effect is a row
//! here, an [`EffectOp`] and its shader pass in `void_render::fx`.
//!
//! No keyframes: a [`ClipEffect`] holds plain values for the whole clip.
//!
//! An id this build doesn't know (a project edited by hand, or a later
//! effect) stays in the stack with its values, is shown as "Unavailable
//! effect" and is skipped when drawing.
//!
//! Where the stack sits: colour correction and vignette (layer shader), then
//! the stack in list order, then the glow, then opacity and any transition.
//! Lengths are fractions of the canvas height, so a clip looks the same at
//! any output size, on a proxy and on the original.

use crate::project::{Clip, ClipId, Project};
use crate::{Rational, Time};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Most effects drawn on one clip (and offered by the panel).
pub const MAX_CLIP_EFFECTS: usize = 12;

/// Where an effect is listed in the **Add effect** menu.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EffectGroup {
    BlurSharpen,
    Light,
    Stylize,
    Color,
}

impl EffectGroup {
    pub const ALL: [EffectGroup; 4] = [Self::BlurSharpen, Self::Light, Self::Stylize, Self::Color];

    pub fn label(self) -> &'static str {
        match self {
            Self::BlurSharpen => "Blur & Sharpen",
            Self::Light => "Light",
            Self::Stylize => "Stylize",
            Self::Color => "Color",
        }
    }
}

/// How a parameter is shown and edited.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum ParamKind {
    /// 0…1 shown as 0…100 %.
    Percent,
    /// Pixels of a 1080-line frame (scaled with the frame height).
    Pixels,
    Degrees,
    /// Off (0) or on (1).
    Toggle,
    /// One of these names, stored as its index.
    Choice(&'static [&'static str]),
}

/// One parameter of an effect.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ParamSpec {
    /// Stable name in project files.
    pub key: &'static str,
    pub label: &'static str,
    pub tip: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub kind: ParamKind,
    /// Only used while the parameter named here has this value (else the
    /// panel hides the row).
    pub when: Option<(&'static str, f32)>,
}

impl ParamSpec {
    /// `v` as this parameter can hold it.
    pub fn clamp(&self, v: f32) -> f32 {
        let v = if v.is_finite() { v.clamp(self.min, self.max) } else { self.default };
        match self.kind {
            ParamKind::Toggle | ParamKind::Choice(_) => v.round(),
            _ => v,
        }
    }
}

/// An effect this build can draw.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct EffectSpec {
    /// Stable id in project files; never changes once released.
    pub id: &'static str,
    pub label: &'static str,
    /// The name in the stack's narrow title row.
    pub short: &'static str,
    pub tip: &'static str,
    pub group: EffectGroup,
    pub params: &'static [ParamSpec],
}

const fn percent(key: &'static str, label: &'static str, tip: &'static str, default: f32) -> ParamSpec {
    ParamSpec { key, label, tip, min: 0.0, max: 1.0, default, kind: ParamKind::Percent, when: None }
}

const fn toggle(key: &'static str, label: &'static str, tip: &'static str, default: f32) -> ParamSpec {
    ParamSpec { key, label, tip, min: 0.0, max: 1.0, default, kind: ParamKind::Toggle, when: None }
}

/// Ids of the effects below.
pub const BLUR: &str = "blur";
pub const SHARPEN: &str = "sharpen";
pub const GRAIN: &str = "grain";
pub const ABERRATION: &str = "chromatic-aberration";

/// Every effect of the stack.
pub const EFFECTS: &[EffectSpec] = &[
    EffectSpec {
        id: BLUR,
        label: "Blur",
        short: "Blur",
        tip: "Soften the whole clip",
        group: EffectGroup::BlurSharpen,
        params: &[
            percent("strength", "Strength", "How blurred the picture is", 0.3),
            toggle(
                "keep_edges",
                "Keep edges",
                "Keep the clip's outline sharp instead of letting it bleed into what is around it",
                1.0,
            ),
        ],
    },
    EffectSpec {
        id: SHARPEN,
        label: "Sharpen",
        short: "Sharpen",
        tip: "Bring out fine detail (unsharp mask on brightness only, so no colour fringes)",
        group: EffectGroup::BlurSharpen,
        params: &[
            ParamSpec { max: 3.0, ..percent("amount", "Amount", "How much detail is added", 0.6) },
            ParamSpec {
                key: "radius",
                label: "Radius",
                tip: "Size of the detail that is sharpened, in pixels of a 1080p frame",
                min: 0.5,
                max: 10.0,
                default: 1.5,
                kind: ParamKind::Pixels,
                when: None,
            },
        ],
    },
    EffectSpec {
        id: GRAIN,
        label: "Film grain",
        short: "Film grain",
        tip: "Moving grain, a new pattern every frame",
        group: EffectGroup::Stylize,
        params: &[
            percent("amount", "Amount", "How strong the grain is", 0.25),
            ParamSpec {
                key: "size",
                label: "Size",
                tip: "Size of a grain, in pixels of a 1080p frame",
                min: 1.0,
                max: 8.0,
                default: 1.5,
                kind: ParamKind::Pixels,
                when: None,
            },
            toggle("mono", "Monochrome", "Grey grain instead of coloured", 1.0),
        ],
    },
    EffectSpec {
        id: ABERRATION,
        label: "Chromatic aberration",
        short: "Aberration",
        tip: "Pull the red and blue apart, like a cheap lens",
        group: EffectGroup::Stylize,
        params: &[
            percent("strength", "Strength", "How far the colours are apart", 0.25),
            ParamSpec {
                kind: ParamKind::Choice(&["Radial", "Linear"]),
                ..toggle("mode", "Mode", "Radial: growing towards the corners. Linear: the same everywhere", 0.0)
            },
            ParamSpec {
                key: "angle",
                label: "Angle",
                tip: "Direction the red is moved in (0 = right)",
                min: -180.0,
                max: 180.0,
                default: 0.0,
                kind: ParamKind::Degrees,
                when: Some(("mode", 1.0)),
            },
        ],
    },
];

/// The effect with this id, if this build has it.
pub fn effect_spec(id: &str) -> Option<&'static EffectSpec> {
    EFFECTS.iter().find(|s| s.id == id)
}

/// One effect in a clip's stack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipEffect {
    /// [`EffectSpec::id`]; an unknown id is kept and skipped.
    pub effect: String,
    /// Off: stays in the stack but isn't drawn.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// Parameter values by [`ParamSpec::key`]; a missing one has its default.
    #[serde(default)]
    pub values: BTreeMap<String, f32>,
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

impl ClipEffect {
    /// A new effect with every parameter at its default.
    pub fn new(spec: &EffectSpec) -> Self {
        let values = spec.params.iter().map(|p| (p.key.to_string(), p.default)).collect();
        Self { effect: spec.id.into(), enabled: true, values }
    }

    pub fn spec(&self) -> Option<&'static EffectSpec> {
        effect_spec(&self.effect)
    }

    /// What the panel calls it.
    pub fn label(&self) -> &'static str {
        self.spec().map_or("Unavailable effect", |s| s.short)
    }

    /// A parameter's value, clamped; its default when missing.
    pub fn value(&self, key: &str) -> f32 {
        let Some(p) = self.spec().and_then(|s| s.params.iter().find(|p| p.key == key)) else { return 0.0 };
        self.values.get(key).map_or(p.default, |v| p.clamp(*v))
    }

    /// Set a parameter (clamped; unknown keys are ignored).
    pub fn set(&mut self, key: &str, v: f32) {
        if let Some(p) = self.spec().and_then(|s| s.params.iter().find(|p| p.key == key)) {
            self.values.insert(key.into(), p.clamp(v));
        }
    }

    /// Every parameter back to its default.
    pub fn reset(&mut self) {
        if let Some(s) = self.spec() {
            self.values = ClipEffect::new(s).values;
        }
    }

    /// Whether every parameter is at its default.
    pub fn is_default(&self) -> bool {
        self.spec().is_none_or(|s| s.params.iter().all(|p| self.value(p.key) == p.default))
    }

    /// Values in range (hand-edited files). An unknown effect's values are
    /// left alone, except that they must be finite to be saved again.
    pub fn clamped(mut self) -> Self {
        match self.spec() {
            Some(s) => {
                for p in s.params {
                    if let Some(v) = self.values.get_mut(p.key) {
                        *v = p.clamp(*v);
                    }
                }
            }
            None => self.values.values_mut().filter(|v| !v.is_finite()).for_each(|v| *v = 0.0),
        }
        self
    }

    /// What to draw at project frame `frame`; `None` if off, unknown or
    /// without any effect at these values.
    pub fn op(&self, frame: i64) -> Option<EffectOp> {
        if !self.enabled {
            return None;
        }
        let v = |key| self.value(key);
        match self.spec()?.id {
            BLUR => (v("strength") > 0.0)
                .then(|| EffectOp::Blur { sigma: blur_sigma(v("strength")), keep_edges: v("keep_edges") > 0.5 }),
            SHARPEN => {
                (v("amount") > 0.0).then(|| EffectOp::Sharpen { amount: v("amount"), sigma: v("radius") / 1080.0 })
            }
            GRAIN => (v("amount") > 0.0).then(|| EffectOp::Grain {
                amount: v("amount"),
                size: v("size") / 1080.0,
                mono: v("mono") > 0.5,
                seed: seed_of(frame),
            }),
            ABERRATION => (v("strength") > 0.0).then(|| EffectOp::Aberration {
                shift: v("strength") * MAX_ABERRATION,
                radial: v("mode") < 0.5,
                angle: v("angle").to_radians(),
            }),
            _ => None,
        }
    }
}

/// Blur sigma as a fraction of the canvas height. Squared, so the low end of
/// the slider is fine enough for a slight softening.
pub fn blur_sigma(strength: f32) -> f32 {
    let s = strength.clamp(0.0, 1.0);
    0.0005 + 0.05 * s * s
}

/// Largest colour shift, as a fraction of the canvas height.
pub const MAX_ABERRATION: f32 = 0.03;

/// A well-mixed seed for anything that changes per frame: a pure function of
/// the project frame, so the preview and every export draw the same pattern.
pub fn seed_of(frame: i64) -> u32 {
    let mut h = (frame as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    // 24 bits: exact as an `f32` in a shader uniform.
    ((h ^ (h >> 31)) >> 40) as u32
}

/// An effect resolved for one frame, as the compositor draws it. Lengths are
/// fractions of the canvas height.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum EffectOp {
    Blur {
        sigma: f32,
        keep_edges: bool,
    },
    Sharpen {
        amount: f32,
        sigma: f32,
    },
    Grain {
        amount: f32,
        size: f32,
        mono: bool,
        seed: u32,
    },
    Aberration {
        shift: f32,
        radial: bool,
        angle: f32,
    },
    /// Torn slices and split colours, a new pattern each `step` (text
    /// animations; not a clip effect).
    Glitch {
        amount: f32,
        step: u32,
    },
}

/// The effects of one layer for one frame, in drawing order. A fixed array:
/// building one per frame allocates nothing.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct EffectChain {
    ops: [Option<EffectOp>; MAX_CLIP_EFFECTS],
    len: usize,
}

impl EffectChain {
    /// Append an effect (ignored past [`MAX_CLIP_EFFECTS`]).
    pub fn push(&mut self, op: EffectOp) {
        if self.len < MAX_CLIP_EFFECTS {
            self.ops[self.len] = Some(op);
            self.len += 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = &EffectOp> {
        self.ops[..self.len].iter().flatten()
    }
}

impl Clip {
    /// The clip's effect stack at timeline time `t`, or `None` when nothing
    /// in it draws anything (the clip then renders exactly as one without
    /// effects). Preview and export both call this at the timeline frame.
    pub fn effect_chain(&self, t: Time, fps: Rational) -> Option<EffectChain> {
        if self.effects.is_empty() || self.is_synthetic() {
            return None;
        }
        let frame = t.to_frame(fps);
        let mut chain = EffectChain::default();
        self.effects.iter().filter_map(|e| e.op(frame)).for_each(|op| chain.push(op));
        (!chain.is_empty()).then_some(chain)
    }

    /// Whether drawing this clip needs more than the plain layer pipeline: a
    /// stack, or a vignette or colour option newer than the plain ones.
    pub fn needs_effect_pipelines(&self) -> bool {
        !self.is_synthetic()
            && (!self.effects.is_empty()
                || self.vignette.is_some_and(|v| !v.is_plain())
                || self.color.is_some_and(|g| g.has_tone()))
    }

    /// Whether an effect of this clip looks different on every frame.
    pub fn has_moving_effects(&self) -> bool {
        !self.is_synthetic() && self.effects.iter().any(|e| e.enabled && e.effect == GRAIN)
    }
}

/// One change to an effect stack. Effects are named by id and which of that
/// id it is (0 = the first), so one edit makes sense on several selected
/// clips whose stacks differ: a clip without that effect is left alone.
#[derive(Clone, Debug, PartialEq)]
pub enum StackEdit {
    Add(&'static str),
    Remove {
        effect: String,
        nth: usize,
    },
    Enable {
        effect: String,
        nth: usize,
        on: bool,
    },
    Set {
        effect: String,
        nth: usize,
        key: &'static str,
        value: f32,
    },
    Reset {
        effect: String,
        nth: usize,
    },
    /// Swap with the effect above (`up`) or below.
    Move {
        effect: String,
        nth: usize,
        up: bool,
    },
}

impl StackEdit {
    /// Undo label.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Add(_) => "Add effect",
            Self::Remove { .. } => "Remove effect",
            Self::Enable { on: true, .. } => "Turn effect on",
            Self::Enable { .. } => "Turn effect off",
            Self::Set { .. } => "Edit effects",
            Self::Reset { .. } => "Reset effect",
            Self::Move { .. } => "Reorder effects",
        }
    }

    /// Apply to one stack.
    pub fn apply(&self, stack: &mut Vec<ClipEffect>) {
        let find = |stack: &[ClipEffect], effect: &str, nth: usize| {
            stack.iter().enumerate().filter(|(_, e)| e.effect == effect).nth(nth).map(|(i, _)| i)
        };
        match self {
            Self::Add(id) => {
                if let (Some(spec), true) = (effect_spec(id), stack.len() < MAX_CLIP_EFFECTS) {
                    stack.push(ClipEffect::new(spec));
                }
            }
            Self::Remove { effect, nth } => {
                if let Some(i) = find(stack, effect, *nth) {
                    stack.remove(i);
                }
            }
            Self::Enable { effect, nth, on } => {
                if let Some(i) = find(stack, effect, *nth) {
                    stack[i].enabled = *on;
                }
            }
            Self::Set { effect, nth, key, value } => {
                if let Some(i) = find(stack, effect, *nth) {
                    stack[i].set(key, *value);
                }
            }
            Self::Reset { effect, nth } => {
                if let Some(i) = find(stack, effect, *nth) {
                    stack[i].reset();
                }
            }
            Self::Move { effect, nth, up } => {
                let Some(i) = find(stack, effect, *nth) else { return };
                let j = if *up { i.checked_sub(1) } else { (i + 1 < stack.len()).then_some(i + 1) };
                if let Some(j) = j {
                    stack.swap(i, j);
                }
            }
        }
    }
}

/// Everything **Copy effects** takes from a clip: the stack, vignette and
/// glow (colour correction has its own copy).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EffectSet {
    pub effects: Vec<ClipEffect>,
    pub vignette: Option<crate::Vignette>,
    pub glow: Option<crate::Glow>,
}

impl EffectSet {
    pub fn of(clip: &Clip) -> Self {
        Self { effects: clip.effects.clone(), vignette: clip.vignette, glow: clip.glow }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl Project {
    /// Apply one edit to the effect stacks of video clips (text, shapes and
    /// audio are skipped). Returns whether anything changed.
    pub fn edit_effects(&mut self, ids: &[ClipId], edit: &StackEdit) -> bool {
        self.set_on_video(ids, |c| {
            let mut stack = c.effects.clone();
            edit.apply(&mut stack);
            let changed = stack != c.effects;
            c.effects = stack;
            changed
        })
    }

    /// Replace the effects of video clips with a copied set.
    pub fn paste_effects(&mut self, ids: &[ClipId], set: &EffectSet) -> bool {
        self.set_on_video(ids, |c| {
            let changed = EffectSet::of(c) != *set;
            (c.effects, c.vignette, c.glow) = (set.effects.clone(), set.vignette, set.glow);
            changed
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_clip() -> Clip {
        let mut p = Project::new(fps(), 1920, 1080);
        let s = p.add_source(crate::Source {
            id: 0,
            path: "/a.mp4".into(),
            name: "a".into(),
            duration: Time::from_seconds(5.0),
            video: Some(crate::SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: fps(),
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: vec![],
            fingerprint: None,
        });
        let id = p.append_source(s)[0];
        p.clip(id).unwrap().1.clone()
    }

    fn fps() -> Rational {
        Rational::new(60, 1)
    }

    #[test]
    fn the_table_is_consistent() {
        for (i, s) in EFFECTS.iter().enumerate() {
            assert!(EFFECTS[..i].iter().all(|o| o.id != s.id), "{} is there twice", s.id);
            assert!(s.id.chars().all(|c| c.is_ascii_lowercase() || c == '-'), "{}", s.id);
            for (n, p) in s.params.iter().enumerate() {
                assert!(s.params[..n].iter().all(|o| o.key != p.key), "{} {}", s.id, p.key);
                assert!(p.min < p.max && p.clamp(p.default) == p.default, "{} {}", s.id, p.key);
                assert!(p.when.is_none_or(|(k, _)| s.params.iter().any(|o| o.key == k)));
            }
            // A new effect does something straight away, and Reset restores it.
            let mut e = ClipEffect::new(s);
            assert!(e.op(0).is_some() && e.is_default(), "{}", s.id);
            e.set(s.params[0].key, s.params[0].max);
            assert!(!e.is_default());
            e.reset();
            assert_eq!(e, ClipEffect::new(s));
        }
    }

    #[test]
    fn parameters_are_clamped() {
        for s in EFFECTS {
            for p in s.params {
                let mut e = ClipEffect::new(s);
                for (raw, want) in [(1e9, p.max), (-1e9, p.min), (f32::NAN, p.default), (f32::INFINITY, p.default)] {
                    e.values.insert(p.key.into(), raw);
                    assert_eq!(e.value(p.key), want, "{} {} {raw}", s.id, p.key);
                    assert_eq!(e.clone().clamped().values[p.key], want);
                }
                e.values.remove(p.key);
                assert_eq!(e.value(p.key), p.default, "a missing value has its default");
            }
        }
    }

    #[test]
    fn an_unknown_effect_is_kept_and_skipped() {
        let mut clip = test_clip();
        let odd = ClipEffect {
            effect: "hologram".into(),
            enabled: true,
            values: [("depth".to_string(), 7.5), ("bad".to_string(), f32::NAN)].into(),
        }
        .clamped();
        assert_eq!((odd.label(), odd.values["depth"], odd.values["bad"]), ("Unavailable effect", 7.5, 0.0));
        clip.effects = vec![odd];
        assert!(clip.effect_chain(Time::ZERO, fps()).is_none(), "nothing to draw");
        clip.effects.push(ClipEffect::new(effect_spec(BLUR).unwrap()));
        assert_eq!(clip.effect_chain(Time::ZERO, fps()).unwrap().iter().count(), 1);
    }

    #[test]
    fn the_chain_follows_the_list_and_skips_what_is_off() {
        let mut clip = test_clip();
        assert!(clip.effect_chain(Time::ZERO, fps()).is_none());
        for id in [SHARPEN, GRAIN, BLUR] {
            StackEdit::Add(id).apply(&mut clip.effects);
        }
        let kinds = |c: &Clip| {
            c.effect_chain(Time::ZERO, fps()).map_or(vec![], |c| {
                c.iter()
                    .map(|o| match o {
                        EffectOp::Blur { .. } => 'b',
                        EffectOp::Sharpen { .. } => 's',
                        EffectOp::Grain { .. } => 'g',
                        EffectOp::Aberration { .. } => 'a',
                        EffectOp::Glitch { .. } => 'x',
                    })
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(kinds(&clip), ['s', 'g', 'b']);
        StackEdit::Move { effect: BLUR.into(), nth: 0, up: true }.apply(&mut clip.effects);
        assert_eq!(kinds(&clip), ['s', 'b', 'g']);
        StackEdit::Move { effect: SHARPEN.into(), nth: 0, up: true }.apply(&mut clip.effects);
        assert_eq!(kinds(&clip), ['s', 'b', 'g'], "already at the top");
        StackEdit::Enable { effect: SHARPEN.into(), nth: 0, on: false }.apply(&mut clip.effects);
        assert_eq!(kinds(&clip), ['b', 'g']);
        StackEdit::Set { effect: BLUR.into(), nth: 0, key: "strength", value: 0.0 }.apply(&mut clip.effects);
        assert_eq!(kinds(&clip), ['g'], "a blur of 0 draws nothing");
        StackEdit::Remove { effect: GRAIN.into(), nth: 0 }.apply(&mut clip.effects);
        assert!(clip.effect_chain(Time::ZERO, fps()).is_none());
        // The stack never outgrows what is drawn.
        for _ in 0..40 {
            StackEdit::Add(GRAIN).apply(&mut clip.effects);
        }
        assert_eq!(clip.effects.len(), MAX_CLIP_EFFECTS);
    }

    #[test]
    fn grain_changes_every_frame_and_repeats_exactly() {
        let e = ClipEffect::new(effect_spec(GRAIN).unwrap());
        assert_eq!(e.op(100), e.op(100));
        let seeds: std::collections::HashSet<u32> = (0..2000).map(seed_of).collect();
        assert!(seeds.len() > 1990, "neighbouring frames get their own pattern");
        assert!(seeds.iter().all(|s| *s < 1 << 24));
    }
}

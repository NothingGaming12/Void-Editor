//! Design tokens (docs/design-system.md sections 4, 5, 6, 9 and 10): the
//! spacing grid, the corner-radius scale, elevation and shadows, glass
//! strengths per quality level, and the motion durations, easings and
//! springs. Every value a restyled surface uses comes from here, so the
//! scale stays one scale.

#![allow(dead_code)] // a scale: later design PRs use the remaining steps

/// Spacing grid (px, 4 px base).
pub mod space {
    pub const HALF: f32 = 2.0;
    pub const SP1: f32 = 4.0;
    pub const SP2: f32 = 8.0;
    pub const SP3: f32 = 12.0;
    pub const SP4: f32 = 16.0;
    pub const SP5: f32 = 20.0;
    pub const SP6: f32 = 24.0;
    pub const SP8: f32 = 32.0;
    /// Gap between docked cards, and between a card and the window edge.
    pub const CARD_GAP: f32 = SP2;
    /// Padding inside a card (compact mode: [`SP2`]).
    pub const CARD_PAD: f32 = SP3;
    /// Padding inside a dialog.
    pub const DIALOG_PAD: f32 = SP5;
}

/// Corner radii (px).
pub mod radius {
    /// Badges, meter bars, the clip stripe.
    pub const XS: f32 = 4.0;
    /// Fields, checkboxes, timeline clips.
    pub const SM: f32 = 8.0;
    /// Buttons, segmented controls, tooltips, menu items.
    pub const MD: f32 = 10.0;
    /// Menus, popovers, the preview frame.
    pub const LG: f32 = 14.0;
    /// Docked cards.
    pub const CARD: f32 = 16.0;
    /// Dialogs and windows.
    pub const XL: f32 = 22.0;

    /// A fully round end for something `height` tall (pills, switches, chips).
    pub fn pill(height: f32) -> f32 {
        height / 2.0
    }

    /// The radius of something inset by `padding` inside a shape of radius
    /// `outer` (nested corners stay concentric), never below [`XS`].
    pub fn nested(outer: f32, padding: f32) -> f32 {
        (outer - padding).max(XS)
    }

    /// A radius as egui's whole-pixel corner radius.
    pub fn corners(r: f32) -> egui::CornerRadius {
        egui::CornerRadius::same(r.round().clamp(0.0, 255.0) as u8)
    }
}

/// The floating pill toolbar.
pub mod pill {
    /// Height of the pill.
    pub const HEIGHT: f32 = 40.0;
    /// Horizontal padding inside the pill's ends.
    pub const PAD_X: f32 = 14.0;
    /// Gap between the pill and what is around it.
    pub const MARGIN: f32 = 6.0;
    /// Height of the band the pill floats in.
    pub const BAND: f32 = HEIGHT + 2.0 * MARGIN;
    /// Gap between groups of buttons.
    pub const GROUP_GAP: f32 = 12.0;
    /// Seconds of a still pointer, while playing, before the pill fades.
    pub const IDLE_SECONDS: f64 = 2.0;
    /// Opacity of the faded pill.
    pub const FADED: f32 = 0.0;
}

/// Effects quality (Preferences > Appearance; `effects_quality` in
/// settings.toml): scales blur, grain, shadows, glow and shine.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Quality {
    Low,
    #[default]
    Medium,
    High,
}

impl Quality {
    pub const ALL: [Quality; 3] = [Quality::Low, Quality::Medium, Quality::High];

    /// The settings value (`low`, `medium`, `high`).
    pub fn key(self) -> &'static str {
        match self {
            Quality::Low => "low",
            Quality::Medium => "medium",
            Quality::High => "high",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Quality::Low => "Low",
            Quality::Medium => "Medium",
            Quality::High => "High",
        }
    }

    /// From a settings value (case-insensitive); `None` if unknown.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|q| q.key().eq_ignore_ascii_case(s.trim()))
    }
}

/// The effects in force: quality, glass and reduced motion together
/// (settings, then command-line overrides; published per frame with
/// [`crate::design::set_effects`]).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Effects {
    pub quality: Quality,
    /// Glass surfaces (off = Low's opaque glass, whatever the quality).
    pub glass: bool,
    /// Reduce animations: springs and eases jump to their targets.
    pub reduce_motion: bool,
}

impl Effects {
    /// The glass strengths in force.
    pub fn glass_level(&self) -> GlassLevel {
        GlassLevel::of(if self.glass { self.quality } else { Quality::Low })
    }

    /// Shadow of `elevation` at this quality, if any.
    pub fn shadow(&self, elevation: Elevation) -> Option<ShadowSpec> {
        elevation.shadow(self.quality)
    }

    /// Glow on hover (High only, never with reduced motion's pulses off: the
    /// glow itself is static, so reduced motion keeps it).
    pub fn hover_glow(&self) -> bool {
        self.quality == Quality::High
    }

    /// Glow on selection and focus (Medium and High).
    pub fn selection_glow(&self) -> bool {
        self.quality != Quality::Low
    }

    /// The one-shot shine sweep across a hovered button (High, animations on).
    pub fn shine(&self) -> bool {
        self.quality == Quality::High && !self.reduce_motion
    }
}

/// How the backdrop behind glass is blurred (`void_render::Backdrop`).
pub type BlurSpec = void_render::BackdropSpec;

/// Glass strengths at one quality level (design system section 6.1).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GlassLevel {
    /// Real blur over the preview picture (`None` = the cheap fake).
    pub blur: Option<BlurSpec>,
    /// Tint alpha for cards and the pill (e1, e2).
    pub tint: f32,
    /// Tint alpha for menus and dialogs (e3, e4).
    pub tint_raised: f32,
    /// Grain strength, multiplied with the theme's `glass_noise_alpha` (0 = off).
    pub grain: f32,
    /// Top sheen strength (0 = off).
    pub sheen: f32,
}

/// The lowest tint alpha any level uses: the contrast test checks text on
/// glass over a white frame at this tint (design system section 6.1).
pub const MIN_GLASS_TINT: f32 = 0.74;

impl GlassLevel {
    pub fn of(q: Quality) -> Self {
        match q {
            Quality::Low => Self { blur: None, tint: 0.97, tint_raised: 0.98, grain: 0.0, sheen: 0.0 },
            Quality::Medium => {
                Self { blur: Some(BlurSpec::MEDIUM), tint: 0.82, tint_raised: 0.86, grain: 0.86, sheen: 1.0 }
            }
            Quality::High => {
                Self { blur: Some(BlurSpec::HIGH), tint: MIN_GLASS_TINT, tint_raised: 0.80, grain: 1.0, sheen: 1.0 }
            }
        }
    }
}

/// Elevation levels (design system section 5).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Elevation {
    /// Lanes, fields, bars: no shadow.
    Flat,
    /// Docked cards.
    Card,
    /// The pill toolbar, chips.
    Float,
    /// Menus, tooltips, combo popups.
    Popover,
    /// Dialogs and windows.
    Dialog,
}

/// One drop shadow: blur radius and downward offset in px, and the alpha of
/// the theme's `shadow` colour.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ShadowSpec {
    pub blur: f32,
    pub offset_y: f32,
    pub alpha: f32,
}

impl Elevation {
    /// At High; see [`Elevation::shadow`] for the other levels.
    fn full(self) -> Option<ShadowSpec> {
        let s = |blur, offset_y, alpha| Some(ShadowSpec { blur, offset_y, alpha });
        match self {
            Elevation::Flat => None,
            Elevation::Card => s(14.0, 3.0, 0.35),
            Elevation::Float => s(22.0, 6.0, 0.45),
            Elevation::Popover => s(26.0, 8.0, 0.50),
            Elevation::Dialog => s(44.0, 16.0, 0.55),
        }
    }

    /// The shadow at quality `q`: full at High, ×0.75 at Medium, and at Low
    /// only menus and dialogs keep one, at half blur.
    pub fn shadow(self, q: Quality) -> Option<ShadowSpec> {
        let s = self.full()?;
        match q {
            Quality::High => Some(s),
            Quality::Medium => Some(ShadowSpec { blur: s.blur * 0.75, offset_y: s.offset_y, alpha: s.alpha * 0.75 }),
            Quality::Low => matches!(self, Elevation::Popover | Elevation::Dialog).then_some(ShadowSpec {
                blur: s.blur * 0.5,
                offset_y: s.offset_y * 0.5,
                alpha: s.alpha,
            }),
        }
    }
}

/// Durations (seconds).
pub mod dur {
    /// Colour changes, hover tints.
    pub const MICRO: f32 = 0.09;
    /// Toggles, checks, press release.
    pub const SHORT: f32 = 0.14;
    /// Menus, tab highlight (when not a spring).
    pub const MEDIUM: f32 = 0.22;
    /// Dialogs and panels in.
    pub const LONG: f32 = 0.32;
    /// Page transitions, the toolbar's idle fade.
    pub const PAGE: f32 = 0.42;
    /// The shine sweep across a hovered button.
    pub const SHINE: f32 = 0.6;
}

/// A cubic Bézier easing curve from (0, 0) to (1, 1) with control points
/// `(x1, y1)` and `(x2, y2)` (as in CSS).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Easing {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

impl Easing {
    pub const LINEAR: Easing = Easing { x1: 0.0, y1: 0.0, x2: 1.0, y2: 1.0 };
    /// Most transitions.
    pub const STANDARD: Easing = Easing { x1: 0.2, y1: 0.0, x2: 0.0, y2: 1.0 };
    /// Larger moves: dialogs, pages, the idle fade.
    pub const EMPHASIZED: Easing = Easing { x1: 0.3, y1: 0.0, x2: 0.0, y2: 1.0 };
    /// Things arriving.
    pub const DECELERATE: Easing = Easing { x1: 0.0, y1: 0.0, x2: 0.2, y2: 1.0 };
    /// Things leaving.
    pub const ACCELERATE: Easing = Easing { x1: 0.3, y1: 0.0, x2: 1.0, y2: 1.0 };

    /// The eased value at time fraction `t` (0…1).
    pub fn at(&self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        if t == 0.0 || t == 1.0 {
            return t;
        }
        // Bézier component: 3(1-s)²s·a + 3(1-s)s²·b + s³.
        let bez = |s: f32, a: f32, b: f32| {
            let u = 1.0 - s;
            3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
        };
        let dbez = |s: f32, a: f32, b: f32| {
            let u = 1.0 - s;
            3.0 * u * u * a + 6.0 * u * s * (b - a) + 3.0 * s * s * (1.0 - b)
        };
        // Solve x(s) = t: Newton from s = t, bisection when the slope is flat.
        let mut s = t;
        for _ in 0..8 {
            let x = bez(s, self.x1, self.x2) - t;
            if x.abs() < 1e-5 {
                return bez(s, self.y1, self.y2);
            }
            let d = dbez(s, self.x1, self.x2);
            if d.abs() < 1e-6 {
                break;
            }
            s = (s - x / d).clamp(0.0, 1.0);
        }
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..30 {
            s = (lo + hi) / 2.0;
            if bez(s, self.x1, self.x2) < t {
                lo = s;
            } else {
                hi = s;
            }
        }
        bez(s, self.y1, self.y2)
    }
}

/// A spring, by response time (seconds for one undamped oscillation) and
/// damping ratio (1 = critically damped, below 1 overshoots). Mass 1.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Spring {
    pub response: f32,
    pub damping_ratio: f32,
}

impl Spring {
    /// Quick, no visible overshoot: sliding highlights, switches, press scale.
    pub const SNAPPY: Spring = Spring { response: 0.18, damping_ratio: 0.9 };
    /// About 5 % overshoot: pop-ins of dialogs, menus and popovers.
    pub const POP: Spring = Spring { response: 0.32, damping_ratio: 0.68 };
    /// Soft, critically damped: panels, cards, glow.
    pub const GENTLE: Spring = Spring { response: 0.45, damping_ratio: 1.0 };

    /// Stiffness `k` (mass 1).
    pub fn stiffness(&self) -> f32 {
        let w = std::f32::consts::TAU / self.response.max(0.01);
        w * w
    }

    /// Damping coefficient `c` (mass 1).
    pub fn damping(&self) -> f32 {
        2.0 * self.damping_ratio * std::f32::consts::TAU / self.response.max(0.01)
    }
}

/// Type scale additions of the design system (px; the others are in
/// `crate::style`: micro, small, body, title, display).
pub const TYPE_HEADING: f32 = 17.0;

/// Scale a pop-in starts from (dialogs, menus).
pub const POP_FROM_SCALE: f32 = 0.94;
/// Scale of a pressed button / icon button.
pub const PRESS_SCALE: f32 = 0.97;
pub const PRESS_SCALE_ICON: f32 = 0.94;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_curves_start_end_and_rise() {
        for e in [Easing::LINEAR, Easing::STANDARD, Easing::EMPHASIZED, Easing::DECELERATE, Easing::ACCELERATE] {
            assert_eq!(e.at(0.0), 0.0);
            assert_eq!(e.at(1.0), 1.0);
            let mut last = 0.0;
            for i in 1..=50 {
                let v = e.at(i as f32 / 50.0);
                assert!(v >= last - 1e-4, "{e:?} not monotonic at {i}");
                last = v;
            }
        }
        assert!((Easing::LINEAR.at(0.3) - 0.3).abs() < 1e-3);
        // Decelerating curves are ahead of linear early on.
        assert!(Easing::STANDARD.at(0.25) > 0.4);
        assert!(Easing::ACCELERATE.at(0.25) < 0.25);
    }

    #[test]
    fn quality_round_trips_and_scales_effects() {
        for q in Quality::ALL {
            assert_eq!(Quality::parse(q.key()), Some(q));
        }
        assert_eq!(Quality::parse(" HIGH "), Some(Quality::High));
        assert_eq!(Quality::parse("ultra"), None);
        let low = GlassLevel::of(Quality::Low);
        let med = GlassLevel::of(Quality::Medium);
        let high = GlassLevel::of(Quality::High);
        assert!(low.blur.is_none() && med.blur.is_some() && high.blur.is_some());
        assert!(high.blur.unwrap().down > med.blur.unwrap().down, "High blurs wider");
        for l in [low, med, high] {
            assert!(l.tint >= MIN_GLASS_TINT && l.tint_raised >= l.tint, "{l:?}");
            if let Some(b) = l.blur {
                assert!(b.up < b.down);
            }
        }
        // Glass off is Low's glass.
        let off = Effects { quality: Quality::High, glass: false, reduce_motion: false };
        assert_eq!(off.glass_level(), low);
        // Shadows shrink with the level; Low keeps only menus and dialogs.
        assert!(Elevation::Card.shadow(Quality::Low).is_none());
        assert!(Elevation::Dialog.shadow(Quality::Low).is_some());
        let blur = |q| Elevation::Dialog.shadow(q).unwrap().blur;
        assert!(blur(Quality::Low) < blur(Quality::Medium) && blur(Quality::Medium) < blur(Quality::High));
        assert!(Elevation::Flat.shadow(Quality::High).is_none());
    }

    #[test]
    fn radii_nest_and_springs_have_their_feel() {
        assert_eq!(radius::nested(radius::XL, space::DIALOG_PAD), radius::XS);
        assert_eq!(radius::nested(radius::CARD, space::SP1), 12.0);
        assert_eq!(radius::pill(pill::HEIGHT), 20.0);
        // Underdamped pop, critically damped gentle.
        const { assert!(Spring::POP.damping_ratio < 1.0 && Spring::GENTLE.damping_ratio >= 1.0) };
        let k = Spring::SNAPPY.stiffness();
        assert!((k.sqrt() - std::f32::consts::TAU / 0.18).abs() < 1e-3);
    }
}

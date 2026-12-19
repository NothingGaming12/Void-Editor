//! Design tokens (docs/design-system.md): the compact density scale
//! (spacing, corner radii, control heights, icon and type sizes), borders
//! and elevation, the effects quality, and the motion durations, easings
//! and springs. Every value a restyled surface uses comes from here, so the
//! scale stays one scale. Colours are not tokens here: they are theme roles
//! (`crate::theme`).

#![allow(dead_code)] // a scale: the restyle PRs use the remaining steps

/// Spacing (px). Compact: a 2 px half step and a 4 px base.
pub mod space {
    /// Hairline gaps (joined segments).
    pub const HAIR: f32 = 1.0;
    /// Icon to label inside a control, between toolbar buttons.
    pub const XXS: f32 = 2.0;
    /// Inside controls, between related controls.
    pub const XS: f32 = 4.0;
    /// Between rows of a panel.
    pub const SM: f32 = 6.0;
    /// Panel padding, between control groups.
    pub const MD: f32 = 8.0;
    /// Dialog padding, between sections.
    pub const LG: f32 = 12.0;
    /// Between dialog blocks.
    pub const XL: f32 = 16.0;
    /// Empty states, onboarding.
    pub const XXL: f32 = 24.0;
}

/// Corner radii (px). Small on purpose: square-ish, pro-tool corners.
pub mod radius {
    /// Checkboxes, tags, meter, clip corners.
    pub const XS: f32 = 2.0;
    /// Buttons, fields, toggles, list rows.
    pub const SM: f32 = 3.0;
    /// Menus, popovers, tooltips, combo popups.
    pub const MD: f32 = 4.0;
    /// Dialogs and windows.
    pub const LG: f32 = 6.0;

    /// The radius inside something with radius `outer` and `padding`
    /// (nested corners look concentric), at least 1 px.
    pub fn nested(outer: f32, padding: f32) -> f32 {
        (outer - padding).max(1.0)
    }

    /// `r` as egui corner radii.
    pub fn corners(r: f32) -> egui::CornerRadius {
        egui::CornerRadius::same(r.round().clamp(0.0, 255.0) as u8)
    }
}

/// Control and bar heights (px).
pub mod height {
    /// Inline toggles (track header mute / solo), chips.
    pub const SMALL: f32 = 20.0;
    /// Panel controls, list rows, icon buttons.
    pub const CONTROL: f32 = 22.0;
    /// Dialog controls.
    pub const DIALOG: f32 = 26.0;
    /// The menu bar under the system's title bar (Title bar: System).
    pub const TITLE_BAR: f32 = 28.0;
    /// The custom title bar (Title bar: Custom): the menus, the project's
    /// name and the window buttons in one bar.
    pub const WINDOW_BAR: f32 = 32.0;
    /// The docked transport / tool bar above the timeline.
    pub const TOOL_BAR: f32 = 32.0;
    /// The status line.
    pub const STATUS_BAR: f32 = 20.0;
}

/// Icon sizes (logical px; rendered at the exact physical size, see `crate::icons`).
pub mod icon {
    /// Inline in text rows, menus, checkboxes.
    pub const SM: f32 = 14.0;
    /// Tool bar, track headers, panel headers, buttons (the default).
    pub const MD: f32 = 16.0;
    /// Transport play / pause, empty states.
    pub const LG: f32 = 18.0;
}

/// Type sizes (px): the same scale as `crate::style` (micro, small, body,
/// title, display) plus the dialog heading.
pub mod text {
    pub const MICRO: f32 = 10.5;
    pub const SMALL: f32 = 11.5;
    pub const BODY: f32 = 12.5;
    pub const TITLE: f32 = 14.0;
    pub const HEADING: f32 = 16.0;
    pub const DISPLAY: f32 = 20.0;
    /// One big number: the export progress percentage.
    pub const FIGURE: f32 = 30.0;
}

/// Effects quality (`effects_quality` in settings.toml): how much depth
/// and motion detail is drawn (shadows; the motion itself is controlled by
/// Reduce animations).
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

/// The effects in force: quality and reduced motion together (settings,
/// then command-line overrides; published per frame with
/// [`crate::design::set_effects`]).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Effects {
    pub quality: Quality,
    /// Reduce animations: springs and eases jump to their targets.
    pub reduce_motion: bool,
}

impl Effects {
    /// Whether decorative motion runs: page cross-fades, list rows fading in
    /// and sliding, the start screen fading, the drop highlight. Off with
    /// Reduce animations and at Low quality (state feedback such as hover
    /// fades follows Reduce animations only).
    pub fn decorative_motion(&self) -> bool {
        !self.reduce_motion && self.quality != Quality::Low
    }

    /// Shadow of `elevation` at this quality, if any.
    pub fn shadow(&self, elevation: Elevation) -> Option<ShadowSpec> {
        elevation.shadow(self.quality)
    }
}

/// Elevation: flat surfaces are separated by 1 px borders; only things that
/// float over others get a soft, small shadow as well.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Elevation {
    /// Panels, bars, lanes, fields: a 1 px border, no shadow.
    Flat,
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
    /// The shadow at quality `q`: none for flat surfaces; at Low none at all
    /// (the border carries the edge); Medium a lighter one than High.
    pub fn shadow(self, q: Quality) -> Option<ShadowSpec> {
        let s = |blur, offset_y, alpha| Some(ShadowSpec { blur, offset_y, alpha });
        let full = match self {
            Elevation::Flat => None,
            Elevation::Popover => s(8.0, 2.0, 0.30),
            Elevation::Dialog => s(16.0, 4.0, 0.35),
        }?;
        match q {
            Quality::Low => None,
            Quality::Medium => Some(ShadowSpec { alpha: full.alpha * 0.75, ..full }),
            Quality::High => Some(full),
        }
    }
}

/// One layer of an accent glow: a blurred rounded rectangle the size of
/// the surface grown by `spread`, with a `blur` px penumbra, filled with the
/// accent at `alpha`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GlowLayer {
    pub blur: f32,
    pub spread: f32,
    pub alpha: f32,
}

/// Most layers [`glow`] returns.
pub const GLOW_LAYERS: usize = 3;

/// The soft accent glow behind the Export dialog (the one exception to "no
/// glows", design-system.md section 7): wide and faint outside, a little
/// brighter close to the edge. Medium uses 0.75 of the alpha like shadows;
/// Low draws none.
pub fn glow(q: Quality) -> &'static [GlowLayer] {
    const HIGH: [GlowLayer; GLOW_LAYERS] = [
        GlowLayer { blur: 72.0, spread: 10.0, alpha: 0.10 },
        GlowLayer { blur: 36.0, spread: 4.0, alpha: 0.14 },
        GlowLayer { blur: 14.0, spread: 0.0, alpha: 0.18 },
    ];
    const MEDIUM: [GlowLayer; GLOW_LAYERS] = [
        GlowLayer { blur: 72.0, spread: 10.0, alpha: 0.10 * 0.75 },
        GlowLayer { blur: 36.0, spread: 4.0, alpha: 0.14 * 0.75 },
        GlowLayer { blur: 14.0, spread: 0.0, alpha: 0.18 * 0.75 },
    ];
    match q {
        Quality::Low => &[],
        Quality::Medium => &MEDIUM,
        Quality::High => &HIGH,
    }
}

/// Durations (seconds). Snappy: everything that moves is done in 150-220 ms.
pub mod dur {
    /// Press feedback.
    pub const PRESS: f32 = 0.08;
    /// Hover fades, colour changes.
    pub const HOVER: f32 = 0.12;
    /// Toggles, checks, sliding highlights, small moves.
    pub const MOVE: f32 = 0.18;
    /// Menus, popovers and dialogs opening (closing is instant).
    pub const OPEN: f32 = 0.2;
    /// The longest anything takes (panel moves).
    pub const MAX: f32 = 0.22;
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
    /// Larger moves: dialogs and panels opening.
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
    /// Quick, no visible overshoot (under 1 %): hover and press blends,
    /// sliding highlights. Settles in about 200 ms.
    pub const SNAPPY: Spring = Spring { response: 0.18, damping_ratio: 0.9 };
    /// Soft, critically damped, never overshoots: panel and splitter moves.
    pub const GENTLE: Spring = Spring { response: 0.3, damping_ratio: 1.0 };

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

/// Scale a dialog or popover opens from (with a fade; no overshoot).
pub const OPEN_FROM_SCALE: f32 = 0.98;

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
    fn quality_round_trips_and_scales_shadows() {
        for q in Quality::ALL {
            assert_eq!(Quality::parse(q.key()), Some(q));
        }
        assert_eq!(Quality::parse(" HIGH "), Some(Quality::High));
        assert_eq!(Quality::parse("ultra"), None);
        // Flat surfaces never cast a shadow; Low draws borders only.
        for q in Quality::ALL {
            assert!(Elevation::Flat.shadow(q).is_none());
        }
        assert!(Elevation::Dialog.shadow(Quality::Low).is_none());
        let alpha = |q| Elevation::Dialog.shadow(q).unwrap().alpha;
        assert!(alpha(Quality::Medium) < alpha(Quality::High));
        // Small and subtle: no shadow wider than 16 px or darker than 35 %.
        for e in [Elevation::Popover, Elevation::Dialog] {
            let s = e.shadow(Quality::High).unwrap();
            assert!(s.blur <= 16.0 && s.alpha <= 0.35, "{e:?} {s:?}");
        }
    }

    #[test]
    fn the_density_scale_is_compact_and_ordered() {
        let steps = [space::HAIR, space::XXS, space::XS, space::SM, space::MD, space::LG, space::XL, space::XXL];
        assert!(steps.windows(2).all(|w| w[0] < w[1]));
        let radii = [radius::XS, radius::SM, radius::MD, radius::LG];
        assert!(radii.windows(2).all(|w| w[0] < w[1]) && radius::LG <= 6.0);
        assert_eq!(radius::nested(radius::LG, space::XS), 2.0);
        const { assert!(icon::SM < icon::MD && icon::MD < icon::LG) };
        // Icons fit their buttons with room for the hover fill.
        const { assert!(icon::LG + space::XS <= height::CONTROL) };
        // Motion stays in the 150-220 ms band (press and hover are quicker).
        const { assert!(dur::MOVE >= 0.15 && dur::OPEN <= dur::MAX && dur::MAX <= 0.22) };
        // Springs: snappy barely overshoots, gentle never does.
        const { assert!(Spring::SNAPPY.damping_ratio >= 0.9 && Spring::GENTLE.damping_ratio >= 1.0) };
        let k = Spring::SNAPPY.stiffness();
        assert!((k.sqrt() - std::f32::consts::TAU / 0.18).abs() < 1e-3);
    }
}

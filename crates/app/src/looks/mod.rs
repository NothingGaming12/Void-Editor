//! Looks: complete designs of the interface, each with its own palette,
//! sizes and material (a theme only recolours the default look).
//!
//! A look is one variant of [`LookId`] plus a module here. The hooks a look
//! can use, all of them neutral for [`LookId::Default`]:
//!
//! - [`LookId::theme`]: its own colours (`None` = the chosen theme);
//! - [`metrics`]: control and bar heights, gaps, text scale;
//! - [`LookId::style`]: the last word on egui's style;
//! - [`frame`]: how the main window's panels sit in it;
//! - [`Looks`]: what is drawn behind the interface and how the frame's shapes
//!   become the look's material (`glass`, `aero`, `pixel`; `material` tells what
//!   a shape stands for).
//!
//! The look in force is a thread-local ([`current`]), read by widgets that
//! draw themselves differently in one; it changes only between frames.

pub mod aero;
pub mod glass;
mod material;
pub mod palette;
pub mod pixel;

use crate::theme::Theme;
use std::cell::Cell;

/// A complete look of the interface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LookId {
    #[default]
    Default,
    LiquidGlass,
    FrutigerAero,
    CozyPixel,
}

impl LookId {
    pub const ALL: [Self; 4] = [Self::Default, Self::LiquidGlass, Self::FrutigerAero, Self::CozyPixel];

    /// The value in settings.toml (and of `--look`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::LiquidGlass => "liquid-glass",
            Self::FrutigerAero => "frutiger-aero",
            Self::CozyPixel => "cozy-pixel",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::LiquidGlass => "Liquid Glass (experimental)",
            Self::FrutigerAero => "Frutiger Aero (experimental)",
            Self::CozyPixel => "Cozy Pixel (experimental)",
        }
    }

    /// A line shown under the Look option while the look is chosen.
    pub fn notice(self) -> Option<&'static str> {
        match self {
            Self::Default | Self::FrutigerAero | Self::CozyPixel => None,
            Self::LiquidGlass => Some("Not affiliated with or endorsed by Apple."),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.key() == s)
    }

    /// The look's own colours; `None` = the theme chosen in Preferences.
    pub fn theme(self) -> Option<Theme> {
        match self {
            Self::Default | Self::CozyPixel => None,
            Self::LiquidGlass => Some(palette::liquid_glass()),
            Self::FrutigerAero => Some(palette::frutiger_aero()),
        }
    }

    /// `chosen`, the theme from Preferences, as this look paints with it: its
    /// own colours, or the same ones in its material.
    pub fn dress(self, chosen: Theme) -> Theme {
        match self {
            Self::CozyPixel => pixel::skin::dress(chosen),
            _ => self.theme().unwrap_or(chosen),
        }
    }

    fn metrics(self) -> &'static Metrics {
        match self {
            Self::Default => &Metrics::DEFAULT,
            Self::LiquidGlass => &Metrics::LIQUID_GLASS,
            Self::FrutigerAero => &Metrics::FRUTIGER_AERO,
            Self::CozyPixel => &Metrics::COZY_PIXEL,
        }
    }

    /// Adjust egui's style after `style::apply_look` filled it in.
    pub fn style(self, style: &mut egui::Style, compact: bool) {
        match self {
            Self::Default => {}
            Self::LiquidGlass => glass::style(style, compact),
            Self::FrutigerAero => aero::style(style, compact),
            Self::CozyPixel => pixel::style(style, compact),
        }
    }
}

/// Sizes a look may change, points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub control_h: f32,
    pub icon_button: f32,
    /// The title bar (custom) and the menu bar (system title bar), without the gap round them.
    pub title_bar_h: f32,
    pub menu_bar_h: f32,
    pub tool_bar_h: f32,
    pub status_bar_h: f32,
    /// Between the floating panels, and round the window's edge (0 = edge to edge).
    pub gap: f32,
    /// Padding inside the side panels and at the ends of bars.
    pub pad: f32,
    /// Scale of every face.
    pub text: f32,
}

impl Metrics {
    const DEFAULT: Self = Self {
        control_h: crate::style::CONTROL_H,
        icon_button: crate::style::ICON_BUTTON,
        title_bar_h: crate::titlebar::HEIGHT,
        menu_bar_h: crate::style::TOP_BAR_H,
        tool_bar_h: crate::style::TOOL_BAR_H,
        status_bar_h: crate::style::STATUS_BAR_H,
        gap: 0.0,
        pad: crate::style::S8,
        text: 1.0,
    };
    const LIQUID_GLASS: Self = Self {
        control_h: 26.0,
        icon_button: 26.0,
        title_bar_h: 40.0,
        menu_bar_h: 40.0,
        tool_bar_h: 42.0,
        status_bar_h: 24.0,
        gap: 9.0,
        pad: 12.0,
        text: 1.04,
    };
    const FRUTIGER_AERO: Self = Self {
        control_h: 25.0,
        icon_button: 25.0,
        title_bar_h: 38.0,
        menu_bar_h: 38.0,
        tool_bar_h: 40.0,
        status_bar_h: 24.0,
        gap: 8.0,
        pad: 11.0,
        text: 1.02,
    };
    /// Whole art pixels (`pixel::CELL`) wherever a control's size shows.
    const COZY_PIXEL: Self = Self {
        control_h: 15.0 * pixel::CELL,
        icon_button: 16.0 * pixel::CELL,
        title_bar_h: 20.0 * pixel::CELL,
        menu_bar_h: 20.0 * pixel::CELL,
        tool_bar_h: 22.0 * pixel::CELL,
        status_bar_h: 14.0 * pixel::CELL,
        gap: 3.0 * pixel::CELL,
        pad: 9.0 * pixel::CELL,
        // Only the height of a line: the letters are bitmaps of one size.
        text: 1.2,
    };
}

thread_local!(static CURRENT: Cell<LookId> = const { Cell::new(LookId::Default) });

/// The look in force on this (the interface's) thread.
pub fn current() -> LookId {
    CURRENT.get()
}

/// Whether the interface is glass right now.
pub fn is_glass() -> bool {
    current() == LookId::LiquidGlass
}

/// Whether every shape goes onto one pixel grid (`pixel`).
pub fn is_pixel() -> bool {
    current() == LookId::CozyPixel
}

/// Whether the look has a material of its own: floating panels, coded
/// translucent fills, its own backdrop. Everything but the default look.
pub fn is_own() -> bool {
    current() != LookId::Default
}

/// The id salt of a resizable panel (the default look's hashes like the plain name): each look remembers its own sizes, so
/// switching leaves the others' alone.
pub fn panel_id(name: &'static str) -> std::borrow::Cow<'static, str> {
    match current() {
        LookId::Default => name.into(),
        look => format!("{name}-{}", look.key()).into(),
    }
}

/// A filled rectangle whose colour is the user's (a caption's box), not a
/// surface of the interface: no look turns it into its material.
pub fn real_colour(rect: egui::Rect, radius: impl Into<egui::CornerRadius>, fill: egui::Color32) -> egui::Shape {
    let mut r = egui::epaint::RectShape::filled(rect, radius, fill);
    if is_own() {
        r.round_to_pixels = Some(false);
    }
    r.into()
}

/// Whether `r` may stand for a surface at all: plain, evenly rounded (half a
/// colour swatch is not) and not a [`real_colour`].
fn may_be_surface(r: &egui::epaint::RectShape) -> bool {
    let c = r.corner_radius;
    r.blur_width == 0.0
        && r.brush.is_none()
        && r.round_to_pixels != Some(false)
        && c != egui::CornerRadius::ZERO
        && (c.nw, c.sw) == (c.ne, c.se)
}

/// Whether the look is dark ink on light panels.
pub fn is_light() -> bool {
    match current() {
        LookId::FrutigerAero => true,
        LookId::CozyPixel => pixel::skin::skin().light,
        _ => false,
    }
}

/// Corner radius of the pictures in the media list (0 = square).
pub fn thumb_radius() -> f32 {
    match current() {
        LookId::Default | LookId::CozyPixel => 0.0,
        LookId::LiquidGlass => 7.0,
        LookId::FrutigerAero => 5.0,
    }
}

/// Corner radius of clips and blocks (`None` = the design system's).
pub fn clip_radius() -> Option<u8> {
    match current() {
        LookId::Default => None,
        LookId::LiquidGlass => Some(glass::CLIP_R),
        LookId::FrutigerAero => Some(aero::CLIP_R),
        LookId::CozyPixel => Some(pixel::CLIP_R),
    }
}

/// What stands in the disabled Theme and Accent controls.
pub fn own_names() -> (&'static str, &'static str) {
    match current() {
        LookId::Default | LookId::CozyPixel => ("", ""),
        LookId::LiquidGlass => ("Liquid Glass colours", "Ice"),
        LookId::FrutigerAero => ("Frutiger Aero colours", "Sky blue"),
    }
}

pub fn set_current(look: LookId) {
    CURRENT.set(look);
}

/// The sizes of the look in force.
pub fn metrics() -> &'static Metrics {
    current().metrics()
}

/// A part of the main window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The title or menu bar.
    Top,
    /// The tools and transport between the preview and the timeline.
    Tools,
    Timeline,
    Status,
    /// The media list.
    Left,
    /// The properties.
    Right,
    /// The preview; `true` while it shows the start screen.
    Centre(bool),
}

/// The frame of `part`: `flat` as it is, in a look without floating panels.
pub fn frame(part: Part, flat: egui::Frame) -> egui::Frame {
    match current() {
        LookId::Default => flat,
        LookId::LiquidGlass => glass::frame(part, flat),
        LookId::FrutigerAero => aero::frame(part, flat),
        LookId::CozyPixel => pixel::frame(part, flat),
    }
}

/// `h` plus the gaps `part`'s frame adds above and below it.
pub fn outer_height(part: Part, h: f32) -> f32 {
    h + frame(part, egui::Frame::NONE).outer_margin.sum().y
}

/// The looks of this run: which one is wanted, which one is drawn, and why
/// they differ.
pub struct Looks {
    /// The choice last followed by [`Looks::follow`].
    followed: Option<LookId>,
    /// `--look`: what this run starts with, never saved. Choosing a look in
    /// Preferences ends it ([`Looks::chosen`]).
    forced: Option<LookId>,
    /// Why this computer can't draw Liquid Glass (`None` = it can).
    pub glass_problem: Option<String>,
    pub glass: glass::State,
    pub aero: aero::State,
    pub pixel: pixel::State,
}

impl Looks {
    pub fn new(rs: &eframe::egui_wgpu::RenderState) -> Self {
        Self {
            followed: None,
            forced: forced_by_args(),
            glass_problem: glass::support(rs).err(),
            glass: Default::default(),
            aero: Default::default(),
            pixel: Default::default(),
        }
    }

    /// No look was asked for yet (the first frame).
    pub fn is_new(&self) -> bool {
        self.followed.is_none()
    }

    /// Between two frames (and before the first): whether the choice in
    /// Preferences changed since the last frame, and if so the look to draw
    /// now and why it is not the chosen one. A compare while nothing changed.
    pub fn follow(
        &mut self,
        wanted: LookId,
        ctx: &egui::Context,
        rs: &eframe::egui_wgpu::RenderState,
    ) -> Option<(LookId, Option<String>)> {
        let wanted = self.wanted(wanted);
        if self.followed == Some(wanted) {
            return None;
        }
        self.followed = Some(wanted);
        let (mut look, mut why) = self.resolve(wanted);
        if look == LookId::LiquidGlass && !self.glass.prepare(rs) {
            self.glass_problem = self.glass.failed.clone();
            (look, why) = self.resolve(wanted);
        }
        if look == LookId::FrutigerAero
            && let Err(e) = self.aero.prepare(rs)
        {
            why = Some(format!("Frutiger Aero isn't available here, so the default look is used: {e}."));
            look = LookId::Default;
        }
        if look != LookId::LiquidGlass {
            self.glass.stop(rs);
        }
        if look != LookId::FrutigerAero {
            self.aero.stop(rs);
        }
        if look == LookId::CozyPixel {
            self.pixel.start(ctx)
        } else {
            self.pixel.stop(ctx)
        }
        Some((look, why))
    }

    /// The look asked for while `saved` is the one in the settings: that of
    /// `--look` until another is chosen.
    pub fn wanted(&self, saved: LookId) -> LookId {
        self.forced.unwrap_or(saved)
    }

    /// A look was chosen in Preferences (even the one already saved): from
    /// now on the settings decide, whatever this run was started with.
    pub fn chosen(&mut self) {
        self.forced = None;
    }

    /// The look to draw when `saved` is the one in the settings, and the
    /// message to show if it is not the one asked for.
    pub fn resolve(&self, saved: LookId) -> (LookId, Option<String>) {
        resolve(self.wanted(saved), self.glass_problem.as_deref())
    }
}

fn resolve(wanted: LookId, glass_problem: Option<&str>) -> (LookId, Option<String>) {
    match (wanted, glass_problem) {
        (LookId::LiquidGlass, Some(why)) => {
            (LookId::Default, Some(format!("Liquid Glass isn't available here, so the default look is used: {why}.")))
        }
        _ => (wanted, None),
    }
}

/// `--look NAME` (read here because the first frame's style needs it).
fn forced_by_args() -> Option<LookId> {
    let mut args = std::env::args().skip_while(|a| a != "--look");
    args.next()?;
    args.next().and_then(|v| LookId::parse(&v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip() {
        for l in LookId::ALL {
            assert_eq!(LookId::parse(l.key()), Some(l));
        }
        assert_eq!(LookId::parse("fancy"), None);
        assert_eq!(LookId::default().key(), "default");
    }

    /// The default look changes nothing: same sizes, frames and theme as without looks.
    #[test]
    fn the_default_look_is_neutral() {
        assert_eq!(current(), LookId::Default);
        let m = metrics();
        assert_eq!((m.control_h, m.icon_button), (crate::style::CONTROL_H, crate::style::ICON_BUTTON));
        assert_eq!((m.title_bar_h, m.menu_bar_h), (crate::titlebar::HEIGHT, crate::style::TOP_BAR_H));
        assert_eq!((m.tool_bar_h, m.status_bar_h), (crate::style::TOOL_BAR_H, crate::style::STATUS_BAR_H));
        assert_eq!((m.gap, m.text), (0.0, 1.0));
        let flat = egui::Frame::NONE.fill(egui::Color32::RED).inner_margin(5.0);
        for part in [Part::Top, Part::Tools, Part::Timeline, Part::Status, Part::Left, Part::Right, Part::Centre(true)]
        {
            assert_eq!(frame(part, flat), flat);
        }
        assert_eq!(outer_height(Part::Top, 32.0), 32.0);
        assert!(LookId::Default.theme().is_none());
        // A clone: two default styles differ in their number formatter's address.
        let before = egui::Style::default();
        let mut style = before.clone();
        LookId::Default.style(&mut style, false);
        assert!(style == before);
    }

    /// A computer that can't draw the glass gets the default look and is told why.
    #[test]
    fn an_unsupported_look_falls_back_with_a_reason() {
        let (look, why) = resolve(LookId::LiquidGlass, Some("no graphics card is in use"));
        assert_eq!(look, LookId::Default);
        assert!(why.unwrap().contains("no graphics card is in use"));
        assert_eq!(resolve(LookId::LiquidGlass, None), (LookId::LiquidGlass, None));
        assert_eq!(resolve(LookId::Default, Some("x")), (LookId::Default, None));
    }

    /// `--look` only starts the run: any choice in Preferences ends it, also of the look already saved.
    #[test]
    fn a_choice_in_preferences_beats_the_command_line() {
        for forced in LookId::ALL {
            for saved in LookId::ALL {
                let mut looks = Looks {
                    followed: None,
                    forced: Some(forced),
                    glass_problem: None,
                    glass: Default::default(),
                    aero: Default::default(),
                    pixel: Default::default(),
                };
                assert_eq!(looks.resolve(saved).0, forced);
                looks.chosen();
                assert_eq!(looks.resolve(saved).0, saved);
            }
        }
    }
}

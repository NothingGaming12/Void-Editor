//! Sizes, fonts and egui styling shared by the whole UI. Colours come from
//! [`crate::theme::Theme`]; this module is the spacing scale, the type scale
//! and the bundled fonts, so every panel and dialog measures the same way.

#![allow(dead_code)] // a scale: not every step is used everywhere

use crate::theme::{Theme, with_alpha};
use egui::{CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle, Vec2};
use std::sync::Arc;

/// Spacing scale (px): gaps and paddings are picked from these.
pub const S2: f32 = 2.0;
pub const S4: f32 = 4.0;
pub const S6: f32 = 6.0;
pub const S8: f32 = 8.0;
pub const S12: f32 = 12.0;
pub const S16: f32 = 16.0;

/// Height of a control in panels and bars.
pub const CONTROL_H: f32 = 22.0;
/// Height of a control in dialogs.
pub const DIALOG_CONTROL_H: f32 = 26.0;
/// Square icon button size and the icon inside it.
pub const ICON_BUTTON: f32 = 22.0;
pub const ICON: f32 = 14.0;
/// Corner radii: clips and small toggles, controls, dialogs and menus.
pub const RADIUS_SMALL: f32 = 3.0;
pub const RADIUS: f32 = 4.0;
pub const RADIUS_WINDOW: u8 = 8;
/// Bars of the main window.
pub const TOP_BAR_H: f32 = 28.0;
pub const TOOL_BAR_H: f32 = 32.0;
pub const STATUS_BAR_H: f32 = 20.0;
/// Width of the label column in the properties panel and dialogs.
pub const LABEL_W: f32 = 84.0;

/// Type scale (px).
pub const TEXT_MICRO: f32 = 10.5;
pub const TEXT_SMALL: f32 = 11.5;
pub const TEXT_BODY: f32 = 12.5;
pub const TEXT_TITLE: f32 = 14.0;
pub const TEXT_DISPLAY: f32 = 20.0;

/// Grid-fit glyph stems horizontally as well as vertically. egui's default
/// keeps the unhinted advance widths and only snaps vertically, which leaves
/// vertical stems straddling two pixels: soft small text on a 1080p/1440p
/// monitor. egui places glyphs from the shaper's advances anyway, so this
/// changes sharpness, not layout.
const HINTING: egui::epaint::text::HintingTarget =
    egui::epaint::text::HintingTarget::Smooth(egui::epaint::text::SmoothHinting {
        light: false,
        symmetric_rendering: true,
        preserve_linear_metrics: false,
    });

/// Glyph coverage to alpha. egui's dark-mode default (`2c - c^2`, about gamma
/// 0.5) thickens light-on-dark text but smears dark text on light fills (the
/// mauve primary buttons); linear makes light text thin and grey. 0.75 keeps
/// both crisp (compared side by side on screenshots).
pub const TEXT_GAMMA: f32 = 0.75;

/// Text rendering: no sub-pixel binning (each glyph sits on whole pixels, so
/// it is rasterized sharp instead of at a fractional offset) and
/// [`TEXT_GAMMA`].
pub fn text_options(base: egui::epaint::text::TextOptions) -> egui::epaint::text::TextOptions {
    egui::epaint::text::TextOptions {
        subpixel_binning: false,
        font_hinting: true,
        color_transfer_function: egui::epaint::FontColorTransferFunction::Gamma(TEXT_GAMMA),
        ..base
    }
}

/// Font family name of the semibold UI face.
const SEMIBOLD: &str = "semibold";

/// The semibold UI face at `size` (section headers, titles, primary buttons).
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// The monospace face at `size` (timecode, ruler, numbers).
pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

/// Font definitions: Inter for the UI, JetBrains Mono for numbers, with
/// egui's built-in fonts kept behind them as fallbacks for missing glyphs.
pub fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8]| {
        let mut data = egui::FontData::from_static(bytes);
        data.tweak.hinting_target = HINTING;
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
    };
    add("Inter", include_bytes!("../assets/fonts/Inter-Regular.ttf"));
    add("Inter SemiBold", include_bytes!("../assets/fonts/Inter-SemiBold.ttf"));
    add("JetBrains Mono", include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"));
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let with = |first: &str| std::iter::once(first.to_owned()).chain(fallback.iter().cloned()).collect::<Vec<_>>();
    fonts.families.insert(FontFamily::Proportional, with("Inter"));
    fonts.families.insert(FontFamily::Name(SEMIBOLD.into()), with("Inter SemiBold"));
    fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "JetBrains Mono".to_owned());
    fonts
}

/// Install the fonts (once, at start-up).
pub fn install_fonts(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
}

/// Scroll bars of every scroll area (panels, lists, dialogs, combo popups).
///
/// **Solid, not floating:** a floating bar is drawn over the content and
/// covered the values at the right edge of the properties panel whenever the
/// pointer reached it. A solid bar reserves its own thin gutter
/// ([`egui::style::ScrollStyle::allocated_width`]) beside the content, so
/// it never covers anything; the handle shows faintly while idle.
pub fn scroll_style() -> egui::style::ScrollStyle {
    egui::style::ScrollStyle {
        bar_width: 6.0,
        bar_inner_margin: S4,
        bar_outer_margin: 0.0,
        dormant_handle_opacity: 0.35,
        dormant_background_opacity: 0.0,
        ..egui::style::ScrollStyle::solid()
    }
}

/// Appearance preferences that change sizes: text scale and compact spacing.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Look {
    /// Multiplies the base text styles (body, buttons, numbers, headings).
    pub font_scale: f32,
    /// Tighter item spacing and button padding.
    pub compact: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self { font_scale: 1.0, compact: false }
    }
}

/// Text scales offered in Preferences.
pub const FONT_SCALES: &[f32] = &[0.9, 1.0, 1.1, 1.2, 1.3];

/// Apply the theme's colours and this module's sizes to `ctx` (start-up and F5).
pub fn apply(ctx: &egui::Context, theme: &Theme) {
    apply_look(ctx, theme, Look::default());
}

/// [`apply`] with the appearance preferences.
pub fn apply_look(ctx: &egui::Context, theme: &Theme, look: Look) {
    let r = &theme.roles;
    let f = look.font_scale.clamp(0.75, 1.5);
    let mut style = (*ctx.global_style()).clone();
    style.visuals = theme.visuals();
    style.visuals.text_options = text_options(style.visuals.text_options);
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(TEXT_MICRO * f)),
        (TextStyle::Body, FontId::proportional(TEXT_BODY * f)),
        (TextStyle::Button, FontId::proportional(TEXT_BODY * f)),
        (TextStyle::Monospace, mono((TEXT_BODY - 0.5) * f)),
        (TextStyle::Heading, semibold(TEXT_TITLE * f)),
    ]
    .into();
    style.drag_value_text_style = TextStyle::Monospace;
    // Short hover fades only: nothing keeps the UI repainting.
    style.animation_time = 0.08;

    let s = &mut style.spacing;
    s.item_spacing = Vec2::new(S6, S4);
    s.button_padding = Vec2::new(S8, 3.0);
    s.interact_size = Vec2::new(40.0, CONTROL_H);
    s.window_margin = Margin::same(S12 as i8);
    s.menu_margin = Margin::same(S4 as i8);
    s.indent = S12;
    s.icon_width = 14.0;
    s.icon_width_inner = 8.0;
    s.icon_spacing = S6;
    s.slider_rail_height = 4.0;
    s.combo_height = 320.0;
    s.tooltip_width = 380.0;
    s.scroll = scroll_style();
    if look.compact {
        s.item_spacing = Vec2::new(S4, S2);
        s.button_padding = Vec2::new(S6, 1.0);
        s.interact_size.y = CONTROL_H - 2.0;
        s.window_margin = Margin::same(S8 as i8);
    }

    let v = &mut style.visuals;
    let radius = CornerRadius::same(RADIUS as u8);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = radius;
        w.expansion = 0.0;
    }
    v.window_corner_radius = CornerRadius::same(RADIUS_WINDOW);
    v.menu_corner_radius = CornerRadius::same(6);
    let shadow = |blur, y| egui::Shadow { offset: [0, y], blur, spread: 0, color: with_alpha(r.letterbox, 0.6) };
    v.window_shadow = shadow(24, 8);
    v.popup_shadow = shadow(12, 4);
    v.window_stroke = Stroke::new(1.0, r.border);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.striped = false;
    v.indent_has_left_vline = false;
    v.collapsing_header_frame = false;
    ctx.set_global_style(style);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The appearance preferences scale text and tighten spacing; the default look is unchanged.
    #[test]
    fn looks_scale_text_and_spacing() {
        let theme = Theme::load_default();
        let ctx = egui::Context::default();
        apply(&ctx, &theme);
        let plain = ctx.global_style();
        apply_look(&ctx, &theme, Look::default());
        assert_eq!(ctx.global_style().text_styles, plain.text_styles);
        apply_look(&ctx, &theme, Look { font_scale: 1.2, compact: true });
        let big = ctx.global_style();
        assert!((big.text_styles[&TextStyle::Body].size - TEXT_BODY * 1.2).abs() < 1e-4);
        assert!(big.spacing.item_spacing.y < plain.spacing.item_spacing.y);
    }

    /// Scroll bars take their own gutter: content never extends under them.
    #[test]
    fn scroll_bars_never_cover_content() {
        let style = scroll_style();
        assert!(!style.floating);
        assert!(style.allocated_width() >= 8.0);
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        apply(&ctx, &Theme::load_default());
        let mut widths = None;
        // The second frame knows the content overflows and shows the bar.
        for _ in 0..2 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                let outer = ui.available_width();
                egui::ScrollArea::vertical().max_height(100.0).auto_shrink([false, false]).show(ui, |ui| {
                    widths = Some((outer, ui.available_width()));
                    for i in 0..50 {
                        ui.label(format!("row {i}"));
                    }
                });
            });
            out.textures_delta.clear();
        }
        let (outer, inner) = widths.expect("scroll area ran");
        assert!(outer - inner >= style.bar_width, "outer {outer}, inner {inner}");
    }

    /// The bundled faces load, lead their families, and egui's fonts stay as fallbacks.
    #[test]
    fn bundled_fonts_lead_their_families() {
        let f = fonts();
        assert_eq!(f.families[&FontFamily::Proportional][0], "Inter");
        assert_eq!(f.families[&FontFamily::Name(SEMIBOLD.into())][0], "Inter SemiBold");
        assert_eq!(f.families[&FontFamily::Monospace][0], "JetBrains Mono");
        assert!(f.families[&FontFamily::Proportional].len() > 1);
        // Crisp small text: grid-fitted both ways, whole-pixel glyphs, no smear on light fills.
        for name in ["Inter", "Inter SemiBold", "JetBrains Mono"] {
            assert_eq!(f.font_data[name].tweak.hinting_target, HINTING, "{name}");
        }
        // Laying out text in every style must not panic on a missing family.
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        apply(&ctx, &Theme::load_default());
        let mut out = ctx.run_ui(Default::default(), |ui| {
            ui.label("Body 0:04:07.800");
            ui.label(egui::RichText::new("Title").font(semibold(TEXT_TITLE)));
            ui.monospace("0:00");
        });
        out.textures_delta.clear(); // no renderer in tests
        let o = ctx.global_style().visuals.text_options;
        assert!(o.font_hinting && !o.subpixel_binning);
        assert_eq!(o.color_transfer_function, egui::epaint::FontColorTransferFunction::Gamma(TEXT_GAMMA));
        // The coverage curve sits between egui's dark default (thick) and linear (thin).
        let half = o.color_transfer_function.alpha_from_coverage(0.5);
        assert!(half > 0.5 && half < 0.75, "{half}");
    }
}

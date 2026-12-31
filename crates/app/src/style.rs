//! Sizes, fonts and egui styling shared by the whole UI. Colours come from
//! [`crate::theme::Theme`]; this module is the spacing scale, the type scale
//! and the bundled fonts, so every panel and dialog measures the same way.

#![allow(dead_code)] // a scale: not every step is used everywhere

use crate::design::tokens::{self, Elevation, Quality};
use crate::theme::{Theme, with_alpha};
use egui::{FontFamily, FontId, Margin, Stroke, TextStyle, Vec2};
use std::sync::Arc;

/// Spacing scale (px): gaps and paddings are picked from these (mirrors
/// `design::tokens::space`: `S2` = XXS … `S16` = XL).
pub const S2: f32 = tokens::space::XXS;
pub const S4: f32 = tokens::space::XS;
pub const S6: f32 = tokens::space::SM;
pub const S8: f32 = tokens::space::MD;
pub const S12: f32 = tokens::space::LG;
pub const S16: f32 = tokens::space::XL;
/// Empty states and the start screen (`tokens::space::XXL`).
pub const XXL_GAP: f32 = tokens::space::XXL;

/// Height of a control in panels and bars.
pub const CONTROL_H: f32 = tokens::height::CONTROL;
/// Height of a control in dialogs.
pub const DIALOG_CONTROL_H: f32 = tokens::height::DIALOG;
/// Square icon button size and the icon inside it.
pub const ICON_BUTTON: f32 = tokens::height::CONTROL;
pub const ICON: f32 = tokens::icon::SM;
/// Corner radii (`design::tokens::radius`): list rows and tags, controls,
/// menus and popovers, dialogs and windows.
pub const RADIUS_SMALL: f32 = tokens::radius::SM;
pub const RADIUS: f32 = tokens::radius::SM;
pub const RADIUS_MENU: f32 = tokens::radius::MD;
pub const RADIUS_WINDOW: f32 = tokens::radius::LG;
/// Bars of the main window.
pub const TOP_BAR_H: f32 = tokens::height::TITLE_BAR;
pub const TOOL_BAR_H: f32 = tokens::height::TOOL_BAR;
pub const STATUS_BAR_H: f32 = tokens::height::STATUS_BAR;
/// Width of the label column in the properties panel and dialogs.
pub const LABEL_W: f32 = 84.0;
/// Narrowest the properties panel can be dragged: every property row fits
/// (the text Effects grid needs about 150 next to a shortened label).
pub const PROPS_MIN_W: f32 = 220.0;
/// Columns of a property row with a colour and amounts (text Effects): the
/// swatch and each number field, fixed so every row lines up and nothing overlaps.
pub const SWATCH_W: f32 = 24.0;
pub const PROP_FIELD_W: f32 = 58.0;

/// [`CONTROL_H`] and [`ICON_BUTTON`] in the look in force (`crate::looks`).
pub fn control_h() -> f32 {
    crate::looks::metrics().control_h
}
pub fn icon_button() -> f32 {
    crate::looks::metrics().icon_button
}

/// Type scale (px; mirrors `design::tokens::text`).
pub const TEXT_MICRO: f32 = tokens::text::MICRO;
pub const TEXT_SMALL: f32 = tokens::text::SMALL;
pub const TEXT_BODY: f32 = tokens::text::BODY;
pub const TEXT_TITLE: f32 = tokens::text::TITLE;
pub const TEXT_HEADING: f32 = tokens::text::HEADING;
pub const TEXT_DISPLAY: f32 = tokens::text::DISPLAY;
pub const TEXT_FIGURE: f32 = tokens::text::FIGURE;

/// The hinting target of the bundled faces: "normal" smooth hinting that may
/// grid-fit horizontally. In practice it renders exactly like egui's default
/// and light hinting (pixel-identical screenshots, December 2026): the faces
/// carry no TrueType instructions, and skrifa's auto-hinter fits vertically
/// only. egui places glyphs from the shaper's advances either way, so this
/// never changes layout.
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

/// Text rendering: hinting, sub-pixel binning and [`TEXT_GAMMA`].
///
/// **Sub-pixel binning stays on** (egui's default). Without it every glyph's
/// position was rounded to a whole pixel on its own, up to half a pixel from
/// where the layout put it, so two neighbouring gaps could differ by a whole
/// pixel: letters bunched up or drifted apart ("Ma tch", "proj ect"), most
/// visibly at fractional scales. With it each glyph is drawn at the nearest
/// quarter pixel; the spacing error measured on the Export dialog fell from
/// 0.17-0.34 px to 0.04-0.19 px (average, scales 1 to 2) with stems as sharp
/// as before. Layout is unchanged (it comes from the shaper's advances).
pub fn text_options(base: egui::epaint::text::TextOptions) -> egui::epaint::text::TextOptions {
    egui::epaint::text::TextOptions {
        subpixel_binning: true,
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
        data.tweak.scale = crate::looks::metrics().text;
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

/// Install the fonts (at start-up, and when the look changes).
pub fn install_fonts(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.add_font_provider(Arc::new(SystemFonts::default()));
}

/// The operating system's fonts, for characters ours lack: CJK, Thai, Hebrew
/// or emoji in a file name. They are listed when the first such character is
/// shown, not at start-up: listing them alone cost 0.4 ms per frame while
/// scrubbing (`docs/history/fixes-1.3.md`), and most sessions never need them.
#[derive(Default)]
struct SystemFonts {
    provider: std::sync::OnceLock<egui_system_font_provider::SystemFontProvider>,
    /// The library gave up: it panics where fontconfig knows no font at all.
    /// Such characters then stay boxes, as before.
    broken: std::sync::atomic::AtomicBool,
}

impl egui::epaint::text::FontProvider for SystemFonts {
    fn font_for(&self, request: &egui::epaint::text::FallbackRequest<'_>) -> Option<egui::epaint::text::FontInsert> {
        use std::sync::atomic::Ordering::Relaxed;
        if self.broken.load(Relaxed) {
            return None;
        }
        let ask = || self.provider.get_or_init(Default::default).font_for(request);
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(ask)).unwrap_or_else(|_| {
            log::warn!("this system's fonts can't be listed: characters outside the bundled fonts show as boxes");
            self.broken.store(true, Relaxed);
            None
        })
    }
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

/// Appearance preferences that change the style: text scale, compact
/// spacing and the effects quality (shadows of menus and dialogs).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Look {
    /// Multiplies the base text styles (body, buttons, numbers, headings).
    pub font_scale: f32,
    /// Tighter item spacing and button padding.
    pub compact: bool,
    /// Effects quality: how strong the shadows of floating surfaces are.
    pub quality: Quality,
    /// Reduce animations: egui's own fades and openings take no time.
    pub reduce_motion: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self { font_scale: 1.0, compact: false, quality: Quality::default(), reduce_motion: false }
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
    crate::themes::set_scrim(ctx, r.scrim);
    let f = look.font_scale.clamp(0.75, 1.5);
    let mut style = (*ctx.global_style()).clone();
    style.visuals = theme.visuals();
    style.visuals.text_options = text_options(style.visuals.text_options);
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(TEXT_SMALL * f)),
        (TextStyle::Body, FontId::proportional(TEXT_BODY * f)),
        (TextStyle::Button, FontId::proportional(TEXT_BODY * f)),
        (TextStyle::Monospace, mono((TEXT_BODY - 0.5) * f)),
        (TextStyle::Heading, semibold(TEXT_TITLE * f)),
    ]
    .into();
    style.drag_value_text_style = TextStyle::Monospace;
    // egui's own animations (menus, popups, tooltips and windows fading in,
    // collapsing sections opening) take the opening time; none with Reduce
    // animations. They repaint only while they run.
    style.animation_time = if look.reduce_motion { 0.0 } else { tokens::dur::OPEN };

    // The compact density scale (docs/design-system.md, section 4): 22 px
    // controls, 4 px between rows and related controls, 8 px inside buttons.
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
    let radius = tokens::radius::corners(RADIUS);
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
    v.window_corner_radius = tokens::radius::corners(RADIUS_WINDOW);
    v.menu_corner_radius = tokens::radius::corners(RADIUS_MENU);
    // Flat surfaces; only what floats casts a small, soft shadow (section 7),
    // none at Low quality (the 1 px border carries the edge).
    let shadow = |e: Elevation| match e.shadow(look.quality) {
        Some(sh) => egui::Shadow {
            offset: [0, sh.offset_y.round() as i8],
            blur: sh.blur.round() as u8,
            spread: 0,
            color: with_alpha(r.shadow, sh.alpha),
        },
        None => egui::Shadow::NONE,
    };
    v.window_shadow = shadow(Elevation::Dialog);
    v.popup_shadow = shadow(Elevation::Popover);
    v.window_stroke = Stroke::new(1.0, r.border);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.striped = false;
    v.indent_has_left_vline = false;
    v.collapsing_header_frame = false;
    crate::looks::current().style(&mut style, look.compact);
    ctx.set_global_style(style);
    ctx.data_mut(|d| d.insert_temp(applied_id(), look));
}

fn applied_id() -> egui::Id {
    egui::Id::unique("style-look")
}

/// Re-apply the style when `look` differs from the one applied last (the
/// effects quality can change at run time). Called once per frame: a read
/// and a compare, nothing else, while nothing changed.
pub fn ensure_look(ctx: &egui::Context, theme: &Theme, look: Look) {
    if ctx.data(|d| d.get_temp::<Look>(applied_id())) != Some(look) {
        apply_look(ctx, theme, look);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The appearance preferences scale text and tighten spacing; the default look is unchanged.
    /// A character our fonts lack comes from the system's, and the lookup
    /// itself is all that starts them. Skips on a system without such a font.
    #[test]
    fn missing_characters_use_a_system_font() {
        use egui::epaint::text::{FallbackRequest, FontProvider as _};
        let fonts = SystemFonts::default();
        assert!(fonts.provider.get().is_none(), "nothing is listed before it is needed");
        let Some(found) = fonts.font_for(&FallbackRequest { cluster: "日", family: &FontFamily::Proportional }) else {
            eprintln!("skipped: no system font for Japanese");
            return;
        };
        assert!(found.name.starts_with("system:"), "{}", found.name);
    }

    #[test]
    fn looks_scale_text_and_spacing() {
        let theme = Theme::load_default();
        let ctx = egui::Context::default();
        apply(&ctx, &theme);
        let plain = ctx.global_style();
        apply_look(&ctx, &theme, Look::default());
        assert_eq!(ctx.global_style().text_styles, plain.text_styles);
        apply_look(&ctx, &theme, Look { font_scale: 1.2, compact: true, ..Look::default() });
        let big = ctx.global_style();
        assert!((big.text_styles[&TextStyle::Body].size - TEXT_BODY * 1.2).abs() < 1e-4);
        assert!(big.spacing.item_spacing.y < plain.spacing.item_spacing.y);
    }

    /// Shadows follow the effects quality; `ensure_look` re-applies only on a change.
    #[test]
    fn shadows_follow_the_effects_quality() {
        let theme = Theme::load_default();
        let ctx = egui::Context::default();
        apply_look(&ctx, &theme, Look { quality: Quality::Low, ..Look::default() });
        assert_eq!(ctx.global_style().visuals.window_shadow, egui::Shadow::NONE);
        ensure_look(&ctx, &theme, Look { quality: Quality::High, ..Look::default() });
        let high = ctx.global_style().visuals.window_shadow;
        assert_eq!(high.blur, 16);
        assert_eq!(ctx.global_style().visuals.popup_shadow.blur, 8);
        // Unchanged: nothing is re-applied (the style object stays the same).
        let before = ctx.global_style();
        ensure_look(&ctx, &theme, Look { quality: Quality::High, ..Look::default() });
        assert!(std::sync::Arc::ptr_eq(&before, &ctx.global_style()));
        // Token radii: controls SM, menus MD, windows LG.
        let v = &ctx.global_style().visuals;
        assert_eq!(v.widgets.inactive.corner_radius, tokens::radius::corners(tokens::radius::SM));
        assert_eq!(v.menu_corner_radius, tokens::radius::corners(tokens::radius::MD));
        assert_eq!(v.window_corner_radius, tokens::radius::corners(tokens::radius::LG));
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
        // The second frame knows the content overflows and shows the bar;
        // its gutter then eases in over egui's animation time (the opening
        // time, `dur::OPEN`), so look once that has passed.
        for frame in 0..20 {
            let input = egui::RawInput { time: Some(frame as f64 / 30.0), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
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
        // Hinted, evenly spaced (sub-pixel binning) small text, no smear on light fills.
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
        assert!(o.font_hinting && o.subpixel_binning);
        assert_eq!(o.color_transfer_function, egui::epaint::FontColorTransferFunction::Gamma(TEXT_GAMMA));
        // The coverage curve sits between egui's dark default (thick) and linear (thin).
        let half = o.color_transfer_function.alpha_from_coverage(0.5);
        assert!(half > 0.5 && half < 0.75, "{half}");
    }
}

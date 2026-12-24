//! The colours of the looks that bring their own.

use crate::theme::{ClipKind, Theme};
use egui::Color32;

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// White light `a` strong: a control lifted off the glass.
pub(super) const fn light(a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(a, a, a, a)
}

/// Shade `a` strong: a well pressed into it.
pub(super) const fn shade(a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(0, 0, 0, a)
}

/// Rest, hover and pressed strength of a glass control (see `glass::control`).
pub const REST: u8 = 38;
pub const HOVER: u8 = 72;
pub const PRESSED: u8 = 104;

/// Fill of the floating panels, menus and windows: `glass` turns shapes with
/// it into glass, so it is seen only if that ever fails.
pub const PANEL: Color32 = rgb(0x171d2b);
/// Fill of the timeline's denser glass.
pub const DENSE: Color32 = rgb(0x0c1019);
/// The deep glass blue of filled controls; light text on it reads at 5:1.
const DEEP: Color32 = rgb(0x146a97);
const DEEP_HOVER: Color32 = rgb(0x1a76a5);

/// Active toggles, selected rows, the filled part of a slider: the accent deep in the glass.
pub const LIT: Color32 = Color32::from_rgba_premultiplied(18, 82, 113, 165);

/// Cool white ink and one icy accent on dark glass; the colour comes from
/// what is behind it.
pub fn liquid_glass() -> Theme {
    let mut t = Theme::nothing().clone();
    t.name = "Liquid Glass".into();
    let (ice, text) = (rgb(0x9be8ff), rgb(0xf5f8fc));
    let r = &mut t.roles;
    r.panel = PANEL;
    r.raised = PANEL;
    r.letterbox = rgb(0x05070c);
    r.scrim = rgb(0x03050a);
    r.lanes = rgb(0x121824);
    r.timeline = Color32::TRANSPARENT;
    r.ruler = Color32::TRANSPARENT;
    r.track_header = Color32::TRANSPARENT;
    r.field = shade(92);
    r.widget = light(REST);
    r.widget_hover = light(HOVER);
    r.widget_active = light(PRESSED);
    r.border = light(52);
    r.border_subtle = light(26);
    r.clip_border = light(40);
    r.clip_hover = light(120);
    r.gridline = light(20);
    r.tick_minor = light(60);
    r.tick_major = light(100);
    r.text = text;
    r.text_secondary = rgb(0xd3dbe7);
    r.text_hint = rgb(0xb3bfd0);
    r.text_disabled = rgb(0x8794a8);
    r.accent = ice;
    r.accent_hover = rgb(0xcff4ff);
    r.on_accent = rgb(0x06222c);
    r.on_fill = text;
    r.focus = ice;
    r.glow = ice;
    r.selection = rgb(0xe9f7ff);
    r.playhead = rgb(0xf4fbff);
    r.clip_video = rgb(0x4d9de8);
    r.clip_image = rgb(0x5cc6dd);
    r.clip_audio = rgb(0x3ccf9f);
    r.clip_text = rgb(0xf07fb4);
    r.clip_zoom = rgb(0xb58cff);
    r.clip_blur = rgb(0x6d93ff);
    r.clip_shake = rgb(0xffa65c);
    r.clip_shape = rgb(0x8fdc5e);
    r.clip_transition = rgb(0xf0d469);
    r.marker = rgb(0xffd98a);
    r.danger = rgb(0xff8a94);
    r.destructive = r.danger;
    r.warning = rgb(0xffd27a);
    r.success = rgb(0x7fe8b4);
    r.proxy_ready = r.success;
    r.proxy_building = r.warning;
    r.info = ice;
    r.highlight = ice;
    r.shadow = Color32::BLACK;
    t.clip_fill_mix = 0.62;
    t.selection_alpha = 0.16;
    t.palette.clear();
    t.derive();
    // `derive` works on opaque colours; the glass ones are set by hand.
    t.light = false;
    t.overlay = Theme::nothing().overlay.clone();
    (t.overlay.accent, t.overlay.accent_hover) = (ice, t.roles.accent_hover);
    (t.overlay.focus, t.overlay.glow, t.overlay.selection, t.overlay.playhead) = (ice, ice, ice, ice);
    t.accent_fill = LIT;
    t.accent_pressed = LIT.gamma_multiply(1.3);
    t.primary = Color32::from_rgba_unmultiplied(DEEP.r(), DEEP.g(), DEEP.b(), 215);
    t.primary_hover = Color32::from_rgba_unmultiplied(DEEP_HOVER.r(), DEEP_HOVER.g(), DEEP_HOVER.b(), 215);
    t.danger_fill = Color32::from_rgba_unmultiplied(0xb4, 0x30, 0x42, 215);
    // Clearer hues than the default look's calm bands: they sit on near-black glass.
    let bands = ClipKind::ALL.map(|k| crate::theme::clip_band_of(t.clip_color(k), text, 4.6, 0.62));
    t.set_clip_bands(bands);
    t
}

/// What the code of translucent widget fills looks like in every look (see `material`).
fn coded_widgets(t: &mut Theme) {
    let r = &mut t.roles;
    r.widget = light(REST);
    r.widget_hover = light(HOVER);
    r.widget_active = light(PRESSED);
    r.timeline = Color32::TRANSPARENT;
    r.ruler = Color32::TRANSPARENT;
    r.track_header = Color32::TRANSPARENT;
}

/// The last steps of a light look: what `derive` can't know.
fn finish_light(t: &mut Theme, on_video: Color32, primary: [u32; 2], danger: u32, band_sat: f32) {
    let solid = |hex: u32| {
        let c = rgb(hex);
        // Nearly opaque: a tinted control, not a plain fill.
        Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 240)
    };
    t.palette.clear();
    t.derive();
    t.light = true;
    t.overlay = Theme::nothing().overlay.clone();
    (t.overlay.accent, t.overlay.accent_hover) = (on_video, on_video);
    (t.overlay.focus, t.overlay.glow, t.overlay.selection, t.overlay.playhead) =
        (on_video, on_video, on_video, on_video);
    t.primary = solid(primary[0]);
    t.primary_hover = solid(primary[1]);
    t.danger_fill = solid(danger);
    let ink = t.roles.on_fill;
    let bands = ClipKind::ALL.map(|k| crate::theme::clip_band_of(t.clip_color(k), ink, 4.7, band_sat));
    t.set_clip_bands(bands);
}

// ---- Frutiger Aero ----------------------------------------------------------------

/// Fills of Frutiger Aero's panels and of its timeline (`aero` draws them as gel).
pub const AERO_PANEL: Color32 = rgb(0xeaf6fd);
pub const AERO_DENSE: Color32 = rgb(0xe2f1fa);
/// Active toggles and selected rows: clear aqua.
pub const AERO_LIT: Color32 = Color32::from_rgba_premultiplied(97, 180, 224, 228);

/// Deep blue ink on white gel, sky blue accents and fresh green buttons.
pub fn frutiger_aero() -> Theme {
    let mut t = Theme::nothing().clone();
    t.name = "Frutiger Aero".into();
    coded_widgets(&mut t);
    let blue = rgb(0x07529a);
    let r = &mut t.roles;
    r.panel = AERO_PANEL;
    r.raised = AERO_PANEL;
    r.letterbox = rgb(0x0a2f4c);
    r.scrim = rgb(0x0a3454);
    r.lanes = rgb(0xd3e8f4);
    r.field = shade(28);
    r.border = Color32::from_rgba_premultiplied(9, 40, 66, 110);
    r.border_subtle = Color32::from_rgba_premultiplied(5, 22, 36, 52);
    r.clip_border = rgb(0x1f5c8a);
    r.clip_hover = rgb(0x0a3f6b);
    r.gridline = Color32::from_rgba_premultiplied(3, 16, 27, 40);
    r.tick_minor = Color32::from_rgba_premultiplied(8, 38, 62, 110);
    r.tick_major = Color32::from_rgba_premultiplied(10, 46, 76, 180);
    r.text = rgb(0x06243c);
    r.text_secondary = rgb(0x16405f);
    r.text_hint = rgb(0x24506f);
    r.text_disabled = rgb(0x4d6f88);
    r.accent = blue;
    r.accent_hover = rgb(0x0a6cc4);
    r.on_accent = Color32::WHITE;
    r.on_fill = Color32::WHITE;
    r.focus = rgb(0x0a7fdc);
    r.glow = rgb(0x4fc3ff);
    r.selection = blue;
    r.playhead = rgb(0xd6401c);
    r.clip_video = rgb(0x1f86dc);
    r.clip_image = rgb(0x18a9bd);
    r.clip_audio = rgb(0x3aa52c);
    r.clip_text = rgb(0xd84c94);
    r.clip_zoom = rgb(0x7f5ade);
    r.clip_blur = rgb(0x4470e2);
    r.clip_shake = rgb(0xe47a1c);
    r.clip_shape = rgb(0x86b81f);
    r.clip_transition = rgb(0xd8a512);
    r.marker = rgb(0xc26a00);
    r.danger = rgb(0xb3202f);
    r.destructive = r.danger;
    r.warning = rgb(0x8a4a00);
    r.success = rgb(0x17692c);
    r.proxy_ready = r.success;
    r.proxy_building = r.warning;
    r.info = blue;
    r.highlight = blue;
    r.shadow = rgb(0x06304f);
    t.clip_fill_mix = 0.42;
    t.selection_alpha = 0.18;
    finish_light(&mut t, rgb(0x7fdcff), [0x216b11, 0x257214], 0xa81f2c, 0.80);
    t.accent_fill = AERO_LIT;
    t.accent_pressed = AERO_LIT;
    t
}

// ---- Cozy Pixel ----------------------------------------------------------------

/// Parchment inside the wooden frames, and the timeline's darker sheet.
pub const PIXEL_PANEL: Color32 = rgb(0xf6e5bd);
pub const PIXEL_DENSE: Color32 = rgb(0xecd4a0);
/// Active toggles and selected rows: a ripe orange.
pub const PIXEL_LIT: Color32 = Color32::from_rgba_premultiplied(242, 152, 62, 250);

/// Brown ink on parchment, honey buttons, brick red and leaf green.
pub fn cozy_pixel() -> Theme {
    let mut t = Theme::nothing().clone();
    t.name = "Cozy Pixel".into();
    coded_widgets(&mut t);
    let brick = rgb(0x99351a);
    let r = &mut t.roles;
    r.panel = PIXEL_PANEL;
    r.raised = PIXEL_PANEL;
    r.letterbox = rgb(0x2b1a10);
    r.scrim = rgb(0x24140b);
    r.lanes = rgb(0xe0c08a);
    r.field = shade(28);
    r.border = rgb(0x9a6a3e);
    r.border_subtle = rgb(0xd2ae76);
    r.clip_border = rgb(0x4a2a17);
    r.clip_hover = rgb(0x2b1409);
    r.gridline = rgb(0xd0ac72);
    r.tick_minor = rgb(0xb08650);
    r.tick_major = rgb(0x7a5230);
    r.text = rgb(0x33190c);
    r.text_secondary = rgb(0x55341d);
    r.text_hint = rgb(0x6b4527);
    r.text_disabled = rgb(0x835f3b);
    r.accent = brick;
    r.accent_hover = rgb(0xb8431f);
    r.on_accent = rgb(0xfff6dc);
    r.on_fill = rgb(0xfff6dc);
    r.focus = rgb(0xc8461e);
    r.glow = rgb(0xf0a93c);
    r.selection = brick;
    r.playhead = rgb(0xb8371c);
    r.clip_video = rgb(0x4a7fa6);
    r.clip_image = rgb(0x3b9a90);
    r.clip_audio = rgb(0x5f9640);
    r.clip_text = rgb(0xb84f78);
    r.clip_zoom = rgb(0x8560ab);
    r.clip_blur = rgb(0x566cb8);
    r.clip_shake = rgb(0xcc6f2a);
    r.clip_shape = rgb(0x8f9e34);
    r.clip_transition = rgb(0xc6962a);
    r.marker = rgb(0xb8501c);
    r.danger = rgb(0x9c2420);
    r.destructive = r.danger;
    r.warning = rgb(0x7f4a06);
    r.success = rgb(0x3b6420);
    r.proxy_ready = r.success;
    r.proxy_building = r.warning;
    r.info = rgb(0x2f5f86);
    r.highlight = brick;
    r.shadow = rgb(0x24140b);
    t.clip_fill_mix = 0.45;
    t.selection_alpha = 0.22;
    finish_light(&mut t, rgb(0xffcf6b), [0x3f6e2c, 0x477a32], 0x9c2a22, 0.62);
    t.accent_fill = PIXEL_LIT;
    t.accent_pressed = PIXEL_LIT;
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::contrast;

    /// Every ink reads on the lightest a panel can get (`glass::PANEL_HI`), whatever is behind it.
    #[test]
    fn inks_read_on_the_lightest_panel() {
        let t = liquid_glass();
        let hi = (super::super::glass::PANEL_HI * 255.0).round() as u8;
        let lightest = Color32::from_rgb(hi, hi, hi);
        let r = &t.roles;
        for (name, ink) in
            [("text", r.text), ("secondary", r.text_secondary), ("hint", r.text_hint), ("accent", r.accent)]
        {
            assert!(contrast(ink, lightest) >= 4.5, "{name}: {:.2}", contrast(ink, lightest));
        }
        assert!(contrast(r.on_fill, DEEP_HOVER) >= 4.5);
        for k in ClipKind::ALL {
            assert!(contrast(r.on_fill, t.clip_band(k)) >= 4.5, "{k:?}");
        }
    }
}

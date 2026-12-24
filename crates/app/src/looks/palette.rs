//! The colours of the looks that bring their own.

use crate::theme::{ClipKind, Theme};
use egui::Color32;

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// White light `a` strong: a control lifted off the glass.
const fn light(a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(a, a, a, a)
}

/// Shade `a` strong: a well pressed into it.
const fn shade(a: u8) -> Color32 {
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

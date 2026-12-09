//! Data-driven theme: a named palette plus a role → colour mapping, loaded from
//! TOML. UI code only ever uses [`Theme`] roles, never literal colours.

use egui::{Color32, Stroke};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Neutral image tint (multiplies by 1): draws textures unmodified. Not a colour choice.
pub const NO_TINT: Color32 = Color32::WHITE;

/// The built-in default theme (also the fallback for missing keys).
pub const DEFAULT_THEME: &str = include_str!("../assets/theme.toml");

#[derive(Deserialize, Default)]
struct ThemeFile {
    name: Option<String>,
    #[serde(default)]
    palette: BTreeMap<String, String>,
    #[serde(default)]
    roles: BTreeMap<String, String>,
    #[serde(default)]
    style: BTreeMap<String, f32>,
}

macro_rules! roles {
    ($($name:ident),* $(,)?) => {
        /// Resolved role colours. (Some roles are for features landing in later
        /// phases: proxy status, text clips, zoom and blur lane blocks.)
        #[derive(Clone, Debug)]
        // `gridline` is a theme-file key that nothing paints yet.
        #[allow(dead_code)]
        pub struct Roles { $(pub $name: Color32,)* }

        impl Roles {
            fn resolve(lookup: impl Fn(&str) -> Option<Color32>) -> Result<Self, String> {
                Ok(Self { $($name: lookup(stringify!($name)).ok_or(concat!("missing role `", stringify!($name), "`"))?,)* })
            }
        }
    };
}

roles!(
    letterbox,
    panel,
    lanes,
    raised,
    field,
    widget,
    widget_hover,
    widget_active,
    border,
    border_subtle,
    clip_border,
    gridline,
    tick_minor,
    tick_major,
    text_disabled,
    text_hint,
    text_secondary,
    text,
    accent,
    accent_hover,
    on_accent,
    clip_video,
    clip_audio,
    clip_text,
    clip_zoom,
    clip_blur,
    clip_shake,
    clip_shape,
    clip_transition,
    danger,
    warning,
    success,
    proxy_ready,
    proxy_building,
    info,
    glass,
    glass_edge,
    highlight,
    shadow,
);

#[derive(Clone, Debug)]
pub struct Theme {
    pub name: String,
    pub roles: Roles,
    /// The palette the roles were picked from (for swatches in Preferences).
    pub palette: BTreeMap<String, Color32>,
    pub clip_fill_mix: f32,
    pub selection_alpha: f32,
    pub accent_fill_mix: f32,
    /// Glass (docs/design-system.md, section 6): the blurred video behind
    /// glass is multiplied by `glass_dim`; edge, highlight, grain and glow
    /// strengths.
    pub glass_dim: f32,
    pub glass_edge_alpha: f32,
    pub highlight_alpha: f32,
    pub glass_noise_alpha: f32,
    pub glow_alpha: f32,
}

/// What a clip represents, for picking its colour.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ClipKind {
    Video,
    Audio,
    Text,
    Zoom,
    Blur,
    Shake,
    Shape,
    Transition,
}

impl Theme {
    /// `~/.config/void-editor/theme.toml`.
    pub fn user_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("void-editor").join("theme.toml"))
    }

    /// Load the user theme over the built-in default. Errors are logged and the
    /// default is used, so a typo never stops the app from starting.
    pub fn load() -> Self {
        Self::load_with_accent("")
    }

    /// [`Theme::load`], then the accent chosen in Preferences on top (a
    /// palette name from [`ACCENTS`]; empty = the theme file's own accent).
    ///
    /// `accent` may also be a custom `#rrggbb`: its hover colour is derived
    /// (a quarter of the way to the text colour).
    pub fn load_with_accent(accent: &str) -> Self {
        let mut theme = Self::parse(DEFAULT_THEME, None).expect("built-in theme is valid");
        let mut user = None;
        if let Some(path) = Self::user_path().filter(|p| p.exists()) {
            match std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|s| Self::parse(DEFAULT_THEME, Some(&s)).map(|t| (t, s)))
            {
                Ok((t, s)) => {
                    log::info!("theme: loaded \"{}\" from {}", t.name, path.display());
                    theme = t;
                    user = Some(s);
                }
                Err(e) => log::error!("theme {}: {e}; using built-in theme", path.display()),
            }
        }
        if let Some(combined) = with_accent(user.as_deref(), accent) {
            match Self::parse(DEFAULT_THEME, Some(&combined)) {
                Ok(t) => theme = t,
                Err(e) => log::error!("accent {accent}: {e}"),
            }
        }
        if let Some(c) = parse_hex(accent.trim()) {
            theme.set_custom_accent(c);
        }
        theme
    }

    /// Use the custom colour `c` as the accent (Preferences' custom accent):
    /// hover = a quarter of the way from `c` to the text colour.
    pub fn set_custom_accent(&mut self, c: Color32) {
        self.roles.accent = c;
        self.roles.accent_hover = mix(c, self.roles.text, 0.25);
    }

    /// The built-in theme, ignoring any user file.
    #[cfg(test)]
    pub fn load_default() -> Self {
        Self::parse(DEFAULT_THEME, None).expect("built-in theme is valid")
    }

    /// Parse `base` (complete) with optional `overlay` keys on top.
    fn parse(base: &str, overlay: Option<&str>) -> Result<Self, String> {
        let mut file: ThemeFile = toml::from_str(base).map_err(|e| e.to_string())?;
        if let Some(o) = overlay {
            let o: ThemeFile = toml::from_str(o).map_err(|e| e.to_string())?;
            file.name = o.name.or(file.name);
            file.palette.extend(o.palette);
            file.roles.extend(o.roles);
            file.style.extend(o.style);
        }
        let mut bad = vec![];
        let lookup = |role: &str| -> Option<Color32> {
            let v = file.roles.get(role)?;
            let hex = if v.starts_with('#') { v } else { file.palette.get(v)? };
            parse_hex(hex)
        };
        for (role, v) in &file.roles {
            if lookup(role).is_none() {
                bad.push(format!("role `{role}` = `{v}` is not a palette name or #rrggbb"));
            }
        }
        if !bad.is_empty() {
            return Err(bad.join("; "));
        }
        let style = |key: &str, default: f32| {
            file.style.get(key).copied().filter(|v| v.is_finite()).map_or(default, |v| v.clamp(0.0, 1.0))
        };
        Ok(Self {
            name: file.name.clone().unwrap_or_default(),
            roles: Roles::resolve(lookup)?,
            palette: file.palette.iter().filter_map(|(k, v)| Some((k.clone(), parse_hex(v)?))).collect(),
            clip_fill_mix: file.style.get("clip_fill_mix").copied().unwrap_or(0.3),
            selection_alpha: file.style.get("selection_alpha").copied().unwrap_or(0.2),
            accent_fill_mix: file.style.get("accent_fill_mix").copied().unwrap_or(0.25),
            glass_dim: style("glass_dim", 0.55),
            glass_edge_alpha: style("glass_edge_alpha", 0.10),
            highlight_alpha: style("highlight_alpha", 0.22),
            glass_noise_alpha: style("glass_noise_alpha", 0.035),
            glow_alpha: style("glow_alpha", 0.45),
        })
    }

    pub fn clip_color(&self, kind: ClipKind) -> Color32 {
        let r = &self.roles;
        match kind {
            ClipKind::Video => r.clip_video,
            ClipKind::Audio => r.clip_audio,
            ClipKind::Text => r.clip_text,
            ClipKind::Zoom => r.clip_zoom,
            ClipKind::Blur => r.clip_blur,
            ClipKind::Shake => r.clip_shake,
            ClipKind::Shape => r.clip_shape,
            ClipKind::Transition => r.clip_transition,
        }
    }

    /// Muted clip body colour: clip colour mixed into the lane background.
    pub fn clip_fill(&self, kind: ClipKind) -> Color32 {
        mix(self.roles.lanes, self.clip_color(kind), self.clip_fill_mix)
    }

    /// Translucent accent for selections and ranges.
    pub fn selection_fill(&self) -> Color32 {
        with_alpha(self.roles.accent, self.selection_alpha)
    }

    /// Quiet accent background: active toggles, selected rows, the active segment.
    pub fn accent_fill(&self) -> Color32 {
        mix(self.roles.panel, self.roles.accent, self.accent_fill_mix)
    }

    /// Accent while pressed: a little darker (design system, section 2.2).
    pub fn accent_pressed(&self) -> Color32 {
        mix(self.roles.accent, self.roles.letterbox, 0.18)
    }

    /// The glow colour of `base` (selection glow, hover glow), at the theme's glow strength.
    pub fn glow(&self, base: Color32) -> Color32 {
        with_alpha(base, self.glow_alpha)
    }

    /// egui widget colours derived from the roles (sizes and fonts: [`crate::style`]).
    pub fn visuals(&self) -> egui::Visuals {
        let r = &self.roles;
        let mut v = egui::Visuals::dark();
        v.override_text_color = None;
        v.panel_fill = r.panel;
        v.window_fill = r.raised;
        v.window_stroke = Stroke::new(1.0, r.border);
        v.extreme_bg_color = r.field;
        v.text_edit_bg_color = Some(r.field);
        v.faint_bg_color = r.lanes;
        v.code_bg_color = r.widget;
        v.hyperlink_color = r.accent;
        v.warn_fg_color = r.warning;
        v.error_fg_color = r.danger;
        v.selection.bg_fill = with_alpha(r.accent, 0.35);
        v.selection.stroke = Stroke::new(1.0, r.accent);
        v.weak_text_color = Some(r.text_hint);
        v.text_cursor.stroke = Stroke::new(1.5, r.accent);

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = r.panel;
        w.noninteractive.weak_bg_fill = r.panel;
        w.noninteractive.bg_stroke = Stroke::new(1.0, r.border_subtle);
        w.noninteractive.fg_stroke = Stroke::new(1.0, r.text_secondary);
        w.inactive.bg_fill = r.widget;
        w.inactive.weak_bg_fill = r.widget;
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0, r.text);
        w.hovered.bg_fill = r.widget_hover;
        w.hovered.weak_bg_fill = r.widget_hover;
        w.hovered.bg_stroke = Stroke::new(1.0, r.clip_border);
        w.hovered.fg_stroke = Stroke::new(1.0, r.text);
        w.active.bg_fill = r.widget_active;
        w.active.weak_bg_fill = r.widget_active;
        w.active.bg_stroke = Stroke::new(1.0, r.accent);
        w.active.fg_stroke = Stroke::new(1.0, r.text);
        w.open = w.hovered;
        w.open.bg_stroke = Stroke::new(1.0, r.accent);
        v
    }
}

/// Accent presets offered in Preferences > Appearance: (palette name, label,
/// palette name of its hover colour). Empty name = the theme's own.
pub const ACCENTS: &[(&str, &str, &str)] = &[
    ("", "Theme", ""),
    ("mauve", "Mauve", "lavender"),
    ("lavender", "Lavender", "mauve"),
    ("blue", "Blue", "sky"),
    ("sapphire", "Sapphire", "sky"),
    ("teal", "Teal", "green"),
    ("green", "Green", "teal"),
    ("peach", "Peach", "yellow"),
    ("pink", "Pink", "flamingo"),
    ("red", "Red", "maroon"),
];

/// The user's theme text (or nothing) with `[roles] accent` / `accent_hover`
/// set to the preset `name`; `None` for the theme's own accent.
fn with_accent(user: Option<&str>, name: &str) -> Option<String> {
    let (_, _, hover) = ACCENTS.iter().find(|(n, _, _)| !n.is_empty() && *n == name)?;
    let mut doc = user.and_then(|u| u.parse::<toml_edit::DocumentMut>().ok()).unwrap_or_default();
    if !doc.contains_table("roles") {
        doc.insert("roles", toml_edit::table());
    }
    let roles = doc.get_mut("roles")?.as_table_mut()?;
    roles.insert("accent", toml_edit::value(name));
    roles.insert("accent_hover", toml_edit::value(*hover));
    Some(doc.to_string())
}

/// `a` → `b` by `t` (0 = a, 1 = b), in gamma space (what designers expect).
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// WCAG relative luminance of an opaque colour.
#[cfg_attr(not(test), allow(dead_code))] // contrast checks: tests now, Preferences' light theme later
pub fn luminance(c: Color32) -> f32 {
    let lin = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// WCAG contrast ratio of two opaque colours (1 to 21).
#[cfg_attr(not(test), allow(dead_code))]
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

pub fn with_alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0).round() as u8)
}

fn parse_hex(s: &str) -> Option<Color32> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_theme_resolves_every_role() {
        let t = Theme::parse(DEFAULT_THEME, None).unwrap();
        assert_eq!(t.roles.accent, Color32::from_rgb(0xc1, 0x86, 0xf9));
        assert_eq!(t.roles.lanes, Color32::from_rgb(0x1e, 0x17, 0x2d));
    }

    #[test]
    fn overlay_overrides_and_accepts_hex() {
        let t = Theme::parse(DEFAULT_THEME, Some("[roles]\naccent = \"#ff0000\"\nclip_audio = \"green\"")).unwrap();
        assert_eq!(t.roles.accent, Color32::from_rgb(255, 0, 0));
        assert_eq!(t.roles.clip_audio, Color32::from_rgb(0xce, 0xf1, 0xcb));
        assert_eq!(t.roles.panel, Color32::from_rgb(0x18, 0x12, 0x24));
    }

    #[test]
    fn accent_presets_override_the_theme_and_keep_user_roles() {
        let user = "[roles]\nclip_audio = \"green\"\naccent = \"red\"\n";
        let t = Theme::parse(DEFAULT_THEME, Some(&with_accent(Some(user), "blue").unwrap())).unwrap();
        assert_eq!(t.roles.accent, Color32::from_rgb(0x98, 0xbe, 0xfb));
        assert_eq!(t.roles.accent_hover, *t.palette.get("sky").unwrap());
        assert_eq!(t.roles.clip_audio, Color32::from_rgb(0xce, 0xf1, 0xcb), "other user roles stay");
        assert!(with_accent(Some(user), "").is_none(), "empty = the theme's own accent");
        for (name, _, _) in ACCENTS.iter().filter(|a| !a.0.is_empty()) {
            let t = Theme::parse(DEFAULT_THEME, Some(&with_accent(None, name).unwrap())).unwrap();
            assert_eq!(Some(&t.roles.accent), t.palette.get(*name), "{name}");
        }
    }

    #[test]
    fn custom_hex_accent_derives_its_hover() {
        let mut t = Theme::parse(DEFAULT_THEME, None).unwrap();
        let c = parse_hex("#33cc99").unwrap();
        t.set_custom_accent(c);
        assert_eq!(t.roles.accent, c);
        assert_eq!(t.roles.accent_hover, mix(c, t.roles.text, 0.25));
        assert!(contrast(t.accent_pressed(), t.roles.text) > contrast(c, t.roles.text) * 0.9);
    }

    /// Design system section 11: body text keeps 4.5:1 on every dark surface,
    /// and on glass over the worst backdrop (a white frame), dimmed and tinted.
    #[test]
    fn text_contrast_meets_the_design_minimums() {
        let t = Theme::parse(DEFAULT_THEME, None).unwrap();
        let r = &t.roles;
        for (name, bg) in [("letterbox", r.letterbox), ("panel", r.panel), ("lanes", r.lanes), ("raised", r.raised)] {
            assert!(contrast(r.text, bg) >= 4.5, "text on {name}");
            assert!(contrast(r.text_secondary, bg) >= 4.5, "secondary text on {name}");
            assert!(contrast(r.text_hint, bg) >= 4.5, "hint text on {name}");
        }
        assert!(contrast(r.on_accent, r.accent) >= 4.5, "label on the accent");
        // Glass at the lowest tint any quality level uses, over pure white.
        let white = Color32::WHITE;
        let dimmed = mix(Color32::BLACK, white, t.glass_dim);
        let over = mix(dimmed, r.glass, crate::design::tokens::MIN_GLASS_TINT);
        assert!(contrast(r.text, over) >= 4.5, "text on glass over white: {}", contrast(r.text, over));
        assert!(contrast(r.text_secondary, over) >= 4.5, "secondary on glass over white");
    }

    #[test]
    fn bad_reference_is_an_error() {
        assert!(Theme::parse(DEFAULT_THEME, Some("[roles]\naccent = \"mauvee\"")).is_err());
    }
}

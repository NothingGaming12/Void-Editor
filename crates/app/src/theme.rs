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
        #[allow(dead_code)]
        #[derive(Clone, Debug)]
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
    clip_transition,
    danger,
    warning,
    success,
    proxy_ready,
    proxy_building,
);

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct Theme {
    pub name: String,
    pub roles: Roles,
    pub clip_fill_mix: f32,
    pub selection_alpha: f32,
    pub accent_fill_mix: f32,
}

/// What a clip represents, for picking its colour.
#[allow(dead_code)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ClipKind {
    Video,
    Audio,
    Text,
    Zoom,
    Blur,
    Shake,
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
        let default = Self::parse(DEFAULT_THEME, None).expect("built-in theme is valid");
        let Some(path) = Self::user_path().filter(|p| p.exists()) else { return default };
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|s| Self::parse(DEFAULT_THEME, Some(&s)))
        {
            Ok(t) => {
                log::info!("theme: loaded \"{}\" from {}", t.name, path.display());
                t
            }
            Err(e) => {
                log::error!("theme {}: {e}; using built-in theme", path.display());
                default
            }
        }
    }

    /// The built-in theme, ignoring any user file.
    #[allow(dead_code)]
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
        Ok(Self {
            name: file.name.clone().unwrap_or_default(),
            roles: Roles::resolve(lookup)?,
            clip_fill_mix: file.style.get("clip_fill_mix").copied().unwrap_or(0.3),
            selection_alpha: file.style.get("selection_alpha").copied().unwrap_or(0.2),
            accent_fill_mix: file.style.get("accent_fill_mix").copied().unwrap_or(0.25),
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
            ClipKind::Transition => r.clip_transition,
        }
    }

    /// Muted clip body colour: clip colour mixed into the lane background.
    pub fn clip_fill(&self, kind: ClipKind) -> Color32 {
        mix(self.roles.lanes, self.clip_color(kind), self.clip_fill_mix)
    }

    /// Translucent accent for selections and ranges.
    #[allow(dead_code)]
    pub fn selection_fill(&self) -> Color32 {
        with_alpha(self.roles.accent, self.selection_alpha)
    }

    /// Quiet accent background: active toggles, selected rows, the active segment.
    pub fn accent_fill(&self) -> Color32 {
        mix(self.roles.panel, self.roles.accent, self.accent_fill_mix)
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

/// `a` → `b` by `t` (0 = a, 1 = b), in gamma space (what designers expect).
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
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
    fn bad_reference_is_an_error() {
        assert!(Theme::parse(DEFAULT_THEME, Some("[roles]\naccent = \"mauvee\"")).is_err());
    }
}

//! The active colours of the interface. UI code only ever uses [`Theme`]
//! roles, never literal colours.
//!
//! This module holds the resolved [`Theme`] (what the UI paints with), the
//! default "Nothing" theme and its older override file `theme.toml` (a named
//! palette plus a role to colour mapping). Built-in presets, theme files and
//! the theme editor are in [`crate::themes`]; every one of them ends up as a
//! [`Theme`]. Nothing here reaches the picture or an export.

use egui::{Color32, Stroke};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Neutral image tint (multiplies by 1): draws textures unmodified. Not a colour choice.
pub const NO_TINT: Color32 = Color32::WHITE;

/// Width of the keyboard focus ring and of a selected clip's outline, points.
pub const FOCUS_WIDTH: f32 = 1.5;
pub const SELECTION_WIDTH: f32 = 2.0;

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
    ($($name:ident),* $(,)?; $($alias:ident = $of:ident),* $(,)?) => {
        /// Resolved role colours: plain `Copy` values, read by the paint code
        /// every frame. The second group follows another role unless a theme
        /// sets it (`playhead` = `accent`, ...).
        #[derive(Clone, Debug, PartialEq)]
        // `gridline`, `highlight` and `info` are theme-file keys that nothing paints yet.
        #[allow(dead_code)]
        pub struct Roles { $(pub $name: Color32,)* $(pub $alias: Color32,)* }

        impl Roles {
            fn resolve(lookup: impl Fn(&str) -> Option<Color32>) -> Result<Self, String> {
                Ok(Self { $($name: lookup(stringify!($name)).ok_or(concat!("missing role `", stringify!($name), "`"))?,)*
                    $($alias: lookup(stringify!($alias)).or_else(|| lookup(stringify!($of)))
                        .ok_or(concat!("missing role `", stringify!($of), "`"))?,)* })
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
    clip_hover,
    marker,
    danger,
    warning,
    success,
    proxy_ready,
    proxy_building,
    info,
    highlight,
    shadow;
    // Dimming behind dialogs and the darker shade of pressed fills.
    scrim = letterbox,
    // Text on accent fills, clip labels and the close button.
    on_fill = text,
    // Behind the timeline's tracks; the ruler; the track headers.
    timeline = letterbox,
    ruler = panel,
    track_header = panel,
    // The accent family.
    focus = accent,
    glow = accent,
    selection = accent,
    playhead = accent,
    clip_image = clip_video,
    destructive = danger,
);

#[derive(Clone, Debug)]
pub struct Theme {
    pub name: String,
    pub roles: Roles,
    /// The colours of everything drawn over the video picture (handles, zoom
    /// and blur frames, the proxy tag, guides). Equal to [`Theme::roles`] in
    /// a dark theme; a light theme keeps a dark backing with light text and a
    /// bright accent there, so overlays stay readable on any footage.
    pub overlay: Roles,
    /// Dark text on light surfaces.
    pub light: bool,
    /// Text and panels are (nearly) pure black and white: the theme asks for
    /// the most contrast, so labels are never dimmed.
    pub black_and_white: bool,
    /// The palette the roles were picked from (for swatches in Preferences).
    pub palette: BTreeMap<String, Color32>,
    pub clip_fill_mix: f32,
    pub selection_alpha: f32,
    pub accent_fill_mix: f32,
    /// Width of the keyboard focus ring, points.
    pub focus_width: f32,
    /// Outline of a selected clip or block, points.
    pub selection_width: f32,
    /// [`Theme::accent_fill`] and [`Theme::accent_pressed`].
    pub(crate) accent_fill: Color32,
    pub(crate) accent_pressed: Color32,
    /// Fill of accent-filled controls that carry text (primary buttons,
    /// progress bars, guide labels): the accent's hue, deep enough for
    /// `text` to read on it at 4.5:1 or more. See [`Theme::primary`].
    pub(crate) primary: Color32,
    /// [`Theme::primary`] while hovered: a little lighter, still 4.5:1.
    pub(crate) primary_hover: Color32,
    /// The title bar's close button under the pointer: the danger colour's
    /// hue at a depth where light `text` reads at 5:1 (a restrained red).
    pub(crate) danger_fill: Color32,
    /// The label band of each [`ClipKind`] on the timeline: the kind's hue,
    /// deep enough for light `text` to read at 4.5:1 (see [`Theme::clip_band`]).
    clip_bands: [Color32; ClipKind::ALL.len()],
}

/// What a clip represents, for picking its colour.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ClipKind {
    Video,
    Image,
    Audio,
    Text,
    Zoom,
    Blur,
    Shake,
    Shape,
    Transition,
}

impl ClipKind {
    pub const ALL: [ClipKind; 9] = [
        ClipKind::Video,
        ClipKind::Image,
        ClipKind::Audio,
        ClipKind::Text,
        ClipKind::Zoom,
        ClipKind::Blur,
        ClipKind::Shake,
        ClipKind::Shape,
        ClipKind::Transition,
    ];
}

/// Saturation cap of the timeline's deep clip colours: rich enough to tell
/// kinds apart at a glance, calm enough not to read as a rainbow.
const CLIP_DEEP_SAT: f32 = 0.42;

/// A clip kind's label band: the kind's hue at saturation at most
/// [`CLIP_DEEP_SAT`] and the highest lightness (at most 0.36) where `text`
/// still reads at `ratio` (like [`Theme::primary`] for the accent). With dark
/// `text` it is the darkest light shade instead.
fn clip_band(kind: Color32, text: Color32, ratio: f32) -> Color32 {
    clip_band_of(kind, text, ratio, CLIP_DEEP_SAT)
}

/// [`clip_band`] with its own saturation cap (a look's palette).
pub(crate) fn clip_band_of(kind: Color32, text: Color32, ratio: f32, saturation: f32) -> Color32 {
    let (h, s, _) = hsl(kind);
    let s = s.min(saturation);
    if is_dark_ink(text) {
        return lighten_until(h, s, 0.6, text, ratio);
    }
    let mut l = 0.36;
    while l > 0.05 && contrast(text, from_hsl(h, s, l)) < ratio {
        l -= 0.005;
    }
    from_hsl(h, s, l)
}

impl Theme {
    /// `~/.config/void-editor/theme.toml`.
    pub fn user_path() -> Option<PathBuf> {
        void_media::paths::config().map(|d| d.join("theme.toml"))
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
        let r = &mut self.roles;
        let old = std::mem::replace(&mut r.accent, c);
        for follows in [&mut r.focus, &mut r.glow, &mut r.selection, &mut r.playhead] {
            if *follows == old {
                *follows = c;
            }
        }
        r.accent_hover = mix(c, r.text, 0.25);
        self.derive();
    }

    /// Recompute everything derived from the roles: the deep fills, the clip
    /// bands, the light flag and the overlay colours.
    pub(crate) fn derive(&mut self) {
        let r = &self.roles;
        (self.primary, self.primary_hover) = deep_fills(r.accent, r.on_fill);
        // Black and white themes ask for the most contrast there is: their
        // clip labels get WCAG AAA (7:1) too.
        self.black_and_white = contrast(r.text, r.panel) > 20.0;
        let ratio = if self.black_and_white { 7.1 } else { 4.6 };
        self.clip_bands = ClipKind::ALL.map(|k| clip_band(kind_color(r, k), r.on_fill, ratio));
        self.danger_fill = deep_fills(r.danger, r.on_fill).0;
        self.accent_fill = mix(r.panel, r.accent, self.accent_fill_mix);
        self.accent_pressed = mix(r.accent, r.scrim, 0.18);
        self.derive_overlay();
    }

    /// Use `bands` (in the order of [`ClipKind::ALL`]) instead of the derived label bands.
    pub(crate) fn set_clip_bands(&mut self, bands: [Color32; ClipKind::ALL.len()]) {
        self.clip_bands = bands;
    }

    /// The light flag and [`Theme::overlay`].
    fn derive_overlay(&mut self) {
        self.light = luminance(self.roles.panel) > luminance(self.roles.text);
        self.overlay = self.roles.clone();
        if self.light {
            let fixed = Self::nothing().roles.clone();
            let accent = bright_on(self.roles.accent, fixed.letterbox);
            self.overlay = Roles {
                accent,
                accent_hover: mix(accent, fixed.text, 0.25),
                focus: accent,
                glow: accent,
                selection: accent,
                playhead: accent,
                ..fixed
            };
        }
    }

    /// The default theme as built in: the "nothing" palette, ignoring any user file.
    pub fn nothing() -> &'static Self {
        static NOTHING: std::sync::LazyLock<Theme> =
            std::sync::LazyLock::new(|| Theme::parse(DEFAULT_THEME, None).expect("built-in theme is valid"));
        &NOTHING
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
        let roles = Roles::resolve(lookup)?;
        let style = |key: &str, default: f32| file.style.get(key).copied().unwrap_or(default);
        let mut theme = Self {
            name: file.name.clone().unwrap_or_default(),
            overlay: roles.clone(),
            light: false,
            black_and_white: false,
            palette: file.palette.iter().filter_map(|(k, v)| Some((k.clone(), parse_hex(v)?))).collect(),
            clip_fill_mix: style("clip_fill_mix", 0.6),
            selection_alpha: style("selection_alpha", 0.2),
            accent_fill_mix: style("accent_fill_mix", 0.25),
            focus_width: FOCUS_WIDTH,
            selection_width: SELECTION_WIDTH,
            // Filled in by `derive`.
            accent_fill: roles.accent,
            accent_pressed: roles.accent,
            primary: roles.accent,
            primary_hover: roles.accent,
            danger_fill: roles.danger,
            clip_bands: [roles.accent; ClipKind::ALL.len()],
            roles,
        };
        theme.derive();
        Ok(theme)
    }

    pub fn clip_color(&self, kind: ClipKind) -> Color32 {
        kind_color(&self.roles, kind)
    }

    /// The label band of a timeline clip or block of `kind` (light `text` on it reads at 4.5:1).
    pub fn clip_band(&self, kind: ClipKind) -> Color32 {
        self.clip_bands[ClipKind::ALL.iter().position(|k| *k == kind).unwrap_or(0)]
    }
}

/// The role colour of a clip kind.
fn kind_color(r: &Roles, kind: ClipKind) -> Color32 {
    match kind {
        ClipKind::Video => r.clip_video,
        ClipKind::Image => r.clip_image,
        ClipKind::Audio => r.clip_audio,
        ClipKind::Text => r.clip_text,
        ClipKind::Zoom => r.clip_zoom,
        ClipKind::Blur => r.clip_blur,
        ClipKind::Shake => r.clip_shake,
        ClipKind::Shape => r.clip_shape,
        ClipKind::Transition => r.clip_transition,
    }
}

impl Theme {
    /// A clip's body on the timeline (behind its thumbnails or waveform):
    /// its label band taken `1 - clip_fill_mix` of the way back into the
    /// lanes, so the kind's hue stays but the body sits deeper than the band.
    pub fn clip_fill(&self, kind: ClipKind) -> Color32 {
        mix(self.roles.lanes, self.clip_band(kind), self.clip_fill_mix)
    }

    /// Translucent accent for selections and ranges.
    pub fn selection_fill(&self) -> Color32 {
        with_alpha(self.roles.selection, self.selection_alpha)
    }

    /// Quiet accent background: active toggles, selected rows, the active segment.
    pub fn accent_fill(&self) -> Color32 {
        self.accent_fill
    }

    /// Accent while pressed: a little darker (design system, section 2.2).
    pub fn accent_pressed(&self) -> Color32 {
        self.accent_pressed
    }

    /// The playhead while its head is hovered or dragged.
    pub fn playhead_hover(&self) -> Color32 {
        let r = &self.roles;
        if r.playhead == r.accent { r.accent_hover } else { mix(r.playhead, r.text, 0.25) }
    }

    /// The filled part of a progress bar. On a light theme it is a pale
    /// accent: the bar's text (the accent) runs over both its parts.
    pub fn progress_fill(&self) -> Color32 {
        if self.light { mix(self.roles.field, self.roles.accent, 0.25) } else { self.primary }
    }

    /// The fill of an accent control that carries text: primary buttons,
    /// progress bars, guide labels. Its label is `roles.on_fill`.
    ///
    /// Not the accent itself: dark text on the bright accent renders thinner
    /// and grainier than the light text everywhere else (egui rasterizes all
    /// text into one glyph atlas with one coverage curve, tuned for light on
    /// dark, and blends in display space), so these fills keep the accent's
    /// hue at a depth where light text passes WCAG AA. Derived from the
    /// accent, so it follows Preferences' accent choice.
    pub fn primary(&self) -> Color32 {
        self.primary
    }

    /// [`Theme::primary`] while hovered.
    pub fn primary_hover(&self) -> Color32 {
        self.primary_hover
    }

    /// [`Theme::primary`] while pressed.
    pub fn primary_pressed(&self) -> Color32 {
        mix(self.primary, self.roles.scrim, 0.18)
    }

    /// A deep fill in the danger colour's hue that light `text` reads on at
    /// 5:1: the title bar's close button under the pointer (a restrained red
    /// rather than the bright `danger` ink).
    pub fn danger_fill(&self) -> Color32 {
        self.danger_fill
    }

    /// [`Theme::danger_fill`] while pressed.
    pub fn danger_pressed(&self) -> Color32 {
        mix(self.danger_fill, self.roles.scrim, 0.18)
    }

    /// egui widget colours derived from the roles (sizes and fonts: [`crate::style`]).
    ///
    /// The states follow docs/design-system.md, section 8: idle controls on
    /// `widget`, hover `widget_hover`, pressed `widget_active`; borders only
    /// show where a control sits on a darker surface (fields: `field` with a
    /// `border_subtle` edge that brightens to `border` on hover and turns
    /// accent while focused). On a button the same strokes match its fill, so
    /// buttons stay flat. Keyboard focus is the separate ring of
    /// `widgets::focus_ring`; a pressed button shows no accent.
    pub fn visuals(&self) -> egui::Visuals {
        let r = &self.roles;
        let mut v = if self.light { egui::Visuals::light() } else { egui::Visuals::dark() };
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
        // Selected buttons, text selection and the filled part of sliders: the
        // quiet accent, opaque so text over it keeps its contrast.
        v.selection.bg_fill = self.accent_fill();
        v.selection.stroke = Stroke::new(1.0, r.accent);
        v.weak_text_color = Some(r.text_hint);
        v.text_cursor.stroke = Stroke::new(1.5, r.accent);

        let edge = |c| Stroke::new(1.0, c);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = r.panel;
        w.noninteractive.weak_bg_fill = r.panel;
        w.noninteractive.bg_stroke = edge(r.border_subtle);
        w.noninteractive.fg_stroke = edge(r.text_secondary);
        w.inactive.bg_fill = r.widget;
        w.inactive.weak_bg_fill = r.widget;
        w.inactive.bg_stroke = edge(r.border_subtle);
        w.inactive.fg_stroke = edge(r.text);
        w.hovered.bg_fill = r.widget_hover;
        w.hovered.weak_bg_fill = r.widget_hover;
        w.hovered.bg_stroke = edge(r.border);
        w.hovered.fg_stroke = edge(r.text);
        w.active.bg_fill = r.widget_active;
        w.active.weak_bg_fill = r.widget_active;
        w.active.bg_stroke = edge(r.widget_active);
        w.active.fg_stroke = edge(r.text);
        w.open = w.hovered;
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
///
/// Alpha is dropped (themes are opaque), except in a look whose colours are
/// light in glass: there translucent colours stay translucent.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    if (a.a() < 255 || b.a() < 255) && crate::looks::is_glass() {
        return a.lerp_to_gamma(b, t);
    }
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// The deep fill for light `text` on an accent-coloured control and its
/// hover shade (see [`Theme::primary`]): `accent`'s hue at a saturation of
/// at most 0.55, at the highest HSL lightness where `text` reads at 5:1
/// (hover: 4.5:1, at most 0.04 lighter).
///
/// A theme with dark text on its fills gets the mirror image: the darkest
/// light shade it reads on.
fn deep_fills(accent: Color32, text: Color32) -> (Color32, Color32) {
    let (h, s, l) = hsl(accent);
    if is_dark_ink(text) {
        let base = lighten_until(h, s, l, text, 5.0);
        return (base, mix(base, Color32::WHITE, 0.2));
    }
    let s = s.min(0.55);
    let at = |l: f32| from_hsl(h, s, l);
    let fits = |l: f32, ratio: f32| contrast(text, at(l)) >= ratio;
    let mut base = l.min(0.6);
    while base > 0.05 && !fits(base, 5.0) {
        base -= 0.005;
    }
    let mut hover = base + 0.04;
    while hover > base && !fits(hover, 4.5) {
        hover -= 0.005;
    }
    (at(base), at(hover))
}

/// Ink that needs a light fill under it (black reads better on it than white would).
fn is_dark_ink(c: Color32) -> bool {
    luminance(c) < 0.18
}

/// Hue `h`, saturation `s` at the first lightness from `l` up where `ink` reads at `ratio`.
fn lighten_until(h: f32, s: f32, mut l: f32, ink: Color32, ratio: f32) -> Color32 {
    while l < 1.0 && contrast(ink, from_hsl(h, s, l)) < ratio {
        l += 0.005;
    }
    from_hsl(h, s, l.min(1.0))
}

/// `c`, lightened as far as it takes to stand out on the dark `back` (4.5:1).
fn bright_on(c: Color32, back: Color32) -> Color32 {
    let (h, s, l) = hsl(c);
    if contrast(c, back) >= 4.5 { c } else { lighten_until(h, s, l, back, 4.5) }
}

/// `c`, darkened as far as it takes to read as ink on the light `back`
/// (4.5:1): the palette's pastel accents on a light theme.
pub(crate) fn deep_on(c: Color32, back: Color32) -> Color32 {
    let (h, s, mut l) = hsl(c);
    while l > 0.05 && contrast(from_hsl(h, s, l), back) < 4.5 {
        l -= 0.005;
    }
    if contrast(c, back) >= 4.5 { c } else { from_hsl(h, s, l) }
}

/// Hue (0..1), saturation and lightness of `c`.
fn hsl(c: Color32) -> (f32, f32, f32) {
    let [r, g, b] = [c.r(), c.g(), c.b()].map(|v| v as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

/// The colour with hue `h` (0..1), saturation `s` and lightness `l`.
fn from_hsl(h: f32, s: f32, l: f32) -> Color32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h * 6.0;
    let x = c * (1.0 - (hp.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let u = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(u(r), u(g), u(b))
}

/// WCAG relative luminance of an opaque colour.
pub fn luminance(c: Color32) -> f32 {
    let lin = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// WCAG contrast ratio of two opaque colours (1 to 21).
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

pub fn with_alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0).round() as u8)
}

/// `#rrggbb`.
pub(crate) fn parse_hex(s: &str) -> Option<Color32> {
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

    /// Design system, Accessibility: body text keeps 4.5:1 on every dark surface.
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
        // The restyle's state pairs: chosen segments, fields, selected rows, buttons.
        for (name, fg, bg) in [
            ("text on a chosen segment", r.text, r.widget_hover),
            ("text on a button", r.text, r.widget),
            ("text on a pressed button", r.text, r.widget_active),
            ("value in a field", r.text, r.field),
            ("hint in a field", r.text_hint, r.field),
            ("label on a selected row", r.text, t.accent_fill()),
            ("accent ink on its fill", r.accent, t.accent_fill()),
            ("label on a primary button", r.text, t.primary()),
            ("label on a hovered primary", r.text, t.primary_hover()),
            ("label on a pressed primary", r.text, t.primary_pressed()),
        ] {
            assert!(contrast(fg, bg) >= 4.5, "{name}: {:.2}", contrast(fg, bg));
        }
        // Focus rings and control edges: 3:1 against the surfaces they sit on.
        for bg in [r.panel, r.raised] {
            assert!(contrast(r.accent, bg) >= 3.0, "focus ring");
        }
    }

    #[test]
    fn primary_fills_keep_the_accent_hue_and_pass_aa_for_every_accent() {
        let t = Theme::load_default();
        assert_eq!(t.primary(), Color32::from_rgb(0x7c, 0x37, 0xbe), "mauve's deep fill");
        let accents = ACCENTS.iter().filter_map(|(n, _, _)| t.palette.get(*n)).copied();
        for a in accents.chain([Color32::from_rgb(255, 0, 0), Color32::from_rgb(250, 250, 250)]) {
            let (p, hover) = deep_fills(a, t.roles.text);
            assert!(contrast(t.roles.text, p) >= 5.0, "{a:?}: {:.2}", contrast(t.roles.text, p));
            assert!(contrast(t.roles.text, hover) >= 4.5, "{a:?} hover");
            if hsl(a).1 > 0.1 {
                assert!((hsl(p).0 - hsl(a).0).abs() < 0.02, "{a:?} keeps its hue");
            }
        }
    }

    #[test]
    fn close_button_fill_is_a_deep_red_light_text_reads_on() {
        let t = Theme::load_default();
        let f = t.danger_fill();
        assert!(contrast(t.roles.text, f) >= 5.0, "{:.2}", contrast(t.roles.text, f));
        assert!(contrast(t.roles.text, t.danger_pressed()) >= 5.0);
        assert!((hsl(f).0 - hsl(t.roles.danger).0).abs() < 0.02, "keeps the danger hue");
        // Distinct from the panel it sits on (3:1 for a control boundary is not needed:
        // the icon carries the state), but clearly a different colour.
        assert!(contrast(f, t.roles.panel) > 1.3);
    }

    #[test]
    fn bad_reference_is_an_error() {
        assert!(Theme::parse(DEFAULT_THEME, Some("[roles]\naccent = \"mauvee\"")).is_err());
    }
}

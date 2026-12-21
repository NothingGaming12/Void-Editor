//! The theme manager: themes as plain data.
//!
//! - [`TOKENS`]: every colour a theme can set, grouped by purpose. The one
//!   list the file format, the theme editor and [`docs/themes.md`] follow;
//!   a new interface colour starts here (docs/design-system.md, section 2).
//! - [`ThemeData`]: a theme as written down (name, author, base and the
//!   colours it sets). [`ThemeData::resolve`] turns it into the
//!   [`Theme`] the interface paints with.
//! - [`file`]: the `.toml` format and its loader, which treats every file as
//!   untrusted data.
//! - [`presets`]: the built-in themes. - [`store`]: the user's own themes.
//! - [`ui`]: Preferences > Appearance and the theme editor.
//!
//! Themes only ever colour the editor. The picture, exports and project
//! files never see them, and nothing here touches the network.

pub mod file;
pub mod presets;
pub mod store;
pub mod ui;

use crate::theme::{Theme, mix, with_alpha};
use egui::Color32;

/// What a token's colours are for: a table of the theme file and a section
/// of the theme editor.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Background,
    Text,
    Accent,
    Border,
    Timeline,
    Clip,
    Status,
    Widget,
}

impl Group {
    pub const ALL: [Group; 8] = [
        Group::Background,
        Group::Text,
        Group::Accent,
        Group::Border,
        Group::Timeline,
        Group::Clip,
        Group::Status,
        Group::Widget,
    ];

    /// The table's name in a theme file.
    pub fn key(self) -> &'static str {
        match self {
            Group::Background => "background",
            Group::Text => "text",
            Group::Accent => "accent",
            Group::Border => "border",
            Group::Timeline => "timeline",
            Group::Clip => "clip",
            Group::Status => "status",
            Group::Widget => "widget",
        }
    }

    /// The section's title in the theme editor.
    pub fn label(self) -> &'static str {
        match self {
            Group::Background => "Backgrounds",
            Group::Text => "Text",
            Group::Accent => "Accent",
            Group::Border => "Borders",
            Group::Timeline => "Timeline",
            Group::Clip => "Clips and blocks",
            Group::Status => "Status",
            Group::Widget => "Buttons and fields",
        }
    }
}

/// What a colour is when a theme leaves it out.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Missing {
    /// The base's colour (dark: Nothing, light: Light).
    Base,
    /// The theme's own colour of this token (`(group, key)`).
    Same(Group, &'static str),
    /// Computed from the theme's other colours, readable by construction.
    Derived,
}

/// One colour of a theme.
pub struct Token {
    pub group: Group,
    /// Its key in the group's table.
    pub key: &'static str,
    pub label: &'static str,
    /// Where it shows (the editor's tooltip, docs/themes.md).
    pub hint: &'static str,
    pub missing: Missing,
    /// Part of the format, but nothing paints it yet: the editor leaves it out.
    pub reserved: bool,
    pub get: fn(&Theme) -> Color32,
    set: fn(&mut Theme, Color32),
}

macro_rules! token {
    ($group:ident $key:literal, $label:literal, $hint:literal, $missing:expr, $($field:ident).+) => {
        Token {
            group: Group::$group,
            key: $key,
            label: $label,
            hint: $hint,
            missing: $missing,
            reserved: false,
            get: |t| t.$($field).+,
            set: |t, c| t.$($field).+ = c,
        }
    };
    (reserved $($rest:tt)*) => { Token { reserved: true, ..token!($($rest)*) } };
}

use Missing::{Base, Derived, Same};

/// Every colour a theme can set, in the order they are resolved and listed.
/// A [`Missing::Same`] token comes after the one it follows.
#[rustfmt::skip]
pub static TOKENS: &[Token] = &[
    token!(Background "window", "Window", "Behind the picture and between panels", Base, roles.letterbox),
    token!(Background "panel", "Panels", "Media list, properties, bars and Preferences pages", Base, roles.panel),
    token!(Background "popup", "Dialogs and menus", "Dialogs, menus and tooltips", Base, roles.raised),
    token!(Background "input", "Input fields", "Text and number fields, sunken areas", Base, roles.field),
    token!(Background "shadow", "Shadow", "Soft shadows of menus and dialogs", Base, roles.shadow),
    token!(Background "scrim", "Dimming", "Dims the window behind a dialog; also the darker shade of pressed buttons", Base, roles.scrim),

    token!(Text "normal", "Normal", "Most text", Base, roles.text),
    token!(Text "secondary", "Secondary", "Labels and track names", Base, roles.text_secondary),
    token!(Text "dim", "Dim", "Hints, notes and timecodes", Base, roles.text_hint),
    token!(Text "disabled", "Disabled", "Controls that are switched off", Base, roles.text_disabled),
    token!(Text "on_accent", "On accent", "Labels on accent buttons and on clips", Base, roles.on_fill),
    token!(Text "on_destructive", "On destructive", "Label of a destructive button under the pointer", Base, roles.on_accent),

    token!(Accent "accent", "Accent", "Active switches, links and highlights", Base, roles.accent),
    token!(Accent "hover", "Accent hover", "The accent under the pointer", Derived, roles.accent_hover),
    token!(Accent "active", "Accent pressed", "The accent while pressed", Derived, accent_pressed),
    token!(Accent "selection", "Selected rows", "Behind selected rows, selected text and active switches", Derived, accent_fill),
    token!(Accent "focus", "Focus ring", "Around the control with keyboard focus", Same(Group::Accent, "accent"), roles.focus),
    token!(Accent "glow", "Glow", "The soft glow behind the Export dialog", Same(Group::Accent, "accent"), roles.glow),
    token!(Accent "button", "Accent button", "Export, Create and other main buttons, progress bars, selected clip labels", Derived, primary),
    token!(Accent "button_hover", "Accent button hover", "The same button under the pointer", Derived, primary_hover),

    token!(Border "normal", "Border", "Outlines of dialogs, menus and hovered fields", Base, roles.border),
    token!(Border "subtle", "Separators", "Lines between panels and sections, field edges", Base, roles.border_subtle),

    token!(Timeline "background", "Background", "Below and between the tracks", Same(Group::Background, "window"), roles.timeline),
    token!(Timeline "ruler", "Ruler", "Behind the time ruler", Same(Group::Background, "panel"), roles.ruler),
    token!(Timeline "header", "Track headers", "Behind the track names and buttons", Same(Group::Background, "panel"), roles.track_header),
    token!(Timeline "track", "Tracks", "Behind the clips; also faint panel areas", Base, roles.lanes),
    token!(Timeline "tick_minor", "Small ticks", "Short lines of the ruler", Base, roles.tick_minor),
    token!(Timeline "tick_major", "Large ticks", "Long lines of the ruler", Base, roles.tick_major),
    token!(reserved Timeline "grid", "Grid lines", "Reserved: the timeline has no grid lines yet", Same(Group::Timeline, "tick_minor"), roles.gridline),
    token!(Timeline "playhead", "Playhead", "The playhead line and its handle", Same(Group::Accent, "accent"), roles.playhead),
    token!(Timeline "selection", "Selection", "Outline of selected clips, the selection box and the in / out range", Same(Group::Accent, "accent"), roles.selection),
    token!(Timeline "clip_border", "Clip outline", "Around clips and blocks", Base, roles.clip_border),
    token!(Timeline "clip_hover", "Clip outline hover", "Around the clip under the pointer", Base, roles.clip_hover),
    token!(Timeline "marker", "Markers", "Timeline markers", Base, roles.marker),

    token!(Clip "video", "Video", "Video clips and tracks", Base, roles.clip_video),
    token!(Clip "audio", "Audio", "Audio clips, tracks and waveforms", Base, roles.clip_audio),
    token!(Clip "image", "Images", "Still images and GIFs", Same(Group::Clip, "video"), roles.clip_image),
    token!(Clip "text", "Text and captions", "Text clips and captions", Base, roles.clip_text),
    token!(Clip "shape", "Shapes", "Shapes and callouts", Base, roles.clip_shape),
    token!(Clip "zoom", "Zoom", "Zoom blocks", Base, roles.clip_zoom),
    token!(Clip "blur", "Blur", "Blur blocks", Base, roles.clip_blur),
    token!(Clip "shake", "Shake", "Shake blocks", Base, roles.clip_shake),
    token!(Clip "transition", "Transitions", "Transitions between clips", Base, roles.clip_transition),

    token!(Status "success", "Success", "Finished and ready, the level meter", Base, roles.success),
    token!(Status "warning", "Warning", "Warnings, solo, the snap line", Base, roles.warning),
    token!(Status "error", "Error", "Errors, mute, clipping", Base, roles.danger),
    token!(reserved Status "info", "Info", "Reserved: neutral notices use the normal text colour", Base, roles.info),
    token!(Status "proxy_ready", "Proxy ready", "A finished proxy", Same(Group::Status, "success"), roles.proxy_ready),
    token!(Status "proxy_building", "Proxy building", "A proxy being made, the proxy tag", Base, roles.proxy_building),

    token!(Widget "idle", "Idle", "Buttons and other controls at rest", Base, roles.widget),
    token!(Widget "hover", "Hover", "Controls under the pointer", Base, roles.widget_hover),
    token!(Widget "active", "Pressed", "Controls while pressed", Base, roles.widget_active),
    token!(Widget "destructive", "Destructive", "Delete and Reset buttons", Same(Group::Status, "error"), roles.destructive),
];

/// The index of `group.key` in [`TOKENS`].
pub fn token_index(group: Group, key: &str) -> Option<usize> {
    TOKENS.iter().position(|t| t.group == group && t.key == key)
}

/// A number of a theme's `[style]` table: key, label, allowed range, and
/// where it lives in the [`Theme`].
pub struct StyleKey {
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub min: f32,
    pub max: f32,
    pub get: fn(&Theme) -> f32,
    set: fn(&mut Theme, f32),
}

macro_rules! style_key {
    ($field:ident, $label:literal, $hint:literal, $min:literal ..= $max:literal) => {
        StyleKey {
            key: stringify!($field),
            label: $label,
            hint: $hint,
            min: $min,
            max: $max,
            get: |t| t.$field,
            set: |t, v| t.$field = v,
        }
    };
}

#[rustfmt::skip]
pub static STYLE: &[StyleKey] = &[
    style_key!(clip_fill_mix, "Clip strength", "How strongly a clip's colour fills its body", 0.0 ..= 1.0),
    style_key!(selection_alpha, "Range strength", "How strongly the in / out range is tinted", 0.0 ..= 1.0),
    style_key!(accent_fill_mix, "Selected row strength", "How much accent is behind selected rows", 0.0 ..= 1.0),
    style_key!(focus_width, "Focus ring width", "Points", 1.0 ..= 4.0),
    style_key!(selection_width, "Selection outline width", "Points, around selected clips", 1.0 ..= 4.0),
];

/// What a theme starts from: egui's base style and the colours it leaves out.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum BaseLook {
    #[default]
    Dark,
    Light,
}

impl BaseLook {
    pub const ALL: [BaseLook; 2] = [BaseLook::Dark, BaseLook::Light];

    pub fn key(self) -> &'static str {
        match self {
            BaseLook::Dark => "dark",
            BaseLook::Light => "light",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BaseLook::Dark => "Dark",
            BaseLook::Light => "Light",
        }
    }

    /// The theme missing colours come from.
    pub fn theme(self) -> &'static Theme {
        match self {
            BaseLook::Dark => Theme::nothing(),
            BaseLook::Light => presets::light(),
        }
    }
}

/// A theme as written down: what a theme file holds and the editor edits.
/// `None` colours and numbers are left out (see [`Missing`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeData {
    pub name: String,
    pub author: String,
    pub description: String,
    pub base: BaseLook,
    /// `[r, g, b, a]` per [`TOKENS`] entry.
    pub colors: Vec<Option<[u8; 4]>>,
    /// One per [`STYLE`] entry.
    pub style: Vec<Option<f32>>,
}

impl ThemeData {
    pub fn new(name: impl Into<String>, base: BaseLook) -> Self {
        Self {
            name: name.into(),
            author: String::new(),
            description: String::new(),
            base,
            colors: vec![None; TOKENS.len()],
            style: vec![None; STYLE.len()],
        }
    }

    /// The colours the interface paints with.
    pub fn resolve(&self) -> Theme {
        self.resolve_on(self.base.theme())
    }

    /// [`ThemeData::resolve`] over a given base theme.
    ///
    /// Colours with transparency are blended over the theme's panel colour
    /// here (interface surfaces are opaque), so contrast is what shows.
    fn resolve_on(&self, base: &Theme) -> Theme {
        let mut t = base.clone();
        t.name = self.name.clone();
        for (s, v) in STYLE.iter().zip(&self.style) {
            if let Some(v) = v {
                (s.set)(&mut t, v.clamp(s.min, s.max));
            }
        }
        // What is under a translucent colour: the panel, itself over the base's.
        let blend = |[r, g, b, a]: [u8; 4], under: Color32| {
            if a == 255 { Color32::from_rgb(r, g, b) } else { mix(under, Color32::from_rgb(r, g, b), a as f32 / 255.0) }
        };
        let panel = token_index(Group::Background, "panel").and_then(|i| self.colors[i]);
        let panel = panel.map_or(base.roles.panel, |c| blend(c, base.roles.panel));
        let set_of = |i: usize| self.colors[i].map(|c| blend(c, panel));
        for (i, token) in TOKENS.iter().enumerate() {
            let value = match token.missing {
                Missing::Base => set_of(i),
                Missing::Same(group, key) => {
                    let of = token_index(group, key).expect("a token follows one that exists");
                    Some(set_of(i).unwrap_or((TOKENS[of].get)(&t)))
                }
                Missing::Derived => None,
            };
            if let Some(c) = value {
                (token.set)(&mut t, c);
            }
        }
        // Its own accent brings its own hover shade; the base's accent keeps the base's.
        if token_index(Group::Accent, "accent").is_some_and(|i| self.colors[i].is_some()) {
            t.roles.accent_hover = mix(t.roles.accent, t.roles.text, 0.25);
        }
        t.roles.highlight = t.roles.text;
        t.derive();
        for (i, token) in TOKENS.iter().enumerate().filter(|(_, t)| t.missing == Missing::Derived) {
            if let Some(c) = set_of(i) {
                (token.set)(&mut t, c);
            }
        }
        // The overlay colours copy the roles; take the explicit hover shade too.
        if !t.light {
            t.overlay = t.roles.clone();
        }
        t
    }

    /// `theme` written down over `base`: colours that follow another one or
    /// are derived stay out, so they keep following it when it is edited.
    pub fn of(theme: &Theme, base: BaseLook) -> Self {
        let mut d = Self::new(theme.name.clone(), base);
        for (i, token) in TOKENS.iter().enumerate() {
            if token.missing == Missing::Base {
                d.colors[i] = Some((token.get)(theme).to_array());
            }
        }
        for (i, s) in STYLE.iter().enumerate() {
            let v = (s.get)(theme);
            d.style[i] = (v != (s.get)(base.theme())).then_some(v);
        }
        // Whatever still differs is explicit in `theme`. In list order, since
        // a later token can follow an earlier one.
        for (i, token) in TOKENS.iter().enumerate() {
            let want = (token.get)(theme);
            if (token.get)(&d.resolve()) != want {
                d.colors[i] = Some(want.to_array());
            }
        }
        d
    }

    /// The same theme with `accent` instead of its accent family (hover,
    /// pressed, selected rows, focus, glow and accent buttons follow it).
    pub fn with_accent(&self, accent: Color32, hover: Option<Color32>) -> Self {
        let mut d = self.clone();
        for (i, token) in TOKENS.iter().enumerate().filter(|(_, t)| t.group == Group::Accent) {
            d.colors[i] = match token.key {
                "accent" => Some(accent.to_array()),
                "hover" => hover.map(|c| c.to_array()),
                _ => None,
            };
        }
        d
    }

    /// Text and background pairs of the theme that read poorly: (what, ratio,
    /// smallest good ratio). For the editor's warning; never blocks anything.
    pub fn weak_contrast(theme: &Theme) -> Vec<(&'static str, f32, f32)> {
        contrast_pairs(theme)
            .into_iter()
            .map(|(what, fg, bg)| (what, crate::theme::contrast(fg, bg), READABLE))
            .filter(|(_, ratio, min)| ratio < min)
            .collect()
    }
}

/// WCAG AA for normal text.
pub const READABLE: f32 = 4.5;

/// The text and background pairs that make up the interface, for contrast checks.
pub fn contrast_pairs(t: &Theme) -> Vec<(&'static str, Color32, Color32)> {
    let r = &t.roles;
    let mut pairs = vec![];
    for (what, bg) in [
        ("Normal text on panels", r.panel),
        ("Normal text on the window", r.letterbox),
        ("Normal text on dialogs", r.raised),
        ("Normal text in fields", r.field),
        ("Normal text on tracks", r.lanes),
        ("Normal text on buttons", r.widget),
        ("Normal text on hovered buttons", r.widget_hover),
        ("Normal text on pressed buttons", r.widget_active),
        ("Normal text on selected rows", t.accent_fill()),
    ] {
        pairs.push((what, r.text, bg));
    }
    for (what, bg) in [
        ("Secondary text on panels", r.panel),
        ("Secondary text on dialogs", r.raised),
        ("Secondary text on tracks", r.lanes),
    ] {
        pairs.push((what, r.text_secondary, bg));
    }
    for (what, bg) in [
        ("Dim text on panels", r.panel),
        ("Dim text on the window", r.letterbox),
        ("Dim text on dialogs", r.raised),
        ("Dim text in fields", r.field),
        ("Dim text on the ruler", r.ruler),
    ] {
        pairs.push((what, r.text_hint, bg));
    }
    pairs.extend([
        ("Accent buttons", r.on_fill, t.primary()),
        ("Hovered accent buttons", r.on_fill, t.primary_hover()),
        ("Destructive buttons", r.destructive, r.widget),
        ("Hovered destructive buttons", r.on_accent, r.destructive),
        ("Accent text on panels", r.accent, r.panel),
        ("Accent text on dialogs", r.accent, r.raised),
        ("Accent text on selected rows", r.accent, t.accent_fill()),
        ("Warnings on panels", r.warning, r.panel),
        ("Warnings on dialogs", r.warning, r.raised),
        ("Errors on dialogs", r.danger, r.raised),
        ("Success text on panels", r.success, r.panel),
        ("Success text on dialogs", r.success, r.raised),
    ]);
    pairs.extend(crate::theme::ClipKind::ALL.map(|k| ("Clip labels", r.on_fill, t.clip_band(k))));
    // Labels of zoom, blur, shake and transition blocks sit on the body (timeline::look).
    let on_body = if t.light { r.text } else { r.on_fill };
    pairs.extend(crate::theme::ClipKind::ALL.map(|k| ("Block labels", on_body, t.clip_fill(k))));
    pairs
}

/// The swatches of a theme's row in Preferences: window, panel, text, accent,
/// and the video, audio and text clip colours.
pub fn swatches(t: &Theme) -> [Color32; 7] {
    let r = &t.roles;
    [r.letterbox, r.panel, r.text, r.accent, r.clip_video, r.clip_audio, r.clip_text]
}

/// The window behind a modal dialog, dimmed `opacity` of the way.
pub fn scrim(ctx: &egui::Context, opacity: f32) -> Color32 {
    let dim = ctx.data(|d| d.get_temp::<Color32>(scrim_id()));
    with_alpha(dim.unwrap_or(ctx.global_style().visuals.extreme_bg_color), 0.45 * opacity)
}

fn scrim_id() -> egui::Id {
    egui::Id::unique("theme-scrim")
}

/// Remember the theme's scrim for [`scrim`] (dialog helpers only get the context).
pub fn set_scrim(ctx: &egui::Context, c: Color32) {
    ctx.data_mut(|d| d.insert_temp(scrim_id(), c));
}

#[cfg(test)]
mod tests;

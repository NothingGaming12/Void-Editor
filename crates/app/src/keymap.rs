//! Keyboard actions, default bindings, user overrides and the cheat sheet.
//!
//! Every shortcut is an [`Action`] with an id (the key used in
//! `~/.config/void-editor/keymap.toml`), a label and default bindings. The
//! in-app cheat sheet (F1 / ?) is generated from the same table, so it can't
//! drift from what the keys actually do.
//!
//! ```toml
//! # ~/.config/void-editor/keymap.toml
//! [bindings]
//! split = ["S", "Ctrl+K"]
//! ripple_delete = ["Shift+Delete"]
//! ```

use egui::{Key, Modifiers};
use serde::Deserialize;
use std::collections::BTreeMap;

macro_rules! actions {
    ($( $variant:ident, $id:literal, $group:literal, $label:literal, [$($key:literal),*]; )*) => {
        #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Action { $($variant,)* }

        impl Action {
            pub const ALL: &'static [Action] = &[$(Action::$variant,)*];

            pub fn id(self) -> &'static str {
                match self { $(Action::$variant => $id,)* }
            }

            pub fn group(self) -> &'static str {
                match self { $(Action::$variant => $group,)* }
            }

            pub fn label(self) -> &'static str {
                match self { $(Action::$variant => $label,)* }
            }

            fn defaults(self) -> &'static [&'static str] {
                match self { $(Action::$variant => &[$($key),*],)* }
            }
        }
    };
}

actions! {
    PlayPause,       "play_pause",        "Playback", "Play / pause",                     ["Space"];
    StepBack,        "step_back",         "Playback", "Previous frame",                   ["Left"];
    StepForward,     "step_forward",      "Playback", "Next frame",                       ["Right"];
    StepBackSecond,  "step_back_second",  "Playback", "Back 1 second",                    ["Shift+Left"];
    StepForwardSecond, "step_forward_second", "Playback", "Forward 1 second",            ["Shift+Right"];
    PrevEdit,        "prev_edit",         "Playback", "Previous edit point",              ["Up"];
    NextEdit,        "next_edit",         "Playback", "Next edit point",                  ["Down"];
    GoStart,         "go_start",          "Playback", "Go to start",                      ["Home"];
    GoEnd,           "go_end",            "Playback", "Go to end",                        ["End"];
    Split,           "split",             "Editing",  "Split at playhead (selection, or all tracks)", ["S", "Ctrl+K"];
    RippleTrimStart, "ripple_trim_start", "Editing",  "Ripple-trim clip start to playhead", ["Q"];
    RippleTrimEnd,   "ripple_trim_end",   "Editing",  "Ripple-trim clip end to playhead", ["W"];
    Delete,          "delete",            "Editing",  "Delete (leave gap)",               ["Delete", "Backspace"];
    RippleDelete,    "ripple_delete",     "Editing",  "Ripple delete (close gap)",        ["Shift+Delete", "Shift+Backspace"];
    Undo,            "undo",              "Editing",  "Undo",                             ["Ctrl+Z"];
    ToggleHistory,   "toggle_history",    "Editing",  "Undo history window",              ["Ctrl+H"];
    Redo,            "redo",              "Editing",  "Redo",                             ["Ctrl+Shift+Z", "Ctrl+Y"];
    SelectAll,       "select_all",        "Editing",  "Select all clips",                 ["Ctrl+A"];
    Deselect,        "deselect",          "Editing",  "Deselect",                         ["Escape"];
    ToggleSnap,      "toggle_snap",       "Editing",  "Toggle snapping",                  ["N"];
    AddText,         "add_text",          "Editing",  "Add text at playhead",             ["T"];
    SpeedUp,         "speed_up",          "Editing",  "Faster (clip speed up a step)",    ["Ctrl+CloseBracket"];
    SpeedDown,       "speed_down",        "Editing",  "Slower (clip speed down a step)",  ["Ctrl+OpenBracket"];
    SpeedReset,      "speed_reset",       "Editing",  "Normal speed (100%)",              [];
    SpeedRamp,       "speed_ramp",        "Editing",  "Speed ramp (dialog: slow-mo dip, speed-up, ease in / out, hit-slow) on the selected clip or the in/out range", ["Shift+R"];
    RemoveRamp,      "remove_ramp",       "Editing",  "Remove the speed ramp of the selected clip", [];
    ToggleKeepPitch, "toggle_keep_pitch", "Editing",  "Keep pitch on / off (sped-up audio)", [];
    ToggleReverse,   "toggle_reverse",    "Editing",  "Reverse clip on / off (selection, else the clip under the playhead)", ["Ctrl+R"];
    ToggleReverseAlone, "toggle_reverse_alone", "Editing", "Reverse only the selected clip, not its linked audio / video", ["Ctrl+Alt+R"];
    AddTransition,   "add_transition",    "Editing",  "Add transition (cuts between selected clips, else the cut nearest the playhead)", ["Ctrl+D"];
    TextToSpeech,    "text_to_speech",    "Editing",  "Text to speech (espeak-ng) at the playhead", ["Shift+T"];
    AddBleep,        "add_bleep",         "Editing",  "Bleep sound (dialog) at the playhead", ["Ctrl+Shift+B"];
    BleepSelection,  "bleep_selection",   "Editing",  "Bleep selection (mute the in/out range or selected audio, put a bleep over it)", ["Shift+B"];
    RemoveSilence,   "remove_silence",    "Editing",  "Remove silence from audio (dialog)", ["Ctrl+Shift+X"];
    GenerateCaptions, "generate_captions", "Editing", "Generate captions from an audio track (whisper, offline)", ["Ctrl+Shift+C"];
    RemoveCaptions,  "remove_captions",   "Editing",  "Remove generated captions (the selected caption's set, else all)", [];
    FreezeFrame,     "freeze_frame",      "Editing",  "Freeze frame (split at the playhead and hold the frame)", ["Shift+F"];
    AddMarker,       "add_marker",        "Editing",  "Add marker (chapter) at the playhead", ["M"];
    NextMarker,      "next_marker",       "Playback", "Next marker",                      ["Ctrl+Right"];
    PrevMarker,      "prev_marker",       "Playback", "Previous marker",                  ["Ctrl+Left"];
    MarkIn,          "mark_in",           "Editing",  "Mark in (export range)",           ["I"];
    MarkOut,         "mark_out",          "Editing",  "Mark out (export range)",          ["O"];
    ClearMarks,      "clear_marks",       "Editing",  "Clear in/out",                     ["Alt+X"];
    ToggleAudioScrub, "toggle_audio_scrub", "Playback", "Audio while scrubbing",         ["Shift+S"];
    AddZoom,         "add_zoom",          "Zoom",     "Add zoom block (marked range, else selected clips, else 3 s at playhead)", ["Z"];
    ToggleZoomEditView, "toggle_zoom_edit_view", "Zoom", "Edit focus on the unzoomed frame / review the zoom", ["Shift+Z"];
    AddBlur,         "add_blur",          "Effects",  "Add blur block (marked range, else selected clips, else 3 s at playhead)", ["B"];
    AddShake,        "add_shake",         "Effects",  "Add shake block (impact) at the playhead", ["J"];
    CopyColor,       "copy_color",        "Effects",  "Copy the color correction of the selected clip", ["Ctrl+Alt+C"];
    PasteColor,      "paste_color",       "Effects",  "Paste the copied color correction onto the selected clips", ["Ctrl+Alt+V"];
    ToggleColorBypass, "toggle_color_bypass", "Effects", "Before / after: preview without color correction", ["Shift+G"];
    ToggleChromaKey, "toggle_chroma_key", "Effects",  "Chroma key on / off for the selected clips (green screen)", ["Shift+K"];
    ToggleProxies,   "toggle_proxies",    "View",     "Use proxies / originals",          ["P"];
    ZoomIn,          "zoom_in",           "View",     "Zoom timeline in",                 ["Equals", "Plus"];
    ZoomOut,         "zoom_out",          "View",     "Zoom timeline out",                ["Minus"];
    ToggleQueue,     "toggle_queue",      "View",     "Render queue window",              [];
    ZoomFit,         "zoom_fit",          "View",     "Fit timeline",                     ["Backslash"];
    CheatSheet,      "cheat_sheet",       "View",     "Keyboard shortcuts",               ["F1", "Shift+Questionmark", "Questionmark"];
    ToggleStats,     "toggle_stats",      "View",     "Performance overlay",              ["F3"];
    ResetStats,      "reset_stats",       "View",     "Reset performance counters",       ["Shift+F3"];
    ReloadTheme,     "reload_theme",      "View",     "Reload theme and keymap",          ["F5"];
    NewProject,      "new_project",       "File",     "New project…",                     ["Ctrl+N"];
    OpenProject,     "open_project",      "File",     "Open project…",                    ["Ctrl+O"];
    CloseProject,    "close_project",     "File",     "Close project", [];
    Save,            "save",              "File",     "Save project",                     ["Ctrl+S"];
    SaveAs,          "save_as",           "File",     "Save project as…",                 ["Ctrl+Shift+S"];
    SaveFrame,       "save_frame",        "File",     "Save frame as PNG…",               ["Ctrl+Shift+P"];
    Import,          "import",            "File",     "Import media",                     ["Ctrl+I"];
    Export,          "export",            "File",     "Export…",                          ["Ctrl+M"];
}

impl Action {
    /// Whether holding the key repeats the action: playhead stepping and
    /// zoom do; edits (split, trim, delete, …) fire once per press.
    pub fn repeats(self) -> bool {
        matches!(
            self,
            Action::StepBack
                | Action::StepForward
                | Action::StepBackSecond
                | Action::StepForwardSecond
                | Action::PrevEdit
                | Action::NextEdit
                | Action::NextMarker
                | Action::PrevMarker
                | Action::ZoomIn
                | Action::ZoomOut
        )
    }
}

/// Fixed size of the shortcuts window: it is not resizable, and its list scrolls inside.
pub const CHEAT_SHEET_SIZE: egui::Vec2 = egui::vec2(860.0, 480.0);

/// Mouse gestures (listed in the cheat sheet; not remappable).
pub const MOUSE: &[(&str, &str)] = &[
    ("Drag ruler / empty lane", "Scrub"),
    ("Click clip", "Select (with its linked clips)"),
    ("Shift/Ctrl + click clip", "Add to / remove from selection"),
    ("Drag clip", "Move (Alt: ignore links)"),
    ("Drag clip edge", "Trim (Ctrl: ripple trim)"),
    ("Drag zoom block", "Move it along the zoom lane (top row)"),
    ("Drag zoom block edge", "Resize it"),
    ("Drag blur block", "Move it along the blur lane (under the zoom lane), or up/down between stacked lanes"),
    ("Drag blur block edge", "Resize it"),
    (
        "Drag on preview (blur block selected)",
        "Move a region · corner of the active region: resize · elsewhere: draw a new region",
    ),
    ("Drag on preview (zoom block selected)", "Move the focus rectangle · corner: amount · elsewhere: draw a new one"),
    ("Wheel", "Pan timeline"),
    ("Ctrl + wheel", "Zoom at cursor"),
    ("Shift + wheel", "Scroll tracks"),
    ("Middle drag", "Pan"),
    ("Drag from media list", "Place on timeline"),
    ("Double-click media", "Append to timeline"),
];

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Binding {
    pub fn parse(s: &str) -> Option<Self> {
        let mut b = Binding { key: Key::Space, ctrl: false, shift: false, alt: false };
        let parts: Vec<&str> = s.split('+').map(str::trim).collect();
        // A lone "+" or a trailing "++" means the Plus key.
        let (mods, key) = match parts.as_slice() {
            [.., "", ""] => (&parts[..parts.len() - 2], "Plus"),
            [mods @ .., key] => (mods, *key),
            [] => return None,
        };
        for m in mods {
            match m.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "cmd" => b.ctrl = true,
                "shift" => b.shift = true,
                "alt" => b.alt = true,
                _ => return None,
            }
        }
        b.key = Key::from_name(key).or_else(|| Key::from_name(&key.to_ascii_uppercase()))?;
        Some(b)
    }

    fn modifiers(self) -> Modifiers {
        Modifiers { alt: self.alt, ctrl: self.ctrl, shift: self.shift, mac_cmd: false, command: self.ctrl }
    }

    pub fn label(self) -> String {
        let mut s = String::new();
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.shift, "Shift+"), (self.alt, "Alt+")] {
            if on {
                s.push_str(name);
            }
        }
        // egui's default fonts have no arrow glyphs (⏴⏵⏶⏷ render as boxes),
        // so spell arrows out; everything else uses egui's symbol or name.
        s.push_str(match self.key {
            Key::ArrowLeft => "Left",
            Key::ArrowRight => "Right",
            Key::ArrowUp => "Up",
            Key::ArrowDown => "Down",
            key => key.symbol_or_name(),
        });
        s
    }
}

#[derive(Deserialize, Default)]
struct KeymapFile {
    #[serde(default)]
    bindings: BTreeMap<String, Vec<String>>,
}

pub struct Keymap {
    bindings: BTreeMap<Action, Vec<Binding>>,
}

impl Keymap {
    pub fn user_path() -> Option<std::path::PathBuf> {
        dirs::config_dir().map(|d| d.join("void-editor").join("keymap.toml"))
    }

    /// Defaults, overridden per action by the user's keymap.toml.
    pub fn load() -> Self {
        let mut bindings: BTreeMap<Action, Vec<Binding>> = Action::ALL
            .iter()
            .map(|&a| (a, a.defaults().iter().map(|s| Binding::parse(s).expect("valid default binding")).collect()))
            .collect();
        if let Some(path) = Self::user_path().filter(|p| p.exists()) {
            match std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|s| toml::from_str::<KeymapFile>(&s).map_err(|e| e.to_string()))
            {
                Ok(file) => {
                    for (id, keys) in file.bindings {
                        let Some(&action) = Action::ALL.iter().find(|a| a.id() == id) else {
                            log::error!("keymap: unknown action `{id}`");
                            continue;
                        };
                        let parsed: Vec<Binding> = keys
                            .iter()
                            .filter_map(|k| {
                                Binding::parse(k).or_else(|| {
                                    log::error!("keymap: can't parse `{k}` for `{id}`");
                                    None
                                })
                            })
                            .collect();
                        bindings.insert(action, parsed);
                    }
                    log::info!("keymap: loaded {}", path.display());
                }
                Err(e) => log::error!("keymap {}: {e}; using defaults", path.display()),
            }
        }
        let km = Self { bindings };
        for (a, b, binding) in km.conflicts() {
            log::warn!("keymap: {} is bound to both `{}` and `{}`", binding.label(), a.id(), b.id());
        }
        km
    }

    fn conflicts(&self) -> Vec<(Action, Action, Binding)> {
        let mut seen: Vec<(Binding, Action)> = vec![];
        let mut out = vec![];
        for (&a, list) in &self.bindings {
            for &b in list {
                if let Some(&(_, other)) = seen.iter().find(|(x, _)| *x == b) {
                    out.push((other, a, b));
                }
                seen.push((b, a));
            }
        }
        out
    }

    pub fn bindings(&self, action: Action) -> &[Binding] {
        self.bindings.get(&action).map_or(&[], Vec::as_slice)
    }

    /// Actions triggered this frame (exact modifier match). Holding a key
    /// repeats only navigation actions ([`Action::repeats`]); edits fire once.
    pub fn triggered(&self, input: &egui::InputState) -> Vec<Action> {
        self.triggered_by(&input.events)
    }

    fn triggered_by(&self, events: &[egui::Event]) -> Vec<Action> {
        let mut out = vec![];
        for ev in events {
            let egui::Event::Key { key, pressed: true, repeat, modifiers, .. } = ev else { continue };
            for (&action, list) in &self.bindings {
                if list.iter().any(|b| b.key == *key && modifiers.matches_exact(b.modifiers()))
                    && (!repeat || action.repeats())
                    && !out.contains(&action)
                {
                    out.push(action);
                }
            }
        }
        out
    }

    /// The cheat-sheet window.
    pub fn cheat_sheet(&self, ctx: &egui::Context, open: &mut bool, theme: &crate::theme::Theme) {
        let r = &theme.roles;
        egui::Window::new("Keyboard shortcuts")
            .open(open)
            .collapsible(false)
            .resizable(false)
            .fixed_size(CHEAT_SHEET_SIZE)
            .max_size(CHEAT_SHEET_SIZE)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(CHEAT_SHEET_SIZE.y).show(
                    ui,
                    |ui| {
                        let mut group = "";
                        egui::Grid::new("keys").num_columns(2).spacing([24.0, 4.0]).striped(false).show(ui, |ui| {
                            for &a in Action::ALL {
                                if a.group() != group {
                                    group = a.group();
                                    ui.label(
                                        egui::RichText::new(group)
                                            .font(crate::style::semibold(crate::style::TEXT_BODY))
                                            .color(r.accent),
                                    );
                                    ui.end_row();
                                }
                                ui.label(egui::RichText::new(a.label()).color(r.text));
                                // Each binding as a key cap; a dash when the action has none.
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = crate::style::S4;
                                    for b in self.bindings(a) {
                                        crate::widgets::key_cap(ui, theme, &b.label());
                                    }
                                    if self.bindings(a).is_empty() {
                                        ui.label(egui::RichText::new("—").color(r.text_disabled));
                                    }
                                });
                                ui.end_row();
                            }
                            ui.label(
                                egui::RichText::new("Mouse")
                                    .font(crate::style::semibold(crate::style::TEXT_BODY))
                                    .color(r.accent),
                            );
                            ui.end_row();
                            for (gesture, what) in MOUSE {
                                ui.label(egui::RichText::new(*what).color(r.text));
                                ui.label(
                                    egui::RichText::new(*gesture)
                                        .font(crate::style::mono(crate::style::TEXT_SMALL))
                                        .color(r.text_secondary),
                                );
                                ui.end_row();
                            }
                        });
                        ui.add_space(8.0);
                        let path = Self::user_path().map(|p| p.display().to_string()).unwrap_or_default();
                        ui.label(
                            egui::RichText::new(format!(
                                "Remap in {path} ([bindings] action = [\"Ctrl+K\"]), then F5."
                            ))
                            .size(crate::style::TEXT_SMALL)
                            .color(r.text_hint),
                        );
                    },
                );
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shortcuts window has one fixed size whatever the screen does, so
    /// its scroll area keeps working (resizing it used to break scrolling).
    #[test]
    fn cheat_sheet_has_a_fixed_size() {
        let km = Keymap {
            bindings: Action::ALL
                .iter()
                .map(|&a| (a, a.defaults().iter().map(|s| Binding::parse(s).unwrap()).collect()))
                .collect(),
        };
        let theme = crate::theme::Theme::load();
        let ctx = egui::Context::default();
        let mut open = true;
        let mut sizes = vec![];
        for h in [900.0, 900.0, 900.0, 700.0, 900.0] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, h))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| km.cheat_sheet(ui.ctx(), &mut open, &theme));
            out.textures_delta.clear();
            let rect = ctx
                .memory(|m| {
                    m.areas()
                        .visible_layer_ids()
                        .into_iter()
                        .filter(|l| l.order == egui::Order::Middle)
                        .filter_map(|l| m.area_rect(l.id))
                        .next()
                })
                .expect("the window is shown");
            sizes.push(rect.size());
        }
        let sizes = sizes.split_off(1);
        let first = sizes[0];
        assert!(sizes.iter().all(|s| (*s - first).length() < 1.0), "{sizes:?}");
        assert!(first.y <= CHEAT_SHEET_SIZE.y + 60.0 && first.x <= CHEAT_SHEET_SIZE.x + 60.0, "{first:?}");
    }

    #[test]
    fn all_defaults_parse_and_dont_conflict() {
        let km = Keymap {
            bindings: Action::ALL
                .iter()
                .map(|&a| (a, a.defaults().iter().map(|s| Binding::parse(s).unwrap()).collect()))
                .collect(),
        };
        assert!(km.conflicts().is_empty(), "{:?}", km.conflicts());
    }

    #[test]
    fn held_keys_repeat_only_navigation() {
        let km = Keymap {
            bindings: Action::ALL
                .iter()
                .map(|&a| (a, a.defaults().iter().map(|s| Binding::parse(s).unwrap()).collect()))
                .collect(),
        };
        let key = |key, repeat| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers: egui::Modifiers::NONE,
        };
        assert_eq!(km.triggered_by(&[key(egui::Key::S, false)]), vec![Action::Split]);
        assert!(km.triggered_by(&[key(egui::Key::S, true)]).is_empty(), "held S must not split again");
        assert!(km.triggered_by(&[key(egui::Key::Q, true), key(egui::Key::W, true)]).is_empty());
        assert_eq!(km.triggered_by(&[key(egui::Key::ArrowRight, true)]), vec![Action::StepForward]);
    }

    #[test]
    fn labels_use_renderable_text() {
        assert_eq!(Binding::parse("Shift+Left").unwrap().label(), "Shift+Left");
        assert_eq!(Binding::parse("Down").unwrap().label(), "Down");
        // Every default label must be drawable with egui's built-in fonts.
        let fonts = egui::FontDefinitions::default();
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts);
        let mut out = ctx.run_ui(Default::default(), |_| {});
        out.textures_delta.clear(); // no renderer in tests
        for &a in Action::ALL {
            for k in a.defaults() {
                let label = Binding::parse(k).unwrap().label();
                for ch in label.chars() {
                    assert!(
                        ctx.fonts_mut(|f| f.has_glyph(&egui::FontId::monospace(12.0), ch)),
                        "no glyph for {ch:?} in {label}"
                    );
                }
            }
        }
    }

    #[test]
    fn parse_modifiers_and_names() {
        let b = Binding::parse("Ctrl+Shift+Z").unwrap();
        assert!(b.ctrl && b.shift && !b.alt && b.key == Key::Z);
        assert_eq!(Binding::parse("s").unwrap().key, Key::S);
        assert_eq!(Binding::parse("Ctrl++").unwrap().key, Key::Plus);
        assert!(Binding::parse("Hyper+X").is_none());
        assert!(Binding::parse("Ctrl+Nope").is_none());
    }
}

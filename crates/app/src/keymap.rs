//! Keyboard actions, default bindings, user overrides and the cheat sheet.
//!
//! Every shortcut is an [`Action`] with an id (the key used in
//! `~/.config/void-editor/keymap.toml`), a label and default bindings. The
//! in-app shortcuts window (F1 / ?, `shortcuts_ui`) is generated from the same
//! table, so it can't drift from what the keys actually do, and rebinding
//! there writes this file.
//!
//! ```toml
//! # ~/.config/void-editor/keymap.toml
//! [bindings]
//! split = ["S", "Ctrl+K"]
//! ripple_delete = ["Shift+Delete"]
//! ```
//! An action listed here replaces its default bindings (`[]` = unbound);
//! actions not listed keep theirs. The defaults are those of the keyboard
//! preset (`keymap_presets`), named by an optional top-level
//! `preset = "premiere"` (absent = Void's own), so custom bindings are kept
//! as overrides on top of a preset.

use crate::keymap_presets::Preset;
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
    Play,            "play",              "Playback", "Play forward (L in the editor presets)", [];
    Pause,           "pause",             "Playback", "Pause (K in the editor presets)",  [];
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
    ToggleGuides,    "toggle_guides",     "Editing",  "Smart guides on / off (snap on the preview; hold Alt to skip)", ["Shift+N"];
    AddText,         "add_text",          "Editing",  "Add text at playhead",             ["T"];
    AddShape,        "add_shape",         "Editing",  "Add a shape or callout (box, ellipse, line, arrow, highlight) at the playhead", ["H"];
    CopyClips,       "copy_clips",        "Editing",  "Copy the selected shapes and text clips", ["Ctrl+C"];
    PasteClips,      "paste_clips",       "Editing",  "Paste the copied shapes and text clips at the playhead", ["Ctrl+V"];
    DuplicateClips,  "duplicate_clips",   "Editing",  "Duplicate the selected shapes and text clips right after themselves", ["Ctrl+Shift+D"];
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
    RecordCameraCountdown, "record_camera_countdown", "Zoom", "Record camera with a countdown first (the Record camera button; press again or Esc to cancel)", ["Ctrl+Shift+R"];
    RecordCamera,    "record_camera",     "Zoom",     "Record camera: the selected zoom block's focus follows the mouse while it plays (hold or press again to stop)", ["R"];
    AddBlur,         "add_blur",          "Effects",  "Add blur block (marked range, else selected clips, else 3 s at playhead)", ["B"];
    AddShake,        "add_shake",         "Effects",  "Add shake block (impact) at the playhead", ["J"];
    CopyColor,       "copy_color",        "Effects",  "Copy the color correction of the selected clip", ["Ctrl+Alt+C"];
    PasteColor,      "paste_color",       "Effects",  "Paste the copied color correction onto the selected clips", ["Ctrl+Alt+V"];
    CopyEffects,     "copy_effects",      "Effects",  "Copy the effects of the selected clip", [];
    PasteEffects,    "paste_effects",     "Effects",  "Replace the effects of the selected clips with the copied ones", [];
    ToggleColorBypass, "toggle_color_bypass", "Effects", "Before / after: preview without color correction", ["Shift+G"];
    ToggleChromaKey, "toggle_chroma_key", "Effects",  "Chroma key on / off for the selected clips (green screen)", ["Shift+K"];
    ToggleProxies,   "toggle_proxies",    "View",     "Use proxies / originals",          ["P"];
    ZoomIn,          "zoom_in",           "View",     "Zoom timeline in",                 ["Equals", "Plus"];
    ZoomOut,         "zoom_out",          "View",     "Zoom timeline out",                ["Minus"];
    ToggleQueue,     "toggle_queue",      "View",     "Render queue window",              [];
    ZoomFit,         "zoom_fit",          "View",     "Fit timeline",                     ["Backslash"];
    TracksTaller,    "tracks_taller",     "View",     "Taller tracks",                    ["Alt+Equals", "Alt+Plus"];
    TracksShorter,   "tracks_shorter",    "View",     "Shorter tracks",                   ["Alt+Minus"];
    TracksNormal,    "tracks_normal",     "View",     "Normal track height",              ["Alt+0"];
    CheatSheet,      "cheat_sheet",       "View",     "Keyboard shortcuts",               ["F1", "Shift+Questionmark", "Questionmark"];
    ToggleStats,     "toggle_stats",      "View",     "Performance overlay",              ["F3"];
    ResetStats,      "reset_stats",       "View",     "Reset performance counters",       ["Shift+F3"];
    ReloadTheme,     "reload_theme",      "View",     "Reload theme and keymap",          ["F5"];
    KeymapPresets,   "keymap_presets",    "View",     "Choose a keyboard preset (Void, Premiere, Resolve, Kdenlive, Shotcut, CapCut, Final Cut)", [];
    WelcomeTour,     "welcome_tour",      "Help",     "Replay the welcome tour", [];
    ReportBug,       "report_bug",        "Help",     "Report a bug (builds a report on your computer; nothing is sent)", [];
    NewProject,      "new_project",       "File",     "New project…",                     ["Ctrl+N"];
    OpenProject,     "open_project",      "File",     "Open project…",                    ["Ctrl+O"];
    SaveTemplate,    "save_template",     "File",     "Save as template", [];
    Templates,       "templates",         "File",     "New from template", [];
    VersionHistory,  "version_history",   "File",     "Version history", [];
    CloseProject,    "close_project",     "File",     "Close project", [];
    Save,            "save",              "File",     "Save project",                     ["Ctrl+S"];
    SaveAs,          "save_as",           "File",     "Save project as…",                 ["Ctrl+Shift+S"];
    SaveFrame,       "save_frame",        "File",     "Save frame as PNG…",               ["Ctrl+Shift+P"];
    Import,          "import",            "File",     "Import media",                     ["Ctrl+I"];
    Export,          "export",            "File",     "Export…",                          ["Ctrl+M"];
    Preferences,     "preferences",       "File",     "Preferences…",                     ["Ctrl+Comma"];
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
                | Action::TracksTaller
                | Action::TracksShorter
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
    ("Alt + wheel", "Track height"),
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

    /// The binding for a key press, or `None` for keys that can't be bound.
    /// Ctrl and the platform command key are the same modifier here.
    pub fn from_press(key: Key, modifiers: Modifiers) -> Option<Self> {
        // Keys that only exist to type text or are produced by modifiers alone.
        if matches!(key, Key::Copy | Key::Cut | Key::Paste) {
            return None;
        }
        Some(Binding { key, ctrl: modifiers.ctrl || modifiers.command, shift: modifiers.shift, alt: modifiers.alt })
    }

    /// The string written to keymap.toml: modifiers then egui's key *name*,
    /// which [`Binding::parse`] reads back (`Ctrl+Shift+CloseBracket`).
    pub fn config_string(self) -> String {
        let mut s = String::new();
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.shift, "Shift+"), (self.alt, "Alt+")] {
            if on {
                s.push_str(name);
            }
        }
        s.push_str(self.key.name());
        s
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
    preset: Option<String>,
    #[serde(default)]
    bindings: BTreeMap<String, Vec<String>>,
}

/// How to settle a key that another action already uses.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Resolve {
    /// Take the key away from the other action.
    Replace,
    /// Give the other action the key this slot had before.
    Swap,
}

pub struct Keymap {
    preset: Preset,
    bindings: BTreeMap<Action, Vec<Binding>>,
}

impl Keymap {
    pub fn user_path() -> Option<std::path::PathBuf> {
        void_media::paths::config().map(|d| d.join("keymap.toml"))
    }

    /// Void's built-in bindings only.
    pub fn defaults() -> Self {
        Self::for_preset(Preset::Void)
    }

    /// A preset's bindings: Void's defaults with the preset's keys laid over
    /// them; a Void key the preset gives to another action is dropped.
    pub fn for_preset(preset: Preset) -> Self {
        let parse = |s: &&str| Binding::parse(s).expect("valid built-in binding");
        let overrides = preset.overrides();
        let taken: Vec<Binding> = overrides.iter().flat_map(|(_, keys)| keys.iter().map(parse)).collect();
        let bindings = Action::ALL
            .iter()
            .map(|&a| match overrides.iter().find(|(o, _)| *o == a) {
                Some((_, keys)) => (a, keys.iter().map(parse).collect()),
                None => (a, a.defaults().iter().map(parse).filter(|b| !taken.contains(b)).collect()),
            })
            .collect();
        Self { preset, bindings }
    }

    /// The preset these bindings start from.
    pub fn preset(&self) -> Preset {
        self.preset
    }

    /// The actions whose bindings differ from the preset's (custom bindings).
    pub fn custom_actions(&self) -> Vec<Action> {
        Action::ALL.iter().copied().filter(|&a| !self.is_default(a)).collect()
    }

    /// Switch to `preset`. With `keep_custom` every custom binding is laid
    /// over the new preset again (taking its keys away from other actions);
    /// otherwise the preset's bindings replace everything.
    pub fn set_preset(&mut self, preset: Preset, keep_custom: bool) {
        let custom: Vec<(Action, Vec<Binding>)> = if keep_custom {
            self.custom_actions().into_iter().map(|a| (a, self.bindings(a).to_vec())).collect()
        } else {
            vec![]
        };
        *self = Self::for_preset(preset);
        for (action, list) in custom {
            for &b in &list {
                for other in self.users_of(b, action) {
                    self.bindings.entry(other).or_default().retain(|x| *x != b);
                }
            }
            self.bindings.insert(action, list);
        }
    }

    /// Defaults, overridden per action by `text` (the contents of a keymap.toml).
    /// Unknown actions and unparsable keys are logged and skipped.
    pub fn from_toml(text: &str) -> Result<Self, String> {
        let file = toml::from_str::<KeymapFile>(text).map_err(|e| e.to_string())?;
        let preset = match file.preset.as_deref() {
            None => Preset::Void,
            Some(id) => Preset::from_id(id).unwrap_or_else(|| {
                log::error!("keymap: unknown preset `{id}`; using Void's");
                Preset::Void
            }),
        };
        let mut km = Self::for_preset(preset);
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
            km.bindings.insert(action, parsed);
        }
        Ok(km)
    }

    /// Defaults, overridden per action by the user's keymap.toml.
    pub fn load() -> Self {
        let mut km = Self::defaults();
        if let Some(path) = Self::user_path().filter(|p| p.exists()) {
            match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|s| Self::from_toml(&s)) {
                Ok(loaded) => {
                    km = loaded;
                    log::info!("keymap: loaded {}", path.display());
                }
                Err(e) => log::error!("keymap {}: {e}; using defaults", path.display()),
            }
        }
        for (a, b, binding) in km.conflicts() {
            log::warn!("keymap: {} is bound to both `{}` and `{}`", binding.label(), a.id(), b.id());
        }
        km
    }

    /// The bindings `action` has in this keymap's preset.
    fn preset_bindings(&self, action: Action) -> Vec<Binding> {
        Self::for_preset(self.preset).bindings.remove(&action).unwrap_or_default()
    }

    /// Whether `action` has exactly its preset's bindings.
    pub fn is_default(&self, action: Action) -> bool {
        self.bindings(action) == self.preset_bindings(action).as_slice()
    }

    /// Whether every action has its preset's bindings.
    pub fn all_default(&self) -> bool {
        let base = Self::for_preset(self.preset);
        Action::ALL.iter().all(|&a| self.bindings(a) == base.bindings(a))
    }

    /// Back to the defaults for one action. Another action that now shares a
    /// default key is left alone (the conflict is logged at the next load).
    pub fn reset(&mut self, action: Action) {
        let list = self.preset_bindings(action);
        self.bindings.insert(action, list);
    }

    /// Back to the preset's bindings for every action (the preset stays).
    pub fn reset_all(&mut self) {
        *self = Self::for_preset(self.preset);
    }

    /// The other actions that already use `binding`.
    pub fn users_of(&self, binding: Binding, except: Action) -> Vec<Action> {
        self.bindings.iter().filter(|(a, list)| **a != except && list.contains(&binding)).map(|(&a, _)| a).collect()
    }

    /// Put `binding` into `action`'s slot (`None` = add a new one), resolving
    /// a clash with other actions as `how`: [`Resolve::Replace`] takes the key
    /// away from them; [`Resolve::Swap`] gives them the binding the slot had
    /// (or nothing, for a new slot). The action's own duplicate is dropped.
    pub fn assign(&mut self, action: Action, slot: Option<usize>, binding: Binding, how: Resolve) {
        let old = slot.and_then(|i| self.bindings(action).get(i).copied());
        for other in self.users_of(binding, action) {
            let list = self.bindings.entry(other).or_default();
            let at = list.iter().position(|b| *b == binding).expect("user has the binding");
            match (how, old) {
                (Resolve::Swap, Some(old)) if !list.contains(&old) => list[at] = old,
                _ => {
                    list.remove(at);
                }
            }
        }
        let list = self.bindings.entry(action).or_default();
        match slot.filter(|&i| i < list.len()) {
            Some(i) => list[i] = binding,
            None => list.push(binding),
        }
        // Keep the first occurrence of each binding (the slot just written may be a later one).
        let written = binding;
        let mut seen_written = false;
        list.retain(|b| {
            if *b == written {
                let keep = !seen_written;
                seen_written = true;
                keep
            } else {
                true
            }
        });
    }

    #[cfg(test)]
    fn set_for_test(&mut self, action: Action, list: Vec<Binding>) {
        self.bindings.insert(action, list);
    }

    /// Remove the binding in `action`'s slot.
    pub fn clear_slot(&mut self, action: Action, slot: usize) {
        if let Some(list) = self.bindings.get_mut(&action)
            && slot < list.len()
        {
            list.remove(slot);
        }
    }

    /// keymap.toml with this keymap applied to `existing`: `[bindings]` lists
    /// exactly the actions that differ from the defaults (a cleared action is
    /// `[]`); everything else in the file (comments, other tables, keys for
    /// actions this build doesn't know) is left as it was.
    pub fn render_toml(&self, existing: &str) -> Result<String, String> {
        let mut doc = existing.parse::<toml_edit::DocumentMut>().map_err(|e| e.to_string())?;
        if !doc.contains_key("bindings") {
            doc["bindings"] = toml_edit::table();
        }
        if doc["bindings"].is_inline_table() {
            let item = std::mem::take(&mut doc["bindings"]);
            doc["bindings"] = toml_edit::Item::Table(item.into_table().map_err(|_| "bad [bindings]")?);
        }
        // The preset sits above the table; Void's own is the absent key.
        if self.preset == Preset::Void {
            doc.remove("preset");
        } else {
            doc["preset"] = toml_edit::value(self.preset.id());
        }
        let base = Self::for_preset(self.preset);
        let table = doc["bindings"].as_table_mut().ok_or("[bindings] is not a table")?;
        for &action in Action::ALL {
            if self.bindings(action) == base.bindings(action) {
                table.remove(action.id());
            } else {
                let mut array = toml_edit::Array::new();
                for b in self.bindings(action) {
                    array.push(b.config_string());
                }
                let mut new = toml_edit::Value::from(array);
                match table.get_mut(action.id()) {
                    // Keep the comment above a line that is being rewritten.
                    Some(old) => {
                        if let Some(v) = old.as_value() {
                            *new.decor_mut() = v.decor().clone();
                        }
                        *old = toml_edit::Item::Value(new);
                    }
                    None => {
                        table.insert(action.id(), toml_edit::Item::Value(new));
                    }
                }
            }
        }
        Ok(doc.to_string())
    }

    /// Write the keymap to `path` (atomically; creates the folder), keeping the rest of an existing file.
    pub fn save_to(&self, path: &std::path::Path) -> Result<(), String> {
        let existing = std::fs::read_to_string(path).unwrap_or_default();
        let text = self.render_toml(&existing)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        void_core::file::write_atomic(path, text.as_bytes()).map_err(|e| e.to_string())
    }

    pub fn conflicts(&self) -> Vec<(Action, Action, Binding)> {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_defaults_parse_and_dont_conflict() {
        let km = Keymap::defaults();
        assert!(km.conflicts().is_empty(), "{:?}", km.conflicts());
    }

    #[test]
    fn held_keys_repeat_only_navigation() {
        let km = Keymap::defaults();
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

    fn b(s: &str) -> Binding {
        Binding::parse(s).unwrap()
    }

    /// What keymap.toml stores for a binding reads back as the same binding,
    /// for every key egui knows and every modifier mix.
    #[test]
    fn config_strings_round_trip_for_every_key() {
        for &key in Key::ALL {
            for bits in 0..8 {
                let binding = Binding { key, ctrl: bits & 1 != 0, shift: bits & 2 != 0, alt: bits & 4 != 0 };
                let text = binding.config_string();
                assert_eq!(Binding::parse(&text), Some(binding), "{text}");
            }
        }
    }

    #[test]
    fn presses_become_bindings() {
        let press = |key, m: Modifiers| Binding::from_press(key, m).unwrap();
        assert_eq!(press(Key::K, Modifiers::CTRL).label(), "Ctrl+K");
        assert_eq!(press(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT), b("Ctrl+Shift+Z"));
        assert_eq!(press(Key::F5, Modifiers::NONE), b("F5"));
        assert!(Binding::from_press(Key::Copy, Modifiers::NONE).is_none());
    }

    #[test]
    fn only_changed_actions_are_written_and_read_back() {
        let mut km = Keymap::defaults();
        assert_eq!(km.render_toml("").unwrap().trim(), "[bindings]");
        km.assign(Action::Split, None, b("Ctrl+Alt+S"), Resolve::Replace);
        km.clear_slot(Action::Delete, 1);
        km.assign(Action::SpeedUp, Some(0), b("Ctrl+Plus"), Resolve::Replace);
        km.set_for_test(Action::Redo, vec![]);
        let text = km.render_toml("").unwrap();
        assert!(text.contains("split = [\"S\", \"Ctrl+K\", \"Ctrl+Alt+S\"]"), "{text}");
        assert!(text.contains("delete = [\"Delete\"]"), "{text}");
        assert!(text.contains("redo = []"), "{text}");
        assert!(!text.contains("undo"), "{text}");
        let back = Keymap::from_toml(&text).unwrap();
        for &a in Action::ALL {
            assert_eq!(back.bindings(a), km.bindings(a), "{}", a.id());
        }
        // Resetting an action drops its line again.
        km.reset(Action::Split);
        assert!(!km.render_toml(&text).unwrap().contains("split"));
    }

    /// Hand-edited files keep their comments, other tables, inline tables and
    /// keys for actions this build doesn't know; only `[bindings]` entries of
    /// known actions are rewritten.
    #[test]
    fn hand_edited_files_survive_a_save() {
        let existing = "# my keys\n[bindings]\n# split on X\nsplit = [\"X\"]\nfuture_action = [\"F9\"]\nundo = [\"Ctrl+Z\"]\n\n[other]\nkeep = 1\n";
        let km = Keymap::from_toml(existing).unwrap();
        assert_eq!(km.bindings(Action::Split), &[b("X")]);
        assert!(km.is_default(Action::Undo));
        let out = km.render_toml(existing).unwrap();
        assert!(out.contains("# my keys") && out.contains("# split on X"), "{out}");
        assert!(out.contains("future_action = [\"F9\"]") && out.contains("keep = 1"), "{out}");
        assert!(out.contains("split = [\"X\"]"), "{out}");
        assert!(!out.contains("undo"), "a default binding is dropped: {out}");
        let inline = "bindings = { split = [\"X\"] }\n";
        let out = Keymap::from_toml(inline).unwrap().render_toml(inline).unwrap();
        assert_eq!(Keymap::from_toml(&out).unwrap().bindings(Action::Split), &[b("X")], "{out}");
        assert!(Keymap::from_toml("bindings = 3").is_err());
    }

    #[test]
    fn replace_and_swap_settle_a_clash() {
        // Replace: Undo's Ctrl+Z moves to Split; Undo is left with nothing.
        let mut km = Keymap::defaults();
        assert_eq!(km.users_of(b("Ctrl+Z"), Action::Split), vec![Action::Undo]);
        km.assign(Action::Split, Some(0), b("Ctrl+Z"), Resolve::Replace);
        assert_eq!(km.bindings(Action::Split), &[b("Ctrl+Z"), b("Ctrl+K")]);
        assert!(km.bindings(Action::Undo).is_empty());
        // Swap: Split's slot 0 was S, so Undo gets S where it had Ctrl+Z.
        let mut km = Keymap::defaults();
        km.assign(Action::Split, Some(0), b("Ctrl+Z"), Resolve::Swap);
        assert_eq!(km.bindings(Action::Split), &[b("Ctrl+Z"), b("Ctrl+K")]);
        assert_eq!(km.bindings(Action::Undo), &[b("S")]);
        assert!(km.conflicts().is_empty());
        // Swap into a new slot has nothing to give: the other action just loses the key.
        let mut km = Keymap::defaults();
        km.assign(Action::SpeedReset, None, b("Ctrl+Z"), Resolve::Swap);
        assert_eq!(km.bindings(Action::SpeedReset), &[b("Ctrl+Z")]);
        assert!(km.bindings(Action::Undo).is_empty());
        // Adding a key the action already has doesn't duplicate it.
        let mut km = Keymap::defaults();
        km.assign(Action::Split, None, b("S"), Resolve::Replace);
        assert_eq!(km.bindings(Action::Split), &[b("S"), b("Ctrl+K")]);
        // A swap never gives the other action a key it already has.
        let mut km = Keymap::defaults();
        km.assign(Action::Redo, Some(0), b("Ctrl+Z"), Resolve::Swap);
        assert_eq!(km.bindings(Action::Redo), &[b("Ctrl+Z"), b("Ctrl+Y")]);
        assert_eq!(km.bindings(Action::Undo), &[b("Ctrl+Shift+Z")]);
    }

    #[test]
    fn reset_restores_defaults() {
        let mut km = Keymap::defaults();
        assert!(km.all_default());
        km.assign(Action::Split, Some(0), b("F9"), Resolve::Replace);
        km.clear_slot(Action::Delete, 0);
        assert!(!km.is_default(Action::Split) && !km.all_default());
        km.reset(Action::Split);
        assert!(km.is_default(Action::Split) && !km.is_default(Action::Delete));
        km.reset_all();
        assert!(km.all_default());
    }

    /// keymap.toml keeps the preset and only the overrides on top of it;
    /// files from before presets (no `preset` key) are Void's.
    #[test]
    fn presets_and_overrides_round_trip_through_keymap_toml() {
        let mut km = Keymap::for_preset(Preset::Shotcut);
        assert_eq!(km.render_toml("").unwrap().trim(), "preset = \"shotcut\"\n\n[bindings]");
        // An override that takes a preset key (X ripple-deletes in Shotcut).
        km.assign(Action::AddMarker, None, b("X"), Resolve::Replace);
        let text = km.render_toml("# mine\n").unwrap();
        assert!(text.contains("# mine") && text.contains("preset = \"shotcut\""), "{text}");
        assert!(text.contains("add_marker = [\"M\", \"X\"]"), "{text}");
        assert!(text.contains("ripple_delete = [\"Shift+Delete\", \"Shift+Backspace\"]"), "{text}");
        assert!(!text.contains("split"), "preset keys are not written: {text}");
        let back = Keymap::from_toml(&text).unwrap();
        assert_eq!(back.preset(), Preset::Shotcut);
        for &a in Action::ALL {
            assert_eq!(back.bindings(a), km.bindings(a), "{}", a.id());
        }
        assert!(back.conflicts().is_empty());
        // Old files and unknown presets read as Void's.
        assert_eq!(Keymap::from_toml("[bindings]\nsplit = [\"X\"]").unwrap().preset(), Preset::Void);
        assert_eq!(Keymap::from_toml("preset = \"vegas\"").unwrap().preset(), Preset::Void);
        // Reset goes back to the preset, not to Void.
        km.reset_all();
        assert_eq!(km.preset(), Preset::Shotcut);
        assert_eq!(km.bindings(Action::RippleDelete)[0], b("X"));
        // Keeping a custom binding across a switch takes its key from the new preset's user.
        let mut km = Keymap::defaults();
        km.assign(Action::AddZoom, Some(0), b("Ctrl+K"), Resolve::Replace);
        km.set_preset(Preset::Premiere, true);
        assert_eq!(km.bindings(Action::AddZoom), &[b("Ctrl+K")]);
        // Taking Ctrl+K had left split with only S: that edit is custom too and is kept.
        assert_eq!(km.bindings(Action::Split), &[b("S")]);
        assert!(km.bindings(Action::ToggleSnap).is_empty(), "Premiere's S went to the kept split");
        assert!(km.conflicts().is_empty());
    }
}

//! Built-in keyboard presets: Void Editor's own shortcuts, or another
//! editor's well-known defaults mapped onto Void's actions.
//!
//! A preset is Void's defaults with the other editor's keys laid over them
//! ([`Preset::overrides`]). An action the other editor has no default key
//! for keeps its Void key, unless that key now belongs to one of the
//! preset's actions; then it loses it (the preset wins), so no preset ever
//! binds one combination twice (tested). Only shortcuts that are the other
//! editor's real defaults are listed; everything uncertain stays at the
//! Void default and is listed in `docs/keymap-presets.md`.
//!
//! Mac editors (Final Cut Pro) are mapped with Cmd as Ctrl, the way the rest
//! of Void reads Cmd. Void has no reverse playback, so J (shuttle back)
//! steps back a second at a time while held; K pauses, L plays.

use crate::keymap::Action;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Preset {
    #[default]
    Void,
    Premiere,
    Resolve,
    Kdenlive,
    Shotcut,
    CapCut,
    FinalCut,
}

impl Preset {
    pub const ALL: [Preset; 7] = [
        Preset::Void,
        Preset::Premiere,
        Preset::Resolve,
        Preset::Kdenlive,
        Preset::Shotcut,
        Preset::CapCut,
        Preset::FinalCut,
    ];

    /// The id stored in keymap.toml (`preset = "premiere"`).
    pub fn id(self) -> &'static str {
        match self {
            Preset::Void => "void",
            Preset::Premiere => "premiere",
            Preset::Resolve => "resolve",
            Preset::Kdenlive => "kdenlive",
            Preset::Shotcut => "shotcut",
            Preset::CapCut => "capcut",
            Preset::FinalCut => "final_cut",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Preset::Void => "Void Editor (default)",
            Preset::Premiere => "Adobe Premiere Pro",
            Preset::Resolve => "DaVinci Resolve",
            Preset::Kdenlive => "Kdenlive",
            Preset::Shotcut => "Shotcut",
            Preset::CapCut => "CapCut",
            Preset::FinalCut => "Final Cut Pro style",
        }
    }

    /// One line for the welcome dialog.
    pub fn blurb(self) -> &'static str {
        match self {
            Preset::Void => "S splits, Shift+Delete ripple deletes, Z zooms, J shakes",
            Preset::Premiere => "J K L, Ctrl+K add edit, Q / W ripple trims, S snapping",
            Preset::Resolve => "J K L, Ctrl+B razor, Shift+Z fit, Shift+R freeze frame",
            Preset::Kdenlive => "J K L, Shift+R cut clip, Ctrl+Enter render",
            Preset::Shotcut => "J K L, S split, X ripple delete, Z lift, Ctrl+E export",
            Preset::CapCut => "Ctrl+B split, Q / W trim to playhead, Ctrl+E export",
            Preset::FinalCut => "J K L, Ctrl+B blade (Cmd as Ctrl), Delete ripples, Alt+[ / ] trim",
        }
    }

    /// The other editor's keys for Void's actions: each listed action gets
    /// exactly these bindings in the preset.
    pub fn overrides(self) -> &'static [(Action, &'static [&'static str])] {
        use Action::*;
        match self {
            Preset::Void => &[],
            Preset::Premiere => &[
                (StepBackSecond, &["Shift+Left", "J"]),
                (Pause, &["K"]),
                (Play, &["L"]),
                (Split, &["Ctrl+K"]),
                (Deselect, &["Ctrl+Shift+A", "Escape"]),
                (ClearMarks, &["Ctrl+Shift+X"]),
                (NextMarker, &["Shift+M"]),
                (PrevMarker, &["Ctrl+Shift+M"]),
                (ToggleSnap, &["S"]),
                (NewProject, &["Ctrl+Alt+N"]),
            ],
            Preset::Resolve => &[
                (StepBackSecond, &["Shift+Left", "J"]),
                (Pause, &["K"]),
                (Play, &["L"]),
                (Split, &["Ctrl+B"]),
                (Deselect, &["Ctrl+Shift+A", "Escape"]),
                (NextMarker, &["Shift+Down"]),
                (PrevMarker, &["Shift+Up"]),
                (ZoomIn, &["Ctrl+Equals", "Ctrl+Plus"]),
                (ZoomOut, &["Ctrl+Minus"]),
                (ZoomFit, &["Shift+Z"]),
                (AddTransition, &["Ctrl+T"]),
                (FreezeFrame, &["Shift+R"]),
            ],
            Preset::Kdenlive => &[
                (StepBackSecond, &["Shift+Left", "J"]),
                (Pause, &["K"]),
                (Play, &["L"]),
                (Split, &["Shift+R"]),
                (ZoomIn, &["Ctrl+Equals", "Ctrl+Plus"]),
                (ZoomOut, &["Ctrl+Minus"]),
                (Export, &["Ctrl+Enter"]),
            ],
            Preset::Shotcut => &[
                (StepBackSecond, &["Shift+Left", "J"]),
                (Pause, &["K"]),
                (Play, &["L"]),
                (Split, &["S"]),
                (RippleDelete, &["X", "Shift+Delete", "Shift+Backspace"]),
                (Delete, &["Z", "Delete", "Backspace"]),
                (ZoomIn, &["Ctrl+Equals", "Ctrl+Plus"]),
                (ZoomOut, &["Ctrl+Minus"]),
                (ZoomFit, &["Ctrl+0"]),
                (ToggleSnap, &["Ctrl+P"]),
                (Export, &["Ctrl+E"]),
            ],
            Preset::CapCut => &[
                (Split, &["Ctrl+B"]),
                (ZoomIn, &["Ctrl+Equals", "Ctrl+Plus"]),
                (ZoomOut, &["Ctrl+Minus"]),
                (Export, &["Ctrl+E"]),
            ],
            Preset::FinalCut => &[
                (StepBackSecond, &["Shift+Left", "J"]),
                (Pause, &["K"]),
                (Play, &["L"]),
                (Split, &["Ctrl+B"]),
                (RippleDelete, &["Delete", "Backspace"]),
                (Delete, &["Shift+Delete", "Shift+Backspace"]),
                (RippleTrimStart, &["Alt+OpenBracket"]),
                (RippleTrimEnd, &["Alt+CloseBracket"]),
                (Deselect, &["Ctrl+Shift+A", "Escape"]),
                (ZoomIn, &["Ctrl+Equals", "Ctrl+Plus"]),
                (ZoomOut, &["Ctrl+Minus"]),
                (ZoomFit, &["Shift+Z"]),
                (AddTransition, &["Ctrl+T"]),
                (FreezeFrame, &["Alt+F"]),
                (Export, &["Ctrl+E"]),
            ],
        }
    }
}

/// Whether to show the welcome dialog: only on a first run, i.e. there is
/// no keymap.toml (existing users with their own keys are never asked) and
/// no choice stored in settings.toml.
pub fn should_ask(keymap_file_exists: bool, choice_stored: bool) -> bool {
    !keymap_file_exists && !choice_stored
}

/// The welcome dialog's state: which preset is highlighted.
#[derive(Clone, Debug, Default)]
pub struct Welcome {
    pub open: bool,
    pub pick: Preset,
}

/// "Which shortcuts do you want?": a modal listing the presets. Continue
/// applies the pick (any custom bindings are kept on top as overrides) and
/// remembers that the question was answered; closing it keeps the current
/// keys and also counts as an answer.
pub fn welcome(app: &mut crate::app::EditorApp, ctx: &egui::Context) {
    if !app.welcome.open {
        return;
    }
    let theme = app.theme.clone();
    let r = &theme.roles;
    let mut done = None;
    let modal = crate::widgets::modal(ctx, egui::Id::unique("keymap-welcome")).show(ctx, |ui| {
        crate::widgets::dialog_spacing(ui);
        ui.set_width(440.0);
        crate::widgets::dialog_title(ui, &theme, "Which shortcuts do you want?");
        ui.label(
            egui::RichText::new(
                "Pick the editor your hands already know. You can switch at any time in the shortcuts window (F1) or Help > Keyboard presets.",
            )
            .size(crate::style::TEXT_SMALL)
            .color(r.text_hint),
        );
        ui.add_space(crate::style::S6);
        for p in Preset::ALL {
            let on = app.welcome.pick == p;
            ui.horizontal(|ui| {
                if ui.radio(on, egui::RichText::new(p.name()).color(r.text)).clicked() {
                    app.welcome.pick = p;
                }
            });
            ui.indent(p.id(), |ui| {
                ui.label(egui::RichText::new(p.blurb()).size(crate::style::TEXT_SMALL).color(r.text_hint));
            });
        }
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            if crate::widgets::primary_button(ui, &theme, "Continue").clicked()
                || ui.input(|i| i.key_pressed(egui::Key::Enter))
            {
                done = Some(true);
            }
        });
    });
    if modal.should_close() && done.is_none() {
        done = Some(false);
    }
    if let Some(apply) = done {
        app.welcome.open = false;
        app.settings.keymap_choice_stored = true;
        app.settings.save();
        if apply && app.welcome.pick != app.keymap.preset() {
            app.keymap.set_preset(app.welcome.pick, true);
            app.shortcuts.save(&app.keymap);
        }
        let name = app.keymap.preset().name();
        app.status = Some(format!("Keyboard shortcuts: {name} (F1 lists them)"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::{Binding, Keymap};

    #[test]
    fn ids_round_trip() {
        for p in Preset::ALL {
            assert_eq!(Preset::from_id(p.id()), Some(p));
        }
        assert_eq!(Preset::from_id("nope"), None);
    }

    #[test]
    fn every_preset_key_parses_and_no_preset_binds_a_combination_twice() {
        for p in Preset::ALL {
            for (a, keys) in p.overrides() {
                assert!(!keys.is_empty(), "{p:?} {a:?}");
                for k in *keys {
                    assert!(Binding::parse(k).is_some(), "{p:?}: {k}");
                }
            }
            let km = Keymap::for_preset(p);
            assert!(km.conflicts().is_empty(), "{p:?}: {:?}", km.conflicts());
            // The preset's own keys are all there, exactly.
            for (a, keys) in p.overrides() {
                let want: Vec<Binding> = keys.iter().map(|k| Binding::parse(k).unwrap()).collect();
                assert_eq!(km.bindings(*a), want.as_slice(), "{p:?} {a:?}");
            }
            assert!(km.all_default(), "a fresh preset has no custom bindings");
        }
    }

    #[test]
    fn actions_without_an_equivalent_keep_their_void_key_unless_the_preset_uses_it() {
        let b = |s| Binding::parse(s).unwrap();
        let premiere = Keymap::for_preset(Preset::Premiere);
        // Premiere's S is snapping, so Void's split-on-S goes; Ctrl+K stays.
        assert_eq!(premiere.bindings(Action::Split), &[b("Ctrl+K")]);
        assert_eq!(premiere.bindings(Action::ToggleSnap), &[b("S")]);
        // Ctrl+Shift+X is "clear in and out" there: remove silence loses it.
        assert!(premiere.bindings(Action::RemoveSilence).is_empty());
        // J is shuttle back, so the shake block loses J.
        assert!(premiere.bindings(Action::AddShake).is_empty());
        // Untouched actions keep their Void keys.
        assert_eq!(premiere.bindings(Action::AddZoom), &[b("Z")]);
        assert_eq!(premiere.bindings(Action::Undo), &[b("Ctrl+Z")]);
        let shotcut = Keymap::for_preset(Preset::Shotcut);
        assert_eq!(shotcut.bindings(Action::RippleDelete)[0], b("X"));
        assert!(shotcut.bindings(Action::AddZoom).is_empty(), "Z lifts in Shotcut");
        let void = Keymap::for_preset(Preset::Void);
        assert_eq!(void.bindings(Action::AddShake), &[b("J")]);
        assert!(void.bindings(Action::Play).is_empty() && void.bindings(Action::Pause).is_empty());
    }

    #[test]
    fn first_run_asks_only_without_a_keymap_and_without_a_stored_choice() {
        assert!(should_ask(false, false));
        assert!(!should_ask(true, false), "existing users keep their keymap.toml");
        assert!(!should_ask(false, true), "asked once");
        assert!(!should_ask(true, true));
    }
}

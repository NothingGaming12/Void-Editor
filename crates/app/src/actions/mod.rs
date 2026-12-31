//! Keyboard and menu actions: [`run`] routes each [`Action`] to the handler
//! of its area (one module each). The handlers hold the logic that used to
//! be one long match in `app.rs`; the editing helpers they call live next to
//! them as `impl EditorApp` blocks.

mod edit;
mod effects;
mod file;
mod playback;
mod speed;
mod tools;
mod view;

pub(crate) use speed::NO_ROOM_TO_TURN;
pub use speed::set_speed_with_ramps;

use crate::app::EditorApp;
use crate::keymap::Action;

/// Run an action: the Delete preference and an open camera take or
/// countdown come first, then the action goes to its area's handler.
pub fn run(app: &mut EditorApp, action: Action, ctx: &egui::Context) {
    // Preferences > Editing: Delete may close gaps (then Shift+Delete leaves them).
    let action = match action {
        Action::Delete if app.settings.delete_ripples && !app.selection.is_empty() => Action::RippleDelete,
        Action::RippleDelete if app.settings.delete_ripples => Action::Delete,
        a => a,
    };
    // While a camera take records, the record key, Space and Esc stop it
    // and every other action waits.
    if app.tools.camera.is_some() {
        if matches!(action, Action::RecordCamera | Action::PlayPause | Action::Deselect) {
            crate::camera_ui::stop(app, true);
        }
        return;
    }
    // A countdown: Esc, Space or either record action cancels it; every
    // other action waits.
    if app.tools.countdown.is_some() {
        if matches!(action, Action::RecordCamera | Action::RecordCameraCountdown | Action::PlayPause | Action::Deselect)
        {
            crate::camera_ui::cancel_countdown(app);
        }
        return;
    }
    use Action as A;
    match action {
        A::PlayPause
        | A::Play
        | A::Pause
        | A::StepBack
        | A::StepForward
        | A::StepBackSecond
        | A::StepForwardSecond
        | A::GoStart
        | A::GoEnd
        | A::PrevEdit
        | A::NextEdit
        | A::NextMarker
        | A::PrevMarker => playback::run(app, action),
        A::Split
        | A::RippleTrimStart
        | A::RippleTrimEnd
        | A::Delete
        | A::RippleDelete
        | A::CopyClips
        | A::PasteClips
        | A::DuplicateClips
        | A::Undo
        | A::Redo
        | A::SelectAll
        | A::Deselect
        | A::AddMarker
        | A::MarkIn
        | A::MarkOut
        | A::ClearMarks => edit::run(app, action),
        A::AddText
        | A::AddShape
        | A::AddZoom
        | A::AddBlur
        | A::AddShake
        | A::AddTransition
        | A::ToggleChromaKey
        | A::CopyColor
        | A::PasteColor
        | A::CopyEffects
        | A::PasteEffects
        | A::ToggleColorBypass
        | A::ToggleZoomEditView
        | A::RecordCamera
        | A::RecordCameraCountdown => effects::run(app, action),
        A::SpeedUp
        | A::SpeedDown
        | A::SpeedReset
        | A::ToggleKeepPitch
        | A::ToggleReverse
        | A::ToggleReverseAlone
        | A::SpeedRamp
        | A::RemoveRamp
        | A::FreezeFrame => speed::run(app, action),
        A::Import
        | A::NewProject
        | A::CloseProject
        | A::SaveTemplate
        | A::Templates
        | A::VersionHistory
        | A::OpenProject
        | A::Save
        | A::SaveAs
        | A::Export
        | A::SaveFrame => file::run(app, action, ctx),
        A::TextToSpeech
        | A::GenerateCaptions
        | A::RemoveCaptions
        | A::RemoveSilence
        | A::AddBleep
        | A::BleepSelection => tools::run(app, action),
        A::ToggleHistory
        | A::ToggleQueue
        | A::ToggleProxies
        | A::ToggleAudioScrub
        | A::ToggleSnap
        | A::ToggleGuides
        | A::ZoomIn
        | A::ZoomOut
        | A::ZoomFit
        | A::TracksTaller
        | A::TracksShorter
        | A::TracksNormal
        | A::CheatSheet
        | A::Preferences
        | A::ToggleStats
        | A::ResetStats
        | A::ReloadTheme
        | A::WelcomeTour
        | A::ReportBug
        | A::KeymapPresets => view::run(app, action, ctx),
    }
}

impl EditorApp {
    /// Run an action (see [`run`]).
    pub fn run(&mut self, action: Action, ctx: &egui::Context) {
        run(self, action, ctx);
    }

    pub(crate) fn handle_keys(&mut self, ctx: &egui::Context) {
        // The shortcuts window is waiting for a key to bind: nothing else may react to it.
        if ctx.egui_wants_keyboard_input() || self.windows.shortcuts.capturing() {
            return;
        }
        let actions = ctx.input(|i| self.keymap.triggered(i));
        for a in actions {
            self.run(a, ctx);
        }
    }
}

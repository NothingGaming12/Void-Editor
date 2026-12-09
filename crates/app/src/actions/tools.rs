//! Audio and caption tools: text to speech, auto captions, silence removal and bleeps.

use crate::app::EditorApp;
use crate::keymap::Action;

/// Run one of this area's actions; [`super::run`] routes only those here,
/// so every other action is ignored.
pub(super) fn run(app: &mut EditorApp, action: Action) {
    match action {
        Action::TextToSpeech => app.windows.tts.open(),
        Action::GenerateCaptions => app.open_captions(),
        Action::RemoveCaptions => app.remove_captions(),
        Action::RemoveSilence => app.open_silence(),
        Action::AddBleep => app.windows.bleep.open(),
        Action::BleepSelection => app.bleep_selection(),
        _ => {}
    }
}

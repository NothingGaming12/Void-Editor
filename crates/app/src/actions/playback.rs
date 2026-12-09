//! Transport and navigation: play/pause, frame and second steps, jumps to edits and markers.

use crate::app::EditorApp;
use crate::keymap::Action;
use void_core::Time;

/// Run one of this area's actions; [`super::run`] routes only those here,
/// so every other action is ignored.
pub(super) fn run(app: &mut EditorApp, action: Action) {
    let fps = app.player.frame_rate();
    let second = (fps.num / fps.den).max(1);
    let at = app.player.position();
    match action {
        Action::PlayPause => app.player.toggle(),
        Action::Play => {
            if !app.player.is_playing() {
                app.player.toggle();
            }
        }
        Action::Pause => {
            if app.player.is_playing() {
                app.player.toggle();
            }
        }
        Action::StepBack => app.player.step(-1),
        Action::StepForward => app.player.step(1),
        Action::StepBackSecond => app.player.step(-second),
        Action::StepForwardSecond => app.player.step(second),
        Action::GoStart => app.player.seek(Time::ZERO),
        Action::GoEnd => app.player.seek(app.player.duration()),
        Action::PrevEdit => {
            if let Some(&t) = app.project.edit_points().iter().rev().find(|&&t| t < at) {
                app.player.pause();
                app.player.seek(t);
            }
        }
        Action::NextEdit => {
            if let Some(&t) = app.project.edit_points().iter().find(|&&t| t > at) {
                app.player.pause();
                app.player.seek(t);
            }
        }
        Action::NextMarker => crate::markers_ui::jump(app, true),
        Action::PrevMarker => crate::markers_ui::jump(app, false),
        _ => {}
    }
}

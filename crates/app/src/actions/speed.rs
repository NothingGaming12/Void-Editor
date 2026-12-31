//! Speed and time: speed steps, keep pitch, reverse, speed ramps and freeze frames.

use crate::app::EditorApp;
use crate::keymap::Action;
use void_core::{ClipId, Project};

/// Run one of this area's actions; [`super::run`] routes only those here,
/// so every other action is ignored.
pub(super) fn run(app: &mut EditorApp, action: Action) {
    match action {
        Action::SpeedUp | Action::SpeedDown | Action::SpeedReset => {
            let ids = app.speed_targets();
            // A ramp steps its base speed (the speed outside the ramp).
            let Some(current) = ids
                .iter()
                .find_map(|id| app.project.clip(*id))
                .map(|(_, c)| c.ramp.and_then(|r| app.project.ramp(r)).map_or(c.speed, |r| r.base))
            else {
                return;
            };
            let speed = match action {
                Action::SpeedUp => current.step(true),
                Action::SpeedDown => current.step(false),
                _ => void_core::Speed::NORMAL,
            };
            app.set_speed(&ids, speed);
        }
        Action::ToggleKeepPitch => {
            let ids = app.speed_targets();
            let Some(keep) = ids.iter().find_map(|id| app.project.clip(*id)).map(|(_, c)| !c.keep_pitch) else {
                return;
            };
            app.edit("Keep pitch", |p| p.set_keep_pitch(&ids, keep));
            app.status = Some(format!("Keep pitch {}", if keep { "on" } else { "off (pitch follows speed)" }));
        }
        Action::ToggleReverse | Action::ToggleReverseAlone => {
            let alone = action == Action::ToggleReverseAlone;
            // With links the picture and its audio turn together; alone,
            // only the selected clips (else the video clip under the playhead).
            let ids = if alone && app.selection.is_empty() {
                app.project.top_video_at(app.player.picture_time()).map(|h| vec![h.clip.id]).unwrap_or_default()
            } else {
                app.speed_targets()
            };
            app.toggle_reverse(&ids, alone);
        }
        Action::FreezeFrame => crate::frames::open_freeze(app),
        Action::SpeedRamp => crate::ramp_ui::open(app),
        Action::RemoveRamp => {
            let at = app.player.picture_time();
            let ramp = crate::ramp_ui::target(&app.project, &app.selection, at)
                .and_then(|id| app.project.ramp_of(id))
                .map(|r| r.id);
            match ramp {
                Some(id) => crate::ramp_ui::remove(app, id),
                None => app.status = Some("No speed ramp on the selected clip".into()),
            }
        }
        _ => {}
    }
}

/// Why reversing linked clips changed nothing (see `Project::set_reverse`).
pub(crate) const NO_ROOM_TO_TURN: &str = "Can't reverse: another clip lies between the linked parts of this one";

impl EditorApp {
    /// Whether any of `ids` is one that reversing should have turned.
    pub(crate) fn can_turn(&self, ids: &[ClipId], rev: bool) -> bool {
        let p = &self.project;
        ids.iter().filter_map(|&id| p.clip(id)).any(|(_, c)| c.ramp.is_none() && c.reverse != rev && !p.is_still(c))
    }

    /// Reverse `ids` on or off as one undo step, from the first one's state:
    /// with their linked clips, or (`alone`) just them.
    pub fn toggle_reverse(&mut self, ids: &[ClipId], alone: bool) {
        let Some(rev) = ids.iter().find_map(|id| self.project.clip(*id)).map(|(_, c)| !c.reverse) else { return };
        let before = self.project.clone();
        self.edit("Reverse", |p| if alone { p.set_reverse_only(ids, rev) } else { p.set_reverse(ids, rev) });
        if self.project != before {
            self.status = Some(if rev { "Reversed".into() } else { "Reverse off".to_string() });
        } else if !alone && self.can_turn(ids, rev) {
            self.status = Some(NO_ROOM_TO_TURN.into());
        }
    }

    /// Clips a speed change applies to: the selection, or else the topmost
    /// video clip under the playhead (with its links).
    pub(crate) fn speed_targets(&self) -> Vec<ClipId> {
        if !self.selection.is_empty() {
            return self.selection.iter().copied().collect();
        }
        let at = self.player.picture_time();
        self.project.top_video_at(at).map(|h| self.project.with_links(&[h.clip.id])).unwrap_or_default()
    }

    /// Set the speed of `ids` (and their links) as one undo step, saying so
    /// in the status line, or why it couldn't.
    pub fn set_speed(&mut self, ids: &[ClipId], speed: void_core::Speed) {
        let mut p = self.project.clone();
        if set_speed_with_ramps(&mut p, ids, speed) {
            self.edit("Speed", |q| {
                *q = p;
                true
            });
            self.status = Some(format!("Speed {}", speed.label()));
        } else if ids.iter().any(|id| self.project.clip(*id).is_some_and(|(_, c)| c.speed != speed)) {
            self.status = Some(format!("Speed {}: no room, it would overlap another clip", speed.label()));
        }
    }
}

/// Set the speed of `ids` (and their links): ordinary clips change speed, the
/// pieces of a speed ramp change the ramp's base speed (the ramp is generated
/// again around it). Returns whether anything changed.
pub fn set_speed_with_ramps(p: &mut Project, ids: &[ClipId], speed: void_core::Speed) -> bool {
    let ramps: std::collections::BTreeSet<void_core::RampId> =
        ids.iter().filter_map(|&id| p.clip(id)?.1.ramp).collect();
    let plain: Vec<ClipId> =
        ids.iter().copied().filter(|&id| p.clip(id).is_some_and(|(_, c)| c.ramp.is_none())).collect();
    let mut changed = false;
    for r in ramps {
        changed |= p.set_ramp_base(r, speed).is_ok();
    }
    if !plain.is_empty() {
        changed |= p.set_speed(&plain, speed);
    }
    changed
}

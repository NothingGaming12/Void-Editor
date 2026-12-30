//! Undo/redo: labelled snapshots of the whole project.
//!
//! A snapshot is a `Project` clone, which is cheap: each track's clips, the
//! sources and every block lane are [`void_core::Shared`] (copy on write), so
//! a clone bumps a few reference counts and the snapshots, the working copy
//! and the engine's copy share every collection an edit did not write. An
//! edit copies only the lists it changes (one track's clips, the zoom
//! lane, ...), and undo/redo/jump move snapshots around without copying
//! (refactor R10, audit bug 18). Comparing a snapshot with the project (a
//! gesture that changed nothing leaves no step) skips shared lists.

use void_core::Project;

const LIMIT: usize = 500;

#[derive(Default)]
pub struct History {
    undo: Vec<(String, Project)>,
    redo: Vec<(String, Project)>,
    /// An open continuous gesture (a field being typed in, a slider being
    /// dragged): its label and the project before it. It becomes one undo
    /// step when it ends, or as soon as anything else touches the history
    /// (audit bug 7: a gesture left open used to merge with the next one or
    /// restore a snapshot from before an undo).
    live: Option<(String, Project)>,
    /// The end of the ids used by any state undo has left.
    ids_end: u64,
}

impl History {
    /// Call before an edit that may add something to `project`: undo brings
    /// back exactly what was, but its next ids were given away since.
    pub fn skip_used_ids(&self, project: &mut Project) {
        project.skip_ids_below(self.ids_end);
    }

    /// Record `before` as the state prior to the edit `label`. An open
    /// gesture is closed first, as its own step (it ended at `before`).
    pub fn push(&mut self, label: impl Into<String>, before: Project) {
        self.close_live(&before);
        self.push_step(label.into(), before);
    }

    fn push_step(&mut self, label: String, before: Project) {
        self.undo.push((label, before));
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// One step of the continuous gesture `label`: `before` is the project
    /// before this step, `current` after it. The first step opens the
    /// gesture; `done` closes it as one undo step. A step of a *different*
    /// gesture first closes the open one (which ended at `before`).
    pub fn live(&mut self, label: &str, before: Project, current: &Project, done: bool) {
        if self.live.as_ref().is_some_and(|(l, _)| l != label) {
            self.close_live(&before);
        }
        if self.live.is_none() {
            self.live = Some((label.to_string(), before));
        }
        if done {
            self.close_live(current);
        }
    }

    /// End the open gesture if it is `label` (a no-op otherwise).
    pub fn finish_live(&mut self, label: &str, current: &Project) {
        if self.live.as_ref().is_some_and(|(l, _)| l == label) {
            self.close_live(current);
        }
    }

    /// End any open gesture as its own undo step (none if it changed
    /// nothing). `current` is the project now. Returns whether a step was
    /// added.
    pub fn close_live(&mut self, current: &Project) -> bool {
        match self.live.take() {
            Some((label, before)) if before != *current => {
                self.push_step(label, before);
                true
            }
            _ => false,
        }
    }

    /// Whether a continuous gesture is open.
    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }

    /// Step back: returns the edit's label and the project to restore. An
    /// open gesture is closed first, so this undoes exactly that gesture.
    pub fn undo(&mut self, current: &Project) -> Option<(String, Project)> {
        self.close_live(current);
        let (label, before) = self.undo.pop()?;
        self.ids_end = self.ids_end.max(current.ids_end());
        self.redo.push((label.clone(), current.clone()));
        Some((label, before))
    }

    /// Step forward. An open gesture that changed the project is a new edit,
    /// which (like any edit) drops what redo would bring back.
    pub fn redo(&mut self, current: &Project) -> Option<(String, Project)> {
        self.close_live(current);
        let (label, after) = self.redo.pop()?;
        self.undo.push((label.clone(), current.clone()));
        Some((label, after))
    }

    /// Where the project is now in [`Self::steps`]: 0 is the earliest state kept,
    /// `len()` the newest.
    pub fn position(&self) -> usize {
        self.undo.len()
    }

    /// Edits in order, oldest first: the undo stack, then the redo stack
    /// (what redo would bring back, nearest first). Entry *i* is the edit that
    /// leads from state *i* to state *i + 1*; the project is at state
    /// [`Self::position`].
    pub fn steps(&self) -> Vec<&str> {
        self.undo.iter().map(|(l, _)| l.as_str()).chain(self.redo.iter().rev().map(|(l, _)| l.as_str())).collect()
    }

    /// Go to state `target` (0…`steps().len()`) by undoing or redoing step by
    /// step, so every state in between stays reachable. Returns the project
    /// there and the label of the edit last undone or redone, or `None` when
    /// already there or out of range.
    pub fn jump(&mut self, target: usize, current: &Project) -> Option<(String, Project)> {
        // A gesture still open is closed first. If it changed anything it is
        // a new step at the end, which drops the redo states: a target among
        // them no longer exists and nothing happens.
        if self.close_live(current) && target >= self.undo.len() {
            return None;
        }
        if target > self.undo.len() + self.redo.len() || target == self.undo.len() {
            return None;
        }
        let mut project = current.clone();
        let mut label = String::new();
        while self.undo.len() > target {
            (label, project) = self.undo(&project)?;
        }
        while self.undo.len() < target {
            (label, project) = self.redo(&project)?;
        }
        Some((label, project))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_round_trip() {
        let mut h = History::default();
        let a = Project::default();
        let mut b = a.clone();
        b.add_track(void_core::TrackKind::Video);
        h.push("add track", a.clone());
        let (label, restored) = h.undo(&b).unwrap();
        assert_eq!(label, "add track");
        assert_eq!(restored.tracks.len(), a.tracks.len());
        let (_, again) = h.redo(&restored).unwrap();
        assert_eq!(again.tracks.len(), b.tracks.len());
        assert!(h.redo(&again).is_none());
    }

    /// A project with `n` extra video tracks, to tell states apart.
    fn with_tracks(n: usize) -> Project {
        let mut p = Project::default();
        for _ in 0..n {
            p.add_track(void_core::TrackKind::Video);
        }
        p
    }

    fn history_of_three() -> (History, Project) {
        let mut h = History::default();
        for (i, label) in ["one", "two", "three"].into_iter().enumerate() {
            h.push(label, with_tracks(i));
        }
        (h, with_tracks(3))
    }

    #[test]
    fn steps_list_undo_then_redo_with_the_current_position() {
        let (mut h, now) = history_of_three();
        assert_eq!(h.steps(), ["one", "two", "three"]);
        assert_eq!(h.position(), 3);
        let (_, p) = h.undo(&now).unwrap();
        assert_eq!((h.steps(), h.position()), (vec!["one", "two", "three"], 2));
        h.undo(&p).unwrap();
        assert_eq!((h.steps(), h.position()), (vec!["one", "two", "three"], 1));
    }

    /// Thumbnails, waveforms, proxies and decoders are kept by source id.
    #[test]
    fn media_imported_after_an_undo_gets_an_id_of_its_own() {
        let media = |name: &str| void_core::Source {
            id: 0,
            path: name.into(),
            name: name.into(),
            duration: void_core::Time::from_seconds(1.0),
            video: None,
            audio: vec![],
            fingerprint: None,
        };
        let mut h = History::default();
        let mut p = Project::default();
        h.push("Import media", p.clone());
        let first = p.add_source(media("a.mp4"));
        let (_, mut p) = h.undo(&p).unwrap();
        assert_eq!(p, Project::default(), "undo restores exactly");
        h.push("Import media", p.clone());
        h.skip_used_ids(&mut p);
        let second = p.add_source(media("b.mp4"));
        assert_ne!(first, second);
        // Jumping back and forth keeps it that way.
        let (_, mut p) = h.jump(0, &p).unwrap();
        h.skip_used_ids(&mut p);
        assert!(p.add_source(media("c.mp4")) > second);
    }

    #[test]
    fn jump_goes_to_any_state_and_back() {
        let (mut h, now) = history_of_three();
        let tracks = |p: &Project| p.tracks.len();
        let base = tracks(&Project::default());
        // Back to before the first edit, then forward to the newest.
        let (label, p0) = h.jump(0, &now).unwrap();
        assert_eq!((label.as_str(), tracks(&p0), h.position()), ("one", base, 0));
        let (label, p2) = h.jump(2, &p0).unwrap();
        assert_eq!((label.as_str(), tracks(&p2), h.position()), ("two", base + 2, 2));
        let (_, p3) = h.jump(3, &p2).unwrap();
        assert_eq!((tracks(&p3), h.position()), (base + 3, 3));
        assert_eq!(h.steps(), ["one", "two", "three"], "nothing is lost by jumping");
        // Already there, or out of range: nothing happens.
        assert!(h.jump(3, &p3).is_none() && h.jump(9, &p3).is_none());
    }

    #[test]
    fn a_new_edit_after_a_jump_drops_the_states_ahead() {
        let (mut h, now) = history_of_three();
        let (_, p1) = h.jump(1, &now).unwrap();
        h.push("other", p1);
        assert_eq!(h.steps(), ["one", "other"]);
        assert_eq!(h.position(), 2);
    }

    // ---- Audit bug 7: open gestures ------------------------------------

    /// The project after `n` edits in the tests below (n extra tracks).
    fn st(n: usize) -> Project {
        with_tracks(n)
    }

    #[test]
    fn a_gesture_is_one_step_when_it_closes() {
        let mut h = History::default();
        h.live("Speed", st(0), &st(1), false);
        h.live("Speed", st(1), &st(2), false);
        assert!(h.is_live() && h.steps().is_empty());
        h.live("Speed", st(2), &st(3), true);
        assert!(!h.is_live());
        assert_eq!(h.steps(), ["Speed"]);
        assert_eq!(h.undo(&st(3)).unwrap().1, st(0));
    }

    #[test]
    fn an_edit_while_a_field_is_open_closes_the_field_first() {
        // The field's widget vanished while focused: no "done" ever came.
        let mut h = History::default();
        h.live("Volume", st(0), &st(1), false);
        // A timeline edit from state 1 to 2.
        h.push("Move clip", st(1));
        assert!(!h.is_live());
        assert_eq!(h.steps(), ["Volume", "Move clip"], "two steps, not merged");
        let (l, p) = h.undo(&st(2)).unwrap();
        assert_eq!((l.as_str(), p.clone()), ("Move clip", st(1)));
        let (l, p) = h.undo(&p).unwrap();
        assert_eq!((l.as_str(), p), ("Volume", st(0)));
    }

    #[test]
    fn undo_with_a_field_open_undoes_that_field_and_redo_brings_it_back() {
        let mut h = History::default();
        h.push("Add clip", st(0));
        h.live("Opacity", st(1), &st(2), false);
        let (l, p) = h.undo(&st(2)).unwrap();
        assert_eq!((l.as_str(), p.clone()), ("Opacity", st(1)));
        assert!(!h.is_live());
        // A later gesture must not close with the stale "before" from
        // before the undo (the old bug restored state 1's predecessor).
        h.live("Opacity", st(1), &st(5), true);
        assert_eq!(h.steps(), ["Add clip", "Opacity"]);
        assert_eq!(h.undo(&st(5)).unwrap().1, st(1));
        // Redo after a plain undo works as before.
        let (_, back) = h.redo(&st(1)).unwrap();
        assert_eq!(back, st(5));
    }

    #[test]
    fn redo_with_a_changed_field_open_is_a_new_edit() {
        let mut h = History::default();
        h.push("one", st(0));
        let (_, p) = h.undo(&st(1)).unwrap();
        assert_eq!(p, st(0));
        h.live("Text", st(0), &st(7), false);
        assert!(h.redo(&st(7)).is_none(), "the open edit replaced the redo state");
        assert_eq!(h.steps(), ["Text"]);
    }

    #[test]
    fn a_different_gesture_closes_the_stale_one_under_its_own_label() {
        let mut h = History::default();
        h.live("Crop", st(0), &st(1), false);
        h.live("Grade", st(1), &st(2), true);
        assert_eq!(h.steps(), ["Crop", "Grade"]);
        assert_eq!(h.undo(&st(2)).unwrap().1, st(1));
    }

    #[test]
    fn a_gesture_that_changed_nothing_leaves_no_step_and_jump_closes_it() {
        let mut h = History::default();
        h.live("Speed", st(0), &st(0), false);
        assert!(!h.close_live(&st(0)));
        assert!(h.steps().is_empty());
        let (mut h, now) = history_of_three();
        h.live("Blur", now.clone(), &st(9), false);
        // Jumping back closes the gesture as step 4, then goes to state 1.
        let (_, p) = h.jump(1, &st(9)).unwrap();
        assert_eq!(p, st(1));
        assert_eq!(h.steps(), ["one", "two", "three", "Blur"]);
        // finish_live of another label leaves an open gesture alone.
        h.live("A", st(1), &st(4), false);
        h.finish_live("B", &st(4));
        assert!(h.is_live());
        h.finish_live("A", &st(4));
        assert!(!h.is_live());
    }
}

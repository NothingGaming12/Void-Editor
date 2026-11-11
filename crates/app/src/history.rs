//! Undo/redo: snapshots of the whole project (cheap: a few thousand clips at
//! most), labelled for the status line.

use void_core::Project;

const LIMIT: usize = 500;

#[derive(Default)]
pub struct History {
    undo: Vec<(String, Project)>,
    redo: Vec<(String, Project)>,
}

impl History {
    /// Record `before` as the state prior to the edit `label`.
    pub fn push(&mut self, label: impl Into<String>, before: Project) {
        self.undo.push((label.into(), before));
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Step back: returns the edit's label and the project to restore.
    pub fn undo(&mut self, current: &Project) -> Option<(String, Project)> {
        let (label, before) = self.undo.pop()?;
        self.redo.push((label.clone(), current.clone()));
        Some((label, before))
    }

    pub fn redo(&mut self, current: &Project) -> Option<(String, Project)> {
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
}

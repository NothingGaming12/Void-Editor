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
}

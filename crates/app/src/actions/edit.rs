//! Timeline edits: split, ripple trims, delete, clip clipboard, undo/redo, selection, markers and in/out marks.

use crate::app::EditorApp;
use crate::keymap::Action;
use void_core::{ClipId, Edge, SourceId, Time};

/// Run one of this area's actions; [`super::run`] routes only those here,
/// so every other action is ignored.
pub(super) fn run(app: &mut EditorApp, action: Action) {
    let at = app.player.position();
    match action {
        Action::Split => {
            let selected: Vec<ClipId> = app.selection.iter().copied().collect();
            app.edit("Split", |p| {
                let created = if selected.iter().any(|id| p.clip(*id).is_some_and(|(_, c)| c.contains(at))) {
                    p.split(&selected, at)
                } else {
                    p.split_all_at(at)
                };
                !created.is_empty()
            });
        }
        Action::RippleTrimStart => {
            let frame = app.player.picture_time();
            let targets = app.targets_at_playhead();
            let Some(start) = targets.first().and_then(|id| app.project.clip(*id)).map(|(_, c)| c.start) else {
                return;
            };
            app.edit("Ripple trim start", |p| p.trim(targets[0], Edge::Start, frame, true) != Time::ZERO);
            // The frame that was on screen now sits at the clip start.
            app.player.seek(start);
        }
        Action::RippleTrimEnd => {
            let targets = app.targets_at_playhead();
            let Some(&id) = targets.first() else { return };
            app.edit("Ripple trim end", |p| p.trim(id, Edge::End, at, true) != Time::ZERO);
        }
        // Delete with a media item selected (and no clips): remove the media.
        Action::Delete if app.selection.is_empty() && app.panels.media_selected.is_some() => {
            if let Some(id) = app.panels.media_selected {
                app.request_remove_source(id);
            }
        }
        Action::Delete => {
            let selected: Vec<ClipId> = app.selection.iter().copied().collect();
            let ids = app.project.with_links(&selected);
            app.edit("Delete", |p| {
                p.delete(&ids);
                let blocks = p.delete_blocks(&selected) | p.remove_transitions(&selected);
                blocks || !ids.is_empty()
            });
        }
        Action::RippleDelete => {
            let ids: Vec<ClipId> = app.selection.iter().copied().collect();
            app.edit("Ripple delete", |p| {
                // Zoom blocks have nothing to close up: they're just removed.
                let blocks = p.delete_blocks(&ids) | p.remove_transitions(&ids);
                p.ripple_delete(&ids);
                blocks || !ids.is_empty()
            });
        }
        Action::CopyClips => app.copy_clips(),
        Action::PasteClips => app.paste_clips(),
        Action::DuplicateClips => app.duplicate_clips(),
        Action::Undo => app.undo(),
        Action::Redo => app.redo(),
        Action::SelectAll => {
            app.selection = app.project.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.id)).collect()
        }
        Action::Deselect => app.selection.clear(),
        Action::AddMarker => crate::markers_ui::add(app),
        // The in point is the frame on screen; at the very end that is the last one.
        Action::MarkIn => {
            let at = app.player.picture_time();
            app.edit("Mark in", |p| {
                let changed = p.in_point != Some(at);
                p.in_point = Some(at);
                if p.out_point.is_some_and(|o| o <= at) {
                    p.out_point = None;
                }
                changed
            });
        }
        Action::MarkOut => {
            let at = app.player.position();
            app.edit("Mark out", |p| {
                let changed = p.out_point != Some(at);
                p.out_point = Some(at);
                if p.in_point.is_some_and(|i| i >= at) {
                    p.in_point = None;
                }
                changed
            });
        }
        Action::ClearMarks => app.edit("Clear in/out", |p| {
            let changed = p.in_point.is_some() || p.out_point.is_some();
            p.in_point = None;
            p.out_point = None;
            changed
        }),
        _ => {}
    }
}

impl EditorApp {
    fn undo(&mut self) {
        if let Some((label, before)) = self.history.undo(&self.project) {
            self.project = before;
            self.status = Some(format!("Undo: {label}"));
            self.stats.record(crate::stats::Event::Undo);
            self.commit();
        }
    }

    fn redo(&mut self) {
        if let Some((label, after)) = self.history.redo(&self.project) {
            self.project = after;
            self.status = Some(format!("Redo: {label}"));
            self.stats.record(crate::stats::Event::Redo);
            self.commit();
        }
    }

    /// Go to the state after edit `state` of the history window (0 = before the first).
    pub(crate) fn jump_history(&mut self, state: usize) {
        if let Some((label, project)) = self.history.jump(state, &self.project) {
            self.project = project;
            self.status = Some(format!("History: {label}"));
            self.commit();
        }
    }

    /// Clips an edit at the playhead applies to: selected clips under the
    /// playhead, or else the topmost video clip there (with its links).
    fn targets_at_playhead(&self) -> Vec<ClipId> {
        let at = self.player.picture_time();
        let selected: Vec<ClipId> = self
            .selection
            .iter()
            .copied()
            .filter(|id| self.project.clip(*id).is_some_and(|(_, c)| c.contains(at)))
            .collect();
        if !selected.is_empty() {
            return selected;
        }
        self.project.top_video_at(at).map(|h| self.project.with_links(&[h.clip.id])).unwrap_or_default()
    }

    /// Remove media from the project: at once if no clip uses it, otherwise
    /// after confirmation (its clips go too).
    pub fn request_remove_source(&mut self, id: SourceId) {
        if self.project.clips_using(id) == 0 {
            self.remove_source(id);
        } else {
            self.windows.pending_remove = Some(id);
        }
    }

    /// Delete a track: at once if empty, otherwise after confirmation.
    pub fn request_delete_track(&mut self, id: void_core::TrackId) {
        match self.project.track(id) {
            Some(t) if t.clips.is_empty() => self.delete_track(id),
            Some(_) => self.windows.pending_track_delete = Some(id),
            None => {}
        }
    }

    pub fn delete_track(&mut self, id: void_core::TrackId) {
        let name = self.project.track(id).map(|t| t.name.clone()).unwrap_or_default();
        self.edit("Delete track", |p| p.remove_track(id).is_some());
        self.status = Some(format!("Deleted track {name}"));
    }

    pub fn remove_source(&mut self, id: SourceId) {
        let name = self.project.source(id).map(|s| s.name.clone()).unwrap_or_default();
        self.edit("Remove media", |p| p.remove_source(id).is_some());
        if self.panels.media_selected == Some(id) {
            self.panels.media_selected = None;
        }
        self.status = Some(format!("Removed {name}"));
    }

    pub fn append(&mut self, source: SourceId) {
        self.edit("Append clip", |p| !p.append_source(source).is_empty());
    }
}

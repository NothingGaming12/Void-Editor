//! Project and files: import, new/open/close/save, export and frame to PNG.

use crate::app::EditorApp;
use crate::keymap::Action;
use std::path::{Path, PathBuf};
use void_core::{SourceId, Time};

/// Run one of this area's actions; [`super::run`] routes only those here,
/// so every other action is ignored.
pub(super) fn run(app: &mut EditorApp, action: Action, ctx: &egui::Context) {
    match action {
        Action::Import => app.open_import_dialog(),
        Action::NewProject => app.open_new_project_dialog(),
        Action::CloseProject => app.request(crate::session::Pending::Close, ctx),
        Action::SaveTemplate => app.open_save_template(),
        Action::Templates => app.windows.templates.open(),
        Action::VersionHistory => app.windows.versions.open = !app.windows.versions.open,
        Action::OpenProject => app.request(crate::session::Pending::Open(None), ctx),
        Action::Save => {
            app.save(None);
        }
        Action::SaveAs => {
            app.save_as(None);
        }
        Action::Export => app.export.dialog.open = true,
        Action::SaveFrame => crate::frames::save_frame(app),
        _ => {}
    }
}

impl EditorApp {
    pub fn open_import_dialog(&mut self) {
        self.dialogs.show(crate::file_dialog::Purpose::Import, || crate::file_dialog::open_files("Import media"));
    }

    /// Import files into the media list. With `append`, or when the timeline is
    /// empty, they are also placed at the end of the timeline.
    pub fn import(&mut self, paths: Vec<PathBuf>, append: bool) {
        let append = append || self.project.duration() == Time::ZERO;
        self.close_live();
        let before = self.project.clone();
        self.history.skip_used_ids(&mut self.project);
        let mut errors = vec![];
        let mut notes = vec![];
        let (mut imported, mut imported_secs) = (0u32, 0.0f64);
        for path in paths {
            match void_engine::probe_source_noted(&path) {
                Ok((mut src, note)) => {
                    notes.extend(note);
                    if let Some(n) = self.launch.max_audio_streams {
                        src.audio.truncate(n);
                    }
                    if src.video.as_ref().is_some_and(|v| v.kind == void_core::VideoKind::Still) {
                        src.duration = Time::from_seconds(self.settings.image_seconds.clamp(0.1, 3600.0));
                    }
                    imported += 1;
                    imported_secs += src.duration.as_seconds();
                    let id = self.project.add_source(src);
                    self.register_media(id);
                    if append {
                        self.project.append_source(id);
                        self.view.fit_pending = true;
                    }
                }
                Err(e) => errors.push(format!("{}: {e:#}", path.display())),
            }
        }
        // Unusual frame timing (variable or misreported rates) is worth
        // knowing about, but it isn't an error: the import went ahead.
        errors.extend(notes);
        self.status = (!errors.is_empty()).then(|| errors.join("\n"));
        if imported > 0 {
            self.stats.record(crate::stats::Event::MediaImported(imported, imported_secs));
            // A step of its own. Without one, undoing the edit before the
            // import took the imported media away with it.
            self.history.push("Import media", before);
        }
        self.commit();
    }

    /// Start background work for a source: thumbnails, proxy, waveforms.
    pub(crate) fn register_media(&mut self, id: SourceId) {
        let Some(src) = self.project.source(id) else { return };
        let no_thumbs = std::env::var_os("VOID_NO_THUMBS").is_some(); // diagnostics
        if !no_thumbs && let Some(v) = &src.video {
            let image = v.kind != void_core::VideoKind::Video;
            self.jobs.thumb_worker.request(id, src.path.clone(), src.duration, image);
        }
        self.jobs.proxies.request(src);
        for a in &src.audio {
            self.jobs.waveforms.request(id, a.stream, &src.path);
        }
    }

    /// Import a rendered speech file and place it at the playhead on the first
    /// free audio track: one undo step ("Text to speech").
    pub(crate) fn add_speech(&mut self, path: PathBuf) {
        let src = match void_engine::probe_source(&path) {
            Ok(s) => s,
            Err(e) => {
                self.status = Some(format!("{}: {e:#}", path.display()));
                return;
            }
        };
        let at = self.player.position();
        let mut placed = None;
        self.edit("Text to speech", |p| {
            let id = p.add_source(src);
            placed = Some((id, p.place_source_at(id, at, 0)));
            true
        });
        if let Some((id, clips)) = placed {
            self.register_media(id);
            self.selection = clips.into_iter().collect();
            self.status = Some(format!("Added {}", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()));
        }
    }

    /// Add a library sound as an ordinary audio clip at `at`, on the first
    /// audio track at or above the `audio_min`-th with room (a file already in
    /// the project is reused): one undo step, "Add sound".
    pub(crate) fn place_sound(&mut self, path: &Path, at: Time, audio_min: usize) {
        // My sounds are copied to the project's media, so the clip outlives
        // the sound's removal from there.
        let copy = match crate::sounds_ui::project_copy(path, &crate::tts::media_dir(self.session.path.as_deref())) {
            Ok(c) => c,
            Err(e) => {
                self.status = Some(format!("Couldn't copy the sound: {e}"));
                return;
            }
        };
        let path = copy.as_deref().unwrap_or(path);
        let existing = void_core::file::canonical(path)
            .ok()
            .and_then(|c| self.project.sources.iter().find(|s| s.path == c).map(|s| s.id));
        let src = match existing {
            Some(_) => None,
            None => match void_engine::probe_source(path) {
                Ok(s) if !s.audio.is_empty() => Some(s),
                Ok(_) => {
                    self.status = Some(format!("{}: no audio", path.display()));
                    return;
                }
                Err(e) => {
                    self.status = Some(format!("{}: {e:#}", path.display()));
                    return;
                }
            },
        };
        let mut placed = None;
        self.edit("Add sound", |p| {
            let id = existing.unwrap_or_else(|| p.add_source(src.expect("probed above")));
            placed = Some((id, existing.is_none(), p.place_source_on(id, at, 0, audio_min)));
            true
        });
        if let Some((id, new, clips)) = placed {
            if new {
                self.register_media(id);
            }
            self.selection = clips.into_iter().collect();
        }
    }

    /// Save the export dialog's settings (folder, name, options) to
    /// `settings.toml` if they changed, so they survive a restart.
    pub fn remember_export_settings(&mut self) {
        let prefs = self.export.dialog.prefs();
        if prefs != self.settings.export {
            self.settings.export = prefs;
            self.settings.save();
        }
    }
}

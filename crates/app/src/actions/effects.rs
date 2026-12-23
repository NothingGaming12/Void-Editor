//! Overlays and effect blocks: text, shapes, zoom, blur, shake, transitions, chroma key, colour grades and camera takes.

use crate::app::EditorApp;
use crate::keymap::Action;
use void_core::{ClipId, Time};

/// Run one of this area's actions; [`super::run`] routes only those here,
/// so every other action is ignored.
pub(super) fn run(app: &mut EditorApp, action: Action) {
    match action {
        Action::RecordCamera => crate::camera_ui::start(app),
        Action::RecordCameraCountdown => crate::camera_ui::start_countdown(app),
        Action::AddText => app.add_text(),
        Action::AddShape => app.add_shape(),
        Action::AddZoom => app.add_zoom(),
        Action::AddBlur => app.add_blur(),
        Action::AddShake => app.add_shake(),
        Action::AddTransition => app.add_transition(),
        Action::ToggleChromaKey => app.toggle_chroma_key(),
        Action::CopyColor => app.copy_color(),
        Action::PasteColor => app.paste_color(),
        Action::CopyEffects => app.copy_effects(),
        Action::PasteEffects => app.paste_effects(),
        Action::ToggleColorBypass => app.toggle_color_bypass(),
        Action::ToggleZoomEditView => {
            app.tools.zoom_edit_view = !app.tools.zoom_edit_view;
            app.tools.zoom_drag = None;
        }
        _ => {}
    }
}

impl EditorApp {
    /// Add a text clip at the playhead on an overlay track and select it.
    pub fn add_text(&mut self) {
        let at = self.player.position();
        let len = void_core::Time::from_seconds(void_core::DEFAULT_TEXT_SECONDS);
        let mut created = None;
        self.edit("Add text", |p| {
            let (text, place) = p.new_text();
            let id = p.add_text(text, at, len, 1);
            p.set_transform(id, place);
            created = Some(id);
            true
        });
        if let Some(id) = created {
            self.selection = [id].into_iter().collect();
            self.status = Some("Text added: edit it in the properties panel, drag it on the preview".into());
        }
    }

    /// Add a zoom block and select it: over the marked in/out range if there
    /// is one, else over the span of the selected clips, else
    /// [`void_core::DEFAULT_ZOOM_SECONDS`] from the playhead.
    pub fn add_zoom(&mut self) {
        let (start, len, what) =
            crate::zoom_ui::new_block_range(&self.project, &self.selection, self.player.position());
        let mut created = None;
        self.edit("Add zoom", |p| {
            created = p.add_zoom(start, len);
            created.is_some()
        });
        match created {
            Some(id) => {
                self.selection = [id].into_iter().collect();
                self.status = Some(format!(
                    "Zoom added at {what}: set the amount and ease in the properties panel, drag its rectangle on the preview"
                ));
            }
            None => self.status = Some("No room for a zoom block there (it would overlap another)".into()),
        }
    }

    /// Add a shake block at the playhead (`J`) and select it: an impact
    /// starts where the playhead is, [`void_core::DEFAULT_SHAKE_SECONDS`] long
    /// (cut short at the next shake block).
    pub fn add_shake(&mut self) {
        let fps = self.project.frame_rate;
        let start = Time::from_frame(self.player.position().to_frame(fps), fps);
        let mut created = None;
        self.edit("Add shake", |p| {
            created = p.add_shake(start, Time::from_seconds(void_core::DEFAULT_SHAKE_SECONDS));
            created.is_some()
        });
        match created {
            Some(id) => {
                self.selection = [id].into_iter().collect();
                self.status = Some(
                    "Shake added at the playhead: set its amount, frequency and decay in the properties panel".into(),
                );
            }
            None => self.status = Some("No room for a shake block there (it would overlap another)".into()),
        }
    }

    /// Add a blur block and select it: over the marked in/out range if there
    /// is one, else over the span of the selected clips, else
    /// [`void_core::DEFAULT_BLUR_SECONDS`] from the playhead.
    pub fn add_blur(&mut self) {
        let (start, len, what) =
            crate::zoom_ui::new_block_range(&self.project, &self.selection, self.player.position());
        let mut created = None;
        self.edit("Add blur", |p| {
            created = p.add_blur(start, len);
            created.is_some()
        });
        match created {
            Some(id) => {
                self.selection = [id].into_iter().collect();
                self.tools.blur_region = 0;
                self.status = Some(format!(
                    "Blur added at {what}: drag its shape on the preview, set the type and strength in the properties panel"
                ));
            }
            None => {
                self.status =
                    Some(format!("No room for a blur block there ({} already overlap)", void_core::MAX_BLUR_LANES))
            }
        }
    }

    /// Key (or un-key) the selected video clips with the default green screen.
    fn toggle_chroma_key(&mut self) {
        let ids: Vec<ClipId> = self.selection.iter().copied().collect();
        let clips: Vec<_> = ids.iter().filter_map(|id| self.project.clip(*id)).map(|(_, c)| c).collect();
        let clips: Vec<_> = clips.into_iter().filter(|c| c.stream == void_core::StreamRef::Video).collect();
        let key = crate::key_props::toggled(&clips);
        self.edit("Chroma key", |p| p.set_chroma_key(&ids, key));
    }
}

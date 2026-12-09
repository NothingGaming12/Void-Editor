//! Drag and drop onto the timeline: media-list items and sound-library
//! files, with a snapped drop line while hovering.

use super::*;

impl TimelineView {
    /// Draws the drop line while a media-list item or a sound hovers the
    /// lanes, and places it when released there.
    pub(super) fn drop_targets(
        &self,
        cx: &FrameCtx,
        resp: &egui::Response,
        painter: &egui::Painter,
        layout: &[RowLayout],
        hover: Option<Pos2>,
    ) -> Option<TimelineAction> {
        let (base, playhead, snapping) = (cx.base, cx.playhead, cx.snapping);
        let r = &cx.theme.roles;
        let Areas { body, lanes, .. } = cx.area;
        let mut action = None;
        // Drop target for media-list items.
        if let Some(src) = resp.dnd_hover_payload::<SourceId>()
            && let Some(p) = hover.filter(|p| lanes.contains(*p))
        {
            let (t, _) = self.snap(base, self.time_at(lanes, p.x), &[], playhead, snapping);
            let x = self.x(lanes, t);
            painter.line_segment([Pos2::new(x, body.top()), Pos2::new(x, body.bottom())], Stroke::new(2.0, r.warning));
            if let Some(s) = base.source(*src) {
                painter.text(
                    Pos2::new(x + 6.0, body.top() + 4.0),
                    Align2::LEFT_TOP,
                    &s.name,
                    FontId::proportional(12.0),
                    r.text,
                );
            }
        }
        if let Some(snd) = resp.dnd_hover_payload::<crate::sounds_ui::SoundDrag>()
            && let Some(p) = hover.filter(|p| lanes.contains(*p))
        {
            let (t, _) = self.snap(base, self.time_at(lanes, p.x), &[], playhead, snapping);
            let x = self.x(lanes, t);
            painter.line_segment([Pos2::new(x, body.top()), Pos2::new(x, body.bottom())], Stroke::new(2.0, r.warning));
            if let Some(name) = snd.0.file_name() {
                painter.text(
                    Pos2::new(x + 6.0, body.top() + 4.0),
                    Align2::LEFT_TOP,
                    name.to_string_lossy(),
                    FontId::proportional(12.0),
                    r.text,
                );
            }
        }
        // `dnd_release_payload` takes the payload whatever its type: only ask for
        // a sound when one is carried, or a media-list item would be lost here.
        if egui::DragAndDrop::has_payload_of_type::<crate::sounds_ui::SoundDrag>(&resp.ctx)
            && let Some(snd) = resp.dnd_release_payload::<crate::sounds_ui::SoundDrag>()
            && let Some(p) = hover.filter(|p| lanes.contains(*p))
        {
            let (t, _) = self.snap(base, self.time_at(lanes, p.x), &[], playhead, snapping);
            let audio_min = layout
                .iter()
                .find(|row| row.rect.contains(p))
                .and_then(|row| row.track)
                .and_then(|id| base.tracks_of(TrackKind::Audio).position(|t| t.id == id))
                .unwrap_or(0);
            action = Some(TimelineAction::PlaceSound(snd.0.clone(), t, audio_min));
        }
        if let Some(src) = resp.dnd_release_payload::<SourceId>()
            && let Some(p) = hover.filter(|p| lanes.contains(*p))
        {
            let (t, _) = self.snap(base, self.time_at(lanes, p.x), &[], playhead, snapping);
            // Dropped on a video row: that track or one above (an overlay).
            let video_min = layout
                .iter()
                .find(|row| row.rect.contains(p))
                .and_then(|row| row.track)
                .and_then(|id| base.tracks_of(TrackKind::Video).position(|t| t.id == id))
                .unwrap_or(0);
            action = Some(TimelineAction::PlaceSource(*src, t, video_min));
        }

        action
    }
}

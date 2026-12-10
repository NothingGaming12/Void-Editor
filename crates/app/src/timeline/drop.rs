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
        let Areas { lanes, .. } = cx.area;
        let mut action = None;
        // Drop target for media-list items.
        if let Some(src) = resp.dnd_hover_payload::<SourceId>()
            && let Some(p) = hover.filter(|p| lanes.contains(*p))
        {
            let (t, _) = self.snap(base, self.time_at(lanes, p.x), &[], playhead, snapping);
            let name = base.source(*src).map(|s| s.name.clone());
            self.drop_line(cx, painter, self.x(lanes, t), name);
        }
        if let Some(snd) = resp.dnd_hover_payload::<crate::sounds_ui::SoundDrag>()
            && let Some(p) = hover.filter(|p| lanes.contains(*p))
        {
            let (t, _) = self.snap(base, self.time_at(lanes, p.x), &[], playhead, snapping);
            let name = snd.0.file_name().map(|n| n.to_string_lossy().into_owned());
            self.drop_line(cx, painter, self.x(lanes, t), name);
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

    /// Where a dragged media item or sound would land: a 2 px line in the
    /// snap colour (fading in as the drag enters the lanes) with the item's
    /// name on a small raised label beside its top.
    fn drop_line(&self, cx: &FrameCtx, painter: &egui::Painter, x: f32, name: Option<String>) {
        let r = &cx.theme.roles;
        let Areas { body, .. } = cx.area;
        let shown = self.motion.tween(&self.motion.drop, crate::design::tokens::dur::MOVE);
        look::vline(painter, x, body.top(), body.bottom(), 2.0, crate::theme::with_alpha(r.warning, shown));
        if let Some(name) = name {
            let font = FontId::proportional(crate::style::TEXT_SMALL);
            let text = crate::theme::with_alpha(r.text, shown);
            let galley = look::label_galley(painter, name, font, text, 320.0);
            let pad = egui::vec2(crate::style::S6, crate::style::S2);
            let pos = Pos2::new(x + crate::style::S6, body.top() + crate::style::S4);
            let pill = crate::pixels::snap_rect(
                Rect::from_min_size(pos, galley.size() + pad * 2.0),
                painter.pixels_per_point(),
            );
            painter.rect(
                pill,
                crate::design::tokens::radius::corners(crate::design::tokens::radius::SM),
                crate::theme::with_alpha(r.raised, shown),
                Stroke::new(1.0, crate::theme::with_alpha(r.border, shown)),
                StrokeKind::Inside,
            );
            painter.galley(pill.min + pad, galley, text);
        }
    }
}

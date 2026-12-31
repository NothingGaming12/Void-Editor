//! Track headers: name, type strip, the Delete track menu, the add-track
//! buttons in the corner, and audio track controls (mute, solo, volume).

use super::*;

impl TimelineView {
    /// A row's header (`header`, beside lane `lane`): background, type
    /// strip and name; right-click a track's to delete it; the add-track
    /// buttons in the zoom lane's; audio track controls. Returns what was asked for.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn row_header(
        &self,
        ui: &mut egui::Ui,
        cx: &FrameCtx,
        project: &Project,
        rows_painter: &egui::Painter,
        row: &RowLayout,
        track: Option<&Track>,
        header: Rect,
        lane: Rect,
    ) -> Option<TimelineAction> {
        let (theme, base, body) = (cx.theme, cx.base, cx.area.body);
        let r = &theme.roles;
        let mut action = None;
        rows_painter.rect_filled(header, 0.0, r.track_header);
        // Effect lanes (zoom, blur) sit on the panel colour; tracks on `lanes`.
        if crate::looks::is_own() {
            // Rows are faint light on the timeline's own material, which shows between them.
            let light = if track.is_some() { 0.055 } else { 0.02 };
            rows_painter.rect_filled(lane, 0.0, crate::theme::with_alpha(r.text, light));
        } else {
            rows_painter.rect_filled(lane, 0.0, if track.is_some() { r.lanes } else { r.panel });
        }
        // A thin strip in the track type's colour down the header's left edge.
        if let Some(t) = track {
            let kind = if t.kind == TrackKind::Audio { ClipKind::Audio } else { ClipKind::Video };
            let w = crate::pixels::round(2.0, rows_painter.pixels_per_point());
            let strip = Rect::from_min_max(header.min, Pos2::new(header.left() + w, header.bottom()));
            if crate::looks::is_own() {
                // A small lit pill, clear of the panel's round edge.
                let h = (header.height() * 0.4).min(22.0);
                let pill = Rect::from_center_size(Pos2::new(header.left() + 4.5, header.center().y), Vec2::new(3.0, h));
                rows_painter.rect_filled(pill, 1.5, theme.clip_color(kind));
            } else {
                rows_painter.rect_filled(strip, 0.0, crate::theme::mix(r.track_header, theme.clip_color(kind), 0.6));
            }
        }
        let (name, color) = match track {
            // The zoom lane's header holds the add-track buttons.
            None if row.blur => ("Blur".to_string(), r.text_hint),
            None if row.shake => ("Shake".to_string(), r.text_hint),
            None => (String::new(), r.text_hint),
            Some(t) => (t.name.clone(), r.text_secondary),
        };
        let is_audio = track.is_some_and(|t| t.kind == TrackKind::Audio);
        // Names line up on one column; an audio track's sits above its
        // controls, or beside them in a low row.
        let above = is_audio && self.two_lines(track);
        let name_pos = if above {
            header.left_top() + Vec2::new(HEADER_PAD, if crate::looks::is_pixel() { 1.0 } else { 4.0 })
        } else if track.is_none() {
            Pos2::new(header.left() + HEADER_PAD, header.top() + (blur_lane_h().min(header.height())) / 2.0)
        } else {
            header.left_center() + Vec2::new(HEADER_PAD, 0.0)
        };
        rows_painter.text(
            name_pos,
            if above { Align2::LEFT_TOP } else { Align2::LEFT_CENTER },
            name,
            if track.is_none() {
                FontId::proportional(crate::style::TEXT_SMALL)
            } else {
                crate::style::semibold(crate::style::TEXT_BODY)
            },
            color,
        );
        // Its part in music ducking, at the header's right edge.
        if let Some(t) = track.filter(|t| !t.duck.is_none() && above) {
            let label = if t.duck == void_core::DuckRole::Voice { "Voice" } else { "Music" };
            let font = FontId::proportional(crate::style::TEXT_SMALL);
            let at = header.right_top() + Vec2::new(-6.0, 5.0);
            rows_painter.text(at, Align2::RIGHT_TOP, label, font, r.text_hint);
        }
        // Right-click a header: delete the track (the last of a kind stays).
        if let Some(t) = track
            && body.contains_rect(header)
        {
            let resp = ui.interact(header, ui.scope_id().with(("track-header", t.id)), Sense::click());
            let last = project.tracks_of(t.kind).count() <= 1;
            crate::widgets::context_menu(&resp, |ui| {
                if t.kind == TrackKind::Audio {
                    ui.label(RichText::new("Music ducking").size(crate::style::TEXT_SMALL).color(r.text_hint));
                    for (role, label) in crate::ducking_ui::ROLES {
                        if ui.selectable_label(t.duck == role, label).clicked() {
                            let mut p = cx.base.clone();
                            p.set_duck_role(t.id, role);
                            action = Some(TimelineAction::Edit("Music ducking", p));
                            ui.close();
                        }
                    }
                    ui.separator();
                }
                let label = format!("Delete track {}", t.name);
                let item = crate::widgets::add_button_enabled(
                    ui,
                    !last,
                    egui::Button::new(RichText::new(label).color(r.danger)),
                );
                if item.clicked() {
                    action = Some(TimelineAction::DeleteTrack(t.id));
                    ui.close();
                }
                if last {
                    item.on_disabled_hover_text("A project keeps at least one track of each kind");
                }
            });
        }
        // The corner header (zoom lane row): add tracks.
        if track.is_none() && !row.blur && !row.shake && body.contains_rect(header) {
            let pixel = crate::looks::is_pixel();
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(if pixel {
                        // From the labels' column, inside the lane with their outline.
                        Rect::from_min_max(header.min + Vec2::new(HEADER_PAD, 0.8), header.max - Vec2::new(0.0, 0.8))
                    } else {
                        header.shrink2(Vec2::new(4.0, 2.0))
                    })
                    .layout(if pixel {
                        egui::Layout::left_to_right(egui::Align::Center)
                    } else {
                        egui::Layout::right_to_left(egui::Align::Center)
                    }),
            );
            (child.spacing_mut().item_spacing.x, child.spacing_mut().interact_size.y) =
                if pixel { (4.8, 17.6) } else { (2.0, 18.0) };
            let add = |ui: &mut egui::Ui, text: &str, tip: &'static str| {
                crate::widgets::icon_text_chip(ui, theme, crate::icons::Icon::Plus, text, || tip.to_string())
            };
            let audio = (TrackKind::Audio, "Audio", "Add an audio track");
            let video = (TrackKind::Video, "Video", "Add a video track (overlays go above V1)");
            // Video first, whichever side they are laid out from.
            for (kind, name, tip) in if pixel { [video, audio] } else { [audio, video] } {
                if add(&mut child, name, tip).clicked() {
                    action = Some(TimelineAction::AddTrack(kind));
                }
            }
        }
        // Audio track controls (only when the row is fully visible and grown in).
        if let Some(t) = track.filter(|t| t.kind == TrackKind::Audio)
            && body.contains_rect(header)
            && header.height() >= self.track_h(TrackKind::Audio) - 0.5
            && let Some(a) = self.track_controls(ui, theme, base, t, header)
        {
            action = Some(a);
        }
        action
    }
}

impl TimelineView {
    /// Whether an audio track's name has a line of its own above the controls.
    fn two_lines(&self, track: Option<&Track>) -> bool {
        let full = if crate::looks::is_pixel() { 46.0 } else { 40.0 };
        track.is_some_and(|t| t.kind == TrackKind::Audio) && self.track_h(TrackKind::Audio) >= full
    }

    /// The track height's slider, in the corner left of the ruler.
    pub(super) fn height_control(&mut self, ui: &mut egui::Ui, theme: &Theme, corner: Rect) {
        let r = &theme.roles;
        let side = crate::design::tokens::icon::SM;
        let icon = Rect::from_center_size(
            Pos2::new(corner.left() + HEADER_PAD + side / 2.0, corner.center().y),
            Vec2::splat(side),
        );
        let resp = ui.interact(icon.expand(4.0), ui.scope_id().with("track-height-reset"), Sense::click());
        let hover = crate::design::motion::interact(ui.ctx(), &resp).hover;
        let ink = crate::theme::mix(r.text_hint, r.text, hover);
        crate::icons::paint_sized(ui.painter(), icon.center(), side, crate::icons::Icon::TrackHeight, ink);
        if resp.on_hover_text("Track height (click: back to normal)").clicked() {
            self.set_track_height(1.0);
        }
        let rail = Rect::from_min_max(
            Pos2::new(icon.right() + crate::style::S8, corner.top()),
            Pos2::new(corner.right() - HEADER_PAD, corner.bottom()),
        );
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rail).layout(layout));
        child.spacing_mut().slider_width = rail.width();
        let mut height = self.track_height;
        let resp = crate::widgets::slider_rail(&mut child, r, &mut height, TRACK_HEIGHTS, true);
        if resp.changed() {
            // Catches the default on the way past it.
            self.set_track_height(if (height - 1.0).abs() < 0.05 { 1.0 } else { height });
        }
        let percent = (self.track_height * 100.0).round();
        resp.on_hover_text(format!("Track height: {percent} %\nAlt + wheel over the timeline changes it too"));
    }

    /// Mute / solo toggles and a volume control in an audio track's header.
    pub(super) fn track_controls(
        &self,
        ui: &mut egui::Ui,
        theme: &Theme,
        base: &Project,
        track: &Track,
        header: Rect,
    ) -> Option<TimelineAction> {
        let r = &theme.roles;
        let mut action = None;
        let pixel = crate::looks::is_pixel();
        let cell = crate::looks::pixel::CELL;
        let two = self.two_lines(Some(track));
        // Low rows: everything on one line, right of the name.
        let h = if pixel { 10.0 * cell } else { 18.0 };
        let y = if two { header.top() + if pixel { 13.0 * cell } else { 21.0 } } else { header.center().y - h / 2.0 };
        let [mute_x, solo_x, volume_x, w] = match (two, pixel) {
            (true, false) => [10.0, 34.0, 60.0, 22.0],
            (true, true) => [6.0 * cell, 21.0 * cell, 37.0 * cell, 14.0 * cell],
            (false, false) => [34.0, 56.0, 79.0, 20.0],
            (false, true) => [22.0 * cell, 36.0 * cell, 51.0 * cell, 13.0 * cell],
        };
        // Mute and solo: icons (speaker off, headphones) on a small flat
        // well; on = the state's colour as ink on a quiet tint of it (like
        // every icon toggle, so the header stays calm); hover and the
        // switch fade.
        let toggle =
            |ui: &mut egui::Ui, x: f32, icon: crate::icons::Icon, on: bool, on_color: egui::Color32, id: &str| {
                let rect = Rect::from_min_size(Pos2::new(header.left() + x, y), Vec2::new(w, h));
                let resp = ui.interact(rect, ui.scope_id().with((track.id, id)), Sense::click());
                let hover = crate::design::motion::interact(ui.ctx(), &resp).hover;
                let spring = crate::design::tokens::Spring::SNAPPY;
                let on_t = crate::design::motion::spring(ui.ctx(), resp.id.with("on"), on as u8 as f32, spring);
                let idle = crate::theme::mix(r.widget, r.widget_hover, hover);
                let lit = crate::theme::mix(crate::theme::mix(r.panel, on_color, 0.22), r.widget_hover, hover * 0.3);
                let fill = if pixel {
                    // Coloured drawings read best on a dark slot; on, a key in the state's colour.
                    if on { crate::theme::with_alpha(crate::theme::mix(r.lanes, on_color, 0.5), 0.94) } else { r.field }
                } else {
                    crate::theme::mix(idle, lit, on_t)
                };
                ui.painter().rect_filled(rect, crate::style::RADIUS_SMALL, fill);
                let idle_ink = crate::theme::mix(r.text_secondary, r.text, hover);
                let ink = crate::theme::mix(idle_ink, on_color, on_t);
                // The pixel look's small drawings: its large ones don't fit.
                let size = if pixel { crate::style::ICON } else { crate::design::tokens::icon::MD };
                crate::icons::paint_sized(ui.painter(), rect.center(), size, icon, ink);
                resp
            };
        let mute =
            toggle(ui, mute_x, crate::icons::Icon::Mute, track.mute, r.danger, "mute").on_hover_text("Mute track");
        if mute.clicked() {
            let mut p = base.clone();
            p.set_track_mute(track.id, !track.mute);
            action = Some(TimelineAction::Edit(if track.mute { "Unmute track" } else { "Mute track" }, p));
        }
        let solo =
            toggle(ui, solo_x, crate::icons::Icon::Solo, track.solo, r.warning, "solo").on_hover_text("Solo track");
        if solo.clicked() {
            let mut p = base.clone();
            p.set_track_solo(track.id, !track.solo);
            action = Some(TimelineAction::Edit(if track.solo { "Unsolo track" } else { "Solo track" }, p));
        }
        let mut db = track.volume_db;
        let vol_rect =
            Rect::from_min_size(Pos2::new(header.left() + volume_x, y), Vec2::new(header.width() - volume_x - 6.0, h));
        // Drawn as a field well, like every number field.
        let idle = ui.visuals().widgets.inactive;
        let row = (ui.spacing().interact_size.y, ui.spacing().button_padding.y);
        if crate::looks::is_own() {
            // Its taller controls don't fit an audio row.
            (ui.spacing_mut().interact_size.y, ui.spacing_mut().button_padding.y) = (h, 0.0);
        }
        ui.visuals_mut().widgets.inactive.weak_bg_fill = r.field;
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, r.border_subtle);
        let resp = ui
            .put(
                vol_rect,
                egui::DragValue::new(&mut db)
                    .range(void_core::edit::MIN_GAIN_DB..=void_core::edit::MAX_GAIN_DB)
                    .speed(0.25)
                    .fixed_decimals(1)
                    .suffix(if two || pixel { " dB" } else { "" }),
            )
            .on_hover_text("Track volume (drag; −60 dB = silent)");
        ui.visuals_mut().widgets.inactive = idle;
        (ui.spacing_mut().interact_size.y, ui.spacing_mut().button_padding.y) = row;
        if resp.changed() || resp.drag_stopped() || resp.lost_focus() {
            let mut p = base.clone();
            p.set_track_volume(track.id, db);
            let done = !resp.dragged() && !resp.has_focus();
            action = Some(TimelineAction::Live { label: "Track volume", project: p, done });
        }
        action
    }
}

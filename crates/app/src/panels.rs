//! Side panels: media list, properties, transport bar.

use crate::app::EditorApp;
use egui::{RichText, Sense};
use void_core::{SourceId, StreamRef, Time};

fn fmt_duration(t: Time) -> String {
    let s = t.as_seconds().max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// "1920×1080 · image", "0:02 · 320×240 · animated image", "6:08 · 1920×1080 · 120 fps · 2 audio tracks", "0:04 · audio".
fn media_info(s: &void_core::Source) -> String {
    use void_core::VideoKind;
    let mut info = vec![];
    match &s.video {
        Some(v) if v.kind == VideoKind::Still => return format!("{}×{} · image", v.width, v.height),
        Some(v) if v.kind == VideoKind::Animated => {
            return format!("{} · {}×{} · animated image", fmt_duration(s.duration), v.width, v.height);
        }
        Some(v) => {
            info.push(fmt_duration(s.duration));
            info.push(format!("{}×{}", v.width, v.height));
            info.push(format!("{} fps", v.frame_rate.as_f64().round()));
        }
        None => {
            info.push(fmt_duration(s.duration));
            info.push("audio".into());
        }
    }
    match s.audio.len() {
        0 => {}
        1 if s.video.is_some() => info.push("1 audio".into()),
        1 => {}
        n => info.push(format!("{n} audio tracks")),
    }
    info.join(" · ")
}

/// A 64×36 thumbnail: a frame for video (early in the clip), the picture for
/// images, a speaker for audio files.
fn media_thumb(ui: &mut egui::Ui, theme: &crate::theme::Theme, jobs: &crate::state::Background, s: &void_core::Source) {
    let r = &theme.roles;
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(64.0, 36.0), Sense::hover());
    ui.painter().rect_filled(rect, crate::style::RADIUS_SMALL, r.letterbox);
    match &s.video {
        Some(v) => {
            let at = if v.kind == void_core::VideoKind::Video { Time(s.duration.0 / 16) } else { Time::ZERO };
            if let Some(tex) = jobs.thumbs.nearest(s.id, at) {
                let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0));
                // Rounder in the glass look (`with_texture` draws the same picture in a rounded box).
                let r = crate::looks::thumb_radius();
                if r > 0.0 {
                    let tile = egui::epaint::RectShape::filled(rect, r, crate::theme::NO_TINT);
                    ui.painter().add(tile.with_texture(tex, uv));
                } else {
                    ui.painter().image(tex, rect, uv, crate::theme::NO_TINT);
                }
            }
        }
        None => crate::icons::paint(ui.painter(), rect.shrink(8.0), crate::icons::Icon::Audio, r.clip_audio),
    }
}

/// Imported files. Drag an item onto the timeline, or double-click to append.
pub fn media_list(app: &mut EditorApp, ui: &mut egui::Ui) {
    use crate::icons::Icon;
    use crate::keymap::Action;
    let theme = app.theme.clone();
    crate::widgets::panel_header(ui, &theme, |ui| {
        use crate::sounds_ui::MediaTab;
        let mut tab = app.panels.sounds.tab;
        let tabs = [(MediaTab::Media, "Media"), (MediaTab::Sounds, "Sounds"), (MediaTab::Online, "Online")];
        if crate::widgets::segmented(ui, &theme, &mut tab, &tabs) {
            app.panels.sounds.stop_preview(&app.player);
        }
        app.panels.sounds.tab = tab;
        // Switching tabs cross-fades the list in (below the header).
        let fade = crate::design::motion::fade_on_change(ui.ctx(), egui::Id::unique("media-tab"), tab as u64);
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("media-tab-fade"), fade));
        if tab == MediaTab::Media {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let import = || tip(&app.keymap, "Import media", Action::Import);
                // Three tabs and the word don't fit a narrow panel.
                let clicked = if ui.available_width() < 80.0 {
                    crate::widgets::icon_button(ui, &theme, Icon::Import, import).clicked()
                } else {
                    crate::widgets::icon_text_button(ui, &theme, Icon::Import, "Import", import).clicked()
                };
                if clicked {
                    app.open_import_dialog();
                }
            });
        }
    });
    let fade: f32 = ui.ctx().data(|d| d.get_temp(egui::Id::unique("media-tab-fade"))).unwrap_or(1.0);
    if fade < 1.0 {
        ui.multiply_opacity(fade);
    }
    let tab = app.panels.sounds.tab;
    if tab != crate::sounds_ui::MediaTab::Media {
        let show = |app: &mut EditorApp, ui: &mut egui::Ui| match tab {
            crate::sounds_ui::MediaTab::Online => crate::online::show(app, ui),
            _ => crate::sounds_ui::show(app, ui),
        };
        // A panel too low for the controls and a few rows scrolls as a whole;
        // it would grow over the tool bar otherwise.
        const ROOM: f32 = 220.0;
        if ui.available_height() < ROOM {
            egui::ScrollArea::vertical().id_salt(("sounds-tab", tab as u64)).show(ui, |ui| show(app, ui));
        } else {
            show(app, ui);
        }
        return;
    }
    if app.project.sources.is_empty() {
        ui.add_space(crate::style::S12);
        ui.vertical_centered(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(22.0), Sense::hover());
            crate::icons::paint(ui.painter(), rect, Icon::Import, theme.roles.text_disabled);
            ui.label(RichText::new("Drop files here, or click Import").color(theme.roles.text_hint));
        });
        return;
    }
    let r = app.theme.roles.clone();
    let mut append: Option<SourceId> = None;
    let mut relink: Option<SourceId> = None;
    let mut remove: Option<SourceId> = None;
    let mut select: Option<SourceId> = None;
    let panel = ui.max_rect();
    egui::ScrollArea::vertical().show(ui, |ui| {
        // Imported media fades in; a removed item's gap closes smoothly.
        let list = egui::Id::unique("media-list");
        // The highlight of the first row stands out over the row by this much.
        ui.add_space(crate::style::S2);
        let continuing = crate::design::motion::list_begin(ui.ctx(), list);
        let origin = ui.cursor().top();
        for s in &app.project.sources {
            crate::design::motion::list_item(ui, list.with(s.id), origin, continuing, |ui| {
                let id = ui.make_persistent_id(("media", s.id));
                let background = ui.painter().add(egui::Shape::Noop);
                let row = ui.horizontal(|ui| {
                    let trash_w = 22.0;
                    let resp = ui
                        .dnd_drag_source(id, s.id, |ui| {
                            let ghost = crate::widgets::DragGhost::begin(ui, id);
                            ui.set_width(ui.available_width() - trash_w - ui.spacing().item_spacing.x);
                            ui.horizontal(|ui| {
                                media_thumb(ui, &app.theme, &app.jobs, s);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    ui.add(egui::Label::new(RichText::new(&s.name).color(r.text)).truncate());
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(media_info(s))
                                                .size(crate::style::TEXT_MICRO)
                                                .color(r.text_hint),
                                        )
                                        .truncate(),
                                    );
                                    if app.offline.contains(&s.id) {
                                        crate::widgets::status_dot(
                                            ui,
                                            r.danger,
                                            "offline: file missing (right-click to relink)",
                                        );
                                    } else if let Some(v) =
                                        s.video.as_ref().filter(|v| v.kind == void_core::VideoKind::Video)
                                    {
                                        proxy_line(
                                            ui,
                                            &r,
                                            app.jobs.proxies.status(s.id),
                                            void_engine::playback_risk(&v.codec, v.bit_rate, v.frame_rate.as_f64()),
                                        );
                                    }
                                });
                            });
                            ghost.end(ui);
                        })
                        .response;
                    // The remove button shows while the row is hovered or selected (it is
                    // also in the row's menu); an invisible button takes no clicks.
                    let drawn = ui.min_rect();
                    let row = egui::Rect::from_min_max(drawn.min, egui::pos2(ui.max_rect().right(), drawn.bottom()));
                    let row_hot = ui.rect_contains_pointer(row.expand2(egui::vec2(crate::style::S4, crate::style::S2)))
                        || app.panels.media_selected == Some(s.id);
                    if row_hot {
                        let trash = crate::icons::button(
                            ui,
                            crate::icons::Icon::Trash,
                            trash_w,
                            r.text_hint,
                            r.danger,
                            "Remove from project",
                        );
                        if trash.clicked() {
                            remove = Some(s.id);
                        }
                    } else {
                        ui.add_space(trash_w);
                    }
                    resp
                });
                let resp = row.inner;
                let resp = ui.interact(resp.rect, id.with("click"), Sense::click());
                // Row background (behind the content drawn above): tinted with an
                // accent bar while selected, lifted a little under the pointer.
                let selected = app.panels.media_selected == Some(s.id);
                let row_rect = resp.rect.expand2(egui::vec2(crate::style::S4, crate::style::S2));
                if selected {
                    let bar = egui::Rect::from_min_size(row_rect.min, egui::vec2(2.0, row_rect.height()));
                    ui.painter().set(
                        background,
                        egui::Shape::Vec(vec![
                            egui::Shape::rect_filled(row_rect, crate::style::RADIUS_SMALL, theme.accent_fill()),
                            egui::Shape::rect_filled(bar, 0.0, r.accent),
                        ]),
                    );
                } else {
                    let hover = crate::widgets::row_hover(ui, &resp);
                    if hover > 0.0 {
                        let fill = r.widget.gamma_multiply(hover);
                        ui.painter()
                            .set(background, egui::Shape::rect_filled(row_rect, crate::style::RADIUS_SMALL, fill));
                    }
                }
                let offline = app.offline.contains(&s.id);
                let has_proxy = s.video.as_ref().is_some_and(|v| v.kind == void_core::VideoKind::Video);
                crate::widgets::context_menu(&resp, |ui| {
                    if offline && crate::widgets::button(ui, "Relink…").clicked() {
                        relink = Some(s.id);
                        ui.close();
                    }
                    if !offline && has_proxy {
                        if crate::widgets::button(ui, "Rebuild proxy").clicked() {
                            app.jobs.proxies.rebuild(s);
                            ui.close();
                        }
                        if crate::widgets::button(ui, "Delete proxy (play original)").clicked() {
                            app.jobs.proxies.delete(s);
                            ui.close();
                        }
                        ui.separator();
                    }
                    if crate::widgets::button(ui, RichText::new("Remove from project").color(r.danger)).clicked() {
                        remove = Some(s.id);
                        ui.close();
                    }
                });
                if resp.clicked() || resp.secondary_clicked() {
                    select = Some(s.id);
                }
                if resp.double_clicked() {
                    append = Some(s.id);
                }
                resp.on_hover_text("Drag onto the timeline, or double-click to append");
                ui.add_space(crate::style::S4);
            });
        }
    });
    if let Some(id) = append {
        app.append(id);
    }
    if let Some(id) = relink {
        app.open_relink(&[id]);
    }
    // A media item stays selected (for Delete) until a click lands elsewhere.
    if let Some(id) = select {
        app.panels.media_selected = Some(id);
    } else if ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !panel.contains(p))) {
        app.panels.media_selected = None;
    }
    if let Some(id) = remove {
        app.request_remove_source(id);
    }
}

/// "Remove media used on the timeline?" Shown while a removal waits.
pub fn remove_media_prompt(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(id) = app.windows.pending_remove else { return };
    let Some(source) = app.project.source(id) else {
        app.windows.pending_remove = None;
        return;
    };
    let (name, clips) = (source.name.clone(), app.project.clips_using(id));
    let r = app.theme.roles.clone();
    let mut choice = None;
    crate::widgets::modal(ctx, egui::Id::unique("remove-media")).show(ctx, |ui| {
        ui.set_max_width(400.0);
        crate::widgets::dialog_title(ui, &app.theme.clone(), &format!("Remove “{name}”?"));
        ui.label(
            RichText::new(format!(
                "It's used by {clips} clip{} on the timeline. Removing the media removes those clips too (Ctrl+Z undoes it).",
                if clips == 1 { "" } else { "s" }
            ))
            .color(r.text_hint),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let label = format!("Remove media and its {clips} clips");
            if crate::widgets::danger_button(ui, &app.theme.clone(), &label).clicked() {
                choice = Some(true);
            }
            let cancel = crate::widgets::button(ui, "Cancel");
            if ui.memory(|m| m.focused().is_none()) {
                cancel.request_focus();
            }
            if cancel.clicked() {
                choice = Some(false);
            }
        });
    });
    match choice {
        Some(true) => {
            app.windows.pending_remove = None;
            app.remove_source(id);
        }
        Some(false) => app.windows.pending_remove = None,
        None => {}
    }
}

/// One line of proxy status under a media item.
fn proxy_line(ui: &mut egui::Ui, r: &crate::theme::Roles, status: Option<void_engine::ProxyStatus>, risk: f64) {
    use void_engine::ProxyStatus;
    // Sources that can't play smoothly from the original get a warning until
    // their proxy is ready (they're also generated first).
    let heavy = risk > 1.0;
    let (text, color) = match &status {
        Some(ProxyStatus::Ready(_)) => ("proxy ready".to_string(), r.proxy_ready),
        Some(ProxyStatus::Building(p)) => (format!("proxy {:.0}%", p * 100.0), r.proxy_building),
        Some(ProxyStatus::Queued) => ("proxy queued".to_string(), r.text_disabled),
        Some(ProxyStatus::Failed(_)) => ("proxy failed".to_string(), r.danger),
        None => ("no proxy".to_string(), r.text_disabled),
    };
    let ready = matches!(status, Some(ProxyStatus::Ready(_)));
    let text = if heavy && !ready { format!("{text} · heavy, may stutter until ready") } else { text };
    let resp = crate::widgets::status_dot(ui, if heavy && !ready { r.warning } else { color }, text);
    if let Some(ProxyStatus::Failed(e)) = &status {
        resp.on_hover_text(e);
    }
}

/// Context-sensitive info about the selection (read-only until editing lands).
/// Speed (%) and keep-pitch for the selected clips (with their links).
fn speed_controls(app: &mut EditorApp, ui: &mut egui::Ui, project: &void_core::Project, clip: &void_core::Clip) {
    let r = app.theme.roles.clone();
    let ids: Vec<void_core::ClipId> =
        if app.selection.contains(&clip.id) { app.selection.iter().copied().collect() } else { vec![clip.id] };
    crate::widgets::section(ui, &app.theme.clone(), "Speed");
    ui.horizontal(|ui| {
        crate::widgets::row_label(ui, "Speed", r.text_hint);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // A ramp's pieces show (and change) the speed outside the ramp.
            let shown = clip.ramp.and_then(|r| project.ramp(r)).map_or(clip.speed, |r| r.base);
            let reset = crate::widgets::add_button_enabled(ui, !shown.is_normal(), egui::Button::new("100%").small());
            if reset.on_hover_text("Normal speed").clicked() {
                app.set_speed(&ids, void_core::Speed::NORMAL);
            }
            let mut pct = shown.as_f64() * 100.0;
            let resp = crate::widgets::field(
                ui,
                egui::DragValue::new(&mut pct)
                    .range(void_core::Speed::MIN * 100.0..=void_core::Speed::MAX * 100.0)
                    .speed(1.0)
                    .max_decimals(1)
                    .suffix(" %"),
            );
            let resp = resp.on_hover_text("Clip speed (Ctrl+] faster, Ctrl+[ slower). Later clips ripple to fit.");
            if resp.changed() || resp.drag_stopped() || resp.lost_focus() {
                let done = !resp.dragged() && !resp.has_focus();
                let speed = void_core::Speed::from_f64(pct / 100.0);
                let mut p = project.clone();
                if !crate::actions::set_speed_with_ramps(&mut p, &ids, speed) && shown != speed {
                    app.status = Some(format!("Speed {}: no room, it would overlap another clip", speed.label()));
                }
                app.apply_live("Speed", p, done);
            }
        });
    });
    let mut keep = clip.keep_pitch;
    let resp = crate::widgets::checkbox(ui, &mut keep, RichText::new("Keep pitch").color(r.text))
        .on_hover_text("On: time-stretch the audio (same pitch). Off: resample it (pitch follows the speed).");
    if resp.changed() {
        app.edit("Keep pitch", |p| p.set_keep_pitch(&ids, keep));
    }
    let mut rev = clip.reverse;
    let resp = crate::widgets::checkbox(ui, &mut rev, RichText::new("Reverse").color(r.text))
        .on_hover_text("Play the clip backwards, with its linked audio (Ctrl+R; hold Alt, or Ctrl+Alt+R, for this clip only). Long-GOP footage can't be decoded backwards in real time, so the used range is rendered once in the background.");
    if resp.changed() {
        // Alt: this clip only, not its linked audio / video.
        let alone = ui.input(|i| i.modifiers.alt);
        let ids = if alone { vec![clip.id] } else { ids.clone() };
        app.edit("Reverse", |p| if alone { p.set_reverse_only(&ids, rev) } else { p.set_reverse(&ids, rev) });
        if !alone && app.can_turn(&ids, rev) {
            app.status = Some(crate::actions::NO_ROOM_TO_TURN.into());
        }
    }
    if clip.reverse {
        reverse_status(app, ui, project, clip);
    }
}

/// One line on the render a reversed clip plays from.
fn reverse_status(app: &mut EditorApp, ui: &mut egui::Ui, project: &void_core::Project, clip: &void_core::Clip) {
    let r = app.theme.roles.clone();
    let Some(need) = void_engine::reverse::clip_need(project, clip.id) else { return };
    match app.jobs.reverse.status(&need) {
        void_engine::ReverseStatus::Ready => {
            ui.label(RichText::new("Reverse render ready").size(crate::style::TEXT_MICRO).color(r.text_disabled));
        }
        void_engine::ReverseStatus::Queued => {
            ui.label(
                RichText::new("Preparing reverse (queued): a proxy frame or a hold shows meanwhile")
                    .size(crate::style::TEXT_MICRO)
                    .color(r.warning),
            );
        }
        void_engine::ReverseStatus::Building(f) => {
            ui.label(
                RichText::new(format!("Preparing reverse {:.0}%: a proxy frame or a hold shows meanwhile", f * 100.0))
                    .size(crate::style::TEXT_MICRO)
                    .color(r.warning),
            );
        }
        void_engine::ReverseStatus::Failed(e) => {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Reverse render failed").size(crate::style::TEXT_MICRO).color(r.danger))
                    .on_hover_text(e);
                if crate::widgets::small_button(ui, "Retry").clicked() {
                    app.jobs.reverse.retry();
                    app.jobs.reverse.request(project);
                }
            });
        }
    }
}

/// The audio clips whose volume and fades the properties panel edits: every
/// selected audio clip, plus the audio linked to a selected video clip (so
/// a video clip with sound still shows its volume, also after Alt-click).
pub fn audio_targets(
    project: &void_core::Project,
    selection: &std::collections::BTreeSet<void_core::ClipId>,
) -> Vec<void_core::ClipId> {
    let ids: Vec<_> = selection.iter().copied().collect();
    project
        .with_links(&ids)
        .into_iter()
        .filter(|&id| project.clip(id).is_some_and(|(_, c)| matches!(c.stream, StreamRef::Audio(_))))
        .collect()
}

/// Volume and fades of `targets` (shown from the first, applied to all).
fn audio_section(app: &mut EditorApp, ui: &mut egui::Ui, project: &void_core::Project, targets: &[void_core::ClipId]) {
    let r = app.theme.roles.clone();
    let Some((_, clip)) = project.clip(targets[0]) else { return };
    crate::widgets::section(ui, &app.theme.clone(), "Audio")
        .on_hover_text("Fades can also be dragged on the clip's top corners.");
    let (mut gain, mut fade_in, mut fade_out) =
        (clip.gain_db, clip.fade_in.as_seconds() as f32, clip.fade_out.as_seconds() as f32);
    let max_fade = clip.duration.as_seconds() as f32;
    let mut edit = None;
    // A labelled drag value; Some(done) when it changed (done = gesture over).
    let control = |ui: &mut egui::Ui, label: &str, dv: egui::DragValue| {
        ui.horizontal(|ui| {
            crate::widgets::row_label(ui, label, r.text_hint);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let resp = crate::widgets::field(ui, dv);
                (resp.changed() || resp.drag_stopped() || resp.lost_focus())
                    .then(|| !resp.dragged() && !resp.has_focus())
            })
            .inner
        })
        .inner
    };
    if let Some(done) = control(
        ui,
        "Volume",
        egui::DragValue::new(&mut gain)
            .range(void_core::edit::MIN_GAIN_DB..=void_core::edit::MAX_GAIN_DB)
            .speed(0.25)
            .fixed_decimals(1)
            .suffix(" dB"),
    ) {
        let mut p = (*project).clone();
        p.set_clip_gain(targets, gain);
        edit = Some(("Clip volume", p, done));
    }
    if let Some(done) = control(
        ui,
        "Fade in",
        egui::DragValue::new(&mut fade_in).range(0.0..=max_fade).speed(0.02).fixed_decimals(2).suffix(" s"),
    ) {
        let mut p = (*project).clone();
        for &id in targets {
            p.set_fade(id, void_core::Edge::Start, void_core::Time::from_seconds(fade_in as f64));
        }
        edit = Some(("Fade in", p, done));
    }
    if let Some(done) = control(
        ui,
        "Fade out",
        egui::DragValue::new(&mut fade_out).range(0.0..=max_fade).speed(0.02).fixed_decimals(2).suffix(" s"),
    ) {
        let mut p = (*project).clone();
        for &id in targets {
            p.set_fade(id, void_core::Edge::End, void_core::Time::from_seconds(fade_out as f64));
        }
        edit = Some(("Fade out", p, done));
    }
    if let Some((label, p, done)) = edit {
        app.apply_live(label, p, done);
    }
}

pub fn properties(app: &mut EditorApp, ui: &mut egui::Ui) {
    // The header stays put while the properties scroll (like the media list's).
    let theme = app.theme.clone();
    crate::widgets::panel_header(ui, &theme, |ui| crate::widgets::panel_title(ui, &theme, "Properties"));
    let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
    if let Some(y) = crate::screenshot::properties_offset(app) {
        area = area.vertical_scroll_offset(y);
    }
    area.show(ui, |ui| properties_body(app, ui));
}

fn properties_body(app: &mut EditorApp, ui: &mut egui::Ui) {
    let r = app.theme.roles.clone();
    let theme = app.theme.clone();
    let project = app.player.project().clone();
    let row = |ui: &mut egui::Ui, k: &str, v: String| crate::widgets::value_row(ui, &theme, k, v);
    if let Some(z) = crate::zoom_ui::selected(&project, &app.selection).cloned() {
        crate::zoom_ui::properties(app, ui, &z);
        return;
    }
    if let Some(b) = crate::blur_ui::selected(&project, &app.selection).cloned() {
        crate::blur_ui::properties(app, ui, &b);
        return;
    }
    if let Some(b) = crate::shake_ui::selected(&project, &app.selection).cloned() {
        crate::shake_ui::properties(app, ui, &b);
        return;
    }
    let transitions = crate::transition_ui::selected(&project, &app.selection);
    if !transitions.is_empty() {
        crate::transition_ui::properties(app, ui, &transitions);
        return;
    }
    let first = app.selection.iter().next().copied();
    if app.selection.len() > 1 {
        let n = app.selection.len();
        ui.label(RichText::new(format!("{n} clips selected")).size(crate::style::TEXT_SMALL).color(r.text_hint));
    }
    match first.and_then(|id| project.clip(id)) {
        Some((track, clip)) => {
            let source = project.source(clip.source);
            let title = if clip.is_text() {
                "Text"
            } else if clip.is_shape() {
                "Shape"
            } else {
                source.map_or("missing", |s| s.name.as_str())
            };
            ui.label(RichText::new(title).color(r.text).font(crate::style::semibold(crate::style::TEXT_BODY)));
            crate::widgets::section(ui, &theme, "Clip");
            row(ui, "Track", track.name.clone());
            row(
                ui,
                "Stream",
                match clip.stream {
                    StreamRef::Video => "video".into(),
                    StreamRef::Audio(i) => format!("audio #{i}"),
                    StreamRef::Text => "text".into(),
                    StreamRef::Shape => "shape".into(),
                },
            );
            row(ui, "Start", clip.start.to_string());
            row(ui, "End", clip.end().to_string());
            row(ui, "Duration", clip.duration.to_string());
            if !clip.is_synthetic() {
                row(ui, "Source in", clip.source_in.to_string());
                row(ui, "Source out", clip.source_end().to_string());
            }
            if clip.link.is_some() {
                row(ui, "Linked", "yes".into());
            }
            // Audio first: volume and fades are what is adjusted most.
            let targets = audio_targets(&project, &app.selection);
            if !targets.is_empty() {
                audio_section(app, ui, &project, &targets);
            }
            if clip.stream == StreamRef::Video
                && let Some(change) = crate::transition_ui::clip_rows(ui, &theme, &project, clip.id)
            {
                app.apply_row_change(change);
            }
            if !project.is_still(clip) {
                speed_controls(app, ui, &project, clip);
                if let Some(id) = clip.ramp {
                    crate::ramp_ui::properties(app, ui, &project, id);
                } else if !clip.is_text()
                    && ui
                        .button("Speed ramp…")
                        .on_hover_text("Ease the speed in and out inside this clip (Shift+R)")
                        .clicked()
                {
                    crate::ramp_ui::open(app);
                }
            }
            if clip.is_text() {
                crate::text_props::show(app, ui, clip);
            }
            if clip.is_shape() {
                crate::shape_props::show(app, ui, clip);
            }
            if matches!(clip.stream, StreamRef::Video | StreamRef::Text) {
                crate::widgets::section_with(
                    ui,
                    &theme,
                    "Transform",
                    "Drag on the preview to move; drag a corner to resize.",
                    |ui| {
                        let reset = crate::widgets::add_button_enabled(
                            ui,
                            !clip.transform.is_identity(),
                            egui::Button::new("Reset").small(),
                        );
                        if reset.on_hover_text("Fit the frame, centred, opaque").clicked() {
                            let id = clip.id;
                            app.edit("Reset transform", |p| p.set_transform(id, void_core::Transform::IDENTITY));
                        }
                    },
                );
                let t = clip.transform;
                // Percent fields: position as % of the frame, scale and opacity as %.
                let mut v = [t.x * 100.0, t.y * 100.0, t.scale * 100.0, t.opacity * 100.0];
                let fields: [(&str, std::ops::RangeInclusive<f32>, f32); 4] = [
                    ("X", -400.0..=400.0, 0.5),
                    ("Y", -400.0..=400.0, 0.5),
                    ("Scale", void_core::Transform::MIN_SCALE * 100.0..=void_core::Transform::MAX_SCALE * 100.0, 0.5),
                    ("Opacity", 0.0..=100.0, 0.5),
                ];
                let mut live = None;
                let mut dragging = [false; 2];
                for (i, (label, range, speed)) in fields.into_iter().enumerate() {
                    ui.horizontal(|ui| {
                        crate::widgets::row_label(ui, label, r.text_hint);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let resp = crate::widgets::field(
                                ui,
                                egui::DragValue::new(&mut v[i])
                                    .range(range)
                                    .speed(speed)
                                    .fixed_decimals(1)
                                    .suffix(" %"),
                            );
                            if resp.changed() || resp.drag_stopped() || resp.lost_focus() {
                                live = Some(!resp.dragged() && !resp.has_focus());
                            }
                            if i < 2 && resp.dragged() {
                                dragging[i] = true;
                            }
                        });
                    });
                }
                if let Some(done) = live {
                    let mut p = (*project).clone();
                    let mut nt = void_core::Transform {
                        x: v[0] / 100.0,
                        y: v[1] / 100.0,
                        scale: v[2] / 100.0,
                        opacity: v[3] / 100.0,
                    };
                    p.set_transform(clip.id, nt);
                    // Dragging X / Y snaps to the smart guides like a drag on the preview.
                    if (dragging[0] || dragging[1])
                        && crate::preview_handles::guides_on(&app.settings, ui)
                        && let Some(r) = crate::preview_handles::visible_frac(&app.player, &p, clip.id)
                    {
                        let at = app.player.picture_time();
                        let targets = crate::preview_handles::guide_targets(app, &project, at, Some(clip.id));
                        let snap = crate::guides::Snapper::with_threshold(targets, crate::guides::FIELD_SNAP, true);
                        nt = crate::preview_handles::snap_fields(&snap, nt, r, dragging);
                        p.set_transform(clip.id, nt);
                    }
                    app.apply_live("Transform", p, done);
                }
            }
            if clip.stream == StreamRef::Video {
                crate::crop_props::show(app, ui, clip);
                crate::fill_props::show(app, ui, clip);
                crate::key_props::show(app, ui, clip);
                crate::color_props::show(app, ui, clip);
                crate::effects_props::show(app, ui, clip);
            }
            if let Some(params) = crate::bleep::clip_params(app, clip) {
                crate::bleep::properties(app, ui, clip, params);
            }
        }
        None => {
            ui.label(RichText::new("Nothing selected").size(crate::style::TEXT_SMALL).color(r.text_hint));
            crate::widgets::section(ui, &theme, "Project");
            row(ui, "Format", format!("{}×{} @ {} fps", project.width, project.height, project.frame_rate));
            row(ui, "Duration", project.duration().to_string());
            ui.add_space(crate::style::S2);
            ui.horizontal(|ui| {
                if crate::widgets::button(ui, "Project settings…").on_hover_text("Resolution and frame rate").clicked()
                {
                    app.windows.new_project.open_settings(project.width, project.height, project.frame_rate);
                }
                if crate::widgets::button(ui, "Close project")
                    .on_hover_text("Back to the start screen (asks to save first)")
                    .clicked()
                {
                    let ctx = ui.ctx().clone();
                    app.request(crate::session::Pending::Close, &ctx);
                }
            });
            crate::ducking_ui::properties(app, ui);
            crate::markers_ui::properties(app, ui);
            crate::widgets::section_with(ui, &theme, "Defaults", "", |ui| {
                if crate::widgets::small_button(ui, "All settings…")
                    .on_hover_text(tip(
                        &app.keymap,
                        "Every setting, in the Preferences window",
                        crate::keymap::Action::Preferences,
                    ))
                    .clicked()
                {
                    app.windows.prefs.open = true;
                }
            });
            crate::widgets::prop_row(ui, &theme, "Image length", |ui| {
                let mut secs = app.settings.image_seconds;
                let resp = crate::widgets::field(
                    ui,
                    egui::DragValue::new(&mut secs).range(0.1..=3600.0).speed(0.1).suffix(" s"),
                );
                if resp.changed() {
                    app.settings.image_seconds = secs;
                }
                if resp.drag_stopped() || resp.lost_focus() {
                    app.settings.save();
                }
                resp.on_hover_text(
                    "Length of still images when placed on the timeline (drag a clip's edge to change one)",
                );
            });
            crate::widgets::prop_row(ui, &theme, "Transition", |ui| {
                let mut secs = app.settings.transition_seconds;
                let resp = crate::widgets::field(
                    ui,
                    egui::DragValue::new(&mut secs)
                        .range(0.05..=void_core::MAX_TRANSITION_SECONDS)
                        .speed(0.01)
                        .fixed_decimals(2)
                        .suffix(" s"),
                );
                if resp.changed() {
                    app.settings.transition_seconds = secs;
                }
                if resp.drag_stopped() || resp.lost_focus() {
                    app.settings.save();
                }
                resp.on_hover_text("Length of a new transition (Ctrl+D, or right-click a cut on the timeline)");
            });
            crate::widgets::section(ui, &theme, "Proxy quality");
            let current = app.jobs.proxies.resolution();
            let mut chosen = current;
            let options = void_engine::ProxyResolution::ALL.map(|res| (res, res.label()));
            crate::widgets::segmented(ui, &theme, &mut chosen, &options);
            crate::widgets::hint(
                ui,
                &theme,
                format!("Used while scrubbing. Cache: {:.1} GB", proxy_cache_bytes(&app.jobs, ui) as f64 / 1e9),
            );
            if chosen != current {
                app.set_proxy_resolution(chosen);
            }
        }
    }
}

/// Size of the proxy cache on disk. Listing the folder costs about 0.1 ms, so
/// the number is refreshed once a second, not on every frame.
fn proxy_cache_bytes(jobs: &crate::state::Background, ui: &egui::Ui) -> u64 {
    let id = egui::Id::unique("proxy-cache-bytes");
    let now = ui.input(|i| i.time);
    if let Some((at, bytes)) = ui.data(|d| d.get_temp::<(f64, u64)>(id))
        && now - at < 1.0
    {
        return bytes;
    }
    let bytes = jobs.proxies.cache_bytes();
    ui.data_mut(|d| d.insert_temp(id, (now, bytes)));
    bytes
}

/// "Split at playhead (S)": a tooltip with the action's first key binding.
/// Tooltip of the Bleep button: both of its shortcuts.
pub(crate) fn bleep_tip(keymap: &crate::keymap::Keymap) -> String {
    use crate::keymap::Action;
    format!(
        "{}; {}",
        tip(keymap, "Add a bleep tone at the playhead", Action::AddBleep),
        tip(keymap, "bleep the selection", Action::BleepSelection)
    )
}

pub(crate) fn tip(keymap: &crate::keymap::Keymap, text: &str, action: crate::keymap::Action) -> String {
    match keymap.bindings(action).first() {
        Some(b) => format!("{text} ({})", b.label()),
        None => text.to_string(),
    }
}

/// Top bar: the menus (every entry is an action from the registry, with its
/// first key binding), the project name, and Export at the right.
pub fn menu_bar(app: &mut EditorApp, ui: &mut egui::Ui) {
    use crate::keymap::Action;
    let ctx = ui.ctx().clone();
    let theme = app.theme.clone();
    let r = &theme.roles;
    let mut run: Option<Action> = None;
    let bar = ui.max_rect();
    // The custom title bar: the whole bar (its left margin included) moves
    // the window; the controls below are added after it, so they take their
    // own clicks.
    let custom = app.view.chrome.custom();
    if custom {
        let full = bar.with_min_x(bar.min.x - crate::style::S8);
        crate::titlebar::drag_area(&mut app.view.chrome, ui, full);
    }
    let focus = if custom { crate::titlebar::focus(ui, &app.view.chrome) } else { 1.0 };
    // One menu entry; `None` is a separator.
    let entries = |ui: &mut egui::Ui, app: &EditorApp, run: &mut Option<Action>, items: &[Option<(Action, &str)>]| {
        for item in items {
            let Some((action, text)) = *item else {
                ui.separator();
                continue;
            };
            let shortcut = app.keymap.bindings(action).first().map(|b| b.label()).unwrap_or_default();
            if crate::widgets::add_button(ui, egui::Button::new(text).shortcut_text(shortcut)).clicked() {
                *run = Some(action);
                ui.close();
            }
        }
    };
    ui.horizontal_centered(|ui| {
        if custom {
            crate::titlebar::mark(ui, focus);
        }
        if focus < 1.0 {
            // An unfocused window's menu titles step back with its name.
            ui.visuals_mut().override_text_color = Some(crate::theme::mix(r.text_hint, r.text, focus));
        }
        egui::MenuBar::new().ui(ui, |ui| {
            if crate::looks::is_own() {
                // Room for the hover capsule round each title.
                ui.spacing_mut().button_padding.x = 8.0;
                ui.spacing_mut().item_spacing.x = 1.0;
            }
            crate::widgets::menu_button(ui, "File", |ui| {
                entries(
                    ui,
                    app,
                    &mut run,
                    &[
                        Some((Action::NewProject, "New project…")),
                        Some((Action::Templates, "New from template…")),
                        Some((Action::OpenProject, "Open project…")),
                        Some((Action::Save, "Save")),
                        Some((Action::SaveAs, "Save as…")),
                        Some((Action::SaveTemplate, "Save as template…")),
                        Some((Action::VersionHistory, "Version history…")),
                        None,
                        Some((Action::Import, "Import media…")),
                        Some((Action::Export, "Export…")),
                        Some((Action::SaveFrame, "Save frame as PNG…")),
                        None,
                        Some((Action::Preferences, "Preferences…")),
                        None,
                        Some((Action::CloseProject, "Close project")),
                    ],
                );
            });
            crate::widgets::menu_button(ui, "Edit", |ui| {
                entries(
                    ui,
                    app,
                    &mut run,
                    &[
                        Some((Action::Undo, "Undo")),
                        Some((Action::Redo, "Redo")),
                        Some((Action::ToggleHistory, "Undo history…")),
                        None,
                        Some((Action::Split, "Split at playhead")),
                        Some((Action::FreezeFrame, "Freeze frame…")),
                        Some((Action::RippleTrimStart, "Ripple-trim start to playhead")),
                        Some((Action::RippleTrimEnd, "Ripple-trim end to playhead")),
                        Some((Action::Delete, "Delete")),
                        Some((Action::RippleDelete, "Ripple delete")),
                        None,
                        Some((Action::CopyClips, "Copy shapes / text")),
                        Some((Action::PasteClips, "Paste")),
                        Some((Action::DuplicateClips, "Duplicate")),
                        None,
                        Some((Action::CopyColor, "Copy color")),
                        Some((Action::PasteColor, "Paste color")),
                        Some((Action::ToggleColorBypass, "Color before / after")),
                        Some((Action::CopyEffects, "Copy effects")),
                        Some((Action::PasteEffects, "Paste effects")),
                        None,
                        Some((Action::RemoveSilence, "Remove silence…")),
                        None,
                        Some((Action::SelectAll, "Select all")),
                        Some((Action::Deselect, "Deselect")),
                        Some((Action::KeymapPresets, "Keyboard presets…")),
                        None,
                        Some((Action::SaveFrame, "Save frame as PNG…")),
                        None,
                        Some((Action::AddMarker, "Add marker")),
                        Some((Action::NextMarker, "Next marker")),
                        Some((Action::PrevMarker, "Previous marker")),
                        None,
                        Some((Action::MarkIn, "Mark in")),
                        Some((Action::MarkOut, "Mark out")),
                        Some((Action::ClearMarks, "Clear in/out")),
                    ],
                );
                ui.separator();
                crate::widgets::submenu(ui, "Add", |ui| {
                    entries(
                        ui,
                        app,
                        &mut run,
                        &[
                            Some((Action::AddText, "Text")),
                            Some((Action::AddShape, "Shape")),
                            Some((Action::AddTransition, "Transition")),
                            Some((Action::AddZoom, "Zoom block")),
                            Some((Action::RecordCamera, "Record camera")),
                            Some((Action::AddBlur, "Blur block")),
                            Some((Action::AddShake, "Shake block")),
                            None,
                            Some((Action::TextToSpeech, "Text to speech…")),
                            Some((Action::AddBleep, "Bleep…")),
                            Some((Action::BleepSelection, "Bleep selection")),
                            Some((Action::GenerateCaptions, "Captions…")),
                            Some((Action::RemoveCaptions, "Remove captions")),
                        ],
                    );
                });
                crate::widgets::submenu(ui, "Clip", |ui| {
                    entries(
                        ui,
                        app,
                        &mut run,
                        &[
                            Some((Action::SpeedUp, "Faster")),
                            Some((Action::SpeedDown, "Slower")),
                            Some((Action::SpeedReset, "Normal speed")),
                            Some((Action::ToggleKeepPitch, "Keep pitch on / off")),
                            Some((Action::SpeedRamp, "Speed ramp…")),
                            Some((Action::RemoveRamp, "Remove speed ramp")),
                            None,
                            Some((Action::ToggleReverse, "Reverse on / off")),
                            Some((Action::ToggleReverseAlone, "Reverse this clip only")),
                            None,
                            Some((Action::ToggleChromaKey, "Chroma key on / off")),
                        ],
                    );
                });
            });
            crate::widgets::menu_button(ui, "View", |ui| {
                entries(
                    ui,
                    app,
                    &mut run,
                    &[
                        Some((Action::ZoomIn, "Zoom timeline in")),
                        Some((Action::ZoomOut, "Zoom timeline out")),
                        Some((Action::ZoomFit, "Fit timeline")),
                        None,
                        Some((Action::TracksTaller, "Taller tracks")),
                        Some((Action::TracksShorter, "Shorter tracks")),
                        Some((Action::TracksNormal, "Normal track height")),
                        None,
                        Some((Action::ToggleSnap, "Snapping on / off")),
                        Some((Action::ToggleProxies, "Proxies on / off")),
                        Some((Action::ToggleAudioScrub, "Audio while scrubbing on / off")),
                        Some((Action::ToggleZoomEditView, "Zoom: edit focus / review")),
                        None,
                        Some((Action::ToggleQueue, "Render queue…")),
                        Some((Action::ToggleStats, "Performance overlay")),
                        Some((Action::ResetStats, "Reset performance counters")),
                        Some((Action::ReloadTheme, "Reload theme and keymap")),
                    ],
                );
            });
            crate::widgets::menu_button(ui, "Help", |ui| {
                entries(
                    ui,
                    app,
                    &mut run,
                    &[
                        Some((Action::CheatSheet, "Keyboard shortcuts")),
                        Some((Action::KeymapPresets, "Keyboard presets…")),
                        None,
                        Some((Action::WelcomeTour, "Replay welcome tour")),
                        Some((Action::ReportBug, "Report a bug…")),
                    ],
                );
            });
        });
        // Export and the window buttons, right to left from the bar's own
        // right edge. Not after the cursor: the menu bar takes the row's
        // whole width, which left the cursor one item spacing (6 pt) past the
        // window's edge, so the window buttons hung 6 pt outside the window
        // (the close button's red cut narrow, its cross off centre, its
        // corner pixels out of reach).
        let right = egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::right_to_left(egui::Align::Center));
        ui.scope_builder(right, |ui| {
            if custom {
                ui.scope(|ui| crate::titlebar::window_buttons(&app.view.chrome, ui, &theme, focus));
                ui.add_space(crate::style::S8);
            }
            let exporting = app.export.dialog.busy();
            let text = if exporting { "Exporting…" } else { "Export" };
            let export = crate::widgets::primary_button(ui, &theme, text);
            app.windows.onboarding.rects.export = Some(export.rect);
            let export = export.on_hover_ui(|ui| {
                ui.label(tip(&app.keymap, "Export the timeline", Action::Export));
            });
            if export.clicked() {
                run = Some(Action::Export);
            }
        });
    });
    // The project's name, centred in the bar; a dot while it has unsaved changes.
    // An unfocused window's name and dot step back (custom title bar).
    let name = app.session.name();
    let painter = ui.painter_at(bar);
    let ink = crate::theme::mix(r.text_hint, r.text_secondary, focus);
    let galley = painter.layout_no_wrap(name, egui::FontId::proportional(crate::style::TEXT_BODY), ink);
    let ppp = ui.ctx().pixels_per_point();
    let at = bar.center() - galley.size() / 2.0;
    let at = egui::pos2(crate::pixels::round(at.x, ppp), crate::pixels::round(at.y, ppp));
    let dot = egui::pos2(at.x + galley.size().x + 7.0, bar.center().y);
    painter.galley(at, galley, ink);
    // The unsaved-changes dot fades in and out rather than blinking.
    let dirty = crate::design::motion::ease(
        ui.ctx(),
        egui::Id::unique("void-title-dirty"),
        app.session.dirty() as u8 as f32,
        crate::design::tokens::dur::HOVER,
        crate::design::tokens::Easing::STANDARD,
    );
    if dirty > 0.0 {
        painter.circle_filled(dot, 2.5, crate::theme::mix(r.text_hint, r.accent, focus).gamma_multiply(dirty));
    }
    if let Some(action) = run {
        app.run(action, &ctx);
    }
}

/// The bar between preview and timeline: edit tools at the left, transport
/// and timecode in the middle, toggles and the master meter at the right.
/// Every button runs an action from the registry.
pub fn tool_bar(app: &mut EditorApp, ui: &mut egui::Ui) {
    use crate::icons::Icon;
    use crate::keymap::Action;
    use crate::widgets::{icon_button, icon_toggle};
    let ctx = ui.ctx().clone();
    let theme = app.theme.clone();
    let r = &theme.roles;
    let mut run: Option<Action> = None;
    let bar = ui.max_rect();
    let group = |ui: &mut egui::Ui, rect: egui::Rect, layout: egui::Layout, add: &mut dyn FnMut(&mut egui::Ui)| {
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect).layout(layout), |ui| {
            ui.spacing_mut().item_spacing.x = crate::style::S2;
            add(ui)
        });
    };
    // A thin divider between tool groups: 16 px high, 6 px clear on each side
    // (with the 2 px button gap), on a whole pixel column.
    let gap = |ui: &mut egui::Ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(crate::style::S8, 16.0), Sense::hover());
        let x = ui.painter().round_to_pixel_center(rect.center().x);
        ui.painter().vline(x, rect.y_range(), egui::Stroke::new(1.0, r.border));
    };

    // Left: edit tools.
    let mut tools_end = bar.left();
    group(ui, bar, egui::Layout::left_to_right(egui::Align::Center), &mut |ui| {
        let tools = [
            (Icon::Split, "Split at playhead", Action::Split),
            (Icon::Trash, "Delete (leaves a gap)", Action::Delete),
            (Icon::RippleDelete, "Ripple delete (closes the gap)", Action::RippleDelete),
        ];
        for (icon, text, action) in tools {
            if icon_button(ui, &theme, icon, || tip(&app.keymap, text, action)).clicked() {
                run = Some(action);
            }
        }
        gap(ui);
        let add = [
            (Icon::Transition, "Add a transition", Action::AddTransition),
            (Icon::Zoom, "Add a zoom block", Action::AddZoom),
            (Icon::Blur, "Add a blur block", Action::AddBlur),
            (Icon::Shake, "Add a shake block (impact) at the playhead", Action::AddShake),
        ];
        for (icon, text, action) in add {
            if icon_button(ui, &theme, icon, || tip(&app.keymap, text, action)).clicked() {
                run = Some(action);
            }
        }
        gap(ui);
        // Things made in the app rather than imported.
        let make = [
            (Icon::Text, "Add text at the playhead", Action::AddText),
            (Icon::Shape, "Add a shape or callout at the playhead", Action::AddShape),
            (Icon::Speech, "Text to speech at the playhead", Action::TextToSpeech),
            (Icon::Captions, "Generate captions from an audio track", Action::GenerateCaptions),
            (Icon::Silence, "Remove silence from audio", Action::RemoveSilence),
        ];
        for (icon, text, action) in make {
            if icon_button(ui, &theme, icon, || tip(&app.keymap, text, action)).clicked() {
                run = Some(action);
            }
        }
        if icon_button(ui, &theme, Icon::Bleep, || bleep_tip(&app.keymap)).clicked() {
            run = Some(Action::AddBleep);
        }
        tools_end = ui.min_rect().right();
    });

    // Right: toggles and the master meter.
    let mut toggles_start = bar.right();
    group(ui, bar, egui::Layout::right_to_left(egui::Align::Center), &mut |ui| {
        let levels = app.player.levels();
        app.panels.meter.update(levels, ui.input(|i| i.stable_dt));
        meter(ui, r, &app.panels.meter);
        if app.player.is_playing() || app.panels.meter.active() {
            ui.ctx().request_repaint();
        }
        ui.add_space(crate::style::S6);
        if icon_button(ui, &theme, Icon::Keyboard, || tip(&app.keymap, "Keyboard shortcuts", Action::CheatSheet))
            .clicked()
        {
            run = Some(Action::CheatSheet);
        }
        gap(ui);
        let scrub = || tip(&app.keymap, "Play audio snippets while scrubbing", Action::ToggleAudioScrub);
        if icon_toggle(ui, &theme, Icon::Audio, app.player.audio_scrub(), scrub).clicked() {
            run = Some(Action::ToggleAudioScrub);
        }
        let proxies = || tip(&app.keymap, "Use proxies for playback and scrubbing", Action::ToggleProxies);
        if icon_toggle(ui, &theme, Icon::Proxy, app.jobs.use_proxies, proxies).clicked() {
            run = Some(Action::ToggleProxies);
        }
        if icon_toggle(ui, &theme, Icon::Snap, app.view.snapping, || tip(&app.keymap, "Snapping", Action::ToggleSnap))
            .clicked()
        {
            run = Some(Action::ToggleSnap);
        }
        let guides = || tip(&app.keymap, "Smart guides on the preview (hold Alt to skip)", Action::ToggleGuides);
        if icon_toggle(ui, &theme, Icon::Guides, app.settings.smart_guides, guides).clicked() {
            run = Some(Action::ToggleGuides);
        }
        gap(ui);
        if icon_button(ui, &theme, Icon::Fit, || tip(&app.keymap, "Fit the timeline", Action::ZoomFit)).clicked() {
            run = Some(Action::ZoomFit);
        }
        toggles_start = ui.min_rect().left();
    });

    // Middle: transport and the clock. The clock sits at a fixed place so its
    // digits don't shift the buttons.
    let wide = bar.width() >= 980.0;
    let middle_w = if wide { 400.0 } else { 250.0 };
    let mut middle = egui::Rect::from_center_size(bar.center(), egui::vec2(middle_w, bar.height()));
    // In a narrow window (or with a look's larger buttons) the middle gives way to the tools.
    let push = (tools_end + crate::style::S8 - middle.left()).max(0.0);
    middle = middle.translate(egui::vec2(push, 0.0));
    group(ui, middle, egui::Layout::left_to_right(egui::Align::Center), &mut |ui| {
        let playing = app.player.is_playing();
        let buttons = [
            (Icon::PrevEdit, "Previous edit point", Action::PrevEdit),
            (Icon::StepBack, "Previous frame", Action::StepBack),
            (if playing { Icon::Pause } else { Icon::Play }, if playing { "Pause" } else { "Play" }, Action::PlayPause),
            (Icon::StepForward, "Next frame", Action::StepForward),
            (Icon::NextEdit, "Next edit point", Action::NextEdit),
        ];
        for (icon, text, action) in buttons {
            if icon_button(ui, &theme, icon, || tip(&app.keymap, text, action)).clicked() {
                run = Some(action);
            }
        }
        ui.add_space(crate::style::S6);
        let fps = app.player.frame_rate();
        let pos = app.player.position();
        clock(ui, &theme, &pos.to_string());
        // The length and the frame number, as far as there is room before the toggles.
        if wide {
            let small = crate::style::mono(crate::style::TEXT_SMALL);
            let notes = [
                (crate::style::S2, format!("/ {}", app.player.duration())),
                (crate::style::S4, format!("frame {}", pos.to_frame(fps))),
            ];
            for (space, text) in notes {
                let galley = ui.painter().layout_no_wrap(text, small.clone(), r.text_hint);
                if ui.cursor().left() + space + galley.size().x + crate::style::S8 > toggles_start {
                    break;
                }
                ui.add_space(space);
                ui.label(galley);
            }
        }
    });
    if let Some(action) = run {
        app.run(action, &ctx);
    }
}

/// The transport clock: the playhead time in the mono timecode face, in a
/// sunken well as wide as its widest value, so the digits never move the
/// controls around it.
fn clock(ui: &mut egui::Ui, theme: &crate::theme::Theme, time: &str) {
    let r = &theme.roles;
    let font = crate::style::mono(crate::style::TEXT_TITLE);
    let galley = ui.painter().layout_no_wrap(time.to_owned(), font, r.text);
    // Every digit of the mono face has the same advance: size the well for a 2-digit hour.
    let digit = ui.fonts_mut(|f| f.glyph_width(&crate::style::mono(crate::style::TEXT_TITLE), '0'));
    let width = (digit * "00:00:00.000".len() as f32).max(galley.size().x) + 2.0 * crate::style::S8;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, crate::style::control_h()), Sense::hover());
    let p = ui.painter();
    p.rect(rect, crate::style::RADIUS, r.field, egui::Stroke::new(1.0, r.border_subtle), egui::StrokeKind::Inside);
    let at = egui::pos2(rect.left() + crate::style::S8, rect.center().y - galley.size().y / 2.0);
    p.galley(at, galley, r.text);
}

/// Bottom line of the window: the last status message at the left; export
/// and proxy progress and the project's format at the right.
pub fn status_bar(app: &mut EditorApp, ui: &mut egui::Ui) {
    let theme = app.theme.clone();
    let r = &theme.roles;
    let small = |text: String, color| RichText::new(text).size(crate::style::TEXT_SMALL).color(color);
    ui.horizontal_centered(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let p = &app.project;
            ui.label(small(format!("{}×{} · {} fps", p.width, p.height, p.frame_rate), r.text_hint));
            if let Some(release) = crate::update::notice(&app.settings) {
                // Quiet: a link to the update pop-up and a way to hide it.
                let hide =
                    crate::icons::button(ui, crate::icons::Icon::Close, 16.0, r.text_hint, r.text, "Hide this notice");
                if hide.clicked() {
                    app.settings.update_dismissed = release.tag.clone();
                    app.settings.save();
                }
                let text = crate::update_ui::status_line(app).unwrap_or(format!("Update available: {}", release.tag));
                if ui.link(small(text, r.accent)).on_hover_text("Show the update").clicked() {
                    crate::update_ui::open(app);
                }
            }
            if let Some(line) = proxy_summary(&app.project, &app.jobs) {
                ui.label(small(line, r.proxy_building));
            }
            if let Some(line) = app.export.queue.chip() {
                // Compact: the window has the details.
                let color = if app.export.queue.held() { r.warning } else { r.accent };
                if ui.link(small(line, color)).on_hover_text("Show the render queue").clicked() {
                    app.export.show_queue = !app.export.show_queue;
                }
                if app.export.queue.running() {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
                }
            }
            if let Some(line) = crate::export_ui::status_line(&app.export, ui.ctx().input(|i| i.time)) {
                if ui.link(small(line, r.accent)).on_hover_text("Show export").clicked() {
                    app.export.dialog.open = true;
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            }
            // The status message fills what is left; a new message fades in.
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if let Some(status) = &app.status {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    status.hash(&mut h);
                    let id = egui::Id::unique("status-message");
                    let fade = crate::design::motion::fade_on_change(ui.ctx(), id, h.finish());
                    if fade < 1.0 {
                        ui.multiply_opacity(fade);
                    }
                    let line = status.lines().next().unwrap_or_default().to_string();
                    ui.add(egui::Label::new(small(line, r.text_hint)).truncate()).on_hover_text(status);
                }
            });
        });
    });
}

/// "proxies 42%" while any proxy is being built or waits its turn.
fn proxy_summary(project: &void_core::Project, jobs: &crate::state::Background) -> Option<String> {
    use void_engine::ProxyStatus;
    let (mut building, mut waiting) = (None, 0);
    for s in &project.sources {
        match jobs.proxies.status(s.id) {
            Some(ProxyStatus::Building(p)) => building = Some(p),
            Some(ProxyStatus::Queued) => waiting += 1,
            _ => {}
        }
    }
    match (building, waiting) {
        (Some(p), 0) => Some(format!("proxy {:.0}%", p * 100.0)),
        (Some(p), n) => Some(format!("proxy {:.0}% · {n} queued", p * 100.0)),
        (None, 0) => None,
        (None, n) => Some(format!("{n} proxies queued")),
    }
}

/// Master meter display state: falling bars, peak hold, clip light.
pub struct MeterState {
    level: [f32; 2],
    hold: [(f32, f32); 2],
    clip_until: f32,
    now: f32,
}

impl Default for MeterState {
    /// Silent: the bars start empty (a 0 dB start showed full bars that fell
    /// for three seconds after launch, repainting meanwhile).
    fn default() -> Self {
        Self { level: [METER_FLOOR_DB; 2], hold: [(METER_FLOOR_DB, 0.0); 2], clip_until: 0.0, now: 0.0 }
    }
}

/// Meter range (dBFS).
const METER_FLOOR_DB: f32 = -60.0;

impl MeterState {
    /// Feed the levels being heard; `dt` seconds since the last frame.
    pub fn update(&mut self, levels: void_engine::MixLevels, dt: f32) {
        self.now += dt;
        for c in 0..2 {
            let db = void_audio::mix::gain_to_db(levels.peaks[c].min(1.0)).max(METER_FLOOR_DB);
            // Instant attack, ~20 dB/s fall.
            self.level[c] = db.max(self.level[c].max(METER_FLOOR_DB) - 20.0 * dt);
            if self.level[c] >= self.hold[c].0 || self.now > self.hold[c].1 {
                self.hold[c] = (self.level[c], self.now + 1.0);
            }
        }
        if levels.clipped {
            self.clip_until = self.now + 1.5;
        }
    }

    /// Still animating (falling bars, held peaks).
    pub fn active(&self) -> bool {
        self.level.iter().any(|&l| l > METER_FLOOR_DB + 0.5) || self.now < self.clip_until
    }
}

/// Two thin horizontal bars (L/R), dB scale, peak-hold ticks and a clip light.
fn meter(ui: &mut egui::Ui, r: &crate::theme::Roles, m: &MeterState) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(120.0, 16.0), Sense::hover());
    let p = ui.painter();
    // A control's resting fill is white on the light looks' panels.
    let track = if crate::looks::is_light() { r.border_subtle } else { r.widget };
    let clip_light = egui::Rect::from_min_size(egui::pos2(rect.right() - 6.0, rect.top() + 2.0), egui::vec2(6.0, 12.0));
    p.rect_filled(clip_light, 1.0, if m.now < m.clip_until { r.danger } else { track });
    let bars = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right() - 10.0, rect.bottom()));
    let frac = |db: f32| ((db - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0);
    for c in 0..2 {
        let row = egui::Rect::from_min_size(
            egui::pos2(bars.left(), bars.top() + 2.0 + c as f32 * 7.0),
            egui::vec2(bars.width(), 5.0),
        );
        p.rect_filled(row, 1.0, track);
        let db = m.level[c];
        let color = if db > -6.0 { r.warning } else { r.success };
        let fill = egui::Rect::from_min_size(row.min, egui::vec2(row.width() * frac(db), row.height()));
        p.rect_filled(fill, 1.0, color);
        let hx = row.left() + row.width() * frac(m.hold[c].0);
        if m.hold[c].0 > METER_FLOOR_DB + 0.5 {
            p.line_segment([egui::pos2(hx, row.top()), egui::pos2(hx, row.bottom())], egui::Stroke::new(1.5, r.text));
        }
    }
    resp.on_hover_text(format!("Master  L {:.1} dB  R {:.1} dB  (red light: clipping)", m.level[0], m.level[1]));
}

/// "Delete track V2 and its N clips?" Shown while a track deletion waits.
pub fn delete_track_prompt(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(id) = app.windows.pending_track_delete else { return };
    let Some(track) = app.project.track(id) else {
        app.windows.pending_track_delete = None;
        return;
    };
    let (name, clips) = (track.name.clone(), track.clips.len());
    let r = app.theme.roles.clone();
    let mut choice = None;
    crate::widgets::modal(ctx, egui::Id::unique("delete-track")).show(ctx, |ui| {
        ui.set_max_width(380.0);
        crate::widgets::dialog_title(ui, &app.theme.clone(), &format!("Delete track {name}?"));
        ui.label(
            RichText::new(format!(
                "It has {clips} clip{}; they're deleted with it (Ctrl+Z undoes it).",
                if clips == 1 { "" } else { "s" }
            ))
            .color(r.text_hint),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if crate::widgets::danger_button(ui, &app.theme.clone(), &format!("Delete {name} and its clips")).clicked()
            {
                choice = Some(true);
            }
            let cancel = crate::widgets::button(ui, "Cancel");
            if ui.memory(|m| m.focused().is_none()) {
                cancel.request_focus();
            }
            if cancel.clicked() {
                choice = Some(false);
            }
        });
    });
    match choice {
        Some(true) => {
            app.windows.pending_track_delete = None;
            app.delete_track(id);
        }
        Some(false) => app.windows.pending_track_delete = None,
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{Project, Rational, Source, SourceAudio, SourceVideo, Time};

    fn video_with_audio() -> (Project, Vec<void_core::ClipId>) {
        let mut p = Project::default();
        let src = p.add_source(Source {
            id: 0,
            path: "x.mp4".into(),
            name: "x".into(),
            duration: Time::from_seconds(10.0),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: Rational::new(60, 1),
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: vec![
                SourceAudio { stream: 1, channels: 2, sample_rate: 48000, title: None },
                SourceAudio { stream: 2, channels: 2, sample_rate: 48000, title: None },
            ],
            fingerprint: None,
        });
        let ids = p.append_source(src);
        (p, ids)
    }

    #[test]
    fn the_meter_rests_empty_and_requests_no_repaint() {
        let m = super::MeterState::default();
        assert!(!m.active(), "a fresh meter shows silence and does not animate");
    }

    /// The volume control must be reachable from a video clip (its linked
    /// audio), from an audio clip, and never target video clips.
    #[test]
    fn audio_targets_cover_audio_and_the_audio_linked_to_video() {
        let (p, ids) = video_with_audio();
        let video = ids.iter().copied().find(|&i| p.clip(i).unwrap().1.stream == StreamRef::Video).unwrap();
        let audio: Vec<_> =
            ids.iter().copied().filter(|&i| matches!(p.clip(i).unwrap().1.stream, StreamRef::Audio(_))).collect();
        assert_eq!(audio.len(), 2);
        // Only the video clip selected (Alt-click): still both linked audio clips.
        let sel: std::collections::BTreeSet<_> = [video].into();
        assert_eq!(audio_targets(&p, &sel), audio);
        // One audio clip selected: its link group's audio.
        let sel: std::collections::BTreeSet<_> = [audio[0]].into();
        assert!(audio_targets(&p, &sel).contains(&audio[0]));
        // Nothing selected: nothing.
        assert!(audio_targets(&p, &Default::default()).is_empty());
        // Changing the volume of the targets lowers every one and leaves the video.
        let mut q = p.clone();
        let sel: std::collections::BTreeSet<_> = [video].into();
        assert!(q.set_clip_gain(&audio_targets(&q, &sel), -12.0));
        for &a in &audio {
            assert_eq!(q.clip(a).unwrap().1.gain_db, -12.0);
        }
        assert_eq!(q.clip(video).unwrap().1.gain_db, 0.0);
    }
}

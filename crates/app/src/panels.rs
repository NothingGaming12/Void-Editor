//! Side panels: media list, properties, transport bar.

use crate::app::EditorApp;
use egui::{RichText, Sense};
use void_core::{SourceId, StreamRef, Time};

fn heading(ui: &mut egui::Ui, app: &EditorApp, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).size(12.0).color(app.theme.roles.text_secondary).strong());
    ui.add_space(2.0);
}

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
fn media_thumb(ui: &mut egui::Ui, app: &EditorApp, s: &void_core::Source) {
    let r = &app.theme.roles;
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(64.0, 36.0), Sense::hover());
    ui.painter().rect_filled(rect, 3.0, r.letterbox);
    match &s.video {
        Some(v) => {
            let at = if v.kind == void_core::VideoKind::Video { Time(s.duration.0 / 16) } else { Time::ZERO };
            if let Some(tex) = app.thumbs.nearest(s.id, at) {
                let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0));
                ui.painter().image(tex, rect, uv, crate::theme::NO_TINT);
            }
        }
        None => crate::icons::paint(ui.painter(), rect.shrink(8.0), crate::icons::Icon::Audio, r.clip_audio),
    }
}

/// Imported files. Drag an item onto the timeline, or double-click to append.
pub fn media_list(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        heading(ui, app, "Media");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Import").on_hover_text("Import media (Ctrl+I)").clicked() {
                app.open_import_dialog();
            }
            if ui.button("Text").on_hover_text("Add a text clip at the playhead (T)").clicked() {
                app.add_text();
            }
            if ui.button("Speech").on_hover_text("Text to speech at the playhead (Shift+T)").clicked() {
                app.tts.open();
            }
            if ui.button("Captions").on_hover_text("Generate captions from an audio track (Ctrl+Shift+C)").clicked() {
                app.open_captions();
            }
            if ui
                .button("Bleep")
                .on_hover_text("Add a bleep tone at the playhead (Ctrl+Shift+B); Shift+B bleeps the selection")
                .clicked()
            {
                app.bleep.open();
            }
        });
    });
    ui.separator();
    if app.project.sources.is_empty() {
        ui.label(RichText::new("Drop files here or click Import.").color(app.theme.roles.text_hint));
        return;
    }
    let r = app.theme.roles.clone();
    let mut append: Option<SourceId> = None;
    let mut relink: Option<SourceId> = None;
    let mut remove: Option<SourceId> = None;
    let mut select: Option<SourceId> = None;
    let panel = ui.max_rect();
    egui::ScrollArea::vertical().show(ui, |ui| {
        for s in &app.project.sources {
            let id = ui.make_persistent_id(("media", s.id));
            let row = ui.horizontal(|ui| {
                let trash_w = 22.0;
                let resp = ui
                    .dnd_drag_source(id, s.id, |ui| {
                        ui.set_width(ui.available_width() - trash_w - ui.spacing().item_spacing.x);
                        ui.horizontal(|ui| {
                            media_thumb(ui, app, s);
                            ui.vertical(|ui| {
                                ui.add(egui::Label::new(RichText::new(&s.name).color(r.text)).truncate());
                                ui.add(
                                    egui::Label::new(RichText::new(media_info(s)).size(11.0).color(r.text_hint))
                                        .truncate(),
                                );
                                if app.offline.contains(&s.id) {
                                    ui.label(
                                        RichText::new("offline: file missing (right-click to relink)")
                                            .size(11.0)
                                            .color(r.danger),
                                    );
                                } else if let Some(v) =
                                    s.video.as_ref().filter(|v| v.kind == void_core::VideoKind::Video)
                                {
                                    proxy_line(
                                        ui,
                                        &r,
                                        app.proxies.status(s.id),
                                        void_engine::playback_risk(&v.codec, v.bit_rate, v.frame_rate.as_f64()),
                                    );
                                }
                            });
                        });
                    })
                    .response;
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
                resp
            });
            let resp = row.inner;
            let resp = ui.interact(resp.rect, id.with("click"), Sense::click());
            if app.media_selected == Some(s.id) {
                ui.painter().rect_stroke(
                    resp.rect.expand(2.0),
                    3.0,
                    egui::Stroke::new(1.0, r.accent),
                    egui::StrokeKind::Outside,
                );
            }
            let offline = app.offline.contains(&s.id);
            let has_proxy = s.video.as_ref().is_some_and(|v| v.kind == void_core::VideoKind::Video);
            resp.context_menu(|ui| {
                if offline && ui.button("Relink…").clicked() {
                    relink = Some(s.id);
                    ui.close();
                }
                if !offline && has_proxy {
                    if ui.button("Rebuild proxy").clicked() {
                        app.proxies.rebuild(s);
                        ui.close();
                    }
                    if ui.button("Delete proxy (play original)").clicked() {
                        app.proxies.delete(s);
                        ui.close();
                    }
                    ui.separator();
                }
                if ui.button(RichText::new("Remove from project").color(r.danger)).clicked() {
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
            ui.add_space(4.0);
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
        app.media_selected = Some(id);
    } else if ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !panel.contains(p))) {
        app.media_selected = None;
    }
    if let Some(id) = remove {
        app.request_remove_source(id);
    }
}

/// "Remove media used on the timeline?" Shown while a removal waits.
pub fn remove_media_prompt(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(id) = app.pending_remove else { return };
    let Some(source) = app.project.source(id) else {
        app.pending_remove = None;
        return;
    };
    let (name, clips) = (source.name.clone(), app.project.clips_using(id));
    let r = app.theme.roles.clone();
    let mut choice = None;
    egui::Modal::new(egui::Id::unique("remove-media")).show(ctx, |ui| {
        ui.set_max_width(400.0);
        ui.label(RichText::new(format!("Remove “{name}”?")).strong());
        ui.label(
            RichText::new(format!(
                "It's used by {clips} clip{} on the timeline. Removing the media removes those clips too (Ctrl+Z undoes it).",
                if clips == 1 { "" } else { "s" }
            ))
            .color(r.text_hint),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let remove = ui.button(RichText::new(format!("Remove media and its {clips} clips")).color(r.danger));
            if remove.clicked() {
                choice = Some(true);
            }
            let cancel = ui.button("Cancel");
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
            app.pending_remove = None;
            app.remove_source(id);
        }
        Some(false) => app.pending_remove = None,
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
    let resp = ui.label(RichText::new(text).size(10.5).color(if heavy && !ready { r.warning } else { color }));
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
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Speed").color(r.text_hint));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let reset = ui.add_enabled(!clip.speed.is_normal(), egui::Button::new("100%").small());
            if reset.on_hover_text("Normal speed").clicked() {
                app.set_speed(&ids, void_core::Speed::NORMAL);
            }
            let mut pct = clip.speed.as_f64() * 100.0;
            let resp = ui.add(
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
                if !p.set_speed(&ids, speed) && clip.speed != speed {
                    app.status = Some(format!("Speed {}: no room, it would overlap another clip", speed.label()));
                }
                app.apply_live("Speed", p, done);
            }
        });
    });
    let mut keep = clip.keep_pitch;
    let resp = ui
        .checkbox(&mut keep, RichText::new("Keep pitch").color(r.text))
        .on_hover_text("On: time-stretch the audio (same pitch). Off: resample it (pitch follows the speed).");
    if resp.changed() {
        app.edit("Keep pitch", |p| p.set_keep_pitch(&ids, keep));
    }
    let mut rev = clip.reverse;
    let resp = ui
        .checkbox(&mut rev, RichText::new("Reverse").color(r.text))
        .on_hover_text("Play the clip backwards, with its linked audio (Ctrl+R; hold Alt, or Ctrl+Alt+R, for this clip only). Long-GOP footage can't be decoded backwards in real time, so the used range is rendered once in the background.");
    if resp.changed() {
        // Alt: this clip only, not its linked audio / video.
        let alone = ui.input(|i| i.modifiers.alt);
        let ids = if alone { vec![clip.id] } else { ids.clone() };
        app.edit("Reverse", |p| if alone { p.set_reverse_only(&ids, rev) } else { p.set_reverse(&ids, rev) });
    }
    if clip.reverse {
        reverse_status(app, ui, project, clip);
    }
}

/// One line on the render a reversed clip plays from.
fn reverse_status(app: &mut EditorApp, ui: &mut egui::Ui, project: &void_core::Project, clip: &void_core::Clip) {
    let r = app.theme.roles.clone();
    let Some(need) = void_engine::reverse::clip_need(project, clip.id) else { return };
    match app.reverse.status(&need) {
        void_engine::ReverseStatus::Ready => {
            ui.label(RichText::new("Reverse render ready").size(10.5).color(r.text_disabled));
        }
        void_engine::ReverseStatus::Queued => {
            ui.label(
                RichText::new("Preparing reverse (queued): a proxy frame or a hold shows meanwhile")
                    .size(10.5)
                    .color(r.warning),
            );
        }
        void_engine::ReverseStatus::Building(f) => {
            ui.label(
                RichText::new(format!("Preparing reverse {:.0}%: a proxy frame or a hold shows meanwhile", f * 100.0))
                    .size(10.5)
                    .color(r.warning),
            );
        }
        void_engine::ReverseStatus::Failed(e) => {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Reverse render failed").size(10.5).color(r.danger)).on_hover_text(e);
                if ui.small_button("Retry").clicked() {
                    app.reverse.retry();
                    app.reverse.request(project);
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
    if targets.len() > 1 {
        ui.add_space(4.0);
    }
    ui.add_space(10.0);
    ui.label(RichText::new("Audio").color(r.text_hint));
    let (mut gain, mut fade_in, mut fade_out) =
        (clip.gain_db, clip.fade_in.as_seconds() as f32, clip.fade_out.as_seconds() as f32);
    let max_fade = clip.duration.as_seconds() as f32;
    let mut edit = None;
    // A labelled drag value; Some(done) when it changed (done = gesture over).
    let control = |ui: &mut egui::Ui, label: &str, dv: egui::DragValue| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).color(r.text_hint));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let resp = ui.add(dv);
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
    ui.label(RichText::new("Fades can also be dragged on the clip's top corners.").size(10.5).color(r.text_disabled));
    if let Some((label, p, done)) = edit {
        app.apply_live(label, p, done);
    }
}

pub fn properties(app: &mut EditorApp, ui: &mut egui::Ui) {
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| properties_body(app, ui));
}

fn properties_body(app: &mut EditorApp, ui: &mut egui::Ui) {
    let r = app.theme.roles.clone();
    heading(ui, app, "Properties");
    ui.separator();
    let project = app.player.project().clone();
    let row = |ui: &mut egui::Ui, k: &str, v: String| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(k).color(r.text_hint));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(v).color(r.text))
            });
        });
    };
    if let Some(z) = crate::zoom_ui::selected(&project, &app.selection).cloned() {
        crate::zoom_ui::properties(app, ui, &z);
        return;
    }
    if let Some(b) = crate::blur_ui::selected(&project, &app.selection).cloned() {
        crate::blur_ui::properties(app, ui, &b);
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
        ui.label(RichText::new(format!("{n} clips selected")).color(r.text_hint));
        ui.add_space(4.0);
    }
    match first.and_then(|id| project.clip(id)) {
        Some((track, clip)) => {
            let source = project.source(clip.source);
            let title = if clip.is_text() { "Text" } else { source.map_or("missing", |s| s.name.as_str()) };
            ui.label(RichText::new(title).color(r.text).strong());
            ui.add_space(4.0);
            row(ui, "Track", track.name.clone());
            row(
                ui,
                "Stream",
                match clip.stream {
                    StreamRef::Video => "video".into(),
                    StreamRef::Audio(i) => format!("audio #{i}"),
                    StreamRef::Text => "text".into(),
                },
            );
            row(ui, "Start", clip.start.to_string());
            row(ui, "End", clip.end().to_string());
            row(ui, "Duration", clip.duration.to_string());
            if !clip.is_text() {
                row(ui, "Source in", clip.source_in.to_string());
                row(ui, "Source out", clip.source_end().to_string());
            }
            if clip.link.is_some() {
                row(ui, "Linked", "yes".into());
            }
            if !project.is_still(clip) {
                speed_controls(app, ui, &project, clip);
            }
            if clip.is_text() {
                crate::text_props::show(app, ui, clip);
            }
            if matches!(clip.stream, StreamRef::Video | StreamRef::Text) {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Transform").color(r.text_hint));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let reset = ui.add_enabled(!clip.transform.is_identity(), egui::Button::new("Reset").small());
                        if reset.on_hover_text("Fit the frame, centred, opaque").clicked() {
                            let id = clip.id;
                            app.edit("Reset transform", |p| p.set_transform(id, void_core::Transform::IDENTITY));
                        }
                    });
                });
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
                for (i, (label, range, speed)) in fields.into_iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(label).color(r.text_hint));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let resp = ui.add(
                                egui::DragValue::new(&mut v[i])
                                    .range(range)
                                    .speed(speed)
                                    .fixed_decimals(1)
                                    .suffix(" %"),
                            );
                            if resp.changed() || resp.drag_stopped() || resp.lost_focus() {
                                live = Some(!resp.dragged() && !resp.has_focus());
                            }
                        });
                    });
                }
                if let Some(done) = live {
                    let mut p = (*project).clone();
                    let nt = void_core::Transform {
                        x: v[0] / 100.0,
                        y: v[1] / 100.0,
                        scale: v[2] / 100.0,
                        opacity: v[3] / 100.0,
                    };
                    p.set_transform(clip.id, nt);
                    app.apply_live("Transform", p, done);
                }
                ui.label(
                    RichText::new("Drag on the preview to move; drag a corner to resize.")
                        .size(10.5)
                        .color(r.text_disabled),
                );
            }
            if clip.stream == StreamRef::Video {
                crate::crop_props::show(app, ui, clip);
                crate::key_props::show(app, ui, clip);
            }
            if let Some(params) = crate::bleep::clip_params(app, clip) {
                crate::bleep::properties(app, ui, clip, params);
            }
            let targets = audio_targets(&project, &app.selection);
            if !targets.is_empty() {
                audio_section(app, ui, &project, &targets);
            }
        }
        None => {
            ui.label(RichText::new("Nothing selected").color(r.text_hint));
            ui.add_space(8.0);
            row(ui, "Project", format!("{}×{} @ {} fps", project.width, project.height, project.frame_rate));
            row(ui, "Duration", project.duration().to_string());
            ui.horizontal(|ui| {
                if ui.button("Project settings…").on_hover_text("Resolution and frame rate").clicked() {
                    app.new_project.open_settings(project.width, project.height, project.frame_rate);
                }
                if ui.button("Close project").on_hover_text("Back to the start screen (asks to save first)").clicked() {
                    let ctx = ui.ctx().clone();
                    app.request(crate::session::Pending::Close, &ctx);
                }
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Image length").color(r.text_hint));
                let mut secs = app.settings.image_seconds;
                let resp = ui.add(egui::DragValue::new(&mut secs).range(0.1..=3600.0).speed(0.1).suffix(" s"));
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
            ui.horizontal(|ui| {
                ui.label(RichText::new("Transition length").color(r.text_hint));
                let mut secs = app.settings.transition_seconds;
                let resp = ui.add(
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
            ui.add_space(12.0);
            ui.label(RichText::new("Proxy quality").color(r.text_hint));
            let current = app.proxies.resolution();
            let mut chosen = current;
            ui.horizontal(|ui| {
                for res in void_engine::ProxyResolution::ALL {
                    ui.selectable_value(&mut chosen, res, res.label());
                }
            });
            ui.label(
                RichText::new(format!("Used while scrubbing. Cache: {:.1} GB", app.proxies.cache_bytes() as f64 / 1e9))
                    .size(10.5)
                    .color(r.text_disabled),
            );
            if chosen != current {
                app.set_proxy_resolution(chosen);
            }
        }
    }
}

/// Top bar: the File menu (project and media commands) and, at the right, Export.
pub fn menu_bar(app: &mut EditorApp, ui: &mut egui::Ui) {
    use crate::keymap::Action;
    let ctx = ui.ctx().clone();
    let mut run: Option<Action> = None;
    ui.horizontal_centered(|ui| {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                let items = [
                    (Action::NewProject, "New project…"),
                    (Action::OpenProject, "Open project…"),
                    (Action::Save, "Save"),
                    (Action::SaveAs, "Save as…"),
                    (Action::Import, "Import media…"),
                    (Action::Export, "Export…"),
                    (Action::CloseProject, "Close project"),
                ];
                for (action, text) in items {
                    // Separators group project files, media and output.
                    if matches!(action, Action::Import | Action::CloseProject) {
                        ui.separator();
                    }
                    let shortcut = app.keymap.bindings(action).first().map(|b| b.label()).unwrap_or_default();
                    if ui.add(egui::Button::new(text).shortcut_text(shortcut)).clicked() {
                        run = Some(action);
                        ui.close();
                    }
                }
            });
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let exporting = app.export.busy();
            let text = RichText::new(if exporting { "Exporting…" } else { "Export" }).strong();
            if ui.button(text).on_hover_text("Export the timeline (Ctrl+M)").clicked() {
                run = Some(Action::Export);
            }
        });
    });
    if let Some(action) = run {
        app.run(action, &ctx);
    }
}

pub fn transport(app: &mut EditorApp, ui: &mut egui::Ui) {
    let r = app.theme.roles.clone();
    ui.horizontal_centered(|ui| {
        let playing = app.player.is_playing();
        if ui.button(if playing { "Pause" } else { "Play" }).on_hover_text("Space").clicked() {
            app.player.toggle();
        }
        let fps = app.player.frame_rate();
        let pos = app.player.position();
        ui.label(RichText::new(pos.to_string()).monospace().color(r.text));
        ui.label(RichText::new(format!("/ {}", app.player.duration())).monospace().color(r.text_hint));
        ui.label(RichText::new(format!("frame {}", pos.to_frame(fps))).monospace().color(r.text_disabled));
        if let Some(line) = crate::export_ui::status_line(app) {
            if ui.link(RichText::new(line).color(r.accent)).on_hover_text("Show export").clicked() {
                app.export.open = true;
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let levels = app.player.levels();
            app.meter.update(levels, ui.input(|i| i.stable_dt));
            meter(ui, &r, &app.meter);
            if app.player.is_playing() || app.meter.active() {
                ui.ctx().request_repaint();
            }
            let scrub_on = app.player.audio_scrub();
            if ui
                .selectable_label(scrub_on, "Scrub audio")
                .on_hover_text("Play audio snippets while scrubbing (Shift+S)")
                .clicked()
            {
                app.toggle_audio_scrub();
            }
            let proxies = if app.use_proxies { "Proxies on" } else { "Proxies off" };
            if ui
                .selectable_label(app.use_proxies, proxies)
                .on_hover_text("Use proxies for playback and scrubbing (P)")
                .clicked()
            {
                app.toggle_proxies();
            }
            let snap = if app.snapping { "Snap on" } else { "Snap off" };
            if ui.selectable_label(app.snapping, snap).on_hover_text("Toggle snapping (N)").clicked() {
                app.snapping = !app.snapping;
            }
            if ui.button("Shortcuts").on_hover_text("F1").clicked() {
                app.run_cheat_sheet_toggle();
            }
            // Status fills the space left between the clock and the controls.
            if crate::export_ui::status_line(app).is_none()
                && let Some(status) = &app.status
            {
                let line = status.lines().next().unwrap_or_default().to_string();
                ui.add(egui::Label::new(RichText::new(line).color(r.text_hint)).truncate()).on_hover_text(status);
            }
        });
    });
}

/// Master meter display state: falling bars, peak hold, clip light.
#[derive(Default)]
pub struct MeterState {
    level: [f32; 2],
    hold: [(f32, f32); 2],
    clip_until: f32,
    now: f32,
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
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(132.0, 16.0), Sense::hover());
    let p = ui.painter();
    let clip_light = egui::Rect::from_min_size(egui::pos2(rect.right() - 6.0, rect.top() + 2.0), egui::vec2(6.0, 12.0));
    p.rect_filled(clip_light, 1.0, if m.now < m.clip_until { r.danger } else { r.widget });
    let bars = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right() - 10.0, rect.bottom()));
    let frac = |db: f32| ((db - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0);
    for c in 0..2 {
        let row = egui::Rect::from_min_size(
            egui::pos2(bars.left(), bars.top() + 2.0 + c as f32 * 7.0),
            egui::vec2(bars.width(), 5.0),
        );
        p.rect_filled(row, 1.0, r.widget);
        let db = m.level[c];
        let color = if db > -6.0 { r.warning } else { r.clip_audio };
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
    let Some(id) = app.pending_track_delete else { return };
    let Some(track) = app.project.track(id) else {
        app.pending_track_delete = None;
        return;
    };
    let (name, clips) = (track.name.clone(), track.clips.len());
    let r = app.theme.roles.clone();
    let mut choice = None;
    egui::Modal::new(egui::Id::unique("delete-track")).show(ctx, |ui| {
        ui.set_max_width(380.0);
        ui.label(RichText::new(format!("Delete track {name}?")).strong());
        ui.label(
            RichText::new(format!(
                "It has {clips} clip{}; they're deleted with it (Ctrl+Z undoes it).",
                if clips == 1 { "" } else { "s" }
            ))
            .color(r.text_hint),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new(format!("Delete {name} and its clips")).color(r.danger)).clicked() {
                choice = Some(true);
            }
            let cancel = ui.button("Cancel");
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
            app.pending_track_delete = None;
            app.delete_track(id);
        }
        Some(false) => app.pending_track_delete = None,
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

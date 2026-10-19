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

/// Imported files. Drag an item onto the timeline, or double-click to append.
pub fn media_list(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        heading(ui, app, "Media");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Import").on_hover_text("Import media (Ctrl+I)").clicked() {
                app.open_import_dialog();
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
    egui::ScrollArea::vertical().show(ui, |ui| {
        for s in &app.project.sources {
            let id = ui.make_persistent_id(("media", s.id));
            let resp = ui
                .dnd_drag_source(id, s.id, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(&s.name).color(r.text));
                    let mut info = vec![fmt_duration(s.duration)];
                    if let Some(v) = &s.video {
                        info.push(format!("{}×{}", v.width, v.height));
                        info.push(format!("{} fps", v.frame_rate.as_f64().round()));
                    }
                    match s.audio.len() {
                        0 => {}
                        1 => info.push("1 audio".into()),
                        n => info.push(format!("{n} audio tracks")),
                    }
                    ui.label(RichText::new(info.join(" · ")).size(11.0).color(r.text_hint));
                    if app.offline.contains(&s.id) {
                        ui.label(
                            RichText::new("offline: file missing (right-click to relink)").size(11.0).color(r.danger),
                        );
                    } else if let Some(v) = &s.video {
                        proxy_line(
                            ui,
                            &r,
                            app.proxies.status(s.id),
                            void_engine::playback_risk(&v.codec, v.bit_rate, v.frame_rate.as_f64()),
                        );
                    }
                })
                .response;
            let resp = ui.interact(resp.rect, id.with("click"), Sense::click());
            if app.offline.contains(&s.id) {
                resp.context_menu(|ui| {
                    if ui.button("Relink…").clicked() {
                        relink = Some(s.id);
                        ui.close();
                    }
                });
            } else if s.video.is_some() {
                resp.context_menu(|ui| {
                    if ui.button("Rebuild proxy").clicked() {
                        app.proxies.rebuild(s);
                        ui.close();
                    }
                    if ui.button("Delete proxy (play original)").clicked() {
                        app.proxies.delete(s);
                        ui.close();
                    }
                });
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
pub fn properties(app: &mut EditorApp, ui: &mut egui::Ui) {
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
    let first = app.selection.iter().next().copied();
    if app.selection.len() > 1 {
        let n = app.selection.len();
        ui.label(RichText::new(format!("{n} clips selected")).color(r.text_hint));
        ui.add_space(4.0);
    }
    match first.and_then(|id| project.clip(id)) {
        Some((track, clip)) => {
            let source = project.source(clip.source);
            ui.label(RichText::new(source.map_or("missing", |s| s.name.as_str())).color(r.text).strong());
            ui.add_space(4.0);
            row(ui, "Track", track.name.clone());
            row(
                ui,
                "Stream",
                match clip.stream {
                    StreamRef::Video => "video".into(),
                    StreamRef::Audio(i) => format!("audio #{i}"),
                },
            );
            row(ui, "Start", clip.start.to_string());
            row(ui, "End", clip.end().to_string());
            row(ui, "Duration", clip.duration.to_string());
            row(ui, "Source in", clip.source_in.to_string());
            if clip.link.is_some() {
                row(ui, "Linked", "yes".into());
            }
            if matches!(clip.stream, StreamRef::Audio(_)) {
                ui.add_space(10.0);
                ui.label(RichText::new("Audio").color(r.text_hint));
                let id = clip.id;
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
                    p.set_clip_gain(&[id], gain);
                    edit = Some(("Clip volume", p, done));
                }
                if let Some(done) = control(
                    ui,
                    "Fade in",
                    egui::DragValue::new(&mut fade_in).range(0.0..=max_fade).speed(0.02).fixed_decimals(2).suffix(" s"),
                ) {
                    let mut p = (*project).clone();
                    p.set_fade(id, void_core::Edge::Start, void_core::Time::from_seconds(fade_in as f64));
                    edit = Some(("Fade in", p, done));
                }
                if let Some(done) = control(
                    ui,
                    "Fade out",
                    egui::DragValue::new(&mut fade_out)
                        .range(0.0..=max_fade)
                        .speed(0.02)
                        .fixed_decimals(2)
                        .suffix(" s"),
                ) {
                    let mut p = (*project).clone();
                    p.set_fade(id, void_core::Edge::End, void_core::Time::from_seconds(fade_out as f64));
                    edit = Some(("Fade out", p, done));
                }
                ui.label(
                    RichText::new("Fades can also be dragged on the clip's top corners.")
                        .size(10.5)
                        .color(r.text_disabled),
                );
                if let Some((label, p, done)) = edit {
                    app.apply_live(label, p, done);
                }
            }
        }
        None => {
            ui.label(RichText::new("Nothing selected").color(r.text_hint));
            ui.add_space(8.0);
            row(ui, "Project", format!("{}×{} @ {} fps", project.width, project.height, project.frame_rate));
            row(ui, "Duration", project.duration().to_string());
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
            if ui.button("Export…").on_hover_text("Ctrl+M").clicked() {
                app.export.open = true;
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

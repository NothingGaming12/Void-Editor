//! The editor window: media list, preview + transport, properties, timeline.

use crate::bench::Bench;
use crate::panels;
use crate::theme::Theme;
use crate::thumbs::ThumbCache;
use crate::timeline::{TimelineAction, TimelineView};
use anyhow::{Context as _, Result};
use egui::{Key, Pos2, Rect, Vec2};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use void_core::{ClipId, Project, SourceId, Time};
use void_engine::{Player, ThumbnailWorker};
use void_media::{HwAccel, VideoFrame};
use void_render::{VideoRenderer, YuvImage};

pub struct EditorApp {
    pub theme: Theme,
    pub player: Player,
    /// Working copy of the project; pushed to the engine with [`Self::commit`].
    pub project: Project,
    thumb_worker: ThumbnailWorker,
    pub thumbs: ThumbCache,
    renderer: VideoRenderer,
    texture: Option<egui::TextureId>,
    pub timeline: TimelineView,
    pub selection: Option<ClipId>,
    pub status: Option<String>,
    pub show_stats: bool,
    ui_frames: FrameTimer,
    bench: Option<Bench>,
    /// Fit the timeline to the project on the next frame (after first import).
    fit_pending: bool,
    /// Diagnostics: import at most this many audio streams per file.
    max_audio_streams: Option<usize>,
}

impl EditorApp {
    pub fn new(
        cc: &eframe::CreationContext,
        files: Vec<PathBuf>,
        accel: HwAccel,
        bench: Option<(crate::bench::Kind, crate::bench::Options)>,
        fps: Option<i64>,
        max_audio_streams: Option<usize>,
    ) -> Result<Self> {
        let rs = cc.wgpu_render_state.as_ref().context("wgpu renderer unavailable")?;
        let info = rs.adapter.get_info();
        log::info!("GPU: {} ({:?})", info.name, info.backend);
        let theme = Theme::load();
        cc.egui_ctx.set_visuals(theme.visuals());

        let ctx = cc.egui_ctx.clone();
        let player = Player::new(accel, move || ctx.request_repaint())?;
        let ctx = cc.egui_ctx.clone();
        let thumb_worker = ThumbnailWorker::new(move || ctx.request_repaint());
        let mut app = Self {
            theme,
            player,
            project: Project::new(void_core::Rational::new(fps.unwrap_or(60), 1), 1920, 1080),
            thumb_worker,
            thumbs: ThumbCache::default(),
            renderer: VideoRenderer::new(&rs.device),
            texture: None,
            timeline: TimelineView::default(),
            selection: None,
            status: None,
            show_stats: false,
            ui_frames: FrameTimer::default(),
            bench: bench.map(|(k, o)| Bench::new(k, o)),
            max_audio_streams,
            fit_pending: false,
        };
        if app.bench.is_some() {
            app.show_stats = true;
        }
        app.import(files, true);
        Ok(app)
    }

    /// Import files into the media list. With `append`, or when the timeline is
    /// empty, they are also placed at the end of the timeline.
    pub fn import(&mut self, paths: Vec<PathBuf>, append: bool) {
        let append = append || self.project.duration() == Time::ZERO;
        let mut errors = vec![];
        for path in paths {
            match void_engine::probe_source(&path) {
                Ok(mut src) => {
                    if let Some(n) = self.max_audio_streams {
                        src.audio.truncate(n);
                    }
                    let (p, dur) = (src.path.clone(), src.duration);
                    let id = self.project.add_source(src);
                    let no_thumbs = std::env::var_os("VOID_NO_THUMBS").is_some(); // diagnostics
                    if !no_thumbs && self.project.source(id).is_some_and(|s| s.video.is_some()) {
                        self.thumb_worker.request(id, p, dur);
                    }
                    if append {
                        self.project.append_source(id);
                        self.fit_pending = true;
                    }
                }
                Err(e) => errors.push(format!("{}: {e:#}", path.display())),
            }
        }
        self.status = (!errors.is_empty()).then(|| errors.join("\n"));
        self.commit();
    }

    pub fn append(&mut self, source: SourceId) {
        self.project.append_source(source);
        self.commit();
    }

    /// Push the working project to the engine. (Undo snapshots hook in here in Phase 8.)
    pub fn commit(&mut self) {
        self.player.set_project(Arc::new(self.project.clone()));
    }

    pub fn open_import_dialog(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_title("Import media")
            .add_filter("Video", &["mp4", "mkv", "mov", "webm", "avi", "m4v"])
            .add_filter("All files", &["*"])
            .pick_files();
        if let Some(files) = picked {
            self.import(files, false);
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let fps = self.player.frame_rate();
        let second = (fps.num / fps.den).max(1);
        let (mut zoom, mut fit, mut reload, mut import) = (None, false, false, false);
        ctx.input(|i| {
            let p = &mut self.player;
            if i.key_pressed(Key::Space) {
                p.toggle();
            }
            if i.key_pressed(Key::ArrowRight) {
                p.step(if i.modifiers.shift { second } else { 1 });
            }
            if i.key_pressed(Key::ArrowLeft) {
                p.step(if i.modifiers.shift { -second } else { -1 });
            }
            if i.key_pressed(Key::Home) {
                p.seek(Time::ZERO);
            }
            if i.key_pressed(Key::End) {
                p.seek(p.duration());
            }
            if i.key_pressed(Key::Equals) || i.key_pressed(Key::Plus) {
                zoom = Some(1.5);
            }
            if i.key_pressed(Key::Minus) {
                zoom = Some(1.0 / 1.5);
            }
            if i.key_pressed(Key::Backslash) {
                fit = true;
            }
            if i.key_pressed(Key::F3) {
                self.show_stats = !self.show_stats;
            }
            if i.key_pressed(Key::F5) {
                reload = true;
            }
            if i.key_pressed(Key::R) && !i.modifiers.command {
                p.reset_stats();
            }
            if i.key_pressed(Key::I) && i.modifiers.command {
                import = true;
            }
        });
        if let Some(z) = zoom {
            self.timeline.zoom_keyboard(z, self.player.position());
        }
        if fit {
            self.timeline.fit(self.player.duration());
        }
        if reload {
            self.theme = Theme::load();
            ctx.set_visuals(self.theme.visuals());
        }
        if import {
            self.open_import_dialog();
        }
    }
}

impl eframe::App for EditorApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let frame_start = Instant::now();

        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            self.import(dropped, false);
        }
        self.handle_keys(&ctx);
        self.thumbs.ingest(&ctx, &self.thumb_worker);

        if let Some(b) = &mut self.bench {
            if b.before_update(&mut self.player) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint();
        }
        if self.player.update() {
            let (w, h) = (self.project.width, self.project.height);
            upload(&mut self.renderer, &mut self.texture, frame, self.player.current_frame().map(|f| &**f), w, h);
            if let (Some(b), Some(t)) = (&mut self.bench, self.player.shown_time()) {
                b.on_presented(&self.player, t);
            }
        }
        if self.player.is_playing() {
            ctx.request_repaint();
        }
        if std::mem::take(&mut self.fit_pending) {
            self.timeline.request_fit(self.project.duration());
        }

        egui::Panel::left("media").resizable(true).default_size(230.0).show(ui, |ui| panels::media_list(self, ui));
        egui::Panel::right("properties").resizable(true).default_size(230.0).show(ui, |ui| panels::properties(self, ui));
        let action = egui::Panel::bottom("timeline")
            .resizable(true)
            .default_size(300.0)
            .min_size(140.0)
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let project = self.player.project().clone();
                self.timeline.show(ui, &self.theme, &project, &mut self.player, &mut self.selection, &self.thumbs)
            })
            .inner;
        if let Some(TimelineAction::PlaceSource(src, at)) = action {
            self.project.place_source(src, at);
            self.commit();
        }
        egui::Panel::bottom("transport").exact_size(34.0).show(ui, |ui| panels::transport(self, ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(self.theme.roles.letterbox))
            .show(ui, |ui| self.preview(ui));

        let continuous = self.player.is_playing() || self.bench.is_some();
        self.ui_frames.end_frame(frame_start, continuous);
        if let Some(b) = &mut self.bench {
            b.record_work(frame_start.elapsed());
        }
    }
}

impl EditorApp {
    fn preview(&mut self, ui: &mut egui::Ui) {
        let r = &self.theme.roles;
        let area = ui.max_rect().shrink(8.0);
        let painter = ui.painter_at(ui.max_rect());
        let (w, h) = (self.project.width as f32, self.project.height as f32);
        let scale = (area.width() / w).min(area.height() / h);
        let rect = Rect::from_center_size(area.center(), Vec2::new(w, h) * scale);
        match self.texture.filter(|_| self.player.has_picture()) {
            Some(id) => {
                painter.image(id, rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), crate::theme::NO_TINT);
            }
            None => {
                let msg = self.status.clone().unwrap_or_else(|| "Drop video files here, or Ctrl+I to import".into());
                painter.text(area.center(), egui::Align2::CENTER_CENTER, msg, egui::FontId::proportional(15.0), r.text_hint);
            }
        }
        if self.show_stats {
            let text = self.stats_text();
            let pos = area.left_top() + Vec2::new(6.0, 6.0);
            let galley = painter.layout_no_wrap(text, egui::FontId::monospace(11.5), r.text);
            painter.rect_filled(Rect::from_min_size(pos, galley.size()).expand(6.0), 4.0, crate::theme::with_alpha(r.letterbox, 0.8));
            painter.galley(pos, galley, r.text);
        }
    }

    fn stats_text(&self) -> String {
        let s = self.player.stats();
        format!(
            "presented {}  skipped {}  LATE {}  decoder switches {}  catch-ups {}\nA/V offset {:+.1} ms  audio latency {:.1} ms  underruns {}  clock ×{:.3}\ndecode slow {}  max {:.1} ms  queue min {}\ncache {} frames / {:.0} MB  hits {}\n{}\nF3 stats · R reset · F5 reload theme",
            s.presented,
            s.skipped,
            s.late,
            s.decoder_switches,
            s.catchups,
            s.last_offset_ms,
            s.audio_latency_ms,
            s.audio_underruns,
            s.clock_rate,
            s.decode_slow,
            s.decode_max_ms,
            s.queue_min,
            s.cache_frames,
            s.cache_mb,
            s.cache_hits,
            self.ui_frames.summary(),
        )
    }
}

/// Upload the shown frame (or black for a gap) and (re)register it with egui.
fn upload(
    renderer: &mut VideoRenderer,
    texture: &mut Option<egui::TextureId>,
    frame: &mut eframe::Frame,
    vf: Option<&VideoFrame>,
    width: u32,
    height: u32,
) {
    let Some(rs) = frame.wgpu_render_state() else { return };
    let recreated = match vf {
        Some(vf) => {
            let img = YuvImage { width: vf.width, height: vf.height, layout: vf.layout, planes: vf.plane_refs(), color: vf.color };
            renderer.draw(&rs.device, &rs.queue, &img)
        }
        None => renderer.draw_black(&rs.device, &rs.queue, width, height),
    };
    if recreated || texture.is_none() {
        let view = renderer.output_view().expect("drawn");
        let mut r = rs.renderer.write();
        match *texture {
            Some(id) => r.update_egui_texture_from_wgpu_texture(&rs.device, view, wgpu::FilterMode::Linear, id),
            None => *texture = Some(r.register_native_texture(&rs.device, view, wgpu::FilterMode::Linear)),
        }
    }
}

/// UI frame timing over a rolling one-second window.
///
/// Measures *work* time (inside `ui()`), which is what a stall would show up
/// in. Frame-to-frame interval is only meaningful while repainting
/// continuously (playing); when paused egui sleeps until the next input event,
/// so intervals there are idle time and are not counted.
#[derive(Default)]
struct FrameTimer {
    window_start: Option<Instant>,
    last_end: Option<Instant>,
    work: Vec<f64>,
    interval: Vec<f64>,
    shown_work: (f64, f64),
    shown_interval: Option<(f64, f64)>,
}

impl FrameTimer {
    fn end_frame(&mut self, start: Instant, continuous: bool) {
        let now = Instant::now();
        self.work.push((now - start).as_secs_f64() * 1000.0);
        if let Some(last) = self.last_end.replace(now)
            && continuous {
                self.interval.push((now - last).as_secs_f64() * 1000.0);
            }
        if !continuous {
            self.interval.clear();
            self.shown_interval = None;
        }
        let window = *self.window_start.get_or_insert(now);
        if (now - window).as_secs_f64() >= 1.0 {
            let stats = |v: &[f64]| (v.iter().sum::<f64>() / v.len().max(1) as f64, v.iter().copied().fold(0.0, f64::max));
            self.shown_work = stats(&self.work);
            self.shown_interval = (!self.interval.is_empty()).then(|| stats(&self.interval));
            self.work.clear();
            self.interval.clear();
            self.window_start = Some(now);
        }
    }

    fn summary(&self) -> String {
        let (wa, wm) = self.shown_work;
        let interval = match self.shown_interval {
            Some((a, m)) => format!("interval avg {a:.2} max {m:.2} ms"),
            None => "interval: idle (repaint on input only)".into(),
        };
        format!("UI work avg {wa:.2} max {wm:.2} ms · {interval}")
    }
}

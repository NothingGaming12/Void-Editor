//! Player window: preview, transport bar, scrub bar and stats overlay.

use anyhow::{Context as _, Result};
use egui::{Color32, Key, Pos2, Rect, Sense, Vec2};
use std::path::PathBuf;
use std::time::Instant;
use void_core::Time;
use void_engine::Player;
use void_media::{HwAccel, VideoFrame};
use void_render::{VideoRenderer, YuvImage};

pub struct PlayerApp {
    accel: HwAccel,
    player: Option<Player>,
    renderer: VideoRenderer,
    texture: Option<egui::TextureId>,
    error: Option<String>,
    show_stats: bool,
    ui_frames: FrameTimer,
    bench: Option<crate::bench::Bench>,
}

impl PlayerApp {
    pub fn new(
        cc: &eframe::CreationContext,
        file: Option<PathBuf>,
        accel: HwAccel,
        bench: Option<crate::bench::Kind>,
    ) -> Result<Self> {
        let rs = cc.wgpu_render_state.as_ref().context("wgpu renderer unavailable")?;
        let info = rs.adapter.get_info();
        log::info!("GPU: {} ({:?})", info.name, info.backend);
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let mut app = Self {
            accel,
            player: None,
            renderer: VideoRenderer::new(&rs.device),
            texture: None,
            error: None,
            show_stats: true,
            ui_frames: FrameTimer::default(),
            bench: bench.map(crate::bench::Bench::new),
        };
        if let Some(f) = file {
            app.open(&cc.egui_ctx, f);
        }
        Ok(app)
    }

    fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        let ctx = ctx.clone();
        match Player::open(&path, self.accel, move || ctx.request_repaint()) {
            Ok(p) => {
                self.player = Some(p);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("{}: {e:#}", path.display())),
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let Some(p) = &mut self.player else { return };
        let fps = p.frame_rate();
        ctx.input(|i| {
            let big = i.modifiers.shift;
            if i.key_pressed(Key::Space) {
                p.toggle();
            }
            if i.key_pressed(Key::ArrowRight) {
                if big { p.step(fps.num / fps.den) } else { p.step(1) }
            }
            if i.key_pressed(Key::ArrowLeft) {
                if big { p.step(-(fps.num / fps.den)) } else { p.step(-1) }
            }
            if i.key_pressed(Key::Home) {
                p.seek(Time::ZERO);
            }
            if i.key_pressed(Key::End) {
                p.seek(p.duration());
            }
            if i.key_pressed(Key::F3) {
                self.show_stats = !self.show_stats;
            }
            if i.key_pressed(Key::R) {
                p.reset_stats();
            }
        });
    }
}

impl eframe::App for PlayerApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let frame_start = Instant::now();

        if let Some(path) = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf())) {
            self.open(&ctx, path);
        }
        self.handle_keys(&ctx);

        if let (Some(b), Some(p)) = (&mut self.bench, &mut self.player) {
            if b.before_update(p) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint();
        }

        if let Some(p) = &mut self.player {
            let shown = p.update().map(|f| f.time);
            if let (Some(b), Some(t)) = (&mut self.bench, shown) {
                b.on_presented(p, t);
            }
            if let Some(vf) = p.current_frame().filter(|_| shown.is_some()) {
                upload(&mut self.renderer, &mut self.texture, frame, vf);
            }
            if p.is_playing() {
                ctx.request_repaint();
            }
        }

        egui::Panel::bottom("transport").exact_size(56.0).show(ui, |ui| self.transport(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::BLACK))
            .show(ui, |ui| self.preview(ui));

        let continuous = self.player.as_ref().is_some_and(|p| p.is_playing()) || self.bench.is_some();
        self.ui_frames.end_frame(frame_start, continuous);
        if let Some(b) = &mut self.bench {
            b.record_work(frame_start.elapsed());
        }
    }
}

impl PlayerApp {
    fn preview(&mut self, ui: &mut egui::Ui) {
        let area = ui.max_rect();
        let painter = ui.painter_at(area);
        if let (Some(id), Some([w, h])) = (self.texture, self.renderer.output_size()) {
            let scale = (area.width() / w as f32).min(area.height() / h as f32);
            let rect = Rect::from_center_size(area.center(), Vec2::new(w as f32, h as f32) * scale);
            painter.image(id, rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        } else {
            let msg = self.error.clone().unwrap_or_else(|| "Drop a video file here".into());
            painter.text(area.center(), egui::Align2::CENTER_CENTER, msg, egui::FontId::proportional(16.0), Color32::GRAY);
        }

        if self.show_stats
            && let Some(p) = &self.player {
                let s = p.stats();
                let v = p.info().video_streams().next();
                let text = format!(
                    "{}  {}\npresented {}  skipped {}  LATE {}\nA/V offset {:+.1} ms  audio latency {:.1} ms  underruns {}\n{}\nF3 stats · R reset · Space play · ←/→ frame · Shift ±1 s",
                    s.decoder,
                    v.map(|v| format!("{} {}x{} @ {} fps", v.codec, v.width, v.height, v.frame_rate)).unwrap_or_default(),
                    s.presented,
                    s.skipped,
                    s.late,
                    s.last_offset_ms,
                    s.audio_latency_ms,
                    s.audio_underruns,
                    self.ui_frames.summary(),
                );
                let pos = area.left_top() + Vec2::new(10.0, 10.0);
                let galley = painter.layout_no_wrap(text, egui::FontId::monospace(12.0), Color32::WHITE);
                painter.rect_filled(Rect::from_min_size(pos, galley.size()).expand(6.0), 4.0, Color32::from_black_alpha(170));
                painter.galley(pos, galley, Color32::WHITE);
            }
    }

    fn transport(&mut self, ui: &mut egui::Ui) {
        let Some(p) = &mut self.player else { return };
        ui.add_space(6.0);
        // Scrub bar: click or drag anywhere to seek, frame-accurate.
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 16.0), Sense::click_and_drag());
        let dur = p.duration().as_seconds().max(1e-9);
        if resp.drag_started() || resp.clicked() {
            p.pause();
        }
        if let Some(pos) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()) {
            let frac = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64;
            p.seek(Time::from_seconds(frac * dur));
        }
        let painter = ui.painter();
        painter.rect_filled(rect, 3.0, Color32::from_gray(40));
        let x = rect.left() + rect.width() * (p.position().as_seconds() / dur) as f32;
        painter.rect_filled(Rect::from_min_max(rect.left_top(), Pos2::new(x, rect.bottom())), 3.0, Color32::from_rgb(0xc1, 0x86, 0xf9));

        ui.horizontal(|ui| {
            if ui.button(if p.is_playing() { "Pause" } else { "Play" }).clicked() {
                p.toggle();
            }
            let fps = p.frame_rate();
            let pos = p.position();
            ui.monospace(format!("{}  /  {}   frame {}", pos, p.duration(), pos.to_frame(fps)));
        });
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
        match self.last_end.replace(now) {
            Some(last) if continuous => self.interval.push((now - last).as_secs_f64() * 1000.0),
            _ => {}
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

/// Upload a decoded frame to the GPU and (re)register the output with egui.
fn upload(renderer: &mut VideoRenderer, texture: &mut Option<egui::TextureId>, frame: &mut eframe::Frame, vf: &VideoFrame) {
    let Some(rs) = frame.wgpu_render_state() else { return };
    let img = YuvImage { width: vf.width, height: vf.height, layout: vf.layout, planes: vf.plane_refs(), color: vf.color };
    let recreated = renderer.draw(&rs.device, &rs.queue, &img);
    if recreated || texture.is_none() {
        let view = renderer.output_view().expect("drawn");
        let mut r = rs.renderer.write();
        match *texture {
            Some(id) => r.update_egui_texture_from_wgpu_texture(&rs.device, view, wgpu::FilterMode::Linear, id),
            None => *texture = Some(r.register_native_texture(&rs.device, view, wgpu::FilterMode::Linear)),
        }
    }
}

//! The preview picture: what it shows now (zoom window, shake, blurs,
//! shapes), compositing it into the egui texture when that changes, the
//! eyedropper read-back, the proxy tag and the statistics overlay.

use crate::app::EditorApp;
use crate::state::Preview;
use egui::{Pos2, Rect, Vec2};
use std::time::Instant;
use void_core::{ClipId, Time};
use void_render::{Layer, YuvImage};

impl EditorApp {
    /// The start of the timeline frame on screen (at the end of the timeline
    /// the last one): the time the zoom is evaluated at (the export evaluates
    /// it at each output frame).
    pub(crate) fn zoom_time(&self) -> Time {
        let fps = self.project.frame_rate;
        Time::from_frame(self.player.picture_time().to_frame(fps), fps)
    }

    /// The window of the canvas the preview shows now (`None` = the whole
    /// frame). The focus editor and "edit focus" mode show the whole frame.
    pub(crate) fn zoom_view(&self) -> Option<[f32; 4]> {
        // Recording a camera path shows the whole frame: the pointer must not
        // move the picture it points at.
        if crate::zoom_ui::editing(self) || self.tools.camera.is_some() || self.tools.countdown.is_some() {
            return None;
        }
        self.project.zoom_view_at(self.zoom_time())
    }

    /// The shake of the picture the preview shows now (`None` = still). The
    /// focus and blur-region editors show the picture unshaken, so their
    /// handles line up with it.
    pub(crate) fn shake_view(&self) -> Option<void_core::ShakeView> {
        if crate::zoom_ui::editing(self)
            || crate::blur_ui::editing(self)
            || self.tools.camera.is_some()
            || self.tools.countdown.is_some()
        {
            return None;
        }
        self.project.shake_view_at(self.zoom_time(), self.project.width as f32 / self.project.height.max(1) as f32)
    }

    /// Set the key colour of the selected clips to the preview's pixel at
    /// `at` (fractions of the picture), drawn without keys for this.
    pub(crate) fn pick_key_colour(&mut self, frame: &eframe::Frame, at: [f32; 2]) {
        let Some(_) = self.tools.eyedropper.take() else { return };
        let Some(rs) = frame.wgpu_render_state() else { return };
        let Some([w, h]) = self.preview.renderer.output_size() else { return };
        let Some(data) = self.preview.renderer.read_output(&rs.device, &rs.queue) else { return };
        let x = ((at[0] * w as f32) as u32).min(w - 1);
        let y = ((at[1] * h as f32) as u32).min(h - 1);
        let i = ((y * w + x) * 4) as usize;
        let color = [data[i], data[i + 1], data[i + 2]];
        let ids: Vec<ClipId> = self.selection.iter().copied().collect();
        let current =
            ids.iter().find_map(|id| self.project.clip(*id).and_then(|(_, c)| c.chroma_key)).unwrap_or_default();
        self.edit("Pick key colour", |p| p.set_chroma_key(&ids, Some(void_core::ChromaKey { color, ..current })));
    }

    /// The blur regions on screen now: every blur block under the playhead,
    /// in lane order.
    pub(crate) fn blur_passes(&self) -> Vec<void_render::BlurPass> {
        void_render::BlurPass::of_blocks(self.project.blurs_at(self.zoom_time()))
    }

    /// Composite the preview again when a new picture is due or what it is
    /// drawn with changed (zoom, shake, blurs, shapes, eyedropper, grade
    /// bypass). Once per frame, before the panels.
    pub(crate) fn redraw_preview(&mut self, frame: &mut eframe::Frame) {
        let zoom = self.zoom_view();
        let shake = self.shake_view();
        // Redraw when a new picture is due, or when only the zoom window or
        // the shake moved (an ease or a shake while playing, an edit or the
        // focus view while paused).
        let new_picture = self.player.update();
        // Picking a key colour shows the picture as it is, without keys and blurs.
        let unkeyed = self.tools.eyedropper.is_some();
        let blurs = if unkeyed { vec![] } else { self.blur_passes() };
        let shapes = if unkeyed { vec![] } else { self.project.shapes_at(self.zoom_time()) };
        if new_picture
            || zoom != self.preview.drawn.zoom
            || shake != self.preview.drawn.shake
            || blurs != self.preview.drawn.blurs
            || shapes != self.preview.drawn.shapes
            || unkeyed != self.preview.drawn.unkeyed
            || self.preview.grade_bypass != self.preview.drawn.bypass
        {
            self.preview.composited = true;
            self.preview.drawn.zoom = zoom;
            self.preview.drawn.shake = shake;
            self.preview.drawn.unkeyed = unkeyed;
            self.preview.drawn.bypass = self.preview.grade_bypass;
            let (w, h) = (self.project.width, self.project.height);
            let shown = self.player.layers();
            upload(&mut self.preview, frame, &shown, zoom, shake.filter(|_| !unkeyed), &blurs, &shapes, unkeyed, w, h);
            if let Some(rs) = frame.wgpu_render_state() {
                // Before the first transition plays, not during it.
                self.preview.renderer.prepare_pairs(&rs.device, &self.player.transition_slots());
                let slots = self.player.effect_slots();
                if !slots.is_empty() {
                    self.preview.renderer.prepare_effects(&rs.device, &slots);
                }
            }
            self.preview.drawn.blurs = blurs;
            self.preview.drawn.shapes = shapes;
            if let (Some(b), Some(t)) = (&mut self.launch.bench, self.player.shown_time()) {
                b.on_presented(&self.player, t);
            }
        }
    }
}

impl EditorApp {
    pub(crate) fn preview(&mut self, ui: &mut egui::Ui) {
        use crate::design::{motion, tokens};
        let start = self.shows_start_screen();
        // The start screen and the editor's picture cross-fade: the start
        // screen fades in when a project closes; when one opens, the
        // picture appears through a fading veil.
        let ctx = ui.ctx().clone();
        let duration = if motion::decorative(&ctx) { tokens::dur::MAX } else { 0.0 };
        let shown = motion::ease(
            &ctx,
            egui::Id::unique("start-screen"),
            start as u8 as f32,
            duration,
            tokens::Easing::STANDARD,
        );
        if start {
            if shown < 1.0 {
                ui.multiply_opacity(shown);
            }
            crate::session::start_screen(self, ui);
            return;
        }
        let canvas = self.preview_picture(ui);
        if self.launch.bench.is_none() {
            crate::preview_handles::show(self, ui, canvas);
        }
        if shown > 0.0 && !crate::looks::is_own() {
            ui.painter().rect_filled(ui.max_rect(), 0.0, self.theme.roles.letterbox.gamma_multiply(shown));
        }
    }

    /// Draw the composited picture (and overlays); returns its screen rect.
    fn preview_picture(&mut self, ui: &mut egui::Ui) -> Rect {
        let r = &self.theme.roles;
        // The pixel look's frame round the picture lines up with the panels' frames.
        let margin = if crate::looks::is_pixel() { 7.0 * crate::looks::pixel::CELL } else { 8.0 };
        let area = ui.max_rect().shrink(margin);
        let painter = ui.painter_at(ui.max_rect());
        let (w, h) = (self.project.width as f32, self.project.height as f32);
        let scale = (area.width() / w).min(area.height() / h);
        let rect = Rect::from_center_size(area.center(), Vec2::new(w, h) * scale);
        match self.preview.texture.filter(|_| self.player.has_picture()) {
            Some(id) => {
                if crate::looks::is_pixel() {
                    crate::looks::pixel::picture_frame(&painter, rect);
                } else if crate::looks::is_own() {
                    // The picture floats too: a soft shadow round it, nothing on it.
                    let shadow = egui::Shadow {
                        offset: [0, 6],
                        blur: 28,
                        spread: 0,
                        color: egui::Color32::from_black_alpha(130),
                    };
                    painter.add(shadow.as_shape(rect, 0.0));
                }
                painter.image(id, rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), crate::theme::NO_TINT);
            }
            None => {
                let msg = self
                    .status
                    .clone()
                    .unwrap_or_else(|| "Drop video files here, or Ctrl+I to import · F1 for shortcuts".into());
                painter.text(
                    area.center(),
                    egui::Align2::CENTER_CENTER,
                    msg,
                    egui::FontId::proportional(crate::style::TEXT_TITLE),
                    r.text_hint,
                );
            }
        }
        // On the picture: the overlay colours, dark behind light text in every theme.
        let r = &self.theme.overlay;
        // Not full quality? Say so (proxy frames: scrubbing, or heavy sources in playback).
        if self.player.showing_proxy() {
            let label = format!("proxy {}", self.jobs.proxies.resolution().label());
            let galley = painter.layout_no_wrap(label, crate::style::semibold(crate::style::TEXT_MICRO), r.text);
            let pos = rect.right_top() + Vec2::new(-galley.size().x - 14.0, 10.0);
            // A small tag: same fill, outline and radius as the other overlays.
            let tag = Rect::from_min_size(pos, galley.size()).expand2(Vec2::new(6.0, 3.0));
            painter.add(crate::looks::real_colour(
                tag,
                crate::style::RADIUS,
                crate::theme::with_alpha(r.letterbox, 0.8),
            ));
            painter.rect_stroke(
                tag,
                crate::style::RADIUS,
                egui::Stroke::new(1.0, crate::theme::with_alpha(r.proxy_building, 0.6)),
                egui::StrokeKind::Inside,
            );
            painter.galley(pos, galley, r.proxy_building);
        }
        if self.preview.show_stats {
            let text = self.stats_text();
            let pos = area.left_top() + Vec2::new(8.0, 8.0);
            let galley = painter.layout_no_wrap(text, crate::style::mono(crate::style::TEXT_SMALL), r.text);
            let panel = Rect::from_min_size(pos, galley.size()).expand(crate::style::S8);
            if crate::looks::is_pixel() {
                // Solid, in the picture's frame: small letters over a picture don't read.
                crate::looks::pixel::picture_frame(&painter, panel);
                painter.add(crate::looks::real_colour(panel, 0.0, r.letterbox));
            } else {
                painter.add(crate::looks::real_colour(
                    panel,
                    crate::style::RADIUS,
                    crate::theme::with_alpha(r.letterbox, 0.85),
                ));
                painter.rect_stroke(
                    panel,
                    crate::style::RADIUS,
                    egui::Stroke::new(1.0, r.border_subtle),
                    egui::StrokeKind::Inside,
                );
            }
            painter.galley(pos, galley, r.text);
        }
        rect
    }

    fn stats_text(&self) -> String {
        let s = self.player.stats();
        let shown = match self.player.current_frame() {
            Some(f) if f.proxy => {
                format!("frame {}×{} (proxy {})", f.width, f.height, self.jobs.proxies.resolution().label())
            }
            Some(f) => format!("frame {}×{} (original)", f.width, f.height),
            None => "no frame".into(),
        };
        let source =
            if s.playback_source.is_empty() { String::new() } else { format!("\nplayback: {}", s.playback_source) };
        let shown = format!("{shown}{source}");
        format!("{shown}\n{}", self.stats_text_inner(&s))
    }

    fn stats_text_inner(&self, s: &void_engine::PlayerStats) -> String {
        format!(
            "presented {}  skipped {}  LATE {}  decoder switches {}  catch-ups {}\nA/V offset {:+.1} ms  audio latency {:.1} ms  underruns {}  clock ×{:.3}\ndecode slow {}  max {:.1} ms  queue min {}\ncache {} frames / {:.0} MB  hits {}\n{}\nF3 stats · Shift+F3 reset · F1 shortcuts",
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
            self.preview.ui_frames.summary(),
        )
    }
}

/// Upload the shown frame (or black for a gap) and (re)register it with egui.
/// Composite the layers on screen into the preview texture (registered with
/// egui on first use or when the output was recreated).
#[allow(clippy::too_many_arguments)]
fn upload(
    preview: &mut Preview,
    frame: &mut eframe::Frame,
    shown: &[void_engine::ShownLayer],
    zoom: Option<[f32; 4]>,
    shake: Option<void_core::ShakeView>,
    blurs: &[void_render::BlurPass],
    shapes: &[void_core::ShapeDraw],
    unkeyed: bool,
    width: u32,
    height: u32,
) {
    let Some(rs) = frame.wgpu_render_state() else { return };
    let grade_off = preview.grade_bypass;
    let Preview { renderer, texture, .. } = preview;
    // The whole canvas, or the zoom window of it (the export does the same).
    let window = void_render::zoom_window(void_render::FULL_FRAME, zoom);
    let layers: Vec<Layer> = shown
        .iter()
        .map(|l| {
            let vf = &l.frame;
            Layer {
                slot: l.slot,
                frame_id: vf.id,
                image: YuvImage {
                    width: vf.width,
                    height: vf.height,
                    layout: vf.layout,
                    planes: vf.plane_refs(),
                    color: vf.color,
                },
                // Fitted into the project canvas, then the clip's transform (as in export).
                rect: match l.native_size {
                    Some(size) => {
                        let window = if l.outside_zoom { void_render::FULL_FRAME } else { window };
                        void_render::native_layer_rect(size, [width, height], window, [width, height], &l.transform)
                    }
                    None => void_render::layer_rect([vf.width, vf.height], [width, height], window, &l.transform),
                },
                opacity: l.transform.opacity,
                key: l.key.filter(|_| !unkeyed),
                crop: l.crop,
                text: l.native_size.is_some(),
                mix: l.mix,
                vignette: l.vignette.filter(|_| !unkeyed),
                glow: l.glow.filter(|_| !unkeyed),
                grade: l.grade.clone().filter(|_| !unkeyed && !grade_off),
                effects: l.effects.filter(|_| !unkeyed),
                fill: match l.native_size {
                    Some(_) => None,
                    None => void_render::layer_fill(
                        l.blur_fill.as_ref().filter(|_| !unkeyed),
                        [vf.width, vf.height],
                        [width, height],
                        window,
                        &l.crop,
                    ),
                },
            }
        })
        .collect();
    // Layers, blur and text in the one order the export uses too.
    let recreated = renderer.compose_all(
        &rs.device,
        &rs.queue,
        &layers,
        blurs,
        window,
        [width, height],
        width,
        height,
        shake,
        None,
        shapes,
    );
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
pub(crate) struct FrameTimer {
    window_start: Option<Instant>,
    last_end: Option<Instant>,
    work: Vec<f64>,
    interval: Vec<f64>,
    shown_work: (f64, f64),
    shown_interval: Option<(f64, f64)>,
}

impl FrameTimer {
    pub(crate) fn end_frame(&mut self, start: Instant, continuous: bool) {
        let now = Instant::now();
        self.work.push((now - start).as_secs_f64() * 1000.0);
        if let Some(last) = self.last_end.replace(now)
            && continuous
        {
            self.interval.push((now - last).as_secs_f64() * 1000.0);
        }
        if !continuous {
            self.interval.clear();
            self.shown_interval = None;
        }
        let window = *self.window_start.get_or_insert(now);
        if (now - window).as_secs_f64() >= 1.0 {
            let stats =
                |v: &[f64]| (v.iter().sum::<f64>() / v.len().max(1) as f64, v.iter().copied().fold(0.0, f64::max));
            self.shown_work = stats(&self.work);
            self.shown_interval = (!self.interval.is_empty()).then(|| stats(&self.interval));
            self.work.clear();
            self.interval.clear();
            self.window_start = Some(now);
        }
    }

    pub(crate) fn summary(&self) -> String {
        let (wa, wm) = self.shown_work;
        let interval = match self.shown_interval {
            Some((a, m)) => format!("interval avg {a:.2} max {m:.2} ms"),
            None => "interval: idle (repaint on input only)".into(),
        };
        format!("UI work avg {wa:.2} max {wm:.2} ms · {interval}")
    }
}

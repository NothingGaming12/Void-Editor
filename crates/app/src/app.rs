//! The editor window: media list, preview + transport, properties, timeline.

use crate::bench::Bench;
use crate::history::History;
use crate::keymap::Keymap;
use crate::panels;
use crate::theme::Theme;
use crate::thumbs::ThumbCache;
use crate::timeline::{TimelineAction, TimelineView};
use anyhow::{Context as _, Result};
use egui::{Pos2, Rect, Vec2};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use void_core::{ClipId, Project, SourceId, Time};
use void_engine::{Player, ProxyManager, ThumbnailWorker, WaveformCache};
use void_media::HwAccel;
use void_render::{Compositor, Layer, YuvImage};

/// The editor: the project, the engine player and every piece of UI state.
///
/// The fields most modules need (project, player, selection, history,
/// settings, status) sit at the top level; the rest is grouped by the area
/// that owns it (see [`crate::state`]).
pub struct EditorApp {
    pub theme: std::sync::Arc<Theme>,
    pub player: Player,
    /// Working copy of the project; pushed to the engine with [`Self::commit`].
    pub project: Project,
    pub selection: BTreeSet<ClipId>,
    pub(crate) history: History,
    pub settings: crate::settings::Settings,
    pub keymap: Keymap,
    pub status: Option<String>,
    /// Project file, autosave, recovery and relink state.
    pub session: crate::session::Session,
    /// Bumped whenever another project replaces the open one (open, close,
    /// new, restore). Background results tagged with an older value belong
    /// to a project that is gone and are dropped (audit bug 14).
    pub generation: u64,
    /// Sources whose file is missing (recomputed on every commit).
    pub offline: Vec<SourceId>,
    pub(crate) egui_ctx: egui::Context,
    /// File dialogs (run off the UI thread).
    pub dialogs: crate::file_dialog::Dialogs,
    /// Opens links and folders (About, Storage, Export, the queue).
    pub opener: crate::opener::Opener,
    /// Timeline view: scroll/zoom, snapping, pending fit.
    pub view: crate::state::ViewState,
    /// The preview picture, its texture and overlays.
    pub(crate) preview: crate::state::Preview,
    /// Preview gestures, pickers, camera takes and clipboards.
    pub tools: crate::state::Tools,
    /// Thumbnails, waveforms, proxies, reversed renders, update check.
    pub jobs: crate::state::Background,
    /// The export dialog and the render queue.
    pub export: crate::state::Exports,
    /// Dialogs, windows and confirmation prompts.
    pub windows: crate::state::Windows,
    /// Side panel and bar state (meter, media selection, Sounds tab).
    pub panels: crate::state::Panels,
    /// Command-line options, bench and screenshot runs, start-up facts.
    pub launch: crate::state::Launch,
}

/// Drop selected ids that are no longer a clip, a zoom/blur/shake block or a
/// transition. (A block kind missing here loses its selection on the first
/// edit, and the properties panel then stops responding.)
pub(crate) fn prune_selection(project: &Project, selection: &mut std::collections::BTreeSet<ClipId>) {
    let transitions: Vec<_> = project.transitions().iter().map(|t| t.transition.id).collect();
    selection.retain(|id| project.clip(*id).is_some() || project.is_block(*id) || transitions.contains(id));
}

impl EditorApp {
    /// "VAAPI (hardware)", "NVIDIA NVDEC (experimental)" or "Software": the
    /// decoder the player started with.
    pub fn player_accel_label(&self) -> String {
        match void_media::backend::Backend::of_accel(self.player.accel()) {
            void_media::backend::Backend::Vaapi => "VAAPI (hardware)".into(),
            void_media::backend::Backend::Nvidia => "NVIDIA NVDEC (experimental)".into(),
            void_media::backend::Backend::Software => "Software".into(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cc: &eframe::CreationContext,
        files: Vec<PathBuf>,
        project_path: Option<PathBuf>,
        accel: HwAccel,
        bench: Option<(crate::bench::Kind, crate::bench::Options)>,
        fps: Option<i64>,
        max_audio_streams: Option<usize>,
        proxy_res: Option<void_engine::ProxyResolution>,
    ) -> Result<Self> {
        // Fonts take a moment to scan; do it now so the first text is instant.
        void_text::warm_up();
        let settings = crate::settings::Settings::load();
        let proxy_res = proxy_res.unwrap_or(settings.proxy_resolution());
        let rs = cc.wgpu_render_state.as_ref().context("wgpu renderer unavailable")?;
        let info = rs.adapter.get_info();
        log::info!("GPU: {} ({:?})", info.name, info.backend);
        let gpu_info = format!("{} ({:?}, {})", info.name, info.backend, info.driver_info);
        crate::report::set_gpu(&gpu_info);
        // Remove partial files and temp audio from exports killed last time.
        void_engine::export::cleanup_stale();
        let theme = std::sync::Arc::new(Theme::load_with_accent(&settings.accent));
        crate::style::install_fonts(&cc.egui_ctx);
        crate::style::apply_look(&cc.egui_ctx, &theme, settings.look());
        if (settings.ui_scale - 1.0).abs() > f32::EPSILON {
            cc.egui_ctx.set_zoom_factor(settings.ui_scale.clamp(0.5, 3.0));
        }
        // Hardware backends: the user's choices, then a detection (cached per
        // machine, so normally instant; a first run probes the decoders for
        // a few tens of milliseconds and the encoders in the background).
        // `--sw` (`accel` = software) overrides the decoder.
        use void_media::backend as hw;
        hw::configure(hw::Choice::parse(&settings.decoder), hw::Choice::parse(&settings.export_encoder));
        let hw_cache = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("void-editor");
        hw::start_detection(std::sync::Arc::new(hw::SystemProber), Some(hw::cache_file(&hw_cache)), false);
        let decode = hw::decode_backend();
        if let Some(msg) = &decode.fallback {
            hw::push_notice(msg.clone());
        }
        let accel = if accel == HwAccel::Software { HwAccel::Software } else { decode.backend.decode_accel() };
        log::info!("video decoding: {:?}", accel);
        // Preferences that are read when the engine starts (output device).
        void_audio::set_preferred_device(Some(settings.audio_device.clone()));
        void_captions::model::set_models_dir(settings.caption_models_folder.clone());
        let fps = fps.or(Some(settings.project_fps.clamp(1, 240)));

        let ctx = cc.egui_ctx.clone();
        let player = Player::new(accel, move || ctx.request_repaint())?;
        let ctx = cc.egui_ctx.clone();
        let thumb_worker = ThumbnailWorker::new(move || ctx.request_repaint());
        // Benches use a scratch queue so they never touch the user's jobs.
        let queue_dir = if bench_queue() {
            std::env::temp_dir().join(format!("void-bench-queue-{}", std::process::id()))
        } else {
            void_engine::queue::default_dir()
        };
        let mut queue = void_engine::queue::RenderQueue::open(&queue_dir);
        // Unfinished exports from the last session: ask (the window opens
        // held), or resume / discard them as Preferences say.
        if queue.held() && bench.is_none() {
            match settings.queue_restore.as_str() {
                "resume" => queue.resume(),
                "discard" => queue.discard_waiting(),
                _ => {}
            }
        }
        let queue_held = queue.held();
        let queue_foreign = !queue.owned();
        let jobs = crate::state::Background {
            thumb_worker,
            thumbs: ThumbCache::default(),
            waveforms: {
                let ctx = cc.egui_ctx.clone();
                WaveformCache::new(move || ctx.request_repaint())
            },
            proxies: {
                let ctx = cc.egui_ctx.clone();
                let m = ProxyManager::new(proxy_res, move || ctx.request_repaint());
                m.set_cache_limit(settings.proxy_cache_limit());
                m
            },
            reverse: {
                let ctx = cc.egui_ctx.clone();
                let m = void_engine::ReverseManager::new(move || ctx.request_repaint());
                m.set_cache_limit(settings.reverse_cache_limit());
                m
            },
            reverse_changes: None,
            proxy_changes: None,
            use_proxies: settings.use_proxies,
            updates: crate::update::Updates::new(),
            update_status: None,
            hw_summary_sent: false,
        };
        let export = crate::state::Exports {
            dialog: {
                let mut d = crate::export_ui::ExportDialog::from_prefs(&settings.export);
                d.force_software = settings.export_encoder == "software";
                d
            },
            queue,
            // Jobs left unfinished by the last session ask what to do.
            show_queue: bench.is_none() && std::env::args().all(|a| a != "--screenshot") && queue_held,
        };
        let view = crate::state::ViewState {
            timeline: TimelineView::default(),
            snapping: settings.snapping,
            fit_pending: false,
        };
        let launch = crate::state::Launch {
            bench: bench.map(|(k, o)| Bench::new(k, o)),
            bench_export: None,
            bench_autosave: false,
            bench_last_autosave: None,
            screenshot: None,
            max_audio_streams,
            default_fps: void_core::Rational::new(fps.unwrap_or(60), 1),
            gpu_info,
        };
        let mut app = Self {
            theme,
            player,
            project: Project::new(
                void_core::Rational::new(fps.unwrap_or(60), 1),
                settings.project_width,
                settings.project_height,
            ),
            selection: BTreeSet::new(),
            history: History::default(),
            settings,
            keymap: Keymap::load(),
            status: None,
            session: crate::session::Session::new(),
            generation: 0,
            offline: vec![],
            egui_ctx: cc.egui_ctx.clone(),
            dialogs: crate::file_dialog::Dialogs::new(cc.egui_ctx.clone()),
            opener: crate::opener::Opener::new(cc.egui_ctx.clone()),
            view,
            preview: crate::state::Preview {
                renderer: Compositor::new(),
                texture: None,
                drawn: Default::default(),
                grade_bypass: false,
                show_stats: false,
                ui_frames: FrameTimer::default(),
            },
            tools: Default::default(),
            jobs,
            export,
            windows: Default::default(),
            panels: Default::default(),
            launch,
        };
        app.player.set_audio_scrub(app.settings.audio_scrub);
        app.windows.prefs.started = crate::prefs_ui::Started::of(&app.settings);
        app.session.recent_max = app.settings.recent_projects;
        app.session.autosave_interval = app.settings.autosave_interval();
        if app.launch.bench.is_some() {
            app.preview.show_stats = true;
        } else {
            app.session.recovery = crate::session::scan_recoverable();
            // First run: the welcome flow (never in screenshot runs); otherwise
            // offer the crash report of the last run, if any.
            let keymap_exists = Keymap::user_path().is_some_and(|p| p.exists());
            if std::env::args().all(|a| a != "--screenshot") {
                if crate::onboarding::should_start(
                    app.settings.onboarding_done,
                    keymap_exists,
                    app.settings.keymap_choice_stored,
                ) {
                    app.windows.onboarding.start(app.keymap.preset(), app.settings.update_check);
                } else {
                    crate::report_ui::offer_last_crash(&mut app);
                }
            }
        }
        if let Some(p) = project_path {
            app.open_path(&p);
        }
        if !files.is_empty() {
            app.import(files, true);
        }
        // Two windows never share the render queue (audit bug 9).
        if queue_foreign {
            app.status = Some(
                "Another Void Editor window owns the render queue, so this one's queue is off (direct exports \
                 still work)."
                    .into(),
            );
        }
        Ok(app)
    }

    /// Small per-frame background work that is not editing: hand the hardware
    /// summary to the report module, run the daily update check (see `update`)
    /// and keep its result.
    fn background_checks(&mut self, ctx: &egui::Context) {
        if self.launch.bench.is_some() || self.launch.screenshot.is_some() {
            return;
        }
        if !self.jobs.hw_summary_sent
            && !void_media::backend::detecting()
            && let Some(d) = void_media::backend::detection()
        {
            crate::report::set_backends(&d.summary());
            self.jobs.hw_summary_sent = true;
        }
        // Not while the first-run flow is open: its last screen asks first.
        let hold = self.windows.onboarding.open;
        if let Some(done) = self.jobs.updates.tick(&mut self.settings, hold, ctx) {
            self.jobs.update_status = Some(crate::update::describe(&done.found));
            if done.changed {
                self.settings.save();
            }
        }
    }

    /// The playhead snapped to a timeline frame: the time the zoom is
    /// evaluated at (the export evaluates it at each output frame).
    pub(crate) fn zoom_time(&self) -> Time {
        let fps = self.project.frame_rate;
        Time::from_frame(self.player.position().to_frame(fps), fps)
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
    fn pick_key_colour(&mut self, frame: &eframe::Frame, at: [f32; 2]) {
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

    /// Apply an undoable edit. `f` returns whether it changed anything.
    /// A field edit still open is closed first as its own step (bug 7).
    pub fn edit(&mut self, label: &str, f: impl FnOnce(&mut Project) -> bool) {
        self.close_live();
        let before = self.project.clone();
        if f(&mut self.project) {
            self.history.push(label, before);
            self.status = None;
            self.commit();
        }
    }

    /// A continuous edit step (dragging a volume, …): applied and heard live;
    /// `done` closes it as a single undo step.
    pub fn apply_live(&mut self, label: &str, edited: Project, done: bool) {
        let before = std::mem::replace(&mut self.project, edited);
        self.history.live(label, before, &self.project, done);
        self.commit();
    }

    /// Close an open live gesture with this label as one undo step (no-op
    /// if there is none).
    pub fn finish_live(&mut self, label: &str) {
        self.history.finish_live(label, &self.project);
    }

    /// Close any open live gesture as its own undo step (audit bug 7). The
    /// history does this itself on every push, undo, redo and jump; this is
    /// for the other moments a field edit must not stay open across: export
    /// start, queueing, saving.
    pub fn close_live(&mut self) {
        self.history.close_live(&self.project);
    }

    /// Once per frame, before the UI: a gesture is open only while its
    /// widget has keyboard focus or is being dragged. A field that stopped
    /// being drawn while focused (a selection change, the panel switching
    /// sections) never reports "done"; egui drops its focus, and the gesture
    /// is closed here instead of merging with the next one (audit bug 7).
    pub(crate) fn close_abandoned_live(&mut self, ctx: &egui::Context) {
        if !self.history.is_live() {
            return;
        }
        let focused = ctx.memory(|m| m.focused().is_some());
        let held = ctx.dragged_id().is_some() || ctx.input(|i| i.pointer.any_down());
        if !focused && !held {
            self.close_live();
        }
    }

    /// Replace the project with an edited copy (from a timeline gesture).
    fn apply_edited(&mut self, label: &str, edited: Project) {
        self.close_live();
        let before = std::mem::replace(&mut self.project, edited);
        self.history.push(label, before);
        self.commit();
    }

    /// Which reversed clips are still waiting for their render (the timeline
    /// says "preparing" on them).
    pub(crate) fn refresh_reverse_pending(&mut self) {
        self.view.timeline.reverse_pending = self
            .project
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter(|c| c.reverse)
            .filter(|c| {
                void_engine::reverse::clip_need(&self.project, c.id)
                    .is_some_and(|n| self.jobs.reverse.status(&n) != void_engine::ReverseStatus::Ready)
            })
            .map(|c| c.id)
            .collect();
    }

    /// Push the working project to the engine.
    pub fn commit(&mut self) {
        // Forget selected clips that no longer exist.
        prune_selection(&self.project, &mut self.selection);
        self.offline = void_engine::offline_sources(&self.project);
        self.view.timeline.offline = self.offline.clone();
        self.session.touch();
        self.jobs.reverse.request(&self.project);
        self.refresh_reverse_pending();
        self.player.set_project(Arc::new(self.project.clone()));
    }
}

impl eframe::App for EditorApp {
    fn on_exit(&mut self) {
        // Closing was confirmed (saved, discarded, or nothing to save): the
        // autosave isn't needed for recovery.
        self.session.shutdown();
        self.remember_export_settings();
        // A running queued export stops (partial file removed) and stays queued.
        self.export.queue.shutdown(std::time::Duration::from_secs(5));
        // Never leave a partial export behind (cleanup_stale is the backstop).
        if let Some(job) = &self.export.dialog.job
            && !job.finished()
            && !job.cancel_and_wait(std::time::Duration::from_secs(5))
        {
            log::warn!("export did not stop in time; its partial file is removed at the next start");
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let frame_start = Instant::now();
        crate::screenshot::step(self, &ctx);

        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            // A dropped project opens (after the unsaved-changes prompt); media imports.
            let (projects, media): (Vec<_>, Vec<_>) = dropped
                .into_iter()
                .partition(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(void_core::file::EXTENSION)));
            if let Some(p) = projects.into_iter().next() {
                self.request(crate::session::Pending::Open(Some(p)), &ctx);
            }
            if !media.is_empty() {
                self.import(media, false);
            }
        }
        self.close_abandoned_live(&ctx);
        self.handle_keys(&ctx);
        crate::camera_ui::step_countdown(self, &ctx);
        crate::camera_ui::step(self, &ctx);
        self.step_anim_preview();
        if let Some(message) = self.opener.poll() {
            self.status = Some(message);
        }
        // Hardware fallbacks (a backend chosen but unavailable, a decoder
        // that failed mid-file, an export that switched to software).
        // A worker's internal error (audit bug 3) wins over other notices.
        let notices = void_media::backend::take_notices();
        if let Some(message) = notices.iter().find(|m| m.contains("internal error")).or(notices.last()) {
            self.status = Some(message.clone());
        }
        // A background thread panicked: offer its crash report (bug 3).
        crate::report_ui::check_worker_panics(self);
        match self.dialogs.poll() {
            Some(Ok((purpose, paths))) => self.on_dialog(purpose, paths, &ctx),
            Some(Err(purpose)) => {
                log::info!("dropped a file dialog answer ({purpose:?}) for a project that was closed");
                self.status = Some("A different project is open now: the file dialog's choice was not used.".into());
            }
            None => {}
        }
        self.jobs.thumbs.ingest(&ctx, &self.jobs.thumb_worker);
        // Hand newly ready proxies to the player.
        let changes = self.jobs.proxies.changes();
        if self.jobs.proxy_changes != Some(changes) {
            self.jobs.proxy_changes = Some(changes);
            self.player.set_proxies(self.jobs.proxies.ready(), self.jobs.use_proxies);
        }
        // …and newly finished reversed renders.
        let changes = self.jobs.reverse.changes();
        if self.jobs.reverse_changes != Some(changes) {
            self.jobs.reverse_changes = Some(changes);
            self.player.set_reversed(self.jobs.reverse.ready());
            self.refresh_reverse_pending();
        }

        if let Some(b) = &mut self.launch.bench {
            if b.before_update(&mut self.player) {
                if self.launch.bench_autosave {
                    let s = self.session.autosave_stats();
                    println!(
                        "  autosaves during bench: {} writes, {:.0} KB each, write time last {:.1} ms / max {:.1} ms (background thread){}",
                        s.writes,
                        s.bytes as f64 / 1024.0,
                        s.last_ms,
                        s.max_ms,
                        s.error.map(|e| format!(", ERROR {e}")).unwrap_or_default()
                    );
                    self.launch.bench_autosave = false; // report once
                }
                if let Some(job) = self.export.dialog.job.as_ref().filter(|j| !j.finished()) {
                    let p = job.progress.lock();
                    println!(
                        "  export during bench: {:?}, {}/{} frames, {:.0} frames/s, encoder {}",
                        p.phase,
                        p.frames_done,
                        p.frames_total,
                        p.fps(),
                        p.encoder
                    );
                    drop(p);
                    job.cancel_and_wait(std::time::Duration::from_secs(5));
                }
                if let Some(j) =
                    self.export.queue.jobs().iter().find(|j| j.status == void_engine::queue::JobStatus::Running)
                {
                    let p = j.progress.as_ref().map(|p| p.lock().clone());
                    if let Some(p) = p {
                        println!(
                            "  queued export during bench: {:?}, {}/{} frames, {:.0} frames/s, encoder {}",
                            p.phase,
                            p.frames_done,
                            p.frames_total,
                            p.fps(),
                            p.encoder
                        );
                    }
                }
                if bench_queue() {
                    self.export.queue.cancel_all_and_clear(std::time::Duration::from_secs(5));
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if b.is_started()
                && let Some(path) = self.launch.bench_export.take()
            {
                let project = self.player.project().clone();
                if bench_queue() {
                    crate::export_ui::start_bench_queued(
                        &mut self.export.dialog,
                        &mut self.export.queue,
                        &project,
                        path,
                    );
                } else {
                    crate::export_ui::start_bench(&mut self.export.dialog, project, path, &ctx);
                }
            }
            ctx.request_repaint();
        }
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
            self.preview.drawn.zoom = zoom;
            self.preview.drawn.shake = shake;
            self.preview.drawn.unkeyed = unkeyed;
            self.preview.drawn.bypass = self.preview.grade_bypass;
            let (w, h) = (self.project.width, self.project.height);
            let shown = self.player.layers();
            upload(
                &mut self.preview.renderer,
                &mut self.preview.texture,
                frame,
                &shown,
                zoom,
                shake.filter(|_| !unkeyed),
                &blurs,
                &shapes,
                unkeyed,
                self.preview.grade_bypass,
                w,
                h,
            );
            if let Some(rs) = frame.wgpu_render_state() {
                // Before the first transition plays, not during it.
                self.preview.renderer.prepare_pairs(&rs.device, &self.player.transition_slots());
            }
            self.preview.drawn.blurs = blurs;
            self.preview.drawn.shapes = shapes;
            if let (Some(b), Some(t)) = (&mut self.launch.bench, self.player.shown_time()) {
                b.on_presented(&self.player, t);
            }
        }
        if let Some(at) = self.tools.pick_request.take() {
            self.pick_key_colour(frame, at);
            ctx.request_repaint();
        }
        if self.player.is_playing() {
            ctx.request_repaint();
        }
        if std::mem::take(&mut self.view.fit_pending) {
            self.view.timeline.request_fit(self.project.duration());
        }

        // Bars and the timeline span the window; the side panels flank the preview.
        let bar = |fill| egui::Frame::NONE.fill(fill).inner_margin(egui::Margin::symmetric(crate::style::S8 as i8, 0));
        let panel_fill = self.theme.roles.panel;
        egui::Panel::top("menu")
            .exact_size(crate::style::TOP_BAR_H)
            .frame(bar(panel_fill))
            .show(ui, |ui| panels::menu_bar(self, ui));
        egui::Panel::bottom("status")
            .exact_size(crate::style::STATUS_BAR_H)
            .frame(bar(panel_fill))
            .show(ui, |ui| panels::status_bar(self, ui));
        let timeline_panel = egui::Panel::bottom("timeline")
            .resizable(true)
            .default_size(300.0)
            .min_size(140.0)
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let project = self.player.project().clone();
                self.view.timeline.transition_length = self.transition_length();
                self.view.timeline.fade_length = self.fade_length();
                self.view.timeline.show(
                    ui,
                    &self.theme,
                    &project,
                    &mut self.player,
                    &mut self.selection,
                    &self.jobs.thumbs,
                    &self.jobs.waveforms,
                    self.view.snapping,
                )
            });
        self.windows.onboarding.rects.timeline = Some(timeline_panel.response.rect);
        let action = timeline_panel.inner;
        match action {
            Some(TimelineAction::AddTrack(kind)) => self.edit("Add track", |p| {
                p.add_track(kind);
                true
            }),
            Some(TimelineAction::DeleteTrack(id)) => self.request_delete_track(id),
            Some(TimelineAction::PlaceSource(src, at, video_min)) => {
                self.edit("Place clip", |p| !p.place_source_at(src, at, video_min).is_empty())
            }
            Some(TimelineAction::PlaceSound(path, at, audio_min)) => self.place_sound(&path, at, audio_min),
            Some(TimelineAction::Edit(label, edited)) => self.apply_edited(label, edited),
            Some(TimelineAction::Live { label, project, done }) => self.apply_live(label, project, done),
            None => {}
        }
        if (self.launch.bench.is_none() || bench_queue()) && self.launch.screenshot.is_none() {
            let wake = ctx.clone();
            self.export.queue.update(self.export.dialog.busy(), move || wake.request_repaint());
        }
        crate::export_ui::show(self, &ctx);
        crate::queue_ui::show(self, &ctx);
        // Bench and screenshot runs quit without asking.
        let prompts = self.launch.bench.is_none() && self.launch.screenshot.is_none();
        crate::new_project::show(self, &ctx);
        crate::tts::show(self, &ctx);
        crate::bleep::show(self, &ctx);
        crate::captions_ui::show(self, &ctx);
        crate::silence_ui::show(self, &ctx);
        crate::frames::show(self, &ctx);
        crate::ramp_ui::show(self, &ctx);
        crate::history_ui::show(self, &ctx);
        crate::frames::poll(self);
        crate::panels::remove_media_prompt(self, &ctx);
        crate::panels::delete_track_prompt(self, &ctx);
        crate::session::show(self, &ctx, prompts);
        if self.launch.bench_autosave && self.launch.bench.as_ref().is_some_and(|b| b.is_started()) {
            // Bench: an edit-equivalent change and an autosave every second.
            if self.launch.bench_last_autosave.is_none_or(|t| t.elapsed().as_secs_f64() >= 1.0) {
                self.launch.bench_last_autosave = Some(Instant::now());
                self.session.touch();
                self.autosave_now();
            }
        } else if self.launch.screenshot.is_none() {
            self.autosave_tick(&ctx);
        }
        let mut open = self.windows.show_cheat_sheet;
        if self.windows.shortcuts.show(&ctx, &mut open, &mut self.keymap, &self.theme) {
            self.windows.prefs.open_at(crate::prefs_ui::Section::Keyboard);
        }
        crate::prefs_ui::show(self, &ctx);
        crate::keymap_presets::welcome(self, &ctx);
        crate::onboarding::show(self, &ctx);
        crate::report_ui::show(self, &ctx);
        self.background_checks(&ctx);
        self.windows.show_cheat_sheet = open;
        egui::Panel::bottom("transport")
            .exact_size(crate::style::TOOL_BAR_H)
            .frame(bar(panel_fill))
            .show(ui, |ui| panels::tool_bar(self, ui));
        let side = egui::Frame::NONE.fill(panel_fill).inner_margin(egui::Margin::same(crate::style::S8 as i8));
        let media = egui::Panel::left("media")
            .resizable(true)
            .default_size(240.0)
            .frame(side)
            .show(ui, |ui| panels::media_list(self, ui));
        let properties = egui::Panel::right("properties")
            .resizable(true)
            .default_size(250.0)
            .frame(side)
            .show(ui, |ui| panels::properties(self, ui));
        let preview = egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(self.theme.roles.letterbox))
            .show(ui, |ui| self.preview(ui));
        // Where the welcome tour points (a rectangle each, one frame old at most).
        self.windows.onboarding.rects.media = Some(media.response.rect);
        self.windows.onboarding.rects.properties = Some(properties.response.rect);
        self.windows.onboarding.rects.preview = Some(preview.response.rect);

        let continuous = self.player.is_playing() || self.launch.bench.is_some();
        self.preview.ui_frames.end_frame(frame_start, continuous);
        if let Some(b) = &mut self.launch.bench {
            b.record_work(frame_start.elapsed());
        }
    }
}

impl EditorApp {
    fn preview(&mut self, ui: &mut egui::Ui) {
        if self.project.sources.is_empty() && self.session.path.is_none() && self.launch.bench.is_none() {
            crate::session::start_screen(self, ui);
            return;
        }
        let canvas = self.preview_picture(ui);
        if self.launch.bench.is_none() {
            crate::preview_handles::show(self, ui, canvas);
        }
    }

    /// Draw the composited picture (and overlays); returns its screen rect.
    fn preview_picture(&mut self, ui: &mut egui::Ui) -> Rect {
        let r = &self.theme.roles;
        let area = ui.max_rect().shrink(8.0);
        let painter = ui.painter_at(ui.max_rect());
        let (w, h) = (self.project.width as f32, self.project.height as f32);
        let scale = (area.width() / w).min(area.height() / h);
        let rect = Rect::from_center_size(area.center(), Vec2::new(w, h) * scale);
        match self.preview.texture.filter(|_| self.player.has_picture()) {
            Some(id) => {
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
        // Not full quality? Say so (proxy frames: scrubbing, or heavy sources in playback).
        if self.player.showing_proxy() {
            let label = format!("proxy {}", self.jobs.proxies.resolution().label());
            let galley = painter.layout_no_wrap(label, crate::style::semibold(crate::style::TEXT_MICRO), r.text);
            let pos = rect.right_top() + Vec2::new(-galley.size().x - 14.0, 10.0);
            // A small tag: same fill, outline and radius as the other overlays.
            let tag = Rect::from_min_size(pos, galley.size()).expand2(Vec2::new(6.0, 3.0));
            painter.rect_filled(tag, crate::style::RADIUS, crate::theme::with_alpha(r.letterbox, 0.8));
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
            painter.rect_filled(panel, crate::style::RADIUS, crate::theme::with_alpha(r.letterbox, 0.85));
            painter.rect_stroke(
                panel,
                crate::style::RADIUS,
                egui::Stroke::new(1.0, r.border_subtle),
                egui::StrokeKind::Inside,
            );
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
    renderer: &mut Compositor,
    texture: &mut Option<egui::TextureId>,
    frame: &mut eframe::Frame,
    shown: &[void_engine::ShownLayer],
    zoom: Option<[f32; 4]>,
    shake: Option<void_core::ShakeView>,
    blurs: &[void_render::BlurPass],
    shapes: &[void_core::ShapeDraw],
    unkeyed: bool,
    grade_off: bool,
    width: u32,
    height: u32,
) {
    let Some(rs) = frame.wgpu_render_state() else { return };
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
    fn end_frame(&mut self, start: Instant, continuous: bool) {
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

    fn summary(&self) -> String {
        let (wa, wm) = self.shown_work;
        let interval = match self.shown_interval {
            Some((a, m)) => format!("interval avg {a:.2} max {m:.2} ms"),
            None => "interval: idle (repaint on input only)".into(),
        };
        format!("UI work avg {wa:.2} max {wm:.2} ms · {interval}")
    }
}

/// `VOID_BENCH_QUEUE=1` makes `--bench-export` go through the render queue
/// (to measure playback while a queued job runs) instead of the dialog's job.
fn bench_queue() -> bool {
    std::env::var_os("VOID_BENCH_QUEUE").is_some()
}

impl EditorApp {
    /// Size of new untitled projects (Preferences > General).
    pub fn default_size(&self) -> (u32, u32) {
        (
            void_core::sane_dim(self.settings.project_width, 1920),
            void_core::sane_dim(self.settings.project_height, 1080),
        )
    }
}

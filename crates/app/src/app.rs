//! The editor window: media list, preview + transport, properties, timeline.

use crate::bench::Bench;
use crate::history::History;
use crate::keymap::Keymap;
use crate::panels;
use crate::theme::Theme;
use crate::thumbs::ThumbCache;
use crate::timeline::{TimelineAction, TimelineView};
use anyhow::{Context as _, Result};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use void_core::{ClipId, Project, SourceId};
use void_engine::{Player, ProxyManager, ThumbnailWorker, WaveformCache};
use void_media::HwAccel;
use void_render::Compositor;

/// Least height, points, of the side panels and the preview in a look with floating panels.
const SIDE_PANEL_MIN_H: f32 = 150.0;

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
    /// Local usage statistics (Preferences > Statistics): counted through
    /// one `record` call per event, written off the UI thread.
    pub stats: crate::stats::Stats,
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
    /// "VAAPI (hardware)", "D3D11VA (hardware)", "NVIDIA NVDEC (experimental)" or "Software": the
    /// decoder the player started with.
    pub fn player_accel_label(&self) -> String {
        match void_media::backend::Backend::of_accel(self.player.accel()) {
            void_media::backend::Backend::Vaapi => "VAAPI (hardware)".into(),
            void_media::backend::Backend::Nvidia => "NVIDIA NVDEC (experimental)".into(),
            void_media::backend::Backend::D3d11va => "D3D11VA (hardware)".into(),
            // AMF only encodes: never a decoder.
            void_media::backend::Backend::Software | void_media::backend::Backend::Amf => "Software".into(),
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
        // The look of the interface, before its fonts and colours are set up.
        let looks = crate::looks::Looks::new(rs);
        crate::looks::set_current(looks.resolve(settings.interface_look()).0);
        // A chosen theme that is gone or damaged falls back to the default, with a notice.
        let chosen = crate::themes::store::choose(&settings);
        let theme = crate::looks::current().dress(chosen.theme);
        let (theme, theme_problem) = (std::sync::Arc::new(theme), chosen.problem);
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
        let hw_cache = void_media::paths::cache().unwrap_or_else(|| std::env::temp_dir().join("void-editor"));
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
            installer: Default::default(),
            // Never in benches and screenshots (no thread, nothing shown).
            discord: if bench.is_none() && std::env::args().all(|a| a != "--screenshot") {
                crate::discord::Presence::start(settings.discord_presence)
            } else {
                crate::discord::Presence::disabled()
            },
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
            counted: Default::default(),
        };
        let mut timeline = TimelineView::default();
        timeline.set_track_height(settings.track_height);
        let view = crate::state::ViewState {
            timeline,
            snapping: settings.snapping,
            fit_pending: false,
            track_height_unsaved: false,
            chrome: crate::titlebar::Chrome::new(settings.title_bar(), settings.window),
            looks,
        };
        let launch = crate::state::Launch {
            bench: bench.map(|(k, o)| Bench::new(k, o)),
            bench_export: None,
            bench_captions: None,
            bench_autosave: false,
            bench_last_autosave: None,
            screenshot: None,
            max_audio_streams,
            default_fps: void_core::Rational::new(fps.unwrap_or(60), 1),
            gpu_info,
            effects_override: Default::default(),
            bench_ui: None,
            props_width: None,
            timeline_height: None,
            confirm_update: None,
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
            // Benches and screenshots read the file but never write it.
            stats: crate::stats::Stats::open(
                settings.stats_enabled,
                bench.is_none() && std::env::args().all(|a| a != "--screenshot"),
            ),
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
                composited: false,
                drawn: Default::default(),
                grade_bypass: false,
                show_stats: false,
                ui_frames: Default::default(),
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
                    app.windows.onboarding.start(
                        app.keymap.preset(),
                        app.settings.update_check,
                        app.settings.discord_presence,
                    );
                } else {
                    crate::report_ui::offer_last_crash(&app.settings, &mut app.windows.report);
                }
                // Existing users hear about the Discord presence once (new
                // installs read it on the welcome flow's last screen).
                app.windows.notices.theme = theme_problem;
                app.windows.notices.discord =
                    crate::notices::discord_notice_due(app.settings.discord_notice_shown, app.windows.onboarding.open);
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
        crate::update_ui::step(self, ctx);
    }

    /// Apply an undoable edit. `f` returns whether it changed anything.
    /// A field edit still open is closed first as its own step (bug 7).
    ///
    /// The snapshot is a shallow clone: `f`'s first write to a collection the
    /// snapshot shares copies that collection only ([`void_core::Shared`]).
    pub fn edit(&mut self, label: &str, f: impl FnOnce(&mut Project) -> bool) {
        self.close_live();
        let before = self.project.clone();
        self.history.skip_used_ids(&mut self.project);
        if f(&mut self.project) {
            self.count_edit(label, &before);
            self.history.push(label, before);
            self.status = None;
            self.commit();
        }
    }

    /// A continuous edit step (dragging a volume, …): applied and heard live;
    /// `done` closes it as a single undo step. `edited` is usually a clone of
    /// [`Self::project`] with one change, which copied only what changed.
    pub fn apply_live(&mut self, label: &str, edited: Project, done: bool) {
        let before = std::mem::replace(&mut self.project, edited);
        if done {
            self.count_edit(label, &before);
        }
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
        self.count_edit(label, &before);
        self.history.push(label, before);
        self.commit();
    }

    /// The statistics hook of every edit: the events its undo label stands
    /// for (see `stats::edit_events`), never anything about its content.
    fn count_edit(&mut self, label: &str, before: &Project) {
        let clips = |p: &Project| p.tracks.iter().map(|t| t.clips.len()).sum::<usize>();
        for e in crate::stats::edit_events(label, (clips(before), clips(&self.project))) {
            self.stats.record(e);
        }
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

    /// Push the working project to the engine. The engine's copy shares
    /// the project's collections (a shallow clone, no deep copy).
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
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.view.chrome.raw_input(ctx, raw_input);
        crate::screenshot::input(self, raw_input);
    }

    fn on_exit(&mut self) {
        // Closing was confirmed (saved, discarded, or nothing to save): the
        // autosave isn't needed for recovery.
        self.session.shutdown();
        self.remember_export_settings();
        // An updated version that got as far as a clean exit works.
        if self.launch.confirm_update.take().is_some() {
            crate::update::restart::confirm();
        }
        // The window's size, position and maximised state, for the next start.
        if self.remembers_window() && self.settings.window != self.view.chrome.memory {
            self.settings.window = self.view.chrome.memory;
            self.settings.save();
        }
        // Clear the Discord presence (a local message to the Discord app).
        self.jobs.discord.shutdown(std::time::Duration::from_secs(1));
        // Write the statistics counted since the last write.
        self.stats.shutdown(std::time::Duration::from_secs(1));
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
        // The window's state, the Title bar setting and an edge resize.
        if self.view.looks.is_new() {
            self.follow_look(&ctx, frame);
            ui.reset_style();
        }
        let remember = self.remembers_window();
        self.view.chrome.begin_frame(&ctx, self.settings.title_bar(), remember);
        // A window dragged by its title row moves before any window is laid out.
        crate::widgets::title_drags(&ctx);
        // The design effects in force this frame (settings, then command-line overrides).
        let effects = self.launch.effects_override.apply(self.settings.effects());
        crate::design::set_effects(&ctx, effects);
        // Shadows follow the effects quality (`--effects` included); a compare while unchanged.
        let look = crate::style::Look {
            quality: effects.quality,
            reduce_motion: effects.reduce_motion,
            ..self.settings.look()
        };
        crate::style::ensure_look(&ctx, &self.theme, look);
        if let Some(b) = &mut self.launch.bench {
            b.effects = effects;
            b.icons = Some(crate::icons::cache::stats(&ctx));
            if b.is_started() && self.launch.bench_ui.as_deref() == Some("export") {
                self.export.dialog.open = true;
            }
        }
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
        crate::stats_ui::frame(self, &ctx);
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
        crate::report_ui::check_worker_panics(&self.settings, &mut self.windows.report);
        match self.dialogs.poll() {
            Some(Ok((purpose, paths))) => self.on_dialog(purpose, paths, &ctx),
            Some(Err(purpose)) => {
                log::info!("dropped a file dialog answer ({purpose:?}) for a project that was closed");
                self.status = Some("A different project is open now: the file dialog's choice was not used.".into());
            }
            None => {}
        }
        self.jobs.thumbs.ingest(&ctx, &self.jobs.thumb_worker);
        // Proxy builds wait while playback runs (they share the GPU's video
        // engine with the playback decoder).
        self.jobs.proxies.set_playing(self.player.is_playing());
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
                && let Some(model) = self.launch.bench_captions.take()
            {
                let started = self.windows.captions.start_bench(&self.project, model);
                println!("bench captions: {}", if started { "started" } else { "no audio track" });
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
        self.redraw_preview(frame);
        self.begin_look(&ctx, frame);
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
        // A look may float them instead (`looks::frame`; neutral in the default look).
        use crate::looks::{self, Part};
        let own = looks::is_own();
        let sizes = looks::metrics();
        let bar = |fill| egui::Frame::NONE.fill(fill).inner_margin(egui::Margin::symmetric(crate::style::S8 as i8, 0));
        let panel_fill = self.theme.roles.panel;
        // The custom title bar holds the menus and ends in the window
        // buttons, flush with the window's right edge; the system mode keeps
        // the plain menu bar under the system's title bar.
        let (top_h, top_frame) = if self.view.chrome.custom() {
            let m = egui::Margin { left: crate::style::S8 as i8, right: 0, top: 0, bottom: 0 };
            (sizes.title_bar_h, egui::Frame::NONE.fill(panel_fill).inner_margin(m))
        } else {
            (sizes.menu_bar_h, bar(panel_fill))
        };
        let top = egui::Panel::top("menu")
            .exact_size(looks::outer_height(Part::Top, top_h))
            .frame(looks::frame(Part::Top, top_frame))
            .show_separator_line(!own)
            .show(ui, |ui| panels::menu_bar(self, ui));
        // Floating windows stay below the bar and its menus (#95).
        crate::widgets::set_top_bar_bottom(&ctx, top.response.rect.bottom());
        egui::Panel::bottom("status")
            .exact_size(looks::outer_height(Part::Status, sizes.status_bar_h))
            .frame(looks::frame(Part::Status, bar(panel_fill)))
            .show_separator_line(!own)
            .show(ui, |ui| panels::status_bar(self, ui));
        let mut timeline_panel =
            egui::Panel::bottom(looks::panel_id("timeline")).resizable(true).default_size(300.0).min_size(140.0);
        if let Some(h) = self.launch.timeline_height {
            timeline_panel = timeline_panel.exact_size(h);
        }
        if own {
            // The tools and a strip of the side panels always fit above it.
            let tools = looks::outer_height(Part::Tools, sizes.tool_bar_h);
            let room = (ui.available_height() - tools - SIDE_PANEL_MIN_H).max(140.0);
            timeline_panel = match self.launch.timeline_height {
                Some(h) => timeline_panel.exact_size(h.min(room)),
                None => timeline_panel.max_size(room),
            };
        }
        let timeline_panel = timeline_panel.frame(looks::frame(Part::Timeline, egui::Frame::NONE));
        let timeline_panel = timeline_panel.show_separator_line(!own).show(ui, |ui| {
            let project = self.player.project().clone();
            self.view.timeline.transition_length = self.transition_length();
            self.view.timeline.fade_length = self.fade_length();
            let action = self.view.timeline.show(
                ui,
                &self.theme,
                &project,
                &mut self.player,
                &mut self.selection,
                &self.jobs.thumbs,
                &self.jobs.waveforms,
                self.view.snapping,
            );
            // Its slider and Alt+wheel: remembered once the hand is off them.
            let height = self.view.timeline.track_height();
            if height != self.settings.track_height {
                self.settings.track_height = height;
                self.view.track_height_unsaved = true;
            }
            if self.view.track_height_unsaved && !ui.input(|i| i.pointer.any_down() || i.is_scrolling()) {
                self.view.track_height_unsaved = false;
                self.settings.save();
            }
            action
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
        crate::queue_ui::show(&mut self.export, &self.opener, &self.theme, &mut self.status, &ctx);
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
        crate::versions_ui::show(self, &ctx);
        crate::templates_ui::show(self, &ctx);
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
        crate::themes::ui::show(self, &ctx);
        crate::keymap_presets::welcome(self, &ctx);
        crate::onboarding::show(self, &ctx);
        crate::notices::step(self, &ctx);
        crate::notices::show(self, &ctx);
        crate::report_ui::show(self, &ctx);
        self.background_checks(&ctx);
        self.windows.show_cheat_sheet = open;
        egui::Panel::bottom("transport")
            .exact_size(looks::outer_height(Part::Tools, sizes.tool_bar_h))
            .frame(looks::frame(Part::Tools, bar(panel_fill)))
            .show_separator_line(!own)
            .show(ui, |ui| panels::tool_bar(self, ui));
        let side = egui::Frame::NONE.fill(panel_fill).inner_margin(egui::Margin::same(crate::style::S8 as i8));
        let media = egui::Panel::left(looks::panel_id("media"))
            .resizable(true)
            .default_size(240.0 + 2.0 * sizes.gap)
            .frame(looks::frame(Part::Left, side))
            .show_separator_line(!own)
            .show(ui, |ui| panels::media_list(self, ui));
        let mut properties = egui::Panel::right(looks::panel_id("properties"))
            .resizable(true)
            .default_size(250.0)
            .min_size(crate::style::PROPS_MIN_W);
        if own {
            // Room for the gap, the roomier padding and the larger text.
            properties = properties.default_size(292.0).min_size(crate::style::PROPS_MIN_W + 40.0);
        }
        if let Some(w) = self.launch.props_width {
            // As if dragged to `w`: content that can't shrink still widens it.
            properties = properties.default_size(w);
        }
        let properties = properties
            .frame(looks::frame(Part::Right, side))
            .show_separator_line(!own)
            .show(ui, |ui| panels::properties(self, ui));
        let preview = egui::CentralPanel::default()
            .frame(looks::frame(
                Part::Centre(self.shows_start_screen()),
                egui::Frame::NONE.fill(self.theme.roles.letterbox),
            ))
            .show(ui, |ui| self.preview(ui));
        // Where the welcome tour points (a rectangle each, one frame old at most).
        self.windows.onboarding.rects.media = Some(media.response.rect);
        self.windows.onboarding.rects.properties = Some(properties.response.rect);
        self.windows.onboarding.rects.preview = Some(preview.response.rect);

        crate::widgets::focus_ring(&ctx, &self.theme);
        crate::widgets::file_drop_highlight(&ctx, &self.theme);
        crate::widgets::pop_in_layers(&ctx);
        self.view.chrome.end_frame(&ctx, &self.theme);
        crate::screenshot::remember_texts(self, &ctx);
        self.finish_look(&ctx, frame, preview.response.rect);
        self.follow_look(&ctx, frame);

        let continuous = self.player.is_playing() || self.launch.bench.is_some();
        self.preview.ui_frames.end_frame(frame_start, continuous);
        if let Some(b) = &mut self.launch.bench {
            b.record_work(frame_start.elapsed());
        }
    }
}

/// `VOID_BENCH_QUEUE=1` makes `--bench-export` go through the render queue
/// (to measure playback while a queued job runs) instead of the dialog's job.
fn bench_queue() -> bool {
    std::env::var_os("VOID_BENCH_QUEUE").is_some()
}

impl EditorApp {
    /// Follow the Look chosen in Preferences (`--look` until then): fonts, sizes,
    /// colours and material change together, between two frames: sizes, fonts
    /// and zoom reach egui with the next one, and a frame laid out half in
    /// each look would leave its panels at a width of neither.
    fn follow_look(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(rs) = frame.wgpu_render_state() else { return };
        let Some((look, why)) = self.view.looks.follow(self.settings.interface_look(), ctx, rs) else { return };
        if why.is_some() {
            self.status = why;
        }
        if look != crate::looks::current() {
            crate::looks::set_current(look);
            crate::style::install_fonts(ctx);
            self.reload_theme(ctx);
            ctx.request_repaint();
        }
    }

    /// What the look draws behind the interface (nothing in the default look).
    fn begin_look(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let changed = std::mem::take(&mut self.preview.composited);
        use crate::looks::LookId;
        let Some(rs) = frame.wgpu_render_state() else { return };
        match crate::looks::current() {
            LookId::Default => return,
            LookId::FrutigerAero => return self.view.looks.aero.begin(ctx, rs),
            LookId::CozyPixel => return self.view.looks.pixel.begin(ctx),
            LookId::LiquidGlass => {}
        }
        let shown = self.preview.texture.is_some() && self.player.has_picture() && !self.shows_start_screen();
        let scene = crate::looks::glass::Scene {
            picture: self.preview.renderer.output_view().filter(|_| shown),
            changed,
            playing: self.player.is_playing(),
            still: crate::design::effects(ctx).reduce_motion,
            at_once: self.launch.screenshot.is_some(),
        };
        self.view.looks.glass.begin(ctx, rs, scene);
    }

    /// Turn the painted interface into the look's material.
    fn finish_look(&mut self, ctx: &egui::Context, frame: &eframe::Frame, preview: egui::Rect) {
        use crate::looks::LookId;
        let Some(rs) = frame.wgpu_render_state() else { return };
        let preview = if self.shows_start_screen() { egui::Rect::NOTHING } else { preview };
        let skip = [preview, self.view.timeline.lanes_rect];
        match crate::looks::current() {
            LookId::Default => {}
            LookId::LiquidGlass => self.view.looks.glass.finish(ctx, rs, &skip),
            LookId::FrutigerAero => self.view.looks.aero.finish(ctx, rs, &skip),
            LookId::CozyPixel => self.view.looks.pixel.finish(ctx, self.preview.texture),
        }
    }

    /// The preview's place shows the start screen (no project, no media).
    pub(crate) fn shows_start_screen(&self) -> bool {
        self.project.sources.is_empty() && self.session.path.is_none() && self.launch.bench.is_none()
    }

    /// Whether this run remembers the window's size for the next start
    /// (bench and screenshot runs leave it alone).
    pub(crate) fn remembers_window(&self) -> bool {
        self.launch.bench.is_none() && self.launch.screenshot.is_none()
    }

    /// Size of new untitled projects (Preferences > General).
    pub fn default_size(&self) -> (u32, u32) {
        (
            void_core::sane_dim(self.settings.project_width, 1920),
            void_core::sane_dim(self.settings.project_height, 1080),
        )
    }
}

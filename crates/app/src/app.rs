//! The editor window: media list, preview + transport, properties, timeline.

use crate::bench::Bench;
use crate::history::History;
use crate::keymap::{Action, Keymap};
use crate::panels;
use crate::theme::Theme;
use crate::thumbs::ThumbCache;
use crate::timeline::{TimelineAction, TimelineView};
use anyhow::{Context as _, Result};
use egui::{Pos2, Rect, Vec2};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use void_core::{ClipId, Edge, Project, SourceId, Time};
use void_engine::{Player, ProxyManager, ThumbnailWorker, WaveformCache};
use void_media::HwAccel;
use void_render::{Compositor, Layer, YuvImage};

pub struct EditorApp {
    pub theme: std::sync::Arc<Theme>,
    pub player: Player,
    /// Working copy of the project; pushed to the engine with [`Self::commit`].
    pub project: Project,
    pub(crate) thumb_worker: ThumbnailWorker,
    pub thumbs: ThumbCache,
    pub waveforms: WaveformCache,
    /// Project before the continuous edit in progress (volume drag, …).
    /// Meter display state: smoothed level and peak hold per channel, clip light.
    pub meter: crate::panels::MeterState,
    pub export: crate::export_ui::ExportDialog,
    /// Background exports, one at a time (see `void_engine::queue`).
    pub queue: void_engine::queue::RenderQueue,
    /// The render queue window.
    pub show_queue: bool,
    renderer: Compositor,
    texture: Option<egui::TextureId>,
    pub timeline: TimelineView,
    pub selection: BTreeSet<ClipId>,
    pub keymap: Keymap,
    /// The keyboard preset welcome dialog (first run, or Help menu).
    pub welcome: crate::keymap_presets::Welcome,
    /// The first-run welcome flow and tour (Help > Replay welcome tour).
    pub onboarding: crate::onboarding::Onboarding,
    /// The "Report a bug" and "crashed last time" dialog.
    pub report: crate::report_ui::ReportDialog,
    /// The daily update check (see `update`).
    pub updates: crate::update::Updates,
    /// The hardware detection summary was handed to the report module.
    hw_summary_sent: bool,
    /// What the last update check found, in words (Preferences > Privacy).
    pub update_status: Option<String>,
    pub(crate) history: History,
    pub snapping: bool,
    pub(crate) show_cheat_sheet: bool,
    /// The Preferences window (Ctrl+,).
    pub prefs: crate::prefs_ui::PrefsUi,
    /// The GPU the window renders with (Preferences > About).
    pub gpu_info: String,
    pub shortcuts: crate::shortcuts_ui::ShortcutsUi,
    /// The undo history window.
    pub show_history: bool,
    pub proxies: ProxyManager,
    /// Renders of reversed clips (see `void_engine::reverse`).
    pub reverse: void_engine::ReverseManager,
    pub(crate) reverse_changes: Option<u64>,
    /// Last proxy change pushed to the player.
    pub(crate) proxy_changes: Option<u64>,
    pub use_proxies: bool,
    pub settings: crate::settings::Settings,
    pub status: Option<String>,
    pub show_stats: bool,
    ui_frames: FrameTimer,
    bench: Option<Bench>,
    /// `--bench-export PATH`: export during the bench run.
    pub bench_export: Option<std::path::PathBuf>,
    /// Fit the timeline to the project on the next frame (after first import).
    pub(crate) fit_pending: bool,
    /// Diagnostics: import at most this many audio streams per file.
    max_audio_streams: Option<usize>,
    /// Project file, autosave, recovery and relink state.
    pub session: crate::session::Session,
    pub new_project: crate::new_project::NewProjectDialog,
    pub tts: crate::tts::TtsDialog,
    pub bleep: crate::bleep::BleepDialog,
    /// The media panel's Sounds tab (library scan, search, preview).
    pub sounds: crate::sounds_ui::SoundsState,
    pub captions: crate::captions_ui::CaptionsDialog,
    /// Where the one-shot text animation preview stops (see `preview_text_anim`).
    pub anim_preview_until: Option<Time>,
    pub silence: crate::silence_ui::SilenceDialog,
    /// The Freeze frame popup, and the frame being rendered for it or for Frame to PNG.
    pub freeze: crate::frames::FreezeDialog,
    pub ramp: crate::ramp_ui::RampDialog,
    pub frame_job: Option<crate::frames::FrameJob>,
    /// Bumped whenever another project replaces the open one (open, close,
    /// new, restore). Background results tagged with an older value belong
    /// to a project that is gone and are dropped (audit bug 14).
    pub generation: u64,
    /// Media item selected in the media list (Delete removes it).
    pub media_selected: Option<SourceId>,
    /// Media waiting for "remove its clips too?" confirmation.
    pub pending_remove: Option<SourceId>,
    /// A layer being moved / resized on the preview.
    pub transform_drag: Option<crate::preview_handles::TransformDrag>,
    /// A shape being moved or resized on the preview.
    pub shape_drag: Option<crate::shape_ui::ShapeDrag>,
    /// Shapes and text copied with Ctrl+C: (index among the video tracks, clip).
    pub clip_clipboard: Vec<(usize, void_core::Clip)>,
    /// Smart guide lines to draw over the preview (the drag being snapped).
    pub guide_lines: Vec<crate::guides::Line>,
    /// A zoom block's focus rectangle being dragged on the preview.
    pub zoom_drag: Option<crate::zoom_ui::FocusDrag>,
    /// A camera take being recorded (`R` with a zoom block selected).
    pub camera: Option<crate::camera_ui::Take>,
    /// The countdown before a camera take, while it runs.
    pub countdown: Option<crate::camera_ui::Countdown>,
    /// A blur region being dragged on the preview.
    pub blur_drag: Option<crate::blur_ui::RegionDrag>,
    /// The region of the selected blur block being edited.
    pub blur_region: usize,
    /// Picking a key colour from the preview for this clip: the preview is
    /// drawn without keys (and blurs) until a colour is clicked.
    pub eyedropper: Option<ClipId>,
    /// Where on the preview (fractions) the eyedropper was clicked.
    pub pick_request: Option<[f32; 2]>,
    /// Show the unzoomed frame (with the focus rectangle) while a zoom block is selected and paused.
    pub zoom_edit_view: bool,
    /// The zoom window the preview texture was last drawn with.
    drawn_zoom: Option<[f32; 4]>,
    drawn_shake: Option<void_core::ShakeView>,
    /// The blur regions the preview texture was last drawn with.
    drawn_blurs: Vec<void_render::BlurPass>,
    drawn_shapes: Vec<void_core::ShapeDraw>,
    drawn_unkeyed: bool,
    /// Preview only: show the picture without colour grades (before / after).
    pub(crate) grade_bypass: bool,
    /// The grade Copy color took (Paste color puts it on the selection).
    pub(crate) color_clipboard: Option<void_core::ColorGrade>,
    drawn_bypass: bool,
    /// Track waiting for "delete it and its clips?" confirmation.
    pub pending_track_delete: Option<void_core::TrackId>,
    /// Frame rate of new untitled projects (`--fps`, default 60).
    pub default_fps: void_core::Rational,
    /// Sources whose file is missing (recomputed on every commit).
    pub offline: Vec<SourceId>,
    pub(crate) egui_ctx: egui::Context,
    /// `--bench-autosave`: autosave every second during the bench.
    pub bench_autosave: bool,
    /// `--screenshot`: save one frame and quit.
    pub screenshot: Option<crate::screenshot::Shot>,
    bench_last_autosave: Option<Instant>,
    /// File dialogs (run off the UI thread).
    pub dialogs: crate::file_dialog::Dialogs,
    /// Opens links and folders (About, Storage, Export, the queue).
    pub opener: crate::opener::Opener,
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
        let mut app = Self {
            theme,
            player,
            project: Project::new(
                void_core::Rational::new(fps.unwrap_or(60), 1),
                settings.project_width,
                settings.project_height,
            ),
            thumb_worker,
            thumbs: ThumbCache::default(),
            waveforms: {
                let ctx = cc.egui_ctx.clone();
                WaveformCache::new(move || ctx.request_repaint())
            },
            meter: Default::default(),
            export: {
                let mut d = crate::export_ui::ExportDialog::from_prefs(&settings.export);
                d.force_software = settings.export_encoder == "software";
                d
            },
            queue,
            // Jobs left unfinished by the last session ask what to do.
            show_queue: bench.is_none() && std::env::args().all(|a| a != "--screenshot") && queue_held,
            renderer: Compositor::new(),
            texture: None,
            timeline: TimelineView::default(),
            selection: BTreeSet::new(),
            keymap: Keymap::load(),
            welcome: Default::default(),
            onboarding: Default::default(),
            report: Default::default(),
            updates: crate::update::Updates::new(),
            hw_summary_sent: false,
            update_status: None,
            history: History::default(),
            snapping: settings.snapping,
            show_cheat_sheet: false,
            prefs: Default::default(),
            gpu_info,
            shortcuts: Default::default(),
            show_history: false,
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
            settings,
            status: None,
            show_stats: false,
            ui_frames: FrameTimer::default(),
            bench: bench.map(|(k, o)| Bench::new(k, o)),
            bench_export: None,
            screenshot: None,
            max_audio_streams,
            fit_pending: false,
            session: crate::session::Session::new(),
            new_project: Default::default(),
            tts: Default::default(),
            bleep: Default::default(),
            sounds: Default::default(),
            captions: Default::default(),
            anim_preview_until: None,
            silence: Default::default(),
            freeze: Default::default(),
            ramp: Default::default(),
            frame_job: None,
            generation: 0,
            media_selected: None,
            pending_remove: None,
            pending_track_delete: None,
            transform_drag: None,
            shape_drag: None,
            clip_clipboard: vec![],
            guide_lines: Vec::new(),
            zoom_drag: None,
            camera: None,
            countdown: None,
            blur_drag: None,
            blur_region: 0,
            eyedropper: None,
            pick_request: None,
            zoom_edit_view: true,
            drawn_zoom: None,
            drawn_shake: None,
            drawn_blurs: vec![],
            drawn_shapes: vec![],
            drawn_unkeyed: false,
            grade_bypass: false,
            color_clipboard: None,
            drawn_bypass: false,
            default_fps: void_core::Rational::new(fps.unwrap_or(60), 1),
            offline: vec![],
            egui_ctx: cc.egui_ctx.clone(),
            bench_autosave: false,
            bench_last_autosave: None,
            dialogs: crate::file_dialog::Dialogs::new(cc.egui_ctx.clone()),
            opener: crate::opener::Opener::new(cc.egui_ctx.clone()),
        };
        app.player.set_audio_scrub(app.settings.audio_scrub);
        app.prefs.started = crate::prefs_ui::Started::of(&app.settings);
        app.session.recent_max = app.settings.recent_projects;
        app.session.autosave_interval = app.settings.autosave_interval();
        if app.bench.is_some() {
            app.show_stats = true;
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
                    app.onboarding.start(app.keymap.preset(), app.settings.update_check);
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
        if self.bench.is_some() || self.screenshot.is_some() {
            return;
        }
        if !self.hw_summary_sent
            && !void_media::backend::detecting()
            && let Some(d) = void_media::backend::detection()
        {
            crate::report::set_backends(&d.summary());
            self.hw_summary_sent = true;
        }
        // Not while the first-run flow is open: its last screen asks first.
        let hold = self.onboarding.open;
        if let Some(done) = self.updates.tick(&mut self.settings, hold, ctx) {
            self.update_status = Some(crate::update::describe(&done.found));
            if done.changed {
                self.settings.save();
            }
        }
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
                    if src.video.as_ref().is_some_and(|v| v.kind == void_core::VideoKind::Still) {
                        src.duration = Time::from_seconds(self.settings.image_seconds.clamp(0.1, 3600.0));
                    }
                    let id = self.project.add_source(src);
                    self.register_media(id);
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

    /// Start background work for a source: thumbnails, proxy, waveforms.
    pub(crate) fn register_media(&mut self, id: SourceId) {
        let Some(src) = self.project.source(id) else { return };
        let no_thumbs = std::env::var_os("VOID_NO_THUMBS").is_some(); // diagnostics
        if !no_thumbs && let Some(v) = &src.video {
            let image = v.kind != void_core::VideoKind::Video;
            self.thumb_worker.request(id, src.path.clone(), src.duration, image);
        }
        self.proxies.request(src);
        for a in &src.audio {
            self.waveforms.request(id, a.stream, &src.path);
        }
    }

    /// Remove media from the project: at once if no clip uses it, otherwise
    /// after confirmation (its clips go too).
    pub fn request_remove_source(&mut self, id: SourceId) {
        if self.project.clips_using(id) == 0 {
            self.remove_source(id);
        } else {
            self.pending_remove = Some(id);
        }
    }

    /// Delete a track: at once if empty, otherwise after confirmation.
    pub fn request_delete_track(&mut self, id: void_core::TrackId) {
        match self.project.track(id) {
            Some(t) if t.clips.is_empty() => self.delete_track(id),
            Some(_) => self.pending_track_delete = Some(id),
            None => {}
        }
    }

    pub fn delete_track(&mut self, id: void_core::TrackId) {
        let name = self.project.track(id).map(|t| t.name.clone()).unwrap_or_default();
        self.edit("Delete track", |p| p.remove_track(id).is_some());
        self.status = Some(format!("Deleted track {name}"));
    }

    pub fn remove_source(&mut self, id: SourceId) {
        let name = self.project.source(id).map(|s| s.name.clone()).unwrap_or_default();
        self.edit("Remove media", |p| p.remove_source(id).is_some());
        if self.media_selected == Some(id) {
            self.media_selected = None;
        }
        self.status = Some(format!("Removed {name}"));
    }

    /// Add a text clip at the playhead on an overlay track and select it.
    pub fn add_text(&mut self) {
        let at = self.player.position();
        let len = void_core::Time::from_seconds(void_core::DEFAULT_TEXT_SECONDS);
        let mut created = None;
        self.edit("Add text", |p| {
            created = Some(p.add_text(void_core::TextClip::default(), at, len, 1));
            true
        });
        if let Some(id) = created {
            self.selection = [id].into_iter().collect();
            self.status = Some("Text added: edit it in the properties panel, drag it on the preview".into());
        }
    }

    /// Import a rendered speech file and place it at the playhead on the first
    /// free audio track: one undo step ("Text to speech").
    pub(crate) fn add_speech(&mut self, path: PathBuf) {
        let src = match void_engine::probe_source(&path) {
            Ok(s) => s,
            Err(e) => {
                self.status = Some(format!("{}: {e:#}", path.display()));
                return;
            }
        };
        let at = self.player.position();
        let mut placed = None;
        self.edit("Text to speech", |p| {
            let id = p.add_source(src);
            placed = Some((id, p.place_source_at(id, at, 0)));
            true
        });
        if let Some((id, clips)) = placed {
            self.register_media(id);
            self.selection = clips.into_iter().collect();
            self.status = Some(format!("Added {}", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()));
        }
    }

    /// Add a library sound as an ordinary audio clip at `at`, on the first
    /// audio track at or above the `audio_min`-th with room (a file already in
    /// the project is reused): one undo step, "Add sound".
    pub(crate) fn place_sound(&mut self, path: &Path, at: Time, audio_min: usize) {
        let existing =
            path.canonicalize().ok().and_then(|c| self.project.sources.iter().find(|s| s.path == c).map(|s| s.id));
        let src = match existing {
            Some(_) => None,
            None => match void_engine::probe_source(path) {
                Ok(s) if !s.audio.is_empty() => Some(s),
                Ok(_) => {
                    self.status = Some(format!("{}: no audio", path.display()));
                    return;
                }
                Err(e) => {
                    self.status = Some(format!("{}: {e:#}", path.display()));
                    return;
                }
            },
        };
        let mut placed = None;
        self.edit("Add sound", |p| {
            let id = existing.unwrap_or_else(|| p.add_source(src.expect("probed above")));
            placed = Some((id, existing.is_none(), p.place_source_on(id, at, 0, audio_min)));
            true
        });
        if let Some((id, new, clips)) = placed {
            if new {
                self.register_media(id);
            }
            self.selection = clips.into_iter().collect();
        }
    }

    /// Add a zoom block and select it: over the marked in/out range if there
    /// is one, else over the span of the selected clips, else
    /// [`void_core::DEFAULT_ZOOM_SECONDS`] from the playhead.
    pub fn add_zoom(&mut self) {
        let (start, len, what) =
            crate::zoom_ui::new_block_range(&self.project, &self.selection, self.player.position());
        let mut created = None;
        self.edit("Add zoom", |p| {
            created = p.add_zoom(start, len);
            created.is_some()
        });
        match created {
            Some(id) => {
                self.selection = [id].into_iter().collect();
                self.status = Some(format!(
                    "Zoom added at {what}: set the amount and ease in the properties panel, drag its rectangle on the preview"
                ));
            }
            None => self.status = Some("No room for a zoom block there (it would overlap another)".into()),
        }
    }

    /// Add a shake block at the playhead (`J`) and select it: an impact
    /// starts where the playhead is, [`void_core::DEFAULT_SHAKE_SECONDS`] long
    /// (cut short at the next shake block).
    pub fn add_shake(&mut self) {
        let start = self.zoom_time();
        let mut created = None;
        self.edit("Add shake", |p| {
            created = p.add_shake(start, Time::from_seconds(void_core::DEFAULT_SHAKE_SECONDS));
            created.is_some()
        });
        match created {
            Some(id) => {
                self.selection = [id].into_iter().collect();
                self.status = Some(
                    "Shake added at the playhead: set its amount, frequency and decay in the properties panel".into(),
                );
            }
            None => self.status = Some("No room for a shake block there (it would overlap another)".into()),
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
        if crate::zoom_ui::editing(self) || self.camera.is_some() || self.countdown.is_some() {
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
            || self.camera.is_some()
            || self.countdown.is_some()
        {
            return None;
        }
        self.project.shake_view_at(self.zoom_time(), self.project.width as f32 / self.project.height.max(1) as f32)
    }

    /// Set the key colour of the selected clips to the preview's pixel at
    /// `at` (fractions of the picture), drawn without keys for this.
    fn pick_key_colour(&mut self, frame: &eframe::Frame, at: [f32; 2]) {
        let Some(_) = self.eyedropper.take() else { return };
        let Some(rs) = frame.wgpu_render_state() else { return };
        let Some([w, h]) = self.renderer.output_size() else { return };
        let Some(data) = self.renderer.read_output(&rs.device, &rs.queue) else { return };
        let x = ((at[0] * w as f32) as u32).min(w - 1);
        let y = ((at[1] * h as f32) as u32).min(h - 1);
        let i = ((y * w + x) * 4) as usize;
        let color = [data[i], data[i + 1], data[i + 2]];
        let ids: Vec<ClipId> = self.selection.iter().copied().collect();
        let current =
            ids.iter().find_map(|id| self.project.clip(*id).and_then(|(_, c)| c.chroma_key)).unwrap_or_default();
        self.edit("Pick key colour", |p| p.set_chroma_key(&ids, Some(void_core::ChromaKey { color, ..current })));
    }

    /// Add a blur block and select it: over the marked in/out range if there
    /// is one, else over the span of the selected clips, else
    /// [`void_core::DEFAULT_BLUR_SECONDS`] from the playhead.
    pub fn add_blur(&mut self) {
        let (start, len, what) =
            crate::zoom_ui::new_block_range(&self.project, &self.selection, self.player.position());
        let mut created = None;
        self.edit("Add blur", |p| {
            created = p.add_blur(start, len);
            created.is_some()
        });
        match created {
            Some(id) => {
                self.selection = [id].into_iter().collect();
                self.blur_region = 0;
                self.status = Some(format!(
                    "Blur added at {what}: drag its shape on the preview, set the type and strength in the properties panel"
                ));
            }
            None => {
                self.status =
                    Some(format!("No room for a blur block there ({} already overlap)", void_core::MAX_BLUR_LANES))
            }
        }
    }

    /// Key (or un-key) the selected video clips with the default green screen.
    fn toggle_chroma_key(&mut self) {
        let ids: Vec<ClipId> = self.selection.iter().copied().collect();
        let clips: Vec<_> = ids.iter().filter_map(|id| self.project.clip(*id)).map(|(_, c)| c).collect();
        let clips: Vec<_> = clips.into_iter().filter(|c| c.stream == void_core::StreamRef::Video).collect();
        let key = crate::key_props::toggled(&clips);
        self.edit("Chroma key", |p| p.set_chroma_key(&ids, key));
    }

    /// The blur regions on screen now: every blur block under the playhead,
    /// in lane order.
    pub(crate) fn blur_passes(&self) -> Vec<void_render::BlurPass> {
        void_render::BlurPass::of_blocks(self.project.blurs_at(self.zoom_time()))
    }

    pub fn append(&mut self, source: SourceId) {
        self.edit("Append clip", |p| !p.append_source(source).is_empty());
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

    /// Reverse `ids` on or off as one undo step, from the first one's state:
    /// with their linked clips, or (`alone`) just them.
    pub fn toggle_reverse(&mut self, ids: &[ClipId], alone: bool) {
        let Some(rev) = ids.iter().find_map(|id| self.project.clip(*id)).map(|(_, c)| !c.reverse) else { return };
        let before = self.project.clone();
        self.edit("Reverse", |p| if alone { p.set_reverse_only(ids, rev) } else { p.set_reverse(ids, rev) });
        if self.project != before {
            self.status = Some(if rev { "Reversed".into() } else { "Reverse off".to_string() });
        }
    }

    /// Which reversed clips are still waiting for their render (the timeline
    /// says "preparing" on them).
    pub(crate) fn refresh_reverse_pending(&mut self) {
        self.timeline.reverse_pending = self
            .project
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter(|c| c.reverse)
            .filter(|c| {
                void_engine::reverse::clip_need(&self.project, c.id)
                    .is_some_and(|n| self.reverse.status(&n) != void_engine::ReverseStatus::Ready)
            })
            .map(|c| c.id)
            .collect();
    }

    /// Push the working project to the engine.
    pub fn commit(&mut self) {
        // Forget selected clips that no longer exist.
        prune_selection(&self.project, &mut self.selection);
        self.offline = void_engine::offline_sources(&self.project);
        self.timeline.offline = self.offline.clone();
        self.session.touch();
        self.reverse.request(&self.project);
        self.refresh_reverse_pending();
        self.player.set_project(Arc::new(self.project.clone()));
    }

    fn undo(&mut self) {
        if let Some((label, before)) = self.history.undo(&self.project) {
            self.project = before;
            self.status = Some(format!("Undo: {label}"));
            self.commit();
        }
    }

    /// Go to the state after edit `state` of the history window (0 = before the first).
    pub(crate) fn jump_history(&mut self, state: usize) {
        if let Some((label, project)) = self.history.jump(state, &self.project) {
            self.project = project;
            self.status = Some(format!("History: {label}"));
            self.commit();
        }
    }

    fn redo(&mut self) {
        if let Some((label, after)) = self.history.redo(&self.project) {
            self.project = after;
            self.status = Some(format!("Redo: {label}"));
            self.commit();
        }
    }

    /// Clips an edit at the playhead applies to: selected clips under the
    /// playhead, or else the topmost video clip there (with its links).
    fn targets_at_playhead(&self) -> Vec<ClipId> {
        let at = self.player.position();
        let selected: Vec<ClipId> = self
            .selection
            .iter()
            .copied()
            .filter(|id| self.project.clip(*id).is_some_and(|(_, c)| c.contains(at)))
            .collect();
        if !selected.is_empty() {
            return selected;
        }
        self.project.top_video_at(at).map(|h| self.project.with_links(&[h.clip.id])).unwrap_or_default()
    }

    /// Clips a speed change applies to: the selection, or else the topmost
    /// video clip under the playhead (with its links).
    pub(crate) fn speed_targets(&self) -> Vec<ClipId> {
        if !self.selection.is_empty() {
            return self.selection.iter().copied().collect();
        }
        let at = self.player.position();
        self.project.top_video_at(at).map(|h| self.project.with_links(&[h.clip.id])).unwrap_or_default()
    }

    /// Set the speed of `ids` (and their links) as one undo step, saying so
    /// in the status line, or why it couldn't.
    pub fn set_speed(&mut self, ids: &[ClipId], speed: void_core::Speed) {
        let mut p = self.project.clone();
        if set_speed_with_ramps(&mut p, ids, speed) {
            self.edit("Speed", |q| {
                *q = p;
                true
            });
            self.status = Some(format!("Speed {}", speed.label()));
        } else if ids.iter().any(|id| self.project.clip(*id).is_some_and(|(_, c)| c.speed != speed)) {
            self.status = Some(format!("Speed {}: no room, it would overlap another clip", speed.label()));
        }
    }

    /// Save the export dialog's settings (folder, name, options) to
    /// `settings.toml` if they changed, so they survive a restart.
    pub fn remember_export_settings(&mut self) {
        let prefs = self.export.prefs();
        if prefs != self.settings.export {
            self.settings.export = prefs;
            self.settings.save();
        }
    }

    /// Change the proxy resolution (saved): existing proxies at other
    /// resolutions are deleted and regenerated.
    pub fn set_proxy_resolution(&mut self, res: void_engine::ProxyResolution) {
        if res == self.proxies.resolution() {
            return;
        }
        self.proxies.set_resolution(res);
        self.settings.set_proxy_resolution(res);
        self.settings.save();
        self.proxy_changes = None;
        self.status = Some(format!("Proxy quality {}: regenerating proxies", res.label()));
    }

    pub fn toggle_audio_scrub(&mut self) {
        let on = !self.player.audio_scrub();
        self.player.set_audio_scrub(on);
        self.settings.audio_scrub = on;
        self.settings.save();
        self.status = Some(format!("Audio scrubbing {}", if on { "on" } else { "off" }));
    }

    /// Switch between proxies and originals (e.g. to check full quality while playing).
    pub fn toggle_proxies(&mut self) {
        self.use_proxies = !self.use_proxies;
        self.proxy_changes = None; // push on the next frame
        self.status = Some(format!("Proxies {}", if self.use_proxies { "on" } else { "off (originals)" }));
    }

    pub fn run(&mut self, action: Action, ctx: &egui::Context) {
        // Preferences > Editing: Delete may close gaps (then Shift+Delete leaves them).
        let action = match action {
            Action::Delete if self.settings.delete_ripples && !self.selection.is_empty() => Action::RippleDelete,
            Action::RippleDelete if self.settings.delete_ripples => Action::Delete,
            a => a,
        };
        let fps = self.player.frame_rate();
        let second = (fps.num / fps.den).max(1);
        let at = self.player.position();
        // While a camera take records, the record key, Space and Esc stop it
        // and every other action waits.
        if self.camera.is_some() {
            if matches!(action, Action::RecordCamera | Action::PlayPause | Action::Deselect) {
                crate::camera_ui::stop(self, true);
            }
            return;
        }
        // A countdown: Esc, Space or either record action cancels it; every
        // other action waits.
        if self.countdown.is_some() {
            if matches!(
                action,
                Action::RecordCamera | Action::RecordCameraCountdown | Action::PlayPause | Action::Deselect
            ) {
                crate::camera_ui::cancel_countdown(self);
            }
            return;
        }
        match action {
            Action::RecordCamera => crate::camera_ui::start(self),
            Action::RecordCameraCountdown => crate::camera_ui::start_countdown(self),
            Action::PlayPause => self.player.toggle(),
            Action::Play => {
                if !self.player.is_playing() {
                    self.player.toggle();
                }
            }
            Action::Pause => {
                if self.player.is_playing() {
                    self.player.toggle();
                }
            }
            Action::WelcomeTour => {
                self.onboarding.start(self.keymap.preset(), self.settings.update_check);
            }
            Action::ReportBug => self.report.open_bug(),
            Action::KeymapPresets => {
                self.welcome = crate::keymap_presets::Welcome { open: true, pick: self.keymap.preset() };
            }
            Action::StepBack => self.player.step(-1),
            Action::StepForward => self.player.step(1),
            Action::StepBackSecond => self.player.step(-second),
            Action::StepForwardSecond => self.player.step(second),
            Action::GoStart => self.player.seek(Time::ZERO),
            Action::GoEnd => self.player.seek(self.player.duration()),
            Action::PrevEdit => {
                if let Some(&t) = self.project.edit_points().iter().rev().find(|&&t| t < at) {
                    self.player.pause();
                    self.player.seek(t);
                }
            }
            Action::NextEdit => {
                if let Some(&t) = self.project.edit_points().iter().find(|&&t| t > at) {
                    self.player.pause();
                    self.player.seek(t);
                }
            }
            Action::Split => {
                let selected: Vec<ClipId> = self.selection.iter().copied().collect();
                self.edit("Split", |p| {
                    let created = if selected.iter().any(|id| p.clip(*id).is_some_and(|(_, c)| c.contains(at))) {
                        p.split(&selected, at)
                    } else {
                        p.split_all_at(at)
                    };
                    !created.is_empty()
                });
            }
            Action::RippleTrimStart => {
                let targets = self.targets_at_playhead();
                let Some(start) = targets.first().and_then(|id| self.project.clip(*id)).map(|(_, c)| c.start) else {
                    return;
                };
                self.edit("Ripple trim start", |p| p.trim(targets[0], Edge::Start, at, true) != Time::ZERO);
                // The frame that was under the playhead now sits at the clip start.
                self.player.seek(start);
            }
            Action::RippleTrimEnd => {
                let targets = self.targets_at_playhead();
                let Some(&id) = targets.first() else { return };
                self.edit("Ripple trim end", |p| p.trim(id, Edge::End, at, true) != Time::ZERO);
            }
            // Delete with a media item selected (and no clips): remove the media.
            Action::Delete if self.selection.is_empty() && self.media_selected.is_some() => {
                if let Some(id) = self.media_selected {
                    self.request_remove_source(id);
                }
            }
            Action::Delete => {
                let selected: Vec<ClipId> = self.selection.iter().copied().collect();
                let ids = self.project.with_links(&selected);
                self.edit("Delete", |p| {
                    p.delete(&ids);
                    let blocks = p.delete_zooms(&selected)
                        | p.delete_blurs(&selected)
                        | p.delete_shakes(&selected)
                        | p.remove_transitions(&selected);
                    blocks || !ids.is_empty()
                });
            }
            Action::RippleDelete => {
                let ids: Vec<ClipId> = self.selection.iter().copied().collect();
                self.edit("Ripple delete", |p| {
                    // Zoom blocks have nothing to close up: they're just removed.
                    let blocks = p.delete_zooms(&ids)
                        | p.delete_blurs(&ids)
                        | p.delete_shakes(&ids)
                        | p.remove_transitions(&ids);
                    p.ripple_delete(&ids);
                    blocks || !ids.is_empty()
                });
            }
            Action::AddText => self.add_text(),
            Action::AddShape => self.add_shape(),
            Action::CopyClips => self.copy_clips(),
            Action::PasteClips => self.paste_clips(),
            Action::DuplicateClips => self.duplicate_clips(),
            Action::TextToSpeech => self.tts.open(),
            Action::GenerateCaptions => self.open_captions(),
            Action::RemoveCaptions => self.remove_captions(),
            Action::RemoveSilence => self.open_silence(),
            Action::AddBleep => self.bleep.open(),
            Action::BleepSelection => self.bleep_selection(),
            Action::AddZoom => self.add_zoom(),
            Action::AddBlur => self.add_blur(),
            Action::AddShake => self.add_shake(),
            Action::AddTransition => self.add_transition(),
            Action::ToggleChromaKey => self.toggle_chroma_key(),
            Action::CopyColor => self.copy_color(),
            Action::PasteColor => self.paste_color(),
            Action::ToggleColorBypass => self.toggle_color_bypass(),
            Action::ToggleZoomEditView => {
                self.zoom_edit_view = !self.zoom_edit_view;
                self.zoom_drag = None;
            }
            Action::SpeedUp | Action::SpeedDown | Action::SpeedReset => {
                let ids = self.speed_targets();
                // A ramp steps its base speed (the speed outside the ramp).
                let Some(current) = ids
                    .iter()
                    .find_map(|id| self.project.clip(*id))
                    .map(|(_, c)| c.ramp.and_then(|r| self.project.ramp(r)).map_or(c.speed, |r| r.base))
                else {
                    return;
                };
                let speed = match action {
                    Action::SpeedUp => current.step(true),
                    Action::SpeedDown => current.step(false),
                    _ => void_core::Speed::NORMAL,
                };
                self.set_speed(&ids, speed);
            }
            Action::ToggleKeepPitch => {
                let ids = self.speed_targets();
                let Some(keep) = ids.iter().find_map(|id| self.project.clip(*id)).map(|(_, c)| !c.keep_pitch) else {
                    return;
                };
                self.edit("Keep pitch", |p| p.set_keep_pitch(&ids, keep));
                self.status = Some(format!("Keep pitch {}", if keep { "on" } else { "off (pitch follows speed)" }));
            }
            Action::ToggleReverse | Action::ToggleReverseAlone => {
                let alone = action == Action::ToggleReverseAlone;
                // With links the picture and its audio turn together; alone,
                // only the selected clips (else the video clip under the playhead).
                let ids = if alone && self.selection.is_empty() {
                    self.project.top_video_at(self.player.position()).map(|h| vec![h.clip.id]).unwrap_or_default()
                } else {
                    self.speed_targets()
                };
                self.toggle_reverse(&ids, alone);
            }
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::ToggleHistory => self.show_history = !self.show_history,
            Action::ToggleQueue => self.show_queue = !self.show_queue,
            Action::SelectAll => {
                self.selection = self.project.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.id)).collect()
            }
            Action::Deselect => self.selection.clear(),
            Action::ToggleProxies => self.toggle_proxies(),
            Action::ToggleAudioScrub => self.toggle_audio_scrub(),
            Action::ToggleSnap => {
                self.snapping = !self.snapping;
                self.settings.snapping = self.snapping;
                self.settings.save();
                self.status = Some(format!("Snapping {}", if self.snapping { "on" } else { "off" }));
            }
            Action::ToggleGuides => {
                self.settings.smart_guides = !self.settings.smart_guides;
                self.settings.save();
                let on = if self.settings.smart_guides { "on" } else { "off" };
                self.status = Some(format!("Smart guides {on} (hold Alt while dragging to skip them)"));
            }
            Action::ZoomIn => self.timeline.zoom_keyboard(1.5, at),
            Action::ZoomOut => self.timeline.zoom_keyboard(1.0 / 1.5, at),
            Action::ZoomFit => self.timeline.fit(self.player.duration()),
            Action::CheatSheet => self.show_cheat_sheet = !self.show_cheat_sheet,
            Action::Preferences => {
                self.prefs.toggle();
                self.shortcuts.cancel();
            }
            Action::ToggleStats => self.show_stats = !self.show_stats,
            Action::ResetStats => self.player.reset_stats(),
            Action::ReloadTheme => {
                self.reload_theme(ctx);
                self.keymap = Keymap::load();
                self.status = Some("Reloaded theme and keymap".into());
            }
            Action::Import => self.open_import_dialog(),
            Action::NewProject => self.open_new_project_dialog(),
            Action::CloseProject => self.request(crate::session::Pending::Close, ctx),
            Action::OpenProject => self.request(crate::session::Pending::Open(None), ctx),
            Action::Save => {
                self.save(None);
            }
            Action::SaveAs => {
                self.save_as(None);
            }
            Action::Export => self.export.open = true,
            Action::FreezeFrame => crate::frames::open_freeze(self),
            Action::SpeedRamp => crate::ramp_ui::open(self),
            Action::RemoveRamp => {
                let at = self.player.position();
                let ramp = crate::ramp_ui::target(&self.project, &self.selection, at)
                    .and_then(|id| self.project.ramp_of(id))
                    .map(|r| r.id);
                match ramp {
                    Some(id) => crate::ramp_ui::remove(self, id),
                    None => self.status = Some("No speed ramp on the selected clip".into()),
                }
            }
            Action::SaveFrame => crate::frames::save_frame(self),
            Action::AddMarker => crate::markers_ui::add(self),
            Action::NextMarker => crate::markers_ui::jump(self, true),
            Action::PrevMarker => crate::markers_ui::jump(self, false),
            Action::MarkIn => {
                let at = self.player.position();
                self.edit("Mark in", |p| {
                    let changed = p.in_point != Some(at);
                    p.in_point = Some(at);
                    if p.out_point.is_some_and(|o| o <= at) {
                        p.out_point = None;
                    }
                    changed
                });
            }
            Action::MarkOut => {
                let at = self.player.position();
                self.edit("Mark out", |p| {
                    let changed = p.out_point != Some(at);
                    p.out_point = Some(at);
                    if p.in_point.is_some_and(|i| i >= at) {
                        p.in_point = None;
                    }
                    changed
                });
            }
            Action::ClearMarks => self.edit("Clear in/out", |p| {
                let changed = p.in_point.is_some() || p.out_point.is_some();
                p.in_point = None;
                p.out_point = None;
                changed
            }),
        }
    }

    pub fn open_import_dialog(&mut self) {
        self.dialogs.show(crate::file_dialog::Purpose::Import, || crate::file_dialog::open_files("Import media"));
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        // The shortcuts window is waiting for a key to bind: nothing else may react to it.
        if ctx.egui_wants_keyboard_input() || self.shortcuts.capturing() {
            return;
        }
        let actions = ctx.input(|i| self.keymap.triggered(i));
        for a in actions {
            self.run(a, ctx);
        }
    }
}

impl eframe::App for EditorApp {
    fn on_exit(&mut self) {
        // Closing was confirmed (saved, discarded, or nothing to save): the
        // autosave isn't needed for recovery.
        self.session.shutdown();
        self.remember_export_settings();
        // A running queued export stops (partial file removed) and stays queued.
        self.queue.shutdown(std::time::Duration::from_secs(5));
        // Never leave a partial export behind (cleanup_stale is the backstop).
        if let Some(job) = &self.export.job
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
        self.thumbs.ingest(&ctx, &self.thumb_worker);
        // Hand newly ready proxies to the player.
        let changes = self.proxies.changes();
        if self.proxy_changes != Some(changes) {
            self.proxy_changes = Some(changes);
            self.player.set_proxies(self.proxies.ready(), self.use_proxies);
        }
        // …and newly finished reversed renders.
        let changes = self.reverse.changes();
        if self.reverse_changes != Some(changes) {
            self.reverse_changes = Some(changes);
            self.player.set_reversed(self.reverse.ready());
            self.refresh_reverse_pending();
        }

        if let Some(b) = &mut self.bench {
            if b.before_update(&mut self.player) {
                if self.bench_autosave {
                    let s = self.session.autosave_stats();
                    println!(
                        "  autosaves during bench: {} writes, {:.0} KB each, write time last {:.1} ms / max {:.1} ms (background thread){}",
                        s.writes,
                        s.bytes as f64 / 1024.0,
                        s.last_ms,
                        s.max_ms,
                        s.error.map(|e| format!(", ERROR {e}")).unwrap_or_default()
                    );
                    self.bench_autosave = false; // report once
                }
                if let Some(job) = self.export.job.as_ref().filter(|j| !j.finished()) {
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
                if let Some(j) = self.queue.jobs().iter().find(|j| j.status == void_engine::queue::JobStatus::Running) {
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
                    self.queue.cancel_all_and_clear(std::time::Duration::from_secs(5));
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if b.is_started()
                && let Some(path) = self.bench_export.take()
            {
                let project = self.player.project().clone();
                if bench_queue() {
                    crate::export_ui::start_bench_queued(&mut self.export, &mut self.queue, &project, path);
                } else {
                    crate::export_ui::start_bench(&mut self.export, project, path, &ctx);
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
        let unkeyed = self.eyedropper.is_some();
        let blurs = if unkeyed { vec![] } else { self.blur_passes() };
        let shapes = if unkeyed { vec![] } else { self.project.shapes_at(self.zoom_time()) };
        if new_picture
            || zoom != self.drawn_zoom
            || shake != self.drawn_shake
            || blurs != self.drawn_blurs
            || shapes != self.drawn_shapes
            || unkeyed != self.drawn_unkeyed
            || self.grade_bypass != self.drawn_bypass
        {
            self.drawn_zoom = zoom;
            self.drawn_shake = shake;
            self.drawn_unkeyed = unkeyed;
            self.drawn_bypass = self.grade_bypass;
            let (w, h) = (self.project.width, self.project.height);
            let shown = self.player.layers();
            upload(
                &mut self.renderer,
                &mut self.texture,
                frame,
                &shown,
                zoom,
                shake.filter(|_| !unkeyed),
                &blurs,
                &shapes,
                unkeyed,
                self.grade_bypass,
                w,
                h,
            );
            if let Some(rs) = frame.wgpu_render_state() {
                // Before the first transition plays, not during it.
                self.renderer.prepare_pairs(&rs.device, &self.player.transition_slots());
            }
            self.drawn_blurs = blurs;
            self.drawn_shapes = shapes;
            if let (Some(b), Some(t)) = (&mut self.bench, self.player.shown_time()) {
                b.on_presented(&self.player, t);
            }
        }
        if let Some(at) = self.pick_request.take() {
            self.pick_key_colour(frame, at);
            ctx.request_repaint();
        }
        if self.player.is_playing() {
            ctx.request_repaint();
        }
        if std::mem::take(&mut self.fit_pending) {
            self.timeline.request_fit(self.project.duration());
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
                self.timeline.transition_length = self.transition_length();
                self.timeline.fade_length = self.fade_length();
                self.timeline.show(
                    ui,
                    &self.theme,
                    &project,
                    &mut self.player,
                    &mut self.selection,
                    &self.thumbs,
                    &self.waveforms,
                    self.snapping,
                )
            });
        self.onboarding.rects.timeline = Some(timeline_panel.response.rect);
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
        if (self.bench.is_none() || bench_queue()) && self.screenshot.is_none() {
            let wake = ctx.clone();
            self.queue.update(self.export.busy(), move || wake.request_repaint());
        }
        crate::export_ui::show(self, &ctx);
        crate::queue_ui::show(self, &ctx);
        // Bench and screenshot runs quit without asking.
        let prompts = self.bench.is_none() && self.screenshot.is_none();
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
        if self.bench_autosave && self.bench.as_ref().is_some_and(|b| b.is_started()) {
            // Bench: an edit-equivalent change and an autosave every second.
            if self.bench_last_autosave.is_none_or(|t| t.elapsed().as_secs_f64() >= 1.0) {
                self.bench_last_autosave = Some(Instant::now());
                self.session.touch();
                self.autosave_now();
            }
        } else if self.screenshot.is_none() {
            self.autosave_tick(&ctx);
        }
        let mut open = self.show_cheat_sheet;
        if self.shortcuts.show(&ctx, &mut open, &mut self.keymap, &self.theme) {
            self.prefs.open_at(crate::prefs_ui::Section::Keyboard);
        }
        crate::prefs_ui::show(self, &ctx);
        crate::keymap_presets::welcome(self, &ctx);
        crate::onboarding::show(self, &ctx);
        crate::report_ui::show(self, &ctx);
        self.background_checks(&ctx);
        self.show_cheat_sheet = open;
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
        self.onboarding.rects.media = Some(media.response.rect);
        self.onboarding.rects.properties = Some(properties.response.rect);
        self.onboarding.rects.preview = Some(preview.response.rect);

        let continuous = self.player.is_playing() || self.bench.is_some();
        self.ui_frames.end_frame(frame_start, continuous);
        if let Some(b) = &mut self.bench {
            b.record_work(frame_start.elapsed());
        }
    }
}

impl EditorApp {
    fn preview(&mut self, ui: &mut egui::Ui) {
        if self.project.sources.is_empty() && self.session.path.is_none() && self.bench.is_none() {
            crate::session::start_screen(self, ui);
            return;
        }
        let canvas = self.preview_picture(ui);
        if self.bench.is_none() {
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
        match self.texture.filter(|_| self.player.has_picture()) {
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
            let label = format!("proxy {}", self.proxies.resolution().label());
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
        if self.show_stats {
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
                format!("frame {}×{} (proxy {})", f.width, f.height, self.proxies.resolution().label())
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
            self.ui_frames.summary(),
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

/// Set the speed of `ids` (and their links): ordinary clips change speed, the
/// pieces of a speed ramp change the ramp's base speed (the ramp is generated
/// again around it). Returns whether anything changed.
pub fn set_speed_with_ramps(p: &mut Project, ids: &[ClipId], speed: void_core::Speed) -> bool {
    let ramps: std::collections::BTreeSet<void_core::RampId> =
        ids.iter().filter_map(|&id| p.clip(id)?.1.ramp).collect();
    let plain: Vec<ClipId> =
        ids.iter().copied().filter(|&id| p.clip(id).is_some_and(|(_, c)| c.ramp.is_none())).collect();
    let mut changed = false;
    for r in ramps {
        changed |= p.set_ramp_base(r, speed).is_ok();
    }
    if !plain.is_empty() {
        changed |= p.set_speed(&plain, speed);
    }
    changed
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

    /// Load the theme with the chosen accent and apply the appearance
    /// preferences (start-up, F5 and Preferences > Appearance).
    pub fn reload_theme(&mut self, ctx: &egui::Context) {
        self.theme = std::sync::Arc::new(Theme::load_with_accent(&self.settings.accent));
        crate::style::apply_look(ctx, &self.theme, self.settings.look());
    }
}

//! The groups of [`EditorApp`](crate::app::EditorApp) state: each sub-struct
//! holds the fields one area of the editor owns (see the field docs there).
//!
//! Only plain state lives here; the behaviour stays with the modules that use
//! it (`timeline`, `preview_handles`, `export_ui`, ...).

use std::time::Instant;
use void_core::{ClipId, SourceId, Time};
use void_engine::{ProxyManager, ThumbnailWorker, WaveformCache};
use void_render::Compositor;

/// Timeline view: scroll/zoom, snapping and the pending fit.
pub struct ViewState {
    pub timeline: crate::timeline::TimelineView,
    pub snapping: bool,
    /// Fit the timeline to the project on the next frame (after first import).
    pub(crate) fit_pending: bool,
    /// The track height was dragged or scrolled and is not saved yet.
    pub(crate) track_height_unsaved: bool,
    /// The window's title bar: custom or system, the window's state, the
    /// edge resize in progress and the size remembered for the next start.
    pub chrome: crate::titlebar::Chrome,
    /// The design the interface is drawn in (`crate::looks`).
    pub looks: crate::looks::Looks,
}

/// The preview picture: the compositor, its egui texture, what it was last
/// drawn with, and the overlays drawn over it.
pub struct Preview {
    pub(crate) renderer: Compositor,
    pub(crate) texture: Option<egui::TextureId>,
    /// It was composited again since the look last asked (`crate::looks`).
    pub(crate) composited: bool,
    /// What the preview texture was last drawn with (redraw when it differs).
    pub(crate) drawn: Drawn,
    /// Preview only: show the picture without colour grades (before / after).
    pub(crate) grade_bypass: bool,
    /// The playback statistics overlay (F3).
    pub show_stats: bool,
    pub(crate) ui_frames: crate::preview::FrameTimer,
}

/// The inputs the preview texture was last composited with.
#[derive(Default)]
pub(crate) struct Drawn {
    /// The zoom window.
    pub zoom: Option<[f32; 4]>,
    pub shake: Option<void_core::ShakeView>,
    /// The blur regions.
    pub blurs: Vec<void_render::BlurPass>,
    pub shapes: Vec<void_core::ShapeDraw>,
    pub unkeyed: bool,
    pub bypass: bool,
}

/// Editing tools: gestures on the preview, the eyedropper, camera takes,
/// the text animation preview and the clip / colour clipboards.
pub struct Tools {
    /// A layer being moved / resized on the preview.
    pub transform_drag: Option<crate::preview_handles::TransformDrag>,
    /// A shape being moved or resized on the preview.
    pub shape_drag: Option<crate::shape_ui::ShapeDrag>,
    /// Smart guide lines to draw over the preview (the drag being snapped).
    pub guide_lines: Vec<crate::guides::Line>,
    /// A zoom block's focus rectangle being dragged on the preview.
    pub zoom_drag: Option<crate::zoom_ui::FocusDrag>,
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
    /// A camera take being recorded (`R` with a zoom block selected).
    pub camera: Option<crate::camera_ui::Take>,
    /// The countdown before a camera take, while it runs.
    pub countdown: Option<crate::camera_ui::Countdown>,
    /// Where the one-shot text animation preview stops (see `preview_text_anim`).
    pub anim_preview_until: Option<Time>,
    /// Shapes and text copied with Ctrl+C: (index among the video tracks, clip).
    pub clip_clipboard: Vec<(usize, void_core::Clip)>,
    /// The grade Copy color took (Paste color puts it on the selection).
    pub(crate) color_clipboard: Option<void_core::ColorGrade>,
    /// The effects Copy effects took.
    pub(crate) effects_clipboard: Option<void_core::EffectSet>,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            transform_drag: None,
            shape_drag: None,
            guide_lines: Vec::new(),
            zoom_drag: None,
            blur_drag: None,
            blur_region: 0,
            eyedropper: None,
            pick_request: None,
            zoom_edit_view: true,
            camera: None,
            countdown: None,
            anim_preview_until: None,
            clip_clipboard: vec![],
            color_clipboard: None,
            effects_clipboard: None,
        }
    }
}

/// Background media jobs and their results: thumbnails, waveforms, proxies,
/// reversed renders, and the daily update check.
pub struct Background {
    pub(crate) thumb_worker: ThumbnailWorker,
    pub thumbs: crate::thumbs::ThumbCache,
    pub waveforms: WaveformCache,
    pub proxies: ProxyManager,
    /// Renders of reversed clips (see `void_engine::reverse`).
    pub reverse: void_engine::ReverseManager,
    /// Last reverse change pushed to the player.
    pub(crate) reverse_changes: Option<u64>,
    /// Last proxy change pushed to the player.
    pub(crate) proxy_changes: Option<u64>,
    pub use_proxies: bool,
    /// The daily update check (see `update`).
    pub updates: crate::update::Updates,
    /// "Update now": the download and installation, once clicked.
    pub installer: crate::update::install::Installer,
    /// The Discord presence thread (Preferences > Privacy).
    pub discord: crate::discord::Presence,
    /// What the last update check found, in words (Preferences > Privacy).
    pub update_status: Option<String>,
    /// The hardware detection summary was handed to the report module.
    pub(crate) hw_summary_sent: bool,
}

/// The export dialog and the background render queue.
pub struct Exports {
    pub dialog: crate::export_ui::ExportDialog,
    /// Background exports, one at a time (see `void_engine::queue`).
    pub queue: void_engine::queue::RenderQueue,
    /// The render queue window.
    pub show_queue: bool,
    /// Finished exports already counted in the statistics.
    pub counted: crate::stats_ui::Counted,
}

/// Dialogs, windows and confirmation prompts (other than export and the
/// file dialogs).
#[derive(Default)]
pub struct Windows {
    /// The keyboard preset welcome dialog (first run, or Help menu).
    pub welcome: crate::keymap_presets::Welcome,
    /// The first-run welcome flow and tour (Help > Replay welcome tour).
    pub onboarding: crate::onboarding::Onboarding,
    /// The "Report a bug" and "crashed last time" dialog.
    pub report: crate::report_ui::ReportDialog,
    /// One-time notices below the menu bar (the Discord note).
    pub notices: crate::notices::Notices,
    /// The Preferences window (Ctrl+,).
    pub prefs: crate::prefs_ui::PrefsUi,
    /// Preferences > Appearance's theme list and the theme editor.
    pub themes: crate::themes::ui::ThemesUi,
    pub shortcuts: crate::shortcuts_ui::ShortcutsUi,
    /// The version history window.
    pub versions: crate::versions_ui::VersionsUi,
    pub templates: crate::templates_ui::TemplatesUi,
    /// The undo history window.
    pub show_history: bool,
    pub(crate) show_cheat_sheet: bool,
    pub new_project: crate::new_project::NewProjectDialog,
    pub tts: crate::tts::TtsDialog,
    pub bleep: crate::bleep::BleepDialog,
    pub captions: crate::captions_ui::CaptionsDialog,
    pub silence: crate::silence_ui::SilenceDialog,
    /// The Freeze frame popup, and the frame being rendered for it or for Frame to PNG.
    pub freeze: crate::frames::FreezeDialog,
    pub frame_job: Option<crate::frames::FrameJob>,
    pub ramp: crate::ramp_ui::RampDialog,
    /// Media waiting for "remove its clips too?" confirmation.
    pub pending_remove: Option<SourceId>,
    /// Track waiting for "delete it and its clips?" confirmation.
    pub pending_track_delete: Option<void_core::TrackId>,
}

/// State of the side panels and bars that is not a dialog.
#[derive(Default)]
pub struct Panels {
    /// Meter display state: smoothed level and peak hold per channel, clip light.
    pub meter: crate::panels::MeterState,
    /// The media panel's Sounds tab (library scan, search, preview).
    pub sounds: crate::sounds_ui::SoundsState,
    /// The Online tab of the media panel.
    pub online: crate::online::OnlineState,
    /// Media item selected in the media list (Delete removes it).
    pub media_selected: Option<SourceId>,
}

/// How this run was started: command-line options, bench and screenshot
/// runs, and facts found at start-up.
pub struct Launch {
    pub(crate) bench: Option<crate::bench::Bench>,
    /// `--bench-export PATH`: export during the bench run.
    pub bench_export: Option<std::path::PathBuf>,
    /// `--bench-captions MODEL`: start auto captions when the bench starts
    /// (left running at close: the exit-crash check of W7).
    pub bench_captions: Option<std::path::PathBuf>,
    /// `--bench-autosave`: autosave every second during the bench.
    pub bench_autosave: bool,
    pub(crate) bench_last_autosave: Option<Instant>,
    /// `--screenshot`: save one frame and quit.
    pub screenshot: Option<crate::screenshot::Shot>,
    /// Diagnostics: import at most this many audio streams per file.
    pub(crate) max_audio_streams: Option<usize>,
    /// Frame rate of new untitled projects (`--fps`, default 60).
    pub default_fps: void_core::Rational,
    /// The GPU the window renders with (Preferences > About).
    pub gpu_info: String,
    /// `--effects`, `--reduce-motion`: the
    /// design effects for this run only (benches and screenshots; never saved).
    pub effects_override: EffectsOverride,
    /// `--bench-ui export`: show this dialog while the bench runs (a dialog
    /// over the playing picture).
    pub bench_ui: Option<String>,
    /// Screenshots only: start the properties panel at this width (points).
    pub props_width: Option<f32>,
    /// Screenshots only: the timeline panel at this height (points), for
    /// the `tl-*` targets that show many tracks.
    pub timeline_height: Option<f32>,
    /// The first run of an updated version, since then: confirmed after a few seconds.
    pub confirm_update: Option<Instant>,
}

/// Command-line overrides of the effects settings (see [`Launch::effects_override`]).
#[derive(Copy, Clone, Debug, Default)]
pub struct EffectsOverride {
    pub quality: Option<crate::design::Quality>,
    pub reduce_motion: Option<bool>,
}

impl EffectsOverride {
    /// `settings` with these overrides on top (and `VOID_REDUCE_MOTION=1`).
    pub fn apply(&self, settings: crate::design::Effects) -> crate::design::Effects {
        crate::design::Effects {
            quality: self.quality.unwrap_or(settings.quality),
            reduce_motion: self.reduce_motion.unwrap_or(settings.reduce_motion)
                || std::env::var_os("VOID_REDUCE_MOTION").is_some_and(|v| v == "1"),
        }
    }
}

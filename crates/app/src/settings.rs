//! User settings persisted in `~/.config/void-editor/settings.toml`.
//!
//! Every key is optional (missing keys take their default), and keys this
//! build doesn't know (a newer build's, or a typo) are kept in
//! [`Settings::extra`] and written back unchanged, so saving never loses
//! them. The Preferences window (`prefs_ui`) edits most of these; dialogs
//! also remember their last choices here.
//!
//! ```toml
//! proxy_resolution = "720p"   # "540p" | "720p" | "1080p"
//!
//! [export]                    # the export dialog's last settings
//! path = "/home/me/Videos/clip.mp4"
//! simple = true
//! quality = "balanced"        # "small" | "balanced" | "high"
//! ```

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use void_engine::ProxyResolution;

/// Range of the cache limits in Preferences > Storage, GB.
pub const CACHE_GB_MIN: u32 = 1;
pub const CACHE_GB_MAX: u32 = 10_000;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub proxy_resolution: String,
    /// Folder the New Project dialog starts in (the last one used).
    pub project_folder: Option<PathBuf>,
    /// Length of a still image when placed on the timeline, seconds.
    pub image_seconds: f64,
    /// Length of a new transition, seconds.
    pub transition_seconds: f64,
    /// Whisper model for auto captions (`void_captions::Model::id`).
    pub caption_model: String,
    /// Caption language: a code such as `en`, or `auto`.
    pub caption_language: String,
    /// Run whisper on the GPU (Vulkan) when it works.
    pub caption_gpu: bool,
    /// The caption style last picked (new captions get it).
    pub caption_style: String,
    /// Caption styles saved from a caption, after the built-in ones.
    pub caption_styles: Vec<void_core::CaptionStyle>,
    /// The kind the next added shape gets (the last one picked in the properties).
    pub shape_kind: void_core::ShapeKind,
    /// Named shape styles saved from a shape.
    pub shape_styles: Vec<void_core::ShapeStylePreset>,
    /// Remove silence: threshold (dBFS), minimum length and padding (seconds).
    pub silence_threshold_db: f32,
    pub silence_min_seconds: f64,
    pub silence_padding_seconds: f64,
    /// Length of a freeze frame, seconds (the popup's last value).
    pub freeze_seconds: f64,
    /// Folder the Frame to PNG dialog starts in (the last one used).
    pub frame_folder: Option<PathBuf>,
    /// Folder of the Sounds tab (sound-effects library).
    pub sounds_folder: Option<PathBuf>,
    /// Folder the LUT import dialog starts in (the last one used).
    pub lut_folder: Option<PathBuf>,
    /// Starred sounds, as absolute paths.
    pub sound_favourites: Vec<String>,
    /// Names and terms auto captions should know (Preferences > Captions).
    pub caption_words: Vec<String>,
    /// What auto captions get wrong: `[heard, write]`.
    pub caption_replacements: Vec<[String; 2]>,
    /// Volume of the previews in the Sounds tab, percent.
    pub sound_preview_volume: u32,
    /// Export dialog: last folder, file name and every option. Kept here so a
    /// new project starts from them instead of a default path.
    pub export: void_core::file::ExportPrefs,
    /// Speed ramp dialog: the last ramp applied (preset and numbers).
    pub ramp: void_core::RampParams,
    /// Camera recording speed, percent of real time (100, 50 or 25).
    pub camera_rate: u32,
    /// Countdown before a camera take started from the button, seconds
    /// (0, 3, 5 or 10).
    pub camera_countdown: u32,
    /// Smart guides: snap layers, crop edges, zoom focus and blur regions
    /// dragged on the preview to the frame's guides and other layers.
    pub smart_guides: bool,
    /// The first-run "Which shortcuts do you want?" question was answered
    /// (or skipped); the preset itself lives in keymap.toml.
    pub keymap_choice_stored: bool,

    // ---- Onboarding, updates and reports (see `onboarding`, `update`, `crash`) ----
    /// The first-run welcome flow was finished or skipped.
    pub onboarding_done: bool,
    /// Ask GitHub once a day whether a newer release exists (the only
    /// automatic network request; Preferences > Privacy).
    pub update_check: bool,
    /// Where the Online tab looks (`https://host`); asked only while it is shown.
    pub community_server: String,
    /// Unix time of the last completed check (0 = never).
    pub update_last_check: u64,
    /// Tag and page of the newest release the last check found (empty = none).
    pub update_latest: String,
    pub update_latest_url: String,
    /// The release tag whose notice was dismissed.
    pub update_dismissed: String,
    /// The release tag whose update pop-up was skipped ("Skip this version").
    pub update_skipped: String,
    /// Offer to report a crash at the next start (off: "Don't ask again").
    pub crash_ask: bool,
    /// Show "Playing Void Editor" on the user's Discord profile through the
    /// local Discord app (see `discord`; Preferences > Privacy). On by default.
    pub discord_presence: bool,
    /// The one-time note about the Discord presence was shown (the welcome
    /// flow's last screen, or the small notice for existing users).
    pub discord_notice_shown: bool,
    /// Keep local usage statistics (Preferences > Statistics; see `stats`).
    pub stats_enabled: bool,

    // ---- Preferences window (all defaulted, so older files load) ----
    /// Size and frame rate of new projects (untitled ones and the New Project dialog).
    pub project_width: u32,
    pub project_height: u32,
    pub project_fps: i64,
    /// Autosave at least this often while there are unsaved changes, seconds.
    pub autosave_seconds: u32,
    /// Keep versions of saved projects (File > Version history).
    pub version_history: bool,
    /// How many recent projects the start screen lists.
    pub recent_projects: usize,
    /// Size limit of the proxy cache, GB: the least recently used proxies
    /// are deleted beyond it (never the open project's).
    pub proxy_cache_gb: u32,
    /// Size limit of the reversed clip render cache, GB.
    pub reverse_cache_gb: u32,
    /// Interface language (placeholder: only English exists).
    pub language: String,
    /// Video decoding backend: "auto" (the first working hardware backend,
    /// VAAPI before NVIDIA, measured against software per source), "vaapi",
    /// "nvidia" (experimental) or "software". Needs a restart.
    pub decoder: String,
    /// Audio output device name; empty = the system default. Needs a restart.
    pub audio_device: String,
    /// Play short snippets while scrubbing (Shift+S).
    pub audio_scrub: bool,
    /// Play and scrub through proxies when they help (P); off = originals only.
    pub use_proxies: bool,
    /// Timeline snapping (N).
    pub snapping: bool,
    /// Length of a new fade from / to black at a free clip edge, seconds.
    pub fade_seconds: f64,
    /// Delete closes the gap (ripple delete); Shift+Delete then leaves it.
    pub delete_ripples: bool,
    /// Encoding backend (exports, proxies, reversed renders): "auto" (the
    /// first working hardware encoder, VAAPI before NVIDIA; on Windows AMF,
    /// for exports), "vaapi", "amf", "nvidia" (experimental) or "software" (x264 / x265 / SVT-AV1). A
    /// chosen backend that doesn't work falls back to another one, then to
    /// software if the export allows it.
    pub export_encoder: String,
    /// Exports left unfinished by the last session: "ask", "resume" or "discard".
    pub queue_restore: String,
    /// Open the render queue window when exports are added to it.
    pub queue_show_on_add: bool,
    /// Whisper models folder; `None` = `~/.local/share/void-editor/models`.
    pub caption_models_folder: Option<PathBuf>,
    /// The interface theme: a built-in one's id (`themes::presets`), or
    /// `custom/<file name>` for one in the themes folder.
    pub theme: String,
    /// Accent colour over the theme's: a palette name (`mauve`, `blue`, …) or
    /// `#rrggbb`; empty = the theme's own.
    pub accent: String,
    /// Height of the timeline's tracks, times the default (0.4 to 2).
    pub track_height: f32,
    /// Interface scale (egui zoom factor).
    pub ui_scale: f32,
    /// Text size relative to the default type scale.
    pub font_scale: f32,
    /// Tighter spacing in panels and lists.
    pub compact: bool,
    /// Effects quality: "low", "medium" or "high" (docs/design-system.md,
    /// Quality): shadows of menus and dialogs.
    pub effects_quality: String,
    /// Reduce animations: hover fades, slides and openings jump to their end.
    pub reduce_animations: bool,
    /// Who draws the title bar: "custom" (the app's bar with the menus and
    /// window buttons) or "system" (the window manager's decorations, with
    /// the menu bar beneath; best on tiling window managers). Applies live.
    pub title_bar: String,
    /// The design of the interface (`crate::looks`): `default` or `liquid-glass`.
    pub look: String,
    /// The window's size, position and maximised state at the last exit.
    pub window: crate::titlebar::WindowMemory,

    /// Keys this build doesn't know, kept as they were.
    #[serde(flatten)]
    pub extra: std::collections::BTreeMap<String, toml::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            proxy_resolution: ProxyResolution::default().label().into(),
            project_folder: None,
            image_seconds: 5.0,
            transition_seconds: void_core::DEFAULT_TRANSITION_SECONDS,
            caption_model: void_captions::Model::DEFAULT.id().into(),
            caption_language: "auto".into(),
            caption_gpu: true,
            caption_style: "Default".into(),
            caption_styles: vec![],
            shape_kind: void_core::ShapeKind::Rectangle,
            shape_styles: vec![],
            silence_threshold_db: void_engine::silence::Settings::default().threshold_db,
            silence_min_seconds: void_engine::silence::Settings::default().min_seconds,
            silence_padding_seconds: void_engine::silence::Settings::default().padding_seconds,
            freeze_seconds: crate::frames::DEFAULT_HOLD_SECONDS,
            frame_folder: None,
            sounds_folder: None,
            lut_folder: None,
            sound_favourites: vec![],
            sound_preview_volume: 100,
            caption_words: vec![],
            caption_replacements: vec![],
            export: Default::default(),
            ramp: Default::default(),
            camera_rate: 100,
            camera_countdown: crate::camera_ui::DEFAULT_COUNTDOWN,
            smart_guides: true,
            keymap_choice_stored: false,
            onboarding_done: false,
            update_check: true,
            community_server: crate::online::net::DEFAULT_SERVER.into(),
            update_last_check: 0,
            update_latest: String::new(),
            update_latest_url: String::new(),
            update_dismissed: String::new(),
            update_skipped: String::new(),
            crash_ask: true,
            discord_presence: true,
            discord_notice_shown: false,
            stats_enabled: true,
            project_width: 1920,
            project_height: 1080,
            project_fps: 60,
            autosave_seconds: crate::session::AUTOSAVE_INTERVAL.as_secs() as u32,
            version_history: true,
            recent_projects: 10,
            proxy_cache_gb: (void_engine::disk_cache::DEFAULT_PROXY_LIMIT / void_engine::disk_cache::GB) as u32,
            reverse_cache_gb: (void_engine::disk_cache::DEFAULT_REVERSE_LIMIT / void_engine::disk_cache::GB) as u32,
            language: "en".into(),
            decoder: "auto".into(),
            audio_device: String::new(),
            audio_scrub: true,
            use_proxies: true,
            snapping: true,
            fade_seconds: void_core::DEFAULT_TRANSITION_SECONDS,
            delete_ripples: false,
            export_encoder: "auto".into(),
            queue_restore: "ask".into(),
            queue_show_on_add: false,
            caption_models_folder: None,
            theme: crate::themes::presets::DEFAULT.into(),
            accent: String::new(),
            track_height: 1.0,
            ui_scale: 1.0,
            font_scale: 1.0,
            compact: false,
            effects_quality: crate::design::Quality::default().key().into(),
            reduce_animations: false,
            title_bar: crate::titlebar::Mode::default().key().into(),
            look: crate::looks::LookId::default().key().into(),
            window: Default::default(),
            extra: Default::default(),
        }
    }
}

impl Settings {
    pub fn path() -> Option<PathBuf> {
        void_media::paths::config().map(|d| d.join("settings.toml"))
    }

    /// Load, falling back to defaults (missing file or keys, or parse errors).
    pub fn load() -> Self {
        let Some(path) = Self::path().filter(|p| p.exists()) else { return Self::default() };
        Self::load_from(&path)
    }

    /// The settings in `path`; the defaults if it can't be read, with a copy
    /// kept because the next save replaces the file.
    fn load_from(path: &std::path::Path) -> Self {
        match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|s| Self::from_toml(&s).map_err(|e| e.to_string()))
        {
            Ok(s) => s,
            Err(e) => {
                crate::fs_util::report_broken("settings", path, &e);
                Self::default()
            }
        }
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        if let Err(e) = self.save_to(&path) {
            log::error!("saving {}: {e}", path.display());
        }
    }

    /// Parse a settings file (missing keys take defaults; unknown keys go to `extra`).
    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str::<Self>(text).map(Self::sanitized)
    }

    /// Every number finite and in range: TOML accepts `nan` and `inf`, and a
    /// hand-edited file can hold anything. Bad values take the default.
    pub fn sanitized(mut self) -> Self {
        let d = Self::default();
        let f64_in = |x: f64, lo: f64, hi: f64, d: f64| if x.is_finite() { x.clamp(lo, hi) } else { d };
        self.image_seconds = f64_in(self.image_seconds, 0.1, 3600.0, d.image_seconds);
        self.transition_seconds = f64_in(self.transition_seconds, 0.05, 60.0, d.transition_seconds);
        self.silence_threshold_db = if self.silence_threshold_db.is_finite() {
            self.silence_threshold_db.clamp(-120.0, 0.0)
        } else {
            d.silence_threshold_db
        };
        self.silence_min_seconds = f64_in(self.silence_min_seconds, 0.0, 600.0, d.silence_min_seconds);
        self.silence_padding_seconds = f64_in(self.silence_padding_seconds, 0.0, 60.0, d.silence_padding_seconds);
        self.freeze_seconds = f64_in(self.freeze_seconds, 0.1, 600.0, d.freeze_seconds);
        self.fade_seconds = f64_in(self.fade_seconds, 0.0, 60.0, d.fade_seconds);
        let heights = crate::timeline::TRACK_HEIGHTS;
        self.track_height = if self.track_height.is_finite() {
            self.track_height.clamp(*heights.start(), *heights.end())
        } else {
            d.track_height
        };
        self.ui_scale = if self.ui_scale.is_finite() { self.ui_scale.clamp(0.5, 3.0) } else { d.ui_scale };
        self.font_scale = if self.font_scale.is_finite() { self.font_scale.clamp(0.75, 1.5) } else { d.font_scale };
        self.project_width = void_core::sane_dim(self.project_width, d.project_width);
        self.project_height = void_core::sane_dim(self.project_height, d.project_height);
        if !void_core::Rational::new(self.project_fps, 1).is_sane_fps() {
            self.project_fps = d.project_fps;
        }
        self.community_server = crate::online::net::server(&self.community_server).unwrap_or(d.community_server);
        self.export = std::mem::take(&mut self.export).sanitized();
        self.ramp = self.ramp.clamped();
        if crate::design::Quality::parse(&self.effects_quality).is_none() {
            self.effects_quality = d.effects_quality;
        }
        if crate::titlebar::Mode::parse(&self.title_bar).is_none() {
            self.title_bar = d.title_bar;
        }
        if crate::looks::LookId::parse(&self.look).is_none() {
            self.look = d.look;
        }
        self.window = self.window.sanitized();
        self
    }

    /// The file's text: known keys and the unknown ones kept in `extra`.
    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    /// Write atomically to `path` (a crash mid-write leaves the old file).
    pub fn save_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        void_core::file::write_atomic(path, self.to_toml().as_bytes())
    }

    /// The chosen look of the interface (`crate::looks`).
    pub fn interface_look(&self) -> crate::looks::LookId {
        crate::looks::LookId::parse(&self.look).unwrap_or_default()
    }

    /// Text scale and compact spacing (Preferences > Appearance).
    pub fn look(&self) -> crate::style::Look {
        let effects = self.effects();
        crate::style::Look {
            font_scale: self.font_scale,
            compact: self.compact,
            quality: effects.quality,
            reduce_motion: effects.reduce_motion,
        }
    }

    /// The effects settings (docs/design-system.md, Quality and Motion).
    pub fn effects(&self) -> crate::design::Effects {
        crate::design::Effects {
            quality: crate::design::Quality::parse(&self.effects_quality).unwrap_or_default(),
            reduce_motion: self.reduce_animations,
        }
    }

    /// Who draws the title bar (Preferences > Appearance).
    pub fn title_bar(&self) -> crate::titlebar::Mode {
        crate::titlebar::Mode::parse(&self.title_bar).unwrap_or_default()
    }

    /// The autosave interval (Preferences > General), at least 5 s.
    pub fn autosave_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.autosave_seconds.clamp(5, 3600) as u64)
    }

    /// The proxy cache limit in bytes (at least 1 GB).
    pub fn proxy_cache_limit(&self) -> u64 {
        self.proxy_cache_gb.clamp(CACHE_GB_MIN, CACHE_GB_MAX) as u64 * void_engine::disk_cache::GB
    }

    /// The reverse render cache limit in bytes (at least 1 GB).
    pub fn reverse_cache_limit(&self) -> u64 {
        self.reverse_cache_gb.clamp(CACHE_GB_MIN, CACHE_GB_MAX) as u64 * void_engine::disk_cache::GB
    }

    pub fn proxy_resolution(&self) -> ProxyResolution {
        ProxyResolution::parse(&self.proxy_resolution).unwrap_or_default()
    }

    pub fn set_proxy_resolution(&mut self, res: ProxyResolution) {
        self.proxy_resolution = res.label().into();
    }
}

#[cfg(test)]
mod tests {
    /// The design system's effects keys: defaults for old files, values kept, unknown quality refused.
    #[test]
    fn broken_settings_are_kept_before_the_defaults_replace_them() {
        let dir = std::env::temp_dir().join(format!("void-settings-broken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.toml");
        let text = "image_seconds = 9.0\nui_scale = \"large\"\n";
        std::fs::write(&file, text).unwrap();
        let s = Settings::load_from(&file);
        assert_eq!(s.image_seconds, Settings::default().image_seconds);
        s.save_to(&file).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("settings.broken.toml")).unwrap(), text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn effects_settings_persist_and_old_files_load() {
        use crate::design::{Effects, Quality};
        let old = Settings::from_toml("snapping = false\n").unwrap();
        assert_eq!(old.effects(), Effects { quality: Quality::Medium, reduce_motion: false });
        // A file from the glass showcase build keeps its old keys as unknown keys.
        let s = Settings::from_toml("effects_quality = \"high\"\nglass = false\nreduce_animations = true\n").unwrap();
        assert_eq!(s.effects(), Effects { quality: Quality::High, reduce_motion: true });
        let back = Settings::from_toml(&s.to_toml()).unwrap();
        assert_eq!(back.effects(), s.effects());
        assert!(s.to_toml().contains("glass = false"), "unknown keys are kept");
        let bad = Settings::from_toml("effects_quality = \"ultra\"\n").unwrap();
        assert_eq!(bad.effects_quality, "medium");
    }

    #[test]
    fn non_finite_and_absurd_numbers_are_sanitised() {
        let text = "image_seconds = nan\ntransition_seconds = inf\nsilence_threshold_db = -inf\n\
                    freeze_seconds = -1.0\nfade_seconds = nan\nui_scale = nan\nfont_scale = 99.0\n\
                    project_width = 0\nproject_height = 4000000000\nproject_fps = 0\n\
                    [export]\ncrop_offset = nan\nsize_limit_mb = inf\n";
        let s = Settings::from_toml(text).unwrap();
        let d = Settings::default();
        assert_eq!(s.image_seconds, d.image_seconds);
        assert_eq!(s.transition_seconds, d.transition_seconds);
        assert_eq!(s.silence_threshold_db, d.silence_threshold_db);
        assert_eq!(s.freeze_seconds, 0.1);
        assert_eq!(s.fade_seconds, d.fade_seconds);
        assert_eq!(s.ui_scale, d.ui_scale);
        assert_eq!(s.font_scale, 1.5);
        assert_eq!((s.project_width, s.project_height, s.project_fps), (1920, 8192, d.project_fps));
        assert_eq!((s.export.crop_offset, s.export.size_limit_mb), (0.0, d.export.size_limit_mb));
    }

    #[test]
    fn garbage_settings_are_an_error_not_a_panic() {
        for text in ["\0\0", "= = =", "image_seconds = \"x\"", "[[[", "project_fps = 1e999"] {
            let _ = Settings::from_toml(text);
        }
    }

    use super::*;

    #[test]
    fn defaults_and_parsing() {
        assert_eq!(Settings::default().proxy_resolution(), ProxyResolution::P720);
        let s: Settings = toml::from_str("proxy_resolution = \"1080p\"").unwrap();
        assert_eq!(s.proxy_resolution(), ProxyResolution::P1080);
        let s: Settings = toml::from_str("proxy_resolution = \"nonsense\"").unwrap();
        assert_eq!(s.proxy_resolution(), ProxyResolution::P720, "bad value falls back to the default");
        let s: Settings = toml::from_str("").unwrap();
        assert_eq!(s.proxy_resolution(), ProxyResolution::P720);
    }

    #[test]
    fn export_settings_persist_and_old_files_load() {
        // A settings.toml from before the export section exists still loads.
        let old: Settings = toml::from_str("proxy_resolution = \"540p\"\nimage_seconds = 3.0").unwrap();
        assert_eq!(old.export, Default::default());
        assert!(old.export.simple && old.export.path.is_empty());
        // Saved export settings survive a TOML round trip, including the
        // folder (the dialog must never fall back to a default path).
        let mut s = Settings::default();
        s.export.path = "/home/me/Videos/Edits/clip.mp4".into();
        s.export.simple = false;
        s.export.resolution = "1080x1920".into();
        s.export.audio_only = true;
        s.export.audio_format = "opus".into();
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.export, s.export);
        assert_eq!(back.proxy_resolution(), s.proxy_resolution());
    }

    #[test]
    fn saved_shape_styles_persist_and_old_files_load() {
        let old: Settings = toml::from_str("image_seconds = 3.0").unwrap();
        assert!(old.shape_styles.is_empty() && old.shape_kind == void_core::ShapeKind::Rectangle);
        let mut s = Settings::default();
        let mut shape = void_core::ShapeClip::new(void_core::ShapeKind::Arrow);
        shape.style.shadow = Some(void_core::ShapeShadow::default());
        shape.anim_in = void_core::TextAnim { kind: void_core::AnimKind::Wipe, seconds: 0.6, ..Default::default() };
        s.shape_styles = vec![void_core::ShapeStylePreset::from_shape("Red arrow", &shape)];
        s.shape_kind = void_core::ShapeKind::Highlight;
        let back: Settings = toml::from_str(&toml::to_string_pretty(&s).unwrap()).unwrap();
        assert_eq!(back.shape_styles, s.shape_styles);
        assert_eq!(back.shape_kind, void_core::ShapeKind::Highlight);
    }

    #[test]
    fn saved_caption_styles_persist_and_old_files_load() {
        let old: Settings = toml::from_str("image_seconds = 3.0").unwrap();
        assert!(old.caption_styles.is_empty() && old.caption_style == "Default");
        let mut s = Settings::default();
        let mut mine = void_core::CaptionStyle::builtin(void_core::BuiltinCaptionStyle::Karaoke, [1080, 1920]);
        mine.name = "My karaoke".into();
        mine.anim_out =
            void_core::TextAnim { kind: void_core::AnimKind::Typewriter, seconds: 0.4, ..Default::default() };
        s.caption_styles = vec![mine.clone()];
        s.caption_style = "My karaoke".into();
        let back: Settings = toml::from_str(&toml::to_string_pretty(&s).unwrap()).unwrap();
        assert_eq!(back.caption_styles, vec![mine]);
        assert_eq!(back.caption_style, "My karaoke");
    }

    #[test]
    fn sounds_folder_and_favourites_persist_and_old_files_load() {
        let old: Settings = toml::from_str("image_seconds = 3.0").unwrap();
        assert!(old.sounds_folder.is_none() && old.sound_favourites.is_empty());
        let s = Settings {
            sounds_folder: Some("/home/me/Sounds".into()),
            sound_favourites: vec!["/home/me/Sounds/a b.wav".into(), "/home/me/Sounds/x/y.flac".into()],
            ..Default::default()
        };
        let back: Settings = toml::from_str(&toml::to_string_pretty(&s).unwrap()).unwrap();
        assert_eq!(back.sounds_folder, s.sounds_folder);
        assert_eq!(back.sound_favourites, s.sound_favourites);
    }

    #[test]
    fn camera_countdown_persists_and_defaults_to_five() {
        let old: Settings = toml::from_str("camera_rate = 50").unwrap();
        assert_eq!(old.camera_countdown, 5);
        for seconds in crate::camera_ui::COUNTDOWNS {
            let s = Settings { camera_countdown: seconds, ..Default::default() };
            let back: Settings = toml::from_str(&toml::to_string_pretty(&s).unwrap()).unwrap();
            assert_eq!(back.camera_countdown, seconds);
        }
    }

    #[test]
    fn title_bar_and_window_memory_persist_with_safe_defaults() {
        use crate::titlebar::{Mode, WindowMemory};
        let d = Settings::default();
        assert_eq!(d.title_bar(), Mode::Custom, "custom everywhere by default");
        assert_eq!(d.window, WindowMemory::default());
        // An older file (no keys) loads with the defaults.
        assert_eq!(Settings::from_toml("").unwrap().title_bar(), Mode::Custom);
        let s = Settings {
            title_bar: Mode::System.key().into(),
            window: WindowMemory { width: 1280.0, height: 720.0, x: Some(40.0), y: Some(30.0), maximized: true },
            ..Default::default()
        };
        let back = Settings::from_toml(&s.to_toml()).unwrap();
        assert_eq!(back.title_bar(), Mode::System);
        assert_eq!(back.window, s.window);
        // Junk falls back: an unknown mode, sizes out of range, positions far off.
        let junk = "title_bar = \"fancy\"\n[window]\nwidth = 5.0\nheight = nan\nx = 1e9\ny = 10.0\n";
        let j = Settings::from_toml(junk).unwrap();
        assert_eq!(j.title_bar(), Mode::Custom);
        assert_eq!(j.window.width, crate::titlebar::MIN_SIZE[0]);
        assert_eq!(j.window.height, crate::titlebar::DEFAULT_SIZE[1]);
        assert_eq!((j.window.x, j.window.y), (None, Some(10.0)));
    }

    #[test]
    fn smart_guides_persist_and_default_to_on() {
        assert!(Settings::default().smart_guides);
        let old: Settings = toml::from_str("camera_rate = 50").unwrap();
        assert!(old.smart_guides, "files from before the setting turn guides on");
        let s = Settings { smart_guides: false, ..Default::default() };
        let back: Settings = toml::from_str(&toml::to_string_pretty(&s).unwrap()).unwrap();
        assert!(!back.smart_guides);
    }

    #[test]
    fn onboarding_updates_and_crash_prompts_persist_with_safe_defaults() {
        let d = Settings::default();
        assert!(!d.onboarding_done, "a fresh install shows the welcome flow");
        assert!(d.update_check && d.crash_ask, "both default on, both can be switched off");
        assert_eq!(d.update_last_check, 0);
        // Files from before these settings load with the defaults.
        let old: Settings = toml::from_str("camera_rate = 50").unwrap();
        assert!(!old.onboarding_done && old.update_check && old.crash_ask && old.update_latest.is_empty());
        let s = Settings {
            onboarding_done: true,
            update_check: false,
            update_last_check: 1_700_000_000,
            update_latest: "v0.2.0".into(),
            update_latest_url: "https://github.com/NothingGaming12/Void-Editor/releases/tag/v0.2.0".into(),
            update_dismissed: "v0.2.0".into(),
            crash_ask: false,
            ..Default::default()
        };
        let back: Settings = toml::from_str(&s.to_toml()).unwrap();
        assert!(back.onboarding_done && !back.update_check && !back.crash_ask);
        assert_eq!((back.update_last_check, back.update_latest.as_str()), (1_700_000_000, "v0.2.0"));
        assert_eq!(back.update_dismissed, "v0.2.0");
    }

    /// Keys a newer build (or a hand edit) wrote survive a load and save,
    /// including whole tables, while known keys keep working.
    #[test]
    fn discord_presence_defaults_on_and_its_choices_persist() {
        let d = Settings::default();
        assert!(d.discord_presence && !d.discord_notice_shown, "on by default, the note not yet shown");
        let old = Settings::from_toml("update_check = true").unwrap();
        assert!(old.discord_presence && !old.discord_notice_shown, "an older file: on, note still to show");
        let s = Settings { discord_presence: false, discord_notice_shown: true, ..Default::default() };
        let back = Settings::from_toml(&s.to_toml()).unwrap();
        assert!(!back.discord_presence && back.discord_notice_shown);
    }

    #[test]
    fn unknown_keys_are_kept_on_save() {
        let text = r#"
proxy_resolution = "540p"
future_option = 42
future_name = "kept"
image_seconds = 3.0

[export]
path = "/tmp/a.mp4"
simple = false

[future_table]
answer = true
list = [1, 2, 3]
"#;
        let s = Settings::from_toml(text).unwrap();
        assert_eq!(s.proxy_resolution(), ProxyResolution::P540);
        assert_eq!(s.image_seconds, 3.0);
        assert!(!s.export.simple);
        assert_eq!(s.extra.get("future_option"), Some(&toml::Value::Integer(42)));
        assert!(!s.extra.contains_key("proxy_resolution"), "known keys don't land in extra");
        let mut changed = s.clone();
        changed.snapping = false;
        let back = Settings::from_toml(&changed.to_toml()).unwrap();
        assert_eq!(back.extra, s.extra, "unknown keys survive a save");
        assert!(!back.snapping && back.proxy_resolution() == ProxyResolution::P540);
        let table = back.extra.get("future_table").and_then(|v| v.as_table()).unwrap();
        assert_eq!(table.get("answer"), Some(&toml::Value::Boolean(true)));
        // Atomic save to a file and back.
        let dir = std::env::temp_dir().join(format!("void-settings-{}", std::process::id()));
        let path = dir.join("settings.toml");
        changed.save_to(&path).unwrap();
        let loaded = Settings::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(loaded.extra, s.extra);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Every preference round-trips through TOML, and an empty file gives the defaults.
    #[test]
    fn hardware_choices_round_trip_and_old_values_still_read() {
        use void_media::backend::{Backend, Choice};
        for (decoder, encoder) in [("nvidia", "vaapi"), ("vaapi", "nvidia"), ("software", "auto")] {
            let s = Settings { decoder: decoder.into(), export_encoder: encoder.into(), ..Default::default() };
            let back = Settings::from_toml(&s.to_toml()).unwrap();
            assert_eq!((back.decoder.as_str(), back.export_encoder.as_str()), (decoder, encoder));
        }
        // Values older builds wrote: "auto" / "software" for decoding;
        // "vaapi" (once "GPU only") now prefers VAAPI and may fall back.
        let old = Settings::from_toml("decoder = \"software\"\nexport_encoder = \"vaapi\"").unwrap();
        assert_eq!(Choice::parse(&old.decoder), Choice::Prefer(Backend::Software));
        assert_eq!(Choice::parse(&old.export_encoder), Choice::Prefer(Backend::Vaapi));
        assert_eq!(Choice::parse(&Settings::default().decoder), Choice::Auto);
        // Windows' decoder.
        let win = Settings::from_toml("decoder = \"d3d11va\"").unwrap();
        assert_eq!(Choice::parse(&win.decoder), Choice::Prefer(Backend::D3d11va));
        // Windows' encoder.
        let win = Settings::from_toml("export_encoder = \"amf\"").unwrap();
        assert_eq!(Choice::parse(&win.export_encoder), Choice::Prefer(Backend::Amf));
        // A value from a newer build reads as Auto rather than failing.
        let new = Settings::from_toml("decoder = \"some-future-backend\"").unwrap();
        assert_eq!(Choice::parse(&new.decoder), Choice::Auto);
    }

    #[test]
    fn preferences_round_trip_and_default() {
        let d = Settings::from_toml("").unwrap();
        assert_eq!(d.to_toml(), Settings::default().to_toml());
        assert_eq!((d.project_width, d.project_height, d.project_fps), (1920, 1080, 60));
        assert_eq!(d.autosave_seconds, 30);
        assert_eq!(d.recent_projects, 10);
        assert!(d.audio_scrub && d.use_proxies && d.snapping && !d.delete_ripples && !d.compact);
        assert_eq!((d.decoder.as_str(), d.export_encoder.as_str(), d.queue_restore.as_str()), ("auto", "auto", "ask"));
        assert_eq!((d.ui_scale, d.font_scale), (1.0, 1.0));
        let s = Settings {
            project_width: 1080,
            project_height: 1920,
            project_fps: 30,
            autosave_seconds: 120,
            recent_projects: 20,
            decoder: "software".into(),
            audio_device: "USB Audio".into(),
            audio_scrub: false,
            use_proxies: false,
            snapping: false,
            fade_seconds: 1.5,
            delete_ripples: true,
            export_encoder: "software".into(),
            queue_restore: "resume".into(),
            queue_show_on_add: true,
            caption_models_folder: Some("/data/models".into()),
            accent: "blue".into(),
            ui_scale: 1.25,
            font_scale: 1.1,
            compact: true,
            ..Default::default()
        };
        let back = Settings::from_toml(&s.to_toml()).unwrap();
        assert_eq!(back.to_toml(), s.to_toml());
        assert_eq!(back.caption_models_folder, s.caption_models_folder);
        assert_eq!(back.accent, "blue");
    }

    /// Audit bug 4: the cache limits default to 20 GB (proxies) and 40 GB
    /// (reverse renders), older files without the keys get them, and silly
    /// values are clamped to at least 1 GB.
    #[test]
    fn cache_limits_default_load_and_clamp() {
        let gb = void_engine::disk_cache::GB;
        let d = Settings::default();
        assert_eq!((d.proxy_cache_limit(), d.reverse_cache_limit()), (20 * gb, 40 * gb));
        let old: Settings = toml::from_str("proxy_resolution = \"720p\"").unwrap();
        assert_eq!(old.proxy_cache_gb, 20);
        let s: Settings = toml::from_str("proxy_cache_gb = 0\nreverse_cache_gb = 100").unwrap();
        assert_eq!((s.proxy_cache_limit(), s.reverse_cache_limit()), (gb, 100 * gb));
        let msg = void_engine::proxy_low_space_message("a.mp4", 5 * gb, gb);
        assert!(msg.contains("about 5.0 GB") && msg.contains("1.0 GB is free") && !msg.contains('→'), "{msg}");
    }
}

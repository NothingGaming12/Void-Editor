//! User settings persisted in `~/.config/void-editor/settings.toml`.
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
            silence_threshold_db: void_engine::silence::Settings::default().threshold_db,
            silence_min_seconds: void_engine::silence::Settings::default().min_seconds,
            silence_padding_seconds: void_engine::silence::Settings::default().padding_seconds,
            freeze_seconds: crate::frames::DEFAULT_HOLD_SECONDS,
            frame_folder: None,
            sounds_folder: None,
            lut_folder: None,
            sound_favourites: vec![],
            export: Default::default(),
            ramp: Default::default(),
            camera_rate: 100,
            camera_countdown: crate::camera_ui::DEFAULT_COUNTDOWN,
            smart_guides: true,
            keymap_choice_stored: false,
        }
    }
}

impl Settings {
    pub fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("void-editor").join("settings.toml"))
    }

    /// Load, falling back to defaults (missing file or keys, or parse errors).
    pub fn load() -> Self {
        let Some(path) = Self::path().filter(|p| p.exists()) else { return Self::default() };
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|s| toml::from_str(&s).map_err(|e| e.to_string()))
        {
            Ok(s) => s,
            Err(e) => {
                log::error!("settings {}: {e}; using defaults", path.display());
                Self::default()
            }
        }
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        let result = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(&path, toml::to_string_pretty(self).unwrap_or_default()));
        if let Err(e) = result {
            log::error!("saving {}: {e}", path.display());
        }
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
    fn saved_caption_styles_persist_and_old_files_load() {
        let old: Settings = toml::from_str("image_seconds = 3.0").unwrap();
        assert!(old.caption_styles.is_empty() && old.caption_style == "Default");
        let mut s = Settings::default();
        let mut mine = void_core::CaptionStyle::builtin(void_core::BuiltinCaptionStyle::Karaoke, [1080, 1920]);
        mine.name = "My karaoke".into();
        mine.anim_out = void_core::TextAnim { kind: void_core::AnimKind::Typewriter, seconds: 0.4 };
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
    fn smart_guides_persist_and_default_to_on() {
        assert!(Settings::default().smart_guides);
        let old: Settings = toml::from_str("camera_rate = 50").unwrap();
        assert!(old.smart_guides, "files from before the setting turn guides on");
        let s = Settings { smart_guides: false, ..Default::default() };
        let back: Settings = toml::from_str(&toml::to_string_pretty(&s).unwrap()).unwrap();
        assert!(!back.smart_guides);
    }
}

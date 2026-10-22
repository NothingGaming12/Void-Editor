//! User settings persisted in `~/.config/void-editor/settings.toml`.
//!
//! ```toml
//! proxy_resolution = "720p"   # "540p" | "720p" | "1080p"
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
}

impl Default for Settings {
    fn default() -> Self {
        Self { proxy_resolution: ProxyResolution::default().label().into(), project_folder: None, image_seconds: 5.0 }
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
}

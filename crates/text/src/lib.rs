//! Text clips as pictures.
//!
//! [`rasterize`] turns a [`TextClip`] (words plus a [`TextStyle`]) into a
//! premultiplied RGBA bitmap: background box, drop shadow, outline and fill,
//! laid out with real shaping (ligatures, kerning, font fallback, wrapping)
//! by cosmic-text. The preview and the export both call it, so what you see
//! is what gets rendered; the compositor then places the bitmap like any
//! other layer.
//!
//! Everything is in *canvas pixels* scaled by `scale` (output pixels per
//! canvas pixel), so the export can rasterize at its own resolution and stay
//! sharp, with identical proportions.
//!
//! Fonts come from the system. Loading them takes a moment, so call
//! [`warm_up`] early; [`families`] lists what's installed.

mod effects;
mod raster;

pub use raster::{Rasterized, rasterize};

use cosmic_text::{FontSystem, SwashCache};
use parking_lot::Mutex;
use std::sync::OnceLock;

/// Shared font database and glyph cache.
pub(crate) struct Engine {
    pub fonts: FontSystem,
    pub swash: SwashCache,
}

static ENGINE: OnceLock<Mutex<Engine>> = OnceLock::new();
static FAMILIES: OnceLock<Vec<String>> = OnceLock::new();

pub(crate) fn engine() -> &'static Mutex<Engine> {
    ENGINE.get_or_init(|| {
        let started = std::time::Instant::now();
        let fonts = FontSystem::new();
        let mut names: Vec<String> =
            fonts.db().faces().filter_map(|f| f.families.first().map(|(name, _)| name.clone())).collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        log::info!("{} font families loaded in {:?}", names.len(), started.elapsed());
        let _ = FAMILIES.set(names);
        Mutex::new(Engine { fonts, swash: SwashCache::new() })
    })
}

/// Load the system fonts on a background thread (idempotent).
pub fn warm_up() {
    let _ = std::thread::Builder::new().name("fonts".into()).spawn(|| {
        // Caught and logged (this crate has no status bar to report to); the
        // first text draw then loads the fonts again on its own thread.
        if std::panic::catch_unwind(engine).is_err() {
            log::error!("loading the system fonts panicked");
        }
    });
}

/// Installed font families, sorted; `None` until the fonts have loaded.
pub fn families() -> Option<&'static [String]> {
    FAMILIES.get().map(Vec::as_slice)
}

/// Whether a family is installed (`None` until the fonts have loaded).
pub fn has_family(name: &str) -> Option<bool> {
    families().map(|f| f.iter().any(|n| n == name))
}

/// Block until the system fonts are loaded; whether any font exists (a
/// bare container has none: tests that draw text skip themselves).
pub fn fonts_available() -> bool {
    engine();
    families().is_some_and(|f| !f.is_empty())
}

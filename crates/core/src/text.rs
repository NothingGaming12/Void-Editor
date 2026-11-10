//! Text clips: what to write and how it looks.
//!
//! A text clip lives on a video track like any other clip (it composites by
//! track order) but has no source file: its picture is rasterized from this
//! description by the `void-text` crate, identically for the preview and the
//! export. Lengths are in project-frame pixels (a 1080p project: 72 px is a
//! 72 px tall line), so a text keeps its look when the project is exported
//! at another size. Colours are straight (non-premultiplied) sRGB RGBA.

use crate::file::Fnv64;
use serde::{Deserialize, Serialize};

/// Straight sRGB RGBA, 0–255.
pub type Rgba = [u8; 4];

/// Font used for new text.
pub const DEFAULT_FONT: &str = "JetBrains Mono";

/// Length of a new text clip.
pub const DEFAULT_TEXT_SECONDS: f64 = 4.0;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

/// How a text clip looks. Every field has a default, so older files and
/// hand-written ones can leave any out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    /// Font family name (as installed; falls back to the default font when missing).
    pub family: String,
    /// Font size in project-frame pixels.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: Rgba,
    /// Outline thickness in pixels (0 = none), drawn outside the letters.
    pub outline_width: f32,
    pub outline_color: Rgba,
    /// Drop shadow distance in pixels (0 = none), towards the bottom right.
    pub shadow_distance: f32,
    pub shadow_blur: f32,
    pub shadow_color: Rgba,
    /// Background box behind the text (alpha 0 = none).
    pub box_color: Rgba,
    pub box_padding: f32,
    pub box_radius: f32,
    pub align: TextAlign,
    /// Lines wrap at this fraction of the frame width.
    pub max_width: f32,
}

impl TextStyle {
    pub const MIN_SIZE: f32 = 4.0;
    pub const MAX_SIZE: f32 = 1200.0;
    pub const MAX_LENGTH: f32 = 400.0;

    /// Values within the ranges the rasterizer supports (hand-edited files).
    pub fn clamped(mut self) -> Self {
        let fin = |x: f32, lo: f32, hi: f32, d: f32| if x.is_finite() { x.clamp(lo, hi) } else { d };
        self.size = fin(self.size, Self::MIN_SIZE, Self::MAX_SIZE, 72.0);
        self.outline_width = fin(self.outline_width, 0.0, Self::MAX_LENGTH, 0.0);
        self.shadow_distance = fin(self.shadow_distance, 0.0, Self::MAX_LENGTH, 0.0);
        self.shadow_blur = fin(self.shadow_blur, 0.0, Self::MAX_LENGTH, 0.0);
        self.box_padding = fin(self.box_padding, 0.0, Self::MAX_LENGTH, 0.0);
        self.box_radius = fin(self.box_radius, 0.0, Self::MAX_LENGTH, 0.0);
        self.max_width = fin(self.max_width, 0.05, 4.0, 0.9);
        self
    }
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            family: DEFAULT_FONT.into(),
            size: 72.0,
            bold: false,
            italic: false,
            color: [255, 255, 255, 255],
            outline_width: 4.0,
            outline_color: [0, 0, 0, 255],
            shadow_distance: 0.0,
            shadow_blur: 6.0,
            shadow_color: [0, 0, 0, 160],
            box_color: [0, 0, 0, 0],
            box_padding: 16.0,
            box_radius: 12.0,
            align: TextAlign::Center,
            max_width: 0.9,
        }
    }
}

/// The content of a text clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextClip {
    pub text: String,
    #[serde(default)]
    pub style: TextStyle,
    /// The generated-caption set this clip belongs to (0 = an ordinary text
    /// clip): clips of one set are added, restyled and removed together
    /// ([`crate::Project::add_caption_set`]). Not part of the picture.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub caption_set: u64,
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

impl TextClip {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), style: TextStyle::default(), caption_set: 0 }
    }

    /// Stable identity of everything that affects the rasterized picture
    /// (not the clip's position, opacity or fades): the cache key.
    pub fn picture_key(&self) -> u64 {
        let mut h = Fnv64::new();
        // Clips of a caption set look like any other clip with this text and style.
        let picture = TextClip { caption_set: 0, ..self.clone() };
        h.write(ron::to_string(&picture).unwrap_or_default().as_bytes());
        h.finish()
    }
}

impl Default for TextClip {
    fn default() -> Self {
        Self::new("Text")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_key_follows_content_and_style() {
        let a = TextClip::new("hello");
        let mut b = a.clone();
        assert_eq!(a.picture_key(), b.picture_key());
        b.style.color = [255, 0, 0, 255];
        assert_ne!(a.picture_key(), b.picture_key());
        b = a.clone();
        b.text.push('!');
        assert_ne!(a.picture_key(), b.picture_key());
    }

    #[test]
    fn clamping_survives_nonsense() {
        let s = TextStyle { size: f32::NAN, outline_width: -3.0, max_width: 99.0, ..Default::default() }.clamped();
        assert_eq!((s.size, s.outline_width, s.max_width), (72.0, 0.0, 4.0));
    }
}

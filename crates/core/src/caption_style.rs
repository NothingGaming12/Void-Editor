//! Caption styles: a whole look for a set of generated captions as plain data.
//!
//! A [`CaptionStyle`] holds everything that makes one caption look the way it
//! does: the text style (font, size, colours, outline, shadow, box, word
//! highlight), where it sits, and its In and Out animation presets. Applying
//! one to a caption set ([`Project::apply_caption_style`]) restyles every
//! clip of the set in one go and keeps each clip's words and word timings.
//! The six built-in styles are made for a frame size
//! ([`CaptionStyle::builtin`]); a style saved from a caption keeps the
//! frame height it was made for and scales to the frame it is applied to.

use crate::captions::CaptionSetId;
use crate::project::{ClipId, Project, Transform};
use crate::text::{AnimKind, Highlight, Rgba, TextAnim, TextClip, TextLoop, TextStyle};
use serde::{Deserialize, Serialize};

/// The look that fills Karaoke words and (by default) the highlighted word.
const ACCENT: Rgba = [193, 134, 249, 255];
const YELLOW: Rgba = [255, 214, 10, 255];

/// The built-in styles, in gallery order.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Builtin {
    Default,
    Boxed,
    BoldOutline,
    ShortsPop,
    Karaoke,
    Minimal,
}

impl Builtin {
    pub const ALL: [Builtin; 6] = [
        Builtin::Default,
        Builtin::Boxed,
        Builtin::BoldOutline,
        Builtin::ShortsPop,
        Builtin::Karaoke,
        Builtin::Minimal,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Builtin::Default => "Default",
            Builtin::Boxed => "Boxed",
            Builtin::BoldOutline => "Bold outline",
            Builtin::ShortsPop => "Shorts pop",
            Builtin::Karaoke => "Karaoke",
            Builtin::Minimal => "Minimal",
        }
    }
}

/// A complete caption look. Every field has a default, so hand-written style
/// files can leave any out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptionStyle {
    pub name: String,
    /// Lengths in `style` (size, outline, shadow, box) are pixels of a frame
    /// this tall; they scale to the frame the style is applied to.
    pub ref_height: u32,
    pub style: TextStyle,
    /// Vertical position (frame fractions from the centre, +down) and scale.
    pub y: f32,
    pub scale: f32,
    pub anim_in: TextAnim,
    pub anim_out: TextAnim,
    #[serde(skip_serializing_if = "TextLoop::is_none")]
    pub emphasis: TextLoop,
}

impl Default for CaptionStyle {
    fn default() -> Self {
        Self::builtin(Builtin::Default, [1920, 1080])
    }
}

impl CaptionStyle {
    /// Whether the style needs word timings to look right.
    pub fn needs_words(&self) -> bool {
        self.style.highlight != Highlight::Off || self.style.word_reveal
    }

    /// One of the built-in styles, sized for a `canvas` (width, height).
    pub fn builtin(which: Builtin, canvas: [u32; 2]) -> Self {
        let h = canvas[1] as f32;
        let vertical = canvas[1] > canvas[0];
        // Size as a share of the frame height (vertical frames are taller than
        // they are wide, so the share is smaller there).
        let size = |wide: f32, tall: f32| (h * if vertical { tall } else { wide }).round();
        // The base look of generated captions: bold white, black outline.
        let base = TextStyle {
            size: size(0.055, 0.042),
            bold: true,
            color: [255, 255, 255, 255],
            outline_width: if vertical { 7.0 } else { 5.0 },
            outline_color: [0, 0, 0, 255],
            shadow_distance: 3.0,
            shadow_blur: 6.0,
            shadow_color: [0, 0, 0, 140],
            max_width: 0.86,
            ..TextStyle::default()
        };
        let lower = if vertical { 0.2 } else { 0.32 };
        let mut s = CaptionStyle {
            name: which.name().into(),
            ref_height: canvas[1].max(1),
            style: base.clone(),
            y: lower,
            scale: 1.0,
            anim_in: TextAnim::NONE,
            anim_out: TextAnim::NONE,
            emphasis: TextLoop::NONE,
        };
        match which {
            Builtin::Default => {}
            Builtin::Boxed => {
                s.style = TextStyle {
                    outline_width: 0.0,
                    shadow_distance: 0.0,
                    shadow_blur: 0.0,
                    box_color: [0, 0, 0, 190],
                    box_padding: (s.style.size * 0.28).round(),
                    box_radius: (s.style.size * 0.22).round(),
                    ..base
                };
            }
            Builtin::BoldOutline => {
                s.style = TextStyle {
                    size: size(0.065, 0.05),
                    color: YELLOW,
                    outline_width: if vertical { 12.0 } else { 9.0 },
                    shadow_distance: 4.0,
                    shadow_color: [0, 0, 0, 200],
                    ..base
                };
            }
            Builtin::ShortsPop => {
                s.style = TextStyle {
                    size: size(0.09, 0.065),
                    outline_width: if vertical { 12.0 } else { 9.0 },
                    max_width: 0.8,
                    highlight: Highlight::Word,
                    highlight_color: YELLOW,
                    ..base
                };
                s.y = if vertical { 0.05 } else { 0.0 };
                s.anim_in = TextAnim { kind: AnimKind::Pop, seconds: 0.18, ..TextAnim::NONE };
            }
            Builtin::Karaoke => {
                s.style =
                    TextStyle { size: size(0.06, 0.046), highlight: Highlight::Fill, highlight_color: ACCENT, ..base };
                s.anim_in = TextAnim { kind: AnimKind::Fade, seconds: 0.15, ..TextAnim::NONE };
            }
            Builtin::Minimal => {
                s.style = TextStyle {
                    size: size(0.042, 0.034),
                    bold: false,
                    outline_width: 0.0,
                    shadow_distance: 2.0,
                    shadow_blur: 10.0,
                    shadow_color: [0, 0, 0, 200],
                    ..base
                };
                s.anim_in = TextAnim { kind: AnimKind::Fade, seconds: 0.2, ..TextAnim::NONE };
                s.anim_out = TextAnim { kind: AnimKind::Fade, seconds: 0.2, ..TextAnim::NONE };
            }
        }
        s
    }

    /// All built-in styles for a frame.
    pub fn builtins(canvas: [u32; 2]) -> Vec<CaptionStyle> {
        Builtin::ALL.iter().map(|b| Self::builtin(*b, canvas)).collect()
    }

    /// Take the look of a caption (or any text clip) on a frame of `canvas_height`.
    pub fn from_clip(name: &str, text: &TextClip, transform: Transform, canvas_height: u32) -> Self {
        Self {
            name: name.into(),
            ref_height: canvas_height.max(1),
            style: text.style.clone(),
            y: transform.y,
            scale: transform.scale,
            anim_in: text.anim_in,
            anim_out: text.anim_out,
            emphasis: text.emphasis,
        }
    }

    /// The text style with its lengths scaled to a frame of `canvas_height`.
    pub fn style_for(&self, canvas_height: u32) -> TextStyle {
        let f = canvas_height.max(1) as f32 / self.ref_height.max(1) as f32;
        let s = &self.style;
        TextStyle {
            size: s.size * f,
            outline_width: s.outline_width * f,
            shadow_distance: s.shadow_distance * f,
            shadow_blur: s.shadow_blur * f,
            box_padding: s.box_padding * f,
            box_radius: s.box_radius * f,
            ..s.clone()
        }
    }

    /// Where captions of this style sit, on top of `base` (which keeps its
    /// horizontal offset and opacity).
    pub fn transform(&self, base: Transform) -> Transform {
        Transform { y: self.y, scale: self.scale, ..base }.clamped()
    }
}

impl Project {
    /// Whether any caption of the set has word timings.
    pub fn caption_set_has_words(&self, set: CaptionSetId) -> bool {
        self.caption_set_clips(set)
            .iter()
            .any(|id| self.clip(*id).and_then(|(_, c)| c.text.as_ref()).is_some_and(TextClip::has_word_timing))
    }

    /// Give every caption of `set` the look of `style`, keeping each one's
    /// words and word timings. Returns whether anything changed.
    pub fn apply_caption_style(&mut self, set: CaptionSetId, style: &CaptionStyle) -> bool {
        let text_style = style.style_for(self.height).clamped();
        let anims = (style.anim_in.clamped(), style.anim_out.clamped(), style.emphasis.clamped());
        let ids: Vec<ClipId> = self.caption_set_clips(set);
        let mut changed = false;
        for id in ids {
            let Some(c) = self.clip_mut(id) else { continue };
            let transform = style.transform(c.transform);
            let Some(t) = c.text.as_mut() else { continue };
            let same = t.style == text_style && (t.anim_in, t.anim_out, t.emphasis) == anims;
            changed |= !same || c.transform != transform;
            t.style = text_style.clone();
            (t.anim_in, t.anim_out, t.emphasis) = anims;
            c.transform = transform;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_ins_follow_the_frame_and_name_themselves() {
        let wide = CaptionStyle::builtins([1920, 1080]);
        let tall = CaptionStyle::builtins([1080, 1920]);
        assert_eq!(wide.len(), 6);
        assert_eq!(wide[0].style.size, 59.0);
        assert_eq!(tall[0].style.size, 81.0);
        assert!(wide.iter().zip(Builtin::ALL).all(|(s, b)| s.name == b.name()));
        // Only the word styles need timings.
        let need: Vec<_> = wide.iter().filter(|s| s.needs_words()).map(|s| s.name.as_str()).collect();
        assert_eq!(need, ["Shorts pop", "Karaoke"]);
        assert!(tall[3].style.size > tall[0].style.size && tall[3].y < tall[0].y, "big and near the middle");
    }

    #[test]
    fn a_saved_style_scales_to_the_frame_it_is_applied_to() {
        let s = CaptionStyle::builtin(Builtin::Boxed, [1920, 1080]);
        let big = s.style_for(2160);
        assert_eq!(big.size, s.style.size * 2.0);
        assert_eq!(big.box_padding, s.style.box_padding * 2.0);
        assert_eq!(big.color, s.style.color, "colours do not scale");
    }

    #[test]
    fn styles_are_plain_data() {
        let s = CaptionStyle::builtin(Builtin::Karaoke, [1920, 1080]);
        let text = ron::to_string(&s).unwrap();
        assert_eq!(ron::from_str::<CaptionStyle>(&text).unwrap(), s);
        // A hand-written file can leave fields out.
        let partial: CaptionStyle = ron::from_str("(name: \"Mine\", y: 0.1)").unwrap();
        assert_eq!((partial.name.as_str(), partial.y), ("Mine", 0.1));
        assert_eq!(partial.style, CaptionStyle::default().style, "missing fields take the default style");
    }
}

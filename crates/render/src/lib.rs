//! Void Editor GPU rendering.
//!
//! Decoded frames (YUV or RGBA) are converted to RGB on the GPU and composited
//! in layers ([`Compositor`]) into an offscreen texture that the UI displays
//! and export reads back. Preview and export share this code (WYSIWYG).

mod blur;
mod color;
mod compositor;
mod fx;
mod glass;
mod gloss;
mod headless;
mod nv12;
mod pair;
mod shake;
mod shapes;
mod video;

pub use blur::{BlurPass, BlurRenderer, LayerFill, fill_sigma, glow_sigma};
pub use color::ColorSpaceExt;
pub use compositor::{Compositor, Layer};
pub use fx::FxRenderer;
pub use glass::{Behind, Glass, GlassRenderer, support as glass_support};
pub use gloss::{Gloss, GlossRenderer};
#[cfg(windows)]
pub use headless::windows_backends;
pub use headless::{displayed_rgb, headless_device};
pub use nv12::Nv12Converter;
use pair::PairRenderer;
pub use pair::{PairFx, PairKind};
pub use shake::ShakeRenderer;
pub use shapes::ShapeRenderer;
pub use video::{
    FULL_FRAME, Grade, Mix, VideoRenderer, WIPE_FEATHER_PX, YuvImage, crop_bounds, fill_rect, fit_rect, layer_fill,
    layer_rect, native_layer_rect, native_rect, placed_rect, source_rect, transition_mix, transition_mix_of,
    vignette_factor, zoom_window,
};
pub use void_core::{ChromaLocation, ColorMatrix, ColorSpace, PixelLayout};

/// Format of the offscreen output texture.
///
/// **Not sRGB.** Video is display-referred: the YUV→RGB matrix yields
/// gamma-encoded R'G'B', which must reach the screen untouched. egui-wgpu
/// treats texture samples as gamma-encoded and expects `Rgba8Unorm`; an `*Srgb`
/// view would linearise on sample and the picture would be far too dark.
pub const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

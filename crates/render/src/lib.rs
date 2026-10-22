//! Void Editor GPU rendering.
//!
//! Phase 1 scope: upload decoded YUV frames and convert them to RGB into an
//! offscreen texture that the UI displays. The multi-layer compositor (shared by
//! preview and export) grows out of this in later phases.

mod color;
mod headless;
mod nv12;
mod video;

pub use color::ColorSpaceExt;
pub use headless::{displayed_rgb, headless_device};
pub use nv12::Nv12Converter;
pub use video::{FULL_FRAME, VideoRenderer, YuvImage, fit_rect, source_rect};
pub use void_core::{ChromaLocation, ColorMatrix, ColorSpace, PixelLayout};

/// Format of the offscreen output texture.
///
/// **Not sRGB.** Video is display-referred: the YUV→RGB matrix yields
/// gamma-encoded R'G'B', which must reach the screen untouched. egui-wgpu
/// treats texture samples as gamma-encoded and expects `Rgba8Unorm`; an `*Srgb`
/// view would linearise on sample and the picture would be far too dark.
pub const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

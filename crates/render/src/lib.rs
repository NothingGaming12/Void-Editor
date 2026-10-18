//! Void Editor GPU rendering.
//!
//! Phase 1 scope: upload decoded YUV frames and convert them to RGB into an
//! offscreen texture that the UI displays. The multi-layer compositor (shared by
//! preview and export) grows out of this in later phases.

mod color;
mod video;

pub use color::{ColorMatrix, ColorSpace};
pub use video::{PixelLayout, VideoRenderer, YuvImage};

/// Format of the offscreen output texture. sRGB so egui samples it exactly like
/// its own textures.
pub const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

//! Plain descriptions of decoded video pixels, shared by the media and render
//! layers so neither needs to know about the other.

/// Memory layout of an 8-bit frame.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PixelLayout {
    /// Y plane + interleaved UV plane (VAAPI download), 4:2:0.
    Nv12,
    /// Separate Y, U, V planes (software decoders), 4:2:0.
    Yuv420p,
    /// One plane of gamma-encoded R'G'B' with **premultiplied** alpha
    /// (converted at decode, so GPU filtering of edges is correct): images
    /// (PNG, WebP, GIF) and any source with an alpha channel.
    Rgba,
}

/// Which YUV ↔ RGB matrix the source uses.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ColorMatrix {
    Bt601,
    #[default]
    Bt709,
    Bt2020,
}

/// Where 4:2:0 chroma samples sit relative to luma.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ChromaLocation {
    /// Horizontally co-sited with the left luma sample (H.264/HEVC default; OBS).
    #[default]
    Left,
    /// Centred between luma samples (JPEG/MPEG-1).
    Center,
    /// Co-sited with the top-left luma sample.
    TopLeft,
}

/// How to interpret a YUV source's sample values.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct ColorSpace {
    pub matrix: ColorMatrix,
    /// Full (0–255, "PC") vs limited (16–235, "TV") range. OBS defaults to limited.
    pub full_range: bool,
    pub chroma: ChromaLocation,
}

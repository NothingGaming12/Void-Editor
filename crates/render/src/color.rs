//! YUV → RGB conversion matrices.

/// Which YUV matrix the source was encoded with.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ColorMatrix {
    Bt601,
    #[default]
    Bt709,
    Bt2020,
}

/// Matrix + range of a YUV source.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct ColorSpace {
    pub matrix: ColorMatrix,
    /// Full (0–255, "PC") vs limited (16–235, "TV") range. OBS defaults to limited.
    pub full_range: bool,
}

impl ColorSpace {
    /// Rows of a 3×4 affine matrix mapping `(y, u, v, 1)` in normalised texture
    /// values to non-linear R'G'B'. Padded to `vec4` rows for WGSL uniform layout.
    pub fn yuv_to_rgb_rows(self) -> [[f32; 4]; 3] {
        let (kr, kb) = match self.matrix {
            ColorMatrix::Bt601 => (0.299, 0.114),
            ColorMatrix::Bt709 => (0.2126, 0.0722),
            ColorMatrix::Bt2020 => (0.2627, 0.0593),
        };
        let kg = 1.0 - kr - kb;
        // Normalise range: y' = (y - yo) * ys, c' = (c - 0.5) * cs  (8-bit codes).
        let (yo, ys, cs) = if self.full_range {
            (0.0, 1.0, 1.0)
        } else {
            (16.0 / 255.0, 255.0 / 219.0, 255.0 / 224.0)
        };
        let co = 128.0 / 255.0;
        // R = y' + rv*v'; G = y' + gu*u' + gv*v'; B = y' + bu*u'
        let rv = 2.0 * (1.0 - kr);
        let gu = -2.0 * kb * (1.0 - kb) / kg;
        let gv = -2.0 * kr * (1.0 - kr) / kg;
        let bu = 2.0 * (1.0 - kb);
        let row = |u: f32, v: f32| {
            let (u, v) = (u * cs, v * cs);
            [ys, u, v, -yo * ys - co * (u + v)]
        };
        [row(0.0, rv), row(gu, gv), row(bu, 0.0)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(rows: [[f32; 4]; 3], y: f32, u: f32, v: f32) -> [f32; 3] {
        rows.map(|r| r[0] * y + r[1] * u + r[2] * v + r[3])
    }

    #[test]
    fn limited_range_black_and_white() {
        let rows = ColorSpace::default().yuv_to_rgb_rows();
        let n = |x: f32| x / 255.0;
        for (c, want) in [(16.0, 0.0), (235.0, 1.0)] {
            for ch in apply(rows, n(c), n(128.0), n(128.0)) {
                assert!((ch - want).abs() < 1e-4, "{ch} != {want}");
            }
        }
    }

    #[test]
    fn full_range_grey() {
        let cs = ColorSpace { matrix: ColorMatrix::Bt601, full_range: true };
        for ch in apply(cs.yuv_to_rgb_rows(), 0.5, 128.0 / 255.0, 128.0 / 255.0) {
            assert!((ch - 0.5).abs() < 1e-4);
        }
    }
}

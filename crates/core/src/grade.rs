//! Per-clip colour correction: eight sliders and an optional 3D LUT.
//!
//! No keyframes: a [`ColorGrade`] is a property of a video or image clip,
//! evaluated by the layer shader of the shared compositor, so preview and
//! export match. [`ColorGrade::apply`] is the CPU mirror of the shader's
//! maths (used by tests); the LUT is sampled on the GPU only.
//!
//! Order of operations (input is gamma-encoded BT.709 R'G'B', as decoded):
//! 1. linearise (pure power 2.4, the BT.1886 display curve);
//! 2. in linear light: white balance (temperature, tint; luminance kept),
//!    exposure (stops), then shadows and highlights (a gain of up to
//!    ±1.5 stops weighted by the pixel's luma, hue kept);
//! 3. re-encode, then in gamma space: contrast about mid grey, brightness (an
//!    offset), gamma (mid tones, black and white stay), saturation and
//!    vibrance (vibrance lifts the least saturated colours most), hue (a turn
//!    of the BT.709 colour-difference plane, luma kept) and black and white;
//! 4. clamp to 0…1 (once, after every stage, so highlights desaturate
//!    smoothly instead of clipping channel by channel), then the LUT, mixed
//!    in by its intensity.
//!
//! A neutral grade (every slider 0, no LUT) is stored as `None` and the
//! shader skips all of it, so ungraded clips render byte-identically.

use crate::file::Fingerprint;
use crate::project::{Clip, ClipId, Project, TrackKind};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Ids come from the project's id counter.
pub type LutId = u64;

/// Exposure range in stops.
pub const MAX_EXPOSURE: f32 = 4.0;
/// Display exponent used to move between gamma-encoded and linear values.
pub const GAMMA: f32 = 2.4;
/// BT.709 luma weights.
pub const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// A LUT applied to a clip.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LutUse {
    pub id: LutId,
    /// 0 (no effect) … 1 (the LUT's full look).
    #[serde(default = "one")]
    pub intensity: f32,
}

fn one() -> f32 {
    1.0
}

/// One clip's colour correction. All fields default to 0 = no change.
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorGrade {
    /// Brightness in stops (−4 … 4), applied in linear light.
    pub exposure: f32,
    /// −1 … 1: the picture's contrast about mid grey.
    pub contrast: f32,
    /// −1 (grey) … 1 (twice as colourful).
    pub saturation: f32,
    /// −1 … 1: like saturation, weighted towards dull colours.
    pub vibrance: f32,
    /// −1 (cool, blue) … 1 (warm, orange).
    pub temperature: f32,
    /// −1 (green) … 1 (magenta).
    pub tint: f32,
    /// −1 … 1: darkens or brightens the bright parts.
    pub highlights: f32,
    /// −1 … 1: darkens or brightens the dark parts.
    pub shadows: f32,
    /// −1 … 1: adds up to half the range to every channel.
    #[serde(skip_serializing_if = "is_zero")]
    pub brightness: f32,
    /// −1 … 1: darkens or brightens the mid tones (exponent `2^-gamma`).
    #[serde(skip_serializing_if = "is_zero")]
    pub gamma: f32,
    /// −180 … 180: turns every colour round the colour wheel, degrees.
    #[serde(skip_serializing_if = "is_zero")]
    pub hue: f32,
    /// Black and white (each pixel's luma).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mono: bool,
    /// Kept but not applied.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lut: Option<LutUse>,
}

/// Hue range in degrees.
pub const MAX_HUE: f32 = 180.0;

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

fn unit(x: f32) -> f32 {
    if x.is_finite() { x.clamp(-1.0, 1.0) } else { 0.0 }
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl ColorGrade {
    /// Every slider at 0 and no (audible) LUT.
    pub fn is_neutral(&self) -> bool {
        self.sliders_neutral() && !self.has_lut()
    }

    /// Whether brightness, gamma, hue or black and white change anything (the
    /// second stage of the shader's grade).
    pub fn has_tone(&self) -> bool {
        self.brightness != 0.0 || self.gamma != 0.0 || self.hue != 0.0 || self.mono
    }

    /// Every slider at 0 (the LUT aside).
    pub fn sliders_neutral(&self) -> bool {
        !self.has_tone() && self.basic_neutral()
    }

    fn basic_neutral(&self) -> bool {
        [
            self.exposure,
            self.contrast,
            self.saturation,
            self.vibrance,
            self.temperature,
            self.tint,
            self.highlights,
            self.shadows,
        ]
        .iter()
        .all(|v| *v == 0.0)
    }

    /// A LUT that changes something.
    pub fn has_lut(&self) -> bool {
        self.lut.is_some_and(|l| l.intensity > 0.0)
    }

    /// Clamp every parameter (hand-edited files, drags).
    pub fn clamped(self) -> ColorGrade {
        ColorGrade {
            exposure: if self.exposure.is_finite() { self.exposure.clamp(-MAX_EXPOSURE, MAX_EXPOSURE) } else { 0.0 },
            contrast: unit(self.contrast),
            saturation: unit(self.saturation),
            vibrance: unit(self.vibrance),
            temperature: unit(self.temperature),
            tint: unit(self.tint),
            highlights: unit(self.highlights),
            shadows: unit(self.shadows),
            brightness: unit(self.brightness),
            gamma: unit(self.gamma),
            hue: if self.hue.is_finite() { self.hue.clamp(-MAX_HUE, MAX_HUE) } else { 0.0 },
            mono: self.mono,
            off: self.off,
            lut: self.lut.map(|l| LutUse {
                id: l.id,
                intensity: if l.intensity.is_finite() { l.intensity.clamp(0.0, 1.0) } else { 1.0 },
            }),
        }
    }

    /// The grade to store: `None` when it changes nothing.
    pub fn stored(self) -> Option<ColorGrade> {
        let g = self.clamped();
        (!g.is_neutral()).then_some(g)
    }

    /// The sliders applied to a gamma-encoded colour (0…1 per channel);
    /// the CPU twin of the shader's `graded` before its LUT step.
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let mut lin = rgb.map(|c| c.max(0.0).powf(GAMMA));
        // White balance, normalised so the luminance of white is kept.
        let (t, n) = (self.temperature, self.tint);
        let gains = [1.0 + 0.3 * t + 0.1 * n, 1.0 - 0.2 * n, 1.0 - 0.3 * t + 0.1 * n];
        let norm = gains[0] * LUMA[0] + gains[1] * LUMA[1] + gains[2] * LUMA[2];
        let ev = self.exposure.exp2();
        for i in 0..3 {
            lin[i] *= gains[i] / norm * ev;
        }
        // Shadows and highlights: a gain weighted by perceptual luma.
        let luma = lin[0] * LUMA[0] + lin[1] * LUMA[1] + lin[2] * LUMA[2];
        let p = luma.max(0.0).powf(1.0 / GAMMA);
        let stops = 1.5 * (self.shadows * (1.0 - smoothstep(0.0, 0.5, p)) + self.highlights * smoothstep(0.5, 1.0, p));
        let g = stops.exp2();
        let mut c = lin.map(|v| (v * g).max(0.0).powf(1.0 / GAMMA));
        // Contrast about mid grey.
        let k = 1.0 + self.contrast;
        c = c.map(|v| 0.5 + (v - 0.5) * k);
        if self.has_tone() {
            let e = (-self.gamma).exp2();
            c = c.map(|v| (v + 0.5 * self.brightness).max(0.0).powf(e));
        }
        // Saturation and vibrance about the pixel's luma.
        let l = c[0] * LUMA[0] + c[1] * LUMA[1] + c[2] * LUMA[2];
        let spread = (c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])).clamp(0.0, 1.0);
        let s = (1.0 + self.saturation) * (1.0 + self.vibrance * (1.0 - spread));
        c = c.map(|v| l + (v - l) * s);
        if self.has_tone() {
            let l = c[0] * LUMA[0] + c[1] * LUMA[1] + c[2] * LUMA[2];
            let (cb, cr) = ((c[2] - l) / 1.8556, (c[0] - l) / 1.5748);
            let (sin, cos) = self.hue.to_radians().sin_cos();
            let (cb, cr) = (cb * cos - cr * sin, cb * sin + cr * cos);
            let (r, b) = (l + 1.5748 * cr, l + 1.8556 * cb);
            c = [r, (l - LUMA[0] * r - LUMA[2] * b) / LUMA[1], b];
            if self.mono {
                c = [l; 3];
            }
        }
        c.map(|v| v.clamp(0.0, 1.0))
    }
}

/// A 3D LUT file the project refers to (copied into the project's media
/// folder on import, or referenced where it is). It is found again like
/// media: next to the project first, then at its absolute path, accepted
/// only when the content matches.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LutEntry {
    pub id: LutId,
    /// Shown in the picker (the file's stem).
    pub name: String,
    /// Absolute path when saved or last found.
    pub path: PathBuf,
    /// Relative to the project file's folder when it could be expressed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<Fingerprint>,
}

impl Project {
    /// A LUT entry by id.
    pub fn lut(&self, id: LutId) -> Option<&LutEntry> {
        self.luts.iter().find(|l| l.id == id)
    }

    /// Add a LUT file to the project (reusing an entry with the same content
    /// or path); returns its id.
    pub fn add_lut(&mut self, name: &str, path: PathBuf, fingerprint: Option<Fingerprint>) -> LutId {
        let same = |l: &LutEntry| {
            l.path == path || matches!((l.fingerprint, fingerprint), (Some(a), Some(b)) if a.same_content(&b))
        };
        if let Some(l) = self.luts.iter().find(|l| same(l)) {
            return l.id;
        }
        let id = self.next_id();
        self.luts.push(LutEntry { id, name: name.to_string(), path, relative: None, fingerprint });
        id
    }

    /// Set (or with `None` remove) the colour grade of video and image
    /// clips. Text clips and audio are skipped. A grade that changes
    /// nothing is stored as none. Returns whether anything changed.
    pub fn set_color(&mut self, ids: &[ClipId], grade: Option<ColorGrade>) -> bool {
        let grade = grade.and_then(ColorGrade::stored);
        self.map_video_clips(ids, |c| std::mem::replace(&mut c.color, grade) != grade)
    }

    /// Set one clip's grade from a closure over each selected clip's current
    /// grade (used to edit one slider while others keep their own values).
    pub fn update_color(&mut self, ids: &[ClipId], f: impl Fn(ColorGrade) -> ColorGrade) -> bool {
        self.map_video_clips(ids, |c| {
            let new = f(c.color.unwrap_or_default()).stored();
            std::mem::replace(&mut c.color, new) != new
        })
    }

    fn map_video_clips(&mut self, ids: &[ClipId], mut f: impl FnMut(&mut Clip) -> bool) -> bool {
        let mut changed = false;
        for t in self.tracks.iter_mut().filter(|t| t.kind == TrackKind::Video) {
            for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id) && !c.is_synthetic()) {
                changed |= f(c);
            }
        }
        changed
    }

    /// Find each LUT file again after a load: next to the project (relative
    /// path) first, then the absolute path, accepting a file only if its
    /// content matches the stored fingerprint. Updates paths that moved and
    /// returns whether anything changed; LUTs that can't be found stay as
    /// they are (see [`Project::offline_luts`]).
    pub fn resolve_luts(&mut self, project_path: Option<&std::path::Path>) -> bool {
        let dir = project_path.and_then(|p| p.parent());
        let mut changed = false;
        for l in &mut self.luts {
            let mut candidates = vec![];
            if let (Some(dir), Some(rel)) = (dir, &l.relative) {
                candidates.push(crate::file::normalize(&dir.join(rel)));
            }
            if !candidates.contains(&l.path) {
                candidates.push(l.path.clone());
            }
            for c in candidates.into_iter().filter(|c| c.is_file()) {
                let have = Fingerprint::of(&c).ok();
                let ok = match (l.fingerprint, have) {
                    (Some(want), Some(h)) => want.same_content(&h),
                    _ => true,
                };
                if ok {
                    if c != l.path {
                        // Another spelling of the same file (a relative path
                        // made absolute) is kept but is not a change.
                        changed |= !crate::file::same_file(&c, &l.path);
                        l.path = c;
                    }
                    break;
                }
            }
        }
        changed
    }

    /// LUTs whose file isn't there (or no longer has the recorded content).
    pub fn offline_luts(&self) -> Vec<LutId> {
        self.luts
            .iter()
            .filter(|l| match (l.path.is_file(), l.fingerprint) {
                (false, _) => true,
                (true, Some(want)) => Fingerprint::of(&l.path).map_or(true, |h| !want.same_content(&h)),
                (true, None) => false,
            })
            .map(|l| l.id)
            .collect()
    }

    /// Drop LUT references to entries the project doesn't have and clamp
    /// every grade (called by `repair`).
    pub(crate) fn repair_grades(&mut self) {
        let known: Vec<LutId> = self.luts.iter().map(|l| l.id).collect();
        for t in &mut self.tracks {
            for c in &mut t.clips {
                c.color = c.color.and_then(|g| {
                    let mut g = g.clamped();
                    if g.lut.is_some_and(|l| !known.contains(&l.id)) {
                        g.lut = None;
                    }
                    (!g.is_neutral()).then_some(g)
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3], eps: f32) {
        for i in 0..3 {
            assert!((a[i] - b[i]).abs() <= eps, "{a:?} vs {b:?}");
        }
    }

    #[test]
    fn neutral_is_identity_and_stores_as_none() {
        let g = ColorGrade::default();
        assert!(g.is_neutral() && g.stored().is_none());
        for c in [[0.0, 0.0, 0.0], [0.2, 0.5, 0.9], [1.0, 1.0, 1.0], [0.8, 0.1, 0.4]] {
            close(g.apply(c), c, 1e-5);
        }
        let zero_lut = ColorGrade { lut: Some(LutUse { id: 3, intensity: 0.0 }), ..Default::default() };
        assert!(zero_lut.is_neutral());
    }

    #[test]
    fn sliders_move_the_picture_the_right_way() {
        let mid = [0.4, 0.4, 0.4];
        let up = ColorGrade { exposure: 1.0, ..Default::default() }.apply(mid);
        let down = ColorGrade { exposure: -1.0, ..Default::default() }.apply(mid);
        assert!(up[0] > mid[0] && down[0] < mid[0]);
        // One stop is a doubling in linear light.
        close(up.map(|v| v.powf(GAMMA)), mid.map(|v| (v.powf(GAMMA) * 2.0).min(1.0)), 1e-4);
        // Contrast pushes values away from the pivot.
        let hi = ColorGrade { contrast: 0.5, ..Default::default() };
        assert!(hi.apply([0.7; 3])[0] > 0.7 && hi.apply([0.3; 3])[0] < 0.3);
        close(hi.apply([0.5; 3]), [0.5; 3], 1e-5);
        // Saturation -1 is grey at the pixel's luma; grey stays grey.
        let grey = ColorGrade { saturation: -1.0, ..Default::default() }.apply([0.9, 0.2, 0.2]);
        assert!((grey[0] - grey[1]).abs() < 1e-5 && (grey[1] - grey[2]).abs() < 1e-5);
        close(ColorGrade { saturation: 1.0, vibrance: 1.0, ..Default::default() }.apply([0.5; 3]), [0.5; 3], 1e-5);
        // Warm = redder and less blue; magenta tint = less green.
        let w = ColorGrade { temperature: 1.0, ..Default::default() }.apply([0.5; 3]);
        assert!(w[0] > 0.5 && w[2] < 0.5);
        let m = ColorGrade { tint: 1.0, ..Default::default() }.apply([0.5; 3]);
        assert!(m[1] < 0.5 && m[0] > 0.5);
    }

    #[test]
    fn tone_controls_do_what_they_say() {
        let g = |f: fn(&mut ColorGrade)| {
            let mut g = ColorGrade::default();
            f(&mut g);
            assert!(g.has_tone() && !g.is_neutral() && g.stored() == Some(g));
            g
        };
        close(g(|g| g.brightness = 0.2).apply([0.4; 3]), [0.5; 3], 1e-4);
        let mid = g(|g| g.gamma = 1.0);
        assert!(mid.apply([0.25; 3])[0] > 0.45);
        close(mid.apply([0.0; 3]), [0.0; 3], 1e-5);
        close(mid.apply([1.0; 3]), [1.0; 3], 1e-4);
        // Hue: grey stays, luma stays, a full half turn swaps red for cyan.
        let turn = g(|g| g.hue = 180.0);
        close(turn.apply([0.5; 3]), [0.5; 3], 1e-4);
        let c = turn.apply([0.6, 0.4, 0.4]);
        assert!(c[0] < c[1] && c[0] < c[2], "{c:?}");
        let l = |c: [f32; 3]| c[0] * LUMA[0] + c[1] * LUMA[1] + c[2] * LUMA[2];
        assert!((l(c) - l([0.6, 0.4, 0.4])).abs() < 1e-3);
        close(g(|g| g.mono = true).apply([0.9, 0.2, 0.2]), [l([0.9, 0.2, 0.2]); 3], 1e-4);
        let wild = ColorGrade { hue: 999.0, gamma: f32::NAN, brightness: -5.0, ..Default::default() }.clamped();
        assert_eq!((wild.hue, wild.gamma, wild.brightness), (180.0, 0.0, -1.0));
    }

    #[test]
    fn white_balance_keeps_luminance() {
        let g = ColorGrade { temperature: 0.8, tint: -0.4, ..Default::default() };
        let c = g.apply([0.5; 3]);
        let lin = c.map(|v| v.powf(GAMMA));
        let l = lin[0] * LUMA[0] + lin[1] * LUMA[1] + lin[2] * LUMA[2];
        assert!((l - 0.5f32.powf(GAMMA)).abs() < 2e-3, "{l}");
    }

    #[test]
    fn shadows_and_highlights_act_on_their_own_end() {
        let lift = ColorGrade { shadows: 1.0, ..Default::default() };
        assert!(lift.apply([0.15; 3])[0] > 0.2);
        assert!((lift.apply([0.9; 3])[0] - 0.9).abs() < 1e-4, "highlights untouched");
        let recover = ColorGrade { highlights: -1.0, ..Default::default() };
        assert!(recover.apply([0.9; 3])[0] < 0.85);
        assert!((recover.apply([0.1; 3])[0] - 0.1).abs() < 1e-4, "shadows untouched");
    }

    #[test]
    fn output_is_always_in_range() {
        let wild = ColorGrade {
            exposure: 4.0,
            contrast: 1.0,
            saturation: 1.0,
            vibrance: 1.0,
            temperature: 1.0,
            tint: 1.0,
            highlights: 1.0,
            shadows: 1.0,
            lut: None,
            brightness: 1.0,
            gamma: 1.0,
            hue: 180.0,
            ..Default::default()
        };
        for c in [[0.0; 3], [1.0; 3], [1.0, 0.0, 0.0], [0.3, 0.9, 0.1]] {
            for v in wild.apply(c).iter().chain(ColorGrade { exposure: -4.0, ..wild }.apply(c).iter()) {
                assert!((0.0..=1.0).contains(v) && v.is_finite());
            }
        }
    }

    #[test]
    fn clamping_and_storing() {
        let g = ColorGrade { exposure: 99.0, contrast: f32::NAN, saturation: -7.0, ..Default::default() }.clamped();
        assert_eq!((g.exposure, g.contrast, g.saturation), (MAX_EXPOSURE, 0.0, -1.0));
        assert!(ColorGrade { exposure: 0.5, ..Default::default() }.stored().is_some());
    }
}

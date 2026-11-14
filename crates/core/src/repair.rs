//! Making a loaded project safe.
//!
//! A `.void` file can be hand-edited, truncated by a bad sync or written by a
//! future bug. [`Project::repair`] runs after every load and turns whatever
//! parsed into a project the rest of the editor can use without panicking.
//! It returns a human-readable note for each thing it had to change, which the
//! app shows after opening.
//!
//! Decisions (and why):
//! - **Frame rate** (project or source) that is zero, negative or absurd
//!   (outside 1..=1000 fps): the project falls back to 60 fps, a source to the
//!   project's rate. The content is still usable, so refusing the whole file
//!   would only lock the user out of it.
//! - **Size** (project): 0 means "unknown" and becomes 1920x1080 per field; any
//!   other value is clamped to [`MIN_DIM`]..=[`MAX_DIM`] and rounded down to
//!   even (NV12 and the encoders need even sizes). Source sizes only need to be
//!   non-zero and at most 16384; 0 becomes the project size.
//! - **Times** are clamped to ±[`Time::MAX`] (1000 hours) so that sums of a few
//!   of them can never overflow; clips whose duration is not positive are
//!   dropped, since they could never be seen or heard.
//! - **Duplicate ids** are renumbered from the id counter, first use wins:
//!   sources, then tracks, clips, transitions, zoom/blur/shake blocks, markers,
//!   ramps and LUTs. References (`Clip::source`, `Clip::ramp`, a clip's LUT) keep
//!   pointing at the first holder of the id. Ids of 0 and ids that do not fit
//!   32 bits count as invalid and are renumbered too.
//! - **Floats**: NaN and infinity are replaced by the field's neutral value.

use crate::{Clip, Project, Rational, Time};
use std::collections::HashSet;

/// The frame rate a project with an unusable one falls back to.
pub const DEFAULT_FPS: Rational = Rational::new(60, 1);
/// Smallest and largest project width/height.
pub const MIN_DIM: u32 = 16;
pub const MAX_DIM: u32 = 8192;
/// Largest source picture side the editor accepts from a file.
const MAX_SOURCE_DIM: u32 = 16384;
/// Ids must stay below this (sources and tracks are `u32`).
const ID_LIMIT: u64 = 1 << 32;

/// `x`, or `default` when it is NaN or infinite. Every `clamped()` goes through
/// this (or an `is_finite` check): `NaN.clamp(a, b)` is NaN.
pub fn finite_or(x: f32, default: f32) -> f32 {
    if x.is_finite() { x } else { default }
}

/// A project width/height made valid: 0 becomes `default`, anything else is
/// clamped to [`MIN_DIM`]..=[`MAX_DIM`] and rounded down to even.
pub fn sane_dim(v: u32, default: u32) -> u32 {
    if v == 0 { default } else { v.clamp(MIN_DIM, MAX_DIM) & !1 }
}

impl Project {
    /// Make a loaded project consistent and safe (see the module docs): sane
    /// frame rate and size, times in range, unique ids, clips sorted per track,
    /// speeds and effect parameters in range, and the id counter past every id.
    /// Returns a note per repair (empty for a healthy file).
    pub fn repair(&mut self) -> Vec<String> {
        let mut notes = vec![];
        self.repair_header(&mut notes);
        self.repair_sources(&mut notes);
        self.repair_times(&mut notes);
        self.repair_ids(&mut notes);
        for t in &mut self.tracks {
            t.volume_db = finite_or(t.volume_db, 0.0);
            t.clips.sort_by_key(|c| c.start);
            for c in &mut t.clips {
                c.gain_db = finite_or(c.gain_db, 0.0);
                c.speed = c.speed.checked();
                c.transform = c.transform.clamped();
                c.chroma_key = c.chroma_key.map(crate::ChromaKey::clamped);
                c.vignette = c.vignette.map(crate::Vignette::clamped);
                c.glow = c.glow.map(crate::Glow::clamped);
                c.blur_fill = c.blur_fill.map(crate::BlurFill::clamped);
                c.crop = c.crop.clamped();
                if let Some(t) = &mut c.text {
                    t.style = std::mem::take(&mut t.style).clamped();
                }
                if let Some(s) = c.shape.take() {
                    c.shape = Some(s.clamped());
                }
            }
        }
        for r in &mut self.ramps {
            r.params = r.params.clamped();
            r.base = r.base.checked();
        }
        self.repair_grades();
        self.fit_markers();
        self.fit_zooms();
        self.fit_blurs();
        self.fit_shakes();
        self.fit_transitions();
        notes
    }

    fn repair_header(&mut self, notes: &mut Vec<String>) {
        if !self.frame_rate.is_sane_fps() {
            notes.push(format!("The project frame rate ({}) is not valid; using 60 fps.", self.frame_rate));
            self.frame_rate = DEFAULT_FPS;
        }
        let (w, h) = (sane_dim(self.width, 1920), sane_dim(self.height, 1080));
        if (w, h) != (self.width, self.height) {
            notes.push(format!(
                "The project size ({}x{}) is outside {MIN_DIM}..{MAX_DIM} or odd; using {w}x{h}.",
                self.width, self.height
            ));
            (self.width, self.height) = (w, h);
        }
    }

    fn repair_sources(&mut self, notes: &mut Vec<String>) {
        let (rate, size) = (self.frame_rate, (self.width, self.height));
        for s in &mut self.sources {
            s.duration = s.duration.bounded().max(Time::ZERO);
            if let Some(v) = &mut s.video {
                if !v.frame_rate.is_sane_fps() {
                    notes.push(format!(
                        "{}: its frame rate ({}) is not valid; using the project's.",
                        s.name, v.frame_rate
                    ));
                    v.frame_rate = rate;
                }
                if v.width == 0 || v.height == 0 {
                    notes.push(format!("{}: its picture size is 0; using the project's.", s.name));
                    (v.width, v.height) = size;
                }
                v.width = v.width.min(MAX_SOURCE_DIM);
                v.height = v.height.min(MAX_SOURCE_DIM);
            }
            for a in &mut s.audio {
                if a.channels == 0 || a.channels > 64 {
                    a.channels = 2;
                }
                if a.sample_rate == 0 {
                    a.sample_rate = 48_000;
                }
            }
        }
    }

    fn repair_times(&mut self, notes: &mut Vec<String>) {
        self.in_point = self.in_point.map(Time::bounded);
        self.out_point = self.out_point.map(Time::bounded);
        let (mut dropped, mut clamped) = (0, 0);
        for t in &mut self.tracks {
            let before = t.clips.len();
            t.clips.retain_mut(|c| {
                let old = (c.start, c.source_in, c.duration);
                bound_clip(c);
                clamped += ((c.start, c.source_in, c.duration) != old) as usize;
                c.duration > Time::ZERO
            });
            dropped += before - t.clips.len();
        }
        if clamped > 0 {
            notes.push(format!("{clamped} clip(s) had times beyond 1000 hours and were shortened."));
        }
        if dropped > 0 {
            notes.push(format!("Removed {dropped} clip(s) with no length."));
        }
        for z in &mut self.zooms {
            (z.start, z.duration) = (z.start.bounded(), z.duration.bounded().max(Time::ZERO));
            (z.ease_in, z.ease_out) = (z.ease_in.bounded(), z.ease_out.bounded());
        }
        for b in &mut self.blurs {
            (b.start, b.duration) = (b.start.bounded(), b.duration.bounded().max(Time::ZERO));
        }
        for b in &mut self.shakes {
            (b.start, b.duration) = (b.start.bounded(), b.duration.bounded().max(Time::ZERO));
        }
        for m in &mut self.markers {
            m.time = m.time.bounded();
        }
        for r in &mut self.ramps {
            (r.anchor, r.lo, r.hi) = (r.anchor.bounded(), r.lo.bounded(), r.hi.bounded());
        }
    }

    /// Unique ids (first use wins) and an id counter past all of them.
    fn repair_ids(&mut self, notes: &mut Vec<String>) {
        let valid = |id: u64| id != 0 && id < ID_LIMIT;
        let mut max = 0u64;
        let mut see = |id: u64| {
            if valid(id) {
                max = max.max(id);
            }
        };
        self.sources.iter().for_each(|s| see(s.id as u64));
        self.tracks.iter().for_each(|t| see(t.id as u64));
        for c in self.tracks.iter().flat_map(|t| &t.clips) {
            see(c.id);
            see(c.link.unwrap_or(0));
            see(c.transition_in.map_or(0, |t| t.id));
            see(c.ramp.unwrap_or(0));
        }
        self.zooms.iter().for_each(|b| see(b.id));
        self.blurs.iter().for_each(|b| see(b.id));
        self.shakes.iter().for_each(|b| see(b.id));
        self.markers.iter().for_each(|b| see(b.id));
        self.ramps.iter().for_each(|b| see(b.id));
        self.luts.iter().for_each(|b| see(b.id));
        let counter = self.peek_next_id();
        let mut next = if valid(counter) { counter.max(max + 1) } else { max + 1 };

        let mut seen: HashSet<u64> = HashSet::new();
        let mut renumbered = 0usize;
        // Claim `id`, or take a fresh one when it is invalid or already used.
        let mut claim = |id: u64| -> u64 {
            if valid(id) && seen.insert(id) {
                return id;
            }
            while seen.contains(&next) {
                next += 1;
            }
            let fresh = next;
            next += 1;
            seen.insert(fresh);
            renumbered += 1;
            fresh
        };
        for s in &mut self.sources {
            s.id = claim(s.id as u64) as u32;
        }
        for t in &mut self.tracks {
            t.id = claim(t.id as u64) as u32;
            for c in &mut t.clips {
                c.id = claim(c.id);
                if let Some(tr) = &mut c.transition_in {
                    tr.id = claim(tr.id);
                }
            }
        }
        self.zooms.iter_mut().for_each(|b| b.id = claim(b.id));
        self.blurs.iter_mut().for_each(|b| b.id = claim(b.id));
        self.shakes.iter_mut().for_each(|b| b.id = claim(b.id));
        self.markers.iter_mut().for_each(|b| b.id = claim(b.id));
        self.ramps.iter_mut().for_each(|b| b.id = claim(b.id));
        self.luts.iter_mut().for_each(|b| b.id = claim(b.id));
        if renumbered > 0 {
            notes.push(format!("{renumbered} item(s) shared an id with another and were given new ones."));
        }
        self.set_next_id(next.max(max + 1));
    }
}

/// Times of one clip into ±[`Time::MAX`] with sane fades.
fn bound_clip(c: &mut Clip) {
    c.start = c.start.bounded();
    c.source_in = c.source_in.bounded();
    c.duration = c.duration.bounded();
    c.fade_in = c.fade_in.bounded().max(Time::ZERO).min(c.duration.max(Time::ZERO));
    c.fade_out = c.fade_out.bounded().max(Time::ZERO).min((c.duration - c.fade_in).max(Time::ZERO));
    if let Some(t) = &mut c.text {
        for w in &mut t.words {
            (w.start, w.end) = (w.start.bounded(), w.end.bounded());
        }
    }
}

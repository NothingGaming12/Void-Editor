//! Audio clip waveforms: one mesh per clip, cached while nothing it is
//! computed from changes.

use super::*;

/// Waveforms show the top this-many dB of level.
pub(super) const WAVEFORM_RANGE_DB: f32 = 48.0;

/// Everything a clip's waveform mesh is computed from. While it is equal the
/// cached mesh is drawn again: during playback the view stands still, so the
/// per-column peak lookups happen once, not on every frame.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct WaveKey {
    /// The peak data (replaced by a new allocation as generation progresses).
    pub(super) peaks: usize,
    pub(super) peaks_len: u64,
    /// First and last column, vertical centre and half height (bit patterns).
    pub(super) columns: [u32; 4],
    /// Source time of the first column and the step per column (bit patterns).
    pub(super) time: [u64; 2],
    pub(super) color: [u8; 4],
}

/// Most cached waveform meshes; past it the cache starts over (the clips on
/// screen are rebuilt on the next frame).
pub(super) const WAVE_CACHE_MAX: usize = 512;

impl TimelineView {
    /// Waveform of audio clip `clip` drawn as `rect`: one vertical line per
    /// pixel column, mirrored around the middle (nothing for other kinds).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_waveform(
        &self,
        painter: &egui::Painter,
        lanes: Rect,
        rect: Rect,
        clip: &Clip,
        kind: ClipKind,
        source: Option<&void_core::Source>,
        waveforms: &void_engine::WaveformCache,
        ink: egui::Color32,
        audible: bool,
    ) {
        if let (ClipKind::Audio, Some(source), StreamRef::Audio(stream)) = (kind, source, clip.stream)
            && let Some(peaks) = waveforms.get(source.id, stream)
        {
            let body =
                Rect::from_min_max(Pos2::new(rect.left(), rect.top() + label_h()), rect.max - Vec2::new(0.0, 2.0));
            // Columns on whole physical pixels, the middle on a pixel row: crisp at any scale.
            let ppp = painter.pixels_per_point();
            let visible = body.intersect(lanes).intersect(painter.clip_rect());
            let mid = crate::pixels::round(body.center().y, ppp);
            let half = body.height() / 2.0;
            // The kind's colour, a little translucent so the body shows at
            // the quiet edges (already dimmed with a muted clip).
            let color = crate::theme::with_alpha(ink, if audible { 0.9 } else { 0.7 });
            // Source seconds per pixel: a sped-up clip packs more source in.
            let secs_per_px = clip.speed.as_f64() / self.px_per_sec as f64;
            // Source time is linear in x within a clip: convert the first
            // column exactly, then step (down for a reversed clip).
            let first = (visible.left() * ppp).floor() / ppp;
            let start = clip.source_time(self.time_at(lanes, first)).as_seconds();
            let step = if clip.reverse { -secs_per_px } else { secs_per_px };
            let key = WaveKey {
                peaks: std::sync::Arc::as_ptr(&peaks) as usize,
                peaks_len: peaks.duration_secs().to_bits(),
                columns: [first.to_bits(), visible.right().to_bits(), mid.to_bits(), half.to_bits()],
                time: [start.to_bits(), step.to_bits()],
                color: color.to_array(),
            };
            let mut cache = self.wave_cache.borrow_mut();
            let mesh = match cache.get(&clip.id) {
                Some((k, mesh)) if *k == key => mesh.clone(),
                _ => {
                    let mut mesh = egui::Mesh::default();
                    let end = peaks.duration_secs();
                    let mut x = first;
                    let mut t0 = start;
                    while x < visible.right() {
                        if t0 > end {
                            break;
                        }
                        // dB scale over the top 48 dB: quiet dialogue and game audio stay
                        // readable (linear amplitude would draw them as a flat line).
                        // A reversed clip walks the source downwards: this column
                        // covers the source just below `t0`.
                        let col = secs_per_px / ppp as f64;
                        let (a, b) = if clip.reverse { (t0 - col, t0) } else { (t0, t0 + col) };
                        let v = peaks.peak(a.max(0.0), b);
                        let frac =
                            ((void_audio::mix::gain_to_db(v) + WAVEFORM_RANGE_DB) / WAVEFORM_RANGE_DB).clamp(0.0, 1.0);
                        if frac > 0.0 {
                            // Whole pixels tall (at least one): no half-lit tips.
                            let h = ((frac * half * ppp).round().max(0.5)) / ppp;
                            // One physical pixel column, as a quad.
                            mesh.add_colored_rect(
                                Rect::from_min_max(Pos2::new(x, mid - h), Pos2::new(x + 1.0 / ppp, mid + h)),
                                color,
                            );
                        }
                        x += 1.0 / ppp;
                        t0 += step / ppp as f64;
                    }
                    let mesh = std::sync::Arc::new(mesh);
                    if cache.len() >= WAVE_CACHE_MAX {
                        cache.clear();
                    }
                    cache.insert(clip.id, (key, mesh.clone()));
                    mesh
                }
            };
            drop(cache);
            if !mesh.is_empty() {
                painter.add(egui::Shape::mesh(mesh));
            }
        }
    }
}

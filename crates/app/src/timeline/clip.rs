//! Drawing a clip: body, filmstrip thumbnails, label strip, fades and their
//! handles, label, mute / offline shading, outline; speed ramps as one run.

use super::*;

impl TimelineView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_clip(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        project: &Project,
        lanes: Rect,
        lane: Rect,
        track: &Track,
        clip: &Clip,
        selected: bool,
        thumbs: &ThumbCache,
        waveforms: &void_engine::WaveformCache,
        audible: bool,
    ) {
        let r = &theme.roles;
        let (x0, x1) = (self.x(lanes, clip.start), self.x(lanes, clip.end()));
        if x1 < lanes.left() || x0 > lanes.right() {
            return;
        }
        let ppp = painter.pixels_per_point();
        let rect = look::crisp_x(
            Rect::from_min_max(Pos2::new(x0, lane.top() + 1.0), Pos2::new(x1.max(x0 + 1.0), lane.bottom() - 1.0)),
            ppp,
        );
        let kind = match track.kind {
            TrackKind::Video if clip.is_text() => ClipKind::Text,
            TrackKind::Video if clip.is_shape() => ClipKind::Shape,
            TrackKind::Video => ClipKind::Video,
            TrackKind::Audio => ClipKind::Audio,
        };
        // Media missing: the clip stays, marked offline until relinked.
        let offline = self.offline.contains(&clip.source);
        let hover = self.motion.hover_of(clip.id);
        let sel = self.motion.selected_of(clip.id, selected);
        let source = project.source(clip.source);
        let still = |s: &void_core::Source| s.video.as_ref().is_some_and(|v| v.kind != void_core::VideoKind::Video);
        let colour = if kind == ClipKind::Video && source.is_some_and(still) { ClipKind::Image } else { kind };
        let mut look = look::paint(theme, colour, hover, sel, !audible);
        if offline {
            look.body = crate::theme::mix(look.body, r.danger, 0.22);
            look.border = crate::theme::mix(r.danger, r.selection, sel);
        }
        // A speed ramp's pieces draw as one clip: square inner corners, one
        // label, outline and speed curve over the whole run (see `draw_ramp`).
        let ramp = clip.ramp.map(|_| (!ramp_inner(track, clip, Edge::Start), !ramp_inner(track, clip, Edge::End)));
        let round = look::radius().nw;
        let radius = match ramp {
            None => look::radius(),
            Some((first, last)) => {
                let (l, r) = (if first { round } else { 0 }, if last { round } else { 0 });
                CornerRadius { nw: l, sw: l, ne: r, se: r }
            }
        };
        painter.rect_filled(rect, radius, look.body);
        // Left edge of the run the tiles line up with (the clip, or the ramp).
        let run_left = match clip.ramp {
            Some(id) => track.clips.iter().find(|c| c.ramp == Some(id)).map_or(rect.left(), |c| self.x(lanes, c.start)),
            None => rect.left(),
        };

        // Filmstrip: thumbnails tiled across the clip body below the label.
        if kind == ClipKind::Video
            && rect.width() > 24.0
            && let Some(source) = source
        {
            let body =
                Rect::from_min_max(Pos2::new(rect.left(), rect.top() + label_h()), rect.max - Vec2::new(0.0, 1.0));
            let tile_w = body.height() * 16.0 / 9.0;
            let visible = body.intersect(lanes);
            let first = ((visible.left() - run_left) / tile_w).floor().max(0.0) as i64;
            let last = ((visible.right() - run_left) / tile_w).ceil() as i64;
            let thumb_painter = painter.with_clip_rect(body.intersect(painter.clip_rect()));
            for i in first..last {
                let tx = run_left + i as f32 * tile_w;
                let centre = self.time_at(lanes, tx + tile_w / 2.0);
                // Across a ramp, each tile shows the piece under its centre.
                let shown = if clip.ramp.is_some() { track.clip_at(centre).unwrap_or(clip) } else { clip };
                let at = shown.source_time(centre.clamp(shown.start, shown.end()));
                if let Some(tex) = thumbs.nearest(source.id, at) {
                    // Whole pixels: no soft seams between tiles.
                    let tile = Rect::from_min_max(
                        Pos2::new(crate::pixels::round(tx, ppp), body.top()),
                        Pos2::new(crate::pixels::round(tx + tile_w, ppp), body.bottom()),
                    );
                    thumb_painter.image(
                        tex,
                        tile,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        crate::theme::NO_TINT,
                    );
                }
            }
        }

        // Waveform: one vertical line per pixel column, mirrored around the middle.
        self.draw_waveform(painter, lanes, rect, clip, kind, source, waveforms, look.ink, audible);

        // The kind's stripe and the label band along the top (the accent while selected).
        look::header(painter, rect, label_h(), &look);

        // Fades (audio, text): shade the faded part above the gain curve
        // (equal-power for audio, linear for text opacity), and draw the
        // handles used to drag them.
        if matches!(kind, ClipKind::Audio | ClipKind::Text) && rect.width() > 4.0 * FADE_HANDLE {
            let shade = crate::theme::with_alpha(r.letterbox, 0.45);
            let curve = Stroke::new(1.0, crate::theme::with_alpha(look.line, 0.75));
            let top = rect.top() + 2.0;
            let fade_px = |len: Time| (len.as_seconds() as f32 * self.px_per_sec).min(rect.width());
            for (len, from_left) in [(clip.fade_in, true), (clip.fade_out, false)] {
                let w = fade_px(len);
                if w < 1.0 {
                    continue;
                }
                let steps = (w / 3.0).ceil().max(2.0) as usize;
                let pt = |i: usize| {
                    let u = i as f32 / steps as f32; // 0..1 across the fade
                    let g = if kind == ClipKind::Text { u } else { (u * std::f32::consts::FRAC_PI_2).sin() };
                    let x = if from_left { rect.left() + u * w } else { rect.right() - u * w };
                    let p = Pos2::new(x, rect.bottom() - g * (rect.bottom() - top));
                    // Whole cells: one on the edge would stick out of the clip.
                    if crate::looks::is_pixel() { rect.shrink(1.5 * crate::looks::pixel::CELL).clamp(p) } else { p }
                };
                let line: Vec<Pos2> = (0..=steps).map(pt).collect();
                // Shade between the curve and the top edge: one mesh (a strip of quads).
                let mut mesh = egui::Mesh::default();
                for (i, p) in line.iter().enumerate() {
                    mesh.colored_vertex(*p, shade);
                    mesh.colored_vertex(Pos2::new(p.x, top), shade);
                    if i > 0 {
                        let b = (2 * i) as u32;
                        mesh.add_triangle(b - 2, b - 1, b);
                        mesh.add_triangle(b - 1, b + 1, b);
                    }
                }
                painter.add(egui::Shape::mesh(mesh));
                painter.add(egui::Shape::line(line, curve));
            }
            let (first, last) = ramp.unwrap_or((true, true));
            // Handles show while the clip is hovered (fading with it) or
            // once the fade exists; they are grabbable either way.
            for (x, active, outer, edge) in [
                (rect.left() + fade_px(clip.fade_in).max(FADE_HANDLE), clip.fade_in > Time::ZERO, first, Edge::Start),
                (rect.right() - fade_px(clip.fade_out).max(FADE_HANDLE), clip.fade_out > Time::ZERO, last, Edge::End),
            ] {
                let shown = if active { 1.0 } else { hover };
                if !outer || shown <= 0.0 {
                    continue;
                }
                let lit = self.hovered.fade_handle == Some((clip.id, edge));
                let handle = crate::pixels::square(Pos2::new(x, top + 4.0), FADE_HANDLE_DRAW, ppp);
                let idle = if theme.light { r.on_fill } else { r.text_secondary };
                let fill = if lit { r.on_fill } else { crate::theme::mix(idle, look.band, 0.2) };
                painter.rect_filled(handle, 1.0, crate::theme::with_alpha(fill, shown));
            }
        }

        // The label, light on the body (a ramp's is drawn once, over the run),
        // elided to the room it has.
        let fades = matches!(kind, ClipKind::Audio | ClipKind::Text);
        let pixel = crate::looks::is_pixel();
        // The pixel look's letters are wider: they need the room more than a handle at rest does.
        let inset = if fades && !pixel { LABEL_INSET_FADES } else { 5.0 };
        let text_x = rect.left().max(lanes.left()) + inset;
        let room = rect.right().min(lanes.right()) - text_x - if pixel { crate::looks::pixel::CELL } else { 4.0 };
        if room > 21.0 && ramp.is_none() {
            let label = match (source, clip.stream) {
                (_, StreamRef::Shape) => clip.shape.as_ref().map_or("Shape", |s| s.kind.label()).to_string(),
                (_, StreamRef::Text) => {
                    match clip.text.as_ref().and_then(|t| t.text.lines().find(|l| !l.trim().is_empty())) {
                        Some(line) => line.trim().to_string(),
                        None => "Text".into(),
                    }
                }
                (Some(s), StreamRef::Audio(i)) => s.audio_clip_label(i),
                (Some(s), _) => s.name.clone(),
                (None, _) => "missing".into(),
            };
            let label = if clip.gain_db.abs() >= 0.05 { format!("{label}  {:+.1} dB", clip.gain_db) } else { label };
            let label = match (clip.speed.is_normal(), clip.keep_pitch || kind == ClipKind::Video) {
                (true, _) => label,
                (false, true) => format!("{label}  {}", clip.speed.label()),
                (false, false) => format!("{label}  {} · resampled", clip.speed.label()),
            };
            let label = match (clip.reverse, self.reverse_pending.contains(&clip.id)) {
                (false, _) => label,
                (true, false) => format!("{label}  reversed"),
                (true, true) => format!("{label}  reversed · preparing"),
            };
            let label = if offline { format!("{label}  offline") } else { label };
            // Clear of the fade handles (#96): a fade-in handle over the
            // label's start moves the label past it, a fade-out handle over
            // its end shortens it.
            let font = FontId::proportional(crate::style::TEXT_MICRO);
            let handles = if fades && rect.width() > 4.0 * FADE_HANDLE {
                let (first, last) = ramp.unwrap_or((true, true));
                self.fade_handles(rect.left(), rect.right(), clip.fade_in, clip.fade_out, first, last)
            } else {
                (None, None)
            };
            let letters = label.chars().count();
            let mut galley = look::label_galley(painter, label, font.clone(), look.label, room);
            let (text_x, room) = label_span(text_x, text_x + room, galley.size().x, handles.0, handles.1);
            if room < galley.size().x {
                galley = look::label_galley(painter, galley.job.text.clone(), font, look.label, room);
            }
            // Under about four letters of room only short labels show (no "w…").
            if room > 21.0 && (room >= MIN_ELIDED_LABEL || letters as f32 * 6.0 <= room) {
                let y = rect.top() + label_top(galley.size().y);
                painter.galley(Pos2::new(text_x, crate::pixels::round(y, ppp)), galley, look.label);
            }
        }
        match ramp {
            // A clip a few pixels wide (far zoomed out) is all body: an
            // outline there would be all that shows.
            None if rect.width() < NARROW_CLIP_PX && sel == 0.0 => {}
            None => {
                look::finish(painter, rect, radius, &look);
            }
            // The last piece (drawn after the others) draws the run's
            // outline, label and curve.
            Some((_, true)) => self.draw_ramp(painter, project, lanes, lane, track, clip, kind, &look),
            Some(_) => {}
        }
        // The trim edge under the pointer: a bar on the edge.
        if let Some((id, edge)) = self.hovered.edge
            && id == clip.id
        {
            look::edge_handle(painter, rect, edge, r.text);
        }
    }

    /// A speed ramp over its pieces on one track: one outline, the label
    /// with the preset, and the speed curve (piece speeds on a log scale,
    /// normal speed dashed).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_ramp(
        &self,
        painter: &egui::Painter,
        project: &Project,
        lanes: Rect,
        lane: Rect,
        track: &Track,
        last: &Clip,
        kind: ClipKind,
        look: &look::Paint,
    ) {
        let Some(id) = last.ramp else { return };
        let mut pieces: Vec<&Clip> = vec![last];
        let mut at = track.clips.iter().position(|c| c.id == last.id).unwrap_or(0);
        while at > 0 && Project::continues(&track.clips[at - 1], pieces[pieces.len() - 1]) {
            at -= 1;
            pieces.push(&track.clips[at]);
        }
        pieces.reverse();
        let first = pieces[0];
        let (x0, x1) = (self.x(lanes, first.start), self.x(lanes, last.end()));
        let rect = look::crisp_x(
            Rect::from_min_max(Pos2::new(x0, lane.top() + 1.0), Pos2::new(x1.max(x0 + 1.0), lane.bottom() - 1.0)),
            painter.pixels_per_point(),
        );
        let clipped = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
        // The curve, in the body below the label strip.
        let body =
            Rect::from_min_max(Pos2::new(rect.left(), rect.top() + label_h() + 3.0), rect.max - Vec2::new(0.0, 3.0));
        let ramp = project.ramp(id);
        let base = ramp.map_or(1.0, |r| r.base.as_f64());
        let speeds = pieces.iter().map(|c| c.speed.as_f64()).chain([base]);
        let (lo, hi) = speeds.fold((f64::MAX, f64::MIN), |(a, b), s| (a.min(s), b.max(s)));
        let (lo, hi) = (lo.ln(), hi.ln().max(lo.ln() + 1e-6));
        let y = |s: f64| body.bottom() - ((s.ln() - lo) / (hi - lo)) as f32 * body.height();
        if body.height() > 6.0 && x1 - x0 > 12.0 {
            let faint = Stroke::new(1.0, crate::theme::with_alpha(look.line, 0.35));
            let yb = y(base);
            let mut x = rect.left();
            while x < rect.right() {
                clipped.line_segment([Pos2::new(x, yb), Pos2::new((x + 4.0).min(rect.right()), yb)], faint);
                x += 8.0;
            }
            let pts: Vec<Pos2> = pieces
                .iter()
                .flat_map(|c| {
                    let (a, b) = (self.x(lanes, c.start), self.x(lanes, c.end()));
                    [Pos2::new(a, y(c.speed.as_f64())), Pos2::new(b, y(c.speed.as_f64()))]
                })
                .filter(|p| p.x >= lanes.left() - 50.0 && p.x <= lanes.right() + 50.0)
                .collect();
            if pts.len() >= 2 {
                clipped.add(egui::Shape::line(pts, Stroke::new(1.5, crate::theme::with_alpha(look.line, 0.85))));
            }
        }
        let inset = if kind == ClipKind::Audio { LABEL_INSET_FADES } else { 5.0 };
        let text_x = rect.left().max(lanes.left()) + inset;
        let room = rect.right().min(lanes.right()) - text_x - 4.0;
        if room > 21.0 {
            let name = project.source(first.source).map_or("missing".to_string(), |s| match first.stream {
                StreamRef::Audio(i) => s.audio_clip_label(i),
                _ => s.name.clone(),
            });
            let what = ramp.map_or("Speed ramp".to_string(), |r| {
                format!("{} {}", r.params.preset.label(), r.params.target.label())
            });
            let font = FontId::proportional(crate::style::TEXT_MICRO);
            let mut galley = look::label_galley(&clipped, format!("{name}  {what}"), font.clone(), look.label, room);
            // Clear of the run's fade handles (on its first and last pieces; #96).
            let handles = if matches!(kind, ClipKind::Audio | ClipKind::Text) {
                let wide = |c: &Clip| self.x(lanes, c.end()) - self.x(lanes, c.start) > 4.0 * FADE_HANDLE;
                let (fade_in, _) =
                    self.fade_handles(rect.left(), rect.right(), first.fade_in, Time::ZERO, wide(first), false);
                let (_, fade_out) =
                    self.fade_handles(rect.left(), rect.right(), Time::ZERO, last.fade_out, false, wide(last));
                (fade_in, fade_out)
            } else {
                (None, None)
            };
            let (text_x, room) = label_span(text_x, text_x + room, galley.size().x, handles.0, handles.1);
            if room < galley.size().x {
                galley = look::label_galley(&clipped, galley.job.text.clone(), font, look.label, room);
            }
            if room > 21.0 {
                let y = rect.top() + label_top(galley.size().y);
                let at = Pos2::new(text_x, crate::pixels::round(y, clipped.pixels_per_point()));
                clipped.galley(at, galley, look.label);
            }
        }
        look::finish(painter, rect, look::radius(), look);
    }
}

/// Where a line of text `h` high starts in the label band, from the clip's top.
fn label_top(h: f32) -> f32 {
    // In the pixel look between the outline with its lit edge and the band's last row.
    // (A little under the middle: exactly there, the text could go to either row
    // of cells by the display scale, and the upper one is under a selected outline.)
    if crate::looks::is_pixel() { 5.75 * crate::looks::pixel::CELL - h / 2.0 } else { (label_h() + 1.0 - h) / 2.0 }
}

/// Where a clip label starts on a clip with fades: past the fade-in handle
/// as it sits with no fade, so the label never moves for clips without one.
const LABEL_INSET_FADES: f32 = 2.0 * FADE_HANDLE_DRAW + 3.0;
/// Space between a fade handle's drawn square and the label beside it (the
/// space a label has from the resting fade-in handle).
const LABEL_HANDLE_GAP: f32 = LABEL_INSET_FADES - FADE_HANDLE - FADE_HANDLE_DRAW / 2.0;

impl TimelineView {
    /// The centres (x) of a clip's set fade handles, for keeping its label
    /// clear of them: `(fade in, fade out)`, each `None` without a fade (a
    /// handle at rest already sits clear of the label) or where no handle
    /// is drawn (`first` / `last` false: inside a speed ramp). Same
    /// positions as drawing and hit testing use.
    fn fade_handles(
        &self,
        left: f32,
        right: f32,
        fade_in: Time,
        fade_out: Time,
        first: bool,
        last: bool,
    ) -> (Option<f32>, Option<f32>) {
        let w = right - left;
        let px = |len: Time| (len.as_seconds() as f32 * self.px_per_sec).min(w).max(FADE_HANDLE);
        (
            (first && fade_in > Time::ZERO).then(|| left + px(fade_in)),
            (last && fade_out > Time::ZERO).then(|| right - px(fade_out)),
        )
    }
}

/// A clip label's start and room, clear of its fade handles (#96).
/// `x..end` is where the label goes with no fades and `width` its laid-out
/// width there; `fade_in` / `fade_out` are the set handles' centres
/// ([`TimelineView::fade_handles`]). A handle that would cover the label
/// moves its start past the handle (fade in) or ends it before the handle
/// (fade out); a handle clear of the text changes nothing, so a long fade
/// leaves a short label where it was. Returns `(start, room)`.
pub(super) fn label_span(x: f32, end: f32, width: f32, fade_in: Option<f32>, fade_out: Option<f32>) -> (f32, f32) {
    let half = FADE_HANDLE_DRAW / 2.0;
    let (mut x, mut end) = (x, end);
    let covers = |h: f32, x: f32, end: f32| {
        h + half + LABEL_HANDLE_GAP > x && h - half - LABEL_HANDLE_GAP < (x + width).min(end)
    };
    if let Some(h) = fade_in
        && covers(h, x, end)
    {
        x = h + half + LABEL_HANDLE_GAP;
    }
    if let Some(h) = fade_out
        && covers(h, x, end)
    {
        if h - half - LABEL_HANDLE_GAP > x {
            end = h - half - LABEL_HANDLE_GAP;
        } else {
            x = x.max(h + half + LABEL_HANDLE_GAP);
        }
    }
    (x, (end - x).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f32 = 80.0;

    /// No fades: the label stays where it always was.
    #[test]
    fn label_without_fades_keeps_its_place() {
        assert_eq!(label_span(113.0, 300.0, W, None, None), (113.0, 187.0));
    }

    /// The handle at rest (a fade shorter than the grab size) already sits clear.
    #[test]
    fn a_tiny_fade_leaves_the_label_alone() {
        let handle = 100.0 + FADE_HANDLE;
        assert_eq!(label_span(100.0 + LABEL_INSET_FADES, 300.0, W, Some(handle), None), (113.0, 187.0));
    }

    /// A fade-in handle over the first letters moves the label past it,
    /// with the same gap the resting handle has (issue #96).
    #[test]
    fn a_fade_in_handle_over_the_label_moves_it_past_the_handle() {
        let handle = 120.0;
        let (x, room) = label_span(113.0, 300.0, W, Some(handle), None);
        assert!(x >= handle + FADE_HANDLE_DRAW / 2.0 + 1.0, "{x}");
        assert_eq!(x, handle + FADE_HANDLE_DRAW / 2.0 + LABEL_HANDLE_GAP);
        assert_eq!(x + room, 300.0);
        // Continuous with the resting handle: a handle at rest gives the base start.
        let rest = 100.0 + FADE_HANDLE;
        assert_eq!(rest + FADE_HANDLE_DRAW / 2.0 + LABEL_HANDLE_GAP, 100.0 + LABEL_INSET_FADES);
    }

    /// A long fade whose handle sits past the end of the text changes nothing.
    #[test]
    fn a_handle_past_the_text_leaves_the_label_alone() {
        assert_eq!(label_span(113.0, 300.0, W, Some(113.0 + W + 10.0), None), (113.0, 187.0));
    }

    /// A fade-out handle over the end of the text ends the label before it.
    #[test]
    fn a_fade_out_handle_over_the_label_shortens_it() {
        let handle = 150.0;
        let (x, room) = label_span(113.0, 300.0, W, None, Some(handle));
        assert_eq!(x, 113.0);
        assert!(x + room <= handle - FADE_HANDLE_DRAW / 2.0 - 1.0, "{room}");
    }

    /// A short clip with both fades: the label goes between or beside the
    /// handles (with too little room it is not drawn), never under one.
    #[test]
    fn a_short_clip_with_two_fades_never_draws_under_a_handle() {
        let (left, right) = (100.0, 150.0);
        for fade in [8.0, 12.0, 20.0] {
            let (hi, ho) = (left + fade, right - fade);
            let (x, room) = label_span(left + LABEL_INSET_FADES, right - 4.0, W, Some(hi), Some(ho));
            let half = FADE_HANDLE_DRAW / 2.0;
            let clear = |h: f32| x + room <= h - half || x >= h + half;
            assert!(room == 0.0 || (clear(hi) && clear(ho)), "{fade}: {x} {room}");
        }
    }
}

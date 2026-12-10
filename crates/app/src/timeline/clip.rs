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
        let mut look = look::paint(theme, kind, hover, sel, !audible);
        if offline {
            look.body = crate::theme::mix(look.body, r.danger, 0.22);
            look.border = crate::theme::mix(r.danger, r.accent, sel);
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

        let source = project.source(clip.source);
        // Filmstrip: thumbnails tiled across the clip body below the label.
        if kind == ClipKind::Video
            && rect.width() > 24.0
            && let Some(source) = source
        {
            let body = Rect::from_min_max(Pos2::new(rect.left(), rect.top() + LABEL_H), rect.max - Vec2::new(0.0, 1.0));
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
        look::header(painter, rect, LABEL_H, &look);

        // Fades (audio, text): shade the faded part above the gain curve
        // (equal-power for audio, linear for text opacity), and draw the
        // handles used to drag them.
        if matches!(kind, ClipKind::Audio | ClipKind::Text) && rect.width() > 4.0 * FADE_HANDLE {
            let shade = crate::theme::with_alpha(r.letterbox, 0.45);
            let curve = Stroke::new(1.0, crate::theme::with_alpha(look.label, 0.75));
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
                    Pos2::new(x, rect.bottom() - g * (rect.bottom() - top))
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
                let fill = if lit { r.text } else { crate::theme::mix(r.text_secondary, look.band, 0.2) };
                painter.rect_filled(handle, 1.0, crate::theme::with_alpha(fill, shown));
            }
        }

        // The label, light on the body (a ramp's is drawn once, over the run),
        // elided to the room it has.
        let text_x = rect.left().max(lanes.left())
            + if matches!(kind, ClipKind::Audio | ClipKind::Text) { 2.0 * FADE_HANDLE_DRAW + 3.0 } else { 5.0 };
        let room = rect.right().min(lanes.right()) - text_x - 4.0;
        if room > 21.0 && ramp.is_none() {
            let label = match (source, clip.stream) {
                (_, StreamRef::Shape) => clip.shape.as_ref().map_or("Shape", |s| s.kind.label()).to_string(),
                (_, StreamRef::Text) => {
                    match clip.text.as_ref().and_then(|t| t.text.lines().find(|l| !l.trim().is_empty())) {
                        Some(line) => line.trim().to_string(),
                        None => "Text".into(),
                    }
                }
                (Some(s), StreamRef::Audio(i)) => {
                    let title = s.audio.iter().position(|a| a.stream == i).map(|n| format!(" · audio {}", n + 1));
                    format!("{}{}", s.name, title.unwrap_or_default())
                }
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
            // Under about four letters of room only short labels show (no "w…").
            if room >= MIN_ELIDED_LABEL || label.chars().count() as f32 * 6.0 <= room {
                let font = FontId::proportional(crate::style::TEXT_MICRO);
                let galley = look::label_galley(painter, label, font, look.label, room);
                let y = rect.top() + (LABEL_H + 1.0 - galley.size().y) / 2.0;
                painter.galley(Pos2::new(text_x, crate::pixels::round(y, ppp)), galley, look.label);
            }
        }
        match ramp {
            // A clip a few pixels wide (far zoomed out) is all body: an
            // outline there would be all that shows.
            None if rect.width() < NARROW_CLIP_PX && sel == 0.0 => {}
            None => {
                painter.rect_stroke(rect, radius, Stroke::new(look.border_w, look.border), StrokeKind::Inside);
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
            Rect::from_min_max(Pos2::new(rect.left(), rect.top() + LABEL_H + 3.0), rect.max - Vec2::new(0.0, 3.0));
        let ramp = project.ramp(id);
        let base = ramp.map_or(1.0, |r| r.base.as_f64());
        let speeds = pieces.iter().map(|c| c.speed.as_f64()).chain([base]);
        let (lo, hi) = speeds.fold((f64::MAX, f64::MIN), |(a, b), s| (a.min(s), b.max(s)));
        let (lo, hi) = (lo.ln(), hi.ln().max(lo.ln() + 1e-6));
        let y = |s: f64| body.bottom() - ((s.ln() - lo) / (hi - lo)) as f32 * body.height();
        if body.height() > 6.0 && x1 - x0 > 12.0 {
            let faint = Stroke::new(1.0, crate::theme::with_alpha(look.label, 0.35));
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
                clipped.add(egui::Shape::line(pts, Stroke::new(1.5, crate::theme::with_alpha(look.label, 0.85))));
            }
        }
        let inset = if kind == ClipKind::Audio { 2.0 * FADE_HANDLE_DRAW + 3.0 } else { 5.0 };
        let text_x = rect.left().max(lanes.left()) + inset;
        let room = rect.right().min(lanes.right()) - text_x - 4.0;
        if room > 21.0 {
            let name = project.source(first.source).map_or("missing".to_string(), |s| match first.stream {
                StreamRef::Audio(i) => {
                    let n = s.audio.iter().position(|a| a.stream == i).map_or(0, |n| n + 1);
                    format!("{} · audio {n}", s.name)
                }
                _ => s.name.clone(),
            });
            let what = ramp.map_or("Speed ramp".to_string(), |r| {
                format!("{} {}", r.params.preset.label(), r.params.target.label())
            });
            let font = FontId::proportional(crate::style::TEXT_MICRO);
            let galley = look::label_galley(&clipped, format!("{name}  {what}"), font, look.label, room);
            let y = rect.top() + (LABEL_H + 1.0 - galley.size().y) / 2.0;
            clipped.galley(Pos2::new(text_x, crate::pixels::round(y, clipped.pixels_per_point())), galley, look.label);
        }
        painter.rect_stroke(rect, look::radius(), Stroke::new(look.border_w, look.border), StrokeKind::Inside);
    }
}

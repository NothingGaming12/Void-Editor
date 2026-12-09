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
        let rect =
            Rect::from_min_max(Pos2::new(x0, lane.top() + 1.0), Pos2::new(x1.max(x0 + 1.0), lane.bottom() - 1.0));
        let kind = match track.kind {
            TrackKind::Video if clip.is_text() => ClipKind::Text,
            TrackKind::Video if clip.is_shape() => ClipKind::Shape,
            TrackKind::Video => ClipKind::Video,
            TrackKind::Audio => ClipKind::Audio,
        };
        // A speed ramp's pieces draw as one clip: square inner corners, one
        // label, outline and speed curve over the whole run (see `draw_ramp`).
        let ramp = clip.ramp.map(|_| (!ramp_inner(track, clip, Edge::Start), !ramp_inner(track, clip, Edge::End)));
        let radius = match ramp {
            None => CornerRadius::same(3),
            Some((first, last)) => {
                let (l, r) = (if first { 3 } else { 0 }, if last { 3 } else { 0 });
                CornerRadius { nw: l, sw: l, ne: r, se: r }
            }
        };
        painter.rect_filled(rect, radius, theme.clip_fill(kind));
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
                    let tile = Rect::from_min_size(Pos2::new(tx, body.top()), Vec2::new(tile_w, body.height()));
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
        self.draw_waveform(painter, theme, lanes, rect, clip, kind, source, waveforms, audible);

        // Label strip across the top, in the clip's colour (the accent's
        // lighter shade while selected).
        let strip = Rect::from_min_max(rect.min, Pos2::new(rect.right(), (rect.top() + LABEL_H).min(rect.bottom())));
        let strip_color =
            if selected { r.accent_hover } else { crate::theme::mix(r.lanes, theme.clip_color(kind), 0.68) };
        painter.rect_filled(strip, CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, strip_color);

        // Fades (audio, text): shade the faded part above the gain curve
        // (equal-power for audio, linear for text opacity), and draw the
        // handles used to drag them.
        if matches!(kind, ClipKind::Audio | ClipKind::Text) && rect.width() > 4.0 * FADE_HANDLE {
            let shade = crate::theme::with_alpha(r.letterbox, 0.55);
            let curve = Stroke::new(1.0, crate::theme::with_alpha(r.text, 0.7));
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
                // Shade between the curve and the top edge.
                for pair in line.windows(2) {
                    let poly = vec![pair[0], pair[1], Pos2::new(pair[1].x, top), Pos2::new(pair[0].x, top)];
                    painter.add(egui::Shape::convex_polygon(poly, shade, Stroke::NONE));
                }
                painter.add(egui::Shape::line(line, curve));
            }
            let (first, last) = ramp.unwrap_or((true, true));
            for (x, active, outer) in [
                (rect.left() + fade_px(clip.fade_in).max(FADE_HANDLE), clip.fade_in > Time::ZERO, first),
                (rect.right() - fade_px(clip.fade_out).max(FADE_HANDLE), clip.fade_out > Time::ZERO, last),
            ] {
                if !outer {
                    continue;
                }
                let ppp = painter.pixels_per_point();
                let handle = crate::pixels::square(Pos2::new(x, top + 4.0), FADE_HANDLE_DRAW, ppp);
                painter.rect_filled(handle, 0.0, if active { r.text } else { r.widget_active });
            }
        }

        // The label, dark on the strip (a ramp's is drawn once, over the run).
        if rect.width() > 30.0 && ramp.is_none() {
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
            // Clips with fade handles in their top corners start the label after the handle.
            let inset =
                if matches!(kind, ClipKind::Audio | ClipKind::Text) { 2.0 * FADE_HANDLE_DRAW + 3.0 } else { 5.0 };
            let text_pos = Pos2::new(rect.left().max(lanes.left()) + inset, rect.top() + LABEL_H / 2.0);
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).text(
                text_pos,
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(crate::style::TEXT_MICRO),
                r.on_accent,
            );
        }
        // Muted / not soloed: dim the whole clip.
        if !audible {
            painter.rect_filled(rect, radius, crate::theme::with_alpha(r.lanes, 0.55));
        }
        // Media missing: the clip stays, marked offline until relinked.
        let offline = self.offline.contains(&clip.source);
        if offline {
            painter.rect_filled(rect, radius, crate::theme::with_alpha(r.danger, 0.25));
            if rect.width() > 50.0 {
                painter.text(
                    rect.left_bottom() + Vec2::new(5.0, -3.0),
                    Align2::LEFT_BOTTOM,
                    "offline",
                    FontId::proportional(11.0),
                    r.danger,
                );
            }
        }
        let (width, color) = if selected {
            (1.5, r.accent)
        } else if offline {
            (1.0, r.danger)
        } else {
            (1.0, r.clip_border)
        };
        match ramp {
            None => {
                painter.rect_stroke(rect, radius, Stroke::new(width, color), StrokeKind::Inside);
            }
            // The last piece (drawn after the others) draws the run's
            // outline, label and curve.
            Some((_, true)) => self.draw_ramp(painter, theme, project, lanes, lane, track, clip, kind, (width, color)),
            Some(_) => {}
        }
    }

    /// A speed ramp over its pieces on one track: one outline, the label
    /// with the preset, and the speed curve (piece speeds on a log scale,
    /// normal speed dashed).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_ramp(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        project: &Project,
        lanes: Rect,
        lane: Rect,
        track: &Track,
        last: &Clip,
        kind: ClipKind,
        (width, color): (f32, egui::Color32),
    ) {
        let r = &theme.roles;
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
        let rect =
            Rect::from_min_max(Pos2::new(x0, lane.top() + 1.0), Pos2::new(x1.max(x0 + 1.0), lane.bottom() - 1.0));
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
            let faint = Stroke::new(1.0, crate::theme::with_alpha(r.text, 0.35));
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
                clipped.add(egui::Shape::line(pts, Stroke::new(1.5, crate::theme::with_alpha(r.text, 0.85))));
            }
        }
        if rect.width() > 30.0 {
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
            let inset = if kind == ClipKind::Audio { 2.0 * FADE_HANDLE_DRAW + 3.0 } else { 5.0 };
            clipped.text(
                Pos2::new(rect.left().max(lanes.left()) + inset, rect.top() + LABEL_H / 2.0),
                Align2::LEFT_CENTER,
                format!("{name}  {what}"),
                FontId::proportional(crate::style::TEXT_MICRO),
                r.on_accent,
            );
        }
        painter.rect_stroke(rect, CornerRadius::same(3), Stroke::new(width, color), StrokeKind::Inside);
    }
}

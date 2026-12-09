//! Snapping: frame quantisation and the edit points a gesture snaps to.

use super::*;

impl TimelineView {
    /// A move of the span `(start, end)` by `raw`, quantised to frames and
    /// snapped (if enabled) so whichever edge lands closest to a snap point
    /// sits on it. Returns the delta and the snap point used.
    pub(super) fn snap_move(
        &self,
        project: &Project,
        exclude: &[ClipId],
        (start, end): (Time, Time),
        raw: Time,
        playhead: Time,
        snapping: bool,
    ) -> (Time, Option<Time>) {
        let fps = project.frame_rate;
        let mut delta = Time::from_frame(raw.to_frame(fps), fps);
        let mut snapped = None;
        if snapping {
            let tol = Time::from_seconds((SNAP_PX / self.px_per_sec) as f64);
            let targets = self.snap_targets(project, exclude, playhead);
            let mut best: Option<(Time, Time)> = None;
            for e in [start + delta, end + delta] {
                for &t in &targets {
                    let d = t - e;
                    if d.0.abs() <= tol.0 && best.is_none_or(|(bd, _)| d.0.abs() < bd.0.abs()) {
                        best = Some((d, t));
                    }
                }
            }
            if let Some((d, t)) = best {
                delta += d;
                snapped = Some(t);
            }
        }
        (delta, snapped)
    }

    /// Snap points: clip edges (except `exclude`'s), the playhead and zero.
    pub(super) fn snap_targets(&self, project: &Project, exclude: &[ClipId], playhead: Time) -> Vec<Time> {
        let mut v: Vec<Time> = project
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .filter(|c| !exclude.contains(&c.id))
            .flat_map(|c| [c.start, c.end()])
            .collect();
        // Transition boxes' ends, and the inner ends of video fades.
        v.extend(
            project
                .transitions()
                .iter()
                .filter(|t| !exclude.contains(&t.transition.id))
                .flat_map(|t| [t.start(), t.end()]),
        );
        v.extend(
            project
                .tracks_of(TrackKind::Video)
                .flat_map(|t| &t.clips)
                .filter(|c| !c.is_synthetic() && !exclude.contains(&c.id))
                .flat_map(|c| {
                    [
                        (c.fade_in > Time::ZERO).then(|| c.start + c.fade_in),
                        (c.fade_out > Time::ZERO).then(|| c.end() - c.fade_out),
                    ]
                })
                .flatten(),
        );
        v.extend(project.block_spans().filter(|b| !exclude.contains(&b.id)).flat_map(|b| [b.start, b.end]));
        v.push(playhead);
        v.push(Time::ZERO);
        v
    }

    /// Quantise to a timeline frame and (if enabled) snap within a few pixels.
    /// Returns the time and the snap point used, if any.
    pub(super) fn snap(
        &self,
        project: &Project,
        t: Time,
        exclude: &[ClipId],
        playhead: Time,
        snapping: bool,
    ) -> (Time, Option<Time>) {
        let fps = project.frame_rate;
        let t = Time::from_frame(t.to_frame(fps).max(0), fps);
        if !snapping {
            return (t, None);
        }
        let tol = Time::from_seconds((SNAP_PX / self.px_per_sec) as f64);
        match self
            .snap_targets(project, exclude, playhead)
            .into_iter()
            .filter(|e| (*e - t).0.abs() <= tol.0)
            .min_by_key(|e| (*e - t).0.abs())
        {
            Some(e) => (e, Some(e)),
            None => (t, None),
        }
    }
}

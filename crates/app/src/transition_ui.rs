//! Transitions in the app: which cuts **Ctrl+D** applies to, and the
//! properties panel of a selected transition.
//!
//! A transition sits on a cut between two adjacent clips of a track and is
//! drawn on the timeline as a box across the cut (drag either end to change
//! its length; see `timeline`). On video tracks it blends the two pictures
//! (cross dissolve, dip to black, wipes); on audio tracks it is a crossfade.
//! Adding one to a video cut also crossfades the linked audio on that cut.

use crate::app::EditorApp;
use egui::RichText;
use std::collections::BTreeSet;
use void_core::{ClipId, Edge, PlacedTransition, Project, Time, TrackKind, TransitionId, TransitionKind};

/// Undo label of a live edit from the panel.
const LABEL: &str = "Transition";

/// The selected transitions: selected ids that are transitions, when no clip
/// is selected (a mixed selection shows the clip's properties).
pub fn selected(project: &Project, selection: &BTreeSet<ClipId>) -> Vec<PlacedTransition> {
    if selection.iter().any(|id| project.clip(*id).is_some()) {
        return vec![];
    }
    project.transitions().into_iter().filter(|t| selection.contains(&t.transition.id)).collect()
}

/// The cuts (by their incoming clip) that "add transition" applies to:
/// every cut between two selected clips; else, with nothing usable selected,
/// the cut nearest the playhead on the topmost video track that has one
/// there (audio tracks if no video track has a cut).
pub fn targets(project: &Project, selection: &BTreeSet<ClipId>, playhead: Time) -> Vec<ClipId> {
    let between: Vec<ClipId> = selection
        .iter()
        .copied()
        .filter(|&id| project.cut_before(id).is_some_and(|prev| selection.contains(&prev)))
        .collect();
    if !between.is_empty() {
        return between;
    }
    // (distance from the playhead, track order: top video track first) → clip.
    let nearest = |kind: TrackKind| {
        let tracks: Vec<_> = project.tracks_of(kind).collect();
        let order: Vec<_> = if kind == TrackKind::Video { tracks.into_iter().rev().collect() } else { tracks };
        order
            .into_iter()
            .enumerate()
            .flat_map(|(i, t)| t.clips.iter().map(move |c| (i, c)))
            .filter(|(_, c)| project.cut_before(c.id).is_some())
            .min_by_key(|(i, c)| ((c.start - playhead).0.abs(), *i))
            .map(|(_, c)| c.id)
    };
    nearest(TrackKind::Video).or_else(|| nearest(TrackKind::Audio)).into_iter().collect()
}

/// The free clip edges "add transition" falls back to when there is no cut
/// to use: a fade from black (start) or to black (end). For each selected
/// footage clip, else the video clip under the playhead (topmost track
/// first), the free edge nearer the playhead.
pub fn edge_targets(project: &Project, selection: &BTreeSet<ClipId>, playhead: Time) -> Vec<(ClipId, Edge)> {
    let mut clips: Vec<ClipId> = selection
        .iter()
        .copied()
        .filter(|&id| project.clip(id).is_some_and(|(t, c)| t.kind == TrackKind::Video && !c.is_text()))
        .collect();
    if clips.is_empty() {
        let under = project
            .tracks_of(TrackKind::Video)
            .rev()
            .find_map(|t| t.clip_at(playhead).filter(|c| !c.is_text()).map(|c| c.id));
        clips.extend(under);
    }
    clips
        .into_iter()
        .filter_map(|id| {
            let (_, c) = project.clip(id)?;
            let mut edges = [Edge::Start, Edge::End]
                .into_iter()
                .filter(|&e| project.edge_is_free(id, e))
                .map(|e| (e, (playhead - if e == Edge::Start { c.start } else { c.end() }).0.abs()))
                .collect::<Vec<_>>();
            edges.sort_by_key(|(_, d)| *d);
            edges.first().map(|(e, _)| (id, *e))
        })
        .collect()
}

impl EditorApp {
    /// The default length of a new transition (the setting, in whole seconds
    /// of timeline time).
    pub fn transition_length(&self) -> Time {
        Time::from_seconds(self.settings.transition_seconds.clamp(0.02, void_core::MAX_TRANSITION_SECONDS))
    }

    /// **Ctrl+D**: add a cross dissolve of the default length to the
    /// [`targets`] (with the crossfade on their linked audio), and select it.
    pub fn add_transition(&mut self) {
        let cuts = targets(&self.project, &self.selection, self.player.position());
        if cuts.is_empty() {
            return self.add_edge_fades();
        }
        let length = self.transition_length();
        let mut added: Vec<TransitionId> = vec![];
        self.edit("Add transition", |p| {
            for &cut in &cuts {
                for id in p.add_transition(cut, TransitionKind::CrossDissolve, length, true) {
                    if !added.contains(&id) {
                        added.push(id);
                    }
                }
            }
            !added.is_empty()
        });
        if added.is_empty() {
            self.status = Some("No room for a transition there (the clips are shorter than a frame each side)".into());
        } else {
            self.selection = added.into_iter().collect();
            self.status =
                Some("Transition added: drag its ends on the timeline, pick the type in the properties panel".into());
        }
    }
}

impl EditorApp {
    /// Fall back from **Ctrl+D** with no cut around: a fade from or to black
    /// of the default length at the [`edge_targets`] (the linked audio fades
    /// with it), selecting the clips.
    fn add_edge_fades(&mut self) {
        let edges = edge_targets(&self.project, &self.selection, self.player.position());
        if edges.is_empty() {
            self.status = Some("No cut or free clip edge to put a transition on".into());
            return;
        }
        let length = self.transition_length();
        let mut done = false;
        self.edit("Add fade", |p| {
            for &(id, edge) in &edges {
                done |= p.set_edge_fade(id, edge, length, true);
            }
            done
        });
        if done {
            let ids: Vec<ClipId> = edges.iter().map(|(id, _)| *id).collect();
            self.selection = self.project.with_links(&ids).into_iter().collect();
            self.status = Some("Fade added: drag its inner end on the timeline to change the length".into());
        }
    }
}

/// Properties of the selected transition(s): type, length, Remove.
pub fn properties(app: &mut EditorApp, ui: &mut egui::Ui, placed: &[PlacedTransition]) {
    let r = app.theme.roles.clone();
    let Some(first) = placed.first() else { return };
    let ids: Vec<TransitionId> = placed.iter().map(|p| p.transition.id).collect();
    let is_video = |p: &PlacedTransition| app.project.track(p.track).is_some_and(|t| t.kind == TrackKind::Video);
    // The picture's transition, if one is selected (audio only crossfades).
    let video = placed.iter().find(|p| is_video(p));
    let shown = video.unwrap_or(first).transition;
    let title = if video.is_some() { "Transition" } else { "Audio crossfade" };
    ui.label(RichText::new(title).color(r.text).font(crate::style::semibold(crate::style::TEXT_BODY)));
    ui.add_space(6.0);
    let mut kind = shown.kind;
    if video.is_some() {
        ui.horizontal(|ui| {
            crate::widgets::row_label(ui, "Type", r.text_hint);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                egui::ComboBox::from_id_salt("transition-kind").selected_text(kind.label()).show_ui(ui, |ui| {
                    for k in TransitionKind::ALL {
                        ui.selectable_value(&mut kind, k, k.label());
                    }
                });
            });
        });
    }
    if kind != shown.kind {
        app.edit("Transition type", |p| p.set_transition(&ids, kind, shown.duration));
    }
    let limit = placed.iter().map(|p| app.project.transition_limit(p.incoming)).min().unwrap_or(shown.duration);
    let frame = Time::from_frame(2, app.project.frame_rate).as_seconds();
    let mut secs = shown.duration.as_seconds();
    let mut live = None;
    ui.horizontal(|ui| {
        crate::widgets::row_label(ui, "Length", r.text_hint);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let resp = crate::widgets::field(
                ui,
                egui::DragValue::new(&mut secs)
                    .range(frame..=limit.as_seconds().max(frame))
                    .speed(0.01)
                    .fixed_decimals(2)
                    .suffix(" s"),
            );
            let resp =
                resp.on_hover_text("Total length, centred on the cut (or drag the transition's ends on the timeline)");
            if resp.changed() || resp.drag_stopped() || resp.lost_focus() {
                live = Some(!resp.dragged() && !resp.has_focus());
            }
        });
    });
    if let Some(done) = live {
        let mut p = app.project.clone();
        p.set_transition(&ids, kind, Time::from_seconds(secs));
        app.apply_live(LABEL, p, done);
    }
    ui.add_space(8.0);
    if ui.button("Remove").on_hover_text("Back to a plain cut (Delete)").clicked() {
        app.edit("Remove transition", |p| p.remove_transitions(&ids));
    }
    ui.add_space(6.0);
    let note = if video.is_some() {
        "Where a clip has no more media past the cut, its edge frame is held and its audio is silent."
    } else {
        "Both clips play across the cut, one fading out as the other fades in (equal power)."
    };
    ui.label(RichText::new(note).size(crate::style::TEXT_MICRO).color(r.text_disabled));
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{Rational, Source, SourceAudio, SourceVideo};

    fn secs(s: f64) -> Time {
        Time::from_seconds(s)
    }

    /// V1/A1: one recording cut at 10 s and 20 s. V2: another, cut at 14 s.
    fn project() -> (Project, Vec<ClipId>, Vec<ClipId>, Vec<ClipId>) {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let source = |audio: usize| Source {
            id: 0,
            path: "/a.mp4".into(),
            name: "a".into(),
            duration: secs(30.0),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: Rational::new(60, 1),
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: (0..audio)
                .map(|_| SourceAudio { stream: 1, channels: 2, sample_rate: 48000, title: None })
                .collect(),
            fingerprint: None,
        };
        let a = p.add_source(source(1));
        let b = p.add_source(source(0));
        p.append_source(a);
        p.split_all_at(secs(10.0));
        p.split_all_at(secs(20.0));
        let over = p.place_source_at(b, secs(8.0), 1)[0];
        p.split(&[over], secs(14.0));
        let ids = |p: &Project, kind, n: usize| {
            p.tracks_of(kind).nth(n).unwrap().clips.iter().map(|c| c.id).collect::<Vec<_>>()
        };
        let (v1, v2, a1) = (ids(&p, TrackKind::Video, 0), ids(&p, TrackKind::Video, 1), ids(&p, TrackKind::Audio, 0));
        (p, v1, v2, a1)
    }

    #[test]
    fn add_targets_selected_cuts_else_the_nearest_cut() {
        let (p, v1, v2, a1) = project();
        let sel = |ids: &[ClipId]| ids.iter().copied().collect::<BTreeSet<_>>();
        // Two selected neighbours (with their linked audio): the cut between them, on both tracks.
        let t = targets(&p, &sel(&[v1[0], v1[1], a1[0], a1[1]]), secs(0.0));
        assert_eq!(sel(&t), sel(&[v1[1], a1[1]]));
        // Three in a row: both cuts.
        assert_eq!(targets(&p, &sel(&v1), secs(0.0)).len(), 2);
        // One clip, or clips that don't touch: the cut nearest the playhead
        // instead, on the top video track when it is as near.
        assert_eq!(targets(&p, &sel(&[v1[0]]), secs(11.0)), vec![v1[1]]);
        assert_eq!(targets(&p, &sel(&[v1[0], v1[2]]), secs(19.0)), vec![v1[2]]);
        assert_eq!(targets(&p, &sel(&[]), secs(13.0)), vec![v2[1]]);
        assert_eq!(targets(&p, &sel(&[]), secs(12.0)), vec![v2[1]], "a tie goes to the top track");
        // No cut anywhere: nothing.
        let mut empty = Project::default();
        assert!(targets(&empty, &sel(&[]), secs(1.0)).is_empty());
        let s = empty.add_source(p.sources[0].clone());
        empty.append_source(s);
        assert!(targets(&empty, &sel(&[]), secs(1.0)).is_empty());
    }

    #[test]
    fn edge_fades_fall_back_to_the_free_edge_nearest_the_playhead() {
        let (p, v1, v2, _) = project();
        let sel = |ids: &[ClipId]| ids.iter().copied().collect::<BTreeSet<_>>();
        // V1's outer edges are free (0 s and 30 s): the clip under the playhead's
        // nearer free edge, or nothing in the middle of the track.
        assert_eq!(edge_targets(&p, &sel(&[]), secs(1.0)), vec![(v1[0], Edge::Start)]);
        // Under V2's second clip (14 s to 38 s) the top track wins; its start is a cut, so the end.
        assert_eq!(edge_targets(&p, &sel(&[]), secs(15.0)), vec![(v2[1], Edge::End)]);
        assert_eq!(edge_targets(&p, &sel(&[v1[2]]), secs(0.0)), vec![(v1[2], Edge::End)]);
        // The overlay on V2 (8 to 14 s, then 14 to 30) is the top track.
        assert_eq!(edge_targets(&p, &sel(&[]), secs(9.0)), vec![(v2[0], Edge::Start)]);
    }

    #[test]
    fn selection_shows_transitions_only_without_clips() {
        let (mut p, v1, _, _) = project();
        let ids = p.add_transition(v1[1], TransitionKind::WipeLeft, secs(0.5), true);
        assert_eq!(ids.len(), 2);
        let both: BTreeSet<ClipId> = ids.iter().copied().collect();
        assert_eq!(selected(&p, &both).len(), 2);
        let mut mixed = both.clone();
        mixed.insert(v1[0]);
        assert!(selected(&p, &mixed).is_empty());
    }

    #[test]
    fn labels_use_renderable_text() {
        // The bundled font has no arrows (see the export dialog's check).
        for k in TransitionKind::ALL {
            assert!(k.label().is_ascii(), "{}", k.label());
        }
    }
}

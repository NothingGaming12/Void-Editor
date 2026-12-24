//! Transitions in the app: which cuts **Ctrl+D** applies to, and the
//! properties panel of a selected transition.
//!
//! A transition sits on a cut between two adjacent clips of a track and is
//! drawn on the timeline as a box across the cut (drag either end to change
//! its length; see `timeline`). On video tracks it blends the two pictures
//! (dissolves, dips, wipes, pushes, slides, zooms, ...: [`TransitionKind`]); on audio tracks it is a crossfade.
//! Adding one to a video cut also crossfades the linked audio on that cut.

use crate::app::EditorApp;
use egui::RichText;
use std::collections::BTreeSet;
use void_core::{
    ClipId, Ease, Edge, PlacedTransition, Project, Time, TrackKind, Transition, TransitionGroup, TransitionId,
    TransitionKind, TransitionLook,
};

/// Height of the type list before it scrolls.
const LIST_HEIGHT: f32 = 420.0;

/// Undo label of a live edit from the panel.
const LABEL: &str = "Transition";

/// The transition types as a list grouped by [`TransitionGroup`], for a combo
/// box. Returns the one clicked.
fn kind_list(
    ui: &mut egui::Ui,
    theme: &crate::theme::Theme,
    current: Option<TransitionKind>,
) -> Option<TransitionKind> {
    let mut picked = None;
    for group in TransitionGroup::ALL {
        ui.add_space(crate::style::S4);
        crate::widgets::hint(ui, theme, group.label());
        for k in group.kinds() {
            if ui.selectable_label(current == Some(k), k.label()).clicked() {
                picked = Some(k);
            }
        }
    }
    picked
}

/// The transition types as one submenu per [`TransitionGroup`], for a context
/// menu. Returns the one clicked.
pub fn kind_menu(ui: &mut egui::Ui, current: Option<TransitionKind>) -> Option<TransitionKind> {
    let mut picked = None;
    for group in TransitionGroup::ALL {
        crate::widgets::submenu(ui, group.label(), |ui| {
            for k in group.kinds() {
                if ui.selectable_label(current == Some(k), k.label()).clicked() {
                    picked = Some(k);
                }
            }
        });
    }
    picked
}

/// The options of transition `t` that its type has: colour, soft edge, pace.
/// Returns the changed options and whether the gesture is over.
fn look_rows(
    ui: &mut egui::Ui,
    theme: &crate::theme::Theme,
    salt: &str,
    t: &Transition,
) -> Option<(TransitionLook, bool)> {
    use crate::widgets::prop_row;
    let r = &theme.roles;
    let mut look = t.look;
    let mut hit = None;
    if matches!(t.kind, TransitionKind::Unknown(_)) {
        crate::widgets::hint(ui, theme, "Made by a newer version: kept in the project and played as a plain cut.");
        return None;
    }
    if t.kind.default_color().is_some() {
        let mut c = t.color();
        if prop_row(ui, theme, "Color", |ui| crate::effects_props::swatch(ui, &format!("transition-{salt}"), &mut c)) {
            look.color = Some(c);
            hit = Some(false);
        }
    }
    if t.kind.is_wipe() {
        let mut v = look.softness.unwrap_or(0) as f32;
        let tip = "Width of the soft edge (0 = a thin edge)";
        if let Some(done) =
            crate::effects_props::slider_row(ui, r, "Softness", tip, &mut v, [0.0, 100.0, 0.0], 1.0, " %")
        {
            look.softness = Some(v.round() as u8).filter(|v| *v > 0);
            hit = Some(done);
        }
    }
    if t.kind.has_ease() {
        prop_row(ui, theme, "Pace", |ui| {
            crate::widgets::combo(("transition-ease", salt)).selected_text(t.ease().label()).show_ui(ui, |ui| {
                for e in Ease::ALL {
                    if ui.selectable_label(t.ease() == e, e.label()).clicked() {
                        look.ease = Some(e).filter(|e| *e != t.kind.default_ease());
                        hit = Some(true);
                    }
                }
            });
        });
    }
    if !t.look.is_default() {
        prop_row(ui, theme, "", |ui| {
            if crate::widgets::small_button(ui, "Reset options").on_hover_text("Back to this type's defaults").clicked()
            {
                look = TransitionLook::default();
                hit = Some(true);
            }
        });
    }
    hit.map(|done| (look, done))
}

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
        .filter(|&id| project.clip(id).is_some_and(|(t, c)| t.kind == TrackKind::Video && !c.is_synthetic()))
        .collect();
    if clips.is_empty() {
        let under = project
            .tracks_of(TrackKind::Video)
            .rev()
            .find_map(|t| t.clip_at(playhead).filter(|c| !c.is_synthetic()).map(|c| c.id));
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

    /// The default length of a new fade from / to black at a free clip edge.
    pub fn fade_length(&self) -> Time {
        Time::from_seconds(self.settings.fade_seconds.clamp(0.02, void_core::MAX_TRANSITION_SECONDS))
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
        let edges = edge_targets(&self.project, &self.selection, self.player.picture_time());
        if edges.is_empty() {
            self.status = Some("No cut or free clip edge to put a transition on".into());
            return;
        }
        let length = self.fade_length();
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
                let theme = app.theme.clone();
                crate::widgets::combo("transition-kind")
                    .selected_text(kind.label())
                    .height(LIST_HEIGHT)
                    .show_ui(ui, |ui| kind = kind_list(ui, &theme, Some(kind)).unwrap_or(kind));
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
    if video.is_some()
        && kind == shown.kind
        && let Some((look, done)) = look_rows(ui, &app.theme.clone(), "panel", &shown)
    {
        let mut p = app.project.clone();
        if p.set_transition_look(&ids, look) {
            app.apply_live(LABEL, p, done);
        } else if done {
            app.finish_live(LABEL); // a click that changed nothing
        }
    }
    ui.add_space(8.0);
    if crate::widgets::button(ui, "Remove").on_hover_text("Back to a plain cut (Delete)").clicked() {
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

/// Where a clip's start or end stands, for the properties panel.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EdgeSlot {
    /// A cut to another clip; the transition belongs to `incoming` (the clip after the cut).
    Cut { incoming: ClipId },
    /// Nothing touches this edge: a fade from or to black fits.
    Free,
    /// Neither (the inner cut of a speed ramp, text).
    Other,
}

/// What `edge` of footage clip `id` offers: a transition on its cut, a fade, or nothing.
pub fn edge_slot(project: &Project, id: ClipId, edge: Edge) -> EdgeSlot {
    let Some((track, clip)) = project.clip(id) else { return EdgeSlot::Other };
    let incoming = match edge {
        Edge::Start => project.cut_before(id).map(|_| id),
        Edge::End => track
            .clips
            .iter()
            .find(|c| c.start == clip.end() && c.id != id)
            .filter(|c| project.cut_before(c.id) == Some(id))
            .map(|c| c.id),
    };
    match incoming {
        Some(incoming) => EdgeSlot::Cut { incoming },
        None if project.edge_is_free(id, edge) => EdgeSlot::Free,
        None => EdgeSlot::Other,
    }
}

/// An edit the clip's fade / transition rows ask for.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum RowChange {
    /// Fade from or to black of the selected clips' free `edge` (seconds; 0 removes).
    Fade { edge: Edge, seconds: f64, done: bool },
    /// Pick a transition type for the cut into `incoming` (`None` removes it).
    CutKind { incoming: ClipId, kind: Option<TransitionKind> },
    /// Length of the transition into `incoming` (seconds).
    CutLength { incoming: ClipId, seconds: f64, done: bool },
    /// Options of the transition into `incoming`.
    CutLook { incoming: ClipId, look: TransitionLook, done: bool },
}

impl RowChange {
    /// Undo-step label.
    pub fn label(&self) -> &'static str {
        match self {
            RowChange::Fade { edge: Edge::Start, .. } => "Fade in",
            RowChange::Fade { edge: Edge::End, .. } => "Fade out",
            RowChange::CutKind { kind: Some(_), .. } => "Transition type",
            RowChange::CutKind { kind: None, .. } => "Remove transition",
            RowChange::CutLength { .. } | RowChange::CutLook { .. } => LABEL,
        }
    }

    /// Whether the gesture is over (a drag in progress isn't).
    pub fn done(&self) -> bool {
        match self {
            RowChange::Fade { done, .. } | RowChange::CutLength { done, .. } | RowChange::CutLook { done, .. } => *done,
            RowChange::CutKind { .. } => true,
        }
    }

    /// The project with this change applied to `clips` (the selected footage
    /// clips, for fades) and a new transition `default_len` long; `None` if
    /// nothing changes. The linked audio follows the picture, as with Ctrl+D.
    pub fn apply(&self, project: &Project, clips: &[ClipId], default_len: Time) -> Option<Project> {
        let mut p = project.clone();
        let changed = match *self {
            RowChange::Fade { edge, seconds, .. } => {
                let len = Time::from_seconds(seconds);
                clips.iter().fold(false, |any, &id| p.set_edge_fade(id, edge, len, true) | any)
            }
            RowChange::CutKind { incoming, kind } => {
                let current: Vec<TransitionId> =
                    p.clip(incoming).and_then(|(_, c)| c.transition_in).map(|t| t.id).into_iter().collect();
                let ids = p.with_linked_transitions(&current);
                match (kind, ids.is_empty()) {
                    (Some(kind), true) => !p.add_transition(incoming, kind, default_len, true).is_empty(),
                    (Some(kind), false) => {
                        let len =
                            p.clip(incoming).and_then(|(_, c)| c.transition_in).map_or(default_len, |t| t.duration);
                        p.set_transition(&ids, kind, len)
                    }
                    (None, _) => p.remove_transitions(&ids),
                }
            }
            RowChange::CutLength { incoming, seconds, .. } => {
                let t = p.clip(incoming).and_then(|(_, c)| c.transition_in)?;
                let ids = p.with_linked_transitions(&[t.id]);
                p.set_transition(&ids, t.kind, Time::from_seconds(seconds))
            }
            RowChange::CutLook { incoming, look, .. } => {
                let t = p.clip(incoming).and_then(|(_, c)| c.transition_in)?;
                let ids = p.with_linked_transitions(&[t.id]);
                p.set_transition_look(&ids, look)
            }
        };
        changed.then_some(p)
    }
}

/// A labelled number field in a property row; `Some(done)` when it changed
/// (`done` = the gesture is over).
fn live_field(ui: &mut egui::Ui, r: &crate::theme::Roles, label: &str, dv: egui::DragValue, tip: &str) -> Option<bool> {
    ui.horizontal(|ui| {
        crate::widgets::row_label(ui, label, r.text_hint);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let resp = crate::widgets::field(ui, dv).on_hover_text(tip);
            (resp.changed() || resp.drag_stopped() || resp.lost_focus()).then(|| !resp.dragged() && !resp.has_focus())
        })
        .inner
    })
    .inner
}

/// Draw the fade / transition rows of footage clip `id` and return what the
/// user changed. Each end of the clip is a fade from or to black when nothing
/// touches it, or a transition (type and length) when it is a cut.
pub fn clip_rows(ui: &mut egui::Ui, theme: &crate::theme::Theme, project: &Project, id: ClipId) -> Option<RowChange> {
    let r = &theme.roles;
    let (_, clip) = project.clip(id)?;
    let mut change = None;
    crate::widgets::section(ui, theme, "Fades and transitions")
        .on_hover_text("A free clip edge fades from or to black; a cut takes a transition. The linked audio follows.");
    for edge in [Edge::Start, Edge::End] {
        let (start, name) = (edge == Edge::Start, if edge == Edge::Start { "in" } else { "out" });
        match edge_slot(project, id, edge) {
            EdgeSlot::Other => {}
            slot => {
                let current = if start { clip.fade_in } else { clip.fade_out };
                // A fade left on an edge that has since gained a neighbour can still be cleared.
                if slot == EdgeSlot::Free || current > Time::ZERO {
                    let mut secs = current.as_seconds();
                    let max = project.edge_fade_limit(id, edge).as_seconds().max(0.0);
                    let label = if start { "Fade in" } else { "Fade out" };
                    let tip = if start { "Fade in from black (0 = none)" } else { "Fade out to black (0 = none)" };
                    let dv =
                        egui::DragValue::new(&mut secs).range(0.0..=max).speed(0.02).fixed_decimals(2).suffix(" s");
                    if let Some(done) = live_field(ui, r, label, dv, tip) {
                        change = Some(RowChange::Fade { edge, seconds: secs, done });
                    }
                }
                if let EdgeSlot::Cut { incoming } = slot {
                    let current = project.clip(incoming).and_then(|(_, c)| c.transition_in);
                    let mut kind = current.map(|t| t.kind);
                    let picked = kind;
                    ui.horizontal(|ui| {
                        crate::widgets::row_label(ui, &format!("Cut {name}"), r.text_hint);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let text = kind.map_or("None", |k| k.label());
                            let list = crate::widgets::combo(("cut-kind", id, name)).selected_text(text);
                            list.height(LIST_HEIGHT).show_ui(ui, |ui| {
                                ui.selectable_value(&mut kind, None, "None");
                                kind = kind_list(ui, theme, kind).or(kind);
                            });
                        });
                    });
                    if kind != picked {
                        change = Some(RowChange::CutKind { incoming, kind });
                    }
                    if let Some(t) = current {
                        let limit = project.transition_limit(incoming).as_seconds();
                        let frame = Time::from_frame(2, project.frame_rate).as_seconds();
                        let mut secs = t.duration.as_seconds();
                        let dv = egui::DragValue::new(&mut secs)
                            .range(frame..=limit.max(frame))
                            .speed(0.01)
                            .fixed_decimals(2)
                            .suffix(" s");
                        let tip = "Total length, centred on the cut";
                        if let Some(done) = live_field(ui, r, &format!("Length {name}"), dv, tip) {
                            change = Some(RowChange::CutLength { incoming, seconds: secs, done });
                        }
                        if let Some((look, done)) = look_rows(ui, theme, name, &t) {
                            change = Some(RowChange::CutLook { incoming, look, done });
                        }
                    }
                }
            }
        }
    }
    change
}

impl EditorApp {
    /// Apply what [`clip_rows`] reported: fades go to every selected footage
    /// clip, transitions to the one cut.
    pub fn apply_row_change(&mut self, change: RowChange) {
        let clips: Vec<ClipId> = self
            .selection
            .iter()
            .copied()
            .filter(|&id| self.project.clip(id).is_some_and(|(_, c)| c.stream == void_core::StreamRef::Video))
            .collect();
        let default = self.transition_length();
        if let Some(p) = change.apply(&self.project, &clips, default) {
            self.apply_live(change.label(), p, change.done());
        } else if change.done() {
            self.finish_live(change.label());
        }
    }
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

    #[test]
    fn edge_slots_are_cuts_free_edges_or_nothing() {
        let (p, v1, v2, _) = project();
        // V1: three clips cut at 10 s and 20 s.
        assert_eq!(edge_slot(&p, v1[0], Edge::Start), EdgeSlot::Free);
        assert_eq!(edge_slot(&p, v1[0], Edge::End), EdgeSlot::Cut { incoming: v1[1] });
        assert_eq!(edge_slot(&p, v1[1], Edge::Start), EdgeSlot::Cut { incoming: v1[1] });
        assert_eq!(edge_slot(&p, v1[1], Edge::End), EdgeSlot::Cut { incoming: v1[2] });
        assert_eq!(edge_slot(&p, v1[2], Edge::End), EdgeSlot::Free);
        assert_eq!(edge_slot(&p, v2[0], Edge::Start), EdgeSlot::Free);
        assert_eq!(edge_slot(&p, 9999, Edge::Start), EdgeSlot::Other);
    }

    #[test]
    fn fade_rows_fade_the_free_edge_and_its_audio() {
        let (p, v1, _, a1) = project();
        let change = RowChange::Fade { edge: Edge::Start, seconds: 1.0, done: true };
        let q = change.apply(&p, &[v1[0]], secs(0.5)).expect("the first edge is free");
        assert_eq!(q.clip(v1[0]).unwrap().1.fade_in, secs(1.0));
        assert_eq!(q.clip(a1[0]).unwrap().1.fade_in, secs(1.0), "the linked audio fades with it");
        // A cut edge refuses a fade; zero clears one that is there.
        assert!(change.apply(&p, &[v1[1]], secs(0.5)).is_none());
        let none = RowChange::Fade { edge: Edge::Start, seconds: 0.0, done: true };
        assert_eq!(none.apply(&q, &[v1[0]], secs(0.5)).unwrap().clip(v1[0]).unwrap().1.fade_in, Time::ZERO);
        // The end fade is limited by the other one.
        let end = RowChange::Fade { edge: Edge::End, seconds: 100.0, done: true };
        let r = end.apply(&q, &[v1[2]], secs(0.5)).unwrap();
        assert_eq!(r.clip(v1[2]).unwrap().1.fade_out, secs(10.0));
        // A drag in progress isn't an undo step yet.
        assert!(!RowChange::Fade { edge: Edge::End, seconds: 1.0, done: false }.done());
        assert_eq!(change.label(), "Fade in");
    }

    #[test]
    fn cut_rows_add_change_and_remove_a_transition_with_its_audio() {
        let (p, v1, _, a1) = project();
        let tin = |p: &Project, id| p.clip(id).unwrap().1.transition_in;
        let add = RowChange::CutKind { incoming: v1[1], kind: Some(TransitionKind::WipeLeft) };
        let q = add.apply(&p, &[], secs(0.5)).expect("a cut with room");
        assert_eq!(tin(&q, v1[1]).map(|t| (t.kind, t.duration)), Some((TransitionKind::WipeLeft, secs(0.5))));
        assert!(tin(&q, a1[1]).is_some(), "the audio crossfade comes with it");
        // Another type keeps the length; both sides follow.
        let dip = RowChange::CutKind { incoming: v1[1], kind: Some(TransitionKind::DipToBlack) };
        let r = dip.apply(&q, &[], secs(9.0)).unwrap();
        assert_eq!(tin(&r, v1[1]).map(|t| (t.kind, t.duration)), Some((TransitionKind::DipToBlack, secs(0.5))));
        assert_eq!(tin(&r, a1[1]).unwrap().duration, secs(0.5));
        // Length edits both and clamps to the room.
        let len = RowChange::CutLength { incoming: v1[1], seconds: 1.5, done: true };
        let s = len.apply(&r, &[], secs(0.5)).unwrap();
        assert_eq!((tin(&s, v1[1]).unwrap().duration, tin(&s, a1[1]).unwrap().duration), (secs(1.5), secs(1.5)));
        // "None" removes the picture's and the audio's.
        let none = RowChange::CutKind { incoming: v1[1], kind: None };
        let t = none.apply(&s, &[], secs(0.5)).unwrap();
        assert!(tin(&t, v1[1]).is_none() && tin(&t, a1[1]).is_none());
        // Nothing to remove, or no cut to put one on.
        assert!(none.apply(&p, &[], secs(0.5)).is_none());
        assert!(
            RowChange::CutKind { incoming: v1[0], kind: Some(TransitionKind::CrossDissolve) }
                .apply(&p, &[], secs(0.5))
                .is_none()
        );
        assert!(len.apply(&p, &[], secs(0.5)).is_none(), "no transition to resize");
    }

    /// The rows draw without a change until someone edits a field, and show
    /// fades on free edges and transitions on cuts.
    #[test]
    fn rows_report_nothing_until_edited() {
        let (mut p, v1, _, _) = project();
        p.add_transition(v1[1], TransitionKind::CrossDissolve, secs(0.5), true);
        let theme = crate::theme::Theme::load();
        let ctx = egui::Context::default();
        for id in v1 {
            let mut seen = Some(RowChange::CutKind { incoming: 0, kind: None });
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 600.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                seen = clip_rows(ui, &theme, &p, id);
            });
            out.textures_delta.clear();
            assert_eq!(seen, None, "clip {id}");
        }
    }
}

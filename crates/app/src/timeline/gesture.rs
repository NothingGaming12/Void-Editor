//! Gesture state: the drag in progress (kept across frames) and what it
//! produces in the current frame.

use super::*;

/// What the gesture in progress produces this frame: the edited project it
/// previews (which becomes the edit on release) and the hints drawn over
/// the rows.
#[derive(Default)]
pub(super) struct LiveGesture {
    /// The project as the gesture would leave it, drawn instead of the
    /// committed one.
    pub(super) preview: Option<Project>,
    /// Where refused clips would go: `(row, start, end)`, in the danger colour.
    pub(super) invalid_ghost: Option<Vec<(usize, Time, Time)>>,
    /// A refused zoom, blur or shake block move:
    /// `(start, end, blur lane, shake lane, blur sub-lane)`.
    pub(super) invalid_zoom: Option<(Time, Time, bool, bool, u32)>,
    /// The snap point used, drawn as a line.
    pub(super) snap_line: Option<Time>,
    /// The selection box being dragged.
    pub(super) select_box: Option<Rect>,
}

/// Tests: what one frame of a gesture produced.
#[cfg(test)]
#[derive(Clone)]
pub(super) struct LiveTrace {
    /// The previewed project (what a release now would commit).
    pub(super) preview: Option<Project>,
    /// Whether a refused position (danger colour) is drawn.
    pub(super) invalid: bool,
    /// The snap line drawn.
    pub(super) snap_line: Option<Time>,
}

#[cfg(test)]
impl LiveTrace {
    pub(super) fn of(live: &LiveGesture) -> Self {
        Self {
            preview: live.preview.clone(),
            invalid: live.invalid_ghost.is_some() || live.invalid_zoom.is_some(),
            snap_line: live.snap_line,
        }
    }
}

/// The mouse gesture in progress.
pub(super) enum Drag {
    None,
    Scrub,
    Move {
        ids: Vec<ClipId>,
        grab: Time,
        row: usize,
        kind: TrackKind,
    },
    Trim {
        clip: ClipId,
        edge: Edge,
        ripple: bool,
    },
    Fade {
        clip: ClipId,
        edge: Edge,
    },
    /// A zoom or shake block (ids share the clip id space): move it along its
    /// lane (both are one row whose blocks never overlap).
    /// `group` = every selected zoom/blur block when the grabbed one is part of
    /// a selection of several (they all move), else just `id`.
    ZoomMove {
        id: ClipId,
        grab: Time,
        group: Vec<ClipId>,
    },
    /// An edge of a zoom block; with a `group`, that edge of every block in it
    /// moves by the same amount.
    ZoomTrim {
        id: ClipId,
        edge: Edge,
        group: Vec<ClipId>,
    },
    /// A blur block (ids share the clip id space): move it along the blur
    /// lane, and up or down between its sub-lanes (alone only: a group keeps
    /// its sub-lanes).
    BlurMove {
        id: ClipId,
        grab: Time,
        group: Vec<ClipId>,
    },
    BlurTrim {
        id: ClipId,
        edge: Edge,
        group: Vec<ClipId>,
    },
    /// A selection box dragged from empty space in the zoom or blur lane:
    /// selects every block it touches (`keep` = the selection before it, kept
    /// with Shift / Ctrl).
    BoxSelect {
        from: Pos2,
        keep: Vec<ClipId>,
    },
    /// An end of a transition's box: its length, symmetric about the cut
    /// (`ids` = the transition and those of linked clips on the same cut).
    Transition {
        ids: Vec<void_core::TransitionId>,
        cut: Time,
    },
    /// The inner end of a fade box at a video clip's free edge: its length
    /// (the linked audio's fade follows).
    EdgeFade {
        clip: ClipId,
        edge: Edge,
    },
}

impl TimelineView {
    /// A primary press (where the button went down, not where the drag was
    /// recognised): selects what is under `p` and starts its gesture.
    pub(super) fn press(
        &mut self,
        cx: &FrameCtx,
        p: Pos2,
        modifiers: egui::Modifiers,
        player: &mut Player,
        selection: &mut BTreeSet<ClipId>,
    ) {
        let (base, base_layout, lanes, ruler) = (cx.base, cx.layout, cx.area.lanes, cx.area.ruler);
        let hit = if ruler.contains(p) { None } else { self.hit(base, base_layout, lanes, p) };
        let zoom = if ruler.contains(p) { None } else { self.lane_hit(base, base_layout, lanes, p) };
        let transition = if ruler.contains(p) { None } else { self.transition_hit(base, base_layout, lanes, p) };
        let fade = if ruler.contains(p) || transition.is_some() {
            None
        } else {
            self.edge_fade_hit(base, base_layout, lanes, p, true)
        };
        match hit {
            _ if transition.is_some() => {
                // Its box: select it (with the linked audio's crossfade);
                // an end drags the length.
                let (t, edge) = transition.unwrap();
                let id = t.transition.id;
                let ids = if modifiers.alt { vec![id] } else { base.with_linked_transitions(&[id]) };
                *selection = ids.iter().copied().collect();
                if edge.is_some() {
                    self.drag = Drag::Transition { ids, cut: t.cut };
                }
            }
            _ if fade.is_some() => {
                let (clip, edge) = fade.unwrap();
                *selection = base.with_links(&[clip]).into_iter().collect();
                self.drag = Drag::EdgeFade { clip, edge };
            }
            _ if zoom.is_some() => {
                let (id, edge, blur) = zoom.unwrap();
                // Pressing a selected block keeps the selection (it moves
                // or resizes with it); Shift / Ctrl add the block to it.
                if modifiers.shift || modifiers.command {
                    selection.insert(id);
                } else if !selection.contains(&id) {
                    *selection = [id].into_iter().collect();
                }
                let group = block_group(base, selection, id);
                let grab = self.time_at(lanes, p.x);
                self.drag = match (edge, blur) {
                    (Some(edge), false) => Drag::ZoomTrim { id, edge, group },
                    (None, false) => Drag::ZoomMove { id, grab, group },
                    (Some(edge), true) => Drag::BlurTrim { id, edge, group },
                    (None, true) => Drag::BlurMove { id, grab, group },
                };
            }
            Some(Hit { clip, fade: Some(edge), .. }) => {
                *selection = [clip].into_iter().collect();
                self.drag = Drag::Fade { clip, edge };
            }
            Some(Hit { clip, edge: Some(edge), .. }) => {
                *selection = base.with_ramps(&base.with_links(&[clip])).into_iter().collect();
                self.drag = Drag::Trim { clip, edge, ripple: modifiers.command };
            }
            Some(Hit { clip, row, .. }) => {
                let group = if modifiers.alt { vec![clip] } else { base.with_ramps(&base.with_links(&[clip])) };
                if !selection.contains(&clip) {
                    if !(modifiers.shift || modifiers.command) {
                        selection.clear();
                    }
                    selection.extend(group);
                }
                let kind = base.clip(clip).map(|(t, _)| t.kind).unwrap_or(TrackKind::Video);
                let ids: Vec<ClipId> = if modifiers.alt {
                    vec![clip]
                } else {
                    base.with_links(&selection.iter().copied().collect::<Vec<_>>())
                };
                self.drag = Drag::Move { ids, grab: self.time_at(lanes, p.x), row, kind };
            }
            None if lanes.contains(p) && base_layout.iter().any(|l| l.track.is_none() && l.rect.contains(p)) => {
                // Empty space in the zoom or blur lane: a selection box.
                let additive = modifiers.shift || modifiers.command;
                let keep = if additive { selection.iter().copied().collect() } else { vec![] };
                if !additive {
                    selection.clear();
                }
                self.drag = Drag::BoxSelect { from: p, keep };
            }
            None if lanes.union(ruler).contains(p) => {
                if lanes.contains(p) && !modifiers.shift {
                    selection.clear();
                }
                player.pause();
                self.drag = Drag::Scrub;
            }
            None => {}
        }
    }

    /// A click (no drag): selects what is under `p`, or seeks there.
    pub(super) fn click(
        &self,
        cx: &FrameCtx,
        p: Pos2,
        modifiers: egui::Modifiers,
        player: &mut Player,
        selection: &mut BTreeSet<ClipId>,
    ) {
        let (base, base_layout, lanes, ruler) = (cx.base, cx.layout, cx.area.lanes, cx.area.ruler);
        let hit = if ruler.contains(p) { None } else { self.hit(base, base_layout, lanes, p) };
        let zoom = if ruler.contains(p) { None } else { self.lane_hit(base, base_layout, lanes, p) };
        let transition = if ruler.contains(p) { None } else { self.transition_hit(base, base_layout, lanes, p) };
        match hit {
            _ if transition.is_some() => {
                let id = transition.unwrap().0.transition.id;
                let ids = if modifiers.alt { vec![id] } else { base.with_linked_transitions(&[id]) };
                if modifiers.shift || modifiers.command {
                    let had = selection.contains(&id);
                    for id in ids {
                        if had {
                            selection.remove(&id);
                        } else {
                            selection.insert(id);
                        }
                    }
                } else {
                    *selection = ids.into_iter().collect();
                }
            }
            _ if zoom.is_some() => {
                let id = zoom.unwrap().0;
                if modifiers.shift || modifiers.command {
                    if !selection.remove(&id) {
                        selection.insert(id);
                    }
                } else {
                    *selection = [id].into_iter().collect();
                }
            }
            Some(Hit { clip, .. }) => {
                let group = if modifiers.alt { vec![clip] } else { base.with_ramps(&base.with_links(&[clip])) };
                if modifiers.shift || modifiers.command {
                    if selection.contains(&clip) {
                        for id in group {
                            selection.remove(&id);
                        }
                    } else {
                        selection.extend(group);
                    }
                } else {
                    *selection = group.into_iter().collect();
                }
            }
            None if lanes.union(ruler).contains(p) => {
                if lanes.contains(p) && !modifiers.shift {
                    selection.clear();
                }
                player.pause();
                player.seek(self.time_at(lanes, p.x).max(Time::ZERO));
            }
            None => {}
        }
    }

    /// The primary button was released: the gesture's preview becomes one
    /// undoable edit (scrubbing and the selection box make none) and the
    /// gesture ends.
    pub(super) fn release(&mut self, base: &Project, live: &mut LiveGesture) -> Option<TimelineAction> {
        if matches!(self.drag, Drag::None) {
            return None;
        }
        let mut action = None;
        let label = match &self.drag {
            Drag::Trim { ripple: true, .. } => Some("Ripple trim"),
            Drag::Trim { .. } => Some("Trim"),
            Drag::Move { .. } => Some("Move"),
            Drag::Fade { .. } => Some("Fade"),
            Drag::ZoomMove { group, .. } | Drag::BlurMove { group, .. } if group.len() > 1 => Some("Move blocks"),
            Drag::ZoomTrim { group, .. } | Drag::BlurTrim { group, .. } if group.len() > 1 => Some("Resize blocks"),
            Drag::ZoomMove { id, .. } if base.shake(*id).is_some() => Some("Move shake"),
            Drag::ZoomTrim { id, .. } if base.shake(*id).is_some() => Some("Resize shake"),
            Drag::ZoomMove { .. } => Some("Move zoom"),
            Drag::ZoomTrim { .. } => Some("Resize zoom"),
            Drag::BlurMove { .. } => Some("Move blur"),
            Drag::BlurTrim { .. } => Some("Resize blur"),
            Drag::Transition { .. } => Some("Transition length"),
            Drag::EdgeFade { .. } => Some("Fade length"),
            _ => None,
        };
        // Clone, not take: this frame still draws the preview (a cheap
        // copy-on-write clone), so the item never shows at its old place
        // between the release and the edit landing.
        if let (Some(label), Some(edited)) = (label, live.preview.clone()) {
            action = Some(TimelineAction::Edit(label, edited));
        }
        self.drag = Drag::None;
        action
    }
}

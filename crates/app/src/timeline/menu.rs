//! The right-click menu on a cut, a transition or a free clip edge: add,
//! change or remove a transition, or a fade from / to black.

use super::*;

/// What a right-click on the timeline was on.
#[derive(Copy, Clone)]
pub(super) enum CutMenu {
    /// A cut that can take a transition (its incoming clip).
    Cut(ClipId),
    Transition(void_core::TransitionId),
    /// A free edge of a video clip: fade from or to black.
    Edge(ClipId, Edge),
}

impl TimelineView {
    /// Opens the menu for what was right-clicked and shows it while open;
    /// returns the edit picked in it.
    pub(super) fn cut_menu(
        &mut self,
        cx: &FrameCtx,
        resp: &egui::Response,
        selection: &mut BTreeSet<ClipId>,
    ) -> Option<TimelineAction> {
        let r = &cx.theme.roles;
        let (base, base_layout, lanes) = (cx.base, cx.layout, cx.area.lanes);
        let mut action = None;
        if resp.secondary_clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            self.menu = match self.transition_hit(base, base_layout, lanes, p) {
                Some((t, _)) => Some(CutMenu::Transition(t.transition.id)),
                None if self.edge_fade_hit(base, base_layout, lanes, p, false).is_some() => {
                    self.edge_fade_hit(base, base_layout, lanes, p, false).map(|(clip, edge)| CutMenu::Edge(clip, edge))
                }
                None => self.hit(base, base_layout, lanes, p).and_then(|h| {
                    let edge = h.edge?;
                    if base.edge_is_free(h.clip, edge) {
                        return Some(CutMenu::Edge(h.clip, edge));
                    }
                    let cut = match edge {
                        Edge::Start => h.clip,
                        // The clip starting where this one ends.
                        Edge::End => {
                            let (track, c) = base.clip(h.clip)?;
                            track.clips.iter().find(|n| n.start == c.end())?.id
                        }
                    };
                    base.cut_before(cut).map(|_| CutMenu::Cut(cut))
                }),
            };
        }
        if let Some(target) = self.menu {
            let length = self.transition_length;
            let fade_length = self.fade_length;
            resp.context_menu(|ui| {
                if let CutMenu::Edge(clip, edge) = target {
                    // A free edge: fade from black at the start, to black at the end.
                    let (label, current) = match (edge, base.clip(clip)) {
                        (Edge::Start, Some((_, c))) => ("Fade in from black", c.fade_in),
                        (Edge::End, Some((_, c))) => ("Fade out to black", c.fade_out),
                        _ => return,
                    };
                    let on = current > Time::ZERO;
                    if ui.selectable_label(on, label).clicked() {
                        let mut edited = base.clone();
                        if edited.set_edge_fade(clip, edge, fade_length, true) {
                            *selection = base.with_links(&[clip]).into_iter().collect();
                            action = Some(TimelineAction::Edit("Add fade", edited));
                        }
                        ui.close();
                    }
                    if on {
                        ui.separator();
                        if crate::widgets::button(ui, RichText::new("Remove").color(r.danger)).clicked() {
                            let mut edited = base.clone();
                            if edited.set_edge_fade(clip, edge, Time::ZERO, true) {
                                action = Some(TimelineAction::Edit("Remove fade", edited));
                            }
                            ui.close();
                        }
                    }
                    return;
                }
                let (ids, current) = match target {
                    CutMenu::Cut(_) | CutMenu::Edge(..) => (vec![], None),
                    CutMenu::Transition(id) => {
                        (base.with_linked_transitions(&[id]), base.transition(id).map(|t| t.transition))
                    }
                };
                ui.label(
                    RichText::new(if current.is_some() { "Transition" } else { "Add transition" }).color(r.text_hint),
                );
                for kind in void_core::TransitionKind::ALL {
                    let on = current.is_some_and(|t| t.kind == kind);
                    if ui.selectable_label(on, kind.label()).clicked() {
                        let mut edited = base.clone();
                        let changed = match (target, current) {
                            (CutMenu::Edge(..), _) => false,
                            (CutMenu::Cut(clip), _) => {
                                let added = edited.add_transition(clip, kind, length, true);
                                *selection = added.iter().copied().collect();
                                !added.is_empty()
                            }
                            (_, Some(t)) => edited.set_transition(&ids, kind, t.duration),
                            _ => false,
                        };
                        if changed {
                            let label = if current.is_some() { "Transition type" } else { "Add transition" };
                            action = Some(TimelineAction::Edit(label, edited));
                        }
                        ui.close();
                    }
                }
                if current.is_some() {
                    ui.separator();
                    if crate::widgets::button(ui, RichText::new("Remove").color(r.danger)).clicked() {
                        let mut edited = base.clone();
                        if edited.remove_transitions(&ids) {
                            action = Some(TimelineAction::Edit("Remove transition", edited));
                        }
                        ui.close();
                    }
                }
            });
        }
        action
    }
}

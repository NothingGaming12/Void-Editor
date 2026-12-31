//! Timeline edit operations.
//!
//! All edits keep linked clips (a video clip and its audio streams) in sync:
//! callers pass clip ids and the operations expand them to their link groups
//! unless told otherwise. Ripple edits shift clips on **all** tracks after the
//! edit point (sync-lock semantics), so overlays and sound effects stay aligned
//! with the footage. A ripple that would make clips collide is reduced to the
//! largest amount that fits.

use crate::Time;
use crate::project::{Clip, ClipId, LinkId, Project, SourceId, Speed, StreamRef, TrackId, VideoKind};
use crate::text::TextAnim;
use std::collections::{BTreeSet, HashMap};

/// "No source limit" for stills: far beyond any timeline (≈ 1.5 years).
const UNLIMITED: Time = Time(1 << 55);

/// `source_in` after the head of `c` grew by `grow`. Media clips stop at the
/// start of their file; a text clip's `source_in` is the clip time its word
/// timings are measured in (see `TextClip::words`), which may go below zero.
fn shift_anchor(c: &Clip, grow: Time) -> Time {
    let moved = c.source_in - c.speed.source_span(grow);
    if c.is_synthetic() { moved } else { moved.max(Time::ZERO) }
}

/// Which end of a clip.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
}

impl Project {
    /// Whether two clips of one track lie on each other: an edit that ends so is undone.
    pub(crate) fn overlaps(&self) -> bool {
        self.tracks.iter().any(|t| t.clips.windows(2).any(|w| w[1].start < w[0].end()))
    }

    fn one_frame(&self) -> Time {
        Time::from_frame(1, self.frame_rate)
    }

    /// `ids` plus every clip linked to any of them.
    pub fn with_links(&self, ids: &[ClipId]) -> Vec<ClipId> {
        let links: BTreeSet<LinkId> = ids.iter().filter_map(|&id| self.clip(id)?.1.link).collect();
        let mut out: BTreeSet<ClipId> = ids.iter().copied().collect();
        for t in &self.tracks {
            out.extend(t.clips.iter().filter(|c| c.link.is_some_and(|l| links.contains(&l))).map(|c| c.id));
        }
        out.into_iter().collect()
    }

    /// Sorted, de-duplicated clip edges (for jumping between edit points).
    pub fn edit_points(&self) -> Vec<Time> {
        let set: BTreeSet<Time> =
            self.tracks.iter().flat_map(|t| t.clips.iter().flat_map(|c| [c.start, c.end()])).collect();
        set.into_iter().collect()
    }

    pub(crate) fn clip_mut(&mut self, id: ClipId) -> Option<&mut Clip> {
        self.tracks.iter_mut().find_map(|t| t.clips.iter_mut().find(|c| c.id == id))
    }

    fn track_of(&self, id: ClipId) -> Option<TrackId> {
        self.clip(id).map(|(t, _)| t.id)
    }

    /// Timeline length the source can fill from `clip.source_in` at the
    /// clip's speed (unlimited for stills).
    fn source_remaining(&self, clip: &Clip) -> Time {
        if self.is_still(clip) {
            return UNLIMITED;
        }
        if clip.reverse {
            // The tail grows towards the start of the file; `source_in` moves
            // down with it, so the most it can play is everything below the
            // top of its range.
            return clip.speed.timeline_span(clip.source_end());
        }
        let end = self.source(clip.source).map_or(clip.source_end(), |s| s.duration);
        clip.speed.timeline_span(end - clip.source_in)
    }

    /// How much the head of `clip` can grow earlier (timeline length): a
    /// forward clip down to the start of its file, a reversed one up to the
    /// end of it (its head plays the top of the range).
    fn head_room(&self, clip: &Clip) -> Time {
        if self.is_still(clip) {
            return UNLIMITED;
        }
        if clip.reverse {
            let end = self.source(clip.source).map_or(clip.source_end(), |s| s.duration);
            return clip.speed.timeline_span((end - clip.source_end()).max(Time::ZERO));
        }
        clip.speed.timeline_span(clip.source_in)
    }

    /// A clip of a still image or a text clip: any length, no source position.
    pub fn is_still(&self, clip: &Clip) -> bool {
        clip.is_synthetic()
            || self.source(clip.source).and_then(|s| s.video.as_ref()).is_some_and(|v| v.kind == VideoKind::Still)
    }

    /// Split the given clips (and their links) at `at`. Clips not spanning `at`
    /// stay whole: a linked one that lies after the cut (a sound that starts
    /// later than its picture) goes with the right half, one before it stays
    /// with the left. Returns the ids of the new right-hand halves.
    pub fn split(&mut self, ids: &[ClipId], at: Time) -> Vec<ClipId> {
        let ids = self.with_links(ids);
        let mut new_links: HashMap<LinkId, LinkId> = HashMap::new();
        let mut created = vec![];
        for id in ids {
            let Some((track, clip)) = self.clip(id).map(|(t, c)| (t.id, c.clone())) else { continue };
            if !(clip.start < at && at < clip.end()) {
                continue;
            }
            let right_link = clip.link.map(|l| *new_links.entry(l).or_insert_with(|| self.next_id()));
            // A reversed clip plays its range top down: the right half keeps
            // the bottom of the range, the left half the top.
            let left_in = clip.source_end() - clip.speed.source_span(at - clip.start);
            let right = Clip {
                id: self.next_id(),
                start: at,
                source_in: if clip.reverse { clip.source_in } else { clip.source_time(at) },
                duration: clip.end() - at,
                link: right_link,
                // The cut point gets no fade; each half keeps its outer fade.
                fade_in: Time::ZERO,
                fade_out: clip.fade_out.min(clip.end() - at),
                // The new cut has no transition; the left half keeps the one into it.
                transition_in: None,
                ..clip
            };
            let left = self.clip_mut(id).unwrap();
            if let Some(t) = left.text.as_mut() {
                t.anim_out = TextAnim::NONE; // the first half keeps the In
            }
            if let Some(s) = left.shape.as_mut() {
                s.anim_out = TextAnim::NONE;
            }
            if clip.reverse {
                left.source_in = left_in;
            }
            left.duration = at - clip.start;
            left.fade_out = Time::ZERO;
            left.fade_in = left.fade_in.min(left.duration);
            let mut right = right;
            if let Some(t) = right.text.as_mut() {
                t.anim_in = TextAnim::NONE; // the second half keeps the Out
            }
            if let Some(s) = right.shape.as_mut() {
                s.anim_in = TextAnim::NONE;
            }
            created.push(right.id);
            self.track_mut(track).unwrap().insert(right);
        }
        if !new_links.is_empty() {
            for t in &mut self.tracks {
                let after = |c: &Clip| c.start >= at && c.link.is_some_and(|l| new_links.contains_key(&l));
                if t.clips.iter().any(after) {
                    for c in t.clips.iter_mut().filter(|c| after(c)) {
                        c.link = c.link.and_then(|l| new_links.get(&l).copied());
                    }
                }
            }
        }
        self.fit_transitions();
        created
    }

    /// Freeze frame: hold the picture of video clip `id` at `at` for `hold`.
    ///
    /// The clip (and its linked audio) is split at `at`, everything from `at`
    /// on is rippled `hold` later on every track (markers, zoom and blur
    /// blocks too), and an ordinary clip of `still` (an image of the frame:
    /// see `engine::export::render_frame`) fills the gap on the clip's own
    /// track. The still keeps the clip's transform, crop and chroma key so it
    /// looks like the frame it replaces. The linked audio is split, not
    /// extended, so the hold is silent; other audio tracks play on. At the
    /// clip's first frame there is no split: the hold goes in front of it.
    /// Returns the new clip, or `None` (nothing changes) for text, still and
    /// audio clips, a time outside the clip or a hold under a frame.
    pub fn freeze_frame(&mut self, id: ClipId, at: Time, hold: Time, still: SourceId) -> Option<ClipId> {
        let (track, clip) = self.clip(id).map(|(t, c)| (t.id, c.clone()))?;
        if clip.stream != StreamRef::Video || self.is_still(&clip) || !clip.contains(at) || hold < self.one_frame() {
            return None;
        }
        self.source(still)?;
        let mut work = self.clone();
        if at > clip.start {
            work.split(&[id], at);
        }
        work.shift_after(at, hold, &[]);
        let frozen = Clip {
            id: work.next_id(),
            source: still,
            start: at,
            source_in: Time::ZERO,
            duration: hold,
            link: None,
            fade_in: Time::ZERO,
            fade_out: Time::ZERO,
            speed: Speed::NORMAL,
            keep_pitch: true,
            reverse: false,
            transition_in: None,
            ..clip
        };
        let new = frozen.id;
        work.track_mut(track)?.insert(frozen);
        if work.overlaps() && !self.overlaps() {
            return None; // linked clips from before `at` had to move along, into the hold
        }
        work.fit_transitions();
        *self = work;
        Some(new)
    }

    /// Split every clip under `at` on every track.
    pub fn split_all_at(&mut self, at: Time) -> Vec<ClipId> {
        let ids: Vec<ClipId> = self.tracks.iter().filter_map(|t| t.clip_at(at)).map(|c| c.id).collect();
        self.split(&ids, at)
    }

    /// Remove clips, leaving gaps (does not expand links; use [`Self::with_links`]).
    pub fn delete(&mut self, ids: &[ClipId]) {
        for t in &mut self.tracks {
            // A transition goes with either of its clips (also when the gap
            // is rippled shut afterwards and another clip becomes the neighbour).
            for i in 1..t.clips.len() {
                if ids.contains(&t.clips[i - 1].id) {
                    t.clips[i].transition_in = None;
                }
            }
            t.clips.retain(|c| !ids.contains(&c.id));
        }
        self.fit_transitions();
    }

    /// Remove clips (and their links) and close the gaps they leave.
    pub fn ripple_delete(&mut self, ids: &[ClipId]) {
        let ids = self.with_links(ids);
        // Group spans; process latest first so earlier shifts don't disturb later ones.
        let mut spans: Vec<(Time, Time)> =
            ids.iter().filter_map(|&id| self.clip(id)).map(|(_, c)| (c.start, c.end())).collect();
        self.delete(&ids);
        spans.sort();
        let merged = merge_spans(spans);
        for (start, end) in merged.into_iter().rev() {
            self.shift_after(end, start - end, &[]);
        }
    }

    /// Cut time ranges out of the whole timeline and close the gaps: the
    /// "remove silence" edit.
    ///
    /// For each range (latest first, so earlier times stay valid) every track
    /// is split at both ends, everything inside is removed (linked clips,
    /// text, other tracks: it is sync-locked like a ripple delete), and all
    /// later clips, zoom, blur and shake blocks and markers shift left by its length
    /// through [`Self::shift_after`]. Zoom and blur blocks wholly inside a
    /// range go with it (shake blocks too); markers inside move to its start. Overlapping or
    /// touching ranges are merged first. Returns the total time removed.
    pub fn ripple_cut(&mut self, ranges: &[(Time, Time)]) -> Time {
        let mut sorted: Vec<(Time, Time)> = ranges.iter().copied().filter(|(a, b)| b > a).collect();
        sorted.sort();
        let mut removed = Time::ZERO;
        for (a, b) in merge_spans(sorted).into_iter().rev() {
            let b = b.min(self.duration());
            if b <= a {
                continue;
            }
            self.split_all_at(b);
            self.split_all_at(a);
            let inside: Vec<ClipId> = self
                .tracks
                .iter()
                .flat_map(|t| &t.clips)
                .filter(|c| c.start >= a && c.end() <= b)
                .map(|c| c.id)
                .collect();
            self.delete(&inside);
            self.delete_blocks_within(a, b);
            for m in self.markers.iter_mut().filter(|m| m.time > a && m.time < b) {
                m.time = a;
            }
            self.fit_markers();
            self.shift_after(b, a - b, &[]);
            removed += b - a;
        }
        removed
    }

    /// Shift every clip starting at or after `from` by `delta` on all tracks,
    /// skipping `exclude`, together with the linked clips that play with them
    /// ([`Self::movers`]). A leftward shift is reduced so nothing collides.
    /// Returns the delta applied.
    pub fn shift_after(&mut self, from: Time, delta: Time, exclude: &[ClipId]) -> Time {
        let delta = if delta < Time::ZERO { -self.max_left_shift(from, exclude).min(-delta) } else { delta };
        if delta == Time::ZERO {
            return delta;
        }
        let first = self.movers(from, exclude);
        for (t, first) in self.tracks.iter_mut().zip(first) {
            let Some(first) = first else { continue };
            for c in t.clips.iter_mut().filter(|c| c.start >= first && !exclude.contains(&c.id)) {
                c.start += delta;
            }
            t.clips.sort_by_key(|c| c.start);
        }
        self.shift_blocks(from, delta);
        self.shift_markers(from, delta);
        delta
    }

    /// Which clips a ripple from `from` moves: per track, the start of the
    /// first one (it and everything after it move). That is everything from
    /// `from` on, and the linked clips that started before it but play along
    /// with one that moves: a sound that leads its picture stays with it.
    fn movers(&self, from: Time, exclude: &[ClipId]) -> Vec<Option<Time>> {
        let free = |c: &&Clip| !exclude.contains(&c.id);
        let first_from =
            |t: &crate::Track, at: Time| t.clips.iter().filter(free).map(|c| c.start).filter(|&s| s >= at).min();
        let mut first: Vec<Option<Time>> = self.tracks.iter().map(|t| first_from(t, from)).collect();
        let crosses = |c: &Clip| c.link.is_some() && c.start < from && c.end() > from;
        if !self.tracks.iter().any(|t| t.clips.iter().filter(free).any(crosses)) {
            return first; // nearly always: nothing before `from` plays along with what moves
        }
        let mut linked: HashMap<LinkId, Vec<(usize, Time, Time)>> = HashMap::new();
        for (i, t) in self.tracks.iter().enumerate() {
            for c in t.clips.iter().filter(free) {
                if let Some(l) = c.link {
                    linked.entry(l).or_default().push((i, c.start, c.end()));
                }
            }
        }
        linked.retain(|_, g| g.len() > 1);
        // One that joins takes along what is after it on its track, and that its own partners.
        loop {
            let mut grown = false;
            for g in linked.values() {
                for &(i, start, end) in g {
                    let moves = |t: usize, s: Time| first[t].is_some_and(|f| s >= f);
                    if !moves(i, start) && g.iter().any(|&(t, s, e)| s < end && e > start && moves(t, s)) {
                        first[i] = Some(start);
                        grown = true;
                    }
                }
            }
            if !grown {
                return first;
            }
        }
    }

    /// How far clips at/after `from` can move left without colliding.
    fn max_left_shift(&self, from: Time, exclude: &[ClipId]) -> Time {
        let mut allowed = from; // never before zero
        for (t, first) in self.tracks.iter().zip(self.movers(from, exclude)) {
            let Some(first) = first else { continue };
            // Excluded clips (the ones being edited) neither move nor block.
            let blocker_end = t
                .clips
                .iter()
                .filter(|c| c.start < first && !exclude.contains(&c.id))
                .map(|c| c.end())
                .max()
                .unwrap_or(Time::ZERO);
            allowed = allowed.min(first - blocker_end.min(first));
        }
        allowed.max(Time::ZERO)
    }

    /// Trim `edge` of clip `id` (and its links) toward timeline time `to`.
    ///
    /// Normal trim is limited by neighbours and source media. A ripple trim
    /// shifts everything after the clip instead, so no gap opens or closes:
    /// the clip's start stays put and later clips move by the length change.
    /// Returns the applied change in clip length (positive = longer).
    pub fn trim(&mut self, id: ClipId, edge: Edge, to: Time, ripple: bool) -> Time {
        let Some((_, clip)) = self.clip(id) else { return Time::ZERO };
        let clip = clip.clone();
        let mut group = self.with_links(&[id]);
        if ripple {
            // A linked clip dragged away to another time is one of the others.
            group = self.playing_along(id, &group);
        }
        let frame = self.one_frame();
        // Requested change in length.
        let mut grow = match edge {
            Edge::End => to - clip.end(),
            Edge::Start => clip.start - to,
        };
        // Clamp so every group member stays valid.
        for &gid in &group {
            let Some((track, c)) = self.clip(gid) else { continue };
            // Keep at least one frame (of a piece shorter than that, all of it).
            let min_grow = (frame - c.duration).min(Time::ZERO);
            let max_grow = match edge {
                Edge::End => {
                    let mut m = self.source_remaining(c) - c.duration;
                    if !ripple {
                        let next = track.clips.iter().filter(|o| o.start >= c.end()).map(|o| o.start).min();
                        if let Some(n) = next {
                            m = m.min(n - c.end());
                        }
                    }
                    m
                }
                Edge::Start => {
                    let mut m = self.head_room(c);
                    if !ripple {
                        let prev =
                            track.clips.iter().filter(|o| o.end() <= c.start && o.id != gid).map(|o| o.end()).max();
                        m = m.min(c.start - prev.unwrap_or(Time::ZERO));
                    }
                    m
                }
            };
            grow = grow.clamp(min_grow, max_grow.max(min_grow));
        }
        // What a ripple moves starts at the first end of the group: with a
        // sound that ends after its picture, the next picture follows this one
        // and has to move with it (and with its own sound).
        let first_end = |p: &Self| group.iter().filter_map(|&g| p.clip(g)).map(|(_, c)| c.end()).min();
        let old_end = first_end(self).unwrap_or(clip.end());
        if ripple && grow < Time::ZERO {
            // Later clips must be able to move left by the full amount.
            grow = grow.max(-self.max_left_shift(old_end, &group));
        }
        if grow == Time::ZERO {
            return grow;
        }
        let before = ripple.then(|| self.clone());
        for &gid in &group {
            let still = self.clip(gid).is_some_and(|(_, c)| self.is_still(c));
            let c = self.clip_mut(gid).unwrap();
            match (edge, ripple) {
                // A reversed clip's tail is the bottom of its range, so growing
                // it lowers `source_in`; its head is the top, which just rises.
                (Edge::End, _) => {
                    c.duration += grow;
                    if c.reverse {
                        c.source_in = (c.source_in - c.speed.source_span(grow)).max(Time::ZERO);
                    }
                }
                // Ripple start: content trimmed at the head, clip start stays.
                (Edge::Start, true) => {
                    if !c.reverse {
                        c.source_in = shift_anchor(c, grow);
                    }
                    c.duration += grow;
                }
                (Edge::Start, false) => {
                    c.start -= grow;
                    if !c.reverse {
                        c.source_in = shift_anchor(c, grow);
                    }
                    c.duration += grow;
                }
            }
            if still && !c.is_synthetic() {
                c.source_in = Time::ZERO; // a still has no position to keep
            }
        }
        if ripple {
            self.shift_after(old_end, grow, &group);
        }
        for &gid in &group {
            if let Some(c) = self.clip_mut(gid) {
                clamp_fades(c);
            }
        }
        for t in &mut self.tracks {
            t.clips.sort_by_key(|c| c.start);
        }
        // (A linked clip before the group that has to move along may have no room.)
        if let Some(before) = before.filter(|b| self.overlaps() && !b.overlaps()) {
            *self = before;
            return Time::ZERO;
        }
        self.fit_transitions();
        grow
    }

    /// Set the playback speed of `ids` and their links. Each clip keeps its
    /// start and the source range it plays, so its timeline length becomes
    /// `source range / speed` (at least one frame); clips after it ripple by
    /// the change on all tracks (sync-lock, like ripple trims). Stills have no
    /// speed and are skipped. Returns false (changing nothing) if nothing
    /// changed or the result would overlap.
    pub fn set_speed(&mut self, ids: &[ClipId], speed: Speed) -> bool {
        let speed = speed.checked();
        let frame = self.one_frame();
        let mut next = self.clone();
        let mut done: BTreeSet<ClipId> = BTreeSet::new();
        let mut changed = false;
        // The clips asked for before their links: they lead their groups.
        let all: Vec<ClipId> = ids.iter().copied().chain(self.with_links(ids)).collect();
        for id in all {
            if done.contains(&id) || next.clip(id).is_none_or(|(_, c)| next.is_still(c)) {
                continue;
            }
            // Linked clips dragged apart are changed one after the other.
            let linked: Vec<ClipId> = next
                .with_links(&[id])
                .into_iter()
                .filter(|g| !done.contains(g) && next.clip(*g).is_some_and(|(_, c)| !next.is_still(c)))
                .collect();
            let group = next.playing_along(id, &linked);
            done.extend(&group);
            // Parts that start at different times (a sound that leads its
            // picture) keep playing together: their distance changes with the
            // speed too. The one that keeps its place is the one that leaves
            // the others no earlier than they were, so nothing before is hit.
            let parts: Vec<Clip> = group.iter().filter_map(|&g| next.clip(g)).map(|(_, c)| c.clone()).collect();
            let old = parts[0].speed;
            let starts = parts.iter().map(|c| c.start);
            let old_end = parts.iter().map(|c| c.end()).min().unwrap();
            let anchor = if speed.as_f64() > old.as_f64() { starts.max() } else { starts.min() }.unwrap();
            for &g in &group {
                let c = next.clip_mut(g).unwrap();
                if c.speed == speed {
                    continue;
                }
                if c.speed == old {
                    let apart = Time((c.start.0 - anchor.0).abs());
                    let apart = speed.timeline_span(old.source_span(apart));
                    c.start = if c.start < anchor { anchor - apart } else { anchor + apart };
                }
                let (from, span) = (c.source_end(), c.source_end() - c.source_in);
                c.speed = speed;
                c.duration = speed.timeline_span(span).max(frame);
                if c.reverse && c.source_end() > from {
                    // One frame plays more of the file now: from the same end.
                    c.source_in = (c.source_in + from - c.source_end()).max(Time::ZERO);
                }
                clamp_fades(c);
                changed = true;
            }
            // Later clips keep their distance to the part that needs the most room.
            let ends = parts.iter().filter_map(|c| Some(next.clip(c.id)?.1.end() - c.end()));
            let delta = ends.max().unwrap_or(Time::ZERO);
            if delta != Time::ZERO {
                next.shift_after(old_end, delta, &group);
            }
            for t in &mut next.tracks {
                t.clips.sort_by_key(|c| c.start);
            }
        }
        if !changed || next.overlaps() {
            return false;
        }
        *self = next;
        self.fit_transitions();
        true
    }

    /// Play `ids` (and their links) backwards or forwards again. The source
    /// ranges stay; only the direction changes. Text and stills have nothing
    /// to reverse and are skipped.
    ///
    /// Linked clips that play together turn round as one: a sound that led its
    /// picture by a second now ends a second after it, so what was heard with
    /// a picture still is. The picture keeps its place, unless its sound needs
    /// the room of a clip before it: then the group and everything after it
    /// move later. Clips after it make room too (on all tracks, as after a
    /// speed change). Returns whether anything changed; nothing does when a
    /// clip between two parts of the group leaves no room.
    pub fn set_reverse(&mut self, ids: &[ClipId], reverse: bool) -> bool {
        let all = self.with_links(ids);
        let mut next = self.clone();
        let mut changed = next.reverse_ramps(&all, reverse);
        let mut done: BTreeSet<ClipId> = BTreeSet::new();
        for &id in &all {
            let turns = |p: &Self, id: ClipId| {
                p.clip(id).is_some_and(|(_, c)| c.ramp.is_none() && c.reverse != reverse && !p.is_still(c))
            };
            if done.contains(&id) || !turns(&next, id) {
                continue;
            }
            let linked: Vec<ClipId> = next.with_links(&[id]).into_iter().filter(|&g| turns(&next, g)).collect();
            let group = next.playing_along(id, &linked);
            done.extend(&group);
            if !next.turn_round(&group) {
                return false;
            }
            changed = true;
        }
        if changed {
            next.fit_transitions();
            *self = next;
        }
        changed
    }

    /// Those of `group` that play along with `id`, directly or through another
    /// one (a picture and two sounds that only it overlaps), `id` among them.
    fn playing_along(&self, id: ClipId, group: &[ClipId]) -> Vec<ClipId> {
        let mut rest: Vec<(ClipId, Time, Time)> =
            group.iter().filter_map(|&g| self.clip(g)).map(|(_, c)| (c.id, c.start, c.end())).collect();
        rest.sort_by_key(|&(_, start, _)| start);
        // Runs of clips without a gap between them.
        let mut runs: Vec<(Time, Vec<ClipId>)> = vec![];
        for (g, start, end) in rest {
            match runs.last_mut() {
                Some((to, run)) if start < *to => {
                    *to = (*to).max(end);
                    run.push(g);
                }
                _ => runs.push((end, vec![g])),
            }
        }
        runs.into_iter().map(|(_, run)| run).find(|run| run.contains(&id)).unwrap_or_else(|| vec![id])
    }

    /// Turn the direction of `group` (linked clips that play together) round
    /// as one, mirrored about its picture; see [`Self::set_reverse`]. False if
    /// the clips do not fit; the project is then half changed.
    fn turn_round(&mut self, group: &[ClipId]) -> bool {
        /// Ends that differ by rounding only: the clip stays where it is.
        const ROUNDING: i64 = crate::time::TICKS_PER_SECOND / 1000;
        let parts: Vec<(TrackId, Clip)> =
            group.iter().filter_map(|&g| self.clip(g)).map(|(t, c)| (t.id, c.clone())).collect();
        let Some(axis) = parts.iter().find(|(_, c)| c.stream == StreamRef::Video).or(parts.first()) else {
            return true;
        };
        // Parts on one track change places: another clip between them would have to jump.
        for (track, first) in &parts {
            let on = || parts.iter().filter(|(t, _)| t == track).map(|(_, c)| c);
            let last = on().map(Clip::end).max().unwrap_or(first.end());
            let foreign = |c: &Clip| c.start >= first.end() && c.end() <= last && !group.contains(&c.id);
            if self.track(*track).is_some_and(|t| t.clips.iter().any(foreign)) {
                return false;
            }
        }
        let around = axis.1.start + axis.1.end();
        let place = |c: &Clip| {
            let at = around - c.end();
            if (at - c.start).0.abs() <= ROUNDING { c.start } else { at }
        };
        // Whole frames, so that what moves stays on the frame grid.
        let fps = self.frame_rate;
        let frames = |t: Time| {
            let n = t.to_frame(fps);
            if Time::from_frame(n, fps) < t { Time::from_frame(n + 1, fps) } else { Time::from_frame(n, fps) }
        };

        // What is before the group on its tracks stays: it may push the group later.
        let mut later = Time::ZERO;
        for (track, c) in &parts {
            let mine = |o: &&Clip| !group.contains(&o.id);
            let before = self.track(*track).into_iter().flat_map(|t| t.clips.iter());
            let before = before.filter(mine).filter(|o| o.end() <= c.start).map(Clip::end).max().unwrap_or(Time::ZERO);
            later = later.max(before - place(c));
        }
        let later = frames(later);
        if later > Time::ZERO {
            let from = parts.iter().map(|(_, c)| c.start).max().unwrap_or(Time::ZERO);
            self.shift_after(from, later, group);
        }
        for (_, c) in &parts {
            let at = place(c) + later;
            if let Some(c) = self.clip_mut(c.id) {
                c.start = at;
                c.reverse = !c.reverse;
            }
        }
        for t in &mut self.tracks {
            if t.clips.windows(2).any(|w| w[1].start < w[0].start) {
                t.clips.sort_by_key(|c| c.start);
            }
        }
        // What is after it makes room.
        let mut room = Time::ZERO;
        let mut from: Option<Time> = None;
        for (track, old) in &parts {
            let Some((_, new)) = self.clip(old.id) else { continue };
            let after = self.track(*track).into_iter().flat_map(|t| t.clips.iter());
            // (Those after its old place: `later` moved them no less than the group.)
            let next = after.filter(|o| !group.contains(&o.id) && o.start >= old.end()).map(|o| o.start).min();
            if let Some(next) = next.filter(|&n| n < new.end()) {
                room = room.max(new.end() - next);
                from = Some(from.map_or(next, |f| f.min(next)));
            }
        }
        if let Some(from) = from {
            self.shift_after(from, frames(room), group);
        }
        !self.overlaps()
    }

    /// Turn the speed ramps among `ids`, each as a whole (see `set_ramp_reverse`).
    fn reverse_ramps(&mut self, ids: &[ClipId], reverse: bool) -> bool {
        let ramps: BTreeSet<crate::RampId> = ids.iter().filter_map(|&id| self.clip(id)?.1.ramp).collect();
        let mut changed = false;
        for r in ramps {
            changed |= self.set_ramp_reverse(r, reverse).is_ok();
        }
        changed
    }

    /// Like [`Self::set_reverse`] for exactly `ids`, without their links (a
    /// picture reversed under forward audio, or the other way round).
    pub fn set_reverse_only(&mut self, ids: &[ClipId], reverse: bool) -> bool {
        let mut changed = self.reverse_ramps(ids, reverse);
        let ids: Vec<ClipId> =
            ids.iter().copied().filter(|&id| self.clip(id).is_some_and(|(_, c)| c.ramp.is_none())).collect();
        for &id in &ids {
            if self.clip(id).is_some_and(|(_, c)| self.is_still(c)) {
                continue;
            }
            if let Some(c) = self.clip_mut(id) {
                changed |= std::mem::replace(&mut c.reverse, reverse) != reverse;
            }
        }
        if changed {
            self.fit_transitions();
        }
        changed
    }

    /// Choose time-stretching (keep pitch) or resampling for `ids` and their links.
    pub fn set_keep_pitch(&mut self, ids: &[ClipId], keep: bool) -> bool {
        let mut changed = false;
        for id in self.with_links(ids) {
            if let Some(c) = self.clip_mut(id) {
                changed |= std::mem::replace(&mut c.keep_pitch, keep) != keep;
            }
        }
        changed
    }

    /// Set clip volume (dB) on `ids`. Returns true if anything changed.
    pub fn set_clip_gain(&mut self, ids: &[ClipId], gain_db: f32) -> bool {
        let gain_db = crate::finite_or(gain_db, 0.0).clamp(MIN_GAIN_DB, MAX_GAIN_DB);
        let mut changed = false;
        for &id in ids {
            if let Some(c) = self.clip_mut(id)
                && c.gain_db != gain_db
            {
                c.gain_db = gain_db;
                changed = true;
            }
        }
        changed
    }

    /// Set a clip's fade length at `edge` (clamped so fades never overlap).
    pub fn set_fade(&mut self, id: ClipId, edge: Edge, len: Time) -> bool {
        let Some(c) = self.clip_mut(id) else { return false };
        let len = len.max(Time::ZERO);
        let (target, other) = match edge {
            Edge::Start => (c.fade_in, c.fade_out),
            Edge::End => (c.fade_out, c.fade_in),
        };
        let len = len.min(c.duration - other);
        if len == target {
            return false;
        }
        match edge {
            Edge::Start => c.fade_in = len,
            Edge::End => c.fade_out = len,
        }
        true
    }

    /// Set a track's volume (dB).
    pub fn set_track_volume(&mut self, id: TrackId, volume_db: f32) -> bool {
        let v = crate::finite_or(volume_db, 0.0).clamp(MIN_GAIN_DB, MAX_GAIN_DB);
        match self.track_mut(id) {
            Some(t) if t.volume_db != v => {
                t.volume_db = v;
                true
            }
            _ => false,
        }
    }

    pub fn set_track_mute(&mut self, id: TrackId, mute: bool) -> bool {
        self.track_mut(id).is_some_and(|t| std::mem::replace(&mut t.mute, mute) != mute)
    }

    pub fn set_track_solo(&mut self, id: TrackId, solo: bool) -> bool {
        self.track_mut(id).is_some_and(|t| std::mem::replace(&mut t.solo, solo) != solo)
    }

    /// The delta a drag of the clips `ids` by `delta` (and `video_tracks` /
    /// `audio_tracks` tracks, as in [`Self::move_clips`]) actually makes:
    /// `delta` itself when every clip lands on free room at or after zero;
    /// otherwise the valid delta between zero and `delta` closest to it
    /// (flush against zero or the neighbour in the way; the group is
    /// limited by its most restrictive clip, so it keeps its shape), see
    /// [`crate::clamp_move`]. `None` when there is no valid delta on the
    /// way (a track index below the first, moving clips that would overlap
    /// one another, or no room for a clip's length on its destination).
    pub fn clip_move_clamp(&self, ids: &[ClipId], delta: Time, video_tracks: i32, audio_tracks: i32) -> Option<Time> {
        let moving: Vec<(TrackId, &Clip)> =
            ids.iter().filter_map(|&id| self.clip(id).map(|(t, c)| (t.id, c))).collect();
        let floor = Time::ZERO - moving.iter().map(|(_, c)| c.start).min()?;
        let mut forbidden = vec![];
        let mut by_track: HashMap<(bool, usize), Vec<(Time, Time)>> = HashMap::new();
        for (track, c) in &moving {
            let kind = self.track(*track)?.kind;
            let track_delta = if kind == crate::TrackKind::Video { video_tracks } else { audio_tracks };
            let idx = usize::try_from(self.tracks_of(kind).position(|t| t.id == *track)? as i32 + track_delta).ok()?;
            by_track.entry((kind == crate::TrackKind::Video, idx)).or_default().push((c.start, c.end()));
            // A destination past the last track is a new, empty one.
            if let Some(dest) = self.tracks_of(kind).nth(idx) {
                forbidden.extend(
                    dest.clips
                        .iter()
                        .filter(|o| !ids.contains(&o.id))
                        .map(|o| crate::clamp::overlap_deltas((c.start, c.end()), (o.start, o.end()))),
                );
            }
        }
        // Moving clips that would overlap each other on one track never fit.
        if by_track.values_mut().any(|v| {
            v.sort();
            v.windows(2).any(|w| w[1].0 < w[0].1)
        }) {
            return None;
        }
        crate::clamp_move(delta, floor, &forbidden)
    }

    /// Move clips by `delta` in time; video clips move `video_tracks` tracks up
    /// and audio clips `audio_tracks` tracks down (i.e. positive = away from the
    /// V1/A1 boundary). New tracks are created as needed. Returns false (and
    /// changes nothing) if the result would overlap other clips or start before
    /// zero; [`Self::clip_move_clamp`] gives the delta a drag clamps to.
    pub fn move_clips(&mut self, ids: &[ClipId], delta: Time, video_tracks: i32, audio_tracks: i32) -> bool {
        if self.clip_move_clamp(ids, delta, video_tracks, audio_tracks) != Some(delta) {
            return false;
        }
        let moving: Vec<(TrackId, Clip)> =
            ids.iter().filter_map(|&id| self.clip(id).map(|(t, c)| (t.id, c.clone()))).collect();
        // Destination track index per clip (within its kind).
        let mut plan = vec![];
        for (track, c) in &moving {
            let kind = self.track(*track).unwrap().kind;
            let track_delta = if kind == crate::TrackKind::Video { video_tracks } else { audio_tracks };
            let idx = self.tracks_of(kind).position(|t| t.id == *track).unwrap() as i32 + track_delta;
            plan.push((kind, idx as usize, c.clone()));
        }
        for &(kind, idx, _) in &plan {
            while self.tracks_of(kind).count() <= idx {
                let id = self.add_track(kind);
                if let Some(t) = self.track_mut(id) {
                    t.implicit = true;
                }
            }
        }
        let moving_ids: Vec<ClipId> = moving.iter().map(|(_, c)| c.id).collect();
        // A transition moves along only when both of its clips do.
        let kept: Vec<ClipId> = moving_ids
            .iter()
            .copied()
            .filter(|&id| self.cut_before(id).is_some_and(|p| moving_ids.contains(&p)))
            .collect();
        self.tracks.iter_mut().for_each(|t| t.clips.retain(|c| !moving_ids.contains(&c.id)));
        for (kind, idx, mut c) in plan {
            if !kept.contains(&c.id) {
                c.transition_in = None;
            }
            c.start += delta;
            let dest = self.tracks_of(kind).nth(idx).unwrap().id;
            self.track_mut(dest).unwrap().insert(c);
        }
        self.prune_implicit_tracks();
        self.fit_transitions();
        true
    }

    /// Remove the tracks a drag created ([`crate::Track::implicit`]) that are
    /// empty now, renumbering the rest. Tracks added with + Video / + Audio
    /// and tracks with clips stay. Returns whether any were removed.
    pub fn prune_implicit_tracks(&mut self) -> bool {
        let before = self.tracks.len();
        self.tracks.retain(|t| !(t.implicit && t.clips.is_empty()));
        if self.tracks.len() == before {
            return false;
        }
        self.renumber_tracks();
        true
    }

    /// Which track a clip is on (for UI).
    pub fn track_id_of(&self, id: ClipId) -> Option<TrackId> {
        self.track_of(id)
    }
}

/// Clip and track volume range (dB). The bottom of the range is treated as silence.
pub const MIN_GAIN_DB: f32 = -60.0;
pub const MAX_GAIN_DB: f32 = 12.0;

/// Shrink fades proportionally if they no longer fit the clip.
pub(crate) fn clamp_fades(c: &mut Clip) {
    let total = c.fade_in + c.fade_out;
    if total > c.duration && total > Time::ZERO {
        let scale = c.duration.0 as f64 / total.0 as f64;
        c.fade_in = Time((c.fade_in.0 as f64 * scale) as i64);
        c.fade_out = Time((c.fade_out.0 as f64 * scale) as i64).min(c.duration - c.fade_in);
    }
}

fn merge_spans(spans: Vec<(Time, Time)>) -> Vec<(Time, Time)> {
    let mut out: Vec<(Time, Time)> = vec![];
    for (s, e) in spans {
        match out.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Source, SourceAudio, SourceVideo, StreamRef};
    use crate::{Rational, TrackKind};

    fn secs(s: f64) -> Time {
        Time::from_seconds(s)
    }

    /// Project with `n` back-to-back 10 s clips (video + 1 linked audio each) on V1/A1.
    fn project(n: usize) -> (Project, Vec<ClipId>) {
        let mut p = Project::default();
        let s = p.add_source(Source {
            id: 0,
            path: "a.mp4".into(),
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
            audio: vec![SourceAudio { stream: 1, channels: 2, sample_rate: 48000, title: None }],
            fingerprint: None,
        });
        let mut videos = vec![];
        for i in 0..n {
            let ids = p.place_source(s, secs(10.0 * i as f64));
            // Make each clip 10 s long.
            for &id in &ids {
                p.clip_mut(id).unwrap().duration = secs(10.0);
            }
            videos.push(ids[0]);
        }
        (p, videos)
    }

    fn v1(p: &Project) -> Vec<(f64, f64, f64)> {
        p.tracks_of(TrackKind::Video)
            .next()
            .unwrap()
            .clips
            .iter()
            .map(|c| (c.start.as_seconds(), c.duration.as_seconds(), c.source_in.as_seconds()))
            .collect()
    }

    fn a1(p: &Project) -> Vec<(f64, f64)> {
        p.tracks_of(TrackKind::Audio)
            .next()
            .unwrap()
            .clips
            .iter()
            .map(|c| (c.start.as_seconds(), c.duration.as_seconds()))
            .collect()
    }

    #[test]
    fn split_keeps_links_in_sync() {
        let (mut p, v) = project(1);
        let right = p.split(&[v[0]], secs(4.0));
        assert_eq!(right.len(), 2, "video and audio both split");
        assert_eq!(v1(&p), vec![(0.0, 4.0, 0.0), (4.0, 6.0, 4.0)]);
        assert_eq!(a1(&p), vec![(0.0, 4.0), (4.0, 6.0)]);
        let links: Vec<_> = right.iter().map(|&id| p.clip(id).unwrap().1.link).collect();
        assert!(links[0].is_some() && links[0] == links[1]);
        assert_ne!(links[0], p.clip(v[0]).unwrap().1.link, "halves get separate link groups");
    }

    #[test]
    fn split_outside_clip_does_nothing() {
        let (mut p, v) = project(1);
        assert!(p.split(&[v[0]], secs(10.0)).is_empty());
        assert!(p.split(&[v[0]], secs(0.0)).is_empty());
    }

    #[test]
    fn trim_end_is_limited_by_neighbour_and_source() {
        let (mut p, v) = project(2);
        // Extending into the next clip is blocked.
        assert_eq!(p.trim(v[0], Edge::End, secs(12.0), false), Time::ZERO);
        // Shortening works and moves linked audio too.
        assert_eq!(p.trim(v[0], Edge::End, secs(8.0), false), secs(-2.0));
        assert_eq!(a1(&p)[0], (0.0, 8.0));
        // Extending the last clip stops at the source end (30 s of media, starts at 0).
        p.trim(v[1], Edge::End, secs(100.0), false);
        assert_eq!(v1(&p)[1], (10.0, 30.0, 0.0));
    }

    #[test]
    fn trim_start_moves_start_and_source_in() {
        let (mut p, v) = project(1);
        p.trim(v[0], Edge::Start, secs(3.0), false);
        assert_eq!(v1(&p), vec![(3.0, 7.0, 3.0)]);
        // Can't extend before the source start.
        p.trim(v[0], Edge::Start, secs(-5.0), false);
        assert_eq!(v1(&p), vec![(0.0, 10.0, 0.0)]);
    }

    #[test]
    fn ripple_trim_shifts_everything_after() {
        let (mut p, v) = project(3);
        p.trim(v[0], Edge::End, secs(7.0), true);
        assert_eq!(v1(&p), vec![(0.0, 7.0, 0.0), (7.0, 10.0, 0.0), (17.0, 10.0, 0.0)]);
        assert_eq!(a1(&p), vec![(0.0, 7.0), (7.0, 10.0), (17.0, 10.0)]);
        // Ripple start (Q-style): clip stays at its start, head trimmed, rest shifts.
        p.trim(v[1], Edge::Start, secs(9.0), true);
        assert_eq!(v1(&p), vec![(0.0, 7.0, 0.0), (7.0, 8.0, 2.0), (15.0, 10.0, 0.0)]);
    }

    /// Add an unlinked video clip on video track `n` (0 = V1), creating tracks.
    fn add_video(p: &mut Project, n: usize, start: f64, dur: f64) -> ClipId {
        while p.tracks_of(TrackKind::Video).count() <= n {
            p.add_track(TrackKind::Video);
        }
        let track = p.tracks_of(TrackKind::Video).nth(n).unwrap().id;
        let src = p.sources[0].id;
        p.insert_clip(track, src, StreamRef::Video, secs(start), secs(dur), None)
    }

    #[test]
    fn ripple_trim_is_limited_by_other_tracks() {
        let (mut p, v) = project(2);
        // V2: X 5..9.5 (before the edit point), Y 12..14 (after it).
        add_video(&mut p, 1, 5.0, 4.5);
        add_video(&mut p, 1, 12.0, 2.0);
        // Shortening clip 1 by 3 s would move Y to 9 → collides with X; only 2.5 s fits.
        assert_eq!(p.trim(v[0], Edge::End, secs(7.0), true), secs(-2.5));
        assert_eq!(v1(&p)[1].0, 7.5);
        assert_eq!(a1(&p)[1].0, 7.5, "linked audio of later clips shifted too");
    }

    #[test]
    fn ripple_delete_closes_gap() {
        let (mut p, v) = project(3);
        p.ripple_delete(&[v[1]]);
        assert_eq!(v1(&p), vec![(0.0, 10.0, 0.0), (10.0, 10.0, 0.0)]);
        assert_eq!(a1(&p).len(), 2, "linked audio removed too");
    }

    #[test]
    fn ripple_delete_stops_at_collisions() {
        let (mut p, v) = project(3);
        add_video(&mut p, 1, 2.0, 2.0); // X 2..4
        add_video(&mut p, 1, 10.5, 1.5); // Y 10.5..12
        // Deleting 0..10 wants a 10 s shift; Y can only move 6.5 s before hitting X.
        p.ripple_delete(&[v[0]]);
        assert_eq!(v1(&p)[0].0, 3.5);
    }

    #[test]
    fn clip_moves_clamp_to_the_nearest_free_spot() {
        let (mut p, v) = project(3); // V1/A1: 0-10, 10-20, 20-30
        let g1 = p.with_links(&[v[1]]);
        // Free a gap: the last pair moves to 25-35, the middle one is 10-20.
        let g2 = p.with_links(&[v[2]]);
        assert!(p.move_clips(&g2, secs(5.0), 0, 0));
        // Into the right neighbour (25): flush against it, 5 s along.
        assert_eq!(p.clip_move_clamp(&g1, secs(8.0), 0, 0), Some(secs(5.0)));
        // Into the left neighbour (ends at 10): already flush, so zero.
        assert_eq!(p.clip_move_clamp(&g1, secs(-3.0), 0, 0), Some(Time::ZERO));
        // A free spot is taken whole, past the neighbour too.
        assert_eq!(p.clip_move_clamp(&g1, secs(2.0), 0, 0), Some(secs(2.0)));
        assert_eq!(p.clip_move_clamp(&g1, secs(30.0), 0, 0), Some(secs(30.0)));
        // Before zero: the first pair stops at zero.
        let g0 = p.with_links(&[v[0]]);
        assert!(p.move_clips(&g0, Time::ZERO, 1, 1));
        assert_eq!(p.clip_move_clamp(&g0, secs(-4.0), 0, 0), Some(Time::ZERO));
        // A group is limited by its most restrictive clip: the first pair
        // (now on V2/A2 at 0-10) and the middle pair (V1/A1 at 10-20) by
        // 8 s: the middle one meets the last at 25 after 5 s.
        let both: Vec<ClipId> = g0.iter().chain(&g1).copied().collect();
        assert_eq!(p.clip_move_clamp(&both, secs(8.0), 0, 0), Some(secs(5.0)));
        assert!(p.move_clips(&both, secs(5.0), 0, 0));
        assert_eq!(v1(&p)[0].0, 15.0);
        // The linked audio clamps with its picture.
        assert_eq!(a1(&p)[0].0, 15.0);
        // The first pair (V2/A2 at 5-15) down a track (V1 now holds 15-25
        // and 25-35) and 10 s right: it stays at 5-15, flush against 15.
        assert_eq!(p.clip_move_clamp(&g0, secs(10.0), -1, -1), Some(Time::ZERO));
        // From 3 s further left it gets the 3 s.
        assert!(p.move_clips(&g0, secs(-3.0), 0, 0));
        assert_eq!(p.clip_move_clamp(&g0, secs(10.0), -1, -1), Some(secs(3.0)));
    }

    #[test]
    fn a_clip_with_no_room_between_neighbours_is_refused() {
        let (mut p, v) = project(3); // 0-10, 10-20, 20-30
        // A 10 s clip on V2 (11-21) dragged down onto V1 between clips 6 s
        // apart (0-10, 16-26): no position between 10 and 11 fits it.
        let g1 = p.with_links(&[v[1]]);
        assert!(p.move_clips(&g1, secs(1.0), 1, 1));
        let g2 = p.with_links(&[v[2]]);
        assert!(p.move_clips(&g2, secs(-4.0), 0, 0));
        assert_eq!(p.clip_move_clamp(&g1, secs(-1.0), -1, -1), None);
        assert!(!p.move_clips(&g1, secs(-1.0), -1, -1));
        // Straight down (no time change): refused the same way.
        assert_eq!(p.clip_move_clamp(&g1, Time::ZERO, -1, -1), None);
    }

    #[test]
    fn move_rejects_overlap_and_changes_tracks() {
        let (mut p, v) = project(2);
        let g0 = p.with_links(&[v[0]]);
        assert!(!p.move_clips(&g0, secs(5.0), 0, 0), "would overlap clip 2");
        assert!(p.move_clips(&g0, secs(5.0), 1, 1), "one track out is free");
        assert_eq!(p.tracks_of(TrackKind::Video).count(), 2);
        assert_eq!(p.tracks_of(TrackKind::Audio).count(), 2);
        assert!(p.move_clips(&g0, secs(-5.0), -1, -1), "back to where it was");
        assert!(!p.move_clips(&g0, secs(-1.0), 0, 0), "before zero");
        // Video up a track while its audio stays on A1 (if free there).
        let g1 = p.with_links(&[v[1]]);
        assert!(p.move_clips(&g1, secs(2.0), 1, 0));
        assert_eq!(a1(&p).last().unwrap().0, 12.0);
    }

    #[test]
    fn ripple_cut_removes_ranges_on_every_track_and_closes_the_gaps() {
        let (mut p, _) = project(2); // V1/A1: 0-10, 10-20
        p.add_zoom(secs(14.0), secs(2.0)).unwrap(); // wholly inside a cut: removed
        let kept_zoom = p.add_zoom(secs(17.0), secs(2.0)).unwrap(); // after every cut
        p.add_blur(secs(14.5), secs(1.0)).unwrap(); // wholly inside a cut: removed
        p.add_marker(secs(3.5), "inside");
        p.add_marker(secs(12.0), "at the end of a cut");
        p.add_marker(secs(17.0), "late");
        // Unordered on purpose; cut 2-4, 9-12 (across the join) and 14-16.
        let cuts = [(secs(14.0), secs(16.0)), (secs(2.0), secs(4.0)), (secs(9.0), secs(12.0))];
        assert_eq!(p.ripple_cut(&cuts), secs(7.0));
        assert_eq!(p.duration(), secs(13.0));
        // Source ranges kept: 0-2 | 4-9 | 12-14 | 16-20, back to back.
        let want = [(0.0, 2.0, 0.0), (2.0, 5.0, 4.0), (7.0, 2.0, 2.0), (9.0, 4.0, 6.0)];
        for (got, want) in v1(&p).iter().zip(want) {
            assert!((got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9 && (got.2 - want.2).abs() < 1e-9);
        }
        assert_eq!(v1(&p).len(), 4);
        // The linked audio is cut the same way.
        let audio = a1(&p);
        assert_eq!(audio.len(), 4);
        for (got, want) in audio.iter().zip(want) {
            assert!((got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9);
        }
        // Effects and markers follow.
        assert_eq!(p.zooms.len(), 1);
        assert_eq!(p.zoom(kept_zoom).unwrap().start, secs(10.0));
        assert!(p.blurs.is_empty());
        let times: Vec<f64> = p.markers.iter().map(|m| m.time.as_seconds()).collect();
        assert_eq!(times, vec![2.0, 7.0, 10.0]);
        // Nothing to cut changes nothing.
        let before = p.clone();
        assert_eq!(p.ripple_cut(&[(secs(5.0), secs(5.0))]), Time::ZERO);
        assert_eq!(p, before);
    }

    #[test]
    fn ripple_cut_drops_transitions_across_removed_clips_and_keeps_others() {
        let (mut p, v) = project(3); // cuts at 10 and 20
        p.add_transition(v[1], crate::TransitionKind::CrossDissolve, secs(1.0), true);
        p.add_transition(v[2], crate::TransitionKind::CrossDissolve, secs(1.0), true);
        // Remove the middle clip entirely: both transitions touched it.
        p.ripple_cut(&[(secs(10.0), secs(20.0))]);
        assert_eq!(p.duration(), secs(20.0));
        assert!(p.transitions().is_empty(), "{:?}", p.transitions());
        // Cutting inside a clip leaves the transition at an untouched cut.
        let (mut p, v) = project(2);
        p.add_transition(v[1], crate::TransitionKind::CrossDissolve, secs(1.0), true);
        p.ripple_cut(&[(secs(2.0), secs(4.0))]);
        assert_eq!(p.transitions().len(), 2, "video and audio");
    }

    #[test]
    fn fades_are_clamped_and_split_correctly() {
        let (mut p, v) = project(1);
        let a = p.with_links(&[v[0]])[1]; // the audio clip
        assert!(p.set_fade(a, Edge::Start, secs(3.0)));
        assert!(p.set_fade(a, Edge::End, secs(9.0)));
        let c = p.clip(a).unwrap().1.clone();
        assert_eq!((c.fade_in, c.fade_out), (secs(3.0), secs(7.0)), "fade-out limited by fade-in");
        // Split at 5 s: left keeps the fade-in, right keeps the fade-out, no fade at the cut.
        let right = p.split(&[a], secs(5.0));
        let l = p.clip(a).unwrap().1.clone();
        let r = right.iter().find_map(|id| p.clip(*id).filter(|(_, c)| c.stream == l.stream)).unwrap().1.clone();
        assert_eq!((l.fade_in, l.fade_out), (secs(3.0), Time::ZERO));
        assert_eq!((r.fade_in, r.fade_out), (Time::ZERO, secs(5.0)));
        // Trimming shorter than the fades shrinks them to fit.
        p.trim(a, Edge::End, secs(2.0), false);
        let l = p.clip(a).unwrap().1.clone();
        assert!(l.fade_in + l.fade_out <= l.duration);
    }

    #[test]
    fn gain_and_track_controls() {
        let (mut p, v) = project(1);
        assert!(p.set_clip_gain(&[v[0]], 6.0));
        assert!(!p.set_clip_gain(&[v[0]], 6.0), "no change");
        assert!(p.set_clip_gain(&[v[0]], 100.0));
        assert_eq!(p.clip(v[0]).unwrap().1.gain_db, MAX_GAIN_DB);
        let a1 = p.tracks_of(TrackKind::Audio).next().unwrap().id;
        assert!(p.set_track_volume(a1, -6.0));
        assert!(p.set_track_mute(a1, true) && !p.set_track_mute(a1, true));
        assert!(p.set_track_solo(a1, true));
        let t = p.track(a1).unwrap();
        assert!(t.mute && t.solo && t.volume_db == -6.0);
    }

    #[test]
    fn edit_points_are_sorted_unique() {
        let (p, _) = project(2);
        assert_eq!(p.edit_points(), vec![secs(0.0), secs(10.0), secs(20.0)]);
    }

    #[test]
    fn unlinked_audio_stream_ref() {
        let (p, v) = project(1);
        let g = p.with_links(&[v[0]]);
        assert!(g.iter().any(|&id| p.clip(id).unwrap().1.stream == StreamRef::Audio(1)));
    }

    /// Sped up, a one-frame clip still lasts a frame and plays more of its
    /// file: backwards, from where it did and not from past the end.
    #[test]
    fn one_reversed_frame_keeps_its_end_when_sped_up() {
        let (mut p, v) = project(1);
        p.trim(v[0], Edge::Start, secs(10.0) - p.one_frame(), false);
        assert!(p.set_reverse(&[v[0]], true));
        let end = p.clip(v[0]).unwrap().1.source_end();
        assert!(p.set_speed(&[v[0]], Speed::from_f64(2.0)));
        let c = p.clip(v[0]).unwrap().1;
        assert_eq!((c.duration, c.source_end()), (p.one_frame(), end));
    }

    #[test]
    fn speed_changes_length_and_ripples() {
        let (mut p, v) = project(3);
        add_video(&mut p, 1, 25.0, 2.0); // overlay after the edit point
        // 2×: the 10 s clip plays its 10 s of source in 5 s; later clips (and
        // the overlay) move left 5 s on every track, linked audio follows.
        assert!(p.set_speed(&[v[0]], Speed::from_f64(2.0)));
        assert_eq!(v1(&p), vec![(0.0, 5.0, 0.0), (5.0, 10.0, 0.0), (15.0, 10.0, 0.0)]);
        assert_eq!(a1(&p), vec![(0.0, 5.0), (5.0, 10.0), (15.0, 10.0)]);
        assert_eq!(p.tracks_of(TrackKind::Video).nth(1).unwrap().clips[0].start, secs(20.0));
        let c = p.clip(v[0]).unwrap().1.clone();
        assert_eq!(c.source_time(secs(2.5)), secs(5.0));
        assert_eq!(c.timeline_time(secs(5.0)), secs(2.5));
        assert_eq!(c.source_end(), secs(10.0));
        // Half speed: twice as long, pushes the rest right.
        assert!(p.set_speed(&[v[0]], Speed::from_f64(0.5)));
        assert_eq!(v1(&p)[..2], [(0.0, 20.0, 0.0), (20.0, 10.0, 0.0)]);
        assert!(!p.set_speed(&[v[0]], Speed::from_f64(0.5)), "unchanged");
        // Back to normal restores the original layout exactly.
        assert!(p.set_speed(&[v[0]], Speed::NORMAL));
        assert_eq!(v1(&p), vec![(0.0, 10.0, 0.0), (10.0, 10.0, 0.0), (20.0, 10.0, 0.0)]);
        assert_eq!(p.tracks_of(TrackKind::Video).nth(1).unwrap().clips[0].start, secs(25.0));
    }

    #[test]
    fn reversed_clips_walk_their_range_downwards() {
        let (mut p, v) = project(1);
        p.trim(v[0], Edge::Start, secs(2.0), true); // source 2..10, timeline 0..8
        assert!(p.set_reverse(&[v[0]], true));
        let c = p.clip(v[0]).unwrap().1.clone();
        assert_eq!((c.source_in, c.source_end()), (secs(2.0), secs(10.0)), "the range itself doesn't change");
        // The first picture is the last one of the range, one flick under its end.
        assert_eq!(c.source_time(Time::ZERO), secs(10.0) - Time(1));
        assert_eq!(c.source_time(secs(3.0)), secs(7.0) - Time(1));
        assert_eq!(c.timeline_time(secs(7.0)), secs(3.0));
        // Speed: 2× plays the same range in half the time, still downwards.
        assert!(p.set_speed(&[v[0]], Speed::from_f64(2.0)));
        let c = p.clip(v[0]).unwrap().1.clone();
        assert_eq!((c.duration, c.source_in, c.source_end()), (secs(4.0), secs(2.0), secs(10.0)));
        assert_eq!(c.source_time(secs(1.0)), secs(8.0) - Time(1));
        // Linked audio turned with the picture; switching back restores everything.
        assert!(p.tracks.iter().flat_map(|t| &t.clips).all(|c| c.reverse));
        assert!(!p.set_reverse(&[v[0]], true), "unchanged");
        assert!(p.set_reverse(&[v[0]], false));
        assert!(p.tracks.iter().flat_map(|t| &t.clips).all(|c| !c.reverse));
    }

    #[test]
    fn reverse_follows_links_unless_asked_for_one_clip() {
        let (mut p, v) = project(2);
        let audio = |p: &Project, i: usize| p.tracks_of(TrackKind::Audio).next().unwrap().clips[i].reverse;
        // The picture turns its linked audio with it (one call: one undo step).
        assert!(p.set_reverse(&[v[0]], true));
        assert!(p.clip(v[0]).unwrap().1.reverse && audio(&p, 0) && !audio(&p, 1));
        // Alone: the audio can be flipped back without touching the picture.
        let a0 = p.tracks_of(TrackKind::Audio).next().unwrap().clips[0].id;
        assert!(p.set_reverse_only(&[a0], false));
        assert!(p.clip(v[0]).unwrap().1.reverse && !audio(&p, 0));
        assert!(p.set_reverse_only(&[v[1]], true));
        assert!(p.clip(v[1]).unwrap().1.reverse && !audio(&p, 1), "video only");
    }

    #[test]
    fn reversed_split_keeps_the_halves_in_playing_order() {
        let (mut p, v) = project(1);
        p.set_reverse(&[v[0]], true);
        let right = p.split(&[v[0]], secs(4.0));
        let l = p.clip(v[0]).unwrap().1.clone();
        let r = p.clip(right[0]).unwrap().1.clone();
        // Timeline 0..4 plays the top of the range (6..10), 4..10 the rest (0..6).
        assert_eq!((l.source_in, l.source_end()), (secs(6.0), secs(10.0)));
        assert_eq!((r.source_in, r.source_end()), (secs(0.0), secs(6.0)));
        // No picture is lost or repeated at the cut.
        assert_eq!(r.source_time(secs(4.0)), l.source_in - Time(1));
        assert!(l.reverse && r.reverse);
    }

    #[test]
    fn reversed_trims_move_the_window_the_right_way_round() {
        let (mut p, v) = project(3);
        let mid = v[1]; // timeline 10..20 plays source 0..10 backwards
        p.set_reverse(&[mid], true);
        // Trimming the end drops the *bottom* of the range.
        p.trim(mid, Edge::End, secs(18.0), false);
        let c = p.clip(mid).unwrap().1.clone();
        assert_eq!((c.source_in, c.source_end(), c.duration), (secs(2.0), secs(10.0), secs(8.0)));
        // Growing it back restores the bottom; it can't go below the file's start.
        p.trim(mid, Edge::End, secs(20.0), false);
        assert_eq!(p.clip(mid).unwrap().1.source_in, Time::ZERO);
        // Trimming the start drops the *top* (source_in is untouched)...
        p.trim(mid, Edge::Start, secs(13.0), false);
        let c = p.clip(mid).unwrap().1.clone();
        assert_eq!((c.start, c.source_in, c.source_end()), (secs(13.0), Time::ZERO, secs(7.0)));
        // ...and growing the head reaches up into the file, up to its end (30 s).
        p.trim(mid, Edge::Start, secs(10.0), false);
        let c = p.clip(mid).unwrap().1.clone();
        assert_eq!((c.start, c.source_in, c.source_end()), (secs(10.0), Time::ZERO, secs(10.0)));
        p.trim(mid, Edge::End, secs(19.0), true); // ripple tail, 1 s shorter
        let c = p.clip(mid).unwrap().1.clone();
        assert_eq!((c.source_in, c.source_end()), (secs(1.0), secs(10.0)));
        assert_eq!(p.clip(v[2]).unwrap().1.start, secs(19.0), "later clips follow a ripple");
    }

    #[test]
    fn reversed_head_has_the_files_end_as_its_room() {
        let (mut p, v) = project(1);
        p.set_reverse(&[v[0]], true);
        p.trim(v[0], Edge::End, secs(4.0), false); // plays source 6..10
        let all = p.with_links(&[v[0]]);
        p.move_clips(&all, secs(5.0), 0, 0);
        let c = p.clip(v[0]).unwrap().1.clone();
        assert_eq!(c.start, secs(5.0));
        // Growing the head to the start of the timeline reaches 5 s further up.
        p.trim(v[0], Edge::Start, secs(0.0), false);
        let c = p.clip(v[0]).unwrap().1.clone();
        assert_eq!((c.start, c.source_in, c.source_end()), (Time::ZERO, secs(6.0), secs(15.0)));
        // The file ends at 30 s: the head can't play anything past it.
        p.trim(v[0], Edge::Start, secs(0.0), true);
        assert!(p.clip(v[0]).unwrap().1.source_end() <= secs(30.0));
    }

    #[test]
    fn split_and_trim_follow_speed() {
        let (mut p, v) = project(1);
        p.trim(v[0], Edge::Start, secs(2.0), true); // source 2..10
        p.set_speed(&[v[0]], Speed::from_f64(2.0)); // timeline 0..4
        // Split at 1 s on the timeline = 2 s into the source range.
        let right = p.split(&[v[0]], secs(1.0));
        assert_eq!(v1(&p), vec![(0.0, 1.0, 2.0), (1.0, 3.0, 4.0)]);
        let r = p.clip(right[0]).unwrap().1.clone();
        assert_eq!(r.speed, Speed::from_f64(2.0), "halves keep the speed");
        assert_eq!(r.source_end(), secs(10.0));
        // The source (30 s) limits the end: 18 s of source left = 9 s at 2×.
        p.trim(right[0], Edge::End, secs(100.0), false);
        assert_eq!(v1(&p)[1], (1.0, 13.0, 4.0));
        // The start can extend back over the 2 s of source before it = 1 s.
        p.trim(v[0], Edge::Start, secs(-10.0), true);
        assert_eq!(v1(&p)[0], (0.0, 2.0, 0.0));
    }

    #[test]
    fn speed_makes_room_and_skips_stills() {
        let (mut p, v) = project(1);
        // The linked audio was trimmed alone to 0..6, and an unlinked clip
        // sits at 7..9 on A1, before the group's last end (10 s).
        let audio = p.with_links(&[v[0]])[1];
        p.clip_mut(audio).unwrap().duration = secs(6.0);
        let a1_id = p.tracks_of(TrackKind::Audio).next().unwrap().id;
        let src = p.sources[0].id;
        p.insert_clip(a1_id, src, crate::StreamRef::Audio(1), secs(7.0), secs(2.0), None);
        let before = p.clone();
        // It follows the sound that ends at 6 s, so it makes room for it.
        assert!(p.set_speed(&[v[0]], Speed::from_f64(0.5)));
        assert_eq!(a1(&p), vec![(0.0, 12.0), (17.0, 2.0)]);
        p = before.clone();
        assert!(p.set_speed(&[v[0]], Speed::from_f64(2.0)), "speeding up fits");
        let mut still = before.clone();
        still.sources[0].video.as_mut().unwrap().kind = VideoKind::Still;
        assert!(!still.set_speed(&[v[0]], Speed::from_f64(2.0)) || still.clip(v[0]).unwrap().1.speed.is_normal());
        assert!(still.clip(v[0]).unwrap().1.speed.is_normal(), "stills have no speed");
    }

    /// Two clips whose second sound leads its picture by 2 s (a J-cut):
    /// V1 0..10, 10..20 and A1 0..8, 8..20.
    fn j_cut() -> (Project, Vec<ClipId>, Vec<ClipId>) {
        let (mut p, v) = project(2);
        let a: Vec<ClipId> = v.iter().map(|&v| p.with_links(&[v]).into_iter().find(|&id| id != v).unwrap()).collect();
        p.clip_mut(v[1]).unwrap().source_in = secs(5.0);
        p.clip_mut(a[0]).unwrap().duration = secs(8.0);
        let c = p.clip_mut(a[1]).unwrap();
        (c.start, c.source_in, c.duration) = (secs(8.0), secs(3.0), secs(12.0));
        (p, v, a)
    }

    /// Where in the file `id` is when the timeline is at `t`.
    fn plays(p: &Project, id: ClipId, t: Time) -> Time {
        p.clip(id).unwrap().1.source_time(t)
    }

    #[test]
    fn speed_keeps_a_leading_sound_in_sync() {
        for speed in [0.5, 2.0] {
            let (mut p, v, a) = j_cut();
            assert!(p.set_speed(&[v[1]], Speed::from_f64(speed)), "{speed}");
            let from = p.clip(v[1]).unwrap().1.start;
            assert_eq!(plays(&p, v[1], from), plays(&p, a[1], from), "at speed {speed}");
            assert_eq!(p.clip(v[0]).unwrap().1.end(), secs(10.0), "the clip before is left alone");
        }
        // The first clip's change moves the second picture and its sound alike.
        let (mut p, v, a) = j_cut();
        assert!(p.set_speed(&[v[0]], Speed::from_f64(0.5)));
        let from = p.clip(v[1]).unwrap().1.start;
        assert_eq!(plays(&p, v[1], from), plays(&p, a[1], from));
    }

    /// How the sound of [`offset_group`] can lie against its picture: how much
    /// later (seconds) it starts and ends.
    fn offsets() -> impl Iterator<Item = (f64, f64)> {
        [-2.0, 0.0, 2.0].into_iter().flat_map(|s| [-2.0, 0.0, 2.0].map(|e| (s, e)))
    }

    /// Three linked pictures and sounds without a gap between them. The middle
    /// picture plays 10 s to 20 s, at `speed` and maybe reversed; its sound
    /// starts and ends `by` later, in sync. Returns the pictures and sounds.
    fn offset_group(by: (f64, f64), speed: f64, reverse: bool) -> (Project, Vec<ClipId>, Vec<ClipId>) {
        let (mut p, v) = project(3);
        let a: Vec<ClipId> = v.iter().map(|&v| p.with_links(&[v]).into_iter().find(|&id| id != v).unwrap()).collect();
        let mut put = |id: ClipId, from: f64, to: f64, middle: bool| {
            let c = p.clip_mut(id).unwrap();
            (c.start, c.duration, c.source_in) = (secs(from), secs(to - from), secs(from));
            if middle {
                (c.speed, c.reverse) = (Speed::from_f64(speed), reverse);
                c.source_in = secs(if reverse { 29.0 - (to - 8.0) * speed } else { 1.0 + (from - 8.0) * speed });
            }
        };
        put(v[0], 0.0, 10.0, false);
        put(a[0], 0.0, 10.0 + by.0, false);
        put(v[1], 10.0, 20.0, true);
        put(a[1], 10.0 + by.0, 20.0 + by.1, true);
        put(v[2], 20.0, 30.0, false);
        put(a[2], 20.0 + by.1, 30.0, false);
        (p, v, a)
    }

    /// Linked, playing at the same time, and at the same place in the file.
    fn assert_together(p: &Project, a: ClipId, b: ClipId, what: &str) {
        let (a, b) = (p.clip(a).unwrap().1, p.clip(b).unwrap().1);
        assert!(a.link.is_some() && a.link == b.link, "{what}: linked");
        let at = a.start.max(b.start);
        assert!(at < a.end().min(b.end()), "{what}: apart");
        assert!((a.source_time(at) - b.source_time(at)).0.abs() <= 4, "{what}: out of sync\n{a:?}\n{b:?}");
    }

    fn assert_no_overlap(p: &Project, what: &str) {
        for t in &p.tracks {
            assert!(t.clips.windows(2).all(|w| w[0].end() <= w[1].start), "{what}: {} overlaps", t.name);
        }
    }

    #[test]
    fn reverse_keeps_sound_and_picture_that_differ_in_length_together() {
        for (by, speed, reverse) in
            offsets().flat_map(|o| [0.5, 1.0, 2.0].into_iter().flat_map(move |s| [(o, s, false), (o, s, true)]))
        {
            let what = format!("sound {by:?} later, speed {speed}, reversed {reverse}");
            let (mut p, v, a) = offset_group(by, speed, reverse);
            let before = p.clone();
            let clip = |p: &Project, id: ClipId| p.clip(id).unwrap().1.clone();
            // Asked for the sound or the picture: the same.
            let mut q = p.clone();
            assert!(p.set_reverse(&[v[1]], !reverse) && q.set_reverse(&[a[1]], !reverse), "{what}");
            assert_eq!(p, q, "{what}");
            for i in 0..3 {
                assert_together(&p, v[i], a[i], &what);
            }
            assert_no_overlap(&p, &what);
            for id in [v[1], a[1]] {
                let (old, new) = (clip(&before, id), clip(&p, id));
                assert_eq!(new.reverse, !reverse, "{what}");
                assert_eq!((new.source_in, new.duration), (old.source_in, old.duration), "{what}: what it plays");
            }
            // The sound led by as much as it now trails, and the other way round.
            assert_eq!(clip(&p, a[1]).start - clip(&p, v[1]).start, secs(-by.1), "{what}");
            assert_eq!(clip(&p, a[1]).end() - clip(&p, v[1]).end(), secs(-by.0), "{what}");
            assert_eq!((clip(&p, v[0]), clip(&p, a[0])), (clip(&before, v[0]), clip(&before, a[0])), "{what}: before");
            assert!(p.clone().repair().is_empty(), "{what}");
            // And back.
            assert!(p.set_reverse(&[v[1]], reverse), "{what}");
            assert_eq!(clip(&p, a[1]).start - clip(&p, v[1]).start, secs(by.0), "{what}: back");
            for i in 0..3 {
                assert_together(&p, v[i], a[i], &what);
            }
            assert_no_overlap(&p, &what);
        }
    }

    #[test]
    fn reverse_leaves_the_picture_where_it_is_when_there_is_room() {
        let (mut p, v, a) = offset_group((-2.0, 1.0), 1.0, false);
        p.delete(&[v[0], a[0], v[2], a[2]]);
        let before = p.clone();
        assert!(p.set_reverse(&[v[1]], true));
        assert_eq!(v1(&p)[0].0, 10.0);
        assert_eq!(a1(&p), vec![(9.0, 13.0)]);
        assert!(p.set_reverse(&[v[1]], false));
        assert_eq!(p, before, "off again is as it was");
        // No earlier than the start of the timeline: both move, whole frames.
        let (mut p, v, a) = offset_group((0.0, 2.0), 1.0, false);
        p.delete(&[v[0], a[0], v[2], a[2]]);
        p.move_clips(&[v[1], a[1]], secs(-10.0), 0, 0);
        assert!(p.set_reverse(&[v[1]], true));
        assert_eq!((v1(&p)[0].0, a1(&p)[0].0), (2.0, 0.0));
    }

    #[test]
    fn reverse_moves_blocks_and_markers_with_the_picture() {
        // The sound ends 2 s late: reversed it needs 4 s, so the picture moves by them.
        let (mut p, v, _) = offset_group((2.0, 2.0), 1.0, false);
        let after = p.add_zoom(secs(25.0), secs(1.0)).unwrap();
        p.add_marker(secs(26.0), "later");
        assert!(p.set_reverse(&[v[1]], true));
        assert_eq!(v1(&p).iter().map(|c| c.0).collect::<Vec<_>>(), vec![0.0, 14.0, 24.0]);
        assert_eq!(p.block_span(after).unwrap().start, secs(29.0));
        assert_eq!(p.markers[0].time, secs(30.0));
    }

    #[test]
    fn reverse_is_refused_when_a_clip_between_the_parts_is_in_the_way() {
        let (mut p, v, a) = offset_group((0.0, -4.0), 1.0, false);
        // A second sound of the group on the same track, and a foreign one between them.
        let (link, mut late) = (p.clip(v[1]).unwrap().1.link, p.clip(a[1]).unwrap().1.clone());
        p.clip_mut(a[2]).unwrap().start = secs(40.0);
        let track = p.track_id_of(a[1]).unwrap();
        (late.id, late.link, late.start, late.duration) = (p.next_id(), link, secs(18.0), secs(2.0));
        let mut foreign = late.clone();
        (foreign.id, foreign.link, foreign.start) = (p.next_id(), None, secs(16.0));
        p.track_mut(track).unwrap().insert(late);
        p.track_mut(track).unwrap().insert(foreign);
        let before = p.clone();
        assert!(!p.set_reverse(&[v[1]], true));
        assert_eq!(p, before);
    }

    #[test]
    fn split_links_each_part_to_what_plays_with_it() {
        for (by, speed, reverse) in
            offsets().flat_map(|o| [0.5, 1.0, 2.0].into_iter().flat_map(move |s| [(o, s, false), (o, s, true)]))
        {
            // Before, inside only one of them, inside both, and at their ends.
            for at in [7.0, 9.0, 10.0, 11.0, 12.0, 15.0, 18.0, 19.0, 20.0, 21.0, 23.0] {
                let what = format!("sound {by:?} later, speed {speed}, reversed {reverse}, cut at {at}");
                let (mut p, v, a) = offset_group(by, speed, reverse);
                p.delete(&[v[0], a[0], v[2], a[2]]);
                let before = p.clone();
                let spans = |id: ClipId| p.clip(id).is_some_and(|(_, c)| c.start < secs(at) && secs(at) < c.end());
                let cuts = spans(v[1]) as usize + spans(a[1]) as usize;
                let right = p.split(&[v[1]], secs(at));
                assert_eq!(right.len(), cuts, "{what}");
                if cuts == 0 {
                    assert_eq!(p, before, "{what}");
                    continue;
                }
                let all: Vec<Clip> = p.tracks.iter().flat_map(|t| t.clips.iter().cloned()).collect();
                assert_eq!(all.len(), 2 + cuts, "{what}");
                for (i, x) in all.iter().enumerate() {
                    for y in &all[i + 1..] {
                        let side = |c: &Clip| c.start >= secs(at);
                        assert_eq!(x.link == y.link, side(x) == side(y), "{what}: {x:?} {y:?}");
                        if x.start < y.end() && y.start < x.end() {
                            assert_together(&p, x.id, y.id, &what);
                        }
                    }
                }
                // Each half can be deleted, or turned round, as one.
                let mut q = p.clone();
                q.ripple_delete(&right[..1]);
                let left: Vec<ClipId> = q.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.id)).collect();
                assert!(left.iter().all(|id| all.iter().any(|c| c.id == *id && c.start < secs(at))), "{what}");
                let mut q = p.clone();
                assert!(q.set_reverse(&right[..1], !reverse), "{what}");
                assert_no_overlap(&q, &what);
            }
        }
    }

    #[test]
    fn ripple_trim_keeps_a_leading_sound_in_sync() {
        for to in [9.0, 11.0] {
            let (mut p, v, a) = j_cut();
            assert_eq!(p.trim(v[0], Edge::End, secs(to), true), secs(to - 10.0));
            assert_eq!(v1(&p)[1].0, to);
            assert_eq!(a1(&p), vec![(0.0, to - 2.0), (to - 2.0, 12.0)]);
            assert_eq!(plays(&p, v[1], secs(to)), plays(&p, a[1], secs(to)));
        }
    }

    #[test]
    fn ripple_trim_never_grows_over_a_clip_before_the_groups_end() {
        // The sound of the first clip ends early, and the next one follows at once.
        let (mut p, v) = project(2);
        let a: Vec<ClipId> = v.iter().map(|&v| p.with_links(&[v]).into_iter().find(|&id| id != v).unwrap()).collect();
        p.clip_mut(a[0]).unwrap().duration = secs(6.0);
        let c = p.clip_mut(a[1]).unwrap();
        (c.start, c.link) = (secs(7.0), None);
        p.trim(v[0], Edge::End, secs(14.0), true);
        assert_eq!(a1(&p), vec![(0.0, 10.0), (11.0, 10.0)], "moved along, not covered");
    }

    #[test]
    fn a_piece_shorter_than_a_frame_does_not_grow_by_itself() {
        let (mut p, v) = project(2);
        for id in p.with_links(&[v[0]]) {
            let c = p.clip_mut(id).unwrap();
            c.start = secs(9.99);
            c.duration = secs(0.01);
        }
        let before = p.clone();
        assert_eq!(p.trim(v[0], Edge::End, secs(9.995), false), Time::ZERO);
        assert_eq!(p, before);
    }

    #[test]
    fn a_reversed_ramp_stays_inside_its_file() {
        use crate::{RampParams, RampPreset};
        for anchor in [2.0, 3.3, 4.7, 6.1] {
            let (mut p, v) = project(1);
            p.clip_mut(v[0]).unwrap().duration = secs(9.7);
            for id in p.with_links(&[v[0]]) {
                p.clip_mut(id).unwrap().duration = secs(9.7);
            }
            let params = RampParams::preset(RampPreset::SlowDip);
            let ramp = p.add_ramp(v[0], params, secs(anchor), secs(0.0), secs(9.7)).unwrap();
            p.set_ramp_reverse(ramp, true).unwrap();
            assert!(p.tracks.iter().flat_map(|t| t.clips.iter()).all(|c| c.source_in >= Time::ZERO));
        }
    }

    #[test]
    fn deleting_a_track_takes_its_ramps_along() {
        use crate::{RampParams, RampPreset};
        let (mut p, v) = project(1);
        p.add_ramp(v[0], RampParams::preset(RampPreset::SlowDip), secs(5.0), secs(0.0), secs(10.0)).unwrap();
        for id in p.tracks.iter().map(|t| t.id).collect::<Vec<_>>() {
            p.remove_track(id);
        }
        assert!(p.ramps.is_empty(), "no pieces are left to play it");
    }

    #[test]
    fn speed_values() {
        assert_eq!(Speed::from_f64(0.5), Speed(crate::Rational::new(1, 2)));
        assert_eq!(Speed::from_f64(1.0 / 3.0), Speed(crate::Rational::new(333, 1000)));
        assert_eq!(Speed::from_f64(50.0).as_f64(), Speed::MAX);
        assert_eq!(Speed::from_f64(f64::NAN), Speed::NORMAL);
        assert_eq!(Speed::NORMAL.step(true), Speed::from_f64(1.25));
        assert_eq!(Speed::NORMAL.step(false), Speed::from_f64(0.75));
        assert_eq!(Speed::from_f64(1.1).step(false), Speed::NORMAL);
        assert_eq!(Speed::from_f64(10.0).step(true), Speed::from_f64(10.0));
        assert_eq!(Speed::from_f64(2.0).label(), "200%");
        assert_eq!(Speed::from_f64(1.0 / 3.0).label(), "33.3%");
        // Exact mapping: 2 h at 1/3 speed round-trips within a flick.
        let s = Speed::from_f64(1.0 / 3.0);
        let t = secs(7200.0);
        assert!((s.source_span(s.timeline_span(t)) - t).0.abs() <= 1);
    }

    #[test]
    fn text_clips_are_unbounded_and_split_with_their_text() {
        use crate::text::TextClip;
        let (mut p, _) = project(1);
        let id = p.add_text(TextClip::new("hi"), secs(2.0), secs(4.0), 1);
        assert_eq!(p.tracks_of(TrackKind::Video).count(), 2, "an overlay track above V1");
        assert_eq!(p.clip(id).unwrap().1.stream, StreamRef::Text);
        // Trims are not limited by any source length, in either direction.
        assert_eq!(p.trim(id, Edge::End, secs(60.0), false), secs(54.0));
        assert_eq!(p.trim(id, Edge::Start, secs(0.5), false), secs(1.5));
        let c = p.clip(id).unwrap().1;
        assert_eq!((c.start, c.duration), (secs(0.5), secs(59.5)));
        let right = p.split(&[id], secs(10.0));
        let (l, r) = (p.clip(id).unwrap().1, p.clip(right[0]).unwrap().1);
        assert_eq!((l.text.as_ref().unwrap().text.as_str(), r.text.as_ref().unwrap().text.as_str()), ("hi", "hi"));
        assert_eq!((l.end(), r.start), (secs(10.0), secs(10.0)));
        // Speed doesn't apply to text.
        assert!(!p.set_speed(&[id], Speed::from_f64(2.0)));
        // Style edits are clamped and report changes.
        let mut t = TextClip::new("changed");
        t.style.size = 1e9;
        assert!(p.set_text(id, t.clone()));
        assert_eq!(p.clip(id).unwrap().1.text.as_ref().unwrap().style.size, crate::TextStyle::MAX_SIZE);
        t.style.size = crate::TextStyle::MAX_SIZE;
        assert!(!p.set_text(id, t), "unchanged");
        let (_, video) = project(1);
        assert!(!p.set_text(video[0], TextClip::default()), "not a text clip");
    }

    /// A one-frame-long PNG-like still source for the freeze tests.
    fn still_source(p: &mut Project) -> SourceId {
        p.add_source(Source {
            id: 0,
            path: "freeze.png".into(),
            name: "freeze".into(),
            duration: secs(5.0),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: Rational::new(1, 1),
                codec: "png".into(),
                bit_rate: 0,
                kind: VideoKind::Still,
            }),
            audio: vec![],
            fingerprint: None,
        })
    }

    #[test]
    fn freeze_frame_splits_holds_and_ripples_everything() {
        let (mut p, v) = project(2);
        // An unlinked sound effect on its own audio track after the freeze, a
        // marker, a zoom block after it, and a music clip spanning it.
        let music = p.add_source(Source {
            audio: vec![SourceAudio { stream: 0, channels: 2, sample_rate: 48000, title: None }],
            video: None,
            ..p.sources[0].clone()
        });
        let m = p.place_source_at(music, secs(0.0), 0);
        p.clip_mut(m[0]).unwrap().duration = secs(20.0);
        p.add_marker(secs(5.0), "before");
        p.add_marker(secs(15.0), "after");
        let z = p.add_zoom(secs(16.0), secs(2.0)).unwrap();
        let still = still_source(&mut p);
        let new = p.freeze_frame(v[0], secs(4.0), secs(2.0), still).unwrap();
        // V1: the first half, the hold, the second half, then the second clip, all later by 2 s.
        assert_eq!(v1(&p), vec![(0.0, 4.0, 0.0), (4.0, 2.0, 0.0), (6.0, 6.0, 4.0), (12.0, 10.0, 0.0)]);
        assert_eq!(p.clip(new).unwrap().1.source, still);
        assert_eq!(p.clip(new).unwrap().1.link, None);
        // The linked audio is split and the right half moved: 2 s of silence.
        assert_eq!(a1(&p), vec![(0.0, 4.0), (6.0, 6.0), (12.0, 10.0)]);
        // Markers and zoom blocks after the freeze move with it, earlier ones don't.
        assert_eq!(p.markers[0].time, secs(5.0) + secs(2.0), "a marker inside the clip after the cut moves");
        assert_eq!(p.markers[1].time, secs(17.0));
        assert_eq!(p.zoom(z).unwrap().start, secs(18.0));
        // The music that spans the cut keeps playing across the hold.
        let a2 = p.tracks_of(TrackKind::Audio).nth(1).unwrap();
        assert_eq!((a2.clips[0].start, a2.clips[0].duration), (secs(0.0), secs(20.0)));
        // Nothing overlaps anywhere.
        for t in &p.tracks {
            assert!(t.clips.windows(2).all(|w| w[0].end() <= w[1].start), "{t:?}");
        }
    }

    #[test]
    fn freeze_frame_at_the_first_frame_goes_in_front_and_keeps_the_look() {
        let (mut p, v) = project(2);
        let still = still_source(&mut p);
        p.set_transform(v[1], crate::Transform { x: 0.25, y: 0.0, scale: 0.5, opacity: 0.8 });
        p.set_crop(&[v[1]], crate::Crop { left: 0.1, ..crate::Crop::NONE });
        let new = p.freeze_frame(v[1], secs(10.0), secs(1.5), still).unwrap();
        assert_eq!(v1(&p), vec![(0.0, 10.0, 0.0), (10.0, 1.5, 0.0), (11.5, 10.0, 0.0)]);
        let hold = p.clip(new).unwrap().1;
        let moved = p.clip(v[1]).unwrap().1;
        assert_eq!((hold.transform, hold.crop), (moved.transform, moved.crop));
        assert_eq!(moved.start, secs(11.5));
    }

    #[test]
    fn freeze_frame_refuses_what_it_cannot_hold() {
        let (mut p, v) = project(1);
        let still = still_source(&mut p);
        let before = p.clone();
        assert!(p.freeze_frame(v[0], secs(12.0), secs(2.0), still).is_none(), "outside the clip");
        assert!(p.freeze_frame(v[0], secs(4.0), Time::ZERO, still).is_none(), "no length");
        assert!(p.freeze_frame(v[0], secs(4.0), secs(1.0), 999).is_none(), "unknown still source");
        let audio = p.tracks_of(TrackKind::Audio).next().unwrap().clips[0].id;
        assert!(p.freeze_frame(audio, secs(4.0), secs(1.0), still).is_none(), "audio clips have no picture");
        assert_eq!(p, before, "a refusal changes nothing");
        // Freezing a freeze (a still clip) is pointless.
        let hold = p.freeze_frame(v[0], secs(4.0), secs(1.0), still).unwrap();
        assert!(p.freeze_frame(hold, secs(4.5), secs(1.0), still).is_none());
    }

    #[test]
    fn freeze_frame_of_a_reversed_and_sped_clip_splits_like_split() {
        let (mut p, v) = project(1);
        let still = still_source(&mut p);
        p.set_speed(&[v[0]], Speed::from_f64(2.0));
        p.set_reverse(&[v[0]], true);
        let before = p.clone();
        let new = p.freeze_frame(v[0], secs(2.0), secs(1.0), still).unwrap();
        // The halves are exactly what a plain split at that point gives, moved by the hold.
        let mut q = before;
        q.split(&[v[0]], secs(2.0));
        let (a, b) = (v1(&p), v1(&q));
        assert_eq!((a[0], a[2].2), (b[0], b[1].2));
        assert_eq!(p.clip(new).unwrap().1.duration, secs(1.0));
    }

    #[test]
    fn tracks_a_move_created_are_removed_once_empty() {
        let (mut p, v) = project(2);
        let audio = p.with_links(&[v[1]]).into_iter().find(|&id| id != v[1]).unwrap();
        let a1 = p.tracks_of(TrackKind::Audio).next().unwrap().id;
        let deliberate = p.add_track(TrackKind::Audio);
        // Two tracks down: A3 is made by the move.
        assert!(p.move_clips(&[audio], Time::ZERO, 0, 2));
        let made: Vec<bool> = p.tracks_of(TrackKind::Audio).map(|t| t.implicit).collect();
        assert_eq!(made, vec![false, false, true]);
        // One further: the new A4 holds it, the emptied A3 goes (A4 becomes A3).
        assert!(p.move_clips(&[audio], Time::ZERO, 0, 1));
        let names: Vec<&str> = p.tracks_of(TrackKind::Audio).map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["A1", "A2", "A3"], "the emptied A3 went");
        assert_eq!(p.track_of(audio), p.tracks_of(TrackKind::Audio).nth(2).map(|t| t.id));
        // Back to A1: every made track goes, the deliberate one stays.
        assert!(p.move_clips(&[audio], Time::ZERO, 0, -2));
        let ids: Vec<TrackId> = p.tracks_of(TrackKind::Audio).map(|t| t.id).collect();
        assert_eq!(ids, vec![a1, deliberate]);
        // A move several tracks past the last leaves no empty made tracks between.
        assert!(p.move_clips(&[audio], Time::ZERO, 0, 4));
        assert_eq!(p.tracks_of(TrackKind::Audio).count(), 3);
        assert!(p.move_clips(&[audio], Time::ZERO, 0, -2));
        // A made track that still holds a clip stays.
        let first_audio = p.with_links(&[v[0]]).into_iter().find(|&id| id != v[0]).unwrap();
        assert!(p.move_clips(&[audio, first_audio], Time::ZERO, 0, 2));
        assert!(p.move_clips(&[audio], Time::ZERO, 0, -2));
        assert_eq!(p.tracks_of(TrackKind::Audio).count(), 3);
        // The flag isn't written for ordinary tracks (old files re-save unchanged).
        let text = ron::to_string(&p).unwrap();
        assert_eq!(text.matches("implicit").count(), 1, "{text}");
    }
}

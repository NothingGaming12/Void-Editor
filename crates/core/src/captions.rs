//! Generated caption sets: text clips made together (from a transcription)
//! that are restyled and removed together.
//!
//! A caption is an ordinary text clip ([`crate::TextClip`]) on an ordinary
//! video track; what makes it part of a set is `TextClip::caption_set`, the
//! id of the set (taken from the project's one id counter, so it never
//! equals a clip id). Everything that works on text clips works on captions:
//! trims, splits (both halves stay in the set), fades, the properties panel.

use crate::project::{ClipId, NO_SOURCE, Project, StreamRef, TrackId, TrackKind, Transform};
use crate::text::{CaptionWord, TextAnim, TextClip, TextLoop, TextStyle};
use crate::time::Time;

/// Identity of a caption set (`TextClip::caption_set`; never 0).
pub type CaptionSetId = u64;

/// One caption to add: when it is on screen and what it says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CaptionItem {
    pub start: Time,
    pub duration: Time,
    pub text: String,
    /// When each word is said, relative to `start` (empty: no word timing).
    pub words: Vec<CaptionWord>,
}

impl Project {
    /// Add `items` as one caption set, all on the same video track (the first
    /// above V1 with room for every one, else a new track), each with `style`
    /// and `transform`. Items are taken in start order and an item that would
    /// overlap the one before it (or is empty) is skipped. Returns the set's
    /// id and its clips, or `None` if nothing could be added.
    pub fn add_caption_set(
        &mut self,
        items: &[CaptionItem],
        style: &TextStyle,
        transform: Transform,
    ) -> Option<(CaptionSetId, Vec<ClipId>)> {
        let mut items: Vec<&CaptionItem> = items.iter().filter(|i| i.duration > Time::ZERO).collect();
        items.sort_by_key(|i| i.start);
        let mut kept: Vec<&CaptionItem> = vec![];
        for item in items {
            if kept.last().is_none_or(|last| last.start + last.duration <= item.start) {
                kept.push(item);
            }
        }
        if kept.is_empty() {
            return None;
        }
        let track = self.caption_track(&kept);
        let set = self.next_id();
        let mut clips = vec![];
        for item in kept {
            let id = self.insert_clip(track, 0, StreamRef::Text, item.start, item.duration, None);
            if let Some(c) = self.clip_mut(id) {
                c.text = Some(TextClip {
                    text: item.text.clone(),
                    style: style.clone().clamped(),
                    caption_set: set,
                    words: item.words.clone(),
                    ..TextClip::default()
                });
                c.transform = transform.clamped();
            }
            clips.push(id);
        }
        debug_assert!(self.clip(clips[0]).is_some_and(|(_, c)| c.source == NO_SOURCE));
        Some((set, clips))
    }

    /// The first video track above V1 that is free for every item (a new one
    /// if none is).
    fn caption_track(&mut self, items: &[&CaptionItem]) -> TrackId {
        let free = self
            .tracks_of(TrackKind::Video)
            .skip(1)
            .find(|t| items.iter().all(|i| t.is_free(i.start, i.start + i.duration)))
            .map(|t| t.id);
        if let Some(id) = free {
            return id;
        }
        loop {
            let id = self.add_track(TrackKind::Video);
            if self.tracks_of(TrackKind::Video).count() > 1 {
                return id;
            }
        }
    }

    /// The set a clip belongs to, if it is a generated caption.
    pub fn caption_set_of(&self, clip: ClipId) -> Option<CaptionSetId> {
        self.clip(clip).and_then(|(_, c)| c.text.as_ref()).map(|t| t.caption_set).filter(|s| *s != 0)
    }

    /// Every caption set in the project, by id.
    pub fn caption_sets(&self) -> Vec<CaptionSetId> {
        let mut sets: Vec<CaptionSetId> = self
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter_map(|c| c.text.as_ref().map(|t| t.caption_set))
            .filter(|s| *s != 0)
            .collect();
        sets.sort_unstable();
        sets.dedup();
        sets
    }

    /// Every clip of a set, in timeline order.
    pub fn caption_set_clips(&self, set: CaptionSetId) -> Vec<ClipId> {
        let mut found: Vec<(Time, ClipId)> = self
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter(|c| c.text.as_ref().is_some_and(|t| t.caption_set == set))
            .map(|c| (c.start, c.id))
            .collect();
        found.sort();
        found.into_iter().map(|(_, id)| id).collect()
    }

    /// Remove a whole set (leaving the tracks). Returns whether anything went.
    pub fn remove_caption_set(&mut self, set: CaptionSetId) -> bool {
        let ids = self.caption_set_clips(set);
        self.delete(&ids);
        !ids.is_empty()
    }

    /// Give every clip of a set the same In and Out animation presets and emphasis.
    /// Returns whether anything changed.
    pub fn set_caption_anims(
        &mut self,
        set: CaptionSetId,
        anim_in: TextAnim,
        anim_out: TextAnim,
        emphasis: TextLoop,
    ) -> bool {
        let new = (anim_in.clamped(), anim_out.clamped(), emphasis.clamped());
        let mut changed = false;
        for id in self.caption_set_clips(set) {
            if let Some(t) = self.clip_mut(id).and_then(|c| c.text.as_mut())
                && (t.anim_in, t.anim_out, t.emphasis) != new
            {
                (t.anim_in, t.anim_out, t.emphasis) = new;
                changed = true;
            }
        }
        changed
    }

    /// Give every clip of a set `style` (and `transform`, when given),
    /// keeping each clip's words. Returns whether anything changed.
    pub fn set_caption_style(&mut self, set: CaptionSetId, style: &TextStyle, transform: Option<Transform>) -> bool {
        let style = style.clone().clamped();
        let mut changed = false;
        for id in self.caption_set_clips(set) {
            let Some(c) = self.clip_mut(id) else { continue };
            if let Some(t) = c.text.as_mut()
                && t.style != style
            {
                t.style = style.clone();
                changed = true;
            }
            if let Some(tr) = transform.map(Transform::clamped)
                && c.transform != tr
            {
                c.transform = tr;
                changed = true;
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Rational;

    fn t(s: f64) -> Time {
        Time::from_seconds(s)
    }

    fn items() -> Vec<CaptionItem> {
        vec![
            CaptionItem { start: t(1.0), duration: t(1.5), text: "Hello there".into(), ..Default::default() },
            CaptionItem { start: t(3.0), duration: t(2.0), text: "and welcome\nback".into(), ..Default::default() },
        ]
    }

    #[test]
    fn a_set_lands_on_one_track_above_v1() {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let style = TextStyle { size: 60.0, ..Default::default() };
        let (set, clips) = p.add_caption_set(&items(), &style, Transform { y: 0.3, ..Transform::IDENTITY }).unwrap();
        assert_eq!(clips.len(), 2);
        let tracks: Vec<_> = clips.iter().map(|c| p.clip(*c).unwrap().0.id).collect();
        assert_eq!(tracks[0], tracks[1]);
        let v: Vec<_> = p.tracks_of(TrackKind::Video).collect();
        assert!(v.len() >= 2 && v[0].clips.is_empty() && v[1].id == tracks[0], "V1 is left for footage");
        assert_ne!(set, 0);
        assert_eq!(p.caption_set_of(clips[1]), Some(set));
        assert_eq!(p.caption_set_clips(set), clips);
        let c = p.clip(clips[1]).unwrap().1;
        assert_eq!((c.start, c.duration, c.transform.y), (t(3.0), t(2.0), 0.3));
        assert_eq!(c.text.as_ref().unwrap().text, "and welcome\nback");
        assert!(c.is_text());
    }

    #[test]
    fn captions_avoid_occupied_tracks_and_skip_overlaps() {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        // Something already on V2 at 3 s: the set moves up to V3.
        p.add_text(TextClip::new("title"), t(3.5), t(1.0), 1);
        let mut it = items();
        it.push(CaptionItem { start: t(3.5), duration: t(1.0), text: "overlaps".into(), ..Default::default() }); // inside the second
        it.push(CaptionItem { start: t(9.0), duration: Time::ZERO, text: "empty".into(), ..Default::default() });
        let (_, clips) = p.add_caption_set(&it, &TextStyle::default(), Transform::IDENTITY).unwrap();
        assert_eq!(clips.len(), 2, "overlap and empty items are skipped");
        let track = p.clip(clips[0]).unwrap().0;
        assert_eq!(p.tracks_of(TrackKind::Video).position(|x| x.id == track.id), Some(2));
        assert!(p.add_caption_set(&[], &TextStyle::default(), Transform::IDENTITY).is_none());
    }

    #[test]
    fn a_set_is_restyled_and_removed_together() {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let (set, clips) = p.add_caption_set(&items(), &TextStyle::default(), Transform::IDENTITY).unwrap();
        let other = p.add_text(TextClip::new("not a caption"), t(20.0), t(1.0), 1);
        assert_eq!(p.caption_set_of(other), None);
        let style = TextStyle { size: 90.0, color: [255, 220, 0, 255], ..Default::default() };
        assert!(p.set_caption_style(set, &style, Some(Transform { y: 0.25, ..Transform::IDENTITY })));
        for id in &clips {
            let c = p.clip(*id).unwrap().1;
            assert_eq!((c.text.as_ref().unwrap().style.size, c.transform.y), (90.0, 0.25));
        }
        assert_eq!(p.clip(clips[0]).unwrap().1.text.as_ref().unwrap().text, "Hello there", "words are kept");
        assert_eq!(p.clip(other).unwrap().1.text.as_ref().unwrap().style.size, TextStyle::default().size);
        assert!(!p.set_caption_style(set, &style, Some(Transform { y: 0.25, ..Transform::IDENTITY })), "no-op");
        // A split half stays in the set; removal takes both halves and nothing else.
        let right = p.split(&[clips[1]], t(4.0));
        assert_eq!(p.caption_set_of(right[0]), Some(set));
        assert_eq!(p.caption_set_clips(set).len(), 3);
        assert!(p.remove_caption_set(set));
        assert!(p.caption_set_clips(set).is_empty());
        assert!(p.clip(other).is_some());
        assert!(!p.remove_caption_set(set));
    }

    #[test]
    fn the_picture_key_ignores_the_set() {
        let a = TextClip::new("hello");
        let b = TextClip { caption_set: 42, ..a.clone() };
        assert_eq!(a.picture_key(), b.picture_key());
    }
}

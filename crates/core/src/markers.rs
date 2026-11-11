//! Markers and chapters: named points on the timeline.
//!
//! A [`Marker`] is a time and an optional name. Markers are listed in time
//! order, never share a time, and move with ripple edits like zoom blocks do
//! (sync-lock). [`Project::chapters_text`] turns them into the `0:00 Name`
//! lines YouTube reads as chapters.

use crate::Time;
use crate::project::Project;
use serde::{Deserialize, Serialize};

pub type MarkerId = u64;

/// A point on the timeline, shown as a tick in the ruler.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub id: MarkerId,
    pub time: Time,
    /// Chapter title (may be empty).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

/// YouTube needs at least three chapters, each at least 10 s long, starting at 0:00.
pub const MIN_CHAPTER_SECONDS: f64 = 10.0;

/// `m:ss` (or `h:mm:ss` from an hour on), the form YouTube chapters use.
pub fn chapter_stamp(t: Time) -> String {
    let secs = t.as_seconds().max(0.0).floor() as u64;
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

fn chapter_lines<'a>(items: impl Iterator<Item = (Time, &'a str)>) -> String {
    let mut out = String::new();
    for (i, (time, name)) in items.enumerate() {
        let at = if i == 0 { Time::ZERO } else { time };
        let name = if name.is_empty() { format!("Chapter {}", i + 1) } else { name.to_string() };
        out.push_str(&format!("{} {name}\n", chapter_stamp(at)));
    }
    out
}

impl Project {
    pub fn marker(&self, id: MarkerId) -> Option<&Marker> {
        self.markers.iter().find(|m| m.id == id)
    }

    /// Add a marker at `at`. `None` when one already sits at that time.
    pub fn add_marker(&mut self, at: Time, name: &str) -> Option<MarkerId> {
        let at = at.max(Time::ZERO);
        if self.markers.iter().any(|m| m.time == at) {
            return None;
        }
        let id = self.next_id();
        self.markers.push(Marker { id, time: at, name: name.trim().to_string() });
        self.markers.sort_by_key(|m| m.time);
        Some(id)
    }

    /// Rename a marker; returns whether the name changed.
    pub fn rename_marker(&mut self, id: MarkerId, name: &str) -> bool {
        let name = name.trim();
        match self.markers.iter_mut().find(|m| m.id == id) {
            Some(m) if m.name != name => {
                m.name = name.to_string();
                true
            }
            _ => false,
        }
    }

    /// Move a marker to `to`; refused (false) when another marker is there.
    pub fn move_marker(&mut self, id: MarkerId, to: Time) -> bool {
        let to = to.max(Time::ZERO);
        if self.markers.iter().any(|m| m.time == to && m.id != id) {
            return false;
        }
        let Some(m) = self.markers.iter_mut().find(|m| m.id == id).filter(|m| m.time != to) else { return false };
        m.time = to;
        self.markers.sort_by_key(|m| m.time);
        true
    }

    pub fn delete_marker(&mut self, id: MarkerId) -> bool {
        let before = self.markers.len();
        self.markers.retain(|m| m.id != id);
        self.markers.len() != before
    }

    /// The first marker after `t`.
    pub fn next_marker(&self, t: Time) -> Option<&Marker> {
        self.markers.iter().find(|m| m.time > t)
    }

    /// The last marker before `t`.
    pub fn prev_marker(&self, t: Time) -> Option<&Marker> {
        self.markers.iter().rev().find(|m| m.time < t)
    }

    /// Ripple edits: markers at or after `from` move by `delta` like clips do.
    /// Two markers that end up on the same time keep the earlier one.
    pub(crate) fn shift_markers(&mut self, from: Time, delta: Time) {
        if self.markers.is_empty() || delta == Time::ZERO {
            return;
        }
        for m in self.markers.iter_mut().filter(|m| m.time >= from) {
            m.time = (m.time + delta).max(Time::ZERO);
        }
        self.fit_markers();
    }

    /// Sort, and drop a marker that shares its time with an earlier one.
    pub(crate) fn fit_markers(&mut self) {
        self.markers.sort_by_key(|m| m.time);
        self.markers.dedup_by_key(|m| m.time);
    }

    /// YouTube chapter lines: `0:00 Name`, in time order. The description
    /// must start at `0:00`, so the first line is always at 0:00 (a first
    /// marker later than that gives up its time to it). Markers without a
    /// name read "Chapter N".
    pub fn chapters_text(&self) -> String {
        chapter_lines(self.markers.iter().map(|m| (m.time, m.name.as_str())))
    }

    /// The chapters of an exported range: markers from `start` up to `end`,
    /// timed from the start of the range.
    pub fn chapters_text_in(&self, start: Time, end: Time) -> String {
        chapter_lines(
            self.markers.iter().filter(|m| m.time >= start && m.time < end).map(|m| (m.time - start, m.name.as_str())),
        )
    }

    /// Problems YouTube would have with these chapters (shown next to the
    /// copy button): fewer than three, or one shorter than ten seconds.
    pub fn chapter_warning(&self) -> Option<String> {
        if self.markers.is_empty() {
            return None;
        }
        if self.markers.len() < 3 {
            return Some("YouTube needs at least 3 chapters".into());
        }
        let short = self.markers.windows(2).any(|w| (w[1].time - w[0].time).as_seconds() < MIN_CHAPTER_SECONDS);
        short.then(|| format!("YouTube wants chapters of at least {MIN_CHAPTER_SECONDS:.0} s"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: f64) -> Time {
        Time::from_seconds(s)
    }

    #[test]
    fn add_rename_move_delete() {
        let mut p = Project::default();
        let b = p.add_marker(secs(20.0), " Boss ").unwrap();
        let a = p.add_marker(secs(5.0), "").unwrap();
        // Sorted by time, one per time, names trimmed.
        assert_eq!(p.markers.iter().map(|m| m.id).collect::<Vec<_>>(), vec![a, b]);
        assert_eq!(p.marker(b).unwrap().name, "Boss");
        assert!(p.add_marker(secs(5.0), "dup").is_none());
        assert!(p.rename_marker(a, "Intro") && !p.rename_marker(a, "Intro"));
        assert!(p.move_marker(a, secs(30.0)));
        assert_eq!(p.markers.iter().map(|m| m.id).collect::<Vec<_>>(), vec![b, a]);
        assert!(!p.move_marker(a, secs(20.0)), "onto another marker is refused");
        assert!(p.delete_marker(b) && !p.delete_marker(b));
        assert_eq!(p.markers.len(), 1);
    }

    #[test]
    fn next_and_previous() {
        let mut p = Project::default();
        for t in [2.0, 6.0, 9.0] {
            p.add_marker(secs(t), "");
        }
        assert_eq!(p.next_marker(secs(2.0)).unwrap().time, secs(6.0));
        assert_eq!(p.next_marker(secs(0.0)).unwrap().time, secs(2.0));
        assert!(p.next_marker(secs(9.0)).is_none());
        assert_eq!(p.prev_marker(secs(6.0)).unwrap().time, secs(2.0));
        assert!(p.prev_marker(secs(2.0)).is_none());
    }

    #[test]
    fn chapter_lines() {
        let mut p = Project::default();
        assert_eq!(p.chapters_text(), "");
        p.add_marker(secs(3725.0), "Outro");
        p.add_marker(secs(75.0), "Boss fight");
        p.add_marker(secs(0.0), "Intro");
        p.add_marker(secs(600.0), "");
        assert_eq!(p.chapters_text(), "0:00 Intro\n1:15 Boss fight\n10:00 Chapter 3\n1:02:05 Outro\n");
        // The first line is always 0:00, even when the first marker is later.
        let mut q = Project::default();
        q.add_marker(secs(8.0), "Start");
        assert_eq!(q.chapters_text(), "0:00 Start\n");
        // An exported range keeps its markers, timed from its start.
        assert_eq!(p.chapters_text_in(secs(70.0), secs(700.0)), "0:00 Boss fight\n8:50 Chapter 2\n");
    }

    #[test]
    fn chapter_warnings() {
        let mut p = Project::default();
        assert!(p.chapter_warning().is_none());
        p.add_marker(secs(0.0), "a");
        p.add_marker(secs(30.0), "b");
        assert!(p.chapter_warning().unwrap().contains("3 chapters"));
        p.add_marker(secs(35.0), "c");
        assert!(p.chapter_warning().unwrap().contains("10 s"));
        p.move_marker(p.markers[2].id, secs(60.0));
        assert!(p.chapter_warning().is_none());
    }

    #[test]
    fn stamps() {
        assert_eq!(chapter_stamp(secs(0.0)), "0:00");
        assert_eq!(chapter_stamp(secs(59.99)), "0:59");
        assert_eq!(chapter_stamp(secs(600.0)), "10:00");
        assert_eq!(chapter_stamp(secs(3600.0)), "1:00:00");
    }

    #[test]
    fn ripple_moves_markers_with_the_clips() {
        let mut p = Project::default();
        p.add_marker(secs(5.0), "before");
        p.add_marker(secs(20.0), "after");
        p.shift_markers(secs(10.0), secs(3.0));
        assert_eq!(p.markers[0].time, secs(5.0));
        assert_eq!(p.markers[1].time, secs(23.0));
        // A shift left that lands on another marker keeps the earlier one.
        p.shift_markers(secs(10.0), secs(-18.0));
        assert_eq!(p.markers.len(), 1);
        assert_eq!(p.markers[0].name, "before");
    }
}

//! Project and timeline model.
//!
//! Tracks hold non-overlapping clips sorted by start time. Video tracks stack
//! upwards (V2 draws over V1). Source files with several audio streams are
//! placed as one video clip plus one *linked* audio clip per stream, each on
//! its own audio track.

use crate::file::Fingerprint;
use crate::{Rational, Time};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub type SourceId = u32;
pub type TrackId = u32;
pub type ClipId = u64;
pub type LinkId = u64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceVideo {
    pub width: u32,
    pub height: u32,
    pub frame_rate: Rational,
    /// FFmpeg codec name ("h264", "hevc", "av1", ...).
    pub codec: String,
    /// Average video bitrate in bit/s (0 if unknown).
    pub bit_rate: u64,
    /// Ordinary video, a still image, or an animated image (GIF/WebP).
    #[serde(default)]
    pub kind: VideoKind,
}

/// What kind of picture a source's video stream is.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoKind {
    #[default]
    Video,
    /// A single image (PNG, JPEG, WebP, single-frame GIF): shown for the whole
    /// clip, which can be any length.
    Still,
    /// An animated GIF or WebP: plays like video.
    Animated,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceAudio {
    /// Stream index inside the file.
    pub stream: usize,
    pub channels: u32,
    pub sample_rate: u32,
    pub title: Option<String>,
}

/// An imported media file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub id: SourceId,
    pub path: PathBuf,
    pub name: String,
    pub duration: Time,
    pub video: Option<SourceVideo>,
    pub audio: Vec<SourceAudio>,
    /// Identity of the file's content when it was imported or relinked, used
    /// to detect moved or replaced media on load (`None`: not computed).
    #[serde(default)]
    pub fingerprint: Option<Fingerprint>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    Video,
    Audio,
}

/// Which stream of the source a clip plays.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StreamRef {
    Video,
    /// Audio stream index inside the file.
    Audio(usize),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: ClipId,
    pub source: SourceId,
    pub stream: StreamRef,
    /// Position on the timeline.
    pub start: Time,
    /// Offset into the source where the clip begins.
    pub source_in: Time,
    pub duration: Time,
    /// Clips sharing a link id move/trim together (video + its audio streams).
    pub link: Option<LinkId>,
    /// Clip volume in dB (0 = unchanged).
    pub gain_db: f32,
    /// Fade-in and fade-out lengths (`fade_in + fade_out <= duration`).
    pub fade_in: Time,
    pub fade_out: Time,
}

impl Clip {
    pub fn end(&self) -> Time {
        self.start + self.duration
    }

    pub fn contains(&self, t: Time) -> bool {
        t >= self.start && t < self.end()
    }

    /// Source time shown/heard at timeline time `t`.
    pub fn source_time(&self, t: Time) -> Time {
        self.source_in + (t - self.start)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: TrackId,
    pub kind: TrackKind,
    pub name: String,
    /// Sorted by `start`, non-overlapping.
    pub clips: Vec<Clip>,
    /// Track volume in dB (audio tracks).
    pub volume_db: f32,
    pub mute: bool,
    pub solo: bool,
}

impl Track {
    pub fn clip_at(&self, t: Time) -> Option<&Clip> {
        let i = self.clips.partition_point(|c| c.start <= t);
        self.clips[..i].last().filter(|c| c.contains(t))
    }

    /// First clip starting at or after `t`.
    pub fn next_clip_after(&self, t: Time) -> Option<&Clip> {
        let i = self.clips.partition_point(|c| c.start < t);
        self.clips.get(i)
    }

    pub fn is_free(&self, start: Time, end: Time) -> bool {
        self.clips.iter().all(|c| c.end() <= start || c.start >= end)
    }

    pub(crate) fn insert(&mut self, clip: Clip) {
        let i = self.clips.partition_point(|c| c.start < clip.start);
        self.clips.insert(i, clip);
    }
}

/// The topmost visible video clip at a time, resolved for playback.
#[derive(Clone, Debug)]
pub struct VideoHit<'a> {
    pub clip: &'a Clip,
    pub source: &'a Source,
    pub source_time: Time,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub frame_rate: Rational,
    pub width: u32,
    pub height: u32,
    pub sources: Vec<Source>,
    /// Video tracks (bottom → top) and audio tracks, in creation order per kind.
    pub tracks: Vec<Track>,
    /// In / out marks (I / O), used for range export.
    pub in_point: Option<Time>,
    pub out_point: Option<Time>,
    next_id: u64,
}

impl Default for Project {
    fn default() -> Self {
        Self::new(Rational::new(60, 1), 1920, 1080)
    }
}

impl Project {
    pub fn new(frame_rate: Rational, width: u32, height: u32) -> Self {
        let mut p = Self {
            frame_rate,
            width,
            height,
            sources: vec![],
            tracks: vec![],
            in_point: None,
            out_point: None,
            next_id: 1,
        };
        p.add_track(TrackKind::Video);
        p.add_track(TrackKind::Audio);
        p
    }

    pub(crate) fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id - 1
    }

    pub(crate) fn set_next_id(&mut self, next: u64) {
        self.next_id = next;
    }

    /// Make a loaded project consistent: clips sorted per track, and the id
    /// counter past every id in use (a hand-edited file can't cause id reuse).
    /// Never drops anything.
    pub fn repair(&mut self) {
        let mut max = 0u64;
        for s in &self.sources {
            max = max.max(s.id as u64);
        }
        for t in &mut self.tracks {
            max = max.max(t.id as u64);
            t.clips.sort_by_key(|c| c.start);
            for c in &t.clips {
                max = max.max(c.id).max(c.link.unwrap_or(0));
            }
        }
        self.next_id = self.next_id.max(max + 1);
    }

    pub fn add_source(&mut self, mut source: Source) -> SourceId {
        source.id = self.next_id() as SourceId;
        let id = source.id;
        self.sources.push(source);
        id
    }

    /// Number of timeline clips that use a source.
    pub fn clips_using(&self, id: SourceId) -> usize {
        self.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.source == id).count()
    }

    /// Remove a source and every clip that uses it. Returns the number of
    /// clips removed, or `None` if there is no such source. Ids are never
    /// reused, so undo (restoring a snapshot) brings both back intact.
    pub fn remove_source(&mut self, id: SourceId) -> Option<usize> {
        let i = self.sources.iter().position(|s| s.id == id)?;
        self.sources.remove(i);
        let mut removed = 0;
        for t in &mut self.tracks {
            let before = t.clips.len();
            t.clips.retain(|c| c.source != id);
            removed += before - t.clips.len();
        }
        Some(removed)
    }

    pub fn source(&self, id: SourceId) -> Option<&Source> {
        self.sources.iter().find(|s| s.id == id)
    }

    pub fn add_track(&mut self, kind: TrackKind) -> TrackId {
        let n = self.tracks.iter().filter(|t| t.kind == kind).count() + 1;
        let name = match kind {
            TrackKind::Video => format!("V{n}"),
            TrackKind::Audio => format!("A{n}"),
        };
        let id = self.next_id() as TrackId;
        self.tracks.push(Track { id, kind, name, clips: vec![], volume_db: 0.0, mute: false, solo: false });
        id
    }

    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    pub(crate) fn track_mut(&mut self, id: TrackId) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.id == id)
    }

    /// Tracks of one kind in stacking order (V1 first / A1 first).
    pub fn tracks_of(&self, kind: TrackKind) -> impl DoubleEndedIterator<Item = &Track> {
        self.tracks.iter().filter(move |t| t.kind == kind)
    }

    /// The marked in→out range, if both are set and ordered.
    pub fn marked_range(&self) -> Option<(Time, Time)> {
        match (self.in_point, self.out_point) {
            (Some(a), Some(b)) if b > a => Some((a, b)),
            (Some(a), None) if self.duration() > a => Some((a, self.duration())),
            (None, Some(b)) if b > Time::ZERO => Some((Time::ZERO, b)),
            _ => None,
        }
    }

    /// End of the last clip.
    pub fn duration(&self) -> Time {
        self.tracks.iter().flat_map(|t| t.clips.last()).map(Clip::end).max().unwrap_or(Time::ZERO)
    }

    pub fn clip(&self, id: ClipId) -> Option<(&Track, &Clip)> {
        self.tracks.iter().find_map(|t| t.clips.iter().find(|c| c.id == id).map(|c| (t, c)))
    }

    /// Topmost video clip at `t` (what the preview shows until compositing lands).
    pub fn top_video_at(&self, t: Time) -> Option<VideoHit<'_>> {
        self.tracks_of(TrackKind::Video).rev().find_map(|track| {
            let clip = track.clip_at(t)?;
            let source = self.source(clip.source)?;
            Some(VideoHit { clip, source, source_time: clip.source_time(t) })
        })
    }

    /// Place a source at `at`: its video on the lowest video track with room
    /// (adding tracks as needed), and audio stream *k* on the k-th audio track
    /// at or above which there is room. All clips are linked. Returns the clip ids.
    pub fn place_source(&mut self, source: SourceId, at: Time) -> Vec<ClipId> {
        let Some(src) = self.source(source).cloned() else { return vec![] };
        let dur = src.duration;
        let link = (src.video.is_some() as usize + src.audio.len() > 1).then(|| self.next_id());
        let mut ids = vec![];

        if src.video.is_some() {
            let track = self.free_track(TrackKind::Video, 0, at, at + dur);
            ids.push(self.insert_clip(track, source, StreamRef::Video, at, dur, link));
        }
        let mut min_audio_track = 0;
        for a in &src.audio {
            let track = self.free_track(TrackKind::Audio, min_audio_track, at, at + dur);
            min_audio_track = self.tracks_of(TrackKind::Audio).position(|t| t.id == track).unwrap() + 1;
            ids.push(self.insert_clip(track, source, StreamRef::Audio(a.stream), at, dur, link));
        }
        ids
    }

    /// Place at the end of the timeline.
    pub fn append_source(&mut self, source: SourceId) -> Vec<ClipId> {
        let at = self.duration();
        self.place_source(source, at)
    }

    /// First track of `kind` (from the `min`-th) free over `[start, end)`; creates one if none.
    fn free_track(&mut self, kind: TrackKind, min: usize, start: Time, end: Time) -> TrackId {
        if let Some(t) = self.tracks_of(kind).skip(min).find(|t| t.is_free(start, end)) {
            return t.id;
        }
        loop {
            let id = self.add_track(kind);
            if self.tracks_of(kind).count() > min {
                return id;
            }
        }
    }

    pub(crate) fn insert_clip(
        &mut self,
        track: TrackId,
        source: SourceId,
        stream: StreamRef,
        start: Time,
        duration: Time,
        link: Option<LinkId>,
    ) -> ClipId {
        let id = self.next_id();
        let clip = Clip {
            id,
            source,
            stream,
            start,
            source_in: Time::ZERO,
            duration,
            link,
            gain_db: 0.0,
            fade_in: Time::ZERO,
            fade_out: Time::ZERO,
        };
        self.track_mut(track).expect("track exists").insert(clip);
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(audio_streams: usize, secs: f64) -> Source {
        Source {
            id: 0,
            path: "x.mp4".into(),
            name: "x".into(),
            duration: Time::from_seconds(secs),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: Rational::new(60, 1),
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: (0..audio_streams)
                .map(|i| SourceAudio { stream: i + 1, channels: 2, sample_rate: 48000, title: None })
                .collect(),
            fingerprint: None,
        }
    }

    #[test]
    fn multi_stream_source_splits_into_linked_audio_tracks() {
        let mut p = Project::default();
        let s = p.add_source(src(2, 10.0));
        let ids = p.place_source(s, Time::ZERO);
        assert_eq!(ids.len(), 3);
        assert_eq!(p.tracks_of(TrackKind::Audio).count(), 2);
        let links: Vec<_> = ids.iter().map(|&id| p.clip(id).unwrap().1.link).collect();
        assert!(links[0].is_some() && links.iter().all(|l| *l == links[0]));
        let a: Vec<_> = p.tracks_of(TrackKind::Audio).map(|t| t.clips[0].stream).collect();
        assert_eq!(a, vec![StreamRef::Audio(1), StreamRef::Audio(2)]);
    }

    #[test]
    fn remove_source_takes_its_clips() {
        let mut p = Project::default();
        let a = p.add_source(src(2, 10.0));
        let b = p.add_source(src(1, 10.0));
        p.append_source(a);
        p.append_source(b);
        p.append_source(a);
        assert_eq!(p.clips_using(a), 6);
        assert_eq!(p.remove_source(a), Some(6));
        assert!(p.source(a).is_none());
        assert_eq!(p.tracks.iter().map(|t| t.clips.len()).sum::<usize>(), 2);
        assert!(p.tracks.iter().flat_map(|t| &t.clips).all(|c| c.source == b));
        assert_eq!(p.remove_source(a), None);
        assert_eq!(p.remove_source(b), Some(2));
        assert_eq!(p.duration(), Time::ZERO);
    }

    #[test]
    fn marked_range_rules() {
        let mut p = Project::default();
        let s = p.add_source(src(1, 10.0));
        p.append_source(s);
        let t = Time::from_seconds;
        assert_eq!(p.marked_range(), None);
        p.in_point = Some(t(2.0));
        assert_eq!(p.marked_range(), Some((t(2.0), t(10.0))), "in only: to the end");
        p.out_point = Some(t(4.0));
        assert_eq!(p.marked_range(), Some((t(2.0), t(4.0))));
        p.in_point = None;
        assert_eq!(p.marked_range(), Some((Time::ZERO, t(4.0))), "out only: from the start");
        p.in_point = Some(t(5.0));
        assert_eq!(p.marked_range(), None, "out before in");
    }

    #[test]
    fn append_goes_to_end_and_overlap_goes_up() {
        let mut p = Project::default();
        let s = p.add_source(src(1, 10.0));
        p.append_source(s);
        p.append_source(s);
        let v1 = p.tracks_of(TrackKind::Video).next().unwrap();
        assert_eq!(v1.clips.len(), 2);
        assert_eq!(v1.clips[1].start, Time::from_seconds(10.0));
        // Overlapping placement lands on V2.
        p.place_source(s, Time::from_seconds(5.0));
        assert_eq!(p.tracks_of(TrackKind::Video).count(), 2);
        let hit = p.top_video_at(Time::from_seconds(6.0)).unwrap();
        assert_eq!(hit.source_time, Time::from_seconds(1.0));
        assert_eq!(p.duration(), Time::from_seconds(20.0));
    }

    #[test]
    fn clip_lookup_edges() {
        let mut p = Project::default();
        let s = p.add_source(src(0, 2.0));
        p.place_source(s, Time::from_seconds(1.0));
        let v1 = p.tracks_of(TrackKind::Video).next().unwrap();
        assert!(v1.clip_at(Time::from_seconds(0.999)).is_none());
        assert!(v1.clip_at(Time::from_seconds(1.0)).is_some());
        assert!(v1.clip_at(Time::from_seconds(3.0)).is_none());
        assert_eq!(v1.next_clip_after(Time::ZERO).unwrap().start, Time::from_seconds(1.0));
    }
}

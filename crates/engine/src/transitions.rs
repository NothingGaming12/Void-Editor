//! Which pictures a video track shows at a time, shared by the preview
//! ([`crate::Player::layers`]) and export so both blend transitions alike.

use void_core::{Clip, Time, Track};
use void_render::Mix;

/// Compositor slots of a track's second sub-lane (the first uses the track id).
pub(crate) const PAIR_SLOT_BASE: u64 = 1 << 33;

/// The compositor slot for sub-lane `sub` of `track`.
pub(crate) fn slot(track: void_core::TrackId, sub: usize) -> u64 {
    if sub == 0 { track as u64 } else { PAIR_SLOT_BASE + track as u64 }
}

/// One picture of a track: the clip it comes from, the sub-lane that decodes
/// it, and its share of a transition (`None` outside transitions).
pub(crate) struct Part<'a> {
    pub sub: usize,
    /// The clip as on the timeline (transform, crop, key), not the extended one.
    pub clip: &'a Clip,
    pub mix: Option<(u64, Mix)>,
}

/// The first non-text clip of `lane` covering `t`.
pub(crate) fn clip_at(lane: &[Clip], t: Time) -> Option<&Clip> {
    let i = lane.partition_point(|c| c.start <= t);
    lane[..i].last().filter(|c| c.contains(t) && !c.is_synthetic())
}

/// The footage pictures `track` shows at `t`, bottom first: one clip, or in a
/// transition the outgoing clip then the incoming one, each with its weight
/// ([`void_render::transition_mix_of`]; a side with no weight is left out).
/// `lanes` are the track's [`Track::resolved_lanes`].
pub(crate) fn parts<'a>(track: &'a Track, lanes: &[Vec<Clip>; 2], t: Time, canvas: [u32; 2]) -> Vec<Part<'a>> {
    let sub_of = |id| (0..2).find(|&s| clip_at(&lanes[s], t).is_some_and(|c| c.id == id));
    let original = |id| track.clips.iter().find(|c| c.id == id);
    let Some(active) = track.transition_at(t) else {
        let clip = track.clip_at(t).filter(|c| !c.is_synthetic());
        return clip.and_then(|c| Some(Part { sub: sub_of(c.id)?, clip: c, mix: None })).into_iter().collect();
    };
    [(active.outgoing, false), (active.incoming, true)]
        .into_iter()
        .filter_map(|(id, incoming)| {
            let mix = void_render::transition_mix_of(&active.transition, active.progress, incoming, canvas)?;
            Some(Part { sub: sub_of(id)?, clip: original(id)?, mix: Some((track.id as u64, mix)) })
        })
        .collect()
}

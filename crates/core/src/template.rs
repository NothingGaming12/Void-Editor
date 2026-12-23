//! Project templates: what a new project can start from.
//!
//! A template is an ordinary project reduced to what repeats from video to
//! video: the frame size and rate, the tracks with their volumes, the look of
//! new text ([`Project::text_look`]) and, if wanted, some clips (an intro and
//! an outro) pushed together.

use crate::project::{ClipId, Project};
use crate::time::Time;
use crate::{CaptionStyle, TextClip};
use std::collections::BTreeSet;

impl Project {
    /// This project as a template that keeps the clips `keep` (and what is
    /// linked to them) without the gaps between them. `look`: the text clip
    /// whose look new text gets; else the project's own stays.
    pub fn as_template(&self, keep: &[ClipId], look: Option<ClipId>) -> Project {
        let mut p = self.clone();
        if let Some((_, c)) = look.and_then(|id| self.clip(id))
            && let Some(text) = &c.text
        {
            p.text_look = Some(Box::new(CaptionStyle::from_clip("", text, c.transform, self.height)));
        }
        let keep = self.with_links(keep);
        let gone: Vec<ClipId> =
            p.tracks.iter().flat_map(|t| t.clips.iter()).map(|c| c.id).filter(|id| !keep.contains(id)).collect();
        // Before the clips go: their times are where the gaps are.
        let mut spans: Vec<(Time, Time)> =
            keep.iter().filter_map(|&id| self.clip(id)).map(|(_, c)| (c.start, c.end())).collect();
        spans.sort();
        p.delete(&gone);
        p.markers = Default::default();
        (p.in_point, p.out_point) = (None, None);
        for t in &mut p.tracks {
            t.solo = false;
        }
        let (mut gaps, mut at) = (vec![], Time::ZERO);
        for (a, b) in spans {
            if a > at {
                gaps.push((at, a));
            }
            at = at.max(b);
        }
        if at == Time::ZERO {
            // Nothing kept: no blocks either.
            (p.zooms, p.blurs, p.shakes) = Default::default();
        } else {
            let end = [p.zooms.iter().map(|z| z.start + z.duration).max(), p.blurs.iter().map(|z| z.end()).max()];
            let end = end.into_iter().flatten().chain(p.shakes.iter().map(|z| z.start + z.duration)).max();
            if let Some(end) = end.filter(|e| *e > at) {
                p.delete_blocks_within(at, end);
            }
            p.ripple_cut(&gaps);
        }
        p.fit_ramps();
        p.fit_transitions();
        let sources: BTreeSet<_> = p.tracks.iter().flat_map(|t| t.clips.iter()).map(|c| c.source).collect();
        p.sources = self.sources.iter().filter(|s| sources.contains(&s.id)).cloned().collect::<Vec<_>>().into();
        if p.tracks.iter().all(|t| t.clips.iter().all(|c| c.color.is_none())) {
            p.luts = Default::default();
        }
        p
    }

    /// A text clip as the project wants new ones to look, and its place.
    pub fn new_text(&self) -> (TextClip, crate::Transform) {
        let (mut text, place) = (TextClip::default(), crate::Transform::default());
        let Some(look) = &self.text_look else { return (text, place) };
        text.style = look.style_for(self.height).clamped();
        text.anim_in = look.anim_in.clamped();
        text.anim_out = look.anim_out.clamped();
        text.emphasis = look.emphasis.clamped();
        (text, look.transform(place))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rational, Source, SourceVideo, TrackKind};

    fn t(s: f64) -> Time {
        Time::from_seconds(s)
    }

    fn project() -> (Project, Vec<ClipId>) {
        let mut p = Project::new(Rational::new(60, 1), 1080, 1920);
        let mut ids = vec![];
        for (i, at) in [(0, 2.0), (1, 10.0), (2, 30.0)] {
            let src = p.add_source(Source {
                id: 0,
                path: format!("/clips/{i}.mp4").into(),
                name: format!("{i}"),
                duration: t(5.0),
                video: Some(SourceVideo {
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::new(60, 1),
                    codec: String::new(),
                    bit_rate: 0,
                    kind: Default::default(),
                }),
                audio: vec![crate::SourceAudio { stream: 1, channels: 2, sample_rate: 48_000, title: None }],
                fingerprint: None,
            });
            ids.push(p.place_source_at(src, t(at), 0)[0]);
        }
        p.add_track(TrackKind::Audio);
        p.tracks[1].volume_db = -6.0;
        p.tracks[1].solo = true;
        p.add_zoom(t(3.0), t(1.0)).unwrap();
        p.add_zoom(t(11.0), t(1.0)).unwrap();
        p.add_zoom(t(50.0), t(1.0)).unwrap();
        p.add_marker(t(12.0), "x");
        p.in_point = Some(t(1.0));
        (p, ids)
    }

    #[test]
    fn a_bare_template_keeps_the_setup_only() {
        let (p, _) = project();
        let out = p.as_template(&[], None);
        assert_eq!((out.width, out.height, out.frame_rate), (1080, 1920, p.frame_rate));
        assert_eq!(out.tracks.len(), p.tracks.len());
        assert_eq!((out.tracks[1].volume_db, out.tracks[1].solo), (-6.0, false));
        assert_eq!(out.duration(), Time::ZERO);
        assert!(out.sources.is_empty() && out.zooms.is_empty() && out.markers.is_empty() && out.in_point.is_none());
    }

    #[test]
    fn intro_and_outro_are_kept_together() {
        let (p, ids) = project();
        let mut out = p.as_template(&[ids[0], ids[2]], None);
        assert_eq!(out.duration(), t(10.0));
        let (_, intro) = out.clip(ids[0]).unwrap();
        let (_, outro) = out.clip(ids[2]).unwrap();
        assert_eq!((intro.start, outro.start), (Time::ZERO, t(5.0)));
        assert!(out.clip(ids[1]).is_none());
        assert_eq!(out.tracks.iter().map(|t| t.clips.len()).sum::<usize>(), 4, "their sound comes along");
        assert_eq!(out.sources.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["0", "2"]);
        assert_eq!(out.zooms.iter().map(|z| z.start).collect::<Vec<_>>(), [t(1.0)], "only the intro's zoom");
        // A usable project: nothing to repair, and new ids are free ones.
        assert!(out.repair().is_empty());
        let id = out.add_text(TextClip::new("x"), t(20.0), t(1.0), 0);
        assert!(p.clip(id).is_none());
    }

    #[test]
    fn new_text_takes_the_look_of_the_chosen_clip() {
        let (mut p, _) = project();
        assert_eq!(p.new_text(), (TextClip::default(), crate::Transform::default()));
        let mut text = TextClip::new("Title");
        text.style.size = 100.0;
        text.style.bold = true;
        let id = p.add_text(text, t(0.0), t(1.0), 1);
        let mut out = p.as_template(&[], Some(id));
        let (new, _) = out.new_text();
        assert_eq!((new.style.size, new.style.bold), (100.0, true));
        assert_eq!(new.text, TextClip::default().text, "the look, not the words");
        out.height = 960;
        assert_eq!(out.new_text().0.style.size, 50.0, "sizes follow the frame");
        // It travels with the project file, and with a template of a template.
        let saved = crate::file::to_string(&crate::file::ProjectFile::new(out.clone()));
        assert_eq!(crate::file::from_str(&saved).unwrap().project, out);
        assert_eq!(out.as_template(&[], None).text_look, out.text_look);
    }
}

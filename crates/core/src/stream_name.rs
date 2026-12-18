//! Names of a source's audio streams for people (display only: nothing here
//! changes what a project stores).
//!
//! A stream's stored title is its `title` tag, else its `handler_name`
//! (MP4 keeps a stream's name there). Muxers that have no name to give write
//! a generic default instead (FFmpeg's `SoundHandler`, Apple's `Core Media
//! Audio`, ...): those count as no name. A stream with no name of its own is
//! called by its position and channel layout: `Audio 2 (mono)`. The timeline
//! and the Auto captions dialog both name streams through
//! [`SourceAudio::label`], so they always agree.

use crate::project::{Source, SourceAudio};

/// Default handler names written by muxers and devices when a stream has no
/// name of its own (compared ignoring case and surrounding spaces).
pub const PLACEHOLDER_NAMES: [&str; 24] = [
    "SoundHandler",
    "VideoHandler",
    "SubtitleHandler",
    "DataHandler",
    "SoundHandle",
    "VideoHandle",
    "Sound Media Handler",
    "Video Media Handler",
    "Core Media Audio",
    "Core Media Video",
    "Apple Sound Media Handler",
    "Apple Video Media Handler",
    "GPAC ISO Audio Handler",
    "GPAC ISO Video Handler",
    "L-SMASH Audio Handler",
    "L-SMASH Video Handler",
    "Bento4 Sound Handler",
    "Bento4 Video Handler",
    "MainConcept MP4 Sound Media Handler",
    "ISO Media file produced by Google Inc.",
    "OBS Audio Handler",
    "OBS Video Handler",
    "Stereo",
    "Mono",
];

/// Whether `name` is no real name: empty, or a muxer's default (see
/// [`PLACEHOLDER_NAMES`]; also any other "... Sound/Audio/Media/Video
/// Handler").
pub fn is_placeholder(name: &str) -> bool {
    let n = name.trim();
    if n.is_empty() || PLACEHOLDER_NAMES.iter().any(|p| p.eq_ignore_ascii_case(n)) {
        return true;
    }
    let lower = n.to_ascii_lowercase();
    (lower.ends_with("handler") || lower.ends_with("handle"))
        && ["sound", "audio", "media", "video"].iter().any(|k| lower.contains(k))
}

/// A channel count for people: `mono`, `stereo`, `5.1`, `7.1`, else
/// `N channels` (`None` when unknown).
pub fn channel_layout(channels: u32) -> Option<String> {
    match channels {
        0 => None,
        1 => Some("mono".into()),
        2 => Some("stereo".into()),
        6 => Some("5.1".into()),
        8 => Some("7.1".into()),
        n => Some(format!("{n} channels")),
    }
}

impl SourceAudio {
    /// The stream's own name (its title, else its handler name), `None` when
    /// it has none or only a muxer's default.
    pub fn name(&self) -> Option<&str> {
        self.title.as_deref().map(str::trim).filter(|t| !is_placeholder(t))
    }

    /// The stream's name for people: its own name, else `Audio N (layout)`
    /// where `number` is its 1-based position among the file's audio streams.
    pub fn label(&self, number: usize) -> String {
        match self.name() {
            Some(n) => n.to_string(),
            None => match channel_layout(self.channels) {
                Some(layout) => format!("Audio {number} ({layout})"),
                None => format!("Audio {number}"),
            },
        }
    }
}

impl Source {
    /// [`SourceAudio::label`] of the audio stream with ffmpeg index `stream`
    /// (`None` when the file has no such stream).
    pub fn audio_label(&self, stream: usize) -> Option<String> {
        let n = self.audio.iter().position(|a| a.stream == stream)?;
        Some(self.audio[n].label(n + 1))
    }

    /// The label of an audio clip of this file's stream `stream` on the
    /// timeline: `rec.mp4 · Mic`, `rec.mp4 · Audio 2 (mono)` (the file name
    /// alone for a stream it does not have).
    pub fn audio_clip_label(&self, stream: usize) -> String {
        match self.audio_label(stream) {
            Some(l) => format!("{} · {l}", self.name),
            None => self.name.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio(stream: usize, channels: u32, title: Option<&str>) -> SourceAudio {
        SourceAudio { stream, channels, sample_rate: 48_000, title: title.map(str::to_string) }
    }

    #[test]
    fn real_names_are_kept_and_placeholders_are_not_names() {
        // A title (MKV) or a handler name (MP4) both reach `title` on import.
        assert_eq!(audio(1, 1, Some("Mic")).name(), Some("Mic"));
        assert_eq!(audio(1, 1, Some("  Game audio ")).name(), Some("Game audio"));
        for p in [
            "SoundHandler",
            "soundhandler",
            " SoundHandler ",
            "VideoHandler",
            "Core Media Audio",
            "Apple Sound Media Handler",
            "GPAC ISO Audio Handler",
            "OBS Audio Handler",
            "Some Encoder Sound Handler",
            "SoundHandle",
            "",
            "   ",
        ] {
            assert!(is_placeholder(p), "{p:?}");
            assert_eq!(audio(1, 2, Some(p)).name(), None, "{p:?}");
        }
        assert_eq!(audio(1, 2, None).name(), None);
        // Names that merely contain such words are real.
        for real in ["Mic", "Handler commentary", "Discord", "Desktop Audio", "Media player"] {
            assert!(!is_placeholder(real), "{real}");
        }
    }

    #[test]
    fn unnamed_streams_are_called_by_position_and_layout() {
        assert_eq!(audio(1, 1, None).label(1), "Audio 1 (mono)");
        assert_eq!(audio(2, 2, Some("SoundHandler")).label(2), "Audio 2 (stereo)");
        assert_eq!(audio(3, 6, None).label(3), "Audio 3 (5.1)");
        assert_eq!(audio(3, 8, None).label(3), "Audio 3 (7.1)");
        assert_eq!(audio(3, 4, None).label(3), "Audio 3 (4 channels)");
        assert_eq!(audio(3, 0, None).label(3), "Audio 3");
        assert_eq!(audio(2, 1, Some("Mic")).label(2), "Mic");
    }

    #[test]
    fn a_source_numbers_its_audio_streams_from_one() {
        let src = Source {
            id: 1,
            path: "/rec.mp4".into(),
            name: "rec.mp4".into(),
            duration: crate::Time::from_seconds(10.0),
            video: None,
            audio: vec![audio(1, 2, Some("SoundHandler")), audio(2, 1, Some("Mic"))],
            fingerprint: None,
        };
        assert_eq!(src.audio_label(1).as_deref(), Some("Audio 1 (stereo)"));
        assert_eq!(src.audio_label(2).as_deref(), Some("Mic"));
        assert_eq!(src.audio_label(7), None);
        assert_eq!(src.audio_clip_label(1), "rec.mp4 · Audio 1 (stereo)");
        assert_eq!(src.audio_clip_label(2), "rec.mp4 · Mic");
        assert_eq!(src.audio_clip_label(7), "rec.mp4");
    }
}

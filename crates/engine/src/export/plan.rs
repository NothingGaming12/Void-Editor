//! Planning an export: the range, the size estimate, how the frame is placed
//! in the output, and the hooks of the size-limit fit ([`crate::size_fit`]).

use super::{AUDIO_RATE, AudioFormat, ExportSettings, Framing, Preset};
use void_core::{Project, Time, TrackKind};

/// Estimated size of the finished file in bytes, for the dialog. Video is the
/// bitrate × duration (VBR usually lands a little under it); audio is its
/// bitrate × duration × streams, or the PCM rate for WAV (24-bit) and about
/// 60 % of that for FLAC. `audio_streams` is the number of audio streams
/// written (1 for a mixdown).
pub fn estimate_size(s: &ExportSettings, seconds: f64, audio_streams: usize) -> u64 {
    let seconds = seconds.max(0.0);
    let streams = if s.audio_only { 1 } else { audio_streams } as f64;
    let audio_bps = match s.audio_format {
        AudioFormat::Wav => AUDIO_RATE as f64 * 2.0 * 3.0 * 8.0,
        AudioFormat::Flac => AUDIO_RATE as f64 * 2.0 * 3.0 * 8.0 * 0.6,
        f => s.audio_kbps.unwrap_or_else(|| f.default_kbps(audio_streams)) as f64 * 1000.0,
    };
    let audio = audio_bps / 8.0 * seconds * streams;
    if s.audio_only {
        return audio as u64;
    }
    let video = s.bitrate_kbps as f64 * 1000.0 / 8.0 * seconds;
    // Container overhead (index, interleaving): about 1 %.
    ((video + audio) * 1.01) as u64
}

/// Timeline range to export: `range` clamped to the timeline, snapped to frames.
pub fn export_range(project: &Project, settings: &ExportSettings) -> (Time, Time) {
    let fps = settings.preset.rate();
    let end = project.duration();
    let (a, b) = settings.range.unwrap_or((Time::ZERO, end));
    let snap = |t: Time| Time::from_frame(t.to_frame(fps), fps);
    (snap(a.max(Time::ZERO)), snap(b.min(end)))
}

/// Number of audio streams an export writes: one per audible audio track
/// with separate tracks, else one mixdown.
pub fn audio_stream_count(project: &Project, s: &ExportSettings) -> usize {
    if !s.separate_audio || s.audio_only {
        return 1;
    }
    let tracks: Vec<_> = project.tracks_of(TrackKind::Audio).collect();
    let audible = void_audio::mix::audible(&tracks.iter().map(|t| (t.mute, t.solo)).collect::<Vec<_>>());
    audible.iter().filter(|a| **a).count().max(1)
}

/// What the size fit of `s` is computed from, if `s` has a size limit (and
/// is a video export): the length of the export range in timeline time
/// (cuts, speed changes and transitions are already in it), the size, rate,
/// codec and quality asked for, and the soundtrack.
pub fn fit_input(project: &Project, s: &ExportSettings) -> Option<crate::size_fit::FitInput> {
    let limit = s.size_limit.filter(|_| !s.audio_only)?;
    let (a, b) = export_range(project, s);
    let streams = audio_stream_count(project, s);
    let default = s.preset.default_kbps(s.codec).max(1) as f64;
    let audio_format = if s.audio_format.lossless() { AudioFormat::Aac } else { s.audio_format };
    Some(crate::size_fit::FitInput {
        limit_bytes: limit,
        seconds: (b - a).as_seconds(),
        width: s.preset.width,
        height: s.preset.height,
        fps: s.preset.fps,
        codec: s.codec,
        quality_scale: s.bitrate_kbps as f64 / default,
        audio_format,
        audio_kbps: s.audio_kbps.unwrap_or_else(|| audio_format.default_kbps(streams)),
        audio_streams: streams,
    })
}

/// The size fit's plan for `s`, if it has a size limit.
pub fn fit_plan(
    project: &Project,
    s: &ExportSettings,
) -> Option<Result<crate::size_fit::FitPlan, crate::size_fit::FitError>> {
    fit_input(project, s).map(|i| crate::size_fit::plan(&i, 1.0))
}

/// `s` with the size, frame rate and bitrates of `plan` (the framing,
/// range, codec and the rest stay; a lossless soundtrack becomes AAC).
pub fn apply_fit(s: &ExportSettings, plan: &crate::size_fit::FitPlan) -> ExportSettings {
    let mut out = s.clone();
    // An NTSC rate stays one (59.94 halved is 29.97).
    out.preset =
        Preset { name: s.preset.name, ntsc: s.preset.ntsc, ..Preset::matching(plan.width, plan.height, plan.fps) };
    out.bitrate_kbps = plan.video_kbps;
    if out.audio_format.lossless() {
        out.audio_format = AudioFormat::Aac;
    }
    out.audio_kbps = Some(plan.audio_kbps);
    out
}

/// Normalised source rectangle for the framing (see [`Framing`]).
pub fn framing_rect(src_w: u32, src_h: u32, out_w: u32, out_h: u32, framing: Framing) -> [f32; 4] {
    let src_ar = src_w as f32 / src_h as f32;
    let out_ar = out_w as f32 / out_h as f32;
    if (src_ar - out_ar).abs() < 1e-3 {
        return void_render::FULL_FRAME;
    }
    match framing {
        Framing::Crop { offset } => {
            let offset = offset.clamp(-1.0, 1.0);
            if src_ar > out_ar {
                let w = out_ar / src_ar;
                [(1.0 - w) / 2.0 * (1.0 + offset), 0.0, w, 1.0]
            } else {
                let h = src_ar / out_ar;
                [0.0, (1.0 - h) / 2.0 * (1.0 + offset), 1.0, h]
            }
        }
        Framing::Fit => {
            if src_ar > out_ar {
                let h = src_ar / out_ar;
                [0.0, (1.0 - h) / 2.0, 1.0, h]
            } else {
                let w = out_ar / src_ar;
                [(1.0 - w) / 2.0, 0.0, w, 1.0]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Codec;
    use super::*;

    #[test]
    fn framing_rects() {
        // 16:9 into 9:16, centre crop: a centred vertical strip.
        let r = framing_rect(1920, 1080, 1080, 1920, Framing::Crop { offset: 0.0 });
        assert!((r[2] - (1080.0 / 1920.0) / (1920.0 / 1080.0)).abs() < 1e-4);
        assert!((r[0] - (1.0 - r[2]) / 2.0).abs() < 1e-4);
        // Offset −1 / +1 reach the edges.
        assert!(framing_rect(1920, 1080, 1080, 1920, Framing::Crop { offset: -1.0 })[0].abs() < 1e-6);
        let right = framing_rect(1920, 1080, 1080, 1920, Framing::Crop { offset: 1.0 });
        assert!((right[0] + right[2] - 1.0).abs() < 1e-4);
        // Fit: full width, taller-than-source window (black bars above/below).
        let fit = framing_rect(1920, 1080, 1080, 1920, Framing::Fit);
        assert_eq!(fit[2], 1.0);
        assert!(fit[3] > 1.0 && fit[1] < 0.0);
        // Same aspect: full frame.
        assert_eq!(framing_rect(1920, 1080, 1280, 720, Framing::Fit), void_render::FULL_FRAME);
    }

    #[test]
    fn range_is_clamped_and_snapped() {
        let p = Project::default();
        let s = ExportSettings {
            path: "x.mp4".into(),
            preset: Preset::YOUTUBE_1080P60,
            codec: Codec::H264,
            bitrate_kbps: 1000,
            range: Some((Time::from_seconds(-1.0), Time::from_seconds(5.0))),
            separate_audio: false,
            framing: Framing::Fit,
            software_fallback: true,
            force_software: false,
            ..Default::default()
        };
        assert_eq!(export_range(&p, &s), (Time::ZERO, Time::ZERO), "empty project");
    }

    #[test]
    fn an_ntsc_export_snaps_to_its_own_frames_and_keeps_its_rate_when_fitted() {
        let mut p = Project::new(void_core::Rational::new(30000, 1001), 1920, 1080);
        p.add_text(void_core::TextClip::default(), Time::ZERO, Time::from_seconds(60.0), 0);
        let rate = void_core::Rational::new(30000, 1001);
        let s = ExportSettings {
            preset: Preset::matching_rate(1920, 1080, rate),
            range: Some((Time::from_seconds(1.0), Time::from_seconds(11.0))),
            ..Default::default()
        };
        let (a, b) = export_range(&p, &s);
        // On the 29.97 grid (not 30's): 1 s falls in frame 29, 11 s in frame 329.
        assert_eq!((a, b), (Time::from_frame(29, rate), Time::from_frame(329, rate)));
        assert_eq!((b - a).to_frame(rate), 300);
        let limited = ExportSettings { size_limit: Some(1_000_000), ..s };
        let fitted = apply_fit(&limited, &fit_plan(&p, &limited).unwrap().unwrap());
        assert!(fitted.preset.ntsc, "29.97 (or its half) stays NTSC: {:?}", fitted.preset);
    }

    #[test]
    fn the_fit_reads_the_export_and_writes_its_choice_back() {
        let mut p = Project::default();
        p.add_text(void_core::TextClip::default(), Time::ZERO, Time::from_seconds(60.0), 0);
        let s = ExportSettings { size_limit: Some(10_000_000), bitrate_kbps: 12_000, ..Default::default() };
        let input = fit_input(&p, &s).unwrap();
        assert_eq!(input.seconds, 60.0);
        assert_eq!(input.quality_scale, 0.5);
        assert_eq!((input.audio_kbps, input.audio_streams), (320, 1));
        let plan = fit_plan(&p, &s).unwrap().unwrap();
        let fitted = apply_fit(&s, &plan);
        assert_eq!((fitted.preset.width, fitted.preset.height, fitted.preset.fps), (plan.width, plan.height, plan.fps));
        assert_eq!((fitted.bitrate_kbps, fitted.audio_kbps), (plan.video_kbps, Some(plan.audio_kbps)));
        assert_eq!(fitted.size_limit, s.size_limit);
        // The in/out range is what is measured.
        let ranged = ExportSettings { range: Some((Time::from_seconds(10.0), Time::from_seconds(25.0))), ..s.clone() };
        assert_eq!(fit_input(&p, &ranged).unwrap().seconds, 15.0);
        // No limit, or audio only: no fit.
        assert!(fit_input(&p, &ExportSettings { size_limit: None, ..s.clone() }).is_none());
        assert!(fit_input(&p, &ExportSettings { audio_only: true, ..s }).is_none());
    }

    #[test]
    fn size_estimates() {
        let video = ExportSettings { bitrate_kbps: 24_000, ..Default::default() };
        // 60 s of 24 Mbit/s video + 320 kbit/s AAC, +1 %.
        let mb = estimate_size(&video, 60.0, 1) as f64 / 1e6;
        assert!((mb - (24_000.0 + 320.0) / 8.0 * 60.0 * 1.01 / 1000.0).abs() < 0.5, "{mb}");
        // Separate tracks add one audio stream each.
        assert!(estimate_size(&video, 60.0, 3) > estimate_size(&video, 60.0, 1));
        let audio =
            |f, kbps| ExportSettings { audio_only: true, audio_format: f, audio_kbps: kbps, ..Default::default() };
        assert_eq!(estimate_size(&audio(AudioFormat::Mp3, Some(192)), 100.0, 5), 2_400_000, "one stream, no video");
        assert_eq!(estimate_size(&audio(AudioFormat::Wav, None), 10.0, 1), 48_000 * 2 * 3 * 10);
        let flac = estimate_size(&audio(AudioFormat::Flac, None), 10.0, 1);
        assert!(flac < 48_000 * 2 * 3 * 10 && flac > 48_000 * 2 * 3 * 4);
        assert_eq!(estimate_size(&video, -5.0, 1), 0);
    }
}

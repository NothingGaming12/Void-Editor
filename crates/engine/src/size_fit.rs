//! Export "Fit under a size limit": pick the output size, frame rate and
//! bitrates so the finished file stays under a limit (a Discord upload, a
//! mail attachment), then check the real file and re-encode smaller if it
//! came out over.
//!
//! Everything here is pure maths on plain numbers ([`FitInput`] → [`FitPlan`])
//! plus a retry loop over an injected encoder ([`fit_with_retries`]), so the
//! decisions are unit-tested without encoding anything. The export worker
//! ([`crate::export`]) feeds it the timeline length after cuts, speed changes
//! and transitions (the export range is timeline time) and applies the plan.
//!
//! The order of what gives way, as the feature asks:
//! 1. the video bitrate is what is left of the limit after a safety margin,
//!    the container and the audio, capped at what the chosen quality would
//!    normally use;
//! 2. while that is too low to look decent for the size and frame rate
//!    ([`decent_kbps`]): the audio bitrate steps down to [`AUDIO_FLOOR_KBPS`],
//!    then the frame rate halves to 30 (120 → 60 → 30), then the short side
//!    steps down to 1080, 720, 480, re-checking at every step;
//! 3. at the smallest setting the video may go down to [`floor_kbps`] and no
//!    further: below that it says why it can't fit (the audio alone is too
//!    big, or the clip is too long for the limit).

use crate::export::{AudioFormat, Codec, Preset};

/// One size limit offered in the export dialog.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SizeLimitPreset {
    /// Settings key (`settings.toml` / project files).
    pub id: &'static str,
    pub label: &'static str,
    /// Megabytes (1 MB = 1 000 000 bytes, see [`MB`]).
    pub mb: f64,
}

/// The size limits offered, in one place: Discord changes its upload limits
/// now and then, and this is the only list to edit.
pub const SIZE_PRESETS: &[SizeLimitPreset] = &[
    SizeLimitPreset { id: "discord-10", label: "Discord 10 MB", mb: 10.0 },
    SizeLimitPreset { id: "25", label: "25 MB", mb: 25.0 },
    SizeLimitPreset { id: "50", label: "50 MB", mb: 50.0 },
    SizeLimitPreset { id: "500", label: "500 MB", mb: 500.0 },
];

/// Key of the custom size in the settings.
pub const CUSTOM_ID: &str = "custom";

/// Bytes per megabyte. Decimal: a site that means 1 MiB per "MB" allows
/// 4.9 % more than we aim for, never less.
pub const MB: f64 = 1_000_000.0;

/// Smallest custom limit accepted (MB).
pub const MIN_LIMIT_MB: f64 = 0.1;

/// Safety margin kept free below the limit (encoders miss their target by a
/// few percent, more for hardware encoders on short clips).
pub const MARGIN: f64 = 0.04;
/// Container overhead in proportion to the payload (interleaving).
pub const MUX_OVERHEAD: f64 = 0.01;
/// Fixed container bytes (headers, `moov` boxes).
pub const MUX_FIXED_BYTES: f64 = 16_384.0;
/// Index bytes per sample (`stsz`, `ctts`, chunk offsets), for each video
/// frame and each AAC frame: on long low-rate clips this adds up.
pub const MUX_BYTES_PER_SAMPLE: f64 = 16.0;
/// AAC frames per second per stream at 48 kHz (1024 samples each).
const AUDIO_FRAMES_PER_SECOND: f64 = 48_000.0 / 1024.0;

/// Audio bitrates the soundtrack steps through when the video needs room
/// (kbit/s per stereo stream), highest first.
pub const AUDIO_STEPS: &[u32] = &[256, 192, 160, 128, 96];
/// Lowest audio bitrate the fit chooses (a lower one set by hand is kept).
pub const AUDIO_FLOOR_KBPS: u32 = 96;
/// Short sides the resolution steps down to.
pub const SHORT_SIDES: &[u32] = &[1080, 720, 480];
/// Frame rates are halved down to this.
pub const MIN_FIT_FPS: i64 = 30;

/// Bits per pixel per frame that look decent with H.264 (screen and game
/// footage; HEVC and AV1 need [`EFFICIENT_CODEC`] of it).
pub const DECENT_BPP: f64 = 0.04;
/// The lowest bits per pixel per frame the fit goes to at its smallest
/// setting: below this the picture falls apart.
pub const FLOOR_BPP: f64 = 0.01;
/// HEVC and AV1 need about this share of H.264's bitrate for the same look.
pub const EFFICIENT_CODEC: f64 = 0.7;

/// Encodes of one export at most (the first and two smaller retries).
pub const MAX_ATTEMPTS: u32 = 3;
/// Retries aim this much further under the measured overshoot.
pub const RETRY_EXTRA: f64 = 0.03;

/// What the fit is computed from.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FitInput {
    pub limit_bytes: u64,
    /// Length of the export (timeline time: after cuts, speed and transitions).
    pub seconds: f64,
    /// Output size and frame rate asked for.
    pub width: u32,
    pub height: u32,
    pub fps: i64,
    pub codec: Codec,
    /// The chosen quality's bitrate relative to [`Preset::matching`]'s default
    /// (1.0 = Balanced): the cap at every size the fit tries.
    pub quality_scale: f64,
    /// Soundtrack codec (lossy, in an MP4) and the bitrate asked for.
    pub audio_format: AudioFormat,
    pub audio_kbps: u32,
    /// Audio streams written (1 for a mixdown).
    pub audio_streams: usize,
}

/// One thing the fit changed.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Audio(u32),
    Fps(i64),
    Size(u32, u32),
}

/// The settings the fit chose.
#[derive(Clone, Debug, PartialEq)]
pub struct FitPlan {
    pub width: u32,
    pub height: u32,
    pub fps: i64,
    pub video_kbps: u32,
    pub audio_kbps: u32,
    /// Predicted size of the file.
    pub estimated_bytes: u64,
    pub limit_bytes: u64,
    /// What gave way, in order.
    pub steps: Vec<Step>,
}

impl FitPlan {
    /// "720p30, 900 kbps video, 96 kbps audio".
    pub fn settings_label(&self) -> String {
        format!(
            "{}p{}, {} video, {} kbps audio",
            self.width.min(self.height),
            self.fps,
            fmt_kbps(self.video_kbps),
            self.audio_kbps
        )
    }

    /// "To fit 10 MB: 720p30, 900 kbps video, 96 kbps audio (about 9.4 MB)".
    pub fn summary(&self) -> String {
        format!(
            "To fit {}: {} (about {})",
            fmt_mb(self.limit_bytes),
            self.settings_label(),
            fmt_mb(self.estimated_bytes)
        )
    }
}

/// "900 kbps", "2.4 Mbps".
pub fn fmt_kbps(kbps: u32) -> String {
    if kbps >= 1000 { format!("{:.1} Mbps", kbps as f64 / 1000.0) } else { format!("{kbps} kbps") }
}

/// "10 MB", "9.4 MB", "0.5 MB".
pub fn fmt_mb(bytes: u64) -> String {
    let mb = bytes as f64 / MB;
    if (mb - mb.round()).abs() < 0.005 && mb >= 1.0 { format!("{mb:.0} MB") } else { format!("{mb:.1} MB") }
}

/// Bitrate (kbit/s) that looks decent at this size and rate.
pub fn decent_kbps(codec: Codec, width: u32, height: u32, fps: i64) -> u32 {
    bpp_kbps(DECENT_BPP, codec, width, height, fps)
}

/// The lowest bitrate the fit goes to at this size and rate.
pub fn floor_kbps(codec: Codec, width: u32, height: u32, fps: i64) -> u32 {
    bpp_kbps(FLOOR_BPP, codec, width, height, fps).max(1)
}

fn bpp_kbps(bpp: f64, codec: Codec, width: u32, height: u32, fps: i64) -> u32 {
    let efficiency = if codec == Codec::H264 { 1.0 } else { EFFICIENT_CODEC };
    (bpp * efficiency * width as f64 * height as f64 * fps.max(1) as f64 / 1000.0).round() as u32
}

/// `w`×`h` with the short side `short`, aspect kept, even sides.
pub fn scaled_to_short_side(width: u32, height: u32, short: u32) -> (u32, u32) {
    let current = width.min(height).max(1) as f64;
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    let s = short as f64 / current;
    if width <= height { (short, even(height as f64 * s)) } else { (even(width as f64 * s), short) }
}

/// The frame rate after `fps`, if it can still go down: halved while above
/// [`MIN_FIT_FPS`] (120 → 60 → 30, 50 → 25), straight to 30 where halving
/// would go under 24.
pub fn next_fps(fps: i64) -> Option<i64> {
    (fps > MIN_FIT_FPS).then_some(if fps % 2 == 0 && fps / 2 >= 24 { fps / 2 } else { MIN_FIT_FPS })
}

/// The next smaller standard size, if any.
fn next_size(width: u32, height: u32) -> Option<(u32, u32)> {
    let short = width.min(height);
    SHORT_SIDES.iter().find(|s| **s < short).map(|s| scaled_to_short_side(width, height, *s))
}

/// The next lower audio bitrate, if the floor allows (never raised).
fn next_audio(kbps: u32) -> Option<u32> {
    AUDIO_STEPS.iter().copied().find(|k| *k < kbps && *k >= AUDIO_FLOOR_KBPS)
}

/// Bytes a file has besides the video and audio payload, for `fps` video
/// frames per second and the audio streams.
fn container_bytes(input: &FitInput, fps: i64, payload: f64) -> f64 {
    let samples = input.seconds * (fps as f64 + AUDIO_FRAMES_PER_SECOND * input.audio_streams as f64);
    MUX_FIXED_BYTES + MUX_BYTES_PER_SAMPLE * samples + MUX_OVERHEAD * payload
}

fn audio_bytes(input: &FitInput, kbps: u32) -> f64 {
    kbps as f64 * 1000.0 / 8.0 * input.seconds * input.audio_streams as f64
}

/// Predicted file size for these settings.
pub fn predict_bytes(input: &FitInput, fps: i64, video_kbps: u32, audio_kbps: u32) -> u64 {
    let payload = video_kbps as f64 * 1000.0 / 8.0 * input.seconds + audio_bytes(input, audio_kbps);
    (payload + container_bytes(input, fps, payload)).ceil() as u64
}

/// Video bitrate (kbit/s, may be ≤ 0) that fills the limit less the margin,
/// the container and the audio. `correction` > 1 when an earlier encode came
/// out bigger than its bitrate predicted.
fn video_budget_kbps(input: &FitInput, fps: i64, audio_kbps: u32, correction: f64) -> f64 {
    let usable = input.limit_bytes as f64 * (1.0 - MARGIN);
    let samples = input.seconds * (fps as f64 + AUDIO_FRAMES_PER_SECOND * input.audio_streams as f64);
    let payload = (usable - MUX_FIXED_BYTES - MUX_BYTES_PER_SAMPLE * samples) / (1.0 + MUX_OVERHEAD);
    let video_bytes = payload - audio_bytes(input, audio_kbps);
    video_bytes * 8.0 / input.seconds / 1000.0 / correction.max(1.0)
}

/// Why the export can't fit.
#[derive(Clone, Debug, PartialEq)]
pub enum FitError {
    /// No limit or nothing to export.
    Empty,
    /// The audio at its floor already fills the limit.
    AudioTooBig { audio_bytes: u64, limit_bytes: u64, audio_kbps: u32 },
    /// Even the smallest setting needs more than the limit.
    TooLong { needed_bytes: u64, limit_bytes: u64, width: u32, height: u32, fps: i64 },
}

impl std::fmt::Display for FitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FitError::Empty => write!(f, "Nothing to fit: the range is empty or the limit is zero."),
            FitError::AudioTooBig { audio_bytes, limit_bytes, audio_kbps } => write!(
                f,
                "Can't fit {}: the audio alone is about {} at {audio_kbps} kbps. Export a shorter range \
                 or raise the limit.",
                fmt_mb(*limit_bytes),
                fmt_mb(*audio_bytes)
            ),
            FitError::TooLong { needed_bytes, limit_bytes, width, height, fps } => write!(
                f,
                "Can't fit {}: even at {}p{fps} with the lowest usable bitrate this needs about {}. Export \
                 a shorter range or raise the limit.",
                fmt_mb(*limit_bytes),
                width.min(height),
                fmt_mb(*needed_bytes)
            ),
        }
    }
}

impl std::error::Error for FitError {}

/// Choose the settings (see the module docs for the order). `correction`
/// is 1.0 for the first encode; retries pass the measured overshoot.
pub fn plan(input: &FitInput, correction: f64) -> Result<FitPlan, FitError> {
    if input.limit_bytes == 0 || input.seconds.is_nan() || input.seconds <= 0.0 {
        return Err(FitError::Empty);
    }
    let (mut w, mut h, mut fps) = (input.width, input.height, input.fps.max(1));
    let mut audio = input.audio_kbps.max(1);
    let mut steps = vec![];
    let cap = |w: u32, h: u32, fps: i64| {
        let k = Preset::matching(w, h, fps).default_kbps(input.codec) as f64 * input.quality_scale;
        (k.round() as u32).max(1)
    };
    loop {
        let budget = video_budget_kbps(input, fps, audio, correction);
        if budget >= decent_kbps(input.codec, w, h, fps) as f64 {
            let video = (budget.floor() as u32).min(cap(w, h, fps));
            return Ok(finish(input, w, h, fps, video, audio, steps));
        }
        if let Some(a) = next_audio(audio) {
            audio = a;
            steps.push(Step::Audio(a));
        } else if let Some(f) = next_fps(fps) {
            fps = f;
            steps.push(Step::Fps(f));
        } else if let Some((nw, nh)) = next_size(w, h) {
            (w, h) = (nw, nh);
            steps.push(Step::Size(nw, nh));
        } else {
            break;
        }
    }
    // Smallest setting: anything down to the floor goes.
    let budget = video_budget_kbps(input, fps, audio, correction);
    let floor = floor_kbps(input.codec, w, h, fps);
    if budget >= floor as f64 {
        let video = (budget.floor() as u32).min(cap(w, h, fps));
        return Ok(finish(input, w, h, fps, video, audio, steps));
    }
    let audio_only = (audio_bytes(input, audio) * (1.0 + MUX_OVERHEAD)) as u64;
    if audio_only as f64 >= input.limit_bytes as f64 * (1.0 - MARGIN) {
        return Err(FitError::AudioTooBig {
            audio_bytes: audio_only,
            limit_bytes: input.limit_bytes,
            audio_kbps: audio,
        });
    }
    // What the smallest setting needs, with the margin added back.
    let needed = predict_bytes(input, fps, (floor as f64 * correction.max(1.0)).ceil() as u32, audio) as f64;
    Err(FitError::TooLong {
        needed_bytes: (needed / (1.0 - MARGIN)).ceil() as u64,
        limit_bytes: input.limit_bytes,
        width: w,
        height: h,
        fps,
    })
}

fn finish(input: &FitInput, w: u32, h: u32, fps: i64, video: u32, audio: u32, steps: Vec<Step>) -> FitPlan {
    FitPlan {
        width: w,
        height: h,
        fps,
        video_kbps: video,
        audio_kbps: audio,
        estimated_bytes: predict_bytes(input, fps, video, audio),
        limit_bytes: input.limit_bytes,
        steps,
    }
}

/// Correction for the next attempt after an encode of `plan` came out at
/// `actual` bytes: the video's measured overshoot (the audio and container
/// are taken as predicted) times the old correction, plus [`RETRY_EXTRA`].
/// Always at least that much more than `correction`, so a retry is smaller.
pub fn next_correction(input: &FitInput, plan: &FitPlan, correction: f64, actual: u64) -> f64 {
    let video_predicted = plan.video_kbps as f64 * 1000.0 / 8.0 * input.seconds;
    let other = plan.estimated_bytes as f64 - video_predicted;
    let video_actual = (actual as f64 - other).max(1.0);
    let measured = (video_actual / video_predicted.max(1.0)) * correction.max(1.0);
    measured.max(correction.max(1.0)) * (1.0 + RETRY_EXTRA)
}

/// Run `encode` (which encodes with a plan and returns the file's real size
/// in bytes) until the file fits, re-planning with the measured overshoot,
/// at most [`MAX_ATTEMPTS`] times. `notice` gets a line for the status bar
/// before every retry. Returns the plan of the file that fits.
pub fn fit_with_retries(
    input: &FitInput,
    mut encode: impl FnMut(&FitPlan, u32) -> anyhow::Result<u64>,
    mut notice: impl FnMut(&str),
) -> anyhow::Result<FitPlan> {
    let mut correction = 1.0;
    let mut plan = plan(input, correction)?;
    for attempt in 1..=MAX_ATTEMPTS {
        let actual = encode(&plan, attempt)?;
        if actual <= input.limit_bytes {
            return Ok(plan);
        }
        if attempt == MAX_ATTEMPTS {
            anyhow::bail!(
                "the file came out at {}, over the {} limit, after {MAX_ATTEMPTS} attempts \
                 (last: {}). Export a shorter range or raise the limit.",
                fmt_mb(actual),
                fmt_mb(input.limit_bytes),
                plan.settings_label()
            );
        }
        correction = next_correction(input, &plan, correction, actual);
        let next = match self::plan(input, correction) {
            Ok(p) => p,
            Err(e) => anyhow::bail!("the file came out at {} ({}); {e}", fmt_mb(actual), plan.settings_label()),
        };
        notice(&format!(
            "Export: {} came out at {}, over the {} limit; encoding again at {}",
            plan.settings_label(),
            fmt_mb(actual),
            fmt_mb(input.limit_bytes),
            next.settings_label()
        ));
        plan = next;
    }
    unreachable!("the loop returns or bails on the last attempt")
}

/// The limit in bytes for a choice of the dialog: a preset's id, or
/// [`CUSTOM_ID`] with `custom_mb`. `None` for an unknown id.
pub fn limit_bytes(id: &str, custom_mb: f64) -> Option<u64> {
    let mb = if id == CUSTOM_ID { custom_mb.max(MIN_LIMIT_MB) } else { SIZE_PRESETS.iter().find(|p| p.id == id)?.mb };
    Some((mb * MB).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(mb: f64, seconds: f64) -> FitInput {
        FitInput {
            limit_bytes: (mb * MB) as u64,
            seconds,
            width: 1920,
            height: 1080,
            fps: 60,
            codec: Codec::H264,
            quality_scale: 1.0,
            audio_format: AudioFormat::Aac,
            audio_kbps: 192,
            audio_streams: 1,
        }
    }

    fn fits(i: &FitInput, p: &FitPlan) {
        assert!(p.estimated_bytes <= i.limit_bytes, "{p:?}");
        // The margin is kept: the prediction is at most limit - margin.
        assert!(p.estimated_bytes as f64 <= i.limit_bytes as f64 * (1.0 - MARGIN) + 1.0, "{p:?}");
    }

    #[test]
    fn presets_are_in_one_list_and_resolve() {
        assert_eq!(SIZE_PRESETS[0].mb, 10.0);
        assert!(SIZE_PRESETS.iter().any(|p| p.label.contains("Discord")));
        assert_eq!(limit_bytes("discord-10", 0.0), Some(10_000_000));
        assert_eq!(limit_bytes("500", 0.0), Some(500_000_000));
        assert_eq!(limit_bytes(CUSTOM_ID, 8.0), Some(8_000_000));
        assert_eq!(limit_bytes(CUSTOM_ID, 0.0), Some(100_000), "custom has a minimum");
        assert_eq!(limit_bytes("nonsense", 1.0), None);
        let mut ids: Vec<_> = SIZE_PRESETS.iter().map(|p| p.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), SIZE_PRESETS.len());
    }

    #[test]
    fn a_generous_limit_keeps_everything_and_caps_at_the_quality_bitrate() {
        let i = input(500.0, 30.0);
        let p = plan(&i, 1.0).unwrap();
        assert_eq!((p.width, p.height, p.fps, p.audio_kbps), (1920, 1080, 60, 192));
        assert_eq!(p.video_kbps, 24_000, "Balanced H.264 1080p60");
        assert!(p.steps.is_empty());
        let small = FitInput { quality_scale: 0.5, ..i };
        assert_eq!(plan(&small, 1.0).unwrap().video_kbps, 12_000, "Small file caps lower");
        let hevc = FitInput { codec: Codec::Hevc, ..i };
        assert_eq!(plan(&hevc, 1.0).unwrap().video_kbps, 16_000);
    }

    #[test]
    fn bitrate_fills_the_limit_less_margin_container_and_audio() {
        // 50 MB over 60 s at 1080p60: ~6.3 Mbit/s of video is decent, so no step.
        let i = input(50.0, 60.0);
        let p = plan(&i, 1.0).unwrap();
        assert!(p.steps.is_empty(), "{p:?}");
        fits(&i, &p);
        // The whole budget is used: one kbit/s more would pass limit - margin.
        assert!(predict_bytes(&i, 60, p.video_kbps + 1, 192) as f64 > i.limit_bytes as f64 * (1.0 - MARGIN) - 8000.0);
        let usable = 50.0 * MB * (1.0 - MARGIN);
        let by_hand = (usable / 1.01 - 192_000.0 / 8.0 * 60.0) * 8.0 / 60.0 / 1000.0;
        assert!((p.video_kbps as f64 - by_hand).abs() < 25.0, "{} vs {by_hand}", p.video_kbps);
    }

    #[test]
    fn duration_scales_the_bitrate() {
        let a = plan(&input(500.0, 600.0), 1.0).unwrap();
        let b = plan(&input(500.0, 1200.0), 1.0).unwrap();
        assert!(a.video_kbps > b.video_kbps);
        assert!((a.video_kbps as f64 / b.video_kbps as f64 - 2.0).abs() < 0.05, "{a:?} {b:?}");
    }

    #[test]
    fn steps_go_audio_then_fps_then_resolution() {
        // A minute in 10 MB: everything has to give a little.
        let i = FitInput { audio_kbps: 320, ..input(10.0, 60.0) };
        let p = plan(&i, 1.0).unwrap();
        fits(&i, &p);
        let kinds: Vec<u8> = p
            .steps
            .iter()
            .map(|s| match s {
                Step::Audio(_) => 0,
                Step::Fps(_) => 1,
                Step::Size(..) => 2,
            })
            .collect();
        let mut sorted = kinds.clone();
        sorted.sort();
        assert_eq!(kinds, sorted, "audio first, then frame rate, then size: {:?}", p.steps);
        assert_eq!(
            p.steps[..5],
            [Step::Audio(256), Step::Audio(192), Step::Audio(160), Step::Audio(128), Step::Audio(96)]
        );
        assert_eq!(p.steps[5], Step::Fps(30));
        assert_eq!(p.audio_kbps, 96);
        assert_eq!(p.fps, 30);
        assert_eq!((p.width, p.height), (1280, 720), "{p:?}");
        assert!(p.video_kbps >= decent_kbps(Codec::H264, 1280, 720, 30));
        assert_eq!(
            p.summary(),
            format!(
                "To fit 10 MB: 720p30, {} video, 96 kbps audio (about {})",
                fmt_kbps(p.video_kbps),
                fmt_mb(p.estimated_bytes)
            )
        );
    }

    #[test]
    fn each_step_is_taken_only_when_needed() {
        // 30 s in 25 MB: ~6 Mbit/s, decent at 1080p60 after nothing.
        let p = plan(&input(25.0, 30.0), 1.0).unwrap();
        assert!(p.steps.is_empty(), "{p:?}");
        // 30 s in 15 MB: ~3.8 Mbit/s: lowering the audio isn't enough, 1080p30 is decent.
        let p = plan(&input(15.0, 30.0), 1.0).unwrap();
        assert_eq!(p.steps.last(), Some(&Step::Fps(30)));
        assert_eq!((p.width, p.fps, p.audio_kbps), (1920, 30, 96));
    }

    #[test]
    fn frame_rates_halve_to_thirty_and_sizes_step_to_480() {
        assert_eq!(next_fps(120), Some(60));
        assert_eq!(next_fps(60), Some(30));
        assert_eq!(next_fps(50), Some(25));
        assert_eq!(next_fps(144), Some(72));
        assert_eq!(next_fps(36), Some(30));
        assert_eq!(next_fps(30), None);
        assert_eq!(next_fps(24), None);
        assert_eq!(next_size(3840, 2160), Some((1920, 1080)));
        assert_eq!(next_size(1920, 1080), Some((1280, 720)));
        assert_eq!(next_size(1280, 720), Some((854, 480)));
        assert_eq!(next_size(854, 480), None);
        assert_eq!(next_size(1080, 1920), Some((720, 1280)), "vertical keeps its aspect");
        assert_eq!(next_size(720, 1280), Some((480, 854)));
        assert_eq!(next_size(640, 360), None, "never scaled up");
        // A 120 fps project at 4K walks every step down to 480p30.
        let i = FitInput { width: 3840, height: 2160, fps: 120, audio_kbps: 96, ..input(2.0, 60.0) };
        let p = plan(&i, 1.0).unwrap();
        assert_eq!(
            p.steps,
            vec![Step::Fps(60), Step::Fps(30), Step::Size(1920, 1080), Step::Size(1280, 720), Step::Size(854, 480)]
        );
        fits(&i, &p);
    }

    #[test]
    fn the_audio_floor_and_a_lower_hand_set_bitrate() {
        let i = FitInput { audio_kbps: 64, ..input(10.0, 60.0) };
        let p = plan(&i, 1.0).unwrap();
        assert_eq!(p.audio_kbps, 64, "a bitrate under the floor is kept, never raised");
        assert!(!p.steps.iter().any(|s| matches!(s, Step::Audio(_))));
        let i = FitInput { audio_kbps: 320, ..input(2.5, 60.0) };
        let p = plan(&i, 1.0).unwrap();
        assert_eq!(p.audio_kbps, AUDIO_FLOOR_KBPS);
        assert_eq!(p.width.min(p.height), 480);
        fits(&i, &p);
    }

    #[test]
    fn tiny_limits_say_why() {
        // 10 minutes of 96 kbps audio is 7.2 MB: never fits 5 MB.
        let i = input(5.0, 600.0);
        match plan(&i, 1.0) {
            Err(e @ FitError::AudioTooBig { .. }) => assert!(e.to_string().contains("audio alone"), "{e}"),
            other => panic!("{other:?}"),
        }
        // A minute at 480p30 needs ~130 kbps of video: 1 MB doesn't hold it.
        let i = input(1.0, 60.0);
        match plan(&i, 1.0) {
            Err(e @ FitError::TooLong { .. }) => {
                let text = e.to_string();
                assert!(text.contains("480p30") && text.contains("1 MB"), "{text}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(plan(&input(0.0, 10.0), 1.0), Err(FitError::Empty));
        assert_eq!(plan(&input(10.0, 0.0), 1.0), Err(FitError::Empty));
        // A 2 s clip in 0.5 MB is fine.
        let i = input(0.5, 2.0);
        fits(&i, &plan(&i, 1.0).unwrap());
    }

    #[test]
    fn long_clips() {
        // Two hours in 500 MB: 480p30 at the bottom of the decent range.
        let i = input(500.0, 7200.0);
        let p = plan(&i, 1.0).unwrap();
        fits(&i, &p);
        assert_eq!((p.fps, p.audio_kbps), (30, 96));
        // The index of 2 h of video and audio frames is counted (≈ 9 MB).
        assert!(predict_bytes(&i, 30, 0, 0) > 8_000_000);
        // Two hours in 10 MB: the audio alone is 86 MB.
        assert!(matches!(plan(&input(10.0, 7200.0), 1.0), Err(FitError::AudioTooBig { .. })));
    }

    #[test]
    fn a_correction_shrinks_the_video_only() {
        let i = input(50.0, 60.0);
        let a = plan(&i, 1.0).unwrap();
        let b = plan(&i, 1.1).unwrap();
        assert!((a.video_kbps as f64 / b.video_kbps as f64 - 1.1).abs() < 0.01);
        assert_eq!(a.audio_kbps, b.audio_kbps);
        // An encode 10 % over on the video asks for at least that much less.
        let actual = a.estimated_bytes + (a.video_kbps as f64 * 125.0 * 60.0 * 0.1) as u64;
        let c = next_correction(&i, &a, 1.0, actual);
        assert!(c > 1.1 && c < 1.2, "{c}");
        // Even an encode that came out exactly as predicted moves down a little.
        assert!(next_correction(&i, &a, 1.0, a.estimated_bytes) > 1.0);
    }

    /// A fake encoder whose files come out `over` times the predicted video.
    fn fake(i: FitInput, overs: Vec<f64>) -> (Vec<FitPlan>, Vec<String>, anyhow::Result<FitPlan>) {
        let mut plans = vec![];
        let mut notices = vec![];
        let result = fit_with_retries(
            &i,
            |p, attempt| {
                assert_eq!(attempt as usize, plans.len() + 1);
                plans.push(p.clone());
                let over = overs[plans.len() - 1];
                let video = p.video_kbps as f64 * 125.0 * i.seconds;
                Ok((p.estimated_bytes as f64 + video * (over - 1.0)) as u64)
            },
            |n| notices.push(n.to_string()),
        );
        (plans, notices, result)
    }

    #[test]
    fn retries_re_encode_smaller_until_it_fits() {
        let i = input(10.0, 30.0);
        // Fits at once: one encode, no notice.
        let (plans, notices, r) = fake(i, vec![1.0]);
        assert_eq!((plans.len(), notices.len()), (1, 0));
        assert_eq!(r.unwrap(), plans[0]);
        // 15 % over, then fine.
        let (plans, notices, r) = fake(i, vec![1.15, 1.15]);
        assert_eq!(plans.len(), 2);
        assert!(plans[1].video_kbps < plans[0].video_kbps);
        assert_eq!(notices.len(), 1);
        assert!(notices[0].contains("over the 10 MB limit") && notices[0].contains("encoding again"), "{notices:?}");
        assert_eq!(r.unwrap(), plans[1]);
    }

    #[test]
    fn retries_stop_after_the_last_attempt_with_a_clear_error() {
        let i = input(10.0, 30.0);
        // An encoder that ignores the bitrate: always 10.5 MB.
        let (mut attempts, mut notices) = (0, 0);
        let r = fit_with_retries(
            &i,
            |_, _| {
                attempts += 1;
                Ok(10_500_000)
            },
            |_| notices += 1,
        );
        assert_eq!(attempts, MAX_ATTEMPTS);
        assert_eq!(notices, MAX_ATTEMPTS - 1);
        let e = r.unwrap_err().to_string();
        assert!(e.contains("over the 10 MB limit") && e.contains("3 attempts"), "{e}");
        // A retry that can't be planned (the overshoot leaves nothing) stops early.
        let i = input(1.0, 60.0 * 0.5);
        let (plans, _, r) = fake(i, vec![50.0, 1.0, 1.0]);
        assert_eq!(plans.len(), 1);
        assert!(r.unwrap_err().to_string().contains("Can't fit"));
        // Encoder errors pass through.
        let r = fit_with_retries(&input(10.0, 30.0), |_, _| anyhow::bail!("encoder broke"), |_| {});
        assert_eq!(r.unwrap_err().to_string(), "encoder broke");
    }

    #[test]
    fn labels() {
        assert_eq!(fmt_kbps(900), "900 kbps");
        assert_eq!(fmt_kbps(2400), "2.4 Mbps");
        assert_eq!(fmt_mb(10_000_000), "10 MB");
        assert_eq!(fmt_mb(9_400_000), "9.4 MB");
        assert_eq!(fmt_mb(500_000), "0.5 MB");
        assert_eq!(scaled_to_short_side(1920, 1080, 720), (1280, 720));
        assert_eq!(scaled_to_short_side(1080, 1080, 480), (480, 480));
        assert_eq!(scaled_to_short_side(2560, 1080, 720), (1706, 720));
    }
}

//! Music ducking: when the voice is heard, and how far the music is down.
//!
//! A [`DuckPlan`] is the list of stretches of the timeline where a voice track
//! ([`DuckRole::Voice`]) is above the threshold. From it the music's gain at
//! any moment follows directly ([`DuckPlan::gain`]), with no memory of what
//! was played before: playing, seeking, scrubbing and exporting from any point
//! give the same result.
//!
//! The voice's loudness comes from the waveform peaks (decoded once per file
//! in the background and cached), never from the realtime decoders, so
//! ducking can't make playback stutter. Export makes missing peaks first.
//! While they are still being made, playback leaves the music as it is.

use crate::audio_render::playing_clips;
use crate::waveform::{Peaks, load_or_generate};
use crossbeam_channel::{Receiver, Sender};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use void_audio::mix::{self, ClipEnvelope};
use void_core::time::TICKS_PER_SECOND;
use void_core::{DuckRole, Ducking, Project, StreamRef, Time, TrackKind};

/// The voice is looked at in steps of 10 ms, counted from the timeline's start.
const STEP: Time = Time(TICKS_PER_SECOND / 100);
/// Dips this short are part of a word.
const BRIDGE: Time = Time(TICKS_PER_SECOND * 3 / 100);
/// Anything shorter is a click, not a voice.
const SHORTEST: Time = Time(TICKS_PER_SECOND * 5 / 100);
/// The music stays down this long after the voice stops, so it doesn't pump
/// between words.
const HOLD: Time = Time(TICKS_PER_SECOND * 3 / 10);

/// An audio stream of a file.
pub(crate) type Stream = (PathBuf, usize);

/// See the module notes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DuckPlan {
    /// Where the voice is heard: sorted, apart by more than [`HOLD`].
    heard: Vec<(Time, Time)>,
    settings: Ducking,
}

/// `spans` (sorted) with gaps of up to `gap` closed.
fn joined(spans: Vec<(Time, Time)>, gap: Time) -> Vec<(Time, Time)> {
    let mut out: Vec<(Time, Time)> = Vec::with_capacity(spans.len());
    for (a, b) in spans {
        match out.last_mut() {
            Some(last) if a <= last.1 + gap => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The voice tracks that are heard (mute and solo count).
fn voices(project: &Project) -> Vec<&void_core::Track> {
    if !project.ducks() {
        return vec![];
    }
    let tracks: Vec<_> = project.tracks_of(TrackKind::Audio).collect();
    let audible = mix::audible(&tracks.iter().map(|t| (t.mute, t.solo)).collect::<Vec<_>>());
    tracks.into_iter().zip(audible).filter(|(t, on)| *on && t.duck == DuckRole::Voice).map(|(t, _)| t).collect()
}

/// The streams whose peaks a plan for `project` needs.
pub(crate) fn needed(project: &Project) -> HashSet<Stream> {
    let mut out = HashSet::new();
    for t in voices(project) {
        for c in playing_clips(t).iter() {
            if let (StreamRef::Audio(stream), Some(s)) = (c.stream, project.source(c.source)) {
                out.insert((s.path.clone(), stream));
            }
        }
    }
    out
}

impl DuckPlan {
    /// The plan for `project` with the voice's `peaks`; a stream without any
    /// counts as silent.
    pub(crate) fn new(project: &Project, peaks: &HashMap<Stream, Arc<Peaks>>) -> Self {
        let settings = project.ducking.clamped();
        let threshold = mix::db_to_gain(settings.threshold_db).max(1.0 / 255.0);
        let mut spans: Vec<(Time, Time)> = vec![];
        for track in voices(project) {
            let volume = mix::db_to_gain(track.volume_db);
            for clip in playing_clips(track).iter() {
                let StreamRef::Audio(stream) = clip.stream else { continue };
                let Some(source) = project.source(clip.source) else { continue };
                let Some(peaks) = peaks.get(&(source.path.clone(), stream)) else { continue };
                let env = ClipEnvelope {
                    gain: mix::db_to_gain(clip.gain_db) * volume,
                    fade_in: clip.fade_in.0.max(0) as u64,
                    fade_out: clip.fade_out.0.max(0) as u64,
                    len: clip.duration.0.max(0) as u64,
                };
                if env.gain == 0.0 {
                    continue;
                }
                let from = clip.start.max(clip.timeline_time(Time::ZERO)).max(Time::ZERO);
                let mut at = Time(from.0.div_euclid(STEP.0) * STEP.0);
                while at < clip.end() {
                    let (a, b) = (at.max(from), (at + STEP).min(clip.end()));
                    at += STEP;
                    let level = peaks.peak(clip.source_time(a).as_seconds(), clip.source_time(b).as_seconds())
                        * env.at((a - clip.start).0.max(0) as u64);
                    if level >= threshold {
                        match spans.last_mut() {
                            Some(last) if last.1 == a => last.1 = b,
                            _ => spans.push((a, b)),
                        }
                    }
                }
            }
        }
        spans.sort();
        let mut heard = joined(spans, BRIDGE);
        heard.retain(|(a, b)| *b - *a >= SHORTEST);
        Self { heard: joined(heard, HOLD), settings }
    }

    /// The plan of `project`, making peaks that aren't cached (seconds for a
    /// long recording). `None` when `stopped`.
    pub fn build(project: &Project, stopped: &dyn Fn() -> bool) -> Option<Self> {
        let mut peaks = HashMap::new();
        for key in needed(project) {
            match load_or_generate(&key.0, key.1, stopped) {
                Ok(Some(p)) => {
                    peaks.insert(key, Arc::new(p));
                }
                Ok(None) => return None,
                Err(e) => log::warn!("ducking: {} can't be read: {e:#}", key.0.display()),
            }
        }
        Some(Self::new(project, &peaks))
    }

    /// Whether the music is lowered anywhere in `[start, end]`.
    pub fn touches(&self, start: Time, end: Time) -> bool {
        let (attack, release) = self.ramps();
        let i = self.heard.partition_point(|h| h.1 + HOLD + release <= start);
        self.heard.get(i).is_some_and(|h| h.0 - attack < end)
    }

    fn ramps(&self) -> (Time, Time) {
        let t = |s: f32| Time::from_seconds(f64::from(s));
        (t(self.settings.attack), t(self.settings.release))
    }

    /// The music's gain (linear, 1 = as it is) at `at`.
    pub fn gain(&self, at: Time) -> f32 {
        let (attack, release) = self.ramps();
        let i = self.heard.partition_point(|h| h.0 <= at);
        let left = |far: Time, over: Time| 1.0 - (far.0 as f64 / over.0.max(1) as f64).clamp(0.0, 1.0) as f32;
        let after = i.checked_sub(1).map_or(0.0, |i| left(at - self.heard[i].1 - HOLD, release));
        let before = self.heard.get(i).map_or(0.0, |h| left(h.0 - at, attack));
        let down = after.max(before);
        // Eased at both ends, even in dB.
        let down = down * down * (3.0 - 2.0 * down);
        if down == 0.0 { 1.0 } else { 10f32.powf(-self.settings.amount_db * down / 20.0) }
    }

    /// Apply the gain to interleaved `samples` starting at `start`.
    pub(crate) fn apply(&self, samples: &mut [f32], channels: usize, start: Time, rate: u32) {
        for (i, frame) in samples.chunks_mut(channels).enumerate() {
            let g = self.gain(start + Time(i as i64 * TICKS_PER_SECOND / i64::from(rate)));
            for s in frame {
                *s *= g;
            }
        }
    }
}

/// Makes plans for playback on a helper thread; the newest project wins.
pub(crate) struct Planner {
    projects: Sender<Arc<Project>>,
    plans: Receiver<DuckPlan>,
    /// What the newest project needs: making anything else stops.
    wanted: Arc<Mutex<HashSet<Stream>>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Planner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Planner {
    pub fn start() -> std::io::Result<Self> {
        let (projects, rx) = crossbeam_channel::unbounded::<Arc<Project>>();
        let (tx, plans) = crossbeam_channel::unbounded();
        let (wanted, stop) = (Arc::new(Mutex::new(HashSet::new())), Arc::new(AtomicBool::new(false)));
        let (want, st) = (wanted.clone(), stop.clone());
        void_media::guard::spawn("ducking", "music ducking", move || {
            void_media::process::lower_thread_priority();
            // `None`: couldn't be read; not tried again.
            let mut peaks: HashMap<Stream, Option<Arc<Peaks>>> = HashMap::new();
            while let Ok(first) = rx.recv() {
                let project = rx.try_iter().last().unwrap_or(first);
                let need = needed(&project);
                peaks.retain(|k, _| need.contains(k));
                for key in &need {
                    if peaks.contains_key(key) {
                        continue;
                    }
                    let stopped = || st.load(Ordering::Relaxed) || !want.lock().contains(key);
                    let made =
                        void_media::guard::catch("the ducking levels", || load_or_generate(&key.0, key.1, &stopped));
                    match made {
                        Ok(Ok(Some(p))) => {
                            peaks.insert(key.clone(), Some(Arc::new(p)));
                        }
                        Ok(Ok(None)) => {} // not needed any more
                        Ok(Err(e)) => {
                            log::warn!("ducking: {} can't be read: {e:#}", key.0.display());
                            peaks.insert(key.clone(), None);
                        }
                        Err(_) => {
                            peaks.insert(key.clone(), None);
                        }
                    }
                    if st.load(Ordering::Relaxed) {
                        return;
                    }
                }
                let known: HashMap<_, _> = peaks.iter().filter_map(|(k, p)| Some((k.clone(), p.clone()?))).collect();
                if tx.send(DuckPlan::new(&project, &known)).is_err() {
                    return;
                }
            }
        })?;
        Ok(Self { projects, plans, wanted, stop })
    }

    pub fn set_project(&self, project: Arc<Project>) {
        *self.wanted.lock() = needed(&project);
        let _ = self.projects.send(project);
    }

    /// The newest plan made since the last call.
    pub fn latest(&self) -> Option<DuckPlan> {
        self.plans.try_iter().last()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::waveform::{BUCKET, PEAK_RATE};

    fn t(s: f64) -> Time {
        Time::from_seconds(s)
    }

    fn plan(heard: &[(f64, f64)]) -> DuckPlan {
        let settings = Ducking { amount_db: 20.0, threshold_db: -30.0, attack: 0.5, release: 1.0 };
        DuckPlan { heard: heard.iter().map(|&(a, b)| (t(a), t(b))).collect(), settings }
    }

    #[test]
    fn music_is_down_when_the_voice_starts_and_comes_back_after_it() {
        let p = plan(&[(2.0, 3.0), (3.8, 4.0)]);
        assert_eq!((p.gain(t(0.0)), p.gain(t(1.5))), (1.0, 1.0));
        assert!((p.gain(t(1.75)) - 0.316).abs() < 0.01, "half way in dB: {}", p.gain(t(1.75)));
        for at in [2.0, 2.5, 3.0, 3.29, 3.8, 4.0, 4.3] {
            assert!((p.gain(t(at)) - 0.1).abs() < 1e-3, "{at}: {}", p.gain(t(at)));
        }
        assert!((p.gain(t(4.8)) - 0.316).abs() < 0.01);
        assert_eq!(p.gain(t(5.31)), 1.0);
        // No jumps anywhere, so no clicks.
        let all: Vec<f32> = (0..60_000).map(|i| p.gain(t(f64::from(i) * 1e-4))).collect();
        assert!(all.windows(2).all(|w| (w[0] - w[1]).abs() < 2e-3));
        assert!(!p.touches(t(0.0), t(1.5)) && p.touches(t(0.0), t(1.51)) && p.touches(t(5.2), t(9.0)));
        assert!(!p.touches(t(5.31), t(9.0)) && !DuckPlan::default().touches(t(0.0), t(9.0)));
    }

    #[test]
    fn the_voice_is_found_through_trim_speed_gain_and_mute() {
        let mut p = Project::default();
        let src = p.add_source(void_core::Source {
            id: 0,
            path: "/clips/voice.wav".into(),
            name: "voice".into(),
            duration: t(20.0),
            video: None,
            audio: vec![void_core::SourceAudio { stream: 0, channels: 1, sample_rate: 48_000, title: None }],
            fingerprint: None,
        });
        let clip = p.place_source_at(src, t(5.0), 0)[0];
        let voice = p.clip(clip).unwrap().0.id;
        let music = p.add_track(TrackKind::Audio);
        p.set_duck_role(voice, DuckRole::Voice);
        // Speech at 4 to 6 s of the file with a dip, a click at 10 s, hum all along.
        let bucket = f64::from(BUCKET) / f64::from(PEAK_RATE);
        let level = |s: f64| match s {
            s if (4.0..4.9).contains(&s) || (4.92..6.0).contains(&s) || (10.0..10.01).contains(&s) => 128,
            _ => 1,
        };
        let peaks = Peaks::from_level0((0..(20.0 / bucket) as usize).map(|i| level(i as f64 * bucket)).collect(), true);
        let peaks: HashMap<Stream, Arc<Peaks>> = [(("/clips/voice.wav".into(), 0), Arc::new(peaks))].into();
        let heard = |p: &Project| -> Vec<(f64, f64)> {
            DuckPlan::new(p, &peaks).heard.iter().map(|(a, b)| (a.as_seconds(), b.as_seconds())).collect()
        };
        let near = |got: Vec<(f64, f64)>, a: f64, b: f64| {
            assert!(
                got.len() == 1 && (got[0].0 - a).abs() < 0.03 && (got[0].1 - b).abs() < 0.03,
                "{got:?}, not {a} to {b}"
            );
        };
        assert!(heard(&p).is_empty(), "no music yet: off");
        p.set_duck_role(music, DuckRole::Music);
        near(heard(&p), 9.0, 11.0);
        assert_eq!(needed(&p).len(), 1);
        let mut fast = p.clone();
        fast.set_speed(&[clip], void_core::Speed::from_f64(2.0));
        near(heard(&fast), 7.0, 8.0);
        let mut quiet = p.clone();
        quiet.set_clip_gain(&[clip], -40.0);
        assert!(heard(&quiet).is_empty());
        let mut muted = p.clone();
        muted.set_track_mute(voice, true);
        assert!(heard(&muted).is_empty() && needed(&muted).is_empty());
        p.set_track_solo(music, true);
        assert!(heard(&p).is_empty(), "the voice isn't heard while the music is soloed");
    }
}

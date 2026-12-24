//! Timeline player: owns the decode threads and decides which frames are on screen.
//!
//! Layers: one video worker ("lane") per video track that has clips, each
//! producing that track's frames (gaps included) into its own queue. Every
//! UI frame, each lane advances to its frame due now; [`Player::layers`]
//! returns them bottom to top for the compositor. Commands (seek, play,
//! project, proxies) go to every lane.
//!
//! Clock: while playing, the position is `base + seconds heard` from the audio
//! device (audio is always rendered, silence included), so video follows audio.
//! Without an audio device it falls back to wall time.

use crate::audio_thread::{self, AudioCmd};
use crate::stats::DecodeStats;
use crate::video_thread::{self, TaggedFrame, VideoCmd};
use anyhow::Result;
use crossbeam_channel::{Receiver, Sender};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;
use void_audio::AudioOutput;
use void_core::{Project, Rational, Time, TrackId, TrackKind, Transform};
use void_media::{HwAccel, VideoFrame};

/// Minimum spacing of audio-scrub snippets (a new one replaces the old).
const SCRUB_INTERVAL: std::time::Duration = std::time::Duration::from_millis(40);

/// Frames buffered between the decode thread and the UI (~266 ms at 120 fps).
const FRAME_QUEUE: usize = 32;

/// Worker restarts after a panic (audit bug 3) before a crashing layer is
/// left out instead (until the next edit starts it again): a bug that panics
/// on every frame must not spin.
const MAX_RESTARTS: u32 = 8;

/// Counters for the stats overlay and benchmarks.
#[derive(Clone, Debug, Default)]
pub struct PlayerStats {
    /// Frames shown on screen.
    pub presented: u64,
    /// Frames replaced before they could be shown (expected when the timeline
    /// fps exceeds the display refresh rate).
    pub skipped: u64,
    /// Frames shown more than two frame durations late. Must stay at zero.
    pub late: u64,
    /// Video lead (+) / lag (−) against the clock for the last frame shown, ms.
    pub last_offset_ms: f64,
    pub audio_underruns: u64,
    pub audio_latency_ms: f64,
    /// Playback frames that took longer than one frame interval to decode.
    pub decode_slow: u64,
    pub decode_max_ms: f64,
    /// Fewest frames queued ahead during playback (0 = decoder starved).
    pub queue_min: usize,
    pub cache_hits: u64,
    pub cache_frames: u64,
    pub cache_mb: f64,
    /// Ratio of clock advance to wall time while playing (should be 1.000).
    pub clock_rate: f64,
    /// Hardware ↔ software decoder decisions taken (see the video worker).
    pub decoder_switches: u64,
    /// Times playback fell behind and skipped ahead to stay in sync.
    pub catchups: u64,
    /// What playback decodes for the current clip, with which FFmpeg decoder, and why
    /// ("original (hardware decode: VAAPI h264)", "proxy (heavy source)").
    pub playback_source: String,
    /// Mixer CPU use: share of one core spent rendering audio (%).
    pub mixer_cpu_pct: f64,
    /// Worst time to mix one ~21 ms audio chunk (ms). The output queue holds
    /// ~150 ms, so spikes near that cause underruns.
    pub mixer_max_ms: f64,
    /// The first [`LATE_LOG`] late frames since the stats were reset: when
    /// and how late (to tell a start-up burst from a periodic hiccup).
    pub late_frames: Vec<LateFrame>,
}

/// Late frames remembered in [`PlayerStats::late_frames`].
pub const LATE_LOG: usize = 32;

/// One frame shown late (see [`PlayerStats::late`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LateFrame {
    /// Wall time since playback started (the first frame was due), ms.
    pub after_start_ms: f64,
    /// How far behind the clock the frame was when shown, ms.
    pub behind_ms: f64,
    /// Frames queued ahead (fewest over the layers) when it was shown.
    pub queued: usize,
}

struct Audio {
    meter: Arc<parking_lot::Mutex<audio_thread::MeterHistory>>,
    output: Arc<AudioOutput>,
    cmds: Sender<AudioCmd>,
    acked_gen: Arc<AtomicU64>,
    /// Set when the mixer thread panicked (it is restarted by `Player::heal`).
    dead: Arc<AtomicBool>,
}

impl Audio {
    /// Start the realtime mixer thread on `output`.
    fn start(
        output: Arc<AudioOutput>,
        acked_gen: Arc<AtomicU64>,
        meter: Arc<parking_lot::Mutex<audio_thread::MeterHistory>>,
        stats: Arc<DecodeStats>,
        notify: Arc<dyn Fn() + Send + Sync>,
    ) -> std::io::Result<Self> {
        let (cmds, rx) = crossbeam_channel::unbounded();
        let dead = Arc::new(AtomicBool::new(false));
        let (out, ack, m, d) = (output.clone(), acked_gen.clone(), meter.clone(), dead.clone());
        void_media::guard::spawn_with(
            "audio-mix",
            "the audio mixer",
            move || audio_thread::run(out, rx, ack, m, stats),
            move |_| {
                d.store(true, Ordering::Release);
                notify();
            },
        )?;
        Ok(Self { output, cmds, acked_gen, meter, dead })
    }
}

/// Linear-interpolating resample of a mono clip from `from` Hz to `to` Hz,
/// as interleaved stereo.
pub fn mono_to_stereo(mono: &[f32], from: u32, to: u32) -> Vec<f32> {
    if mono.is_empty() || from == 0 || to == 0 {
        return Vec::new();
    }
    let n = (mono.len() as u64 * to as u64 / from as u64) as usize;
    let mut out = Vec::with_capacity(n * 2);
    for i in 0..n {
        let pos = i as f64 * from as f64 / to as f64;
        let k = pos.floor() as usize;
        let t = (pos - k as f64) as f32;
        let a = mono[k.min(mono.len() - 1)];
        let b = mono[(k + 1).min(mono.len() - 1)];
        let v = a + (b - a) * t;
        out.push(v);
        out.push(v);
    }
    out
}

/// What's on screen for one layer.
struct Shown {
    time: Time,
    frame: Option<Arc<VideoFrame>>,
}

/// One video track's worker and frame queue.
struct Lane {
    track: TrackId,
    /// Sub-lane of the track: 1 is the second worker of a track with
    /// transitions (see [`crate::only_track`]).
    sub: usize,
    cmds: Sender<VideoCmd>,
    frames: Receiver<TaggedFrame>,
    upcoming: VecDeque<TaggedFrame>,
    current: Option<Shown>,
    /// Generation of `current`. While paused, frames from this or any newer
    /// generation are shown (scrub previews included).
    current_generation: u64,
    /// Set when the worker panicked (it is restarted by `Player::heal`).
    dead: Arc<AtomicBool>,
}

/// A layer on screen, for the compositor.
pub struct ShownLayer {
    pub track: TrackId,
    /// Compositor slot: keeps the layer's GPU textures between frames.
    pub slot: u64,
    pub frame: Arc<VideoFrame>,
    /// Placement; for text, `opacity` already includes the clip's fades.
    pub transform: Transform,
    /// Text layers are drawn at their own size (canvas pixels) rather than
    /// fitted into the frame (see `void_render::native_layer_rect`).
    pub native_size: Option<[f32; 2]>,
    /// The clip's chroma key (never on text).
    pub key: Option<void_core::ChromaKey>,
    /// The clip's crop (never on text).
    pub crop: void_core::Crop,
    /// The clip's vignette and glow (never on text).
    pub vignette: Option<void_core::Vignette>,
    pub glow: Option<void_core::Glow>,
    /// The clip's blurred background (never on text).
    pub blur_fill: Option<void_core::BlurFill>,
    /// The clip's colour grade with its LUT loaded (never on text).
    pub grade: Option<void_render::Grade>,
    /// The clip's effect stack at this frame.
    pub effects: Option<void_core::EffectChain>,
    /// One side of a transition: the group and weight for
    /// `void_render::Layer::mix`.
    pub mix: Option<(u64, void_render::Mix)>,
    /// A caption the zoom leaves where it is (`Project::outside_zoom`).
    pub outside_zoom: bool,
}

/// A footage layer of `track`'s sub-lane `sub`, placed as `clip`.
fn layer_of(
    track: TrackId,
    sub: usize,
    frame: Arc<VideoFrame>,
    clip: Option<&void_core::Clip>,
    mix: Option<(u64, void_render::Mix)>,
    at: Time,
    project: &Project,
) -> ShownLayer {
    // Fades from and to black at a clip's free edges (`Project::set_edge_fade`)
    // are linear opacity ramps, as on text; export applies the same factor.
    let mut transform = clip.map_or(Transform::IDENTITY, |c| c.transform);
    transform.opacity *= clip.map_or(1.0, |c| c.fade_opacity(at));
    ShownLayer {
        track,
        slot: crate::transitions::slot(track, sub),
        frame,
        transform,
        native_size: None,
        key: clip.and_then(|c| c.chroma_key),
        crop: clip.map_or(void_core::Crop::NONE, |c| c.crop),
        vignette: clip.and_then(|c| c.drawn_vignette()),
        glow: clip.and_then(|c| c.drawn_glow()),
        blur_fill: clip.and_then(|c| c.blur_fill),
        grade: clip.and_then(|c| crate::grade_of(&project.luts, c)),
        effects: clip.and_then(|c| c.effect_chain(at, project.frame_rate)),
        mix,
        outside_zoom: false,
    }
}

/// How far ahead of the playhead text pictures are drawn.
const TEXT_PREFETCH: Time = Time(3 * void_core::time::TICKS_PER_SECOND);
/// How far ahead the per-letter and per-word pictures of a clip are drawn.
const TEXT_VARIANT_HORIZON: Time = Time(void_core::time::TICKS_PER_SECOND);

pub struct Player {
    /// The project as edited (reversed clips still reversed); `project` is
    /// what the workers see, with ready reversed renders swapped in.
    edited: Arc<Project>,
    /// Finished reversed renders ([`crate::reverse`]).
    reversed: Vec<crate::reverse::Ready>,
    project: Arc<Project>,
    accel: HwAccel,
    notify: Arc<dyn Fn() + Send + Sync>,
    /// The project as the workers play it (offline sources' clips removed).
    playable: Arc<Project>,
    /// Sub-lanes of the tracks that have transitions, as the workers see them.
    resolved: std::collections::HashMap<TrackId, [Vec<void_core::Clip>; 2]>,
    /// Bottom to top.
    lanes: Vec<Lane>,
    /// Last proxy state, for lanes started later.
    proxies: (std::collections::HashMap<void_core::SourceId, std::path::PathBuf>, bool),
    audio: Option<Audio>,
    decode_stats: Arc<DecodeStats>,
    generation: u64,
    playing: bool,
    /// Playing, but holding the clock until the first frame of the current
    /// generation is decoded and its audio is queued (so playback never starts
    /// with late frames or an audio underrun).
    waiting_for_video: bool,
    /// Timeline position at the last play/seek.
    base: Time,
    /// Wall time when the clock last started.
    wall_start: Instant,
    fresh: bool,
    stats: PlayerStats,
    /// Clock start for measuring `clock_rate`.
    base_for_rate: Option<(Time, Instant)>,
    audio_scrub: bool,
    last_scrub: Option<(Time, Instant)>,
    /// Text clip pictures (drawn on a background thread).
    texts: crate::TextPictures,
    /// Whether the project has any text clips (they change the picture
    /// without any decoded frame arriving).
    has_text: bool,
    /// Some video clip fades from or to black: the opacity changes with the
    /// clock even when no new picture arrives (stills, held frames).
    has_fades: bool,
    /// Any clip with an effect that changes every frame (film grain): the
    /// picture is redrawn at each new timeline frame, also over a still.
    has_moving_effects: bool,
    /// Any clip with an effect stack, a later vignette / colour option, or a
    /// text that glitches.
    has_effects: bool,
    /// Timeline frame those effects were last asked to redraw at.
    effects_frame: i64,
    /// Workers restarted after a panic.
    restarts: u32,
    /// Test fault injection: this many lane starts panic at once.
    #[cfg(test)]
    panic_lanes: Arc<std::sync::atomic::AtomicUsize>,
}

impl Player {
    /// Start the engine threads. `notify` is called from them whenever a new
    /// frame is ready (use it to request a UI repaint).
    /// The decoder the player opens by default (its lanes may still measure
    /// and switch a source to software).
    pub fn accel(&self) -> HwAccel {
        self.accel
    }

    pub fn new(accel: HwAccel, notify: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        let decode_stats = Arc::new(DecodeStats::default());

        let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(notify);
        let audio = match AudioOutput::open() {
            Ok(output) => Some(Audio::start(
                Arc::new(output),
                Arc::new(AtomicU64::new(0)),
                Arc::new(parking_lot::Mutex::new(audio_thread::MeterHistory::default())),
                decode_stats.clone(),
                notify.clone(),
            )?),
            Err(e) => {
                log::warn!("no audio output, using wall clock: {e:#}");
                None
            }
        };

        let text_notify = notify.clone();
        Ok(Self {
            edited: Arc::new(Project::default()),
            reversed: Vec::new(),
            project: Arc::new(Project::default()),
            accel,
            notify,
            playable: Arc::new(Project::default()),
            resolved: Default::default(),
            lanes: Vec::new(),
            proxies: (Default::default(), true),
            audio,
            decode_stats,
            generation: 0,
            playing: false,
            waiting_for_video: false,
            base: Time::ZERO,
            wall_start: Instant::now(),
            fresh: false,
            stats: PlayerStats { queue_min: usize::MAX, ..Default::default() },
            base_for_rate: None,
            audio_scrub: true,
            last_scrub: None,
            texts: crate::TextPictures::new(move || text_notify()),
            has_text: false,
            has_fades: false,
            has_moving_effects: false,
            has_effects: false,
            effects_frame: 0,
            restarts: 0,
            #[cfg(test)]
            panic_lanes: Default::default(),
        })
    }

    /// Workers restarted after a panic since the player started.
    pub fn worker_restarts(&self) -> u32 {
        self.restarts
    }

    /// Restart workers that panicked (audit bug 3): a video layer that died
    /// would otherwise freeze its picture or hold playback waiting for its
    /// first frame, and a dead mixer would leave playback silent. The guard
    /// has already logged it and queued a status notice. Cheap when nothing
    /// died: one atomic load per worker.
    fn heal(&mut self) {
        let lane_died = self.lanes.iter().any(|l| l.dead.load(Ordering::Acquire));
        let audio_died = self.audio.as_ref().is_some_and(|a| a.dead.load(Ordering::Acquire));
        if !lane_died && !audio_died {
            return;
        }
        let give_up = self.restarts >= MAX_RESTARTS;
        let mut lanes = std::mem::take(&mut self.lanes);
        for l in &mut lanes {
            if !l.dead.load(Ordering::Acquire) || give_up {
                continue;
            }
            match self.spawn_lane(l.track, l.sub) {
                Ok(mut fresh) => {
                    self.restarts += 1;
                    log::warn!("restarted the video worker of track {} after a panic", l.track);
                    let _ =
                        fresh.cmds.send(VideoCmd::Project { play: self.project.clone(), edited: self.edited.clone() });
                    fresh.current = l.current.take();
                    *l = fresh;
                }
                Err(e) => log::error!("couldn't restart the video worker of track {}: {e:#}", l.track),
            }
        }
        if give_up {
            // Leave crashing layers out; the next edit (`sync_lanes`) tries again.
            let before = lanes.len();
            lanes.retain(|l| !l.dead.load(Ordering::Acquire));
            if lanes.len() != before {
                void_media::backend::push_notice("A video layer keeps failing and is hidden until the next edit.");
            }
        }
        self.lanes = lanes;
        if audio_died
            && !give_up
            && let Some(a) = &self.audio
        {
            match Audio::start(
                a.output.clone(),
                a.acked_gen.clone(),
                a.meter.clone(),
                self.decode_stats.clone(),
                self.notify.clone(),
            ) {
                Ok(fresh) => {
                    self.restarts += 1;
                    log::warn!("restarted the audio mixer after a panic");
                    let _ = fresh.cmds.send(AudioCmd::Project(self.project.clone()));
                    self.audio = Some(fresh);
                }
                Err(e) => {
                    log::error!("couldn't restart the audio mixer, using the wall clock: {e:#}");
                    self.audio = None;
                }
            }
        } else if audio_died && give_up {
            self.audio = None; // the wall clock keeps the picture going
        }
        // Pick up where we were (restarts playback from here when playing).
        let pos = self.position();
        self.seek(pos);
        self.fresh = true;
    }

    /// Ready proxies (from the [`crate::ProxyManager`]) and whether to use them.
    /// Takes effect on the next frame request; refreshes the paused picture.
    pub fn set_proxies(
        &mut self,
        ready: std::collections::HashMap<void_core::SourceId, std::path::PathBuf>,
        enabled: bool,
    ) {
        self.proxies = (ready.clone(), enabled);
        for l in &self.lanes {
            let _ = l.cmds.send(VideoCmd::Proxies { ready: ready.clone(), enabled });
        }
        if !self.playing {
            let pos = self.position();
            self.seek(pos);
        }
    }

    /// Reversed renders that finished (from the [`crate::ReverseManager`]):
    /// the clips they cover start playing from them.
    pub fn set_reversed(&mut self, ready: Vec<crate::reverse::Ready>) {
        self.reversed = ready;
        let project = self.edited.clone();
        self.set_project(project);
    }

    /// Replace the project snapshot (after an import or edit) and refresh the picture.
    pub fn set_project(&mut self, project: Arc<Project>) {
        self.edited = project.clone();
        let project = crate::reverse::rewrite(project, &self.reversed);
        let pos = self.position();
        self.project = project.clone();
        self.playable = crate::without_offline(project.clone());
        self.has_text = project.tracks.iter().flat_map(|t| &t.clips).any(|c| c.is_text());
        self.has_fades = project
            .tracks_of(TrackKind::Video)
            .flat_map(|t| &t.clips)
            .any(|c| !c.is_synthetic() && (c.fade_in > Time::ZERO || c.fade_out > Time::ZERO));
        self.has_moving_effects =
            project.tracks_of(TrackKind::Video).flat_map(|t| &t.clips).any(|c| c.has_moving_effects());
        self.has_effects = project
            .tracks_of(TrackKind::Video)
            .flat_map(|t| &t.clips)
            .any(|c| c.needs_effect_pipelines() || crate::text_of(c).is_some_and(void_core::TextClip::can_glitch));
        self.prefetch_text(pos);
        let lanes_changed = self.sync_lanes();
        for l in &self.lanes {
            let _ = l.cmds.send(VideoCmd::Project { play: project.clone(), edited: self.edited.clone() });
        }
        if let Some(a) = &self.audio {
            let _ = a.cmds.send(AudioCmd::Project(project));
        }
        // While playing, keep playing: mixer changes are heard after the short
        // output queue, and video picks up the new project within its queue.
        // A new layer has to catch up, so playback restarts from here then.
        // While paused, re-show the frame at the playhead.
        if !self.playing || lanes_changed {
            self.seek(pos);
            self.fresh = true; // redraw even with no layers (black)
        }
    }

    /// One lane per video track with footage (text clips need no decoding),
    /// in stacking order. Returns whether lanes were started or stopped.
    fn sync_lanes(&mut self) -> bool {
        // A track with transitions gets a second worker for the other side
        // of each transition.
        self.resolved = self
            .playable
            .tracks_of(TrackKind::Video)
            .filter(|t| t.has_transitions())
            .map(|t| (t.id, t.resolved_lanes()))
            .collect();
        let wanted: Vec<(TrackId, usize)> = self
            .playable
            .tracks_of(TrackKind::Video)
            .filter(|t| t.clips.iter().any(|c| !c.is_synthetic()))
            .flat_map(|t| (0..1 + t.has_transitions() as usize).map(|sub| (t.id, sub)))
            .collect();
        if wanted == self.lanes.iter().map(|l| (l.track, l.sub)).collect::<Vec<_>>() {
            return false;
        }
        let mut old: Vec<Lane> = std::mem::take(&mut self.lanes);
        for (track, sub) in wanted {
            match old.iter().position(|l| (l.track, l.sub) == (track, sub)) {
                Some(i) => self.lanes.push(old.remove(i)),
                None => match self.spawn_lane(track, sub) {
                    Ok(lane) => self.lanes.push(lane),
                    Err(e) => log::error!("video worker for track {track}: {e:#}"),
                },
            }
        }
        // Lanes left in `old` are dropped: their workers exit when the
        // command channel closes.
        self.fresh = true;
        true
    }

    fn spawn_lane(&self, track: TrackId, sub: usize) -> Result<Lane> {
        let (cmds, rx) = crossbeam_channel::unbounded();
        let (tx, frames) = crossbeam_channel::bounded(FRAME_QUEUE);
        let (stats, notify, accel) = (self.decode_stats.clone(), self.notify.clone(), self.accel);
        let dead = Arc::new(AtomicBool::new(false));
        let (d, wake) = (dead.clone(), notify.clone());
        #[cfg(test)]
        let inject = self.panic_lanes.clone();
        void_media::guard::spawn_with(
            format!("video-decode-{track}{}", if sub == 0 { "" } else { "b" }),
            "a video layer decoder",
            move || {
                #[cfg(test)]
                if inject.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok() {
                    panic!("injected video worker panic");
                }
                video_thread::run(track, sub, accel, rx, tx, stats, move || notify())
            },
            move |_| {
                d.store(true, Ordering::Release);
                wake();
            },
        )?;
        let _ = cmds.send(VideoCmd::Proxies { ready: self.proxies.0.clone(), enabled: self.proxies.1 });
        Ok(Lane { track, sub, cmds, frames, upcoming: VecDeque::new(), current: None, current_generation: 0, dead })
    }

    fn broadcast(&self, cmd: impl Fn() -> VideoCmd) {
        for l in &self.lanes {
            let _ = l.cmds.send(cmd());
        }
    }

    /// Master levels being heard right now (zero while paused).
    pub fn levels(&self) -> crate::audio_render::MixLevels {
        match &self.audio {
            Some(a) if self.playing => a.meter.lock().at(self.position()),
            _ => Default::default(),
        }
    }

    /// Play short audio snippets while scrubbing / stepping (paused seeks).
    pub fn set_audio_scrub(&mut self, enabled: bool) {
        self.audio_scrub = enabled;
    }

    pub fn audio_scrub(&self) -> bool {
        self.audio_scrub
    }

    /// The project as edited. (The player itself plays a copy with the ready
    /// reversed renders swapped in.)
    #[allow(clippy::misnamed_getters)] // deliberately not `self.project`, the swapped-in copy
    pub fn project(&self) -> &Arc<Project> {
        &self.edited
    }

    pub fn duration(&self) -> Time {
        self.project.duration()
    }

    pub fn frame_rate(&self) -> Rational {
        self.project.frame_rate
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn stats(&self) -> PlayerStats {
        let mut s = self.stats.clone();
        if let Some(a) = &self.audio {
            s.audio_underruns = a.output.underruns();
            s.audio_latency_ms = a.output.latency_seconds() * 1000.0;
        }
        let d = &self.decode_stats;
        s.decode_slow = d.play_slow.load(Ordering::Relaxed);
        s.decode_max_ms = d.play_max_us.load(Ordering::Relaxed) as f64 / 1000.0;
        s.cache_hits = d.cache_hits.load(Ordering::Relaxed);
        s.decoder_switches = d.decoder_switches.load(Ordering::Relaxed);
        s.catchups = d.catchups.load(Ordering::Relaxed);
        s.playback_source = d.source.lock().clone();
        let (ns, frames) = (d.audio_render_ns.load(Ordering::Relaxed), d.audio_render_frames.load(Ordering::Relaxed));
        if let (Some(a), true) = (&self.audio, frames > 0) {
            let audio_secs = frames as f64 / a.output.sample_rate() as f64;
            s.mixer_cpu_pct = ns as f64 / 1e9 / audio_secs * 100.0;
        }
        s.mixer_max_ms = d.audio_render_max_us.load(Ordering::Relaxed) as f64 / 1000.0;
        s.cache_frames = d.cache_frames.load(Ordering::Relaxed);
        s.cache_mb = d.cache_bytes.load(Ordering::Relaxed) as f64 / (1 << 20) as f64;
        if s.queue_min == usize::MAX {
            s.queue_min = 0;
        }
        s
    }

    /// Frames queued ahead of the screen right now (the emptiest layer).
    pub fn queue_depth(&self) -> usize {
        self.lanes.iter().map(|l| l.frames.len() + l.upcoming.len()).min().unwrap_or(0)
    }

    /// Cumulative playback frames decoded, and the worst decode time (ms)
    /// since the last call (which resets it). For per-second logging.
    pub fn take_decode_window(&self) -> (u64, f64) {
        let d = &self.decode_stats;
        let max = d.play_max_us.swap(0, Ordering::Relaxed);
        (d.play_frames.load(Ordering::Relaxed), max as f64 / 1000.0)
    }

    pub fn reset_stats(&mut self) {
        self.stats = PlayerStats { queue_min: usize::MAX, ..Default::default() };
        self.decode_stats.reset();
        // Restart the clock-rate measurement from here (the clock itself is untouched).
        self.base_for_rate = self.base_for_rate.map(|_| (self.position(), Instant::now()));
    }

    /// Where the playhead is: at the end of the timeline exactly
    /// [`Player::duration`], one frame after the start of the last frame. For
    /// what is on screen there use [`Player::picture_time`].
    pub fn position(&self) -> Time {
        if !self.playing || self.waiting_for_video {
            return self.base;
        }
        let elapsed = match &self.audio {
            // Until the audio thread has flushed for the latest seek, hold still.
            Some(a) if a.acked_gen.load(Ordering::Acquire) != self.generation => 0.0,
            Some(a) => a.output.heard_seconds(),
            None => self.wall_start.elapsed().as_secs_f64(),
        };
        (self.base + Time::from_seconds(elapsed)).min(self.duration())
    }

    /// The time of the picture under the playhead: [`Player::position`], held
    /// on the last frame at the end of the timeline, where no clip is.
    pub fn picture_time(&self) -> Time {
        self.position().min(self.last_frame_time())
    }

    /// Start playing from the playhead, or from the start when it is at the end.
    pub fn play(&mut self) {
        if self.playing || self.duration() == Time::ZERO {
            return;
        }
        if self.base > self.last_frame_time() {
            self.seek(Time::ZERO);
        }
        self.playing = true;
        self.waiting_for_video = true;
        self.decode_stats.clock.store(self.base.0, Ordering::Relaxed);
        self.generation += 1;
        for l in &mut self.lanes {
            l.upcoming.clear();
        }
        let (time, generation) = (self.base, self.generation);
        self.broadcast(|| VideoCmd::Play { time, generation });
        if let Some(a) = &self.audio {
            a.output.set_playing(false);
            let _ = a.cmds.send(AudioCmd::Seek { time: self.base, generation: self.generation });
        }
    }

    pub fn pause(&mut self) {
        if !self.playing {
            return;
        }
        let pos = self.position();
        self.playing = false;
        self.waiting_for_video = false;
        self.broadcast(|| VideoCmd::Pause);
        if let Some(a) = &self.audio {
            a.output.set_playing(false);
        }
        // Keep the frame on screen: it's the full-quality frame at the paused
        // position already. Re-seeking would flash a proxy frame before the
        // original came back. Frames still queued from playback are dropped
        // (older generation).
        let fps = self.frame_rate();
        let at_end = pos >= self.duration();
        self.base = match self.shown_time() {
            _ if at_end => self.duration(),
            Some(t) if (pos - t).0.abs() <= Time::from_frame(2, fps).0 => t,
            _ => Time::from_frame(pos.to_frame(fps), fps),
        };
        self.generation += 1;
        let generation = self.generation;
        for l in &mut self.lanes {
            l.current_generation = generation;
            l.upcoming.clear();
        }
        // A proxy frame (heavy sources play from the proxy): seek, so the usual
        // at-rest swap to the original happens.
        let proxy_shown =
            self.lanes.iter().any(|l| l.current.as_ref().and_then(|s| s.frame.as_ref()).is_some_and(|f| f.proxy));
        // Played past the end before the last frame came on screen: fetch it.
        let last = self.last_frame_time();
        let missing = self.lanes.iter().any(|l| l.current.as_ref().is_none_or(|s| at_end && s.time < last));
        if missing || proxy_shown {
            self.seek(self.base);
        }
    }

    pub fn toggle(&mut self) {
        if self.playing { self.pause() } else { self.play() }
    }

    /// Jump to `time`, snapped to a timeline frame. Past the last frame that
    /// is the exact end of the timeline. Cheap to call every UI frame while
    /// scrubbing.
    pub fn seek(&mut self, time: Time) {
        let fps = self.frame_rate();
        let last = self.last_frame_time();
        let mut time = Time::from_frame(time.to_frame(fps), fps).max(Time::ZERO);
        if time > last {
            time = self.duration();
        }
        if self.playing {
            self.playing = false;
            if time <= last {
                // Seeking while playing restarts playback from the new spot.
                self.base = time;
                self.play();
                return;
            }
            // Nothing is left to play at the end: stop there.
            self.waiting_for_video = false;
            self.broadcast(|| VideoCmd::Pause);
            if let Some(a) = &self.audio {
                a.output.set_playing(false);
            }
        }
        self.base = time;
        // The end shows (and sounds, when scrubbing) the last frame.
        let time = self.picture_time();
        self.generation += 1;
        for l in &mut self.lanes {
            l.upcoming.clear();
        }
        self.prefetch_text(time);
        // Text changes with the playhead without any frame arriving.
        self.fresh |= self.has_text || self.has_fades || self.has_moving_effects;
        let generation = self.generation;
        self.broadcast(|| VideoCmd::Seek { time, generation });
        if let Some(a) = &self.audio {
            let _ = a.cmds.send(AudioCmd::Seek { time, generation: self.generation });
            // Audio scrub: a snippet per new position, at most every SCRUB_INTERVAL.
            if self.audio_scrub && self.last_scrub.is_none_or(|(t, at)| t != time && at.elapsed() >= SCRUB_INTERVAL) {
                let _ = a.cmds.send(AudioCmd::Scrub { time });
                self.last_scrub = Some((time, Instant::now()));
            }
        }
    }

    /// Play a mono clip recorded at `rate` Hz through the audio device now
    /// (a preview of a generated tone, not part of the timeline). Pauses
    /// playback first, since snippets are only audible while paused.
    pub fn play_preview(&mut self, mono: &[f32], rate: u32) {
        self.pause();
        if let Some(a) = &self.audio {
            a.output.play_snippet(&mono_to_stereo(mono, rate, a.output.sample_rate()));
        }
    }

    /// Preview a stereo clip (interleaved, already at [`Player::output_rate`])
    /// through the audio-scrub snippet path. Unlike [`Player::play_preview`] it
    /// does not touch playback or the clock; it is only audible while paused,
    /// and starting playback silences it. Returns false while playing.
    pub fn play_sound(&self, stereo: &[f32]) -> bool {
        match &self.audio {
            Some(a) if !self.playing => {
                a.output.play_snippet(stereo);
                true
            }
            _ => false,
        }
    }

    /// Whether a sound started with [`Player::play_sound`] is still sounding.
    pub fn sound_playing(&self) -> bool {
        !self.playing && self.audio.as_ref().is_some_and(|a| a.output.snippet_len() > 0)
    }

    /// Sample rate of the audio device, if there is one.
    pub fn output_rate(&self) -> Option<u32> {
        self.audio.as_ref().map(|a| a.output.sample_rate())
    }

    /// Stop a preview started with [`Player::play_preview`].
    pub fn stop_preview(&self) {
        if let Some(a) = &self.audio {
            a.output.play_snippet(&[]);
        }
    }

    /// Step by `frames` timeline frames (negative = backwards). Pauses playback.
    pub fn step(&mut self, frames: i64) {
        self.pause();
        let fps = self.frame_rate();
        // The end counts as the frame after the last, also when the last clip
        // ends partway through a frame.
        let last = self.last_frame_time();
        let at = if self.base > last { last.to_frame(fps) + 1 } else { self.base.to_frame(fps) };
        self.seek(Time::from_frame((at + frames).max(0), fps));
    }

    /// Start of the last frame an export writes.
    fn last_frame_time(&self) -> Time {
        let fps = self.frame_rate();
        let last = (self.duration().to_frame(fps) - 1).max(0);
        Time::from_frame(last, fps)
    }

    /// Advance to the frame due now. Call once per UI frame; returns true if the
    /// picture changed.
    pub fn update(&mut self) -> bool {
        self.heal();
        let ended = self.playing && self.position() >= self.duration();
        if ended && self.waiting_for_video {
            self.pause();
        }
        // A text picture finished drawing, or text may be fading / starting /
        // ending as the clock moves: redraw.
        self.fresh |=
            self.texts.take_arrived() || ((self.has_text || self.has_fades) && self.playing && !self.waiting_for_video);
        if self.has_moving_effects && self.playing && !self.waiting_for_video {
            let frame = self.position().to_frame(self.project.frame_rate);
            self.fresh |= std::mem::replace(&mut self.effects_frame, frame) != frame;
        }
        if self.has_text && self.playing {
            self.prefetch_text(self.position());
        }
        if !self.playing {
            return self.update_paused();
        }

        if self.waiting_for_video {
            let generation = self.generation;
            for l in &mut self.lanes {
                while l.upcoming.is_empty() {
                    match l.frames.try_recv() {
                        Ok(t) if t.generation == generation => l.upcoming.push_back(t),
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            }
            // Start once every layer's first frame is decoded and the audio
            // for this position is queued, so nothing starts behind the rest.
            let audio_ready =
                self.audio.as_ref().is_none_or(|a| a.acked_gen.load(Ordering::Acquire) == self.generation);
            if self.lanes.iter().any(|l| l.upcoming.is_empty()) || !audio_ready {
                return std::mem::take(&mut self.fresh);
            }
            self.waiting_for_video = false;
            self.wall_start = Instant::now();
            self.base_for_rate = Some((self.base, Instant::now()));
            if let Some(a) = &self.audio {
                a.output.set_playing(true);
            }
        }

        let now = self.position();
        self.decode_stats.clock.store(now.0, Ordering::Relaxed);
        if let Some((b, at)) = self.base_for_rate {
            let wall = at.elapsed().as_secs_f64();
            if wall > 0.5 {
                self.stats.clock_rate = (now - b).as_seconds() / wall;
            }
        }
        if !self.lanes.is_empty() {
            self.stats.queue_min = self.stats.queue_min.min(self.queue_depth());
        }

        let frame_dur = Time::from_frame(1, self.frame_rate());
        let generation = self.generation;
        let (mut any_changed, mut late, mut offset) = (false, false, None);
        for l in &mut self.lanes {
            let mut changed = None;
            loop {
                if l.upcoming.back().is_none_or(|f| f.time <= now) {
                    match l.frames.try_recv() {
                        Ok(t) if t.generation == generation => l.upcoming.push_back(t),
                        Ok(_) => continue,
                        Err(_) => {}
                    }
                }
                if !l.upcoming.front().is_some_and(|f| f.time <= now) {
                    break;
                }
                if changed.is_some() {
                    self.stats.skipped += 1;
                }
                changed = l.upcoming.pop_front();
            }
            if let Some(f) = changed {
                offset = Some((f.time - now).as_seconds() * 1000.0);
                late |= now - f.time > frame_dur + frame_dur;
                l.current = Some(Shown { time: f.time, frame: f.frame });
                l.current_generation = generation;
                any_changed = true;
            }
        }
        if any_changed {
            self.stats.presented += 1;
            if let Some(o) = offset {
                self.stats.last_offset_ms = o;
            }
            if late {
                self.stats.late += 1;
                if self.stats.late_frames.len() < LATE_LOG {
                    let queued = self.lanes.iter().map(|l| l.upcoming.len()).min().unwrap_or(0);
                    self.stats.late_frames.push(LateFrame {
                        after_start_ms: self.wall_start.elapsed().as_secs_f64() * 1000.0,
                        behind_ms: -offset.unwrap_or(0.0),
                        queued,
                    });
                }
            }
            self.fresh = true;
        }
        // Stop at the end, once the last frame is on screen.
        if ended {
            self.pause();
        }
        std::mem::take(&mut self.fresh)
    }

    /// Paused / scrubbing: show each layer's newest frame from this or a newer generation.
    fn update_paused(&mut self) -> bool {
        let mut any = false;
        for l in &mut self.lanes {
            l.upcoming.clear();
            let mut newest = None;
            while let Ok(t) = l.frames.try_recv() {
                if t.generation >= l.current_generation || l.current.is_none() {
                    if newest.is_some() {
                        self.stats.skipped += 1;
                    }
                    l.current_generation = t.generation;
                    newest = Some(t);
                }
            }
            if let Some(t) = newest {
                l.current = Some(Shown { time: t.time, frame: t.frame });
                any = true;
            }
        }
        if any {
            self.stats.presented += 1;
            self.fresh = true;
        }
        std::mem::take(&mut self.fresh)
    }

    /// Draw the pictures of text clips that are on screen or about to be.
    fn prefetch_text(&self, from: Time) {
        if !self.has_text {
            return;
        }
        let canvas = [self.project.width, self.project.height];
        let horizon = from + TEXT_PREFETCH;
        for c in self.project.tracks_of(TrackKind::Video).flat_map(|t| &t.clips) {
            if c.end() > from
                && c.start < horizon
                && let Some(t) = crate::text_of(c)
            {
                // Scaled-up text is drawn finer, so it stays sharp (same detail as export).
                let detail = void_core::text_detail(c.transform.scale);
                self.texts.request(t, canvas, detail);
                // A clip about to appear: also its typewriter / highlight / blur pictures.
                if c.start < from + TEXT_VARIANT_HORIZON {
                    self.texts.request_variants(c.id, t, canvas, detail);
                }
            }
        }
    }

    /// Size (canvas pixels) of the picture of a text clip, once drawn.
    pub fn text_size(&self, clip: void_core::ClipId) -> Option<[f32; 2]> {
        self.texts.size_of(clip)
    }

    /// How far each text on screen is drawn from its own position (canvas
    /// heights, down is positive), for those that were moved so they don't
    /// cover another one ([`void_core::unstack`]). Empty almost always.
    pub fn text_shifts(&self) -> Vec<(void_core::ClipId, f32)> {
        let t = self.picture_time();
        let texts = || self.project.tracks_of(TrackKind::Video).filter_map(|tr| tr.clip_at(t)).filter(|c| c.is_text());
        if texts().count() < 2 {
            return vec![];
        }
        let fps = self.project.frame_rate;
        let frame_time = Time::from_frame(t.to_frame(fps), fps);
        let is_text = |l: &ShownLayer| (l.slot >= crate::text_layers::TEXT_SLOT_BASE).then_some(l.track);
        let shift = |l: ShownLayer| {
            let clip = self.project.track(is_text(&l)?)?.clip_at(t)?;
            let own = clip.text_at(frame_time)?.1.y;
            (l.transform.y != own).then_some((clip.id, l.transform.y - own))
        };
        self.layers().into_iter().filter_map(shift).collect()
    }

    /// The layers on screen, bottom to top (gaps left out), with each clip's
    /// transform. An empty list means black.
    pub fn layers(&self) -> Vec<ShownLayer> {
        let t = self.picture_time();
        // Fades are evaluated at the timeline frame under the playhead, as export does.
        let fps = self.project.frame_rate;
        let frame_time = Time::from_frame(t.to_frame(fps), fps);
        let canvas = [self.project.width, self.project.height];
        let mut layers: Vec<ShownLayer> = self
            .project
            .tracks_of(TrackKind::Video)
            .filter_map(|track| {
                if let Some(clip) = track.clip_at(t).filter(|c| c.is_text()) {
                    // Animation presets and the word highlight at the timeline
                    // frame, as export evaluates them (`Clip::text_at`).
                    let (text, mut transform) = clip.text_at(frame_time)?;
                    let detail = void_core::text_detail(clip.transform.scale);
                    let picture = self.texts.get(clip.id, &text, canvas, detail)?;
                    transform.opacity *= clip.fade_opacity(frame_time);
                    return Some(vec![ShownLayer {
                        track: track.id,
                        slot: crate::text_layers::TEXT_SLOT_BASE + track.id as u64,
                        frame: picture.frame.clone(),
                        transform,
                        native_size: Some(picture.size),
                        key: None,
                        crop: void_core::Crop::NONE,
                        vignette: None,
                        glow: None,
                        blur_fill: None,
                        grade: None,
                        effects: clip.text_effects(frame_time),
                        mix: None,
                        outside_zoom: self.project.outside_zoom(clip, frame_time),
                    }]);
                }
                if let Some(lanes) = self.resolved.get(&track.id) {
                    return Some(self.transition_layers(track.id, lanes, t));
                }
                let l = self.lanes.iter().find(|l| l.track == track.id && l.sub == 0)?;
                let shown = l.current.as_ref()?;
                let frame = shown.frame.clone()?;
                let clip = track.clip_at(shown.time);
                let at = if clip.is_some_and(|c| c.contains(frame_time)) { frame_time } else { shown.time };
                Some(vec![layer_of(track.id, 0, frame, clip, None, at, &self.project)])
            })
            .flatten()
            .collect();
        // Two texts on screen at once never draw on top of each other (the
        // same function as the export).
        let project = &self.project;
        crate::text_layers::unstack_layers(
            &mut layers,
            canvas,
            |l| {
                let caption = project.track(l.track)?.clip_at(t).is_some_and(void_core::Clip::is_caption);
                Some(void_core::TextBox { transform: l.transform, size: l.native_size?, caption })
            },
            |l, y| l.transform.y = y,
        );
        layers
    }

    /// Compositor slots of the tracks that have transitions (both sub-lanes
    /// of each), so the app can set up their blending ahead of playback
    /// (`void_render::Compositor::prepare_pairs`).
    pub fn transition_slots(&self) -> Vec<u64> {
        let mut tracks: Vec<TrackId> = self.resolved.keys().copied().collect();
        tracks.sort();
        tracks.into_iter().flat_map(|t| (0..2).map(move |sub| crate::transitions::slot(t, sub))).collect()
    }

    /// Compositor slots that may draw effects, so the app can build their
    /// pipelines ahead of playback (`void_render::Compositor::prepare_effects`).
    /// Empty for a project without any.
    pub fn effect_slots(&self) -> Vec<u64> {
        if !self.has_effects {
            return vec![];
        }
        let tracks = self.project.tracks_of(TrackKind::Video);
        tracks.flat_map(|t| (0..2).map(|sub| crate::transitions::slot(t.id, sub))).collect()
    }

    /// The layers of a track with transitions at `t`: the pictures its two
    /// workers have on screen, paired and weighted while a transition runs
    /// (the same [`crate::transitions::parts`] as export).
    fn transition_layers(&self, track: TrackId, lanes: &[Vec<void_core::Clip>; 2], t: Time) -> Vec<ShownLayer> {
        let Some(playable) = self.playable.track(track) else { return vec![] };
        let frame_of = |sub: usize| {
            let shown = self.lanes.iter().find(|l| l.track == track && l.sub == sub)?.current.as_ref()?;
            Some((shown.time, shown.frame.clone()?))
        };
        // Progress is taken at the timeline frame under the playhead, as export does.
        let fps = self.project.frame_rate;
        let at = Time::from_frame(t.to_frame(fps), fps);
        let canvas = [self.project.width, self.project.height];
        let layers: Vec<ShownLayer> = crate::transitions::parts(playable, lanes, at, canvas)
            .into_iter()
            .filter_map(|p| Some(layer_of(track, p.sub, frame_of(p.sub)?.1, Some(p.clip), p.mix, at, &self.project)))
            .collect();
        if !layers.is_empty() {
            return layers;
        }
        // Nothing for the playhead's clip yet (scrubbing shows nearby frames
        // first): the newest picture either worker has, placed as its own clip.
        (0..2)
            .filter_map(|sub| Some((sub, frame_of(sub)?)))
            .max_by_key(|(_, (time, _))| *time)
            .map(|(sub, (time, frame))| {
                let clip = crate::transitions::clip_at(&lanes[sub], time);
                layer_of(
                    track,
                    sub,
                    frame,
                    clip.and_then(|c| playable.clips.iter().find(|o| o.id == c.id)),
                    None,
                    at,
                    &self.project,
                )
            })
            .into_iter()
            .collect()
    }

    /// The topmost frame on screen (`None` = black): stats and the proxy badge.
    pub fn current_frame(&self) -> Option<&Arc<VideoFrame>> {
        self.lanes.iter().rev().find_map(|l| l.current.as_ref().and_then(|s| s.frame.as_ref()))
    }

    /// Whether any layer on screen is a proxy frame.
    pub fn showing_proxy(&self) -> bool {
        self.lanes.iter().any(|l| l.current.as_ref().and_then(|s| s.frame.as_ref()).is_some_and(|f| f.proxy))
    }

    /// Timeline time of the picture on screen (the top layer that has shown one).
    pub fn shown_time(&self) -> Option<Time> {
        self.lanes.iter().rev().find_map(|l| l.current.as_ref().map(|s| s.time))
    }

    /// Paused: whether every video layer with a clip under the playhead
    /// shows the exact frame for it (stamped with the time of that frame,
    /// not a nearby scrub preview, and not a proxy frame), so the picture
    /// won't change again until the playhead moves. Tests wait for this
    /// rather than for a quiet spell, which a busy machine can outlast.
    pub fn settled(&self) -> bool {
        if self.playing {
            return false;
        }
        let t = self.picture_time();
        self.lanes.iter().all(|l| {
            let needed = match self.resolved.get(&l.track) {
                Some(lanes) => crate::transitions::clip_at(&lanes[l.sub], t).is_some(),
                None => {
                    l.sub == 0 && self.project.track(l.track).and_then(|tr| tr.clip_at(t)).is_some_and(|c| !c.is_text())
                }
            };
            !needed || l.current.as_ref().is_some_and(|s| s.time == t && s.frame.as_ref().is_some_and(|f| !f.proxy))
        })
    }

    /// True once anything has been shown (always, with no video tracks: black).
    pub fn has_picture(&self) -> bool {
        self.lanes.is_empty() || self.lanes.iter().any(|l| l.current.is_some())
    }

    /// Number of video layers being decoded.
    pub fn layer_count(&self) -> usize {
        self.lanes.len()
    }
}

#[cfg(test)]
mod preview_tests {
    use super::mono_to_stereo;

    #[test]
    fn preview_resampling_keeps_the_length_and_duplicates_channels() {
        let mono: Vec<f32> = (0..480).map(|i| (i as f32 / 480.0).sin()).collect();
        for to in [44_100u32, 48_000, 96_000] {
            let st = mono_to_stereo(&mono, 48_000, to);
            let frames = st.len() / 2;
            assert_eq!(frames, (480u64 * to as u64 / 48_000) as usize);
            assert!(st.chunks(2).all(|f| f[0] == f[1]));
        }
        assert!(mono_to_stereo(&[], 48_000, 44_100).is_empty());
    }

    /// Audit bug 3: a video worker that panics is restarted, so the layer
    /// shows pictures again instead of freezing (or holding playback).
    #[test]
    fn a_panicking_video_worker_is_restarted() {
        use super::Player;
        use std::sync::Arc;
        use void_core::{Project, Rational, Source, SourceVideo, Time};
        let mut player = match Player::new(void_media::HwAccel::Software, || {}) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("SKIPPED: no player ({e:#})");
                return;
            }
        };
        player.panic_lanes.store(1, std::sync::atomic::Ordering::SeqCst);
        let before = void_media::guard::panic_count();
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        // Any existing file: the worker panics before it opens it.
        let src = p.add_source(Source {
            id: 0,
            path: concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml").into(),
            name: "x.mp4".into(),
            duration: Time::from_seconds(10.0),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: Rational::new(60, 1),
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: vec![],
            fingerprint: None,
        });
        p.place_source_at(src, Time::ZERO, 0);
        player.set_project(Arc::new(p));
        assert_eq!(player.layer_count(), 1);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while player.worker_restarts() == 0 && std::time::Instant::now() < until {
            player.update();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(player.worker_restarts(), 1, "the dead lane was restarted");
        assert!(void_media::guard::panic_count() > before);
        assert_eq!(player.layer_count(), 1);
        assert!(player.lanes.iter().all(|l| !l.dead.load(std::sync::atomic::Ordering::SeqCst)));
    }
}

//! Background proxy generation and the proxy cache.
//!
//! Proxies are H.264 all-intra files (QP 34) at most 960 px on the long side, at the
//! source frame rate, with the source's colour tags and no audio. Every frame
//! is a keyframe, so an exact seek decodes one small frame (~2 ms): scrubbing
//! and playback no longer depend on the source's codec, bitrate or GOP. Export
//! always reads the originals.
//!
//! Generation runs the `ffmpeg` CLI as low-priority child processes (`nice`,
//! idle I/O class), so it never competes with playback. Encoding uses VAAPI,
//! falling back to libx264 if VAAPI encode is unavailable. Long sources are
//! split at a keyframe into two segments, one decoded in hardware and one in
//! software, which run in parallel. High-bitrate HEVC decodes below real time
//! on either decoder alone (72 / 101 fps at 343 Mbit/s); together they are
//! faster. The segments are concatenated losslessly (all-intra, `-c copy`).
//!
//! Cache: `~/.cache/void-editor/proxies/<key>.mp4`. The key hashes the source's
//! canonical path, size, mtime and the proxy format version, so an edited
//! source gets a new proxy and an existing proxy is reused on the next import.
//! Files are written as `.partial` and renamed when complete.
//!
//! Queue order: sources that can't play smoothly from the original come
//! first (see [`playback_risk`]).

use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;
use void_core::file::Fnv64;
use void_core::{Fingerprint, Source, SourceId, Time};
use void_media::backend::{self as hw, Backend};
use void_media::process::{background_command, resume_process, spawn_tied, suspend_process};

/// Bump when the proxy format changes, so old proxies are regenerated.
/// v2: resolution became a setting and part of the cache key.
const PROXY_VERSION: u32 = 2;

/// Proxy resolution (the short side of a landscape frame).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ProxyResolution {
    P540,
    #[default]
    P720,
    P1080,
}

impl ProxyResolution {
    pub const ALL: [ProxyResolution; 3] = [ProxyResolution::P540, ProxyResolution::P720, ProxyResolution::P1080];

    /// Short side in pixels (540 / 720 / 1080).
    pub fn short_side(self) -> u32 {
        match self {
            ProxyResolution::P540 => 540,
            ProxyResolution::P720 => 720,
            ProxyResolution::P1080 => 1080,
        }
    }

    /// Long side in pixels (960 / 1280 / 1920).
    pub fn long_side(self) -> u32 {
        self.short_side() * 16 / 9
    }

    pub fn label(self) -> &'static str {
        match self {
            ProxyResolution::P540 => "540p",
            ProxyResolution::P720 => "720p",
            ProxyResolution::P1080 => "1080p",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.label().eq_ignore_ascii_case(s.trim()))
    }

    fn from_short_side(px: u32) -> Self {
        Self::ALL.into_iter().find(|r| r.short_side() == px).unwrap_or_default()
    }
}
/// Sources shorter than this are encoded in one segment.
const SPLIT_MIN: Time = Time(60 * void_core::time::TICKS_PER_SECOND);

/// Proxy state of one source.
#[derive(Clone, Debug, PartialEq)]
pub enum ProxyStatus {
    Queued,
    /// Progress 0..=1.
    Building(f32),
    Ready(PathBuf),
    Failed(String),
}

struct Job {
    res: ProxyResolution,
    source: SourceId,
    path: PathBuf,
    duration: Time,
    risk: f64,
    codec: String,
    width: u32,
    height: u32,
}

#[derive(Default)]
struct Shared {
    status: HashMap<SourceId, ProxyStatus>,
    queue: Vec<Job>,
    /// Every source requested so far (re-queued when the resolution changes).
    sources: HashMap<SourceId, Source>,
}

/// Pauses background `ffmpeg` children while playback runs. Proxy builds
/// decode and encode on the same GPU video engine (and CPU) that playback
/// decodes on; on a 1080p120 source a build running alongside slowed hardware
/// decode to the whole frame budget, so a clip's first play (right after
/// import, while its proxy builds) showed late frames and switched to
/// software decode mid-play. Playback always wins: builds wait while it runs.
#[derive(Default)]
pub(crate) struct Hold {
    /// Children are paused (playback is running).
    on: AtomicBool,
    /// Process ids of the running children.
    pids: Mutex<Vec<u32>>,
}

impl Hold {
    /// Pause (`true`) or resume the children; nothing happens if unchanged.
    pub(crate) fn set(&self, on: bool) {
        let pids = self.pids.lock();
        if self.on.swap(on, Ordering::Relaxed) == on {
            return;
        }
        for &pid in pids.iter() {
            if on { suspend_process(pid) } else { resume_process(pid) }
        }
    }

    /// Track a newly started child (paused at once if playback runs) until
    /// the guard drops.
    pub(crate) fn track(&self, pid: u32) -> Held<'_> {
        let mut pids = self.pids.lock();
        if self.on.load(Ordering::Relaxed) {
            suspend_process(pid);
        }
        pids.push(pid);
        Held { hold: self, pid }
    }
}

/// A child tracked by a [`Hold`]; resumed (so a kill or wait can finish) and
/// forgotten on drop.
pub(crate) struct Held<'a> {
    hold: &'a Hold,
    pid: u32,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut pids = self.hold.pids.lock();
        pids.retain(|&p| p != self.pid);
        if self.hold.on.load(Ordering::Relaxed) {
            resume_process(self.pid);
        }
    }
}

/// Owns the proxy worker thread.
pub struct ProxyManager {
    shared: Arc<Mutex<Shared>>,
    wake: crossbeam_channel::Sender<()>,
    cancel: Arc<AtomicBool>,
    /// Bumped on every status change, so the UI can cheaply tell when to refresh.
    changes: Arc<AtomicU64>,
    cache_dir: PathBuf,
    /// Current resolution (short side, px).
    resolution: Arc<std::sync::atomic::AtomicU32>,
    /// Ask the running build to stop (resolution changed).
    abort_current: Arc<AtomicBool>,
    /// Size limit of the cache in bytes (Preferences > Storage).
    limit: Arc<AtomicU64>,
    /// Pauses the running build while playback runs.
    hold: Arc<Hold>,
}

impl ProxyManager {
    /// `notify` is called (from the worker) whenever a status changes.
    pub fn new(resolution: ProxyResolution, notify: impl Fn() + Send + 'static) -> Self {
        let cache_dir =
            void_media::paths::cache().unwrap_or_else(|| std::env::temp_dir().join("void-editor")).join("proxies");
        remove_partials(&cache_dir);
        remove_other_resolutions(&cache_dir, resolution);
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (wake, rx) = crossbeam_channel::unbounded::<()>();
        let cancel = Arc::new(AtomicBool::new(false));
        let changes = Arc::new(AtomicU64::new(0));
        let abort_current = Arc::new(AtomicBool::new(false));
        // No limit until the owner sets one (`set_cache_limit`): evicting with a
        // default before the user's larger limit arrives would lose proxies.
        let limit = Arc::new(AtomicU64::new(u64::MAX));
        let hold = Arc::new(Hold::default());
        let (s, c, ch, dir, ab, l, h) = (
            shared.clone(),
            cancel.clone(),
            changes.clone(),
            cache_dir.clone(),
            abort_current.clone(),
            limit.clone(),
            hold.clone(),
        );
        void_media::guard::spawn("proxies", "the proxy builder", move || worker(s, rx, c, ab, ch, dir, l, h, notify))
            .expect("spawn proxy thread");
        let resolution = Arc::new(std::sync::atomic::AtomicU32::new(resolution.short_side()));
        Self { shared, wake, cancel, changes, cache_dir, resolution, abort_current, limit, hold }
    }

    /// Tell the builder whether playback is running: while it is, the running
    /// build's `ffmpeg` processes are paused (see [`Hold`]). Cheap when
    /// unchanged; call it every frame.
    pub fn set_playing(&self, playing: bool) {
        self.hold.set(playing);
    }

    /// Set the cache size limit (bytes): the least recently used proxies go
    /// (on the worker) until the cache fits, never the open project's ones
    /// (audit bug 4).
    pub fn set_cache_limit(&self, bytes: u64) {
        self.limit.store(bytes, Ordering::Relaxed);
        let _ = self.wake.send(());
    }

    /// The cache size limit in bytes.
    pub fn cache_limit(&self) -> u64 {
        self.limit.load(Ordering::Relaxed)
    }

    pub fn resolution(&self) -> ProxyResolution {
        ProxyResolution::from_short_side(self.resolution.load(Ordering::Relaxed))
    }

    /// Change the proxy resolution: proxies at other resolutions are deleted
    /// and every known source is queued again at the new one.
    pub fn set_resolution(&self, res: ProxyResolution) {
        if res == self.resolution() {
            return;
        }
        self.resolution.store(res.short_side(), Ordering::Relaxed);
        let sources: Vec<Source> = {
            let mut sh = self.shared.lock();
            sh.queue.clear();
            sh.status.clear();
            sh.sources.values().cloned().collect()
        };
        self.abort_current.store(true, Ordering::Relaxed);
        remove_other_resolutions(&self.cache_dir, res);
        for s in &sources {
            self.request(s);
        }
        self.changes.fetch_add(1, Ordering::Relaxed);
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Ensure `source` has a proxy: reuse a cached one or queue generation.
    pub fn request(&self, source: &Source) {
        let Some(video) = &source.video else { return };
        // Images decode instantly: no proxy (stills are decoded once anyway).
        if video.kind != void_core::VideoKind::Video {
            return;
        }
        let res = self.resolution();
        let Ok(final_path) = proxy_path(&self.cache_dir, &source.path, res) else { return };
        let mut sh = self.shared.lock();
        sh.sources.insert(source.id, source.clone());
        if final_path.exists() {
            // Recently used proxies are the last to be evicted.
            crate::disk_cache::touch(&final_path);
            sh.status.insert(source.id, ProxyStatus::Ready(final_path));
        } else if !sh.queue.iter().any(|j| j.source == source.id) {
            let risk = playback_risk(&video.codec, video.bit_rate, video.frame_rate.as_f64());
            sh.queue.push(Job {
                res,
                source: source.id,
                path: source.path.clone(),
                duration: source.duration,
                risk,
                codec: video.codec.clone(),
                width: video.width,
                height: video.height,
            });
            sh.status.insert(source.id, ProxyStatus::Queued);
        }
        drop(sh);
        self.changes.fetch_add(1, Ordering::Relaxed);
        let _ = self.wake.send(());
    }

    /// Forget every source (a different project was opened). The running build
    /// is aborted; cached proxies stay on disk for reuse.
    pub fn reset(&self) {
        let mut sh = self.shared.lock();
        sh.queue.clear();
        sh.status.clear();
        sh.sources.clear();
        drop(sh);
        self.abort_current.store(true, Ordering::Relaxed);
        self.changes.fetch_add(1, Ordering::Relaxed);
    }

    /// Delete the cached proxy (if any) and generate it again.
    pub fn rebuild(&self, source: &Source) {
        self.delete(source);
        self.request(source);
    }

    /// Delete the cached proxy; the source plays from the original.
    pub fn delete(&self, source: &Source) {
        if let Ok(p) = proxy_path(&self.cache_dir, &source.path, self.resolution()) {
            let _ = std::fs::remove_file(p);
        }
        let mut sh = self.shared.lock();
        sh.queue.retain(|j| j.source != source.id);
        sh.status.remove(&source.id);
        drop(sh);
        self.changes.fetch_add(1, Ordering::Relaxed);
    }

    pub fn status(&self, source: SourceId) -> Option<ProxyStatus> {
        self.shared.lock().status.get(&source).cloned()
    }

    /// Whether proxies are queued or being built.
    pub fn busy(&self) -> bool {
        self.shared.lock().status.values().any(|s| matches!(s, ProxyStatus::Queued | ProxyStatus::Building(_)))
    }

    /// Ready proxies, for the player.
    pub fn ready(&self) -> HashMap<SourceId, PathBuf> {
        self.shared
            .lock()
            .status
            .iter()
            .filter_map(|(id, s)| match s {
                ProxyStatus::Ready(p) => Some((*id, p.clone())),
                _ => None,
            })
            .collect()
    }

    /// Changes counter (compare with a previous value to detect updates).
    pub fn changes(&self) -> u64 {
        self.changes.load(Ordering::Relaxed)
    }

    /// Total size of the proxy cache, in bytes.
    pub fn cache_bytes(&self) -> u64 {
        std::fs::read_dir(&self.cache_dir)
            .map(|d| d.filter_map(|e| e.ok()?.metadata().ok()).map(|m| m.len()).sum())
            .unwrap_or(0)
    }
}

impl Drop for ProxyManager {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        let _ = self.wake.send(());
    }
}

/// How likely a source is to stutter when played from the original, relative
/// to the decoder's real-time capacity (measured on an RX 9070 XT + 5800X;
/// see CLAUDE.md). Above 1.0 means "proxy needed for smooth playback";
/// higher scores are generated first.
pub fn playback_risk(codec: &str, bit_rate: u64, fps: f64) -> f64 {
    let mbps = bit_rate as f64 / 1e6;
    // Best real-time bitrate capacity (Mbit/s) across hardware and software decode.
    let capacity = match codec {
        "hevc" => 150.0, // both decoders top out near this at 1080p120
        "h264" => 600.0, // software fallback handles very high bitrates
        "av1" => 150.0,
        _ => 100.0,
    };
    // Frame-rate pressure: per-frame overhead matters at 120 fps.
    let fps_factor = (fps / 60.0).max(1.0).sqrt();
    mbps * fps_factor / capacity
}

/// Cache path for a source at a resolution: `<stem>-<res>-<hash>.mp4`, where
/// the hash covers the file's content fingerprint, resolution and format
/// version. A moved or renamed source keeps its proxy (see [`adopt_cached`]).
pub fn proxy_path(cache_dir: &Path, source: &Path, res: ProxyResolution) -> Result<PathBuf> {
    let (version, side) = (PROXY_VERSION.to_le_bytes(), res.short_side().to_le_bytes());
    let mut extra: Vec<&[u8]> = vec![&version, &side];
    if !void_media::orientation_of(source).is_upright() {
        // Proxies of turned videos used to be squashed into the recorded size.
        extra.push(b"upright");
    }
    let (stem, hash) = cache_key(source, &extra)?;
    let suffix = format!("-{}-{hash:016x}.mp4", res.label());
    let legacy =
        legacy_cache_key(source, &extra).map(|(s, h)| cache_dir.join(format!("{s}-{}-{h:016x}.mp4", res.label())));
    Ok(adopt_cached(cache_dir, &format!("{stem}{suffix}"), &suffix, legacy.ok()))
}

/// The cache file `name` in `dir`. If it doesn't exist but a file for the same
/// content does (same `suffix`, i.e. same hash, under an old file name after a
/// source was renamed; or `legacy`, named by the pre-fingerprint key), that
/// file is renamed to `name` so it's reused instead of rebuilt.
pub(crate) fn adopt_cached(dir: &Path, name: &str, suffix: &str, legacy: Option<PathBuf>) -> PathBuf {
    let path = dir.join(name);
    if path.exists() {
        return path;
    }
    let same_content = std::fs::read_dir(dir).ok().and_then(|entries| {
        entries
            .flatten()
            .map(|e| e.path())
            .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().ends_with(suffix)))
    });
    if let Some(old) = same_content.or(legacy.filter(|l| l.exists()))
        && std::fs::rename(&old, &path).is_ok()
    {
        log::info!("cache: reusing {} as {}", old.display(), path.display());
    }
    path
}

/// File-name-safe stem and a hash identifying this file's *content* (size and
/// head/tail hash, see [`Fingerprint`]) plus `extra` (format versions,
/// parameters). Shared by every derived-media cache (proxies, waveform
/// peaks). Content-based, so moving or renaming a source keeps its caches.
pub(crate) fn cache_key(source: &Path, extra: &[&[u8]]) -> Result<(String, u64)> {
    let canonical = void_core::file::canonical(source).with_context(|| format!("{}", source.display()))?;
    let fp = fingerprint(&canonical)?;
    let mut h = Fnv64::new();
    h.write(b"content");
    h.write(&fp.size.to_le_bytes());
    h.write(&fp.hash.to_le_bytes());
    for e in extra {
        h.write(e);
    }
    Ok((file_stem(&canonical), h.finish()))
}

/// The pre-Phase-8 key (canonical path, size, mtime), to adopt old caches.
pub(crate) fn legacy_cache_key(source: &Path, extra: &[&[u8]]) -> Result<(String, u64)> {
    let canonical = source.canonicalize()?;
    let meta = std::fs::metadata(&canonical)?;
    let mtime =
        meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let mut h = Fnv64::new();
    h.write(canonical.as_os_str().as_encoded_bytes());
    h.write(&meta.len().to_le_bytes());
    h.write(&mtime.to_le_bytes());
    for e in extra {
        h.write(e);
    }
    Ok((file_stem(&canonical), h.finish()))
}

fn file_stem(canonical: &Path) -> String {
    let stem = canonical.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(40).collect()
}

/// [`Fingerprint::of`], memoized per (path, size, mtime) so repeated cache
/// lookups don't re-read the file.
pub fn fingerprint(path: &Path) -> Result<Fingerprint> {
    type Memo = Mutex<HashMap<(PathBuf, u64, u128), Fingerprint>>;
    static MEMO: std::sync::OnceLock<Memo> = std::sync::OnceLock::new();
    let meta = std::fs::metadata(path).with_context(|| format!("{}", path.display()))?;
    let mtime =
        meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    let key = (path.to_path_buf(), meta.len(), mtime);
    let memo = MEMO.get_or_init(Default::default);
    if let Some(fp) = memo.lock().get(&key) {
        return Ok(*fp);
    }
    let fp = Fingerprint::of(path).with_context(|| format!("{}", path.display()))?;
    memo.lock().insert(key, fp);
    Ok(fp)
}

#[allow(clippy::too_many_arguments)]
fn worker(
    shared: Arc<Mutex<Shared>>,
    wake: crossbeam_channel::Receiver<()>,
    cancel: Arc<AtomicBool>,
    abort_current: Arc<AtomicBool>,
    changes: Arc<AtomicU64>,
    cache_dir: PathBuf,
    limit: Arc<AtomicU64>,
    hold: Arc<Hold>,
    notify: impl Fn(),
) {
    let set = |id: SourceId, st: ProxyStatus| {
        shared.lock().status.insert(id, st);
        changes.fetch_add(1, Ordering::Relaxed);
        notify();
    };
    // Keep the cache under its limit (at start, after each build, and when
    // the limit changes: every wake-up). The open project's proxies stay.
    let fit = || {
        let keep: Vec<PathBuf> = shared
            .lock()
            .status
            .values()
            .filter_map(|s| match s {
                ProxyStatus::Ready(p) => Some(p.clone()),
                _ => None,
            })
            .collect();
        crate::disk_cache::prune(&cache_dir, limit.load(Ordering::Relaxed), &|p| keep.iter().any(|k| k == p))
    };
    loop {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        fit();
        // Highest playback risk first; ties in import order.
        let job = {
            let mut sh = shared.lock();
            let best = sh.queue.iter().enumerate().max_by(|a, b| a.1.risk.total_cmp(&b.1.risk).then(b.0.cmp(&a.0)));
            best.map(|(i, _)| i).map(|i| sh.queue.remove(i))
        };
        let Some(job) = job else {
            if wake.recv().is_err() {
                return;
            }
            continue;
        };
        // Room on the disk for this proxy, after keeping the cache in its
        // limit? A full disk would break saves and exports too (audit bug 4).
        let need = crate::disk_cache::proxy_estimate(job.duration.as_seconds(), job.res.short_side());
        let free = crate::disk_cache::free_space(&cache_dir);
        if !crate::disk_cache::room_for(free, need) {
            let name = job.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let msg = low_space_message(&name, need, free.unwrap_or(0));
            hw::push_notice(msg.clone());
            set(job.source, ProxyStatus::Failed(msg));
            continue;
        }
        set(job.source, ProxyStatus::Building(0.0));
        abort_current.store(false, Ordering::Relaxed);
        let started = Instant::now();
        let stop = || cancel.load(Ordering::Relaxed) || abort_current.load(Ordering::Relaxed);
        // A panic (audit bug 3) fails this proxy only; the worker goes on.
        let result = void_media::guard::catch("a proxy build", || {
            build(&job, &cache_dir, &hold, &stop, &|p| {
                // Only report while this job is still wanted (not deleted meanwhile).
                let mut sh = shared.lock();
                if let Some(st @ ProxyStatus::Building(_)) = sh.status.get_mut(&job.source) {
                    *st = ProxyStatus::Building(p);
                    drop(sh);
                    changes.fetch_add(1, Ordering::Relaxed);
                    notify();
                }
            })
        })
        .unwrap_or_else(|e| {
            if let Ok(f) = proxy_path(&cache_dir, &job.path, job.res) {
                remove_build_leftovers(&f);
            }
            Err(e.into())
        });
        let still_wanted = matches!(shared.lock().status.get(&job.source), Some(ProxyStatus::Building(_)));
        match result {
            Ok(path) if still_wanted => {
                log::info!(
                    "proxy for {} ready in {:.1}s ({:.1}× realtime)",
                    job.path.display(),
                    started.elapsed().as_secs_f64(),
                    job.duration.as_seconds() / started.elapsed().as_secs_f64()
                );
                set(job.source, ProxyStatus::Ready(path));
            }
            Ok(path) => {
                // Unwanted (deleted, or project closed) unless a new request
                // already picked the finished file up.
                let in_use = shared.lock().status.values().any(|s| matches!(s, ProxyStatus::Ready(p) if *p == path));
                if !in_use {
                    let _ = std::fs::remove_file(path);
                }
            }
            Err(e) if still_wanted && !cancel.load(Ordering::Relaxed) => {
                log::error!("proxy for {}: {e:#}", job.path.display());
                set(job.source, ProxyStatus::Failed(format!("{e:#}")));
            }
            Err(_) => {}
        }
    }
}

/// The status-bar and proxy-status text when a proxy is skipped for space.
pub fn low_space_message(name: &str, need: u64, free: u64) -> String {
    use crate::disk_cache::{SPACE_MARGIN, size_label};
    format!(
        "Low disk space: no proxy for {name} (it needs about {}, {} is free and {} is kept spare). It plays from \
         the original; free some space or lower the proxy cache limit in Preferences > Storage, then rebuild it.",
        size_label(need),
        size_label(free),
        size_label(SPACE_MARGIN)
    )
}

/// One encode job for a time range of the source.
struct Segment {
    start: Option<Time>,
    len: Option<Time>,
    /// Decoder of this segment (hardware for the first part).
    decode: Backend,
    out: PathBuf,
}

fn build(job: &Job, cache_dir: &Path, hold: &Hold, stop: &dyn Fn() -> bool, progress: &dyn Fn(f32)) -> Result<PathBuf> {
    std::fs::create_dir_all(cache_dir)?;
    let final_path = proxy_path(cache_dir, &job.path, job.res)?;
    let partial = final_path.with_extension("partial.mp4");
    let info = void_media::probe(&job.path)?;
    let tags = info.video_streams().next().map(|v| v.color.clone()).unwrap_or_default();
    // `ffmpeg` turns the picture itself, but only in system memory.
    let turned = !void_media::orientation_of(&job.path).is_upright();
    let hw_decode = || if turned { Backend::Software } else { hw::cli_decode_backend() };

    // Split long sources at a keyframe: hardware decodes the first part,
    // software the rest, in parallel. The hardware share is a per-codec prior
    // from measured decode speeds (HEVC: HW 72 vs SW 101 fps; H.264: 92 vs 351).
    let segments = if job.duration >= SPLIT_MIN {
        let hw_share = match job.codec.as_str() {
            "hevc" => 0.42,
            "h264" => 0.2,
            _ => 0.5,
        };
        let target = Time((job.duration.0 as f64 * hw_share) as i64);
        // Cut just before a keyframe, so segment 2 starts exactly on it and no
        // frame is duplicated or lost at the boundary.
        let dec = void_media::VideoDecoder::open(&job.path, void_media::HwAccel::Software)?;
        let key = dec.keyframe_at_or_before(target).filter(|k| *k > Time::ZERO);
        match key {
            Some(k) => {
                let cut = k - Time(dec.frame_duration().0 / 2);
                vec![
                    Segment {
                        start: None,
                        len: Some(cut),
                        decode: hw_decode(),
                        out: partial.with_extension("seg0.mp4"),
                    },
                    Segment {
                        start: Some(cut),
                        len: None,
                        decode: Backend::Software,
                        out: partial.with_extension("seg1.mp4"),
                    },
                ]
            }
            None => vec![Segment { start: None, len: None, decode: Backend::Software, out: partial.clone() }],
        }
    } else {
        let decode = if job.codec == "h264" { Backend::Software } else { hw_decode() };
        vec![Segment { start: None, len: None, decode, out: partial.clone() }]
    };

    let (w, h) = proxy_size(job.width, job.height, job.res);
    let total = job.duration.as_seconds().max(0.001);
    let done: Vec<Arc<Mutex<f64>>> = segments.iter().map(|_| Arc::new(Mutex::new(0.0))).collect();
    let report = || progress((done.iter().map(|d| *d.lock()).sum::<f64>() / total).min(0.99) as f32);

    // Run all segments in parallel; retry a failed one once in software.
    let encode = hw::intra_encoder().unwrap_or(Backend::Software);
    let mut children: Vec<(Child, std::thread::JoinHandle<()>)> = vec![];
    let mut held = vec![];
    for (seg, d) in segments.iter().zip(&done) {
        let child = spawn_segment(&job.path, seg, seg.decode, w, h, &tags, encode, d.clone())?;
        held.push(hold.track(child.0.id()));
        children.push(child);
    }
    let mut ok = vec![false; segments.len()];
    loop {
        if stop() {
            for (c, _) in &mut children {
                let _ = c.kill();
            }
            drop(held);
            for (c, _) in &mut children {
                let _ = c.wait();
            }
            bail!("cancelled");
        }
        let mut all_done = true;
        for (i, (child, _)) in children.iter_mut().enumerate() {
            match child.try_wait()? {
                Some(status) => ok[i] = status.success(),
                None => all_done = false,
            }
        }
        report();
        if all_done {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    drop(held);
    for (i, seg) in segments.iter().enumerate() {
        if !ok[i] {
            // Software decode too: the hardware decoder may be what failed.
            log::warn!(
                "proxy segment {i} failed ({} decode, {} encode); retrying in software",
                seg.decode.label(),
                encode.label()
            );
            let (mut child, reader) =
                spawn_segment(&job.path, seg, Backend::Software, w, h, &tags, Backend::Software, done[i].clone())?;
            let _held = hold.track(child.id());
            if !child.wait()?.success() {
                bail!("ffmpeg failed for {}", job.path.display());
            }
            let _ = reader.join();
        }
    }

    if segments.len() > 1 {
        let list = partial.with_extension("txt");
        let body: String = segments
            .iter()
            .map(|s| format!("file '{}'\n", s.out.display().to_string().replace('\'', "'\\''")))
            .collect();
        std::fs::write(&list, body)?;
        let status = void_media::process::command(void_media::tools::ffmpeg())
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i"])
            .arg(&list)
            .args(["-c", "copy", "-movflags", "+faststart"])
            .arg(&partial)
            .status()
            .context("running ffmpeg concat")?;
        let _ = std::fs::remove_file(&list);
        for s in &segments {
            let _ = std::fs::remove_file(&s.out);
        }
        if !status.success() {
            bail!("concatenating proxy segments failed");
        }
    }
    std::fs::rename(&partial, &final_path)?;
    progress(1.0);
    Ok(final_path)
}

/// Delete proxies at any other resolution, and pre-v2 proxies (no resolution
/// in the name). Called at startup and when the setting changes.
fn remove_other_resolutions(dir: &Path, res: ProxyResolution) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let tag = format!("-{}-", res.label());
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(".mp4") && !name.contains(&tag) {
            log::info!("removing proxy at another resolution: {name}");
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Delete leftovers of interrupted builds (`*.partial*`).
fn remove_partials(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().contains(".partial") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Proxy dimensions: long side 960/1280/1920 px for 540p/720p/1080p, never
/// larger than the source, even numbers, aspect preserved.
fn proxy_size(w: u32, h: u32, res: ProxyResolution) -> (u32, u32) {
    let even = |x: f64| ((x / 2.0).round() as u32 * 2).max(2);
    let long = res.long_side();
    if w >= h {
        let pw = long.min(w);
        (even(pw as f64), even(pw as f64 * h as f64 / w as f64))
    } else {
        let ph = long.min(h);
        (even(ph as f64 * w as f64 / h as f64), even(ph as f64))
    }
}

/// QP of hardware-encoded proxies.
const PROXY_QP: u32 = 34;

/// The `ffmpeg` command for one proxy segment: decode with `decode`, scale,
/// encode all-intra H.264 with `encode` (software: x264).
fn segment_command(
    src: &Path,
    seg: &Segment,
    decode: Backend,
    w: u32,
    h: u32,
    tags: &void_media::ColorTags,
    encode: Backend,
) -> Command {
    // Low CPU and idle I/O priority: playback always wins.
    let mut cmd = background_command(void_media::tools::ffmpeg());
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"]);
    cmd.args(["-progress", "pipe:1", "-nostats"]);
    let dec = hw::backend(decode);
    cmd.args(hw::cli_devices(decode, encode));
    // VAAPI decodes keep frames on the GPU (scaled there, or downloaded by
    // the filter); other hardware decoders hand them back in system memory.
    let gpu_frames = dec.gpu_scale_filter(w, h, "tv").is_some();
    if decode == Backend::Software {
        // Leave cores for playback.
        cmd.args(["-threads", "8"]);
    } else {
        cmd.args(dec.cli_decode_args(gpu_frames));
    }
    if let Some(s) = seg.start {
        cmd.args(["-ss", &format!("{:.6}", s.as_seconds())]);
    }
    if let Some(l) = seg.len {
        cmd.args(["-t", &format!("{:.6}", l.as_seconds())]);
    }
    cmd.arg("-i").arg(src);
    cmd.args(["-map", "0:v:0", "-an", "-sn", "-dn", "-fps_mode", "passthrough"]);
    let range = if tags.range == "pc" { "pc" } else { "tv" };
    let vf = match (gpu_frames, dec.gpu_scale_filter(w, h, range)) {
        // Decoded, scaled and encoded on the GPU (VAAPI).
        (true, Some(scale)) if decode == encode => scale,
        (true, _) => format!("hwdownload,format=nv12,scale={w}:{h}:flags=area"),
        (false, _) => format!("scale={w}:{h}:flags=area,{}", hw::backend(encode).upload_filter()),
    };
    cmd.args(["-vf", &vf]);
    if let Some(args) = hw::backend(encode).intra_args(PROXY_QP) {
        cmd.args(args);
    } else {
        cmd.args([
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-tune",
            "fastdecode",
            "-crf",
            "24",
            "-g",
            "1",
            "-bf",
            "0",
        ]);
    }
    // Carry the source's colour description so proxies look identical.
    for (flag, value) in [
        ("-color_range", tags.range.as_str()),
        ("-colorspace", tags.matrix.as_str()),
        ("-color_primaries", tags.primaries.as_str()),
        ("-color_trc", tags.transfer.as_str()),
        ("-chroma_sample_location", tags.chroma_location.as_str()),
    ] {
        if value != "unknown" && !value.is_empty() {
            cmd.args([flag, value]);
        }
    }
    cmd.arg(&seg.out);
    cmd
}

#[allow(clippy::too_many_arguments)]
fn spawn_segment(
    src: &Path,
    seg: &Segment,
    decode: Backend,
    w: u32,
    h: u32,
    tags: &void_media::ColorTags,
    encode: Backend,
    done: Arc<Mutex<f64>>,
) -> Result<(Child, std::thread::JoinHandle<()>)> {
    let mut cmd = segment_command(src, seg, decode, w, h, tags, encode);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = spawn_tied(&mut cmd).context("starting ffmpeg (is it installed?)")?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        // A plain spawn: its handle is joined, so a panic here shows there.
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.parse::<i64>().ok()) {
                *done.lock() = us.max(0) as f64 / 1e6;
            }
        }
    });
    let _ = void_media::guard::spawn("proxy-log", "an ffmpeg log reader", move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            log::warn!("ffmpeg: {line}");
        }
    });
    Ok((child, reader))
}

/// Delete every leftover of one build of `final_path`: the partial file, its
/// segments and lists (`<stem>.partial*`). Used after a build panicked, when
/// its own error path never ran.
pub(crate) fn remove_build_leftovers(final_path: &Path) {
    let (Some(dir), Some(stem)) = (final_path.parent(), final_path.file_stem()) else { return };
    let prefix = format!("{}.partial", stem.to_string_lossy());
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    fn tags() -> void_media::ColorTags {
        void_media::ColorTags {
            matrix: "bt709".into(),
            range: "tv".into(),
            transfer: "bt709".into(),
            primaries: "bt709".into(),
            chroma_location: "left".into(),
        }
    }

    /// VAAPI and software segments are the commands the engine ran before
    /// the backend layer, written out from that code; NVIDIA decodes to
    /// system memory and encodes with NVENC.
    /// Linux command lines (`nice`/`ionice`, VAAPI render node), pinned byte for byte.
    #[cfg(target_os = "linux")]
    #[test]
    fn segment_commands_per_backend() {
        let seg =
            Segment { start: Some(Time::from_seconds(1.5)), len: None, decode: Backend::Vaapi, out: "o.mp4".into() };
        let node = hw::render_node();
        let cmd = |d, e| {
            let c = segment_command(Path::new("s.mp4"), &seg, d, 1280, 720, &tags(), e);
            c.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ")
        };
        let head = "-n 15 ionice -c 3 ffmpeg -nostdin -hide_banner -loglevel error -y -progress pipe:1 -nostats";
        let dev = format!("-init_hw_device vaapi=va:{node} -filter_hw_device va");
        let input = "-ss 1.500000 -i s.mp4 -map 0:v:0 -an -sn -dn -fps_mode passthrough";
        let tail = "-color_range tv -colorspace bt709 -color_primaries bt709 -color_trc bt709 -chroma_sample_location left o.mp4";
        let vaapi_enc = "-c:v h264_vaapi -rc_mode CQP -qp 34 -g 1 -bf 0";
        let x264 = "-c:v libx264 -preset veryfast -tune fastdecode -crf 24 -g 1 -bf 0";
        let gpu = "-hwaccel vaapi -hwaccel_device va -hwaccel_output_format vaapi";
        use Backend::*;
        assert_eq!(
            cmd(Vaapi, Vaapi),
            format!(
                "{head} {dev} {gpu} {input} -vf scale_vaapi=w=1280:h=720:format=nv12:out_range=tv {vaapi_enc} {tail}"
            )
        );
        assert_eq!(
            cmd(Software, Vaapi),
            format!(
                "{head} {dev} -threads 8 {input} -vf scale=1280:720:flags=area,format=nv12,hwupload {vaapi_enc} {tail}"
            )
        );
        assert_eq!(
            cmd(Vaapi, Software),
            format!("{head} {dev} {gpu} {input} -vf hwdownload,format=nv12,scale=1280:720:flags=area {x264} {tail}")
        );
        assert_eq!(
            cmd(Software, Software),
            format!("{head} -threads 8 {input} -vf scale=1280:720:flags=area,format=yuv420p {x264} {tail}")
        );
        let nv = cmd(Nvidia, Nvidia);
        assert_eq!(
            nv,
            format!(
                "{head} -hwaccel cuda {input} -vf scale=1280:720:flags=area,format=nv12 \
                 -c:v h264_nvenc -preset p4 -rc constqp -qp 34 -g 1 -bf 0 {tail}"
            )
        );
        assert_eq!(
            cmd(Vaapi, Nvidia),
            format!(
                "{head} {dev} {gpu} {input} -vf hwdownload,format=nv12,scale=1280:720:flags=area \
                 -c:v h264_nvenc -preset p4 -rc constqp -qp 34 -g 1 -bf 0 {tail}"
            )
        );
    }

    #[test]
    fn risk_flags_heavy_hevc_first() {
        let heavy_hevc = playback_risk("hevc", 340_000_000, 120.0);
        let heavy_h264 = playback_risk("h264", 270_000_000, 120.0);
        let light = playback_risk("hevc", 6_000_000, 60.0);
        assert!(heavy_hevc > 1.0, "{heavy_hevc}");
        assert!(heavy_h264 < 1.0, "software fallback handles it: {heavy_h264}");
        assert!(heavy_hevc > heavy_h264 && heavy_h264 > light);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn held_children_pause_while_playing_and_resume_after() {
        // It forks, so no lock test may run beside it (see `fork_guard`).
        let _forks = crate::lock::fork_guard();
        let state = |pid: u32| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            stat.rsplit_once(") ").and_then(|(_, rest)| rest.chars().next())
        };
        let becomes = |pid: u32, want: char| {
            (0..200).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(5));
                state(pid) == Some(want)
            })
        };
        let hold = Hold::default();
        let mut a = Command::new("sleep").arg("5").spawn().unwrap();
        let held_a = hold.track(a.id());
        hold.set(true);
        assert!(becomes(a.id(), 'T'), "a running child pauses when playback starts");
        // A child started during playback is paused at once.
        let mut b = Command::new("sleep").arg("5").spawn().unwrap();
        let held_b = hold.track(b.id());
        assert!(becomes(b.id(), 'T'));
        hold.set(false);
        assert!(becomes(a.id(), 'S') && becomes(b.id(), 'S'), "both resume when it stops");
        hold.set(true);
        assert!(becomes(b.id(), 'T'));
        // Untracking resumes the child (so it can be waited for) and forgets it.
        drop(held_b);
        assert!(becomes(b.id(), 'S'));
        assert_eq!(*hold.pids.lock(), vec![a.id()]);
        drop(held_a);
        for c in [&mut a, &mut b] {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    #[test]
    fn a_turned_videos_proxy_is_upright() {
        let dir = std::env::temp_dir().join(format!("void-proxy-turned-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (base, path) = (dir.join("base.mp4"), dir.join("turned.mp4"));
        let ffmpeg = |args: &[&str], out: &Path| {
            let mut cmd = Command::new("ffmpeg");
            cmd.args(["-nostdin", "-v", "error", "-y"]).args(args).arg(out).status().is_ok_and(|s| s.success())
        };
        if !ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30:d=0.5", "-c:v", "libx264"], &base) {
            eprintln!("SKIPPED: no ffmpeg");
            return;
        }
        assert!(ffmpeg(&["-display_rotation", "90", "-i", base.to_str().unwrap(), "-c", "copy"], &path));
        let v = void_media::probe(&path).unwrap().video_streams().next().unwrap().clone();
        let job = Job {
            res: ProxyResolution::P540,
            source: 1,
            path: path.clone(),
            duration: Time::from_seconds(0.5),
            risk: 0.0,
            codec: v.codec.clone(),
            width: v.width,
            height: v.height,
        };
        let out = build(&job, &dir, &Hold::default(), &|| false, &|_| {}).unwrap();
        let p = void_media::probe(&out).unwrap().video_streams().next().unwrap().clone();
        assert_eq!((p.width, p.height), (540, 960));
        // Upright pixels, not a turn left for the player to do.
        assert!(void_media::orientation_of(&out).is_upright());
        assert_ne!(out, proxy_path(&dir, &base, ProxyResolution::P540).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn proxy_sizes() {
        use ProxyResolution::*;
        assert_eq!(proxy_size(1920, 1080, P540), (960, 540));
        assert_eq!(proxy_size(1920, 1080, P720), (1280, 720));
        assert_eq!(proxy_size(1920, 1080, P1080), (1920, 1080));
        assert_eq!(proxy_size(1080, 1920, P720), (720, 1280));
        assert_eq!(proxy_size(640, 360, P720), (640, 360));
        assert_eq!(proxy_size(2560, 1080, P540), (960, 406));
    }

    #[test]
    fn other_resolutions_are_cleaned_up() {
        let dir = std::env::temp_dir().join(format!("void-proxy-clean-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a-540p-1.mp4", "a-720p-1.mp4", "a-1080p-1.mp4", "old-0123456789abcdef.mp4", "notes.txt"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        remove_other_resolutions(&dir, ProxyResolution::P720);
        let mut left: Vec<String> =
            std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, vec!["a-720p-1.mp4", "notes.txt"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cache_key_changes_with_content() {
        let dir = std::env::temp_dir().join(format!("void-proxy-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("clip.mp4");
        std::fs::write(&f, b"one").unwrap();
        let res = ProxyResolution::P720;
        let a = proxy_path(&dir, &f, res).unwrap();
        assert_eq!(a, proxy_path(&dir, &f, res).unwrap(), "stable");
        assert_ne!(a, proxy_path(&dir, &f, ProxyResolution::P540).unwrap(), "resolution is part of the key");
        assert!(a.file_name().unwrap().to_string_lossy().contains("-720p-"));
        std::fs::write(&f, b"different length").unwrap();
        assert_ne!(a, proxy_path(&dir, &f, res).unwrap(), "size change → new key");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn moved_source_keeps_its_proxy() {
        let dir = std::env::temp_dir().join(format!("void-proxy-move-{}", std::process::id()));
        let cache = dir.join("cache");
        std::fs::create_dir_all(dir.join("new")).unwrap();
        std::fs::create_dir_all(&cache).unwrap();
        let f = dir.join("clip.mp4");
        std::fs::write(&f, b"some video").unwrap();
        let res = ProxyResolution::P720;
        let built = proxy_path(&cache, &f, res).unwrap();
        std::fs::write(&built, b"proxy").unwrap();
        // Moved and renamed: same content, so the proxy is adopted, not rebuilt.
        let moved = dir.join("new").join("renamed clip.mp4");
        std::fs::rename(&f, &moved).unwrap();
        let found = proxy_path(&cache, &moved, res).unwrap();
        assert_ne!(found, built);
        assert_eq!(std::fs::read(&found).unwrap(), b"proxy");
        assert!(!built.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn legacy_cache_names_are_adopted() {
        let dir = std::env::temp_dir().join(format!("void-proxy-legacy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("clip.mp4");
        std::fs::write(&f, b"video").unwrap();
        let res = ProxyResolution::P720;
        let extra: [&[u8]; 2] = [&PROXY_VERSION.to_le_bytes(), &res.short_side().to_le_bytes()];
        let (s, h) = legacy_cache_key(&f, &extra).unwrap();
        let old = dir.join(format!("{s}-720p-{h:016x}.mp4"));
        std::fs::write(&old, b"old proxy").unwrap();
        let p = proxy_path(&dir, &f, res).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"old proxy");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

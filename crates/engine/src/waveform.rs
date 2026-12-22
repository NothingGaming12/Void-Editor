//! Audio waveforms for timeline clips, cached as peak files.
//!
//! Each audio stream of a source gets a peak file in
//! `~/.cache/void-editor/peaks/` holding one byte per 256 sample frames (at
//! 48 kHz: 187.5 values per second, ~0.7 MB per stream per hour): the maximum
//! absolute amplitude of both channels. Loading a cached file takes
//! milliseconds; generating one decodes the stream once in a background,
//! low-priority thread and publishes partial results as it goes, so a long
//! clip's waveform fills in progressively. Playback never waits on any of it.
//!
//! For drawing, [`Peaks`] keeps mip levels (each 4× coarser), so a pixel
//! column always reads a handful of values whatever the zoom.

use crate::proxy::{adopt_cached, cache_key, legacy_cache_key};
use anyhow::{Context, Result, bail};
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use void_core::SourceId;
use void_media::AudioDecoder;

const PEAKS_VERSION: u32 = 1;
const MAGIC: &[u8; 4] = b"VEPK";
/// Sample rate peaks are computed at.
pub const PEAK_RATE: u32 = 48_000;
/// Sample frames per level-0 peak.
pub const BUCKET: u32 = 256;

/// Peak data for one audio stream.
pub struct Peaks {
    /// Level 0 has one value per `BUCKET` frames; level n is 4ⁿ× coarser.
    levels: Vec<Vec<u8>>,
    /// False while generation is still running (partial data).
    pub complete: bool,
}

impl Peaks {
    pub(crate) fn from_level0(level0: Vec<u8>, complete: bool) -> Self {
        let mut levels = vec![level0];
        while levels.last().unwrap().len() > 64 {
            let prev = levels.last().unwrap();
            levels.push(prev.chunks(4).map(|c| *c.iter().max().unwrap()).collect());
        }
        Self { levels, complete }
    }

    /// Seconds covered by the data so far.
    pub fn duration_secs(&self) -> f64 {
        self.levels[0].len() as f64 * BUCKET as f64 / PEAK_RATE as f64
    }

    /// Peak amplitude (0..=1) over source time `[t0, t1)` seconds.
    pub fn peak(&self, t0: f64, t1: f64) -> f32 {
        let bucket_secs = BUCKET as f64 / PEAK_RATE as f64;
        let span = ((t1 - t0) / bucket_secs).max(1.0);
        // Coarsest level whose buckets are still at most the span.
        let level = ((span.log2() / 2.0).floor() as usize).min(self.levels.len() - 1);
        let data = &self.levels[level];
        let scale = bucket_secs * 4f64.powi(level as i32);
        let i0 = (t0 / scale).floor().max(0.0) as usize;
        let i1 = ((t1 / scale).ceil() as usize).max(i0 + 1).min(data.len());
        data.get(i0..i1).and_then(|s| s.iter().max()).map_or(0.0, |&v| v as f32 / 255.0)
    }
}

type Key = (SourceId, usize);

/// Background generation and cache of waveform peaks.
pub struct WaveformCache {
    peaks: Arc<Mutex<HashMap<Key, Arc<Peaks>>>>,
    requests: Sender<(Key, PathBuf)>,
    dir: PathBuf,
    /// Set on drop: the worker abandons its queue (a new project replaced it).
    stop: Arc<std::sync::atomic::AtomicBool>,
    /// Waveforms queued or being made.
    pending: Arc<std::sync::atomic::AtomicUsize>,
}

impl Drop for WaveformCache {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl WaveformCache {
    /// `notify` is called (from the worker) when new peak data is available.
    pub fn new(notify: impl Fn() + Send + 'static) -> Self {
        let dir = cache_dir();
        let peaks: Arc<Mutex<HashMap<Key, Arc<Peaks>>>> = Arc::default();
        let (requests, rx) = crossbeam_channel::unbounded::<(Key, PathBuf)>();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let pending: Arc<std::sync::atomic::AtomicUsize> = Arc::default();
        let (p, d, st, left) = (peaks.clone(), dir.clone(), stop.clone(), pending.clone());
        void_media::guard::spawn("waveforms", "the waveform builder", move || {
            void_media::process::lower_thread_priority();
            let stopped = || st.load(std::sync::atomic::Ordering::Relaxed);
            for (key, path) in rx {
                if stopped() {
                    return;
                }
                // A panic fails this waveform only (audit bug 3).
                let r = void_media::guard::catch("a waveform", || generate(&p, &d, key, &path, &notify, &stopped))
                    .unwrap_or_else(|e| Err(e.into()));
                if let Err(e) = r {
                    log::warn!("waveform for {} stream {}: {e:#}", path.display(), key.1);
                }
                left.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
            }
        })
        .expect("spawn waveform thread");
        Self { peaks, requests, dir, stop, pending }
    }

    /// Whether waveforms are still being made.
    pub fn busy(&self) -> bool {
        self.pending.load(std::sync::atomic::Ordering::Relaxed) > 0
    }

    /// Load (or queue generation of) the peaks for audio stream `stream` of a source.
    pub fn request(&self, source: SourceId, stream: usize, path: &Path) {
        let key = (source, stream);
        if self.peaks.lock().contains_key(&key) {
            return;
        }
        let started = Instant::now();
        if let Ok(file) = peak_path(&self.dir, path, stream)
            && let Ok(level0) = read_peak_file(&file)
        {
            log::info!(
                "waveform {} stream {stream}: loaded from cache in {:.1} ms",
                path.display(),
                started.elapsed().as_secs_f64() * 1000.0
            );
            self.peaks.lock().insert(key, Arc::new(Peaks::from_level0(level0, true)));
            return;
        }
        self.pending.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let _ = self.requests.send((key, path.to_owned()));
    }

    pub fn get(&self, source: SourceId, stream: usize) -> Option<Arc<Peaks>> {
        self.peaks.lock().get(&(source, stream)).cloned()
    }
}

fn peak_path(dir: &Path, source: &Path, stream: usize) -> Result<PathBuf> {
    let extra: [&[u8]; 2] = [&PEAKS_VERSION.to_le_bytes(), &(stream as u32).to_le_bytes()];
    let (stem, hash) = cache_key(source, &extra)?;
    let suffix = format!("-s{stream}-{hash:016x}.peaks");
    let legacy = legacy_cache_key(source, &extra).map(|(s, h)| dir.join(format!("{s}-s{stream}-{h:016x}.peaks")));
    Ok(adopt_cached(dir, &format!("{stem}{suffix}"), &suffix, legacy.ok()))
}

fn read_peak_file(path: &Path) -> Result<Vec<u8>> {
    let data = std::fs::read(path)?;
    if data.len() < 20 || &data[..4] != MAGIC {
        bail!("not a peak file");
    }
    let u32_at = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
    if u32_at(4) != PEAKS_VERSION || u32_at(8) != PEAK_RATE || u32_at(12) != BUCKET {
        bail!("peak file format mismatch");
    }
    let n = u32_at(16) as usize;
    data.get(20..20 + n).map(<[u8]>::to_vec).context("truncated peak file")
}

fn write_peak_file(path: &Path, level0: &[u8]) -> Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    let mut out = Vec::with_capacity(20 + level0.len());
    out.extend_from_slice(MAGIC);
    for v in [PEAKS_VERSION, PEAK_RATE, BUCKET, level0.len() as u32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(level0);
    // A name of its own: the waveform builder and ducking may make the same file.
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("{}-{n}.partial", std::process::id()));
    std::fs::write(&tmp, out)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// Peaks being made right now in this process, so that nobody decodes the same
/// long recording twice at once.
static MAKING: Mutex<Vec<(PathBuf, usize)>> = Mutex::new(Vec::new());

/// Holds a stream's place in [`MAKING`].
struct Making(PathBuf, usize);

impl Making {
    /// `None`: someone else is at it.
    fn claim(path: &Path, stream: usize) -> Option<Self> {
        let mut all = MAKING.lock();
        if all.iter().any(|(p, s)| p == path && *s == stream) {
            return None;
        }
        all.push((path.into(), stream));
        Some(Self(path.into(), stream))
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        MAKING.lock().retain(|(p, s)| *p != self.0 || *s != self.1);
    }
}

fn cache_dir() -> PathBuf {
    void_media::paths::cache().unwrap_or_else(|| std::env::temp_dir().join("void-editor")).join("peaks")
}

/// The peaks of a stream: cached, or made now (and cached). `None` when
/// `stopped` said so first.
pub(crate) fn load_or_generate(path: &Path, stream: usize, stopped: &dyn Fn() -> bool) -> Result<Option<Peaks>> {
    load_or_generate_in(&cache_dir(), path, stream, &mut |_| {}, stopped)
}

/// [`load_or_generate`] with the cache in `dir`; `partial` gets what there is
/// so far every 250 ms.
fn load_or_generate_in(
    dir: &Path,
    path: &Path,
    stream: usize,
    partial: &mut dyn FnMut(Peaks),
    stopped: &dyn Fn() -> bool,
) -> Result<Option<Peaks>> {
    let file = peak_path(dir, path, stream);
    let _making = loop {
        if stopped() {
            return Ok(None);
        }
        let claim = Making::claim(path, stream);
        if let Some(level0) = file.as_ref().ok().and_then(|f| read_peak_file(f).ok()) {
            return Ok(Some(Peaks::from_level0(level0, true)));
        }
        match claim {
            Some(c) => break c,
            None => std::thread::sleep(std::time::Duration::from_millis(30)),
        }
    };
    let started = Instant::now();
    let mut dec = AudioDecoder::open(path, Some(stream), PEAK_RATE, 2)?;
    let mut level0: Vec<u8> = Vec::new();
    let (mut acc, mut n) = (0f32, 0u32);
    let mut last_publish = Instant::now();
    while let Some(chunk) = dec.next_chunk()? {
        if stopped() {
            return Ok(None);
        }
        for [l, r] in chunk.samples.as_chunks::<2>().0 {
            acc = acc.max(l.abs()).max(r.abs());
            n += 1;
            if n == BUCKET {
                level0.push((acc.min(1.0) * 255.0).round() as u8);
                (acc, n) = (0.0, 0);
            }
        }
        // Publish partial results so long clips fill in progressively.
        if last_publish.elapsed().as_millis() >= 250 {
            partial(Peaks::from_level0(level0.clone(), false));
            last_publish = Instant::now();
        }
    }
    if n > 0 {
        level0.push((acc.min(1.0) * 255.0).round() as u8);
    }
    log::info!(
        "waveform {} stream {stream}: generated {:.0} s of audio in {:.2} s",
        path.display(),
        level0.len() as f64 * BUCKET as f64 / PEAK_RATE as f64,
        started.elapsed().as_secs_f64()
    );
    if let Ok(file) = file
        && let Err(e) = write_peak_file(&file, &level0)
    {
        log::warn!("writing peak file: {e:#}");
    }
    Ok(Some(Peaks::from_level0(level0, true)))
}

fn generate(
    peaks: &Mutex<HashMap<Key, Arc<Peaks>>>,
    dir: &Path,
    key: Key,
    path: &Path,
    notify: &dyn Fn(),
    stopped: &dyn Fn() -> bool,
) -> Result<()> {
    let mut publish = |p| {
        peaks.lock().insert(key, Arc::new(p));
        notify();
    };
    if let Some(p) = load_or_generate_in(dir, path, key.1, &mut publish, stopped)? {
        publish(p);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mip_levels_and_ranges() {
        // 1024 buckets: a loud spot at bucket 500, silence elsewhere.
        let mut l0 = vec![10u8; 1024];
        l0[500] = 255;
        let p = Peaks::from_level0(l0, true);
        assert!(p.levels.len() >= 3);
        let b = BUCKET as f64 / PEAK_RATE as f64;
        assert_eq!(p.peak(500.0 * b, 501.0 * b), 1.0, "fine range hits the peak");
        assert!(p.peak(0.0, 100.0 * b) < 0.05, "quiet range");
        assert_eq!(p.peak(0.0, 1024.0 * b), 1.0, "whole range through a coarse level");
    }

    #[test]
    fn peak_file_round_trip() {
        let dir = std::env::temp_dir().join(format!("void-peaks-test-{}", std::process::id()));
        let f = dir.join("x.peaks");
        let data: Vec<u8> = (0..=255).collect();
        write_peak_file(&f, &data).unwrap();
        assert_eq!(read_peak_file(&f).unwrap(), data);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

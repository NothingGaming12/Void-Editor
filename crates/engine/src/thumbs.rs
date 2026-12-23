//! Background filmstrip thumbnails for timeline clips.
//!
//! Thumbnails are taken at keyframes (cheap: one seek + one decode each) in a
//! coarse-to-fine order, so a clip's filmstrip fills in quickly and sharpens.

use crossbeam_channel::{Receiver, Sender};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use void_core::time::TICKS_PER_SECOND;
use void_core::{SourceId, Time};
use void_media::{HwAccel, VideoDecoder};

pub const THUMB_WIDTH: u32 = 128;
pub const THUMB_HEIGHT: u32 = 72;
/// At most this many thumbnails per source.
const MAX_PER_SOURCE: i64 = 1000;

pub struct Thumbnail {
    pub source: SourceId,
    /// Source time of the frame.
    pub time: Time,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub struct ThumbnailWorker {
    requests: Sender<(SourceId, PathBuf, Time, bool)>,
    results: Receiver<Thumbnail>,
    /// Sources queued or being worked on.
    pending: Arc<AtomicUsize>,
}

impl ThumbnailWorker {
    pub fn new(notify: impl Fn() + Send + 'static) -> Self {
        let (requests, rx) = crossbeam_channel::unbounded::<(SourceId, PathBuf, Time, bool)>();
        let (tx, results) = crossbeam_channel::unbounded();
        let pending = Arc::new(AtomicUsize::new(0));
        let left = pending.clone();
        void_media::guard::spawn("thumbnails", "the thumbnail builder", move || {
            for (id, path, duration, image) in rx {
                // A panic fails this source's thumbnails only (audit bug 3).
                let r = void_media::guard::catch("thumbnails", || generate(id, &path, duration, image, &tx, &notify))
                    .unwrap_or_else(|e| Err(e.into()));
                if let Err(e) = r {
                    log::warn!("thumbnails for {}: {e:#}", path.display());
                }
                left.fetch_sub(1, Ordering::Relaxed);
            }
        })
        .expect("spawn thumbnail thread");
        Self { requests, results, pending }
    }

    /// Whether thumbnails are still being made.
    pub fn busy(&self) -> bool {
        self.pending.load(Ordering::Relaxed) > 0
    }

    /// Queue a source; results stream back via [`Self::poll`]. `image`
    /// sources (stills, GIFs) get one thumbnail of their first frame.
    pub fn request(&self, source: SourceId, path: PathBuf, duration: Time, image: bool) {
        self.pending.fetch_add(1, Ordering::Relaxed);
        let _ = self.requests.send((source, path, duration, image));
    }

    /// Thumbnails finished since the last call.
    pub fn poll(&self) -> impl Iterator<Item = Thumbnail> + '_ {
        self.results.try_iter()
    }
}

fn generate(
    id: SourceId,
    path: &Path,
    duration: Time,
    image: bool,
    tx: &Sender<Thumbnail>,
    notify: &dyn Fn(),
) -> anyhow::Result<()> {
    // Software decode: thumbnails are keyframes only (cheap on the CPU), and the
    // hardware decoder stays free for playback. With very high bitrate sources
    // the two otherwise compete for the GPU's fixed decode throughput.
    let mut dec = VideoDecoder::open_with_threads(path, HwAccel::Software, 2)?;
    if image {
        if dec.next_frame()?.is_some() {
            let rgba = dec.thumbnail(THUMB_WIDTH, THUMB_HEIGHT)?;
            let _ = tx.send(Thumbnail { source: id, time: Time::ZERO, width: THUMB_WIDTH, height: THUMB_HEIGHT, rgba });
            notify();
        }
        return Ok(());
    }
    let min_step = Time((duration.0 / MAX_PER_SOURCE).max(TICKS_PER_SECOND));
    let mut done: BTreeSet<i64> = BTreeSet::new();
    // Coarse to fine: 8, 32, 128, ... slots, down to `min_step`.
    let mut slots = 8i64;
    loop {
        let step = Time(duration.0 / slots).max(min_step);
        let mut t = Time(step.0 / 2);
        while t < duration {
            dec.seek_keyframe(t)?;
            if let Some(f) = dec.next_frame()?
                && done.insert(f.time.0)
            {
                let rgba = dec.thumbnail(THUMB_WIDTH, THUMB_HEIGHT)?;
                if tx
                    .send(Thumbnail { source: id, time: f.time, width: THUMB_WIDTH, height: THUMB_HEIGHT, rgba })
                    .is_err()
                {
                    return Ok(());
                }
                notify();
            }
            t += step;
        }
        if step <= min_step {
            return Ok(());
        }
        slots *= 4;
    }
}

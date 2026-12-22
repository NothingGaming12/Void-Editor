//! Text clips as layers: rasterize (`void-text`) into frames the compositor
//! draws like any other layer.
//!
//! The preview rasterizes on a background thread ([`TextPictures`]), ahead
//! of the playhead, so a caption appearing mid-playback costs nothing and
//! typing in the properties panel never blocks the UI (the previous picture
//! stays up until the new one is ready). The export rasterizes synchronously
//! ([`PictureCache`]) at its own output scale. Both use [`render_picture`],
//! so they draw identical pixels.

use crossbeam_channel::{Receiver, Sender};
use lru::LruCache;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use void_core::{Clip, ClipId, TextClip};
use void_media::VideoFrame;

/// Pictures kept (about 0.1–2 MB each). Sized for a typewriter or a word
/// highlight, which use one picture per letter or word.
const CACHE_PICTURES: usize = 192;

/// First compositor slot used by text layers (above any track id), so a
/// track's text and footage keep separate GPU textures.
pub(crate) const TEXT_SLOT_BASE: u64 = 1 << 32;

/// Move text layers that would be drawn on top of each other apart
/// ([`void_core::unstack`]): `items` are the frame's layers bottom first;
/// `text_box` says which are text (and where), `set_y` moves one. Preview and
/// export both call this, so they place the pictures identically.
pub(crate) fn unstack_layers<T>(
    items: &mut [T],
    canvas: [u32; 2],
    text_box: impl Fn(&T) -> Option<void_core::TextBox>,
    set_y: impl Fn(&mut T, f32),
) {
    let found: Vec<(usize, void_core::TextBox)> =
        items.iter().enumerate().filter_map(|(i, l)| Some((i, text_box(l)?))).collect();
    if found.len() < 2 {
        return;
    }
    let mut boxes: Vec<void_core::TextBox> = found.iter().map(|(_, b)| *b).collect();
    void_core::unstack(&mut boxes, canvas);
    for ((i, before), after) in found.iter().zip(&boxes) {
        if after.transform.y != before.transform.y {
            set_y(&mut items[*i], after.transform.y);
        }
    }
}

/// Whether a clip is a generated caption.
pub(crate) fn is_caption(clip: &Clip) -> bool {
    clip.text.as_ref().is_some_and(|t| t.caption_set != 0)
}

/// A rasterized text clip, ready for the compositor.
pub struct TextPicture {
    /// Premultiplied RGBA at `scale` output pixels per canvas pixel.
    pub frame: Arc<VideoFrame>,
    /// What it occupies in the project frame, canvas pixels.
    pub size: [f32; 2],
}

/// Identity of a picture: its content and style, the canvas and the scale.
type Key = (u64, [u32; 2], u32);

fn key(clip: &TextClip, canvas: [u32; 2], scale: f32) -> Key {
    (clip.picture_key(), canvas, scale.to_bits())
}

/// Rasterize a text clip (`None` for blank text). `scale` is picture pixels
/// per canvas pixel: the output scale times [`void_core::text_detail`] for a
/// scaled-up clip. A picture too large to draw at that detail is drawn
/// coarser (halving) rather than not at all.
pub fn render_picture(clip: &TextClip, canvas: [u32; 2], scale: f32) -> Option<Arc<TextPicture>> {
    if clip.text.trim().is_empty() {
        return None;
    }
    let mut at = scale;
    let r = loop {
        match void_text::rasterize(clip, canvas, at) {
            Some(r) => break r,
            // Too large a bitmap (or nothing laid out): try coarser, down to a
            // tenth of a canvas pixel per picture pixel.
            None if at > 0.1 => at /= 2.0,
            None => return None,
        }
    };
    Some(Arc::new(TextPicture {
        frame: Arc::new(VideoFrame::from_premultiplied_rgba(r.width, r.height, r.rgba)),
        size: r.size,
    }))
}

/// Synchronous cache for the export: one picture per distinct text, drawn
/// once however many frames show it.
pub struct PictureCache {
    pictures: LruCache<Key, Option<Arc<TextPicture>>>,
}

impl Default for PictureCache {
    fn default() -> Self {
        Self { pictures: LruCache::new(NonZeroUsize::new(CACHE_PICTURES).unwrap()) }
    }
}

impl PictureCache {
    pub fn get(&mut self, clip: &TextClip, canvas: [u32; 2], scale: f32) -> Option<Arc<TextPicture>> {
        self.pictures.get_or_insert(key(clip, canvas, scale), || render_picture(clip, canvas, scale)).clone()
    }
}

struct Job {
    key: Key,
    clip: TextClip,
    canvas: [u32; 2],
    detail: f32,
}

/// What [`TextPictures::request_variants`] has drawn ahead for a clip: its
/// word count, In and Out.
type VariantTag = (usize, void_core::AnimKind, void_core::AnimKind);

struct Shared {
    pictures: Mutex<LruCache<Key, Option<Arc<TextPicture>>>>,
    pending: Mutex<HashSet<Key>>,
    /// The last picture shown for each clip, for use while a new one is drawn.
    last: Mutex<HashMap<ClipId, Arc<TextPicture>>>,
    /// Set when a background picture finished: the preview must redraw.
    arrived: AtomicBool,
    /// Clips whose animation and highlight variants were already requested.
    variants_requested: Mutex<HashSet<(ClipId, u64, VariantTag)>>,
}

/// Preview-side text pictures, drawn on a background thread.
pub struct TextPictures {
    shared: Arc<Shared>,
    jobs: Sender<Job>,
}

impl TextPictures {
    /// `notify` is called from the worker whenever a picture finishes.
    pub fn new(notify: impl Fn() + Send + 'static) -> Self {
        let shared = Arc::new(Shared {
            pictures: Mutex::new(LruCache::new(NonZeroUsize::new(CACHE_PICTURES).unwrap())),
            pending: Mutex::default(),
            last: Mutex::default(),
            arrived: AtomicBool::new(false),
            variants_requested: Mutex::default(),
        });
        let (jobs, rx) = crossbeam_channel::unbounded();
        let s = shared.clone();
        let _ = void_media::guard::spawn("text-raster", "the text renderer", move || worker(s, rx, notify));
        Self { shared, jobs }
    }

    /// Make sure the picture for `clip` is drawn or being drawn, `detail`
    /// times finer than the canvas ([`void_core::text_detail`] of the clip's scale).
    pub fn request(&self, clip: &TextClip, canvas: [u32; 2], detail: f32) {
        let k = key(clip, canvas, detail);
        if self.shared.pictures.lock().contains(&k) {
            return;
        }
        if self.shared.pending.lock().insert(k) {
            let _ = self.jobs.send(Job { key: k, clip: clip.clone(), canvas, detail });
        }
    }

    /// Draw every picture an animated or word-highlighted clip can ask for
    /// (one per letter, word or blur level), once per clip and look, so the
    /// frame that needs one finds it ready.
    pub fn request_variants(&self, id: ClipId, clip: &TextClip, canvas: [u32; 2], detail: f32) {
        if !clip.has_variants() {
            return;
        }
        let tag = (
            id,
            clip.picture_key() ^ detail.to_bits() as u64,
            (clip.words.len(), clip.anim_in.kind, clip.anim_out.kind),
        );
        {
            let mut seen = self.shared.variants_requested.lock();
            if seen.len() > 512 {
                seen.clear();
            }
            if !seen.insert(tag) {
                return;
            }
        }
        for v in clip.variants() {
            self.request(&v, canvas, detail);
        }
    }

    /// The picture of `clip` (a text clip with id `id`) if it's ready;
    /// otherwise the one last shown for it (the style is being edited), and
    /// the new one is requested. `None` = nothing to show (blank, or never drawn yet).
    pub fn get(&self, id: ClipId, clip: &TextClip, canvas: [u32; 2], detail: f32) -> Option<Arc<TextPicture>> {
        let k = key(clip, canvas, detail);
        let hit = self.shared.pictures.lock().get(&k).cloned();
        match hit {
            Some(Some(p)) => {
                let mut last = self.shared.last.lock();
                if last.len() > 256 {
                    last.clear();
                }
                last.insert(id, p.clone());
                Some(p)
            }
            Some(None) => {
                self.shared.last.lock().remove(&id);
                None
            }
            None => {
                self.request(clip, canvas, detail);
                self.shared.last.lock().get(&id).cloned()
            }
        }
    }

    /// The size (canvas pixels) of the picture last shown for a clip.
    pub fn size_of(&self, id: ClipId) -> Option<[f32; 2]> {
        self.shared.last.lock().get(&id).map(|p| p.size)
    }

    /// Whether a picture finished since the last call.
    pub fn take_arrived(&self) -> bool {
        self.shared.arrived.swap(false, Ordering::AcqRel)
    }
}

fn worker(shared: Arc<Shared>, jobs: Receiver<Job>, notify: impl Fn()) {
    while let Ok(job) = jobs.recv() {
        let started = std::time::Instant::now();
        // A panic leaves the key pending, so this one text isn't retried
        // every frame; the others keep drawing (audit bug 3).
        let Ok(picture) =
            void_media::guard::catch("a text picture", || render_picture(&job.clip, job.canvas, job.detail))
        else {
            continue;
        };
        log::debug!("text picture drawn in {:?}", started.elapsed());
        shared.pictures.lock().put(job.key, picture);
        shared.pending.lock().remove(&job.key);
        shared.arrived.store(true, Ordering::Release);
        notify();
    }
}

/// The text of a clip, if it is a text clip.
pub fn text_of(clip: &Clip) -> Option<&TextClip> {
    clip.text.as_ref().filter(|_| clip.is_text())
}

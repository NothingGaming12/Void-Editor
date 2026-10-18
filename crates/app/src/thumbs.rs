//! Thumbnail textures for the timeline filmstrip.

use egui::{ColorImage, TextureHandle, TextureId, TextureOptions};
use std::collections::{BTreeMap, HashMap};
use void_core::{SourceId, Time};
use void_engine::ThumbnailWorker;

#[derive(Default)]
pub struct ThumbCache {
    by_source: HashMap<SourceId, BTreeMap<i64, TextureHandle>>,
}

impl ThumbCache {
    /// Upload thumbnails the worker has finished, at most a few per UI frame so
    /// a burst never causes a hitch. Returns true if any arrived.
    pub fn ingest(&mut self, ctx: &egui::Context, worker: &ThumbnailWorker) -> bool {
        const PER_FRAME: usize = 8;
        let mut any = false;
        for t in worker.poll().take(PER_FRAME) {
            let img = ColorImage::from_rgba_unmultiplied([t.width as usize, t.height as usize], &t.rgba);
            let tex = ctx.load_texture(format!("thumb-{}-{}", t.source, t.time.0), img, TextureOptions::LINEAR);
            self.by_source.entry(t.source).or_default().insert(t.time.0, tex);
            any = true;
        }
        if any {
            ctx.request_repaint(); // more may be waiting
        }
        any
    }

    /// Thumbnail closest to `time` (preferring the one at or before it).
    pub fn nearest(&self, source: SourceId, time: Time) -> Option<TextureId> {
        let map = self.by_source.get(&source)?;
        let before = map.range(..=time.0).next_back();
        let after = map.range(time.0..).next();
        let pick = match (before, after) {
            (Some(b), Some(a)) => {
                if time.0 - b.0 <= a.0 - time.0 {
                    b
                } else {
                    a
                }
            }
            (Some(b), None) => b,
            (None, Some(a)) => a,
            (None, None) => return None,
        };
        Some(pick.1.id())
    }

    pub fn count(&self, source: SourceId) -> usize {
        self.by_source.get(&source).map_or(0, |m| m.len())
    }
}

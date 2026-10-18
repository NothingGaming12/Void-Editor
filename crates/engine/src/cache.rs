//! Decoded-frame cache: recently shown source frames, so scrubbing back over
//! them is instant. Keyed by source frame index, bounded by bytes.

use lru::LruCache;
use std::collections::BTreeSet;
use std::sync::Arc;
use void_core::SourceId;
use void_media::VideoFrame;

pub(crate) type FrameKey = (SourceId, i64);

pub(crate) struct FrameCache {
    lru: LruCache<FrameKey, Arc<VideoFrame>>,
    /// Same keys, ordered, for nearest-frame lookups.
    keys: BTreeSet<FrameKey>,
    bytes: usize,
    budget: usize,
}

impl FrameCache {
    pub fn new(budget: usize) -> Self {
        Self { lru: LruCache::unbounded(), keys: BTreeSet::new(), bytes: 0, budget }
    }

    pub fn get(&mut self, key: FrameKey) -> Option<Arc<VideoFrame>> {
        self.lru.get(&key).cloned()
    }

    pub fn put(&mut self, key: FrameKey, frame: Arc<VideoFrame>) {
        self.bytes += frame.byte_size();
        self.keys.insert(key);
        if let Some(old) = self.lru.put(key, frame) {
            self.bytes -= old.byte_size();
        }
        while self.bytes > self.budget {
            match self.lru.pop_lru() {
                Some((k, f)) => {
                    self.bytes -= f.byte_size();
                    self.keys.remove(&k);
                }
                None => break,
            }
        }
    }

    /// Closest cached frame of `key.0` within `max_distance` frames of `key.1`.
    pub fn nearest(&mut self, key: FrameKey, max_distance: i64) -> Option<(i64, Arc<VideoFrame>)> {
        let (source, frame) = key;
        let before = self.keys.range((source, frame - max_distance)..=(source, frame)).next_back().copied();
        let after = self.keys.range((source, frame)..=(source, frame + max_distance)).next().copied();
        let best = match (before, after) {
            (Some(b), Some(a)) => {
                if frame - b.1 <= a.1 - frame {
                    b
                } else {
                    a
                }
            }
            (b, a) => b.or(a)?,
        };
        self.get(best).map(|f| (best.1, f))
    }

    pub fn len(&self) -> usize {
        self.lru.len()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

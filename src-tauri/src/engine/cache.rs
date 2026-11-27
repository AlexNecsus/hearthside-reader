//! In-memory LRU cache of PNG-encoded page renders.
//!
//! Keys are (page index, zoom bucket); buckets quantize zoom to 5% steps
//! (docs/research.md §4) so zooming doesn't thrash the cache. The byte cap
//! counts encoded PNGs, which are roughly 10x smaller than raw RGBA, so the
//! 256 MB budget from the research plan covers several hundred pages.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

pub type CacheKey = (u16, u16); // (page index, zoom bucket)

/// Quantizes a render scale to 5% steps for stable cache keys.
pub fn bucket_for_scale(scale: f32) -> u16 {
    ((scale * 20.0).round() as i32).clamp(1, i32::from(u16::MAX)) as u16
}

pub fn bucket_scale(bucket: u16) -> f32 {
    bucket as f32 / 20.0
}

pub struct RenderCache {
    map: HashMap<CacheKey, (Arc<Vec<u8>>, usize)>,
    lru: VecDeque<CacheKey>,
    bytes: usize,
    cap: usize,
}

impl RenderCache {
    pub fn new(cap: usize) -> Self {
        RenderCache {
            map: HashMap::new(),
            lru: VecDeque::new(),
            bytes: 0,
            cap,
        }
    }

    pub fn get(&mut self, key: &CacheKey) -> Option<Arc<Vec<u8>>> {
        let png = self.map.get(key)?.0.clone();
        // Touch: move to the back as most-recently-used.
        if let Some(pos) = self.lru.iter().position(|k| k == key) {
            self.lru.remove(pos);
            self.lru.push_back(*key);
        }
        Some(png)
    }

    pub fn insert(&mut self, key: CacheKey, png: Vec<u8>) {
        if self.map.contains_key(&key) {
            return; // render/prefetch race: keep the first copy
        }
        let size = png.len();
        if size > self.cap {
            return; // a single page bigger than the cap would evict everything
        }
        self.map.insert(key, (Arc::new(png), size));
        self.lru.push_back(key);
        self.bytes += size;
        while self.bytes > self.cap {
            match self.lru.pop_front() {
                Some(oldest) => {
                    if let Some((_, s)) = self.map.remove(&oldest) {
                        self.bytes -= s;
                    }
                }
                None => break,
            }
        }
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.lru.clear();
        self.bytes = 0;
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buckets_quantize_to_five_percent_steps() {
        assert_eq!(bucket_for_scale(1.0), 20);
        assert_eq!(bucket_for_scale(1.024), 20);
        assert_eq!(bucket_for_scale(1.03), 21);
        assert_eq!(bucket_for_scale(0.25), 5);
        assert_eq!(bucket_for_scale(4.0), 80);
        assert_eq!(bucket_for_scale(0.0), 1); // clamped, never zero
        assert_eq!(bucket_scale(20), 1.0);
    }

    #[test]
    fn evicts_least_recently_used_over_cap() {
        let mut cache = RenderCache::new(300);
        cache.insert((0, 20), vec![0u8; 150]);
        cache.insert((1, 20), vec![0u8; 150]);
        cache.get(&(0, 20)); // touch page 0 so page 1 becomes LRU
        cache.insert((2, 20), vec![0u8; 150]); // forces eviction of page 1
        assert!(cache.get(&(0, 20)).is_some());
        assert!(cache.get(&(1, 20)).is_none());
        assert!(cache.get(&(2, 20)).is_some());
        assert!(cache.len() == 2);
    }

    #[test]
    fn oversized_page_is_not_cached() {
        let mut cache = RenderCache::new(100);
        cache.insert((0, 20), vec![0u8; 200]);
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn clear_empties_everything() {
        let mut cache = RenderCache::new(1000);
        cache.insert((0, 20), vec![0u8; 10]);
        cache.clear();
        assert_eq!(cache.len(), 0);
        assert!(cache.get(&(0, 20)).is_none());
    }
}

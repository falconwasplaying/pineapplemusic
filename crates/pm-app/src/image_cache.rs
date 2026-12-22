//! Bounded LRU wrapper around GPUI's [`RetainAllImageCache`] to cap decoded cover textures
//! in RAM/VRAM without sacrificing cache hits on currently visible or recently scrolled shelves.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    App, AppContext, Entity, ImageCache, ImageCacheError, RenderImage, Resource,
    RetainAllImageCache, Window, hash,
};

/// Default ceiling on simultaneously retained decoded images (covers ~2–3 full views without churn).
pub const DEFAULT_IMAGE_CACHE_CAPACITY: usize = 96;

/// Pure LRU index tracking access epochs so eviction behavior can be unit tested without a window.
#[derive(Debug)]
struct LruIndex {
    capacity: usize,
    tick: u64,
    entries: HashMap<u64, (Resource, u64)>,
}

impl LruIndex {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            tick: 0,
            entries: HashMap::with_capacity(capacity.max(1).min(256)),
        }
    }

    fn touch(&mut self, key: u64, resource: &Resource) -> Vec<Resource> {
        self.tick = self.tick.wrapping_add(1);
        let now = self.tick;
        if let Some((_, stamp)) = self.entries.get_mut(&key) {
            *stamp = now;
            return Vec::new();
        }
        self.entries.insert(key, (resource.clone(), now));

        let mut evicted = Vec::new();
        while self.entries.len() > self.capacity {
            if let Some((&oldest_key, _)) = self.entries.iter().min_by_key(|(_, (_, stamp))| *stamp) {
                if let Some((old_resource, _)) = self.entries.remove(&oldest_key) {
                    evicted.push(old_resource);
                }
            } else {
                break;
            }
        }
        evicted
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn contains(&self, key: u64) -> bool {
        self.entries.contains_key(&key)
    }
}

/// Bounded LRU image cache that releases evicted GPU/bitmap textures via GPUI's `remove`.
pub struct BoundedImageCache {
    inner: Entity<RetainAllImageCache>,
    index: LruIndex,
}

impl BoundedImageCache {
    pub fn new(capacity: usize, cx: &mut App) -> Entity<Self> {
        let inner = RetainAllImageCache::new(cx);
        cx.new(|_| Self {
            inner,
            index: LruIndex::new(capacity),
        })
    }
}

impl ImageCache for BoundedImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let key = hash(resource);
        let evicted = self.index.touch(key, resource);
        let inner = self.inner.clone();
        inner.update(cx, |cache, cx| {
            for old in evicted {
                cache.remove(&old, window, cx);
            }
            cache.load(resource, window, cx)
        })
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Resource, hash};

    use super::LruIndex;

    #[test]
    fn lru_index_evicts_least_recently_used_entry() {
        let mut lru = LruIndex::new(2);
        let a = Resource::Uri("https://example.com/a.jpg".into());
        let b = Resource::Uri("https://example.com/b.jpg".into());
        let c = Resource::Uri("https://example.com/c.jpg".into());

        assert!(lru.touch(hash(&a), &a).is_empty());
        assert!(lru.touch(hash(&b), &b).is_empty());
        // Refresh `a` so `b` becomes least recently used.
        assert!(lru.touch(hash(&a), &a).is_empty());

        let evicted = lru.touch(hash(&c), &c);
        assert_eq!(evicted.len(), 1);
        assert_eq!(hash(&evicted[0]), hash(&b));
        assert_eq!(lru.len(), 2);
        assert!(lru.contains(hash(&a)));
        assert!(!lru.contains(hash(&b)));
        assert!(lru.contains(hash(&c)));
    }
}

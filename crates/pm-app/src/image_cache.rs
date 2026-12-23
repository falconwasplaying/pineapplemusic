//! Bounded LRU wrapper around GPUI's [`RetainAllImageCache`] to cap decoded cover textures
//! in RAM/VRAM without sacrificing cache hits on currently visible or recently scrolled shelves.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    App, AppContext, Entity, ImageCache, ImageCacheError, RenderImage, Resource,
    RetainAllImageCache, Window, hash,
};

/// Default ceiling on simultaneously retained decoded images (covers a full screen + scroll buffer).
pub const DEFAULT_IMAGE_CACHE_CAPACITY: usize = 64;

/// Rewrites Google CDN (`googleusercontent.com` / `ggpht.com`) image URLs to match the rendered
/// widget dimensions so GPUI never downloads or decodes multi-megabyte covers for 44–152 px slots.
pub fn optimize_artwork_url(url: &str, target_px: u32) -> String {
    let is_google_cdn = url.contains("googleusercontent.com/") || url.contains("ggpht.com/");
    if !is_google_cdn {
        return url.to_owned();
    }
    let bucket = match target_px {
        0..=48 => 96,
        49..=72 => 144,
        73..=160 => 226,
        _ => 544,
    };
    let Some(eq_idx) = url.rfind('=') else {
        return url.to_owned();
    };
    let suffix = &url[eq_idx + 1..];
    if suffix.contains('/') || suffix.is_empty() {
        return url.to_owned();
    }
    let is_wh = suffix.starts_with('w') && suffix.contains("-h");
    let is_s = suffix.starts_with('s')
        && suffix
            .chars()
            .nth(1)
            .is_some_and(|c| c.is_ascii_digit());
    if !is_wh && !is_s {
        return url.to_owned();
    }
    if is_wh {
        let mut parts = suffix[1..].split('-');
        let orig_w = parts.next().and_then(|s| s.parse::<u32>().ok());
        let orig_h = parts
            .next()
            .and_then(|s| s.strip_prefix('h'))
            .and_then(|s| s.parse::<u32>().ok());
        if let (Some(w), Some(h)) = (orig_w, orig_h)
            && w > 0
            && h > 0
            && w != h
        {
            let (nw, nh) = if w > h {
                (bucket, ((u64::from(bucket) * u64::from(h)) / u64::from(w)).max(1) as u32)
            } else {
                (((u64::from(bucket) * u64::from(w)) / u64::from(h)).max(1) as u32, bucket)
            };
            return format!("{}=w{nw}-h{nh}-l90-rj", &url[..eq_idx]);
        }
    }
    format!("{}=w{bucket}-h{bucket}-l90-rj", &url[..eq_idx])
}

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

    use super::{LruIndex, optimize_artwork_url};

    #[test]
    fn optimizes_google_cdn_artwork_dimensions_by_target_size() {
        let row = optimize_artwork_url(
            "https://lh3.googleusercontent.com/abc=w544-h544-l90-rj",
            44,
        );
        assert_eq!(row, "https://lh3.googleusercontent.com/abc=w96-h96-l90-rj");

        let card = optimize_artwork_url(
            "https://lh3.googleusercontent.com/abc=w1200-h1200-p-l90-rj",
            152,
        );
        assert_eq!(card, "https://lh3.googleusercontent.com/abc=w226-h226-l90-rj");

        let square = optimize_artwork_url("https://yt3.googleusercontent.com/xyz=s900-c", 40);
        assert_eq!(square, "https://yt3.googleusercontent.com/xyz=w96-h96-l90-rj");

        let hero = optimize_artwork_url(
            "https://lh3.googleusercontent.com/hero=w1440-h810-l90-rj",
            320,
        );
        assert_eq!(hero, "https://lh3.googleusercontent.com/hero=w544-h306-l90-rj");

        let non_google = "https://i.ytimg.com/vi/xm4xk-GE6rY/hqdefault.jpg?sqp=abc=123";
        assert_eq!(optimize_artwork_url(non_google, 44), non_google);
    }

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

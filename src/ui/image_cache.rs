use gpui::{
    App, AppContext, Entity, ImageCache, ImageCacheError, ImageCacheItem, RenderImage, Resource,
    Window, hash,
};
use std::collections::HashMap;
use std::sync::Arc;

/// Bounded LRU `ImageCache` for GPUI.
///
/// Keeps at most `capacity` decoded RGBA textures in RAM/GPU memory at any time.
/// When scrolling through very large playlists (500–5,000+ videos), least-recently-used
/// thumbnails are evicted immediately via `cx.drop_image()`, keeping RAM flat.
pub struct LruImageCache {
    capacity: usize,
    tick: u64,
    entries: HashMap<u64, (u64, ImageCacheItem)>,
}

impl LruImageCache {
    pub fn new(capacity: usize, cx: &mut App) -> Entity<Self> {
        let cap = capacity.max(8);
        let entity = cx.new(|_cx| Self {
            capacity: cap,
            tick: 0,
            entries: HashMap::with_capacity(cap),
        });
        cx.observe_release(&entity, |cache, cx| {
            cache.clear(cx);
        })
        .detach();
        entity
    }

    /// Drops every cached texture from GPU memory and resets the logical LRU clock.
    pub fn clear(&mut self, cx: &mut App) {
        for (_, (_, item)) in self.entries.drain() {
            if let Some(Ok(image)) = item.get() {
                cx.drop_image(image, None);
            }
        }
        self.tick = 0;
    }

    /// Evicts the single least-recently-used texture to keep GPU/RAM usage within `self.capacity`.
    fn evict_oldest(&mut self, window: &mut Window, cx: &mut App) {
        let oldest_key = self
            .entries
            .iter()
            .min_by_key(|(_, (last_used, _))| *last_used)
            .map(|(&k, _)| k);

        if let Some(key) = oldest_key
            && let Some((_, item)) = self.entries.remove(&key)
            && let Some(Ok(image)) = item.get()
        {
            cx.drop_image(image, Some(window));
        }
    }
}

impl ImageCache for LruImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let key = hash(resource);
        self.tick = self.tick.wrapping_add(1);
        let now = self.tick;

        if let Some((last_used, item)) = self.entries.get_mut(&key) {
            *last_used = now;
            return item.use_image(window);
        }

        if self.entries.len() >= self.capacity {
            self.evict_oldest(window, cx);
        }

        let item = ImageCacheItem::new(resource, cx);
        let result = item.use_image(window);
        self.entries.insert(key, (now, item));
        result
    }
}

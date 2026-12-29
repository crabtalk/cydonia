//! What the pictures drawn from files and the web hold in memory.

use bezel::gpui::{
    App, AppContext as _, Entity, Global, ImageCache, ImageCacheError, ImgResourceLoader,
    RenderImage, Resource, Window,
};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

/// The most the decoded pictures hold, in bytes, unless those just drawn hold
/// more.
const LIMIT: usize = 128 * 1024 * 1024;
/// How long after it was last drawn a picture is kept whatever the rest hold.
const FRESH: Duration = Duration::from_secs(2);

/// What a picture holds, in bytes, and when it was last drawn.
struct Held {
    bytes: usize,
    drawn: Instant,
}

/// Every picture drawn with `image_cache(&Decoded::of(cx))`, those drawn
/// longest ago dropped past [`LIMIT`]. The pictures are in gpui's own asset
/// cache, so `ImageSource::remove_asset` loads one again.
pub(crate) struct Decoded {
    held: HashMap<Resource, Held>,
    limit: usize,
}

struct Shared(Entity<Decoded>);

impl Global for Shared {}

impl Decoded {
    pub(crate) fn of(cx: &mut App) -> Entity<Self> {
        if let Some(shared) = cx.try_global::<Shared>() {
            return shared.0.clone();
        }
        let decoded = cx.new(|_| Self::new(LIMIT));
        cx.set_global(Shared(decoded.clone()));
        decoded
    }

    fn new(limit: usize) -> Self {
        Self {
            held: HashMap::new(),
            limit,
        }
    }

    /// `resource` was drawn as `image`.
    fn drew(&mut self, resource: &Resource, image: &RenderImage, cx: &mut App) {
        let bytes = (0..image.frame_count())
            .filter_map(|frame| image.as_bytes(frame))
            .map(<[u8]>::len)
            .sum();
        let drawn = cx.background_executor().now();
        if let Some(held) = self.held.get_mut(resource) {
            *held = Held { bytes, drawn };
            return;
        }
        self.held.insert(resource.clone(), Held { bytes, drawn });
        let mut total: usize = self.held.values().map(|held| held.bytes).sum();
        while total > self.limit {
            let oldest = self
                .held
                .iter()
                .filter(|(_, held)| drawn.duration_since(held.drawn) > FRESH)
                .min_by_key(|(_, held)| held.drawn)
                .map(|(resource, _)| resource.clone());
            let Some(oldest) = oldest else { return };
            total -= self.held.remove(&oldest).map_or(0, |held| held.bytes);
            cx.remove_asset::<ImgResourceLoader>(&oldest);
        }
    }
}

impl ImageCache for Decoded {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let loaded = window.use_asset::<ImgResourceLoader>(resource, cx);
        if let Some(Ok(image)) = &loaded {
            self.drew(resource, image, cx);
        }
        loaded
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/picture_memory.rs"]
mod tests;

//! Asynchronous image loading with a bounded, shared cache.
//!
//! [`load_image`] returns at once. The first request for an image decodes it on rugkit's
//! worker pool, scales it down to the size it'll be drawn at, and wakes the window when it's
//! ready; until then it reports [`ImageState::Loading`]. Every later request for the same
//! file, size and fit gets the **same** decoded pixels (an [`ImageData`] is a cheap,
//! reference-counted handle), so a cover shown in a hundred rows is decoded and stored once,
//! and the GPU uploads it once.
//!
//! The cache holds at most [`set_image_cache_limit`] bytes of decoded pixels (64 MB by
//! default) and evicts the least recently used images beyond that. Evicting only drops the
//! cache's reference; an image still on screen is simply reloaded when it's next requested.
//!
//! ```no_run
//! use rugkit_render::ImageFit;
//! use rugkit_widgets::images::{ImageRequest, ImageState, load_image};
//!
//! // A 56 pt thumbnail on a 2x display: decode straight to 112x112 pixels.
//! let thumb = ImageRequest::file("covers/cover07.jpg").size(112, 112).fit(ImageFit::Cover);
//! match load_image(&thumb) {
//!     ImageState::Ready(image) => { /* painter.draw_image_fit(rect, 14.0, &image, fit) */ }
//!     ImageState::Loading => { /* draw a placeholder */ }
//!     ImageState::Failed(err) => eprintln!("{err}"),
//! }
//! ```
//!
//! The [`image()`](crate::image()) widget does this for you, picking the decode size from its
//! layout box and the display scale.
//!
//! Supported formats: JPEG and PNG. Enabled by the default-on `images` Cargo feature.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rugkit_render::{ImageData, ImageFit};

use crate::async_rt;

/// What to load: a file, the pixel size to decode it to, and how it'll be fitted.
///
/// Requests are compared by value, so building one per frame is fine.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageRequest {
    path: Arc<Path>,
    size: Option<(u32, u32)>,
    fit: ImageFit,
}

impl ImageRequest {
    /// Loads the image file at `path` (JPEG or PNG) at its own size.
    pub fn file(path: impl AsRef<Path>) -> Self {
        Self {
            path: Arc::from(path.as_ref()),
            size: None,
            fit: ImageFit::Cover,
        }
    }

    /// Decodes to `width`×`height` **physical** pixels, the size the image is drawn at
    /// (logical size × display scale). Images are only ever scaled down, never up.
    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.size = Some((width.max(1), height.max(1)));
        self
    }

    /// How the decoded image fills [`ImageRequest::size`] (default [`ImageFit::Cover`]):
    /// `Cover` crops to the exact size, `Contain` fits inside it, `Fill` stretches to it.
    pub fn fit(mut self, fit: ImageFit) -> Self {
        self.fit = fit;
        self
    }

    /// The file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The decode size in physical pixels, if one was set.
    pub fn decode_size(&self) -> Option<(u32, u32)> {
        self.size
    }

    /// The fit used when decoding to a size.
    pub fn image_fit(&self) -> ImageFit {
        self.fit
    }
}

/// Where an image request stands.
#[derive(Clone, Debug, PartialEq)]
pub enum ImageState {
    /// Decoding on a worker thread. The window is woken when it's done.
    Loading,
    /// Decoded and cached.
    Ready(ImageData),
    /// The file couldn't be read or decoded.
    Failed(Arc<str>),
}

impl ImageState {
    /// The image, if it's ready.
    pub fn ready(&self) -> Option<&ImageData> {
        match self {
            Self::Ready(image) => Some(image),
            _ => None,
        }
    }
}

/// Counts from the image cache, for diagnostics and tests.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageCacheStats {
    /// Decoded images held.
    pub images: usize,
    /// Bytes of decoded pixels held.
    pub bytes: usize,
    /// Decodes started since the program began.
    pub decodes: u64,
    /// Requests served from the cache.
    pub hits: u64,
}

/// Default limit of decoded pixels held by the cache.
pub const DEFAULT_CACHE_LIMIT: usize = 64 << 20;

enum Entry {
    Loading,
    Ready { image: ImageData, last_used: u64 },
    Failed(Arc<str>),
}

struct Cache {
    entries: HashMap<ImageRequest, Entry>,
    limit: usize,
    bytes: usize,
    clock: u64,
    stats: ImageCacheStats,
}

impl Cache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            limit: DEFAULT_CACHE_LIMIT,
            bytes: 0,
            clock: 0,
            stats: ImageCacheStats::default(),
        }
    }

    fn evict(&mut self) {
        while self.bytes > self.limit {
            let oldest = self
                .entries
                .iter()
                .filter_map(|(k, e)| match e {
                    Entry::Ready { last_used, .. } => Some((*last_used, k)),
                    _ => None,
                })
                .min_by_key(|(t, _)| *t)
                .map(|(_, k)| k.clone());
            let Some(key) = oldest else { break };
            if let Some(Entry::Ready { image, .. }) = self.entries.remove(&key) {
                self.bytes -= image.pixels().len();
            }
        }
    }
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::new());
}

/// Returns the image for `request`, starting a background decode the first time it's asked
/// for. Never blocks. Call it from the UI thread, for example every frame while drawing.
pub fn load_image(request: &ImageRequest) -> ImageState {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.clock += 1;
        let now = cache.clock;
        match cache.entries.get_mut(request) {
            Some(Entry::Ready { image, last_used }) => {
                *last_used = now;
                let image = image.clone();
                cache.stats.hits += 1;
                return ImageState::Ready(image);
            }
            Some(Entry::Loading) => return ImageState::Loading,
            Some(Entry::Failed(err)) => return ImageState::Failed(err.clone()),
            None => {}
        }
        cache.entries.insert(request.clone(), Entry::Loading);
        cache.stats.decodes += 1;
        drop(cache);
        let request = request.clone();
        async_rt::run_then_deliver(
            {
                let request = request.clone();
                move || decode(&request)
            },
            move |result| finish(request, result),
        );
        ImageState::Loading
    })
}

/// Returns the image for `request` if it's already decoded, without starting a load.
pub fn cached_image(request: &ImageRequest) -> Option<ImageData> {
    CACHE.with(|cache| match cache.borrow().entries.get(request) {
        Some(Entry::Ready { image, .. }) => Some(image.clone()),
        _ => None,
    })
}

fn finish(request: ImageRequest, result: Result<ImageData, String>) {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        // The cache may have been cleared while this was decoding.
        if !matches!(cache.entries.get(&request), Some(Entry::Loading)) {
            return;
        }
        match result {
            Ok(image) => {
                cache.bytes += image.pixels().len();
                let last_used = cache.clock;
                cache
                    .entries
                    .insert(request, Entry::Ready { image, last_used });
                cache.evict();
            }
            Err(err) => {
                log::warn!(
                    "rugkit: couldn't load image {}: {err}",
                    request.path.display()
                );
                cache.entries.insert(request, Entry::Failed(err.into()));
            }
        }
    });
}

/// Sets how many bytes of decoded pixels the cache may hold (default
/// [`DEFAULT_CACHE_LIMIT`]), evicting least recently used images beyond it.
pub fn set_image_cache_limit(bytes: usize) {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.limit = bytes;
        cache.evict();
    });
}

/// Drops every cached image. Images still being decoded are discarded when they finish.
pub fn clear_image_cache() {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.entries.clear();
        cache.bytes = 0;
    });
}

/// Current cache counts.
pub fn image_cache_stats() -> ImageCacheStats {
    CACHE.with(|cache| {
        let cache = cache.borrow();
        ImageCacheStats {
            images: cache
                .entries
                .values()
                .filter(|e| matches!(e, Entry::Ready { .. }))
                .count(),
            bytes: cache.bytes,
            ..cache.stats
        }
    })
}

/// Decodes and scales an image file. Runs on a worker thread.
fn decode(request: &ImageRequest) -> Result<ImageData, String> {
    let decoded = image::open(&*request.path).map_err(|e| e.to_string())?;
    let scaled = match request.size {
        Some((w, h)) => scale_down(decoded, w, h, request.fit),
        None => decoded,
    };
    let rgba = scaled.into_rgba8();
    let (w, h) = rgba.dimensions();
    Ok(ImageData::from_rgba(w, h, rgba.into_raw()))
}

/// Scales `img` down for a `w`×`h` box. Never scales up: a small source keeps its pixels
/// (cropped to the box's aspect ratio for `Cover`) and the GPU scales it when drawing.
fn scale_down(img: image::DynamicImage, w: u32, h: u32, fit: ImageFit) -> image::DynamicImage {
    use image::imageops::FilterType;
    let (iw, ih) = (img.width().max(1), img.height().max(1));
    match fit {
        ImageFit::Cover => {
            // Largest box of the target's aspect ratio that the source can fill, capped at
            // the target size.
            let s = (f64::from(iw) / f64::from(w))
                .min(f64::from(ih) / f64::from(h))
                .clamp(f64::MIN_POSITIVE, 1.0);
            let (tw, th) = if s >= 1.0 {
                (w, h)
            } else {
                (
                    ((f64::from(w) * s).round() as u32).max(1),
                    ((f64::from(h) * s).round() as u32).max(1),
                )
            };
            if (tw, th) == (iw, ih) {
                img
            } else {
                img.resize_to_fill(tw, th, FilterType::Triangle)
            }
        }
        ImageFit::Contain => {
            if iw <= w && ih <= h {
                img
            } else {
                img.resize(w, h, FilterType::Triangle)
            }
        }
        ImageFit::Fill => {
            let (tw, th) = (w.min(iw), h.min(ih));
            if (tw, th) == (iw, ih) {
                img
            } else {
                img.resize_exact(tw, th, FilterType::Triangle)
            }
        }
    }
}

#[allow(dead_code)]
fn _assert_send() {
    fn is_send<T: Send>() {}
    is_send::<ImageRequest>();
    is_send::<ImageData>();
    is_send::<PathBuf>();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_png(dir: &Path, name: &str, w: u32, h: u32) -> PathBuf {
        let path = dir.join(name);
        let img = image::RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([
                (x * 255 / w.max(1)) as u8,
                (y * 255 / h.max(1)) as u8,
                90,
                255,
            ])
        });
        img.save(&path).expect("write test png");
        path
    }

    fn wait_ready(req: &ImageRequest) -> ImageState {
        for _ in 0..500 {
            async_rt::drain_deliveries();
            let state = load_image(req);
            if !matches!(state, ImageState::Loading) {
                return state;
            }
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        panic!("image never finished loading");
    }

    #[test]
    fn decodes_off_thread_scales_and_shares() {
        let dir = std::env::temp_dir().join(format!("rugkit-images-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = write_png(&dir, "a.png", 300, 200);
        clear_image_cache();
        let req = ImageRequest::file(&path).size(60, 60).fit(ImageFit::Cover);
        assert_eq!(load_image(&req), ImageState::Loading);
        let ImageState::Ready(a) = wait_ready(&req) else {
            panic!("expected ready")
        };
        assert_eq!((a.width(), a.height()), (60, 60));
        // A second request shares the same pixels.
        let b = load_image(&req).ready().cloned().unwrap();
        assert!(std::ptr::eq(a.pixels().as_ptr(), b.pixels().as_ptr()));
        assert_eq!(image_cache_stats().images, 1);
        assert_eq!(image_cache_stats().bytes, 60 * 60 * 4);

        // Contain keeps the aspect ratio; never upscales.
        let contain = ImageRequest::file(&path)
            .size(150, 150)
            .fit(ImageFit::Contain);
        let c = wait_ready(&contain).ready().cloned().unwrap();
        assert_eq!((c.width(), c.height()), (150, 100));
        let big = ImageRequest::file(&path)
            .size(900, 900)
            .fit(ImageFit::Cover);
        let d = wait_ready(&big).ready().cloned().unwrap();
        assert_eq!((d.width(), d.height()), (200, 200));

        // The limit evicts least recently used images.
        set_image_cache_limit(60 * 60 * 4);
        assert!(image_cache_stats().bytes <= 60 * 60 * 4);
        set_image_cache_limit(DEFAULT_CACHE_LIMIT);

        let missing = ImageRequest::file(dir.join("missing.png"));
        assert!(matches!(wait_ready(&missing), ImageState::Failed(_)));
        clear_image_cache();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

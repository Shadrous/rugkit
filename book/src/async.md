# Async & Resources

rugkit's reactive core runs single-threaded on the UI thread, while async work runs off-thread without forcing a specific runtime (`tokio` is not required).

## `spawn(future)`

Runs any `Send + 'static` future on rugkit's built-in worker thread pool:

```rust
use rugkit::prelude::*;

spawn(async move {
    // Perform file I/O or network work off the UI thread.
});
```

## `resource(async { ... })`

`resource` runs a fallible future off-thread and returns a `Copy` `Resource<T, E>` handle backed by a `Signal<ResourceState<T, E>>`. When the future finishes, rugkit delivers the result back to the UI thread and wakes the event loop via `WakeHandle`:

```rust
let data = resource(async {
    Ok::<_, String>(load_local_transactions())
});

text(move || match data.get() {
    ResourceState::Loading => "Loading…".into(),
    ResourceState::Ready(rows) => format!("Loaded {} rows", rows.len()),
    ResourceState::Error(err) => format!("Error: {err}"),
})
```

## Image loading

`rugkit::images` (default `images` feature) loads JPEG and PNG files without blocking the UI thread. The `image` widget uses it for you; custom painters such as `virtual_list` rows call it directly:

```rust
use rugkit::images::{ImageRequest, ImageState, load_image};

// A 56 pt thumbnail on a 2x display: decode straight to 112x112 pixels.
let thumb = ImageRequest::file("covers/cover07.jpg").size(112, 112).fit(ImageFit::Cover);
match load_image(&thumb) {
    ImageState::Ready(image) => p.draw_image_fit(rect, 14.0, &image, ImageFit::Cover),
    ImageState::Loading => p.fill_rect(rect, 14.0, placeholder),
    ImageState::Failed(_) => p.fill_rect(rect, 14.0, placeholder),
}
```

- The first request decodes on the worker pool and scales the image down (never up) to the requested size, then wakes the window. Until then the request reports `Loading`. `load_image` is reactive: whatever was told `Loading`, whether a painter, a binding or an effect, runs again once the image is ready or has failed.
- Every request for the same file, size and fit returns the same pixels: one decoded copy in memory and one GPU upload, however many rows show it.
- The cache keeps at most 64 MB of decoded pixels by default and evicts the least recently used images beyond that. Images drawn in the latest frame stay even beyond the limit. Change the limit with `set_image_cache_limit`, empty it with `clear_image_cache`, and check it with `image_cache_stats`.

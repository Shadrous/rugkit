# Vendored crates

`vello` and `vello_encoding` 0.12.1, from crates.io, with patches that cut rugkit's GPU
memory. `rugkit-render` depends on `vendor/vello` directly, through the workspace
dependency `vello = { path = "vendor/vello", version = "0.12.1" }` in the root
`Cargo.toml`, and `vendor/vello` depends on `../vello_encoding`. They are real path
dependencies, not a `[patch.crates-io]`: Cargo applies `[patch]` only in the workspace being
built, so with a patch, apps that use rugkit from outside this repository would silently get
stock vello and its fixed ~165 MB of scratch buffers.

`vello_shaders` still comes from crates.io, and its CPU shaders (vello's fallback path,
unused by rugkit) pull in the stock `vello_encoding` 0.12.1 as a second copy. That's
harmless: the `vello_encoding` patch adds API and changes no layouts, and release
binaries are the same size with or without the duplicate.

Publishing `rugkit-render` to crates.io would drop the path and fall back to stock vello, so
the patches need to land upstream (or ship as published crates) first.

The changes are in [`patches/`](patches/) as diffs against the published 0.12.1 sources.
They're meant for upstream; drop this folder once vello ships an equivalent.

## Why

Vello's compute pipeline writes into scratch ("bump") buffers whose sizes upstream
hard-codes in `vello_encoding::BufferSizes::new`: 48 MB of lines, 48 MB of segments,
32 MB of per-tile commands, 16 MB of tiles, 16 MB of segment counts and more, about
165 MB per renderer, whatever is on screen. Its buffer pool also never frees anything.
On a base M1 that made `hello` idle at 208 MB.

Its image atlas has the same problem: it doubles in size when the images of a frame don't
fit (up to 8192×8192, 256 MB) and never shrinks, and images that left the screen stay in it
until a new one needs their place.

The engine also opens a compute pass for every dispatch. wgpu records each pass, and the
barriers before it, as separate native command buffers, so every frame paid for dozens of
them in CPU time and Metal's per-command-buffer memory. Nothing else is carried over from
one frame to the next either: each frame stages its uploads in new buffers, creates every bind
group and recreates the gradient texture, which for a small frame costs more CPU time than
encoding the work.

## What changed

- **`vello_encoding`:** a `BumpCapacity` (element counts for each bump buffer) and
  `BufferSizes::with_capacity` / `RenderConfig::with_capacity`. `new` keeps upstream's
  sizes. The segments buffer is sized like segment counts, because the shaders bound-check
  only the latter. `Resolver::trim_images` drops the images the last resolve didn't use and
  moves the rest to the smallest atlas that holds them.
- **`vello` `bump.rs` (new):** a `BumpController` reads each frame's bump counters back
  without stalling (`map_async`, collected on a later frame). It grows a buffer to twice
  what was used once a frame uses more than three quarters of it, flags frames that
  overflowed, and on `shrink` fits every buffer to the busiest frame since the last
  shrink.
- **`vello` `lib.rs`:** new `Renderer` methods. `render_to_texture_checked` renders and,
  if the frame overflowed, re-renders with grown buffers until it fits. `take_overflow`
  reports a past frame's overflow so the caller can redraw it. `settle` waits for
  outstanding readbacks. `release_scratch` shrinks the buffers, empties the pool and trims
  the image atlas; if the atlas shrank, the next frame uploads its images again.
  `fit_scratch` is for a renderer that draws small frames one at a time: it keeps the
  buffers the last frame used, unless they turn out larger than needed. `scratch_bytes` and
  `bump_capacity_bytes` report sizes. `render_to_texture` keeps its signature and now adapts
  capacity from feedback.
  `RendererOptions::output_format` lets the renderer write `Bgra8Unorm` textures, so it can
  draw straight into a window's surface.
- **`vello` `shaders.rs`:** points the fine shaders' output binding at that format.
- **`vello` `wgpu_engine.rs`:** the resource pool ages buffers out after 120 frames
  unused and can be cleared, and a persistent image can be destroyed. On unified-memory
  GPUs (`MAPPABLE_PRIMARY_BUFFERS`) the bump buffer is created mappable and read in place,
  so there is no per-frame copy; elsewhere it's copied to a download buffer, as upstream
  does with `debug_layers`. Consecutive dispatches share one compute pass, which ends only
  when a copy or clear comes between them (each dispatch is its own usage scope, so wgpu
  still orders their reads and writes). With the `wgpu-profiler` feature each dispatch keeps
  its own pass, which its timings need. Also with `MAPPABLE_PRIMARY_BUFFERS`, the scene and
  config are written straight into mapped buffers that are reused once the GPU is done with
  them. Bind groups are cached by the resources they bind, and forgotten when one of those is
  destroyed or after 120 to 240 frames unused.
- **`vello` `render.rs`:** passes the capacity into the render config and always returns
  the bump buffer so it can be read back. Coarse rasterization runs in robust mode when
  the copy fallback is used. The gradient texture is kept while the gradients stay the same.

An overflowing vello frame aborts its fine pass, so the target keeps the previous frame's
pixels. With one persistent render target (what `rugkit-shell` uses for frames that follow
each other closely), an overflow shows a repeated frame, never garbage, and the shell then
redraws it immediately. A window's surface holds no previous frame, so frames drawn straight
into it must use `render_to_texture_checked`.

## Updating

1. Copy the new release from `~/.cargo/registry/src/*/vello-<ver>` and
   `vello_encoding-<ver>`, without `Cargo.lock`, `.cargo_vcs_info.json` and `.cargo-ok`.
2. Apply the patches: `patch -p1 < ../patches/vello.patch` inside `vendor/vello` (and
   likewise for `vello_encoding`), fix any rejects, run `rustfmt --edition 2024` on the
   files you changed (`cargo fmt --all --check` covers these crates, since they are path
   dependencies), and regenerate the patch files.
3. Check that `vendor/vello/Cargo.toml`'s `vello_encoding` dependency still points at
   `../vello_encoding` (the patch sets it), and bump the `version` of the workspace `vello`
   dependency in the root `Cargo.toml`.
4. Run the `bump` tests:
   `cd vendor/vello && CARGO_TARGET_DIR=../../target/vendor cargo test --lib bump`, and all
   of `vello_encoding`'s tests the same way (`cargo test` inside `vendor/vello_encoding`),
   then delete the `Cargo.lock` files they leave behind. `cargo test -p rugkit-shell frame`
   compares the pixels of the patched paths with those of a new renderer.

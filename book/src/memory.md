# Memory & Idle

A rugkit window that isn't changing draws nothing and wakes nothing: no frames, no timers, no CPU. This chapter covers what it holds in memory while it waits, and how that stays small without any work from your app.

## GPU scratch memory

rugkit renders with vello, which runs a series of compute passes each frame. Those passes need scratch buffers (path segments, tiles, the per-tile command list) whose size depends on how much is on screen. Upstream vello allocates them at a fixed worst case of about 165 MB per window. rugkit instead sizes them from what recent frames actually used:

- Each frame reports how much of each buffer it used. When a frame uses more than three quarters of a buffer, the next frame gets one twice the size it used.
- If a frame overflows anyway (a sudden jump in content), rugkit redraws it at once with larger buffers, so the frame never shows with missing pieces.
- After a window has been idle for one second, rugkit shrinks the buffers back to fit the busiest frame since the last shrink and frees the pooled GPU buffers. The next frame after idle reallocates what it needs.
- A *lone* frame, one that comes after at least half a second without frames (a clock ticking once a second, say), keeps the buffers it used, usually a few megabytes, for three seconds. A next one much like it then needs no new memory, and allocating would take more CPU time than drawing. Buffers it didn't use are freed as soon as it's presented; if they were sized for a busier frame, all are, and the next frame allocates ones that fit.

On Apple silicon the usage report is read straight from the GPU's memory, so this costs no measurable frame time.

A lone frame is drawn straight into the surface the system shows, where the GPU allows it (Macs do). Frames that follow each other closely go through a render target the size of the window first, which lets the CPU move on without waiting to learn whether a frame overflowed. The target is freed at most half a second after the last such frame, when no later frame would use it (the presented surface keeps showing the frame). Where the GPU can't draw into the surface, every frame uses the target, and it's freed after a second. The system keeps one drawable surface on screen and, while frames keep coming, one more to draw the next frame into. A third is allowed only while frames follow each other closely, so that a late frame doesn't hold up an animation; it's given back once the window has been idle for a second, or at the next lone frame. In practice a simple window such as `hello` idles at about 32 MB, and the `finance` dashboard at about 44 MB (base M1, Retina display; see `PLAN.md` § Status for current measurements).

## Timers and background threads

A window wakes only when something asks it to: input, an animation, a signal bound to the view, or a `WakeHandle` (given to `App::attach`) that a timer or background thread calls. Each wake first calls `App::woken`, and a frame is drawn only if it returns `true`. `Ui::woken` finishes completed background work and returns whether anything on screen changed, so a wake that changes nothing costs microseconds rather than a frame.

If your app wraps `Ui` in its own `App` (to drain a channel, say, or advance a playback position), do that work in `woken` and end with `self.ui.woken()`:

```rust,ignore
fn woken(&mut self) -> bool {
    self.player.apply_updates(); // set signals from what the background thread reported
    self.ui.woken()
}
```

Work done in `draw` instead still shows, but it costs a frame for every wake. Set a signal only when its value changes (`set_if_changed`), and wake only as often as the screen can change: a position shown in whole seconds needs a wake once a second, not more. Show changing numbers with `.tabular_numbers()` (see [Styling](styling.md#typography--fonts)): with proportional digits a ticking label changes width, and the layout around it animates after every tick, which costs many frames instead of one. The `music_library` example's `--playing` mode is a working reference.

Every frame has a fixed cost, however little changed, because rugkit redraws the whole window. On a base M1 a full-size window that redraws once a second uses 80 to 100 MB and about 0.5% of a CPU core; most of that is what presenting any frame through wgpu costs.

## Saving when the app quits

`Ui::on_closing(|| ...)` runs once when a window closes for good: its close button, ⌘Q, or Quit in the Dock. Finish saving before it returns. When macOS quits an app it ends the process right afterwards, so `run` never returns and no `Drop` runs. An `App` that wraps `Ui` must pass `App::closing` on to it, as it does `woken`. A crash or a forced quit calls nothing, so save important changes as they happen.

## Hidden windows

While a window is hidden (minimised, fully covered, on another Space, or with the display asleep), rugkit draws nothing and its event loop sleeps. Animations and redraws that came due in the meantime run as soon as the window is visible again.

## Fonts

System fonts and font files registered with `register_font_file` are memory-mapped rather than read into memory, so only the parts in use are paged in, and the system can reclaim them. Full system font discovery happens only when text uses a family rugkit hasn't loaded or a character no loaded font has.

## Images

Each image is uploaded to the GPU once and reused for as long as it's drawn, so keep an `ImageData` (or a clone) rather than recreating it from the same pixels each frame. The GPU copies share one atlas texture, which grows to hold the images on screen. When the scratch buffers are freed, images the last frame didn't draw leave the atlas, and it shrinks to fit the rest, so a long list that scrolled past or was replaced costs no GPU memory afterwards. Decoded images live in a shared cache (64 MB by default; see [Async & Resources](async.md#image-loading)). Images are decoded at the size they're drawn at, so a 56 pt thumbnail costs 112×112 pixels on a 2x display however large the file is. Lower the limit with `rugkit::images::set_image_cache_limit` if your app shows many large images; what the latest frame drew stays whatever the limit, so pass a decode `size` for large ones.

## Measuring

`FrameInfo::stats` reports CPU and GPU time per frame. On macOS, `footprint <pid>` shows a process's memory as the system counts it; GPU memory appears under "Owned physical footprint (unmapped) (graphics)", and window surfaces under "IOSurface".

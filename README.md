# rugkit

**Rugkit - The one framework that cares about visuals.**

rugkit is a Rust GUI framework built around visual polish and motion: a bold, playful design language, implicit spring animations, soft layered shadows, crisp system text and GPU-accelerated rendering out of the box.

> **Status: 0.1.0 preview for macOS and Windows.** Publishing is disabled in this checkout. Use a local path dependency to build an app with rugkit. See [PLAN.md](PLAN.md) for scope and performance results.

![Minty, the rugkit flagship personal finance app: sidebar navigation, animated Canvas spending and cashflow charts, virtualised transactions Table, budget forms and local JSON persistence](docs/screenshots/flagship_finance.png)

![Pulse Studio, the rugkit creative audio-visual synth & motion workstation: real-time 24-band FFT spectrum & Bézier oscilloscope Canvas, 4×8 step sequencer, Synth & FX rack, and Track Stems Table with custom mini-waveform cells](docs/screenshots/flagship_studio.png)

> 🎬 **Watch the 1080p 60fps Pivon on Bead launch motion video** (rendered 100% natively on the GPU by rugkit's own `Painter` + `OffscreenRenderer`): [docs/demo/rugkit_launch.mp4](docs/demo/rugkit_launch.mp4) · Flagship walkthrough: [docs/demo/flagship.mp4](docs/demo/flagship.mp4)

## What works today
- **Windowing & multi-window:** GPU-rendered frame loop (`winit` + `wgpu`/Metal + `vello`), multi-window with shared signals (`run_windows`), transparent macOS titlebar with draggable regions, native macOS menu bars (`muda`), system clipboard (`arboard`), and on-demand redraws (idle windows draw nothing).
- **`Painter`:** rounded rectangles, circles, vector `Path`s (with SVG `d` parsing), strokes, linear gradients, layered soft shadows, rounded clipping, opacity layers, RGBA8 `ImageData`, and headless GPU `OffscreenRenderer`.
- **Typography:** the system UI face (SF Pro on macOS, never bundled) shaped by `parley`, with variable weights and layout caching. Apps can register their own font files (`register_font_file`, `register_font`), icon fonts included.
- **Fine-grained signals:** `Copy` `signal`, `memo`, `effect`, `Tracker` and `Owner` with glitch-free push-pull propagation, batching, and automatic event-loop waking via `WakeHandle`.
- **Core widget set:** `text`, `button`, `text_input` (single-line & multiline editing with CJK IME + clipboard), `checkbox`, `toggle`, `slider`, `radio`, `select`, `tabs`, `scroll`, `virtual_list` (100k+ rows), `table` (100k+ virtualised rows, sticky header, sort, column resize, single & multi-row selection, custom cell renderers), `canvas` (reactive `Painter` with automatic signal tracking & `HitRegions`), `image` (pixel data, or JPEG/PNG files decoded in the background into a shared cache, behind the default-on `images` feature), `icon` (bundled Lucide icons behind default-on `icons` feature), `modal` (with focus isolation and restoration), `popover`, `popover_at` and `context_menu` (floating at a point, with keyboard navigation), `tooltip`, `row`, `column`, `grid`, `zstack`.
- **Keyed children:** `column(keyed(...))` and other layout containers can add, remove, and reorder full widget views while preserving the focus and state of retained rows.
- **Theming, motion & RTL:** typed design tokens (`Theme`, `Radii`, `Spacing`, `TypeScale`) with reactive macOS Light/Dark + accent tracking, subtree overrides (`theme_scope`), RTL layout mirroring (`direction_scope`), and implicit interruptible springs respecting macOS Reduce Motion.
- **Async:** executor-agnostic `spawn(future)` and `resource(async { ... })` on a small built-in worker pool (no `tokio` dependency).
- **Dev tooling & testing:** `⌘⌥I` in-app inspector (layout bounds, slow-mo, live theme switching, frame stats), `cargo rugkit dev` hot-reload CLI (`subsecond` + `notify` watcher) keeping signal state across view patches, AccessKit/VoiceOver bridge, headless `Harness` test API, and non-blocking offscreen pixel snapshots.
- **Guide:** full mdBook guide in [book/](book/src/SUMMARY.md) (`mdbook serve book`).

## Quick start

With macOS or Windows and Rust 1.98 or newer, open a terminal in the directory containing your `rugs/` checkout and create a sibling project.

```bash
cargo new rugkit-counter
cd rugkit-counter
```

Update the `[dependencies]` section in `Cargo.toml` to use the local rugkit facade. If your checkout has a different name or location, adjust the path to its `crates/rugkit` directory.

```toml
[dependencies]
rugkit = { path = "../rugs/crates/rugkit" }
```

Replace `src/main.rs` with this counter.

```rust
use rugkit::prelude::*;

fn main() -> Result<(), rugkit::Error> {
    rugkit::launch(WindowOptions::default(), || {
        let count = signal(0);
        column((
            text(move || count.get().to_string())
                .size(64.0)
                .weight(FontWeight::BLACK),
            button("Add one").on_click(move || count.update(|c| *c += 1)),
        ))
        .gap(16.0)
    })
}
```

Run the app from `rugkit-counter/`.

```bash
cargo run --release
```

## On Windows

- Put `dxcompiler.dll` from Microsoft's [DirectX Shader Compiler](https://www.nuget.org/packages/Microsoft.Direct3D.DXC) (1.8.2502 or newer) beside your program. rugkit uses it when it's there. Without it, Windows' older compiler is used: windows open more slowly, and on PCs without a GPU the program can crash inside Windows' software renderer.
- The window uses your program's icon if it's resource number 1.
- There is no menu bar; the shortcuts of `WindowOptions::menu_bar` still work. `transparent_titlebar` gives the title bar the window's own colour on Windows 11.

## Run the examples

From the rugkit checkout, run an example on macOS or Windows with Rust 1.98 or newer.

```bash
cargo run --release --example pivon         # Flagship: Pivon on Bead (notch island, history, settings, Dark/Light/AMOLED)
cargo run --release --example finance       # Flagship: Minty personal finance app
cargo run --release --example studio        # Flagship: Pulse Studio creative workstation
cargo run --release --example canvas_chart  # Animated Canvas charts + 100k-row Table
cargo run --release --example music_library # Music player screen: covers loaded in the background, 300-row list
cargo run --release --example gallery       # Full widget gallery (Light & Dark)
cargo run --release --example todo          # Interactive Todo app
cargo run --release --example keyed_tasks   # Editable task list with focus-preserving reordering
cargo run --release --example counter       # Counter with springs, IME, AccessKit & menus
cargo run --release --example render_promo  # Render the 1080p 60fps Pivon launch video via OffscreenRenderer
```

## Contributing
Read [AGENTS.md](AGENTS.md) first. It covers workspace layout, commands and the rule that docs are updated in the same change as the code.

## License
Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option.

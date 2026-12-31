# Introduction

**Rugkit — The one framework that cares about visuals.**

rugkit is a Rust desktop GUI framework built around visual polish and motion: a bold, playful design language, implicit spring animations, soft layered shadows, crisp system text, and GPU-accelerated rendering out of the box.

This checkout is the 0.1.0 preview for macOS and Windows. Publishing is disabled in the workspace.

## Design Philosophy

- **Plain Rust builder chains.** No proc macros, no JSX DSL, no separate stylesheet files.
- **Built once, updated fine-grained.** Views are constructed once into a retained tree. Reactive closures update the affected nodes. Keyed children preserve each retained view as items move.
- **Implicit springs everywhere.** Size, position, colour, elevation, scale, lift, opacity and focus rings spring smoothly and preserve velocity when interrupted.
- **Clean public API.** `vello`, `wgpu`, `parley`, `taffy`, `winit`, `accesskit`, `muda` and `arboard` do the heavy lifting underneath, while rugkit exposes only its own stable types.

## Quick Start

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

## Running the Examples

Run these commands from the rugkit checkout.

```bash
cargo run --release --example finance       # Flagship personal finance app
cargo run --release --example canvas_chart  # Animated Canvas charts + 100k-row Table
cargo run --release --example music_library # Music player screen with background-loaded covers
cargo run --release --example gallery       # Full widget gallery (Light & Dark)
cargo run --release --example todo          # Interactive Todo app
cargo run --release --example keyed_tasks   # Editable task list with focus-preserving reordering
cargo run --release --example counter       # Counter with springs, IME, AccessKit & menus
```

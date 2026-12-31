# Working on rugkit

Read [PLAN.md](PLAN.md) before non-trivial changes. The owner controls Decisions and Scope. Get approval before changing either or adding out-of-scope work. Follow milestone order and add crates only when needed.

## Release handoff · 2026-12-01

- **Ready for macOS developer preview from source.** Keyed child views retain focus and local state across reorders and dispose removed rows. Modals isolate and restore keyboard focus, multiline fields support line editing, and pointer hit-testing follows animated geometry. A standalone consumer exercised editing, reordering and deleting a focused row through a confirmation dialog. The [quick start](README.md) and [keyed task example](crates/rugkit/examples/keyed_tasks.rs) are working entry points.
- **Verified.** Workspace tests, Clippy, formatting, rustdoc and macOS smoke demos passed. Full-LTO release measurements on base M1 (60 Hz) now meet all local targets: hello binary `7,272,464` bytes (`< 8 MB`), first-launch cold start `228.4 ms` (`< 250 ms`; `154.9–165.2 ms` warm), 100k-row `canvas_chart` `2.99–3.57 ms` GPU / `5.77 ms` worst (`< 8 ms`), and `finance` `3.04–3.84 ms` GPU / `6.63 ms` worst (`< 8 ms`).
- **Before 0.1.** Confirm 120 Hz ProMotion smoothness on ProMotion hardware. Publication remains disabled pending owner release. Keep dated measurements in [PLAN.md § Status](PLAN.md#status) and replace this handoff when the verdict changes.

## Documentation and archives

Update documentation **in the same change** as the behavior it describes. Check public rustdoc and examples, README setup and status, the [guide](book/src/SUMMARY.md), this file’s conventions and commands, and PLAN.md milestones, assumptions, dependencies and deviations. Correct stale claims wherever the change affects them.

When an entire document is superseded, move it to `docs/archive/`, mark it with the archive date and reason, and link its successor when available. Update inbound links and active indexes. For a stale passage in a living document, correct it in place. Keep one current source for each decision or measurement.

## Engineering rules

- `rugkit` is the public facade. `rugkit-widgets` composes reactive, layout, render and shell. System-specific code lives in the `platform` modules of `rugkit-shell` and the font paths of `rugkit-render`, behind `cfg` with a compiling fallback. `rugkit-cli` is standalone. Workspace dependencies, MSRV and dual license live in [Cargo.toml](Cargo.toml).
- Use plain Rust builders and rugkit-owned public types. Keep backend types internal and user-facing APIs macro-free. Public coordinates are logical pixels (`f64`), colors are non-premultiplied sRGB, and public items require rustdoc.
- Build views once per identity. Reactive bindings wake the shell. Release tree borrows before writing signals and batch related writes. Springs preserve velocity on retarget and snap before first layout. Keep idle windows idle and measure changes to per-frame work with `FrameStats`.
- Preserve spring motion, soft layered shadows, generous radii and crisp text. Keep input geometry aligned with painting and accessibility semantics available to both VoiceOver and the headless `Harness`.

## Checks

```sh
cargo fmt --all --check
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
M1_AUTOPLAY=1 M1_EXIT_AFTER=2 cargo run --release --example counter
M0_EXIT_AFTER=2 cargo run --release --example m0_pixels
```

`RUGKIT_WINDOW_TESTS=1 cargo test -p rugkit-shell --test closing` also opens windows and quits them as the Dock does. Run it after changing how windows close.

Build guide changes with `mdbook build book`. See [CI](.github/workflows/ci.yml) for the macOS, Windows and MSRV jobs. `cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc` checks the Windows code from a Mac.

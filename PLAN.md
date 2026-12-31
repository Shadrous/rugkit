# Plan: rugkit

## Goal
Build **rugkit**, a public Rust GUI framework that Rust developers pick over egui, iced, Slint, Dioxus, gpui and Xilem because apps built with it **look and move beautifully out of the box**. Visual polish and motion are the main selling point. v1 targets macOS, with a portable core, and ships as crates.io `0.1` together with a polished personal finance flagship app.

## Decisions

### Identity & project
- **Tagline:** "Rugkit - The one framework that cares about visuals".
- **Name:** `rugkit`. (`rugs` is taken on crates.io by a dormant Haskell project, and `rugui` by another Rust GUI library for games.) The names `rugkit`, the `rugkit-*` sub-crates and `cargo-rugkit` are free as of 2026-11-24.
- **License:** MIT OR Apache-2.0.
- **Audience:** public framework for Rust developers building general-purpose desktop apps.
- **Who and how much time:** solo, part-time, no deadline. Milestones decide progress, not dates. 0.1 ships when the flagship looks right.
- **Going public:** repo public from day one. Publish crates.io `0.1` when the flagship demo is polished on macOS, labelled "macOS only for now".

### Platform
- **v1 targets macOS and Windows.** Windows was added on 2026-12-31 at the owner's request, for Spinwave. The core avoids system-specific APIs so Linux can follow.
- **Build on proven crates.** rugkit's own work is the API, reactivity, widgets, styling, motion and polish.

### Architecture
- **UI model:** retained widget tree with fine-grained reactivity (signals). Widgets keep their identity across updates, so animations work naturally.
- **Reactivity:** rugkit's own small runtime, single-threaded on the UI thread. It has signals, memos, effects and owners/scopes, and is tied into frame scheduling, animation ticks and layout invalidation.
- **Signal ownership:** signals are Copy handles into a runtime arena, so closures need no `.clone()`. Using a disposed signal panics, checked at runtime.
- **View syntax:** plain Rust builder chains, e.g. `button("Save").primary().on_click(...)`. No proc macros, no JSX-like macro and no separate DSL file.
- **Renderer:** vello on wgpu/Metal, hidden behind rugkit's own stable `Painter` API. No vello or wgpu types appear in the public API.
- **Async:** works with any executor. `spawn(future)` runs on a built-in pool or on the user's runtime (tokio, smol and so on). `resource(async { ... })` delivers results to the UI thread as signals, with loading and error states.
- **Code layout:** Cargo workspace of focused crates plus a `rugkit` facade crate that re-exports everything. Users add one dependency. Crates: `rugkit-reactive`, `rugkit-render`, `rugkit-layout`, `rugkit-widgets`, `rugkit-shell` (added in M0, see Assumptions) and `rugkit-cli`.

### Look & motion
- **Design language:** rugkit's own signature design language in a **bold/playful** direction: saturated colours, big radii, bouncy and exaggerated motion. Light and dark themes. No glass or backdrop blur.
- **Motion:** implicit springs by default. Any change to style or layout (size, position, colour, opacity) animates with an interruptible spring that keeps its velocity. A widget opts out with `.animation(none)`. The OS "Reduce Motion" setting is respected.
- **Theming:** typed design tokens (colours, radii, spacing, type scale, shadows, spring presets) in a reactive Rust struct. Any subtree can override tokens. Widgets also take per-instance modifiers such as `.radius(12).tint(...)`. Every token is animatable: switching light/dark or the accent colour animates.
- **Typography:** system fonts. SF Pro for all UI text (labels, buttons, headings, Table cells, inputs); SF Pro Rounded stays available as an option. Apps may register their own font files; rugkit itself bundles none. (Owner decision 2026-12-18: the rounded default read as childish; the look stays original and professional.)
- **Icons:** the Lucide icon set (ISC license), bundled.

### v1 widgets
- **Core set:** Text, Button, TextInput (single-line and multiline plain text), Checkbox, Toggle, Slider, Radio, Select/Dropdown, Row/Column/Stack/Grid, Scroll, virtualised List, Image, Modal, Popover, Tooltip, Menu/ContextMenu, Tabs.
- **Table (scope capped):** virtualised rows that stay smooth at 100k+, column sort, column resize, single and multi-row selection, sticky header, custom cell views.
- **Canvas:** `canvas(|p| { ... })` takes a draw closure that uses the rugkit `Painter` (paths, fills, strokes, gradients, text, images). The closure re-runs automatically when the signals it reads change. Pointer and hover events come with hit-testing helpers.

### Platform integration (all in v1)
- Accessibility through AccessKit (VoiceOver). Every widget exposes its role, label and state.
- IME and international input: CJK composition, emoji picker, dead keys, RTL text.
- Keyboard navigation and focus: tab order, focus rings, shortcuts, arrow keys in lists and tables.
- Clipboard, native macOS menu bar and context menus.
- Multi-window, with windows sharing signals and state.
- Custom transparent titlebar: content extends under it, traffic lights are inset, and apps can mark draggable regions.
- Follows the system light/dark appearance and macOS accent colour, animated on change.
- RTL layout mirroring.

### Dev tooling
- **In-app inspector** behind a hotkey: layout bounds, widget tree, live token editing, slow-motion animation, frame timing.
- **Hot-reload:** a `cargo rugkit dev` CLI built on the `subsecond` crate. It watches files and hot-patches changed functions. Affected view builders re-run and **all signal state is kept**.

### Quality
- **Testing:**
  - Unit tests for the reactive core, layout and animation maths.
  - A headless interaction harness that simulates clicks and keys and finds widgets by role or label through the accessibility tree. It doubles as the test API for rugkit users.
  - Lightweight pixel snapshot tests of key widget states, rendered offscreen. They run locally and in CI and report diffs but **never fail the build**.
- **Performance targets (hard v1 acceptance criteria, on an M-series Mac):**
  - 120fps (frames under 8ms) on ProMotion while animating, including while a 100k-row Table scrolls
  - input-to-photon latency under 1 frame
  - cold start to first frame under 250ms
  - hello-world release binary under 8MB

### Docs & release
- rustdoc on every public item, enforced with `#![deny(missing_docs)]`.
- An mdBook guide built around the concepts: signals, views, styling, motion, async.
- An `examples/` folder: counter, todo, widget gallery and canvas chart.
- **Flagship: a personal finance app.** It has a transactions Table, Canvas spending charts, budget forms, an import modal and sidebar navigation, and runs on local data with fake seed data. A recorded demo video goes in the README.

## Scope
**In (v1 / 0.1):** everything under Decisions.

**Out of 0.1:**
- Linux, web (WASM), iOS and Android
- Raw wgpu escape hatch for Canvas (planned after 0.1)
- Glass, translucency and backdrop blur
- Rich text editor
- Table extras: inline editing, grouping, frozen columns, column reordering
- JSX-like macro, separate DSL file, CSS-like stylesheets
- Bundled fonts, a bundled tokio runtime
- Blocking pixel snapshot tests
- A native look-alike widget style

**Cut line (moves to 0.2 first if 0.1 hasn't shipped after about 12 months):**
1. Hot-reload CLI (the inspector stays)
2. Multi-window (0.1 ships a single window, but the API is designed for many windows; see Assumptions)

## Steps
Order: vertical slice first. Prove that the "slick" feel works on a few widgets before building breadth.

- **M0: Pixels on screen.** Set up the workspace, CI and licence files. A winit window draws vello shapes and parley-shaped text through the first version of `Painter`.
  *Done when:* a window shows rounded rects, a soft shadow and crisp SF Pro Rounded text at 120fps.
- **M1: The slick slice.** Build the reactive runtime (signals, memos, effects, owners), taffy layout, the retained tree, the builder API, implicit springs, Reduce Motion support, and Button + Text + Row/Column in the first draft of the design language.
  *Done when:* a counter app animates every state change and interruptions with springs and already feels premium. Unit tests cover the runtime and spring maths.
- **M2: Platform plumbing.** Focus and keyboard navigation, IME, clipboard, AccessKit, native menus, the custom titlebar and following the system appearance. The headless harness starts here.
  *Done when:* VoiceOver can operate the counter app, CJK input works in a TextInput, and the harness can drive it.
- **M3: Breadth.** The rest of the core widget set, the typed token theming system with subtree overrides and modifiers, Lucide icons, RTL mirroring, multi-window, the inspector, the gallery example and snapshot tests.
  *Done when:* the gallery shows every widget in every state, in light and dark.
- **M4: Table + Canvas.** The capped Table, the reactive Painter Canvas with hit-testing, and the canvas chart example.
  *Done when:* a 100k-row Table scrolls at 120fps and the charts animate between data sets.
- **M5: Hot-reload.** `cargo rugkit dev` on subsecond, with state kept across patches. (First item on the cut line.)
- **M6: Flagship & release.** The personal finance app, the mdBook guide, a rustdoc completeness pass, the counter and todo examples, a check of every perf target, the demo video, then crates.io `0.1`.

## Assumptions (my calls, not yours: check these)
- **Text:** parley (Linebender, the same ecosystem as vello) rather than cosmic-text.
- **Supporting crates:**
  - windowing: winit
  - accessibility: `accesskit` + `accesskit_winit`
  - native menus: `muda`
  - clipboard: `arboard` or the native pasteboard
  - layout: taffy (flexbox + grid)
  - image decoding: `image` 0.25 (JPEG and PNG only), behind a default-on `images` feature (added 2026-12-18)
- **Patched vello** (2026-12-18): `vello` and `vello_encoding` 0.12.1 are vendored under `vendor/` with GPU memory patches (`vendor/README.md`), used as real path dependencies (the workspace `vello` dependency points at `vendor/vello`). Not a `[patch.crates-io]`: Cargo ignores a dependency's `[patch]`, so apps outside this workspace would get stock vello. Upstream sizes its scratch buffers for the worst case (about 165 MB per window). The patches are meant for upstream; drop the vendored copies when vello ships an equivalent.
- **GPU feature:** the shell requests wgpu's `MAPPABLE_PRIMARY_BUFFERS` where the adapter offers it (unified memory, as on Apple silicon), so vello's usage counters are read in place without a copy.
- **Rust:** edition 2024. MSRV policy is "latest stable minus 2 releases".
- **Hosting & CI:** GitHub with GitHub Actions macOS (Apple Silicon) runners. Snapshot diffs are uploaded as CI artifacts.
- **Multi-window API from day one:** the `App`/`Window` API and signal ownership are designed for many windows even if multi-window is cut, so adding it later breaks nothing.
- **Disposed signals:** using one panics with a message naming the signal and its owner. Debug builds carry extra creation-site tracking.
- **Reduce Motion:** springs become short crossfades or instant changes instead of being removed completely.
- **Table rows:** v1 uses fixed row heights for virtualisation. Variable row heights are out.
- **Icons:** Lucide icons are rendered as vector paths through `Painter`, behind a default-on `icons` cargo feature.
- **Inspector hotkey:** ⌘⌥I, available in debug builds only by default.
- **Built-in async pool:** a small thread pool with no tokio dependency.
- **Snapshot tests:** they render the gallery example's widget states offscreen through vello, with a small per-pixel tolerance to absorb GPU noise.
- **Flagship persistence:** a local JSON file. No database dependency.
- **Folder name:** the project folder stays `rugs/`. Only the crate names use `rugkit`.

- **Repo:** [github.com/Shadrous/rugkit](https://github.com/Shadrous/rugkit), public, created 2026-11-24 under the owner's account. It can move to a `rugkit` organisation later; GitHub redirects transferred repos.
- **M1 API shape** (my calls):
  - Reactive props are closures, via `IntoProp` (`.width(move || …)`).
  - Each widget gets shared modifiers: width, height, padding, background, radius, elevation, shadow tint, scale, `animation(Spring)`, `no_animation()`.
  - Elevation is drawn as two layered shadows: a contact shadow plus a wide one tinted by the shadow tint.
  - Spring presets: `BOUNCY` (0.45s, damping 0.62) for geometry, `SNAPPY` for colours. Under Reduce Motion, geometry snaps and colours do a short fade.
  - `row`/`column` centre children on the cross axis by default.
- **Extra crate `rugkit-shell`** (added in M0): it holds the window, GPU surface and frame loop (winit + wgpu), so platform code stays out of the facade and the other crates. The facade `rugkit` only re-exports.
- **Dev machine:** an M1 with a 60Hz display (no ProMotion), so 120fps can't be seen directly on it. The target is checked by measuring frame time (CPU work plus approximate GPU time under 8ms) with `FrameStats`, then confirmed on a ProMotion Mac before 0.1.

## Status
- **M0: Pixels on screen.** Visuals done (2026-11-24); the frame-time target isn't met yet.
  - Done: the `m0_pixels` demo shows rounded rects, layered soft shadows, gradients, a moving element, and crisp SF Pro Rounded and SF Pro text. Variable weights 300–900 all render.
  - Measured on a base M1 at a 2356×1572 physical window: average frame 7.4ms (CPU work plus waiting for the GPU to finish), worst frame about 8.5ms, CPU work about 2.5ms. The average is inside the 8ms budget; the worst frame is about 0.5ms over.
  - Not yet seen at 120Hz, because this Mac has a 60Hz display.
  - Known perf follow-ups: text is re-laid out every frame (no layout cache yet), and each glyph run allocates a small `Vec`. Profile the GPU side (large blurred shadows, the full-window gradient) before M1's frame scheduling lands.
- **M1: The slick slice.** Done (2026-11-24).
  - New crates:
    - `rugkit-reactive`: Copy signals, memos, effects, owners and batching, with push-pull glitch-free propagation.
    - `rugkit-layout`: taffy behind rugkit types.
    - `rugkit-widgets`: retained tree, `Animated` springs, theme draft, `text`/`button`/`row`/`column`, `Ui`.
  - The shell now has pointer input, on-demand frames (an idle window draws nothing) and macOS Reduce Motion. Render gained `Transform`/`with_transform` and a text layout cache (fixes the M0 follow-up of re-laying out text every frame).
  - Tests: 16 reactive (incl. diamond, dynamic deps, disposal), 7 spring maths (analytic vs integrated, frame-rate independence, retargeting), 3 headless `Ui` interaction tests (hover/press/click, drag-off cancel, layout spring, Reduce Motion snap) and 3 layout tests.
  - Counter demo while animating, on the base M1 at 1438×1333 physical: 5.2ms average frame, 6.5ms worst. That's within the 8ms budget.
  - Known gaps carried forward:
    - ~~There's no way yet to wake the UI when a signal changes outside an input event (timers, async).~~ Fixed in M2 via `WakeHandle`.
    - ~~Children are static: no dynamic or keyed lists yet.~~ Resolved by `keyed` children in layout containers. Retained keys preserve widget identity and focus across reordering, while removed keys release their subtrees and owners.
    - ~~Hit-testing ignores scale/lift transforms.~~ Hit-testing now follows animated frames, scale, lift and scroll clipping.
    - ~~The theme is a fixed constant (reactive tokens are M3).~~ System light/dark + accent are now reactive in M2; full subtree token overrides arrive in M3.
- **M2: Platform plumbing.** Done (2026-11-26).
  - `rugkit-shell`:
    - `WakeHandle` (`EventLoopProxy`) so reactive effects, timers and async tasks wake an idle window.
    - Keyboard (`Key`, `Modifiers`), `ImeEvent` + `ImeState` cursor area sync, window focus, `Appearance` (light/dark + macOS `NSColor::controlAccentColor`), `WindowCommand::DragWindow` + macOS transparent fullsize titlebar, `clipboard` (`arboard`), native `MenuBar` (`muda`), and `A11yTree` / `A11yAction` bridged to `accesskit` + `accesskit_winit` (zero external types in public API).
  - `rugkit-render`: rounded `Painter::with_clip`, `text_x_for_byte` and `text_byte_for_x`.
  - `rugkit-reactive`: `Owner::root()` for thread-global signals (like system appearance).
  - `rugkit-widgets`:
    - Reactive `Theme::PLAYFUL_LIGHT` / `Theme::PLAYFUL_DARK` + system accent colour, animated on OS appearance change.
    - Keyboard focus traversal (`Tab` / `Shift+Tab`), animated focus rings, `Enter` / `Space` button activation, `.a11y_label(...)` and `.draggable()` modifiers.
    - `TextInput` (`text_input(signal)`) with SF Pro, caret/selection rendering, clipboard shortcuts (`⌘C`/`⌘X`/`⌘V`/`⌘A`), CJK IME preedit/commit + cursor rect reporting, and AccessKit `SetValue`/`ReplaceSelectedText`.
    - Public headless `Harness` that queries widgets by `Role` or label via `A11yTree` and drives pointer, keyboard, IME, AccessKit (VoiceOver), menu, appearance and isolated clipboard tests.
  - Counter demo updated with transparent titlebar, draggable header, native menu bar (`⌘=`/`⌘-`/`⌘0`), reactive dark/light + accent theme, and a `TextInput` note field. Measured on the base M1 while animating: ~0.62ms CPU, ~5.7ms average GPU (within the 8ms budget).
  - Tests: 17 reactive, 3 layout, 2 render, 14 widgets (including 4 new M2 headless harness tests covering VoiceOver/keyboard counter operation, CJK IME + clipboard in `TextInput`, animated appearance switching, and draggable titlebar + menu actions) + 16 doctests.
- **M3: Breadth.** Done (2026-11-26).
  - `rugkit-layout`: CSS Grid (`grid_columns`), `absolute_fill` overlays, `hidden` collapse, and RTL mirroring (`Direction::Rtl`).
  - `rugkit-render`: `Path` (including SVG `d` parsing), `ImageData`, `Painter::with_opacity`, `fill_path`, `stroke_path`, `stroke_line`, `draw_image`, and GPU `OffscreenRenderer` + `compare_rgba` for non-blocking pixel snapshot tests.
  - `rugkit-shell`: multi-window (`run_windows`, `WindowSpec`, `App::take_new_windows`), mouse wheel / trackpad `InputEvent::Scroll`, and expanded AccessKit roles (`Checkbox`, `Switch`, `Slider`, `RadioButton`, `ComboBox`, `Tab`, `TabList`, `Dialog`, `List`, `ScrollView`, `Image`, `Tooltip`) with checked & numeric state.
  - `rugkit-widgets`:
    - Typed token theming (`Theme`, `Radii`, `Spacing`, `TypeScale`) with reactive subtree overrides (`theme_scope`) and RTL scopes (`direction_scope`).
    - Full core widget set: `checkbox`, `toggle`, `slider`, `radio`, `select`, `scroll`, `virtual_list` (100k+ rows), `tabs`, `modal`, `popover`, `tooltip`, `image`, `grid`, `zstack`, multiline/disabled `text_input`, and bundled Lucide vector icons (`icon(IconName::...)`, behind default-on `icons` feature).
    - In-app `⌘⌥I` inspector (layout bounds overlay, slow-motion time scale, live Light/Dark & accent preset switching, focus & frame timing HUD).
    - Non-blocking offscreen pixel snapshot helper (`check_snapshot`).
  - `gallery` example (`cargo run --release --example gallery`) visually verified in both Light and Dark mode (`docs/screenshots/m3_gallery_light.png`, `docs/screenshots/m3_gallery_dark.png`).
  - Tests: 17 reactive, 5 layout, 2 render, 16 widgets (including full M3 controls/modal/tabs/slider/virtual-list test and offscreen GPU snapshot test) + 16 doctests.
- **M4: Table + Canvas.** Done (2026-11-27).
  - `rugkit-reactive`: `Tracker` for automatic signal dependency tracking inside custom draw closures.
  - `rugkit-widgets`:
    - Reactive `canvas(|p, rect| ...)` (`CanvasView`) that automatically re-runs when any signal read during draw changes, with canvas-local pointer/hover/click callbacks and `HitRegions<T>` hit-testing helper (rects & circles).
    - Capped `table(rows, columns)` (`Table<T>`, `Column<T>`, `CellAlign`, `SortDirection`, `SelectionMode`): fixed-height virtualised rows (smooth at 100k+), sticky header, cached column sort (`Asc`/`Desc`/`None`), interactive column resize via header dividers, single & multi-row selection (`⌘`-click, `Shift`-click, arrow keys with auto-scroll), and custom cell renderers.
  - `canvas_chart` example (`cargo run --release --example canvas_chart`): animated bar & trend-line charts switching between quarterly datasets with hover hit-testing, paired with a 100,000-row virtualised transactions table (`docs/screenshots/m4_canvas_table.png`).
  - Measured on the base M1 at 2048×1480 physical while simultaneously animating both charts and scrolling 100k rows: `~0.96ms` CPU, `~9.1ms` GPU (GPU shadow-blur cost at large window sizes remains a perf tuning item before M6's 8ms ProMotion gate).
  - Tests: 18 reactive (incl. `Tracker`), 5 layout, 2 render, 18 widgets (incl. reactive `Canvas` signal tracking + hit-testing and 100k-row `Table` sort/selection/scroll tests) + 16 doctests.
- **M5: Hot-reload.** Done (2026-11-27).
  - `rugkit-widgets`:
    - `Ui::new_reloadable(init_state, build_view)` / `rugkit::launch_reloadable` separates long-lived `state_owner` (signals) from view-scoped `view_owner`, rebuilding only the view tree on `subsecond` patches (behind optional `hot-reload` feature) or `Ui::reload_view()` while preserving all signal state.
    - Executor-agnostic `spawn(future)` and `resource(async { ... })` (`Resource<T, E>`, `ResourceState<T, E>`) backed by a small built-in worker thread pool (no `tokio`) delivering results back to the UI thread via `WakeHandle`.
  - `rugkit-cli` (`cargo-rugkit` binary): `cargo rugkit dev` delegates to `dx serve --hotpatch --features hot-reload` when `dioxus-cli` is installed, or runs a built-in `notify` file-watcher loop otherwise, plus `cargo rugkit info`.
  - Tests: 64 tests passing (incl. hot-reload state preservation, async `resource` delivery, and `rugkit-cli` arg parsing & path filtering) + `--features hot-reload` verified against `subsecond 0.8.0-alpha.3`.
- **M6: Flagship & release.** Feature implementation complete. The macOS developer preview is available from source. The 0.1 release still needs performance verification and owner publication.
  - Flagship personal finance app (`crates/rugkit/examples/finance.rs`, "Minty"): sidebar navigation, animated Canvas spending & cashflow charts with hit-testing, virtualised transactions Table with search/category filter/sort/resize/multi-select, interactive budget sliders & progress bars, Add Transaction form, Import JSON modal, local JSON persistence, transparent titlebar, Light/Dark & accent switching, and `⌘⌥I` inspector.
  - Second flagship app (`crates/rugkit/examples/studio.rs`, "Pulse Studio"): real-time 60/120fps `Canvas` 24-band FFT spectrum & layered Bézier oscilloscope with `HitRegions` hover readouts, interactive 4×8 step sequencer with spring-popping pads and live playhead, Synth & FX rack (`Slider`, `Radio`, `Toggle`, `Select`, `TextInput`), and Track Stems `Table` with custom mini-waveform cells (`docs/screenshots/flagship_studio.png`).
  - **Pivon on Bead** flagship (`crates/rugkit/examples/pivon.rs`) & 38-second 1080p 60fps launch motion video (`docs/demo/rugkit_launch.mp4` via `crates/rugkit/examples/render_promo.rs`): full Bead design language in Dark, Warm Stone Light, and AMOLED finishes; living notch island (Resting, Peek, Summon with in-place options, Thinking, Working, Approvals, Memory Review, Conversation stage) plus History & Settings windows with `?` hint tooltips and a warm low-register ambient score.
  - Additional examples include `todo.rs` (interactive Todo app), `keyed_tasks.rs` (editable tasks with key-preserving reordering), and `hello.rs` (minimal cold-start & binary-size benchmark).
  - mdBook guide (`book/`): 8 chapters covering Introduction, Signals, Views/Layout/Table/Canvas, Styling/Theming/RTL, Motion, Async/Resources, Testing/Accessibility, and Hot-Reload/Inspector — verified with `mdbook build book`.
  - Recorded flagship screenshot (`docs/screenshots/flagship_finance.png`) and walkthrough video (`docs/demo/flagship.mp4`) linked in `README.md`.
  - Initial performance verification (2026-11-27, base M1 Mac, `[profile.release]` with `lto = "thin"`, `strip = "symbols"`, `codegen-units = 1`, capped elevation blur radii):
    - **Hello-world release binary:** `7.9 MB` (target: `< 8 MB`) ✓
    - **Cold start to first frame:** `138.5–145.6 ms` warm OS cache (target: `< 250 ms`) ✓
    - **Flagship finance frame time:** `1.90 ms` CPU, `7.76 ms` GPU average (target: `< 8 ms`) ✓
    - **100k-row Table + 2 animated charts (`canvas_chart`):** `2.15 ms` CPU, `8.35 ms` GPU at 2048×1480 physical on base M1 (to be confirmed on ProMotion 120Hz hardware before 0.1 announcement).
  - Integrated preview verification (2026-12-01, base M1, 60 Hz, full-LTO release build):
    - **Hello-world release binary:** `7,272,464 bytes` (7.27 MB, target: `< 8 MB`) ✓
    - **Cold start to first frame:** `228.4 ms` on first launch of the freshly built executable, then `165.2 ms` and `154.9 ms` (target: `< 250 ms`) ✓ — achieved by deferring full system font discovery (`fontique::CollectionOptions { system_fonts: false }`) until a named family or missing-glyph fallback requires it, loading `SFNSRounded.ttf` directly and `SFNS.ttf`/`SFNSMono.ttf` lazily on first use.
    - **100k-row Table + 2 animated charts (`canvas_chart`, 15s dark autoplay):** `2.53–3.30 ms` CPU, `2.99–3.57 ms` GPU, `4.19–5.77 ms` worst frame (target: `< 8 ms`) ✓ — achieved via double-buffered Vello render targets (since reduced to one target with no frame-time change; see Memory, 2026-12-18), swapchain acquisition prior to frame sampling, non-blocking hardware `TIMESTAMP_QUERY` GPU timing (eliminating per-frame `device.poll(Wait)` pipeline stalls), native Vello `base_color` background clears, column-batched table clipping, stack-allocated glyph axis coords, and zero-clone tree traversal.
    - **Flagship `finance` demo (10s):** `2.29–2.89 ms` CPU, `3.04–3.84 ms` GPU, `5.42–6.63 ms` worst frame (target: `< 8 ms`) ✓
    - An external consumer harness verified multiline Return, modal keyboard isolation, and editing, reordering and deleting a focused keyed row through a confirmation dialog.
  - Remaining owner-only actions: ProMotion 120Hz hardware confirmation, setting `publish = true` and running `cargo publish` with crates.io credentials, and any GitHub org transfer/logo.
- **Memory and the reference music screen** (2026-12-18). Goal: rugkit within 95% of Slint on the Spinwave reference screen (`spinwave-ui-baseline/SPEC.md`), on the way to a ≤70 MB Spinwave port. Every fix is framework-wide; the example gets no special treatment.
  - **Root cause.** Upstream vello allocates fixed worst-case GPU scratch ("bump") buffers of about 165 MB per renderer, whatever is on screen, and its buffer pool never frees. The shell also kept two full-window render targets (2 × 16 MB at 2560×1600). On the base M1, `hello` idled at 208 MB and `finance` at 237 MB, almost all of it GPU memory.
  - **Changes, and why each is general:**
    - *Adaptive vello scratch buffers* (`vendor/`, see `vendor/README.md`): capacities follow what frames actually use, read back from the GPU without stalling (mapped in place on unified memory, so there's no per-frame copy). A frame that overflows is redrawn at once with bigger buffers. Every rugkit window benefits, and a busy window still grows to what it needs.
    - *Idle release* (`rugkit-shell`): one second after a window goes idle, its renderer shrinks the buffers to the busiest recent frame and frees its pool. Idle windows still draw nothing.
    - *One render target* (`rugkit-shell`): the second vello target made no measurable frame-time difference when bisected, so it's gone.
    - *Background image loading* (`rugkit::images`, `image(ImageRequest::file(..))`): JPEG and PNG files decode and downscale on the worker pool, at the size drawn, into a bounded LRU cache that shares one decoded copy. Any app that shows pictures needs this.
    - *Widgets any app needs:* `.clip()` on any view; `text(..).elide()` and `Painter::text_elided`; `Painter::draw_image_fit` with `ImageFit`; `ListScroll` and `.hover_background` for `virtual_list`; flat buttons with icons and label size and weight; music-control Lucide icons; file images that take a natural 64×64 size but stretch and fill `zstack` overlays; `App::frame_presented` for timing presented frames.
    - *Fonts* (owner decision 2026-12-18): `register_font` and `register_font_file` let apps use their own fonts, icon fonts included, by family name; registered files are memory-mapped and shared by every text system. System faces are now memory-mapped too, which takes SF Pro's 7.9 MB out of every app's heap. The default face is SF Pro instead of SF Pro Rounded. Text now gets automatic optical sizing (`opsz` set to the point size, as CoreText and CSS do); before, SF Pro rendered body text with its 28 pt display design. Text layout cache hits no longer allocate. Buttons gained `.leading(view)` and `.label_family(..)`. The reference screen now uses Slint's fonts (Roboto, Google Sans Flex, Material Symbols), as SPEC.md asks.
    - *Bugs fixed on the way:* a hidden window (minimised, covered, or the display asleep) spun the event loop at 100% CPU, because the shell asked for a new frame straight away whenever the system had no drawable for it; it now waits for the window to become visible (or retries after 100 ms on a timeout), and stays at 0%. This was the busy loop seen after the earlier scroll measurement, whose sample was taken as the display went to sleep. Also: a button's `.border()` was overwritten by its hover binding; the shuffle and repeat icons started later subpaths with relative moves.
  - **`music_library` example vs. Slint, same sitting** (base M1, display 1280×800 pt, `spinwave-ui-baseline/measure.sh`, 3 runs each: `results/rugkit-music-library-fonts-occlusion.txt` at 11:58, `results/slint-1.19-femtovg-recheck.txt` at 12:17; same fonts on both sides). Gates are the targets set from Slint's recorded baseline; today's Slint numbers are shown alongside.

    | Metric | Slint today | Gate | rugkit | |
    |---|---|---|---|---|
    | Idle footprint after 45 s | 120–121 MB | ≤129 MB | 82–84 MB | met |
    | Peak | 170–174 MB | ≤185 MB | 108–110 MB | met |
    | Footprint 20 s after scrolling | 120 MB | ≤142 MB | 101 MB | met |
    | Scroll (300 rows, 10 s) | 59.8 fps, worst 19.8 ms | ≥56.6 fps, worst ≤32 ms | 60.1 fps, worst 18.1 ms | met |
    | First frame | 346–352 ms (502 ms first launch) | ≤457 ms | 241–261 ms (482 ms first launch of a new binary) | met when warm; the first launch misses by 25 ms, as Slint's own does |
    | Idle | 0.0% CPU | no redraws or wakeups | 0.0% CPU when idle and 20 s after the scroll | met |
    | Binary | 18.9 MB | ≤19.9 MB | 8.0 MB (8,033,744 bytes) | met |

    Where rugkit's memory goes at idle: Malloc Small 27 MB (text, tree, decoded thumbnails), IOSurface 26 MB (window drawables), GPU 19 MB (render target and vello buffers). After scrolling, IOSurface rises to 39 MB: the system keeps a third drawable around.
  - **General apps, before → after** (same sitting, idle footprint after 45 s via `footprint`, `finance` frame times from `FINANCE_DEMO` with `FrameStats`):

    | App | Idle footprint | Peak | Frame times (CPU / GPU / worst) | Binary |
    |---|---|---|---|---|
    | `hello` | 207 → 39 MB | 220 → 51 MB | – | 7,255,952 → 7,338,752 bytes |
    | `finance` | 237 → 60 MB | 255 → 82 MB | 3.2–3.5 / 3.4–3.9 / 4.1–5.0 ms → 3.2–3.4 / 3.7–3.9 / 4.3–5.6 ms | 7,637,008 → 7,719,824 bytes |

    Frame times are unchanged within run-to-run noise (all at 60 fps, worst well under 8 ms).
  - **Not done, follow-ups.** The `docs/screenshots` images were not re-taken: they still show SF Pro Rounded. On this 800 pt-tall display the example windows (finance, gallery, m0, canvas_chart, studio) are taller than the screen, and the root view's centring wrapper then pushes their tops out of the window. That bug predates this work (the pre-change build does the same) and needs fixing, or a taller display, before new screenshots are useful. The reference screen still lacks text entry in the search pill, menus and images from URLs, and rugkit still has no Windows or Linux shell.
  - **Screen notes.** The screen's fixed-width parts need 1312 pt, so Slint opens a 1312 pt window that runs past the 1280 pt display; rugkit's window is clamped to 1280 and the last 32 pt are cut off instead. Both windows are also clamped to about 650 pt of content height by this display. Like Slint's, the screen uses Roboto, Google Sans Flex and Material Symbols, loaded at startup; Slint compiles them into its binary, rugkit memory-maps the files.
- **Ticking windows** (2026-12-19). Target: at most 100 MB and under 1% CPU, both idle and while redrawing once a second (a media app's progress bar). **A ticking window meets both, short jumps included** (80–82 MB at most, about 0.5% CPU, 2026-12-25; see *Lone frames* below). **Bursts don't meet the memory target:** `music_library` peaks at 131–145 MB while it scrolls through new images, and ticks at 89–101 MB afterwards, no less than before.
  - **Changes:**
    - *Release after a lone frame* (`rugkit-shell`; superseded by the lone frames below): a frame that followed at least 500 ms without frames freed the vello scratch buffers, and the render target too, as soon as it was presented. Idle windows free the target as well.
    - *Image atlas trimming* (`vendor/`): vello's image atlas doubled when a frame's images didn't fit and never shrank, and images that left the screen stayed in it. It now drops them and shrinks whenever scratch is released. Windowless test, 300 thumbnails once and then 30: GPU memory stayed at 70 MB before, returns to 9 MB now. Output is pixel-identical to a fresh renderer's.
    - *Third drawable* (`rugkit-shell`): after a burst of frames a window kept three drawables for as long as it ticked, because each tick uses the next in turn. A window now may hold a third one only while frames follow each other within 500 ms, and gives it back at the next lone frame or after a second of idling. Lowering the layer's limit freed it only right after the burst, not after a pause, so the shell also changes the surface size by one row and back. It does this before drawing, not just after presenting: in a real-window test, doing it right after presenting made Metal report 11 of 12 frames as dropped, and before drawing none (no blank frame either way).
    - *Shared compute passes* (`vendor/`): vello's consecutive dispatches now share one compute pass instead of opening one each, which made two Metal command buffers per dispatch. Metal resource lists go from 85 (4.0 MB) to 23 (1.0 MB) while ticking, and from 85–93 to 29 after a burst. Output is pixel-identical.
    - *Stable image identity* (`rugkit-render`): `ImageData` made a new GPU identity every frame, so every image on screen was uploaded again each frame and filled the atlas with copies. It now keeps one.
    - *`App::woken`* (`rugkit-shell`): runs on every `WakeHandle` wake and returns whether to draw, so a wake that changes nothing draws nothing. The default returns `true`, as before; `Ui` implements it. The tree also wakes the window once per frame rather than once per signal write.
    - *`tabular_numbers()`* on `Text` and `TextStyle`: with SF Pro's proportional digits, a ticking label changed width every second and the layout around it animated each time (6.5–10.5% CPU for a window with a single label; 1.2% with tabular digits).
    - `music_library --playing` reproduces the pattern. Its autoscroll timer now keeps to its 16 ms schedule (SPEC.md): sleeping 16 ms per step only ticked 53 times a second.
  - **Before → after** (base M1, 1280×800 pt window, foreground; "before" is the 2026-12-18 state):

    | App | State | Footprint | Peak | CPU over 20 s |
    |---|---|---|---|---|
    | `music_library` | idle | 68–70 → 53 MB | 87–89 → 82 MB | 0% |
    | `music_library --playing` | 1 Hz | 105–106 → 76 MB | 109 → 101 MB | 1.04–1.15 → 0.99% |
    | `music_library --playing --browsing` | 1 Hz, 26 s after a burst of new images | 119–132 → 97 MB (IOSurface 39 → 26 MB) | 139 → 142 MB | 1.12–1.13 → 0.97% |
    | Spinwave prototype (outside consumer) | idle | 78 → 46 MB | 105 → 75 MB | 0% |
    | Spinwave prototype | 1 Hz | 116 → 74 MB | 120 → 98 MB | 1.44 → 0.99% |
    | `hello` | idle | 39 → 32 MB | 51 → 44 MB | 0% |
    | `finance` | idle | 60 → 44 MB | 82 → 73 MB | 0% |

    "Before" for the `--browsing` row is the state without the third-drawable and shared-pass changes; the burst was measured once or twice per build. A tick can also be sampled while its scratch memory is in use, about 13 MB higher. The prototype's "before" was measured by its own session with another script and older prototype source, so it doesn't compare exactly. The `music_library` scroll is unchanged (60.0–60.1 fps, worst 18.5–18.7 → 18.2–18.5 ms), and `finance` holds 60 fps.
  - **`finance` frame times, and a doubt about `FrameStats`.** With shared passes `FrameStats` reports higher GPU times for `finance` (worst 3.7–6.6 → 5.7–7.6 ms, in either run order). Timed from the start of the frame until the GPU has finished, the frames are not slower: in two builds that differ only in this change, window averages were 6.4–10.4 → 5.8–9.6 ms and the worst frames 8.6–11.1 → 8.6–10.1 ms. A windowless test paced at 60 Hz agrees (median 6.3 → 5.0–5.3 ms, 38% fewer CPU instructions). The GPU timer therefore seems to under-report: its old readings nearly equal the CPU time, probably because nothing makes its end timestamp wait for the render. The GPU times recorded elsewhere in this file come from that timer and need re-checking once it's fixed.
  - **The release costs CPU.** In a same-sitting comparison a tick took 17.5 M instructions with it and 13.2 M before, about 0.1 point of CPU, for about 20 MB less. Shared compute passes win back about half (15.1 M). Keeping small pooled buffers didn't reduce that. CPU percentages also vary between sittings (0.6–1.3% for near-identical builds), as macOS picks cores and clock speeds; instruction counts repeat within a few percent.
  - **The floor.** A bare wgpu window that only clears and presents once a second uses 0.48% CPU (5.6 M instructions). rugkit's 0.5 points on top (2026-12-19; now about 2 M instructions) were split between layout and painting, vello and wgpu encoding, and Metal's queues. While ticking, two 13 MB drawables are the largest GPU share. During a burst a third one and the scratch buffers come on top, so a window passes 100 MB for that time (see the peaks).
  - **Partial redraw, tried and stopped** (2026-12-20). A prototype drew only the damaged area (the 1000×88 pt player bar) into a small texture and copied it into a kept render target. Drawing less saves almost nothing, because vello's CPU cost per render is about 3 M instructions whatever the area. Instructions per tick of the `music_library` screen:

    | Variant | Windowless | Real window | Footprint between ticks (window) |
    |---|---|---|---|
    | Then: free target and scratch after a lone frame | 11.5 M | 15.0 M | 77 MB |
    | Keep the target, redraw everything | 7.2 M | 11.5 M | 98–99 MB (106–113 after a burst) |
    | Keep the target, redraw the damaged area | 6.6 M | not measured | not measured |
    | Keep target and scratch, redraw everything | 4.1 M | 9.2 M | 98–99 MB |
    | Keep target and the area's small scratch, redraw the area | 4.2–4.3 M | not measured | not measured |

    The prototype still painted the whole tree; skipping that could save at most another 1.1 M. Nearly all of the gain comes from not allocating the 15 MB target for every tick, and keeping it costs more memory than the 100 MB target leaves. Marking it purgeable doesn't help: macOS still counts it. GPU time and energy weren't measured.
  - **Lone frames** (2026-12-25). A lone frame is a window's first, or one that comes at least 500 ms after the last. Changes:
    - *No target* (`rugkit-shell`, `vendor/`): lone frames are drawn straight into the window's surface, which vello can write in its BGRA format. Nothing older can stand in for a frame that overflows there, so vello waits for the GPU and redraws until it fits, before presenting. Where surfaces can't be written that way, the target is used as before.
    - *Fitted scratch* (`vendor/`): after a lone frame the buffers it used are kept for three seconds and the rest is freed. The target of a burst goes after 500 ms, when no frame can use it any more.
    - *Reuse between frames* (`vendor/`): upload buffers, bind groups and the gradient texture.
    - *No layout for equal measurements* (`rugkit-widgets`): text that changed but answers everything layout asked about it as before doesn't start a layout.

    Before → after in a real window (base M1, release builds, 1280×800 pt asked for). Medians, with the lowest and highest run in brackets. Runs that overlapped a build, lost the front or saw input were discarded. "After" pools successive builds of this work, one of them a dropped attempt, that differ in when they release memory and, last, in not shrinking buffers twice. The last one was measured once per ticking row and fell inside these ranges; the idle `finance` and `hello` rows come from earlier ones only.

    | App | State | Runs | Instructions/s | CPU | Footprint | Peak |
    |---|---|---|---|---|---|---|
    | `music_library --playing` | 1 Hz | 8, 8 | 15.7 M (14.8–15.8) → 7.6 M (7.2–7.6) | 0.82–0.90 → 0.48–0.56% | 77–79 MB, jumps to 90–92 → 79–81 MB, no jumps | 102–104 → 80–82 MB |
    | `music_library --playing --browsing` | 1 Hz, 40 s after start | 5, 9 | 14.9 M (14.9–18.1) → 7.1 M (3.7–7.5) | 0.83–0.91 → 0.38–0.55% | 87–97 MB, jumps to 100–110 → 89–101 MB, no jumps | 142–147 → 131–145 MB |
    | `music_library` | idle | 4, 5 | 0 | 0% | 52–54 → 53–54 MB | 81–83 → 67 MB |
    | `finance`, `FINANCE_DEMO` | 60 fps | 4, 5 | 377 M (375–380) → 329 M (324–335) | 24.7–25.0 → 21.6–22.5% | 102–105 → 102–103 MB | 105–135 → 104–134 MB |
    | `finance` / `hello` | idle | 2, 2 | 0 | 0% | 44 / 33 MB, unchanged | 74 / 44 → 60 / 40 MB |

    CPU percentages depend on the cores macOS picks: a discarded run with nearly all its time on performance cores read 0.41% on the old build. Instruction counts are steadier, but not after a burst. GPU time fell from 4.3 to 2.9 ms per second while ticking; for the animated `finance` macOS counts 8–10% more (213–214 → 230–235 ms), and why isn't known. Screenshots after the first frame, after hiding and after resizing differ from the old build's by at most 1 of 255 per channel.
  - **Costs and limits of lone frames.** An animation that starts after a pause waits for the GPU twice: for its first frame, drawn into the surface, and for the second, the first into a new target. A second frame within 500 ms of the first goes through a target as well, so a window whose images finish loading right after its first frame starts higher. With the image fix of `general-gaps` merged, 23 of 26 starts peaked at 94–97 MB and three at 113–118 MB (`main`: 102–104 MB), cause unknown. That build ticks at 92–102 MB after the scrolling, and one of its five such runs took 14.3 M instructions per second instead of about 7.2 M, unexplained. A window that updates less often than every three seconds frees and allocates its buffers for every update, as before this work; that case is only tested without a window.
  - **For other apps:** `TextStyle` has a new public field, so code that builds it as a struct literal must set it. `ImageData` equality now means the same size and pixels, and its `Debug` prints only the size. Lone frames, and the first frame of a burst after one or after an idle spell, wait for the GPU (a checked render).

- **Gaps found by using rugkit** (2026-12-21). Each fix has a test that fails without it.
  - *Looks:* elevated surfaces cast `Theme::shadow`, dark in both modes, instead of the ink colour, which glowed in dark mode. A background, border, elevation, shadow tint or scale set on a button or text field survives its hover, press and focus styling. `text()` honours padding, `text_input()` has `family()`, `Button::tint()` can be reactive, and `.fill_height()` works on any widget, canvases and lists included.
  - *Accessibility:* a button is named by its label, not by its leading icon's text, and `.a11y_hidden()` leaves decoration out.
  - *Input:* `virtual_list` reports presses of any button with the position in the row and window (`on_row_press`). `.on_context_menu()` on any widget, with `context_menu` and `popover_at` floating at a point. `FocusHandle` moves focus from code.
  - *Closing:* `App::closing` and `Ui::on_closing` run once when a window closes, also when the Dock quits the app.
  - *Painting:* signals read by painters that aren't widgets (list rows, table cells) are tracked, so a change redraws an idle window. The same goes for images: one that finished decoding never appeared in an idle window, because the wake didn't ask for a frame. Now that a finished image does, images on screen no longer count against the cache limit; otherwise more of them than fit would evict and reload each other forever.
  - *For other apps:* `Theme` has a new public field, `shadow`, and `Role` has `Menu` and `MenuItem`, so code that builds a `Theme` field by field or matches every `Role` must be updated.

## Open questions
- A logo, and whether to move the repo to a GitHub organisation.
- The actual design tokens of the bold/playful language (palette, radii, spring presets), worked out visually during M1.
- Whether to ask the dormant owner of `rugs` on crates.io to transfer the name, for a possible later rename.

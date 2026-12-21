# Styling, Theming & RTL

rugkit ships a bold, playful signature design language in both Light and Dark modes (`Theme::PLAYFUL_LIGHT` and `Theme::PLAYFUL_DARK`), following macOS system appearance and accent colour automatically.

## Typed Design Tokens

`Theme` is a typed Rust struct containing:

- **Colours:** `background`, `surface`, `surface_raised`, `ink`, `ink_soft`, `accent`, `positive`, `negative`, `warning`, `border`, `shadow` (what elevated surfaces cast; dark in both modes)
- **Scales:** `radii` (`sm`, `md`, `lg`, `pill`), `spacing` (`xs`..`xl`), `type_scale` (`caption`, `body`, `heading`, `title`)
- **Springs:** `layout_spring`, `color_spring`

Reading `theme()` inside a reactive closure subscribes to OS light/dark and accent changes so every colour animates smoothly.

## Subtree Theme Overrides

Wrap any subtree in `theme_scope` to override tokens locally:

```rust
theme_scope(
    |t| t.with_accent(Color::from_hex(0xFF5A5F)),
    column((
        button("Coral Accent"),
        checkbox(checked).label("Inherits coral"),
    )),
)
```

## Typography & Fonts

All text uses the system UI face by default: SF Pro on macOS, at any weight from 100 to 900. rugkit bundles no fonts. Fonts with an optical-size axis, SF Pro among them, automatically use the design drawn for each point size, as macOS does: open, loosely spaced letters for small text, tighter ones for headings. `FontFamily::UiRounded` (SF Pro Rounded) and `FontFamily::Monospace` are there when you want them:

```rust
text("Total").weight(FontWeight::SEMIBOLD)              // SF Pro
text("12:45").family(FontFamily::Monospace)              // SF Mono
```

Text that shows changing numbers, such as a clock, a playback time or a counter, should use same-width digits. Otherwise each change can resize the text, and what's laid out around it moves with a spring animation every time:

```rust
text(move || format!("{}:{:02}", secs.get() / 60, secs.get() % 60)).tabular_numbers()
```

To use your own fonts, register the files once at startup, then name the family:

```rust
use rugkit::{register_font, register_font_file};

// From a file: memory-mapped, so only the parts in use take up RAM.
register_font_file("assets/fonts/Inter.ttf")?;
// Or from bytes compiled into the binary (shared, never copied).
register_font(include_bytes!("../assets/fonts/Inter-Display.ttf").as_slice())?;

text("Welcome").family(FontFamily::Named("Inter".into()))
```

Both return the family names they found, and fail with `FontError` if the data isn't a font. Registered families resolve without scanning the system's fonts; characters a font lacks fall back to system fonts. Icon fonts that work through ligatures (such as Material Symbols) work too: `text("play_arrow").family(FontFamily::Named("Material Symbols Rounded".into()))` draws the play icon. Buttons take `.label_family(...)` for their label and `.leading(view)` for an icon or any other view before it.

## Per-Instance Modifiers

Every widget shares builder modifiers: `.width(...)`, `.height(...)`, `.fill_width()`, `.fill_height()`, `.grow(...)`, `.padding(...)`, `.background(...)`, `.radius(...)`, `.border(w, color)`, `.elevation(...)`, `.shadow_tint(...)`, `.scale(...)`, `.opacity(...)`, `.visible(...)`, `.a11y_label(...)`, `.a11y_hidden()`, `.focus_handle(...)`, `.on_context_menu(...)`, `.draggable()`. A background, border, elevation, shadow tint or scale you set on a button or text field replaces its own hover, press and focus styling of that property; the rest keeps reacting.

## RTL Layout Mirroring

Use `direction_scope(Direction::Rtl, child)` or `.direction(Direction::Rtl)` on containers to mirror horizontal `row` child ordering and left/right padding automatically.

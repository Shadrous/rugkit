# Views, Layout, Table & Canvas

Views in rugkit are plain Rust builder chains that implement `View`. They are built **once** into a retained tree; reactive setters take closures (`impl IntoProp<T>`) that bind fine-grained effects directly to the node.

## Layout Containers

- `row((a, b, c)).gap(12.0)` — horizontal flexbox (automatically mirrors in RTL).
- `column((a, b, c)).gap(12.0)` — vertical flexbox.
- `.fill_width()`, `.fill_height()` and `.grow(1.0)` on any child make it fill its parent or take the space left over. For `.fill_height()` the parent needs a height of its own, or one that fills or grows into *its* parent.
- `grid(3, (...)).gap(14.0)` — equal-column CSS Grid.
- `zstack((base, overlay))` — stacked layers (used for modals and badges). The first child sizes the stack; later children fill it.
- `scroll(child).height(400.0)` — clipped scroll viewport with spring scrolling.
- `virtual_list(100_000, 32.0, |p, i, rect| ...)` — fixed-height virtualised list.

## Reactive keyed children

Use `keyed(items, key, view)` inside a `column`, `row`, `grid`, or `zstack` when the collection changes over time. Return a stable ID from `key`. Each ID keeps the same view, focus, selection, and local signals as it moves. Removing an ID disposes its view and its local signals. If multiple items share an ID, the first item is used.

The row builder receives a signal with the latest item value. Read the current value in reactive properties and update the source collection by ID when a widget commits an edit. This editable row stores its text draft locally and updates the model on Return.

```rust
use rugkit::prelude::*;

let tasks = signal(vec![(1, String::from("Outline")), (2, String::from("Review"))]);
let list = column(keyed(
    move || tasks.get(),
    |task| task.0,
    move |task| {
        let (id, title) = task.get_untracked();
        let draft = signal(title);
        row((
            text(move || task.with(|(_, title)| title.clone())),
            text_input(draft).on_submit(move |title| {
                tasks.update(|items| {
                    if let Some(item) = items.iter_mut().find(|item| item.0 == id) {
                        item.1 = title;
                    }
                });
            }),
        )).gap(12.0)
    },
)).gap(8.0);
```

Run `cargo run --release --example keyed_tasks` to try editing, inserting, removing, and reordering tasks. Use `virtual_list` or `table` when a collection needs fixed-height virtualisation.

## Core Widgets

- `text`, `button`, `text_input` (single-line & `.multiline()`, with CJK IME & clipboard)
- `checkbox`, `toggle`, `slider`, `radio`, `select`, `tabs`
- `modal`, `popover`, `popover_at`, `context_menu`, `tooltip`, `image`, `icon(IconName::...)`

Buttons are primary (accent fill with gloss and glow) by default. `.secondary()` gives a surface fill with a soft shadow, and `.flat()` a plain fill with no shadow, gloss or border, which suits toolbars and media controls. `.tint(color)` sets the fill (static or reactive), `.icon(IconName::Play, 24.0)` adds a leading icon (`button("")` with an icon is icon-only), `.leading(view)` puts any view before the label, and `.label_size(18.0)`, `.label_weight(...)` and `.label_color(...)` style the label.

## Text editing and dialogs

Use `text_input(value).multiline()` to edit plain text across multiple lines. Enter inserts a
line break, Up and Down move between lines, and Home and End move within the current line.
The viewport follows the caret as you type or navigate. Clipboard and IME input work across
lines. Set `.on_submit(...)` to handle Command+Enter in multiline mode or Enter in a single-line
field.

Place `modal(open, content)` over the page in a `zstack`. Opening the dialog focuses its first
enabled control, or the dialog itself if it has no focusable controls. While open, only the dialog
responds to keyboard focus, accessibility actions, and pointer input. Escape or a click on the
backdrop closes it and returns focus to the previous control when it is still available.
Use `.a11y_label(...)` to name the dialog for screen readers.

## Moving focus from code

Give a widget a `FocusHandle` to focus it from anywhere, for example from a Find menu item with the
shortcut `⌘F`:

```rust
let search = FocusHandle::new();
let field = search.clone();
let ui = Ui::new(move || text_input(query).placeholder("Search").focus_handle(&field))
    .on_menu_action(move |id| {
        if id == "find" {
            search.focus_and_select(); // typing replaces the old query
        }
    });
```

`focus()` leaves the caret where it was, `blur()` gives focus up, and `is_focused()` is reactive.
A widget that's disabled, hidden or behind an open dialog doesn't take focus.

## Context menus and popovers at a point

`context_menu(at, items)` floats a menu over the page at the point in the signal `at`, and
`popover_at(at, content)` does the same with any view. Put them in a `zstack` over the page and set
`at` from `.on_context_menu(|point| ...)`, which every widget has. The innermost widget with a
handler gets the press.

```rust
let at = signal(None);
zstack((
    page().on_context_menu(move |point| at.set(Some(point))),
    context_menu(
        at,
        vec![
            context_item("Rename").on_click(rename),
            context_separator(),
            context_item("Delete").destructive().disabled(move || locked.get()).on_click(delete),
        ],
    ),
))
```

Both stay inside the window, opening up or to the left where there's no room. A press elsewhere or
Escape closes them (and sets `at` to `None`), and focus returns to where it was. Arrow keys, Home
and End move through a menu, Enter or Space chooses, and screen readers see a menu with its items.
Modifiers such as `.width(...)` apply to the card. For menus on list rows, see
[Virtualised lists](#virtualised-lists).

## Clipping and elided text

`.clip()` on any view clips its content and children to its rounded frame, so a card with `.radius(28.0).clip()` rounds whatever is inside it (images, lists, overlays). Pointer input outside the frame doesn't reach clipped children.

`text(...).elide()` keeps text on one line and cuts it short with `…` when it's wider than its frame. In a custom painter, `p.text_elided(text, origin, max_width, &style)` does the same, and `p.elide(text, max_width, &style)` returns the shortened string.

## Images

`image(source)` shows decoded pixels (`ImageData`) or, with the default `images` feature, a JPEG or PNG file:

```rust
use rugkit::images::ImageRequest;
use rugkit::prelude::*;

image(ImageRequest::file("covers/cover07.jpg"))
    .fit(ImageFit::Cover) // or Contain, Fill
    .placeholder(Color::rgb8(0x33, 0x36, 0x3d))
    .width(56.0)
    .height(56.0)
    .radius(14.0)
```

A file image never blocks the UI thread. It decodes on rugkit's worker pool at the size it's drawn at (layout size × display scale), shows its placeholder colour until it's ready, and shares one decoded copy with every other image of the same file, size and fit. Its natural size is 64×64; set a size, let its container stretch it, or put it in a `zstack` to fill a pane. See [Async & Resources](async.md#image-loading) for the cache.

## Virtualised lists

`virtual_list(count, row_height, |p, i, rect| ...)` paints only the visible rows, straight into the frame, so 300 rows and a million cost the same. Each row is drawn with the `Painter`: text, `text_elided`, `draw_image_fit`, fills.

```rust
let scroll = ListScroll::new();
virtual_list(songs.len(), 72.0, move |p, i, rect| { /* draw row i */ })
    .hover_background(Color::rgb8(0x28, 0x2a, 0x2f))
    .on_row_click(move |i| play(i))
    .scroll_position(scroll.clone());

// Elsewhere: jump to the middle of the list.
scroll.scroll_to_fraction(0.5);
```

`.hover_background(color)` fills the row under the pointer before the row is drawn. `.on_row_click(|index| ...)` reports the row a primary click pressed and released on, counting scrolled rows; clicks below the last row are ignored. `.scroll_position(ListScroll)` shares the scroll offset so code can read it (`offset()`, which is reactive) or set it (`set_offset`, `scroll_to_fraction`).

For anything beyond choosing a row, `.on_row_press(|press| ...)` reports every button as it goes down, with the modifier keys, the position within the row (and the row's size, to tell which column or drawn button was hit) and the position in the window, ready for a context menu:

```rust
virtual_list(songs.len(), 72.0, draw_row).on_row_press(move |press| {
    if press.button == PointerButton::Secondary {
        chosen.set(press.index);
        menu_at.set(Some(press.window_position));
    }
})
```

The list also scrolls with the wheel, trackpad and arrow keys. To show thumbnails in rows, call `rugkit::images::load_image` from the row painter; it returns at once, and the window redraws when the image is ready.

Signals and memos read while a row is painted are tracked, as in a [`canvas`](#reactive-canvas): when one changes, the window draws the visible rows again. Table cells work the same way. Painters only read signals. Writing one from a painter panics if anything on screen depends on it.

## Virtualised `Table`

`table(rows, columns)` handles 100k+ fixed-height rows smoothly with sticky headers, cached column sorting, interactive column resizing, single and multi-row selection (`⌘`-click, `Shift`-click, arrow keys), and custom cell renderers:

```rust
let cols = vec![
    Column::text("merchant", "Merchant", 220.0, |r: &Tx| r.merchant.clone())
        .sort_by(|a, b| a.merchant.cmp(&b.merchant)),
    Column::custom("amount", "Amount", 140.0, |p, r: &Tx, rect, _| {
        // Draw custom badges, sparklines, or right-aligned currency
    })
    .align(CellAlign::End),
];
table(rows, cols).selection_mode(SelectionMode::Multiple)
```

## Reactive `Canvas`

`canvas(|p, rect| { ... })` gives you direct access to rugkit's `Painter` (paths, fills, strokes, gradients, text, images, clipping, opacity). Any `Signal` or `Memo` read inside the draw closure is automatically tracked via `Tracker`, so the canvas redraws whenever your data changes. Pair it with `HitRegions<T>` for effortless chart hover and click hit-testing. A canvas is 320×200 by default; `.width(...)`, `.height(...)`, `.fill_width()`, `.fill_height()` and `.grow(...)` change that.

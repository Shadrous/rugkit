//! Tests of styling, accessibility and layout details, by what ends up on screen where that's
//! what matters.

use rugkit_reactive::{Signal, signal};
use rugkit_render::{Color, FontFamily, OffscreenRenderer, Point, Rect, Size};
use rugkit_shell::{App, Appearance, ColorScheme, InputEvent, Key, PointerButton, Role};

use crate::tree::{Content, NodeId};
use crate::{
    Align, FocusHandle, Harness, RowPress, View, button, canvas, column, context_item,
    context_menu, context_separator, modal, popover_at, row, text, text_input, virtual_list,
    zstack,
};

/// The pixels of a harness's window at one physical pixel per logical pixel.
struct Pixels {
    width: usize,
    rgba: Vec<u8>,
}

impl Pixels {
    /// `None` on machines without a GPU.
    fn of(h: &mut Harness, background: Color) -> Option<Self> {
        h.scale = 1.0;
        h.settle();
        let mut renderer = OffscreenRenderer::new().ok()?;
        let (w, _, rgba) = h.render_offscreen(&mut renderer, background).ok()?;
        Some(Self {
            width: w as usize,
            rgba,
        })
    }

    fn luma(&self, x: usize, y: usize) -> f64 {
        let i = (y * self.width + x) * 4;
        let [r, g, b] = [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2]].map(f64::from);
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// The first and last column and row with ink darker than `limit`.
    fn ink_bounds(&self, limit: f64) -> Option<(usize, usize, usize, usize)> {
        let height = self.rgba.len() / 4 / self.width;
        let mut bounds: Option<(usize, usize, usize, usize)> = None;
        for y in 0..height {
            for x in 0..self.width {
                if self.luma(x, y) < limit {
                    let (x0, y0, x1, y1) = bounds.unwrap_or((x, y, x, y));
                    bounds = Some((x0.min(x), y0.min(y), x1.max(x), y1.max(y)));
                }
            }
        }
        bounds
    }
}

fn node_where(h: &Harness, f: impl Fn(&Content) -> bool) -> NodeId {
    h.ui.tree.with(|t| {
        t.nodes
            .iter()
            .find_map(|(id, n)| f(&n.content).then_some(id))
            .expect("node")
    })
}

fn target_background(h: &Harness, id: NodeId) -> Color {
    h.ui.tree.with(|t| t.nodes[id].visual.background.target())
}

#[test]
fn shadows_darken_what_they_fall_on_in_light_and_dark_mode() {
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let mut h = Harness::with_size(Size::new(200.0, 200.0), || {
            column(())
                .width(80.0)
                .height(80.0)
                .background(|| crate::theme().surface)
                .elevation(8.0)
        });
        h.set_appearance(Appearance::new(scheme, None));
        let Some(pixels) = Pixels::of(&mut h, Color::WHITE) else {
            return;
        };
        let page = pixels.luma(2, 2);
        let below = pixels.luma(100, 148);
        assert!(
            below < page,
            "{scheme:?}: {below} under the card, {page} beside it"
        );
        for y in 0..200 {
            for x in (0..200).filter(|x| !(59..=140).contains(x)) {
                let here = pixels.luma(x, y);
                assert!(here <= page + 0.5, "{scheme:?}: glow of {here} at {x}, {y}");
            }
        }
    }
    crate::set_appearance(Appearance::default());
}

#[test]
fn a_button_is_named_by_its_label_not_by_its_leading_icon() {
    let mut h = Harness::new(|| {
        row((
            button("Play").leading(text("play_arrow")),
            button("").leading(text("shuffle")).a11y_label("Shuffle"),
        ))
    });
    let labels: Vec<_> = h
        .by_role(Role::Button)
        .into_iter()
        .map(|n| n.label)
        .collect();
    assert_eq!(labels, [Some("Play".into()), Some("Shuffle".into())]);
}

#[test]
fn hidden_text_is_left_out_of_accessibility_with_its_children() {
    let mut h = Harness::new(|| {
        column((
            text("chevron_right").a11y_hidden(),
            text("Title"),
            row((text("divider"), text("another"))).a11y_hidden(),
        ))
    });
    let labels: Vec<_> = h
        .by_role(Role::Label)
        .into_iter()
        .map(|n| n.label)
        .collect();
    assert_eq!(labels, [Some("Title".into())]);
}

#[test]
fn colours_the_caller_sets_survive_hover_press_and_focus() {
    let mine = Color::from_hex(0x336699);
    let value = signal(String::new());
    let mut h = Harness::with_size(Size::new(400.0, 200.0), move || {
        column((
            text_input(value).background(mine).elevation(0.0),
            button("Go").background(mine).elevation(0.0),
        ))
        .gap(20.0)
    });
    h.settle();
    let input = node_where(&h, |c| matches!(c, Content::TextInput(_)));
    let go = h.find(Role::Button, "Go").unwrap();
    let field = h.by_role(Role::TextInput).remove(0);
    for (node, id) in [(field, input), (go.clone(), NodeId::from_a11y(go.id))] {
        let center = node.bounds.center();
        h.send(InputEvent::PointerMove(center));
        h.settle();
        assert_eq!(target_background(&h, id), mine, "hovered");
        h.click_point(center);
        h.settle();
        assert_eq!(target_background(&h, id), mine, "focused");
        let elevation = h.ui.tree.with(|t| t.nodes[id].visual.elevation.target());
        assert_eq!(elevation, 0.0);
    }
}

#[test]
fn a_fields_own_styling_still_reacts_without_overrides() {
    let value = signal(String::new());
    let mut h = Harness::new(move || text_input(value));
    h.settle();
    let input = node_where(&h, |c| matches!(c, Content::TextInput(_)));
    let resting = target_background(&h, input);
    let center = h.by_role(Role::TextInput)[0].bounds.center();
    h.click_point(center);
    h.settle();
    assert_ne!(target_background(&h, input), resting);
}

#[test]
fn padding_moves_text_in_and_wraps_it_in_what_is_left() {
    let ink = |view: Box<dyn FnOnce() -> crate::AnyView>| {
        let mut h = Harness::with_size(Size::new(300.0, 300.0), move || {
            let view = view();
            column((view,))
                .align(crate::Align::Start)
                .width(300.0)
                .height(300.0)
        });
        Pixels::of(&mut h, Color::WHITE).map(|p| p.ink_bounds(120.0).expect("some text"))
    };
    let words = "Words that wrap onto several lines when there is little room";
    let plain = || text("Hi").color(Color::BLACK);
    let Some(bare) = ink(Box::new(move || plain().into_any())) else {
        return;
    };
    let padded = ink(Box::new(move || plain().padding((30.0, 50.0)).into_any())).unwrap();
    assert_eq!((padded.0 - bare.0, padded.1 - bare.1), (50, 30));

    // 200 wide with 60 on either side leaves 80 for the text.
    let narrow = move || text(words).color(Color::BLACK).width(200.0);
    let boxed = ink(Box::new(move || narrow().padding((10.0, 60.0)).into_any())).unwrap();
    assert!(
        boxed.0 >= 60 && boxed.2 < 141,
        "{boxed:?} leaves its padding"
    );
    let same = ink(Box::new(move || {
        text(words).color(Color::BLACK).width(80.0).into_any()
    }))
    .unwrap();
    assert_eq!(
        boxed.3 - boxed.1,
        same.3 - same.1,
        "wraps as 80 wide text does"
    );
}

#[test]
fn padded_text_takes_room_for_every_line_it_wraps_onto() {
    let mut h = Harness::with_size(Size::new(400.0, 400.0), || {
        column((
            text("Words that wrap onto several lines when there is little room")
                .width(200.0)
                .padding((10.0, 60.0)),
            text("Words that wrap onto several lines when there is little room").width(80.0),
        ))
    });
    h.settle();
    let labels = h.by_role(Role::Label);
    let heights: Vec<_> = labels.iter().map(|n| n.bounds.height()).collect();
    assert_eq!(heights[0], heights[1] + 20.0);
}

#[test]
fn a_reactive_tint_recolours_a_button() {
    let (red, blue) = (Color::from_hex(0xFF0000), Color::from_hex(0x0000FF));
    let tint = signal(red);
    let mut h = Harness::new(move || {
        row((
            button("Solid").tint(move || tint.get()),
            button("Flat").flat().tint(move || tint.get()),
            button("Fixed").tint(red),
        ))
    });
    h.settle();
    let ids = ["Solid", "Flat", "Fixed"]
        .map(|name| NodeId::from_a11y(h.find(Role::Button, name).unwrap().id));
    assert_eq!(ids.map(|id| target_background(&h, id)), [red; 3]);
    tint.set(blue);
    h.settle();
    assert_eq!(ids.map(|id| target_background(&h, id)), [blue, blue, red]);
}

#[test]
fn a_field_uses_the_family_it_is_given() {
    let value = signal(String::from("illicit"));
    let width = |family: Option<FontFamily>| {
        let mut h = Harness::new(move || {
            let field = text_input(value);
            match family {
                Some(f) => field.family(f),
                None => field,
            }
        });
        h.settle();
        let center = h.by_role(Role::TextInput)[0].bounds.center();
        h.click_point(Point::new(center.x + 100.0, center.y));
        h.settle();
        // The caret sits after the text.
        h.ime_state().unwrap().cursor_rect.unwrap().x0
    };
    let monospace = width(Some(FontFamily::Monospace));
    assert!(
        monospace > width(None) + 5.0,
        "narrow letters are wider in monospace"
    );
}

// ---- Filling the parent's height ---------------------------------------------------------

#[test]
fn canvases_and_lists_fill_their_parents_height() {
    let mut h = Harness::with_size(Size::new(600.0, 400.0), || {
        column((
            text("Header").height(40.0),
            row((
                canvas(|_, _| {})
                    .width(100.0)
                    .fill_height()
                    .a11y_label("canvas"),
                virtual_list(9, 20.0, |_, _, _| {})
                    .fill_height()
                    .a11y_label("list"),
                canvas(|_, _| {}).width(100.0).a11y_label("as before"),
            ))
            .fill_width()
            .grow(1.0),
        ))
        .fill_width()
        .fill_height()
    });
    h.settle();
    let height = |h: &mut Harness, name: &str| h.by_label(name).unwrap().bounds.height();
    assert_eq!(height(&mut h, "canvas"), 360.0);
    assert_eq!(height(&mut h, "list"), 360.0);
    assert_eq!(height(&mut h, "as before"), 200.0);
}

// ---- Focus from code ---------------------------------------------------------------------

#[test]
fn code_moves_focus_to_a_field_and_away() {
    let (name, search) = (FocusHandle::new(), FocusHandle::new());
    let (a, b) = (signal(String::new()), signal(String::from("old")));
    let handles = (name.clone(), search.clone());
    let mut h = Harness::new(move || {
        column((
            text_input(a).focus_handle(&handles.0),
            text_input(b).focus_handle(&handles.1),
        ))
    });
    assert!(h.focused().is_none());
    name.focus();
    assert!(h.wants_frame(), "the new focus ring needs drawing");
    h.settle();
    assert!(name.is_focused() && !search.is_focused());

    // As a Find shortcut does: the old query is replaced by what's typed next.
    search.focus_and_select();
    h.type_text("new");
    assert!(search.is_focused() && !name.is_focused());
    assert_eq!(b.get(), "new");

    search.blur();
    h.settle();
    assert!(h.focused().is_none() && !search.is_focused());
    name.blur();
    h.settle();
    assert!(!h.wants_frame());
}

#[test]
fn focus_asked_for_before_the_window_opens_is_there_when_it_does() {
    let handle = FocusHandle::new();
    handle.focus();
    let value = signal(String::new());
    let field = handle.clone();
    let mut h = Harness::new(move || text_input(value).focus_handle(&field));
    h.type_text("x");
    assert_eq!(value.get(), "x");
    assert!(handle.is_focused());
}

#[test]
fn code_cannot_focus_what_the_user_cannot() {
    let (behind, off) = (FocusHandle::new(), FocusHandle::new());
    let open = signal(false);
    let value = signal(String::new());
    let handles = (behind.clone(), off.clone());
    let mut h = Harness::new(move || {
        zstack((
            column((
                text_input(value).focus_handle(&handles.0),
                button("Off").disabled(true).focus_handle(&handles.1),
            )),
            modal(open, button("OK")),
        ))
    });
    off.focus();
    h.settle();
    assert!(!off.is_focused());
    open.set(true);
    h.settle();
    behind.focus();
    h.settle();
    assert!(!behind.is_focused(), "an open dialog keeps focus");
    assert_eq!(h.focused().unwrap().label.as_deref(), Some("OK"));
}

#[test]
fn a_handle_outlives_its_widget() {
    let handle = FocusHandle::new();
    let value = signal(String::new());
    let field = handle.clone();
    let mut h = Harness::new(move || text_input(value).focus_handle(&field));
    handle.focus();
    h.settle();
    assert!(handle.is_focused());
    drop(h);
    assert!(!handle.is_focused());
    handle.focus();
}

// ---- Closing -----------------------------------------------------------------------------

#[test]
fn closing_runs_its_handler_once() {
    let saved = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = saved.clone();
    let mut ui = crate::Ui::new(|| text("Hi")).on_closing(move || count.set(count.get() + 1));
    ui.closing();
    ui.closing();
    assert_eq!(saved.get(), 1);
}

// ---- Rows --------------------------------------------------------------------------------

fn press(h: &mut Harness, at: Point, button: PointerButton) {
    h.send(InputEvent::PointerMove(at));
    h.send(InputEvent::PointerDown(at, button));
    h.send(InputEvent::PointerUp(at, button));
}

#[test]
fn a_row_press_says_where_and_with_which_button() {
    let presses: Signal<Vec<RowPress>> = signal(Vec::new());
    let clicks = signal(Vec::new());
    // The list sits 100 right and 50 down.
    let mut h = Harness::with_size(Size::new(400.0, 300.0), move || {
        column((virtual_list(30, 20.0, |_, _, _| {})
            .on_row_press(move |p| presses.update(|v| v.push(p)))
            .on_row_click(move |i| clicks.update(|v| v.push(i)))
            .width(200.0)
            .height(200.0),))
        .align(Align::Start)
        .padding((50.0, 100.0))
        .width(400.0)
        .height(300.0)
    });
    h.settle();
    h.scroll(
        Point::new(150.0, 100.0),
        rugkit_render::Vec2::new(0.0, -30.0),
    );
    h.settle();
    press(&mut h, Point::new(130.0, 65.0), PointerButton::Secondary);
    press(&mut h, Point::new(290.0, 52.0), PointerButton::Primary);
    let got = presses.get();
    // 15 below the top of the list, scrolled by 30: 45 into the content.
    assert_eq!((got[0].index, got[0].button), (2, PointerButton::Secondary));
    assert_eq!(got[0].position, Point::new(30.0, 5.0));
    assert_eq!(got[0].row_size, Size::new(200.0, 20.0));
    assert_eq!(got[0].window_position, Point::new(130.0, 65.0));
    assert_eq!((got[1].index, got[1].button), (1, PointerButton::Primary));
    assert_eq!(got[1].position, Point::new(190.0, 12.0));
    assert_eq!(
        clicks.get(),
        [1],
        "only a primary press and release is a click"
    );
}

// ---- Floating surfaces -------------------------------------------------------------------

struct Menu {
    h: Harness,
    at: Signal<Option<Point>>,
    chosen: Signal<Vec<&'static str>>,
}

/// A page with a button at its top left and a menu that opens where the page is right-clicked.
fn menu() -> Menu {
    let at = signal(None);
    let chosen = signal(Vec::new());
    let choose = move |what| move || chosen.update(|v| v.push(what));
    let h = Harness::with_size(Size::new(400.0, 300.0), move || {
        zstack((
            column((button("Page").on_click(choose("page")),))
                .align(Align::Start)
                .width(400.0)
                .height(300.0)
                .on_context_menu(move |p| at.set(Some(p))),
            context_menu(
                at,
                vec![
                    context_item("Play").on_click(choose("play")),
                    context_item("Queue")
                        .disabled(true)
                        .on_click(choose("queue")),
                    context_separator(),
                    context_item("Hidden").visible(false),
                    context_item("Delete")
                        .leading(text("bin"))
                        .on_click(choose("delete")),
                ],
            )
            .a11y_label("Song"),
        ))
    });
    Menu { h, at, chosen }
}

fn open_bounds(h: &mut Harness, at: Signal<Option<Point>>, p: Point) -> Rect {
    at.set(Some(p));
    h.step(1.0 / 120.0);
    let first = h.by_role(Role::Menu)[0].bounds;
    h.settle();
    let settled = h.by_role(Role::Menu)[0].bounds;
    let moved = (first.center().x - settled.center().x).abs()
        + (first.center().y - settled.center().y).abs();
    assert!(
        moved < 1e-6,
        "it opens in place: {first:?}, then {settled:?}"
    );
    settled
}

#[test]
fn a_menu_opens_at_the_pointer_and_stays_in_the_window() {
    let Menu { mut h, at, .. } = menu();
    assert!(h.by_role(Role::Menu).is_empty());
    press(&mut h, Point::new(120.0, 80.0), PointerButton::Secondary);
    h.settle();
    let menu = h.by_role(Role::Menu).remove(0);
    assert_eq!((menu.bounds.x0, menu.bounds.y0), (120.0, 80.0));
    assert_eq!(menu.label.as_deref(), Some("Song"));
    let size = menu.bounds.size();

    let near_corner = open_bounds(&mut h, at, Point::new(390.0, 290.0));
    assert_eq!((near_corner.x1, near_corner.y1), (390.0, 290.0));
    assert_eq!(near_corner.size(), size);
    let at_edge = open_bounds(&mut h, at, Point::new(400.0, 0.0));
    assert_eq!((at_edge.x1, at_edge.y0), (392.0, 8.0));
}

#[test]
fn choosing_an_item_closes_the_menu_and_runs_it() {
    let Menu { mut h, at, chosen } = menu();
    at.set(Some(Point::new(50.0, 50.0)));
    h.settle();
    let items: Vec<_> = h
        .by_role(Role::MenuItem)
        .into_iter()
        .map(|n| n.label.unwrap())
        .collect();
    assert_eq!(items, ["Play", "Queue", "Delete"]);
    h.click_label("Queue");
    assert!(at.get().is_some(), "a disabled item does nothing");
    h.click_label("Delete");
    h.settle();
    assert_eq!(at.get(), None);
    assert_eq!(chosen.get(), ["delete"]);
    assert!(h.by_role(Role::Menu).is_empty());
}

#[test]
fn pressing_elsewhere_closes_the_menu_and_nothing_else() {
    for button in [PointerButton::Primary, PointerButton::Secondary] {
        let Menu { mut h, at, chosen } = menu();
        let page = h.by_label("Page").unwrap().bounds.center();
        at.set(Some(Point::new(200.0, 150.0)));
        h.settle();
        press(&mut h, page, button);
        h.settle();
        assert_eq!(at.get(), None);
        assert!(chosen.get().is_empty(), "the press doesn't reach the page");
        h.click_point(page);
        assert_eq!(chosen.get(), ["page"]);
    }
}

#[test]
fn a_menu_works_from_the_keyboard_and_gives_focus_back() {
    let Menu { mut h, at, chosen } = menu();
    h.click_label("Page");
    chosen.set(Vec::new());
    let focused = |h: &mut Harness| h.focused().and_then(|n| n.label);
    assert_eq!(focused(&mut h).as_deref(), Some("Page"));
    at.set(Some(Point::new(50.0, 50.0)));
    h.settle();
    assert_eq!(focused(&mut h).as_deref(), Some("Play"));
    for (key, expected) in [
        (Key::ArrowDown, "Delete"),
        (Key::ArrowDown, "Play"),
        (Key::ArrowUp, "Delete"),
        (Key::Home, "Play"),
        (Key::End, "Delete"),
    ] {
        h.press_key(key.clone());
        assert_eq!(focused(&mut h).as_deref(), Some(expected), "after {key:?}");
    }
    h.press_key(Key::Escape);
    h.settle();
    assert_eq!(at.get(), None);
    assert_eq!(focused(&mut h).as_deref(), Some("Page"));

    at.set(Some(Point::new(50.0, 50.0)));
    h.settle();
    h.press_key(Key::End);
    h.press_key(Key::Enter);
    assert_eq!(chosen.get(), ["delete"]);
}

#[test]
fn the_pointer_moves_the_highlight() {
    let Menu { mut h, at, .. } = menu();
    at.set(Some(Point::new(50.0, 50.0)));
    h.settle();
    let delete = h.find(Role::MenuItem, "Delete").unwrap();
    h.send(InputEvent::PointerMove(delete.bounds.center()));
    h.settle();
    assert_eq!(h.focused().unwrap().id, delete.id);
}

#[test]
fn a_popover_at_a_point_holds_widgets() {
    let at = signal(None);
    let value = signal(String::new());
    let mut h = Harness::with_size(Size::new(500.0, 400.0), move || {
        zstack((
            column(()).width(500.0).height(400.0),
            popover_at(at, text_input(value)).width(260.0),
        ))
    });
    assert!(h.by_role(Role::TextInput).is_empty());
    at.set(Some(Point::new(100.0, 60.0)));
    h.settle();
    let card = h.by_role(Role::Dialog).remove(0).bounds;
    assert_eq!((card.x0, card.y0, card.width()), (100.0, 60.0, 260.0));
    h.type_text("hi");
    assert_eq!(value.get(), "hi", "its first field has focus");
    h.click_point(Point::new(card.x0 + 5.0, card.y0 + 5.0));
    assert!(at.get().is_some(), "a click on the card keeps it open");
    h.click_point(Point::new(20.0, 20.0));
    assert_eq!(at.get(), None);
}

#[test]
fn the_innermost_widget_handles_a_secondary_press() {
    let got = signal(Vec::new());
    let note = move |who: &'static str| move |p: Point| got.update(|v| v.push((who, p)));
    let mut h = Harness::with_size(Size::new(200.0, 200.0), move || {
        column((
            canvas(|_, _| {})
                .width(100.0)
                .height(100.0)
                .on_context_menu(note("canvas")),
            button("Plain"),
        ))
        .align(Align::Start)
        .width(200.0)
        .height(200.0)
        .on_context_menu(note("page"))
    });
    h.settle();
    let points = [Point::new(50.0, 50.0), Point::new(40.0, 120.0)];
    for p in points {
        press(&mut h, p, PointerButton::Secondary);
        press(&mut h, p, PointerButton::Primary);
    }
    assert_eq!(got.get(), [("canvas", points[0]), ("page", points[1])]);
}

// ---- What painters read ------------------------------------------------------------------

#[test]
fn a_signal_read_by_a_row_redraws_the_list() {
    let playing = signal(3usize);
    let hidden = signal(0);
    let drawn = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = drawn.clone();
    let mut h = Harness::with_size(Size::new(300.0, 200.0), move || {
        virtual_list(1000, 20.0, move |_, i, _| {
            if i == 900 {
                hidden.get();
            }
            if playing.get() == i {
                log.borrow_mut().push(i);
            }
        })
        .width(300.0)
        .height(200.0)
    });
    h.settle();
    assert!(!h.woken());
    drawn.borrow_mut().clear();
    playing.set(5);
    assert!(h.woken(), "an idle window draws the change");
    h.settle();
    assert_eq!(drawn.borrow().last(), Some(&5));
    hidden.set(1);
    assert!(!h.woken(), "rows out of view aren't read");
}

#[test]
fn a_signal_read_by_a_table_cell_redraws_the_table() {
    let unit = signal("EUR");
    let rows = signal(vec![1, 2, 3]);
    let mut h = Harness::new(move || {
        let price = crate::Column::custom("price", "Price", 80.0, move |_, _: &i32, _, _| {
            unit.get();
        });
        crate::table(rows, vec![price]).width(300.0).height(200.0)
    });
    h.settle();
    assert!(!h.woken());
    unit.set("USD");
    assert!(h.woken());
}

#[cfg(feature = "images")]
mod images {
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use rugkit_render::ImageFit;

    use super::*;
    use crate::images::{
        DEFAULT_CACHE_LIMIT, ImageRequest, ImageState, clear_image_cache, image_cache_stats,
        load_image, set_image_cache_limit,
    };

    /// PNG files of 40 by 40 pixels, removed when dropped.
    struct Files(PathBuf, Vec<PathBuf>);

    impl Files {
        fn new(name: &str, count: u8) -> Self {
            let dir = std::env::temp_dir().join(format!("rugkit-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let paths = (0..count)
                .map(|i| {
                    let path = dir.join(format!("{i}.png"));
                    image::RgbaImage::from_pixel(40, 40, image::Rgba([200, 20 * i, 40, 255]))
                        .save(&path)
                        .unwrap();
                    path
                })
                .collect();
            Self(dir, paths)
        }
    }

    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Waits, idle, until a wake asks for a frame. Never draws one itself.
    fn idle_until_woken(h: &mut Harness) {
        let start = Instant::now();
        while !h.woken() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the window was never asked to draw"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn an_idle_window_shows_an_image_once_it_has_decoded() {
        let files = Files::new("idle-image", 1);
        let path = files.1[0].clone();
        let shown = Rc::new(std::cell::Cell::new(false));
        let seen = shown.clone();
        clear_image_cache();
        let mut h = Harness::new(move || {
            let request = ImageRequest::file(&path);
            row((
                crate::image(ImageRequest::file(&path).size(20, 20)),
                virtual_list(1, 40.0, move |_, _, _| {
                    seen.set(load_image(&request).ready().is_some());
                }),
            ))
        });
        assert!(!shown.get());
        while image_cache_stats().images < 2 {
            idle_until_woken(&mut h);
            h.settle();
        }
        assert!(
            shown.get(),
            "drawn without anything else asking for a frame"
        );
        assert!(!h.woken(), "and idle again");
    }

    #[test]
    fn a_failed_image_is_reported_too() {
        clear_image_cache();
        let failed = Rc::new(std::cell::Cell::new(false));
        let seen = failed.clone();
        let mut h = Harness::new(move || {
            let request = ImageRequest::file("/nonexistent/rugkit.png");
            canvas(move |_, _| {
                seen.set(matches!(load_image(&request), ImageState::Failed(_)));
            })
        });
        idle_until_woken(&mut h);
        h.settle();
        assert!(failed.get());
        assert!(!h.woken());
    }

    #[test]
    fn images_on_screen_beyond_the_limit_load_once() {
        let files = Files::new("over-limit", 4);
        let requests: Vec<_> = files.1.iter().map(ImageRequest::file).collect();
        clear_image_cache();
        // Room for one and a half.
        set_image_cache_limit(40 * 40 * 6);
        let before = image_cache_stats().decodes;
        let page = signal(0..3usize);
        let all = requests.clone();
        let mut h = Harness::new(move || {
            canvas(move |p, rect| {
                for request in &all[page.get()] {
                    if let ImageState::Ready(image) = load_image(request) {
                        p.draw_image_fit(rect, 0.0, &image, ImageFit::Cover);
                    }
                }
            })
        });
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(300) {
            if h.woken() {
                h.settle();
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(image_cache_stats().images, 3);
        assert_eq!(image_cache_stats().decodes - before, 3);

        // Once they've left the screen the limit applies to them again.
        page.set(3..4);
        h.settle();
        idle_until_woken(&mut h);
        h.settle();
        assert_eq!(image_cache_stats().images, 1);
        set_image_cache_limit(DEFAULT_CACHE_LIMIT);
        clear_image_cache();
    }
}

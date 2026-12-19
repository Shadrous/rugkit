//! Tests of styling, accessibility and layout details, by what ends up on screen where that's
//! what matters.

use rugkit_reactive::signal;
use rugkit_render::{Color, FontFamily, OffscreenRenderer, Point, Size};
use rugkit_shell::{Appearance, ColorScheme, InputEvent, Role};

use crate::tree::{Content, NodeId};
use crate::{Harness, View, button, column, row, text, text_input};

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

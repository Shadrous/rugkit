//! Surfaces that float over the page at a point: [`popover_at`] and [`context_menu`].

use std::rc::Rc;

use rugkit_layout::{Align, Axis, Insets, LayoutStyle, Length};
use rugkit_reactive::{Signal, effect, signal};
use rugkit_render::Point;
use rugkit_shell::{Key, Role};

use crate::common::{Common, common_modifiers};
use crate::prop::{IntoProp, Prop};
use crate::tree::{Content, FocusRequest, Interaction, Node, NodeId, PointerKind, Tree};
use crate::view::{AnyView, BuildCx, View};
use crate::{column, row, text};

/// Covers the page with an invisible layer that holds `card` at the point in `at`, and is
/// there only while `at` holds one. Pressing outside the card or Escape empties it.
fn float(cx: &mut BuildCx, at: Signal<Option<Point>>, card: NodeId, role: Role) -> NodeId {
    let layer = cx.node(
        LayoutStyle {
            axis: Axis::Column,
            align: Align::Start,
            absolute_fill: true,
            ..Default::default()
        },
        Content::None,
    );
    cx.set_children(layer, vec![card]);
    let (hovered, pressed, focused) = (signal(false), signal(false), signal(false));
    cx.with_tree(|t| {
        t.nodes[card].role = Some(role);
        t.has_modal = true;
        let n = &mut t.nodes[layer];
        n.modal_backdrop = true;
        n.interaction = Some(Interaction {
            hovered,
            pressed,
            focused,
            focusable: false,
            on_click: None,
            on_drag: None,
            on_pointer: Some(Rc::new(move |kind, _, _, _, _| {
                if matches!(kind, PointerKind::Down(_)) {
                    at.set(None);
                }
            })),
            on_key: Some(Rc::new(move |key, _| {
                let close = *key == Key::Escape;
                if close {
                    at.set(None);
                }
                close
            })),
            on_scroll: None,
        });
    });
    cx.bind(
        layer,
        Prop::Dynamic(Rc::new(move || at.get())),
        move |t, layer, at| {
            t.update_style(layer, |s| s.hidden = at.is_none());
            if at.is_some() {
                t.nodes[card].float_at = at;
                // It appears where it's wanted instead of sliding over from the last place.
                t.nodes[layer].snap_layout = true;
                t.needs_layout = true;
            }
        },
    );
    layer
}

// ---- Popover at a point -----------------------------------------------------------------

/// A card floating over the page at a point. Created with [`popover_at`].
pub struct PopoverAt<V> {
    at: Signal<Option<Point>>,
    content: V,
    common: Common,
}

impl<V> std::fmt::Debug for PopoverAt<V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PopoverAt").finish_non_exhaustive()
    }
}

/// Shows `content` in a card floating over the page, with a corner at the point `at` holds, in
/// window coordinates. `None` hides it.
///
/// Like [`modal`](crate::modal), it belongs in a `zstack` over the page, and while it's open
/// keyboard focus stays inside it. Pressing anywhere else or Escape sets `at` to `None` and
/// gives focus back. The card opens down and to the right of the point, or up and to the left
/// where it would leave the window.
///
/// Modifiers such as `.width()` and `.background()` apply to the card.
///
/// ```no_run
/// use rugkit_reactive::signal;
/// use rugkit_widgets::{button, column, popover_at, text, zstack};
///
/// let at = signal(None);
/// let view = zstack((
///     column((text("Right-click anywhere"),))
///         .on_context_menu(move |point| at.set(Some(point))),
///     popover_at(at, text("Details")),
/// ));
/// ```
pub fn popover_at<V: View>(at: Signal<Option<Point>>, content: V) -> PopoverAt<V> {
    PopoverAt {
        at,
        content,
        common: Common::default(),
    }
}

common_modifiers!(PopoverAt<V> where V: View);

impl<V: View> View for PopoverAt<V> {
    fn build(self, cx: &mut BuildCx) -> NodeId {
        let card_theme = cx.theme_getter();
        let border_theme = card_theme.clone();
        let card = column((self.content,))
            .padding(14.0)
            .radius(18.0)
            .background(move || card_theme().surface_raised)
            .border(1.0, move || border_theme().border)
            .elevation(10.0)
            .build(cx);
        self.common.apply(cx, card);
        float(cx, self.at, card, Role::Dialog)
    }
}

// ---- Context menu -----------------------------------------------------------------------

/// One line of a [`context_menu`]. Created with [`context_item`] or [`context_separator`].
pub struct ContextItem {
    /// `None` for a separator.
    label: Option<Prop<String>>,
    leading: Option<AnyView>,
    on_click: Option<Rc<dyn Fn()>>,
    disabled: Option<Prop<bool>>,
    visible: Option<Prop<bool>>,
    destructive: bool,
}

impl std::fmt::Debug for ContextItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContextItem")
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// A line of a [`context_menu`] to choose. The label is static or reactive.
pub fn context_item(label: impl IntoProp<String>) -> ContextItem {
    ContextItem {
        label: Some(label.into_prop()),
        ..context_separator()
    }
}

/// A thin line between groups of a [`context_menu`]'s items.
pub fn context_separator() -> ContextItem {
    ContextItem {
        label: None,
        leading: None,
        on_click: None,
        disabled: None,
        visible: None,
        destructive: false,
    }
}

impl ContextItem {
    /// Runs `f` when the item is chosen. The menu has closed by then.
    pub fn on_click(mut self, f: impl Fn() + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }

    /// Puts any view before the label, for example an icon. Screen readers skip it.
    pub fn leading(mut self, view: impl View) -> Self {
        self.leading = Some(view.into_any());
        self
    }

    /// Dims the item and skips it, static or reactive.
    pub fn disabled(mut self, disabled: impl IntoProp<bool>) -> Self {
        self.disabled = Some(disabled.into_prop());
        self
    }

    /// Shows (`true`) or leaves out (`false`) the item, static or reactive.
    pub fn visible(mut self, visible: impl IntoProp<bool>) -> Self {
        self.visible = Some(visible.into_prop());
        self
    }

    /// Colours the item as one that deletes something.
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    fn build(self, cx: &mut BuildCx, at: Signal<Option<Point>>) -> NodeId {
        let get_theme = cx.theme_getter();
        let Some(label) = self.label else {
            let line = row(())
                .height(1.0)
                .fill_width()
                .background(move || get_theme().border);
            let mut separator = column((line,)).padding((4.0, 10.0)).fill_width();
            if let Some(visible) = self.visible {
                separator = separator.visible(visible);
            }
            return separator.build(cx);
        };

        let ink_theme = get_theme.clone();
        let destructive = self.destructive;
        let label = text(label)
            .size(15.0)
            .color(move || {
                let t = ink_theme();
                if destructive { t.negative } else { t.ink }
            })
            .build(cx);
        let mut children = Vec::with_capacity(2);
        if let Some(leading) = self.leading {
            let leading = leading.build(cx);
            cx.with_tree(|t| t.nodes[leading].a11y_hidden = true);
            children.push(leading);
        }
        children.push(label);
        let id = cx.node(
            LayoutStyle {
                axis: Axis::Row,
                gap: 10.0,
                padding: Insets::symmetric(7.0, 12.0),
                align: Align::Center,
                width: Length::Fraction(1.0),
                ..Default::default()
            },
            Content::None,
        );
        cx.set_children(id, children);

        let (hovered, pressed, focused) = (signal(false), signal(false), signal(false));
        let on_click = self.on_click;
        let tree = cx.tree.downgrade();
        let keys = tree.clone();
        cx.with_tree(|t| {
            let n = &mut t.nodes[id];
            n.role = Some(Role::MenuItem);
            n.visual.radius.snap(9.0);
            n.interaction = Some(Interaction {
                hovered,
                pressed,
                focused,
                focusable: true,
                on_click: Some(Rc::new(move || {
                    at.set(None);
                    if let Some(f) = &on_click {
                        f();
                    }
                })),
                on_drag: None,
                on_pointer: None,
                on_key: Some(Rc::new(move |key, _| {
                    let Some(tree) = keys.upgrade() else {
                        return false;
                    };
                    tree.with(|t| move_in_menu(t, id, key))
                })),
                on_scroll: None,
            });
        });
        // One highlight, whether the pointer or the keyboard put it there.
        effect(move || {
            if hovered.get()
                && let Some(tree) = tree.upgrade()
            {
                tree.with(|t| t.request_focus(id, FocusRequest::Focus));
            }
        });
        cx.bind(
            id,
            Prop::Dynamic(Rc::new(move || {
                let t = get_theme();
                let color = if destructive { t.negative } else { t.accent };
                color.with_alpha(match (focused.get(), pressed.get()) {
                    (true, true) => 0.28,
                    (true, false) => 0.16,
                    (false, _) => 0.0,
                })
            })),
            |t, id, color| {
                let n = &mut t.nodes[id];
                Node::animate(n.laid_out, &mut n.visual.background, color);
            },
        );
        if let Some(disabled) = self.disabled {
            cx.bind(id, disabled, |t, id, d| t.nodes[id].disabled = d);
        }
        if let Some(visible) = self.visible {
            cx.bind(id, visible, |t, id, show| {
                t.update_style(id, |s| s.hidden = !show);
            });
        }
        id
    }
}

/// Moves the highlight from item `from` for an arrow, Home or End key.
fn move_in_menu(t: &mut Tree, from: NodeId, key: &Key) -> bool {
    let items = t.focusable_nodes();
    let Some(current) = items.iter().position(|&id| id == from) else {
        return false;
    };
    let last = items.len() - 1;
    let next = match key {
        Key::ArrowDown => (current + 1) % items.len(),
        Key::ArrowUp => current.checked_sub(1).unwrap_or(last),
        Key::Home => 0,
        Key::End => last,
        _ => return false,
    };
    t.request_focus(items[next], FocusRequest::Focus);
    true
}

/// A menu floating over the page at a point. Created with [`context_menu`].
pub struct ContextMenu {
    at: Signal<Option<Point>>,
    items: Vec<ContextItem>,
    common: Common,
}

impl std::fmt::Debug for ContextMenu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContextMenu")
            .field("items", &self.items)
            .finish_non_exhaustive()
    }
}

/// A menu of `items` that opens at the point `at` holds, in window coordinates. `None` closes
/// it.
///
/// Put it in a `zstack` over the page and set `at` from `.on_context_menu()`, which any widget
/// has, or from a list row's [`RowPress`](crate::RowPress). The menu stays inside the window.
/// Arrow keys, Home and End move through it and Enter or Space chooses; choosing an item,
/// Escape or a press elsewhere closes it and gives keyboard focus back.
///
/// The items are built once. For a menu about whatever was clicked, keep that in a signal and
/// read it in the items' handlers, labels, `.disabled()` and `.visible()`.
///
/// ```no_run
/// use rugkit_reactive::signal;
/// use rugkit_shell::PointerButton;
/// use rugkit_widgets::{context_item, context_menu, context_separator, virtual_list, zstack};
///
/// let at = signal(None);
/// let chosen = signal(0);
/// let view = zstack((
///     virtual_list(500, 40.0, |_painter, _index, _rect| {}).on_row_press(move |click| {
///         if click.button == PointerButton::Secondary {
///             chosen.set(click.index);
///             at.set(Some(click.window_position));
///         }
///     }),
///     context_menu(
///         at,
///         vec![
///             context_item("Play").on_click(move || println!("play {}", chosen.get())),
///             context_separator(),
///             context_item("Delete").destructive().disabled(move || chosen.get() == 0),
///         ],
///     ),
/// ));
/// ```
pub fn context_menu(at: Signal<Option<Point>>, items: Vec<ContextItem>) -> ContextMenu {
    ContextMenu {
        at,
        items,
        common: Common::default(),
    }
}

common_modifiers!(ContextMenu);

impl View for ContextMenu {
    fn build(self, cx: &mut BuildCx) -> NodeId {
        let card_theme = cx.theme_getter();
        let border_theme = card_theme.clone();
        let at = self.at;
        let items: Vec<NodeId> = self.items.into_iter().map(|i| i.build(cx, at)).collect();
        let card = column(())
            .align(Align::Stretch)
            .padding(6.0)
            .radius(14.0)
            .background(move || card_theme().surface_raised)
            .border(1.0, move || border_theme().border)
            .elevation(10.0)
            .build(cx);
        cx.set_children(card, items);
        cx.with_tree(|t| t.update_style(card, |s| s.min_width = Some(180.0)));
        self.common.apply(cx, card);
        float(cx, at, card, Role::Menu)
    }
}

//! The retained node tree: layout, animation stepping, painting, hit-testing and accessibility.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::{Rc, Weak};

use rugkit_layout::{Direction, LayoutId, LayoutStyle, LayoutTree};
use rugkit_reactive::Signal;
use rugkit_render::{Brush, Color, Painter, Point, Rect, Shadow, Size, TextStyle, Transform, Vec2};
use rugkit_shell::{
    A11yId, A11yNode, A11yTree, Key as ShellKey, Modifiers, PointerButton, Role, WakeHandle,
};
use slotmap::{Key, KeyData, SlotMap};

use crate::motion::{Animated, Motion};
use crate::text_input::{TextInputState, text_input_inner};
use crate::theme::theme;

slotmap::new_key_type! {
    /// Identifies a node in the view tree.
    pub struct NodeId;
}

impl NodeId {
    /// Converts this node ID to its stable accessibility ID.
    pub(crate) fn to_a11y(self) -> A11yId {
        A11yId(self.data().as_ffi())
    }

    /// Recovers a `NodeId` from an accessibility ID.
    pub(crate) fn from_a11y(id: A11yId) -> Self {
        Self::from(KeyData::from_ffi(id.0))
    }
}

/// Root window accessibility ID (slotmap keys are never 0).
pub(crate) const WINDOW_A11Y_ID: A11yId = A11yId(0);

/// Pointer event kind delivered to rich interactive widgets (`Canvas`, `Table`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum PointerKind {
    Move,
    Down(PointerButton),
    Up(PointerButton, bool),
    Leave,
    Cancel,
}

/// Custom draw callback for icons, images, checkboxes, toggles, sliders, canvas and tables.
pub(crate) type CustomPaint = Rc<dyn Fn(&mut Painter<'_>, Rect, Color)>;
pub(crate) type DragHandler = Rc<dyn Fn(Point, Rect)>;
/// Called with the pointer position and the node's frame in the node's painted coordinates, the
/// modifier keys, and the pointer position in the window.
pub(crate) type PointerHandler = Rc<dyn Fn(PointerKind, Point, Rect, Modifiers, Point)>;
/// Called with the position of a secondary press in the window.
pub(crate) type ContextHandler = Rc<dyn Fn(Point)>;
pub(crate) type KeyHandler = Rc<dyn Fn(&ShellKey, Modifiers) -> bool>;
pub(crate) type ScrollHandler = Rc<dyn Fn(Vec2)>;
pub(crate) type CheckedGetter = Rc<dyn Fn() -> bool>;
pub(crate) type NumericGetter = Rc<dyn Fn() -> (f64, f64, f64)>;

/// What to do with keyboard focus at the next opportunity.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum FocusRequest {
    Focus,
    /// Focus, and select a text field's text.
    Select,
    Blur,
}

/// What a node draws besides its box.
pub(crate) enum Content {
    None,
    Text {
        text: String,
        style: TextStyle,
        /// One line, cut short with `…` when wider than the frame.
        elide: bool,
    },
    TextInput(TextInputState),
    Custom(CustomPaint),
    /// Custom-painted leaf with a natural `(width, height)`, used for any dimension its
    /// style leaves `Auto`; it still stretches and grows like any other leaf.
    Sized(CustomPaint, (f64, f64)),
}

/// Pointer and keyboard interaction state for interactive nodes.
pub(crate) struct Interaction {
    pub hovered: Signal<bool>,
    pub pressed: Signal<bool>,
    pub focused: Signal<bool>,
    pub focusable: bool,
    pub on_click: Option<Rc<dyn Fn()>>,
    pub on_drag: Option<DragHandler>,
    pub on_pointer: Option<PointerHandler>,
    pub on_key: Option<KeyHandler>,
    pub on_scroll: Option<ScrollHandler>,
}

/// Animated visual properties. Setters animate after the first layout and snap before it.
pub(crate) struct Visual {
    pub frame: Animated<Rect>,
    pub background: Animated<Color>,
    pub gloss: bool,
    pub radius: Animated<f64>,
    pub elevation: Animated<f64>,
    /// Colour of the ambient shadow; `None` is the theme's shadow colour.
    pub shadow_tint: Option<Color>,
    pub border_width: f64,
    pub border_color: Animated<Color>,
    pub scale: Animated<f64>,
    pub lift: Animated<f64>,
    pub opacity: Animated<f64>,
    pub text_color: Animated<Color>,
    /// Focus ring visibility (`0.0` unfocused to `1.0` focused).
    pub focus_ring: Animated<f64>,
    /// Smooth vertical scroll offset for scroll containers.
    pub scroll_y: Animated<f64>,
    /// How geometry (frame, radius, elevation, scale, lift) animates.
    pub motion: Motion,
}

impl Default for Visual {
    fn default() -> Self {
        let t = theme();
        Self {
            frame: Animated::new(Rect::default()).geometry(),
            background: Animated::new(Color::TRANSPARENT),
            gloss: false,
            radius: Animated::new(0.0).geometry(),
            elevation: Animated::new(0.0).geometry(),
            shadow_tint: None,
            border_width: 0.0,
            border_color: Animated::new(Color::TRANSPARENT),
            scale: Animated::new(1.0).geometry(),
            lift: Animated::new(0.0).geometry(),
            opacity: Animated::new(1.0),
            text_color: Animated::new(t.ink),
            focus_ring: Animated::new(0.0),
            scroll_y: Animated::new(0.0).geometry(),
            motion: Motion::Spring(t.layout_spring),
        }
    }
}

pub(crate) struct Node {
    pub layout: LayoutId,
    pub style: LayoutStyle,
    pub children: Vec<NodeId>,
    pub parent: Option<NodeId>,
    pub content: Content,
    pub visual: Visual,
    /// Whether this node has been through layout once (until then, values snap).
    pub laid_out: bool,
    pub interaction: Option<Interaction>,
    /// Semantic role for accessibility.
    pub role: Option<Role>,
    /// Left out of accessibility, with everything inside it.
    pub a11y_hidden: bool,
    /// Explicit accessibility label (overrides inferred label).
    pub a11y_label: Option<String>,
    /// Live checked/toggled getter for checkboxes, switches and radios.
    pub a11y_checked: Option<CheckedGetter>,
    /// Live numeric `(value, min, max)` getter for sliders.
    pub a11y_numeric: Option<NumericGetter>,
    /// Whether pressing on this node (when not hitting an interactive child) drags the window.
    pub draggable: bool,
    pub modal_backdrop: bool,
    /// Whether this widget is disabled (blocks interaction and dims visually).
    pub disabled: bool,
    /// Whether children are clipped to this node's frame (used by scroll containers).
    pub clip_content: bool,
    /// Whether content and children are clipped to the rounded frame (`.clip()`).
    pub clip: bool,
    /// Maximum vertical scroll extent in logical pixels.
    pub scroll_max: f64,
    /// Optional hover tooltip text.
    pub tooltip: Option<String>,
    /// Handles a secondary press on this node that nothing inside it handles.
    pub on_context: Option<ContextHandler>,
    /// Places a corner of this node at a point in the window, keeping it inside its parent.
    pub float_at: Option<Point>,
    /// The next layout puts this node and its children in place without animating them there.
    pub snap_layout: bool,
    /// What layout asked of this text since it was last marked dirty, with the answers.
    measured: Vec<Measured>,
}

/// One question layout asked a measured node, and the answer it got.
struct Measured {
    known: (Option<f64>, Option<f64>),
    available_width: Option<f64>,
    size: (f64, f64),
}

/// Questions remembered per node. Layout asks a handful; more pile up only while a window is
/// being resized, and then the node is simply laid out again.
const MAX_MEASURED: usize = 32;

impl Node {
    fn transform(&self) -> Transform {
        let visual = &self.visual;
        Transform::scale_about(visual.scale.value(), visual.frame.value().center())
            .then(Transform::translate(Vec2::new(0.0, visual.lift.value())))
    }

    fn child_transform(&self) -> Transform {
        if self.clip_content {
            Transform::translate(Vec2::new(0.0, -self.visual.scroll_y.value()))
        } else {
            Transform::IDENTITY
        }
    }

    /// Animates `anim` to `value`, or snaps if the node hasn't been shown yet.
    pub fn animate<T: crate::motion::Animatable>(laid_out: bool, anim: &mut Animated<T>, value: T) {
        if laid_out {
            anim.set_target(value);
        } else {
            anim.snap(value);
        }
    }
}

pub(crate) struct Tree {
    pub nodes: SlotMap<NodeId, Node>,
    pub layout: LayoutTree,
    pub root: Option<NodeId>,
    pub active_modal: Option<NodeId>,
    pub has_modal: bool,
    pub needs_layout: bool,
    /// A change of keyboard focus asked for by code, for [`crate::Ui`] to carry out.
    pub focus_request: Option<(NodeId, FocusRequest)>,
    /// Text nodes whose text changed since the last layout. A set, because a hidden window's
    /// texts can change any number of times before the next layout.
    pub changed_text: HashSet<NodeId>,
    /// How many times the tree was laid out.
    #[cfg(test)]
    pub layouts: usize,
    /// Something changed since the last frame.
    pub needs_frame: bool,
    /// Wakes the shell event loop when a reactive effect dirties the tree outside input.
    pub waker: Option<WakeHandle>,
}

impl Tree {
    fn new() -> Self {
        Self {
            nodes: SlotMap::with_key(),
            layout: LayoutTree::new(),
            root: None,
            active_modal: None,
            has_modal: false,
            needs_layout: true,
            focus_request: None,
            changed_text: HashSet::new(),
            #[cfg(test)]
            layouts: 0,
            needs_frame: true,
            waker: None,
        }
    }

    /// Marks the tree dirty and wakes the event loop if attached. Only the first mark since the
    /// last frame wakes it: that wake already brings the frame the later ones need.
    pub fn mark_needs_frame(&mut self) {
        if std::mem::replace(&mut self.needs_frame, true) {
            return;
        }
        if let Some(waker) = &self.waker {
            waker.wake();
        }
    }

    pub fn request_focus(&mut self, id: NodeId, request: FocusRequest) {
        self.focus_request = Some((id, request));
        self.mark_needs_frame();
    }

    /// Removes all nodes and resets layout (preserving the attached `waker`), used on hot-reload.
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.layout = LayoutTree::new();
        self.root = None;
        self.active_modal = None;
        self.has_modal = false;
        self.focus_request = None;
        self.changed_text.clear();
        self.needs_layout = true;
        self.needs_frame = true;
    }

    pub fn add(&mut self, style: LayoutStyle, content: Content) -> NodeId {
        let measured = matches!(
            content,
            Content::Text { .. } | Content::TextInput(_) | Content::Sized(..)
        );
        self.nodes.insert_with_key(|id| {
            let layout = if measured {
                self.layout.add_leaf(style, id.data().as_ffi())
            } else {
                self.layout.add(style)
            };
            Node {
                layout,
                style,
                children: Vec::new(),
                parent: None,
                content,
                visual: Visual::default(),
                laid_out: false,
                interaction: None,
                role: None,
                a11y_hidden: false,
                a11y_label: None,
                a11y_checked: None,
                a11y_numeric: None,
                draggable: false,
                modal_backdrop: false,
                disabled: false,
                clip_content: false,
                clip: false,
                scroll_max: 0.0,
                tooltip: None,
                on_context: None,
                float_at: None,
                snap_layout: false,
                measured: Vec::new(),
            }
        })
    }

    pub fn set_children(&mut self, parent: NodeId, children: Vec<NodeId>) {
        let layout_children: Vec<LayoutId> =
            children.iter().map(|c| self.nodes[*c].layout).collect();
        self.layout
            .set_children(self.nodes[parent].layout, &layout_children);
        let previous = std::mem::take(&mut self.nodes[parent].children);
        for child in previous {
            if let Some(node) = self.nodes.get_mut(child)
                && node.parent == Some(parent)
            {
                node.parent = None;
            }
        }
        for &child in &children {
            self.nodes[child].parent = Some(parent);
        }
        self.nodes[parent].children = children;
        self.needs_layout = true;
    }

    /// Removes a detached subtree from layout and returns its nodes to drop outside the borrow.
    pub fn remove_subtree(&mut self, id: NodeId, removed: &mut Vec<Node>) {
        if let Some(node) = self.nodes.remove(id) {
            self.layout.remove(node.layout);
            self.changed_text.remove(&id);
            for &child in &node.children {
                self.remove_subtree(child, removed);
            }
            removed.push(node);
        }
    }

    /// Changes a node's layout style.
    pub fn update_style(&mut self, id: NodeId, f: impl FnOnce(&mut LayoutStyle)) {
        let node = &mut self.nodes[id];
        let before = node.style;
        f(&mut node.style);
        if node.style != before {
            self.layout.set_style(node.layout, node.style);
            self.needs_layout = true;
        }
    }

    /// Changes a text node's string. Layout runs again only if the new text measures
    /// differently (see [`Tree::update_layout`]).
    pub fn set_text(&mut self, id: NodeId, value: String) {
        let node = &mut self.nodes[id];
        if let Content::Text { text, .. } = &mut node.content
            && *text != value
        {
            *text = value;
            self.changed_text.insert(id);
        }
    }

    /// Lays out the tree to fill `size` if anything that affects layout changed, or if the
    /// window was `resized`.
    ///
    /// Layout depends on a text only through the sizes it measures. So a changed text that
    /// gives the same answer to everything layout asked of the old one (a clock with tabular
    /// digits, say) leaves every frame where it is, and layout is skipped.
    pub fn update_layout(&mut self, size: Size, resized: bool, painter: &mut Painter<'_>) {
        if !self.needs_layout && !resized {
            let nodes = &self.nodes;
            self.needs_layout = self.changed_text.iter().any(|&id| {
                nodes.get(id).is_some_and(|node| {
                    node.measured.is_empty()
                        || node.measured.len() >= MAX_MEASURED
                        || node
                            .measured
                            .iter()
                            .any(|m| measure(node, m.known, m.available_width, painter) != m.size)
                })
            });
            if !self.needs_layout {
                self.changed_text.clear();
            }
        }
        if self.needs_layout || resized {
            self.compute_layout(size, painter);
        }
    }

    /// Lays out the tree to fill `size` and retargets every node's frame.
    fn compute_layout(&mut self, size: Size, painter: &mut Painter<'_>) {
        for id in std::mem::take(&mut self.changed_text) {
            if let Some(node) = self.nodes.get_mut(id) {
                node.measured.clear();
                self.layout.mark_dirty(node.layout);
            }
        }
        let Some(root) = self.root else { return };
        #[cfg(test)]
        {
            self.layouts += 1;
        }
        self.update_style(root, |s| {
            s.width = rugkit_layout::Length::Px(size.width);
            s.height = rugkit_layout::Length::Px(size.height);
        });
        let nodes = &self.nodes;
        let root_layout = nodes[root].layout;
        let mut answers = Vec::new();
        self.layout.compute(
            root_layout,
            (size.width, size.height),
            |key, known, available_width| {
                let id = NodeId::from(KeyData::from_ffi(key));
                let Some(node) = nodes.get(id) else {
                    return (0.0, 0.0);
                };
                let size = measure(node, known, available_width, painter);
                if matches!(node.content, Content::Text { .. }) {
                    answers.push((
                        id,
                        Measured {
                            known,
                            available_width,
                            size,
                        },
                    ));
                }
                size
            },
        );
        for (id, answer) in answers {
            let measured = &mut self.nodes[id].measured;
            if measured.len() < MAX_MEASURED
                && !measured
                    .iter()
                    .any(|m| (m.known, m.available_width) == (answer.known, answer.available_width))
            {
                measured.push(answer);
            }
        }
        self.place(root, Point::ZERO, false);
        self.needs_layout = false;
    }

    fn place(&mut self, id: NodeId, parent_origin: Point, snap: bool) {
        if self.nodes[id].style.hidden {
            return;
        }
        let r = self.layout.rect(self.nodes[id].layout);
        let origin = self
            .floating_origin(id, Size::new(r.width, r.height))
            .unwrap_or(Point::new(parent_origin.x + r.x, parent_origin.y + r.y));
        let frame = Rect::from_xywh(origin.x, origin.y, r.width, r.height);
        let node = &mut self.nodes[id];
        let snap = std::mem::take(&mut node.snap_layout) || snap;
        Node::animate(
            node.laid_out && !node.modal_backdrop && !snap,
            &mut node.visual.frame,
            frame,
        );
        node.laid_out = true;
        let children = node.children.clone();
        let clip_content = node.clip_content;
        for &child in &children {
            self.place(child, frame.origin(), snap);
        }
        if clip_content {
            let mut max_bottom = frame.y0;
            for &child in &children {
                let child = &self.nodes[child];
                if !child.style.hidden {
                    max_bottom = max_bottom.max(child.visual.frame.target().y1);
                }
            }
            let node = &mut self.nodes[id];
            let pad_b = node.style.padding.bottom;
            node.scroll_max = ((max_bottom + pad_b) - frame.y1).max(0.0);
            let clamped = node.visual.scroll_y.target().clamp(0.0, node.scroll_max);
            node.visual.scroll_y.set_target(clamped);
        }
    }

    /// Where a floating node of `size` goes: down and towards the reading direction from its
    /// point, or the other way where it would leave its parent.
    fn floating_origin(&self, id: NodeId, size: Size) -> Option<Point> {
        const MARGIN: f64 = 8.0;
        let node = &self.nodes[id];
        let at = inverse_point(self.ancestor_transform(id)?, node.float_at?)?;
        let bounds = self.nodes[node.parent?].visual.frame.target();
        let along = |at: f64, size: f64, lo: f64, hi: f64, forwards: bool| {
            let (after, before) = (at, at - size);
            let fits = |start: f64| start >= lo + MARGIN && start + size <= hi - MARGIN;
            let (first, second) = if forwards {
                (after, before)
            } else {
                (before, after)
            };
            let start = if fits(first) || !fits(second) {
                first
            } else {
                second
            };
            start.min(hi - MARGIN - size).max(lo + MARGIN)
        };
        let forwards = node.style.direction == Direction::Ltr;
        Some(Point::new(
            along(at.x, size.width, bounds.x0, bounds.x1, forwards),
            along(at.y, size.height, bounds.y0, bounds.y1, true),
        ))
    }

    /// Advances every animation. Returns `true` while anything is still moving.
    pub fn step(&mut self, dt: f64, reduce_motion: bool) -> bool {
        let color_motion = Motion::Spring(theme().color_spring);
        let mut moving = false;
        for node in self.nodes.values_mut() {
            let v = &mut node.visual;
            let geo = v.motion;
            let colors = if geo == Motion::Instant {
                Motion::Instant
            } else {
                color_motion
            };
            moving |= v.frame.step(dt, geo, reduce_motion);
            moving |= v.radius.step(dt, geo, reduce_motion);
            moving |= v.elevation.step(dt, geo, reduce_motion);
            moving |= v.scale.step(dt, geo, reduce_motion);
            moving |= v.lift.step(dt, geo, reduce_motion);
            moving |= v.opacity.step(dt, colors, reduce_motion);
            moving |= v.background.step(dt, colors, reduce_motion);
            moving |= v.border_color.step(dt, colors, reduce_motion);
            moving |= v.text_color.step(dt, colors, reduce_motion);
            moving |= v.focus_ring.step(dt, colors, reduce_motion);
            moving |= v.scroll_y.step(dt, colors, reduce_motion);
        }
        moving
    }

    pub fn paint(&mut self, painter: &mut Painter<'_>, focused: Option<NodeId>) {
        if let Some(root) = self.root {
            self.paint_node(root, painter, focused);
        }
    }

    fn paint_node(&mut self, id: NodeId, p: &mut Painter<'_>, focused: Option<NodeId>) {
        if self.nodes[id].style.hidden {
            return;
        }
        let active_theme = theme();
        let (
            frame,
            transform,
            radius,
            elevation,
            shadow_tint,
            bg,
            gloss,
            border_w,
            border_color,
            focus_ring,
            opacity,
            disabled,
            clip_content,
            scroll_y,
            scroll_max,
            child_count,
        ) = {
            let node = &self.nodes[id];
            let v = &node.visual;
            let frame = v.frame.value();
            let transform = node.transform();
            (
                frame,
                transform,
                v.radius.value(),
                v.elevation.value(),
                v.shadow_tint,
                v.background.value(),
                v.gloss,
                v.border_width,
                v.border_color.value(),
                v.focus_ring.value(),
                v.opacity.value() as f32,
                node.disabled,
                node.clip_content,
                v.scroll_y.value(),
                node.scroll_max,
                node.children.len(),
            )
        };
        let clip = self.nodes[id].clip;
        let effective_opacity = if disabled { opacity * 0.48 } else { opacity };
        if effective_opacity <= 0.005 {
            return;
        }

        let draw_body = |this: &mut Self, p: &mut Painter<'_>| {
            p.with_transform(transform, |p| {
                if elevation > 0.05 {
                    let shadow = active_theme.shadow;
                    let tint = shadow_tint.unwrap_or(shadow);
                    paint_elevation(p, frame, radius, elevation, tint, shadow);
                }
                if bg.a > 0.001 {
                    if gloss {
                        let top = Point::new(frame.x0, frame.y0);
                        let bottom = Point::new(frame.x0, frame.y1);
                        let stops = [
                            (0.0, bg.mix(Color::WHITE.with_alpha(bg.a), 0.18)),
                            (1.0, bg.mix(Color::BLACK.with_alpha(bg.a), 0.04)),
                        ];
                        p.fill_rect(frame, radius, Brush::linear(top, bottom, stops));
                    } else {
                        p.fill_rect(frame, radius, bg);
                    }
                }
                if border_w > 0.0 {
                    p.stroke_rect(
                        frame.inset(border_w / 2.0),
                        (radius - border_w / 2.0).max(0.0),
                        border_w,
                        border_color,
                    );
                }
                if focus_ring > 0.01 {
                    let expand = 3.0 * focus_ring;
                    let ring_rect = frame.inset(-expand);
                    let ring_radius = (radius + expand).max(0.0);
                    p.stroke_rect(
                        ring_rect,
                        ring_radius,
                        3.0,
                        active_theme.accent.with_alpha(0.55 * focus_ring as f32),
                    );
                }

                let paint_inner = |this: &mut Self, p: &mut Painter<'_>| {
                    let is_focused = focused == Some(id);
                    let custom = {
                        let node = &mut this.nodes[id];
                        match &mut node.content {
                            Content::None => None,
                            Content::Custom(draw_fn) | Content::Sized(draw_fn, _) => {
                                Some((draw_fn.clone(), node.visual.text_color.value()))
                            }
                            Content::Text { text, style, elide } => {
                                let style = style.clone().color(node.visual.text_color.value());
                                let pad = node.style.padding;
                                let origin = Point::new(frame.x0 + pad.left, frame.y0 + pad.top);
                                let width =
                                    node.visual.frame.target().width() - pad.left - pad.right + 0.5;
                                if *elide {
                                    p.text_elided(text, origin, width, &style);
                                } else {
                                    p.text_wrapped(text, origin, width, &style);
                                }
                                None
                            }
                            Content::TextInput(state) => {
                                let inner = text_input_inner(frame, node.style.padding);
                                let text_color = node.visual.text_color.value();
                                state.paint(p, inner, text_color, active_theme, is_focused);
                                None
                            }
                        }
                    };
                    if let Some((draw_fn, color)) = custom {
                        draw_fn(p, frame, color);
                    }

                    if clip_content {
                        p.with_clip(frame, radius, |p| {
                            p.with_transform(
                                Transform::translate(Vec2::new(0.0, -scroll_y)),
                                |p| {
                                    for idx in 0..child_count {
                                        let child = this.nodes[id].children[idx];
                                        this.paint_node(child, p, focused);
                                    }
                                },
                            );
                            // Draw subtle scrollbar thumb when content overflows.
                            if scroll_max > 1.0 && frame.height() > 36.0 {
                                let content_h = frame.height() + scroll_max;
                                let thumb_h = ((frame.height() / content_h) * frame.height())
                                    .clamp(24.0, frame.height() - 8.0);
                                let frac = (scroll_y / scroll_max).clamp(0.0, 1.0);
                                let thumb_y =
                                    frame.y0 + 4.0 + frac * (frame.height() - thumb_h - 8.0);
                                p.fill_rect(
                                    Rect::from_xywh(frame.x1 - 8.0, thumb_y, 4.0, thumb_h),
                                    2.0,
                                    active_theme.ink.with_alpha(0.24),
                                );
                            }
                        });
                    } else {
                        for idx in 0..child_count {
                            let child = this.nodes[id].children[idx];
                            this.paint_node(child, p, focused);
                        }
                    }
                };
                if clip {
                    p.with_clip(frame, radius, |p| paint_inner(this, p));
                } else {
                    paint_inner(this, p);
                }
            });
        };

        if effective_opacity < 0.995 {
            let bounds = frame.inset(-40.0);
            p.with_opacity(effective_opacity, bounds, |p| draw_body(self, p));
        } else {
            draw_body(self, p);
        }
    }

    /// Draws coloured layout-bounds outlines for every visible node (used by the inspector).
    pub fn paint_inspector_bounds(&self, p: &mut Painter<'_>) {
        if let Some(root) = self.root {
            self.paint_bounds_rec(root, p, 0);
        }
    }

    fn paint_bounds_rec(&self, id: NodeId, p: &mut Painter<'_>, depth: usize) {
        let node = &self.nodes[id];
        if node.style.hidden {
            return;
        }
        let palette = [
            Color::from_hex(0x00D1FF),
            Color::from_hex(0xFF4D94),
            Color::from_hex(0x00E5A0),
            Color::from_hex(0xFFB74D),
        ];
        let color = palette[depth % palette.len()].with_alpha(0.55);
        p.stroke_rect(node.visual.frame.value(), 2.0, 1.0, color);
        for &child in &node.children {
            self.paint_bounds_rec(child, p, depth + 1);
        }
    }

    /// Finds the topmost visible modal in paint order.
    pub fn front_modal(&self) -> Option<NodeId> {
        fn find(tree: &Tree, id: NodeId) -> Option<NodeId> {
            let node = &tree.nodes[id];
            if node.style.hidden || node.disabled {
                return None;
            }
            node.children
                .iter()
                .rev()
                .find_map(|&child| find(tree, child))
                .or(node.modal_backdrop.then_some(id))
        }
        self.root
            .filter(|_| self.has_modal)
            .and_then(|id| find(self, id))
    }

    /// Whether this attached, enabled node is reachable within the current interaction scope.
    pub fn allows_interaction(&self, mut id: NodeId) -> bool {
        let mut within_scope = self.active_modal.is_none();
        while let Some(node) = self.nodes.get(id) {
            if node.style.hidden || node.disabled {
                return false;
            }
            within_scope |= self.active_modal == Some(id);
            match node.parent {
                Some(parent) => id = parent,
                None => return within_scope && self.root == Some(id),
            }
        }
        false
    }

    /// The transform from a node's painted coordinate space to the window.
    pub fn window_transform(&self, id: NodeId) -> Option<Transform> {
        let node = self.nodes.get(id)?;
        let transform = node.transform().then(self.ancestor_transform(id)?);
        Some(transform)
    }

    pub fn window_rect(&self, id: NodeId, rect: Rect) -> Option<Rect> {
        self.window_transform(id)
            .map(|transform| transformed_rect(transform, rect))
    }

    fn ancestor_transform(&self, id: NodeId) -> Option<Transform> {
        let node = self.nodes.get(id)?;
        if let Some(parent) = node.parent {
            Some(
                self.nodes
                    .get(parent)?
                    .child_transform()
                    .then(self.window_transform(parent)?),
            )
        } else {
            (self.root == Some(id)).then_some(Transform::IDENTITY)
        }
    }

    /// Converts the window position to the same space as the node's paint callback.
    pub fn pointer_geometry(&self, id: NodeId, point: Point) -> Option<(Point, Rect)> {
        let frame = self.nodes.get(id)?.visual.frame.value();
        let local = inverse_point(self.window_transform(id)?, point)?;
        Some((local, frame))
    }

    /// The topmost interactive, enabled, visible node under `point`.
    pub fn hit_test(&self, point: Point) -> Option<NodeId> {
        self.hit_at(point, HitKind::Pointer)
    }

    /// Finds the innermost scroll container under `point`.
    pub fn scroll_target_at(&self, point: Point) -> Option<NodeId> {
        self.hit_at(point, HitKind::Scroll)
    }

    /// The handler of the innermost node under `point` that handles secondary presses.
    pub fn context_at(&self, point: Point) -> Option<ContextHandler> {
        let id = self.hit_at(point, HitKind::Context)?;
        self.nodes[id].on_context.clone()
    }

    /// Finds the innermost node with a tooltip under `point`, in window coordinates.
    pub fn tooltip_at(&self, point: Point) -> Option<(String, Rect)> {
        let id = self.hit_at(point, HitKind::Tooltip)?;
        let node = &self.nodes[id];
        Some((
            node.tooltip.clone()?,
            transformed_rect(self.window_transform(id)?, node.visual.frame.value()),
        ))
    }

    /// True if `point` falls inside a draggable region and away from interactive widgets.
    pub fn is_draggable_at(&self, point: Point) -> bool {
        self.active_modal.is_none()
            && self.hit_test(point).is_none()
            && self.hit_at(point, HitKind::Draggable).is_some()
    }

    fn hit_at(&self, point: Point, kind: HitKind) -> Option<NodeId> {
        let root = self.root?;
        self.hit(root, point, kind, self.active_modal.is_none())
    }

    fn hit(&self, id: NodeId, point: Point, kind: HitKind, within_scope: bool) -> Option<NodeId> {
        let node = &self.nodes[id];
        let opacity = node.visual.opacity.value() as f32;
        let frame = node.visual.frame.value();
        if node.style.hidden
            || node.disabled
            || opacity <= 0.005
            || (opacity < 0.995 && !contains(frame.inset(-40.0), point, 0.0))
        {
            return None;
        }
        let within_scope = within_scope || self.active_modal == Some(id);
        if !within_scope && !self.is_ancestor_of_modal(id) {
            return None;
        }
        let point = inverse_point(node.transform(), point)?;
        let inside = contains(frame, point, 0.0);
        if !(node.clip_content || node.clip) || contains(frame, point, node.visual.radius.value()) {
            let child_point = inverse_point(node.child_transform(), point)?;
            for &child in node.children.iter().rev() {
                if let Some(hit) = self.hit(child, child_point, kind, within_scope) {
                    return Some(hit);
                }
            }
        }
        if !within_scope || !inside {
            return None;
        }
        let matches = match kind {
            HitKind::Pointer => {
                node.interaction.is_some() || matches!(node.role, Some(Role::Dialog | Role::Menu))
            }
            HitKind::Scroll => {
                node.clip_content
                    || node
                        .interaction
                        .as_ref()
                        .is_some_and(|i| i.on_scroll.is_some())
            }
            HitKind::Tooltip => node.tooltip.is_some(),
            HitKind::Draggable => node.draggable,
            HitKind::Context => node.on_context.is_some(),
        };
        matches.then_some(id)
    }

    fn is_ancestor_of_modal(&self, id: NodeId) -> bool {
        let mut cursor = self.active_modal;
        while let Some(current) = cursor {
            if current == id {
                return true;
            }
            cursor = self.nodes[current].parent;
        }
        false
    }

    /// All visible, enabled, focusable nodes in depth-first traversal order.
    pub fn focusable_nodes(&self) -> Vec<NodeId> {
        let mut out = Vec::new();
        if let Some(root) = self.active_modal.or(self.root) {
            self.collect_focusable(root, &mut out);
        }
        out
    }

    fn collect_focusable(&self, id: NodeId, out: &mut Vec<NodeId>) {
        let node = &self.nodes[id];
        if node.style.hidden || node.disabled {
            return;
        }
        if node.interaction.as_ref().is_some_and(|i| i.focusable) {
            out.push(id);
        }
        for &child in &node.children {
            self.collect_focusable(child, out);
        }
    }

    /// Builds a snapshot of the accessibility tree for AccessKit and the headless harness.
    pub fn a11y_tree(&self, focused: Option<NodeId>, window_size: Size) -> A11yTree {
        let mut nodes = Vec::new();
        let mut root_children = Vec::new();
        if let Some(root) = self.active_modal.or(self.root)
            && let Some(transform) = self.ancestor_transform(root)
        {
            self.collect_a11y(root, transform, &mut nodes, &mut root_children);
        }
        let mut win = A11yNode::new(
            WINDOW_A11Y_ID,
            Role::Window,
            Rect::from_origin_size(Point::ZERO, window_size),
        );
        win.children = root_children;
        nodes.push(win);

        let focus = focused
            .filter(|id| nodes.iter().any(|n| n.id == id.to_a11y()))
            .map_or(WINDOW_A11Y_ID, NodeId::to_a11y);

        A11yTree {
            root: WINDOW_A11Y_ID,
            focus,
            nodes,
        }
    }

    fn collect_a11y(
        &self,
        id: NodeId,
        parent_transform: Transform,
        out: &mut Vec<A11yNode>,
        parent_children: &mut Vec<A11yId>,
    ) {
        let node = &self.nodes[id];
        if node.style.hidden || node.a11y_hidden {
            return;
        }
        let transform = node.transform().then(parent_transform);
        let bounds = transformed_rect(transform, node.visual.frame.value());
        let child_transform = node.child_transform().then(transform);
        let focusable = !node.disabled
            && (node.role == Some(Role::Dialog)
                || node.interaction.as_ref().is_some_and(|i| i.focusable));

        match node.role {
            Some(
                role @ (Role::Button
                | Role::Checkbox
                | Role::Switch
                | Role::RadioButton
                | Role::ComboBox
                | Role::Tab
                | Role::MenuItem),
            ) => {
                let mut a = A11yNode::new(id.to_a11y(), role, bounds);
                a.label = node
                    .a11y_label
                    .clone()
                    .or_else(|| self.first_descendant_text(id));
                a.focusable = focusable;
                a.disabled = node.disabled;
                if let Some(chk) = &node.a11y_checked {
                    a.checked = Some(chk());
                }
                parent_children.push(a.id);
                out.push(a);
            }
            Some(Role::Slider) => {
                let mut a = A11yNode::new(id.to_a11y(), Role::Slider, bounds);
                a.label = node.a11y_label.clone();
                a.focusable = focusable;
                a.disabled = node.disabled;
                if let Some(num) = &node.a11y_numeric {
                    let (val, min, max) = num();
                    a.numeric_value = Some(val);
                    a.numeric_range = Some((min, max));
                }
                parent_children.push(a.id);
                out.push(a);
            }
            Some(Role::TextInput) => {
                let mut a = A11yNode::new(id.to_a11y(), Role::TextInput, bounds);
                if let Content::TextInput(state) = &node.content {
                    a.label = node.a11y_label.clone().or_else(|| {
                        (!state.placeholder.is_empty()).then(|| state.placeholder.clone())
                    });
                    a.value = Some(state.value.get_untracked());
                    a.multiline = state.multiline;
                }
                a.focusable = focusable;
                a.disabled = node.disabled;
                parent_children.push(a.id);
                out.push(a);
            }
            Some(Role::Label) => {
                let mut a = A11yNode::new(id.to_a11y(), Role::Label, bounds);
                let text = match &node.content {
                    Content::Text { text, .. } => Some(text.clone()),
                    _ => None,
                };
                a.label = node.a11y_label.clone().or(text);
                parent_children.push(a.id);
                out.push(a);
            }
            Some(role) => {
                let mut children = Vec::new();
                for &child in &node.children {
                    self.collect_a11y(child, child_transform, out, &mut children);
                }
                let mut a = A11yNode::new(id.to_a11y(), role, bounds);
                a.label = node.a11y_label.clone();
                a.focusable = focusable;
                a.disabled = node.disabled;
                a.children = children;
                parent_children.push(a.id);
                out.push(a);
            }
            None => {
                for &child in &node.children {
                    self.collect_a11y(child, child_transform, out, parent_children);
                }
            }
        }
    }

    fn first_descendant_text(&self, id: NodeId) -> Option<String> {
        let node = &self.nodes[id];
        if node.a11y_hidden {
            return None;
        }
        if let Content::Text { text, .. } = &node.content {
            return Some(text.clone());
        }
        for &child in &node.children {
            if let Some(t) = self.first_descendant_text(child) {
                return Some(t);
            }
        }
        None
    }
}

#[derive(Clone, Copy)]
enum HitKind {
    Pointer,
    Scroll,
    Tooltip,
    Draggable,
    Context,
}

fn inverse_point(transform: Transform, point: Point) -> Option<Point> {
    // Widget transforms only use uniform scale and translation.
    let [scale, _, _, _, x, y] = transform.coeffs;
    (scale.is_finite() && scale != 0.0)
        .then(|| Point::new((point.x - x) / scale, (point.y - y) / scale))
}

fn transformed_rect(transform: Transform, rect: Rect) -> Rect {
    let a = transform.apply(rect.origin());
    let b = transform.apply(Point::new(rect.x1, rect.y1));
    Rect::new(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
}

fn contains(frame: Rect, point: Point, radius: f64) -> bool {
    if frame.width() <= 0.0
        || frame.height() <= 0.0
        || !(frame.x0..=frame.x1).contains(&point.x)
        || !(frame.y0..=frame.y1).contains(&point.y)
    {
        return false;
    }
    if radius <= 0.0 {
        return true;
    }
    let radius = radius.min(frame.width().min(frame.height()) * 0.5);
    let x = point.x - point.x.clamp(frame.x0 + radius, frame.x1 - radius);
    let y = point.y - point.y.clamp(frame.y0 + radius, frame.y1 - radius);
    x * x + y * y <= radius * radius
}

/// Two layered shadows for an elevation level: a tight contact shadow and a wide, tinted
/// ambient one. Blur radii are capped so large cards stay comfortably inside the 8ms GPU budget.
fn paint_elevation(
    p: &mut Painter<'_>,
    frame: Rect,
    radius: f64,
    e: f64,
    tint: Color,
    shadow: Color,
) {
    p.shadow(
        frame,
        radius,
        &Shadow::new(
            shadow.with_alpha(0.10),
            Vec2::new(0.0, (e * 0.3).min(4.0)),
            (e * 0.9).min(8.0),
        ),
    );
    let strength = (e / 8.0).min(1.4) as f32;
    p.shadow(
        frame,
        radius,
        &Shadow::new(
            tint.with_alpha(0.20 * strength),
            Vec2::new(0.0, (e * 1.1).min(14.0)),
            (e * 2.2).min(20.0),
        )
        .with_spread(-(e * 0.35).min(4.0)),
    );
}

/// The size `content` takes up, for any dimension layout doesn't already know.
fn measure(
    node: &Node,
    known: (Option<f64>, Option<f64>),
    available_width: Option<f64>,
    painter: &mut Painter<'_>,
) -> (f64, f64) {
    match &node.content {
        Content::Text {
            text,
            style,
            elide: true,
        } => {
            // Natural width, but free to shrink: the overflow is elided.
            let s = painter.measure_text(text, None, style);
            let w = available_width.map_or(s.width, |a| s.width.min(a));
            (
                known.0.unwrap_or(w.ceil()),
                known.1.unwrap_or(s.height.ceil()),
            )
        }
        Content::Text { text, style, .. } => {
            // The width layout knows includes the padding, the one it offers doesn't.
            let padding = node.style.padding.left + node.style.padding.right;
            let max = known.0.map(|w| (w - padding).max(0.0)).or(available_width);
            let s = painter.measure_text(text, max, style);
            (
                known.0.unwrap_or(s.width.ceil()),
                known.1.unwrap_or(s.height.ceil()),
            )
        }
        Content::TextInput(state) => {
            let line_h = f64::from(state.style.size * state.style.line_height).ceil();
            (known.0.unwrap_or(240.0), known.1.unwrap_or(line_h))
        }
        Content::Sized(_, (w, h)) => (known.0.unwrap_or(*w), known.1.unwrap_or(*h)),
        Content::None | Content::Custom(_) => (0.0, 0.0),
    }
}

/// Shared handle to the tree, captured by the effects that keep nodes in sync with signals.
#[derive(Clone)]
pub(crate) struct TreeHandle(Rc<RefCell<Tree>>);

/// A [`TreeHandle`] for closures stored in the tree itself, which would otherwise keep it alive.
#[derive(Clone)]
pub(crate) struct WeakTreeHandle(Weak<RefCell<Tree>>);

impl WeakTreeHandle {
    pub fn upgrade(&self) -> Option<TreeHandle> {
        self.0.upgrade().map(TreeHandle)
    }
}

impl TreeHandle {
    pub fn downgrade(&self) -> WeakTreeHandle {
        WeakTreeHandle(Rc::downgrade(&self.0))
    }

    pub fn new() -> Self {
        Self(Rc::new(RefCell::new(Tree::new())))
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut Tree) -> R) -> R {
        let mut tree = self.0.try_borrow_mut().unwrap_or_else(|_| {
            panic!(
                "rugkit: the view tree was modified while it was being laid out or drawn. \
                 Don't write signals from drawing code."
            )
        });
        f(&mut tree)
    }
}

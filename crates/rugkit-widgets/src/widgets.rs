//! Core built-in widgets: [`text`], [`button`], [`text_input`], [`row`], [`column()`],
//! [`zstack`], [`grid`] and [`image()`].

use std::rc::Rc;

use rugkit_layout::{Align, Axis, Direction, Insets, Justify, LayoutStyle, Length};
use rugkit_reactive::{Signal, signal};
use rugkit_render::{Color, FontFamily, FontWeight, ImageData, ImageFit, Rect, TextStyle};
use rugkit_shell::Role;

use crate::common::{Common, Owned, common_modifiers};
use crate::prop::{IntoProp, Prop};
use crate::text_input::TextInputState;
use crate::theme::theme;
use crate::tree::{Content, Interaction, Node, NodeId};
use crate::view::{BuildCx, Children, View};

// ---- Text -------------------------------------------------------------------------------

/// A run of text. Created with [`text`].
pub struct Text {
    content: Prop<String>,
    style: TextStyle,
    elide: bool,
    color: Option<Prop<Color>>,
    common: Common,
}

impl std::fmt::Debug for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Text").field("style", &self.style).finish()
    }
}

/// Text with static or reactive content.
///
/// ```
/// use rugkit_reactive::signal;
/// use rugkit_widgets::text;
/// use rugkit_render::FontWeight;
///
/// let name = signal(String::from("Ada"));
/// let greeting = text(move || format!("Hi, {}!", name.get())).size(28.0).weight(FontWeight::BOLD);
/// ```
pub fn text(content: impl IntoProp<String>) -> Text {
    let t = theme();
    Text {
        content: content.into_prop(),
        style: TextStyle::new(17.0).color(t.ink),
        elide: false,
        color: None,
        common: Common::default(),
    }
}

impl Text {
    /// Font size in logical pixels.
    pub fn size(mut self, size: f32) -> Self {
        self.style.size = size;
        self
    }

    /// Font weight.
    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.style.weight = weight;
        self
    }

    /// Typeface. The default is the system UI face.
    pub fn family(mut self, family: FontFamily) -> Self {
        self.style.family = family;
        self
    }

    /// Extra space between letters (negative tightens).
    pub fn letter_spacing(mut self, spacing: f32) -> Self {
        self.style.letter_spacing = spacing;
        self
    }

    /// Gives every digit the same width (OpenType `tnum`), so text that shows changing
    /// numbers (a clock, a progress time, a counter) keeps its width. Otherwise each change
    /// can resize the text and move what's laid out around it, which animates.
    pub fn tabular_numbers(mut self) -> Self {
        self.style.tabular_numbers = true;
        self
    }

    /// Text colour (static or reactive). Changes animate.
    pub fn color(mut self, color: impl IntoProp<Color>) -> Self {
        self.color = Some(color.into_prop());
        self
    }

    /// Keeps the text on one line and cuts it short with an ellipsis (`…`) when its box is
    /// narrower than the text, instead of wrapping. The text can then shrink in a row like
    /// any flexible child.
    pub fn elide(mut self) -> Self {
        self.elide = true;
        self
    }
}

common_modifiers!(Text);

impl View for Text {
    fn build(self, cx: &mut BuildCx) -> NodeId {
        let get_theme = cx.theme_getter();
        let id = cx.node(
            LayoutStyle::default(),
            Content::Text {
                text: String::new(),
                style: self.style,
                elide: self.elide,
            },
        );
        cx.with_tree(|t| {
            t.nodes[id].role = Some(Role::Label);
        });
        cx.bind(id, self.content, |t, id, v| t.set_text(id, v));
        let color_prop = self
            .color
            .unwrap_or_else(|| Prop::Dynamic(Rc::new(move || get_theme().ink)));
        cx.bind(id, color_prop, |t, id, v| {
            let n = &mut t.nodes[id];
            Node::animate(n.laid_out, &mut n.visual.text_color, v);
        });
        self.common.apply(cx, id);
        id
    }
}

// ---- Button -----------------------------------------------------------------------------

#[derive(Copy, Clone, Debug, PartialEq)]
enum Variant {
    Primary,
    Secondary,
    Flat,
}

/// A pressable button. Created with [`button`].
///
/// Hover lifts it and deepens its shadow, pressing squashes it, focusing shows an accent ring,
/// and every change springs.
pub struct Button {
    label: Prop<String>,
    variant: Variant,
    tint: Option<Prop<Color>>,
    label_color: Option<Prop<Color>>,
    label_size: f32,
    label_weight: FontWeight,
    label_family: FontFamily,
    leading: Option<crate::view::AnyView>,
    disabled: Option<Prop<bool>>,
    on_click: Option<Rc<dyn Fn()>>,
    #[cfg(feature = "icons")]
    icon: Option<(crate::icons::IconName, f64)>,
    common: Common,
}

impl std::fmt::Debug for Button {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Button")
            .field("variant", &self.variant)
            .finish_non_exhaustive()
    }
}

/// A button with a static or reactive label. Primary (accent-filled) by default.
///
/// ```
/// use rugkit_reactive::signal;
/// use rugkit_widgets::button;
///
/// let count = signal(0);
/// let plus = button("+1").on_click(move || count.update(|c| *c += 1));
/// ```
pub fn button(label: impl IntoProp<String>) -> Button {
    Button {
        label: label.into_prop(),
        variant: Variant::Primary,
        tint: None,
        label_color: None,
        label_size: 17.0,
        label_weight: FontWeight::BOLD,
        label_family: FontFamily::default(),
        leading: None,
        disabled: None,
        on_click: None,
        #[cfg(feature = "icons")]
        icon: None,
        common: Common::default(),
    }
}

impl Button {
    /// Shows a Lucide icon before the label, `size` logical pixels square, in the label's
    /// colour. With an empty label (`button("")`) the button shows only the icon; give it an
    /// [`a11y_label`](Self::a11y_label) so screen readers can name it.
    #[cfg(feature = "icons")]
    pub fn icon(mut self, name: crate::icons::IconName, size: f64) -> Self {
        self.icon = Some((name, size));
        self
    }

    /// Runs `f` when the button is clicked or activated via keyboard/VoiceOver.
    pub fn on_click(mut self, f: impl Fn() + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }

    /// Accent-filled with a glossy gradient and tinted glow (the default).
    pub fn primary(mut self) -> Self {
        self.variant = Variant::Primary;
        self
    }

    /// Surface-filled with a soft neutral shadow, for secondary actions.
    pub fn secondary(mut self) -> Self {
        self.variant = Variant::Secondary;
        self
    }

    /// Fills a primary button with `color` instead of the theme accent, or a
    /// [`flat`](Self::flat) button with `color` instead of nothing. Static or reactive;
    /// changes animate.
    pub fn tint(mut self, color: impl IntoProp<Color>) -> Self {
        if self.variant != Variant::Flat {
            self.variant = Variant::Primary;
        }
        self.tint = Some(color.into_prop());
        self
    }

    /// No shadow, gloss or border: a plain fill (transparent unless [`tint`](Self::tint)ed)
    /// that lightens on hover and squashes when pressed. For toolbars, media controls and
    /// other dense rows of buttons. The label defaults to the theme's ink.
    pub fn flat(mut self) -> Self {
        self.variant = Variant::Flat;
        self
    }

    /// Disables the button (dims it and blocks clicks and focus), static or reactive.
    pub fn disabled(mut self, disabled: impl IntoProp<bool>) -> Self {
        self.disabled = Some(disabled.into_prop());
        self
    }

    /// Label font size in logical pixels (default `17.0`).
    pub fn label_size(mut self, size: f32) -> Self {
        self.label_size = size;
        self
    }

    /// Label font weight (default bold).
    pub fn label_weight(mut self, weight: FontWeight) -> Self {
        self.label_weight = weight;
        self
    }

    /// Label typeface (default: the system UI face).
    pub fn label_family(mut self, family: FontFamily) -> Self {
        self.label_family = family;
        self
    }

    /// Puts any view before the label, for example an icon drawn from an icon font. With an
    /// empty label (`button("")`) the button shows only this view; give it an
    /// [`a11y_label`](Self::a11y_label) so screen readers can name it.
    pub fn leading(mut self, view: impl View + 'static) -> Self {
        self.leading = Some(view.into_any());
        self
    }

    /// Overrides the label text colour (static or reactive).
    pub fn label_color(mut self, color: impl IntoProp<Color>) -> Self {
        self.label_color = Some(color.into_prop());
        self
    }
}

common_modifiers!(Button);

impl View for Button {
    fn build(self, cx: &mut BuildCx) -> NodeId {
        let get_theme = cx.theme_getter();
        let hovered = signal(false);
        let pressed = signal(false);
        let focused = signal(false);
        let variant = self.variant;
        let tint = self.tint;
        let owned = self.common.owned();
        let (rest_elevation, gloss) = match variant {
            Variant::Primary => (6.0, true),
            Variant::Secondary => (3.0, false),
            Variant::Flat => (0.0, false),
        };

        let id = cx.node(
            LayoutStyle {
                axis: Axis::Row,
                padding: Insets::symmetric(14.0, 26.0),
                align: Align::Center,
                justify: Justify::Center,
                min_width: Some(52.0),
                ..Default::default()
            },
            Content::None,
        );
        cx.with_tree(|tree| {
            let n = &mut tree.nodes[id];
            n.role = Some(Role::Button);
            n.interaction = Some(Interaction {
                hovered,
                pressed,
                focused,
                focusable: true,
                on_click: self.on_click,
                on_drag: None,
                on_pointer: None,
                on_key: None,
                on_scroll: None,
            });
            n.visual.gloss = gloss;
            n.visual.radius.snap(999.0);
            if variant == Variant::Secondary {
                n.visual.border_width = 1.0;
            }
        });

        let label_theme = get_theme.clone();
        let label_color = self.label_color.unwrap_or_else(|| {
            Prop::Dynamic(Rc::new(move || match variant {
                Variant::Primary => Color::WHITE,
                Variant::Secondary | Variant::Flat => label_theme().ink,
            }))
        });
        let mut children = Vec::with_capacity(2);
        if let Some(view) = self.leading {
            children.push(view.build(cx));
        }
        let leading = children.first().copied();
        #[cfg(feature = "icons")]
        if let Some((name, size)) = self.icon {
            children.push(
                crate::icons::icon(name)
                    .size(size)
                    .color(label_color.clone())
                    .build(cx),
            );
        }
        let icon_only =
            !children.is_empty() && matches!(&self.label, Prop::Static(l) if l.is_empty());
        if !icon_only {
            children.push(
                text(self.label)
                    .size(self.label_size)
                    .weight(self.label_weight)
                    .family(self.label_family)
                    .color(label_color)
                    .build(cx),
            );
        }
        if children.len() > 1 {
            cx.with_tree(|t| t.update_style(id, |s| s.gap = 10.0));
        }
        if !icon_only && let Some(leading) = leading {
            // The label names the button; an icon font's text is the icon's name.
            cx.with_tree(|t| t.nodes[leading].a11y_hidden = true);
        }
        if icon_only {
            cx.with_tree(|t| {
                t.update_style(id, |s| {
                    s.padding = Insets::all(0.0);
                    s.min_width = None;
                })
            });
        }
        cx.set_children(id, children);

        if let Some(disabled) = self.disabled {
            cx.bind(id, disabled, |tree, id, d| {
                tree.nodes[id].disabled = d;
            });
        }

        let bg_theme = get_theme;
        cx.bind(
            id,
            Prop::Dynamic(Rc::new(move || {
                let t = bg_theme();
                let custom_tint = tint.as_ref().map(Prop::get);
                let base = match variant {
                    Variant::Primary => custom_tint.unwrap_or(t.accent),
                    Variant::Secondary => t.surface,
                    Variant::Flat => custom_tint.unwrap_or(Color::TRANSPARENT),
                };
                let bg = if variant == Variant::Flat && base.a < 0.01 {
                    // A transparent flat button shows a faint ink wash instead.
                    let wash = if pressed.get() {
                        0.14
                    } else if hovered.get() {
                        0.08
                    } else {
                        0.0
                    };
                    t.ink.with_alpha(wash)
                } else if pressed.get() {
                    base.mix(Color::BLACK, 0.10)
                } else if hovered.get() {
                    base.mix(Color::WHITE, 0.10)
                } else {
                    base
                };
                let shadow = match variant {
                    Variant::Primary => Some(custom_tint.unwrap_or(t.accent)),
                    Variant::Secondary | Variant::Flat => None,
                };
                let border = if variant == Variant::Secondary {
                    t.border
                } else {
                    Color::TRANSPARENT
                };
                (bg, shadow, border)
            })),
            move |tree, id, (bg, shadow, border)| {
                style_surface(&mut tree.nodes[id], owned, bg, border, shadow);
            },
        );
        cx.bind(
            id,
            Prop::Dynamic(Rc::new(move || {
                let (elev, scale, lift) = match (hovered.get(), pressed.get()) {
                    (_, true) => (rest_elevation * 0.3, 0.94, 1.0),
                    (true, false) => (rest_elevation * 1.7, 1.03, -2.0),
                    (false, false) => (rest_elevation, 1.0, 0.0),
                };
                let ring = if focused.get() { 1.0 } else { 0.0 };
                (elev, scale, lift, ring)
            })),
            move |tree, id, (elevation, scale, lift, ring)| {
                let n = &mut tree.nodes[id];
                if !owned.elevation {
                    Node::animate(n.laid_out, &mut n.visual.elevation, elevation);
                }
                if !owned.scale {
                    Node::animate(n.laid_out, &mut n.visual.scale, scale);
                }
                Node::animate(n.laid_out, &mut n.visual.lift, lift);
                Node::animate(n.laid_out, &mut n.visual.focus_ring, ring);
            },
        );
        self.common.apply(cx, id);
        id
    }
}

/// Applies a widget's own colours for its current state, except those the caller set.
fn style_surface(
    n: &mut Node,
    owned: Owned,
    background: Color,
    border: Color,
    shadow_tint: Option<Color>,
) {
    if !owned.shadow_tint {
        n.visual.shadow_tint = shadow_tint;
    }
    if !owned.background {
        Node::animate(n.laid_out, &mut n.visual.background, background);
    }
    if !owned.border {
        Node::animate(n.laid_out, &mut n.visual.border_color, border);
    }
}

// ---- TextInput --------------------------------------------------------------------------

/// A plain text field with full keyboard editing, clipboard and IME (CJK, dead keys, emoji)
/// support. Created with [`text_input`].
pub struct TextInput {
    value: Signal<String>,
    placeholder: String,
    style: TextStyle,
    multiline: bool,
    disabled: Option<Prop<bool>>,
    on_submit: Option<Rc<dyn Fn(String)>>,
    common: Common,
}

impl std::fmt::Debug for TextInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextInput")
            .field("placeholder", &self.placeholder)
            .field("multiline", &self.multiline)
            .finish_non_exhaustive()
    }
}

/// A text input bound to `value`.
///
/// Uses the regular UI typeface (`SF Pro` on macOS) for crisp, dense text editing, and
/// supports CJK IME composition, selection, clipboard shortcuts and VoiceOver.
///
/// ```
/// use rugkit_reactive::signal;
/// use rugkit_widgets::text_input;
///
/// let note = signal(String::new());
/// let field = text_input(note).placeholder("Add a note…");
/// ```
pub fn text_input(value: Signal<String>) -> TextInput {
    TextInput {
        value,
        placeholder: String::new(),
        style: TextStyle::new(16.0).family(FontFamily::Ui),
        multiline: false,
        disabled: None,
        on_submit: None,
        common: Common::default(),
    }
}

impl TextInput {
    /// Hint text shown when the field is empty. Also used as the default accessibility label.
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Font size in logical pixels.
    pub fn size(mut self, size: f32) -> Self {
        self.style.size = size;
        self
    }

    /// Typeface of the text and the placeholder. The default is the system UI face.
    pub fn family(mut self, family: FontFamily) -> Self {
        self.style.family = family;
        self
    }

    /// Enables a taller plain-text field that accepts line breaks and scrolls to its caret.
    ///
    /// Enter inserts a new line. Command+Enter (Control+Enter on other platforms) runs
    /// the optional submit callback.
    pub fn multiline(mut self) -> Self {
        self.multiline = true;
        self
    }

    /// Disables editing and dims the field, static or reactive.
    pub fn disabled(mut self, disabled: impl IntoProp<bool>) -> Self {
        self.disabled = Some(disabled.into_prop());
        self
    }

    /// Runs `f` with the current text on Enter, or on Command+Enter in multiline mode.
    pub fn on_submit(mut self, f: impl Fn(String) + 'static) -> Self {
        self.on_submit = Some(Rc::new(f));
        self
    }
}

common_modifiers!(TextInput);

impl View for TextInput {
    fn build(self, cx: &mut BuildCx) -> NodeId {
        let get_theme = cx.theme_getter();
        let hovered = signal(false);
        let pressed = signal(false);
        let focused = signal(false);
        let value = self.value;
        let initial_len = value.with_untracked(String::len);
        let owned = self.common.owned();

        let id = cx.node(
            LayoutStyle {
                padding: Insets::symmetric(12.0, 16.0),
                min_width: Some(220.0),
                min_height: self.multiline.then_some(88.0),
                ..Default::default()
            },
            Content::TextInput(TextInputState {
                value,
                placeholder: self.placeholder,
                style: self.style,
                cursor: initial_len,
                anchor: initial_len,
                preedit: None,
                on_submit: self.on_submit,
                cursor_rect: Rect::default(),
                multiline: self.multiline,
                scroll_x: 0.0,
                scroll_y: 0.0,
                preferred_x: None,
            }),
        );
        cx.with_tree(|tree| {
            let n = &mut tree.nodes[id];
            n.role = Some(Role::TextInput);
            n.interaction = Some(Interaction {
                hovered,
                pressed,
                focused,
                focusable: true,
                on_click: None,
                on_drag: None,
                on_pointer: None,
                on_key: None,
                on_scroll: None,
            });
            n.visual.radius.snap(16.0);
            n.visual.border_width = 1.5;
        });

        if let Some(disabled) = self.disabled {
            cx.bind(id, disabled, |tree, id, d| {
                tree.nodes[id].disabled = d;
            });
        }

        cx.bind(
            id,
            Prop::Dynamic(Rc::new(move || value.get())),
            |_, _, _| {},
        );

        cx.bind(
            id,
            Prop::Dynamic(Rc::new(move || {
                let t = get_theme();
                let is_focused = focused.get();
                let is_hovered = hovered.get();
                let bg = if is_focused {
                    t.surface
                } else if is_hovered {
                    t.surface.mix(t.ink, 0.02)
                } else {
                    t.surface.mix(t.ink, 0.04)
                };
                let border = if is_focused {
                    t.accent
                } else if is_hovered {
                    t.ink.with_alpha(0.24)
                } else {
                    t.border
                };
                let ring = if is_focused { 1.0 } else { 0.0 };
                let elev = if is_focused { 4.0 } else { 1.0 };
                (bg, border, t.ink, t.accent, ring, elev)
            })),
            move |tree, id, (bg, border, ink, tint, ring, elev)| {
                let n = &mut tree.nodes[id];
                style_surface(n, owned, bg, border, Some(tint));
                Node::animate(n.laid_out, &mut n.visual.text_color, ink);
                Node::animate(n.laid_out, &mut n.visual.focus_ring, ring);
                if !owned.elevation {
                    Node::animate(n.laid_out, &mut n.visual.elevation, elev);
                }
            },
        );
        self.common.apply(cx, id);
        id
    }
}

// ---- Stack (row / column / grid / zstack) -----------------------------------------------

type MountChildren = Box<dyn FnOnce(&mut BuildCx, NodeId, bool)>;

/// A layout container (`row`, `column()`, `grid` or `zstack`).
pub struct Stack {
    style: LayoutStyle,
    overlay_children: bool,
    children: MountChildren,
    common: Common,
}

impl std::fmt::Debug for Stack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stack").field("style", &self.style).finish()
    }
}

fn stack(axis: Axis, children: impl Children + 'static) -> Stack {
    Stack {
        style: LayoutStyle {
            axis,
            align: Align::Center,
            ..Default::default()
        },
        overlay_children: false,
        children: Box::new(move |cx, parent, overlay| children.mount_children(cx, parent, overlay)),
        common: Common::default(),
    }
}

/// Lays children out horizontally (left to right in LTR, right to left in RTL), vertically centred.
///
/// ```
/// use rugkit_widgets::{button, row, text};
///
/// let toolbar = row((text("Volume"), button("−"), button("+"))).gap(12.0);
/// ```
pub fn row(children: impl Children + 'static) -> Stack {
    stack(Axis::Row, children)
}

/// Lays children out top to bottom, horizontally centred.
pub fn column(children: impl Children + 'static) -> Stack {
    stack(Axis::Column, children)
}

/// Lays children out in an equal-column grid with `columns` tracks.
pub fn grid(columns: u16, children: impl Children + 'static) -> Stack {
    Stack {
        style: LayoutStyle {
            grid_columns: Some(columns.max(1)),
            align: Align::Stretch,
            ..Default::default()
        },
        overlay_children: false,
        children: Box::new(move |cx, parent, overlay| children.mount_children(cx, parent, overlay)),
        common: Common::default(),
    }
}

/// Stacks children on top of each other (the first child sizes the box; later children overlay it).
pub fn zstack(children: impl Children + 'static) -> Stack {
    Stack {
        style: LayoutStyle {
            align: Align::Center,
            justify: Justify::Center,
            ..Default::default()
        },
        overlay_children: true,
        children: Box::new(move |cx, parent, overlay| children.mount_children(cx, parent, overlay)),
        common: Common::default(),
    }
}

impl Stack {
    /// Space between children.
    pub fn gap(mut self, gap: f64) -> Self {
        self.style.gap = gap;
        self
    }

    /// Cross-axis alignment of children.
    pub fn align(mut self, align: Align) -> Self {
        self.style.align = align;
        self
    }

    /// Main-axis distribution of children.
    pub fn justify(mut self, justify: Justify) -> Self {
        self.style.justify = justify;
        self
    }

    /// Sets layout direction (`Ltr` or `Rtl`) on this container.
    pub fn direction(mut self, direction: Direction) -> Self {
        self.style.direction = direction;
        self
    }
}

common_modifiers!(Stack);

impl View for Stack {
    fn build(self, cx: &mut BuildCx) -> NodeId {
        let id = cx.node(self.style, Content::None);
        (self.children)(cx, id, self.overlay_children);
        self.common.apply(cx, id);
        id
    }
}

// ---- Image ------------------------------------------------------------------------------

/// What an [`Image`] shows: pixels you already have, or a file loaded in the background.
#[derive(Clone, Debug, PartialEq)]
pub enum ImageSource {
    /// Decoded RGBA8 pixels.
    Data(ImageData),
    /// A file decoded off the UI thread through the shared image cache
    /// ([`crate::images`]), at the size the widget is drawn at.
    #[cfg(feature = "images")]
    File(crate::images::ImageRequest),
}

impl From<ImageData> for ImageSource {
    fn from(data: ImageData) -> Self {
        Self::Data(data)
    }
}

#[cfg(feature = "images")]
impl From<crate::images::ImageRequest> for ImageSource {
    fn from(request: crate::images::ImageRequest) -> Self {
        Self::File(request)
    }
}

/// Displays an image in its layout box, fitted as [`Image::fit`] says and clipped to its
/// corner radius. Created with [`image()`].
pub struct Image {
    source: ImageSource,
    fit: Option<ImageFit>,
    placeholder: Option<Prop<Color>>,
    common: Common,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Image")
            .field("source", &self.source)
            .field("fit", &self.fit)
            .finish_non_exhaustive()
    }
}

/// Creates an [`Image`] from [`ImageData`] or, with the default `images` feature, from an
/// [`ImageRequest`](crate::images::ImageRequest) for a file.
///
/// Pixel data sizes the widget to its own pixel size unless you set `.width()`/`.height()`.
/// A file image is 64×64 unless you size it or its container stretches it (as a
/// [`zstack`] overlay, it fills the stack). It decodes in the background at exactly the
/// size it's drawn at (layout size × display scale), sharing one decoded copy with every
/// other widget showing the same file at that size. Until it's ready the widget shows its
/// [`placeholder`](Image::placeholder) colour.
///
/// ```no_run
/// use rugkit_render::ImageFit;
/// use rugkit_widgets::image;
/// use rugkit_widgets::images::ImageRequest;
///
/// let cover = image(ImageRequest::file("cover.jpg"))
///     .fit(ImageFit::Cover)
///     .width(56.0)
///     .height(56.0)
///     .radius(14.0);
/// ```
pub fn image(source: impl Into<ImageSource>) -> Image {
    Image {
        source: source.into(),
        fit: None,
        placeholder: None,
        common: Common::default(),
    }
}

impl Image {
    /// How the image fills its box: [`ImageFit::Fill`] (the default for pixel data),
    /// [`ImageFit::Cover`] (the default for files) or [`ImageFit::Contain`].
    pub fn fit(mut self, fit: ImageFit) -> Self {
        self.fit = Some(fit);
        self
    }

    /// Colour shown while a file image loads or if it fails (static or reactive).
    /// Transparent by default.
    pub fn placeholder(mut self, color: impl IntoProp<Color>) -> Self {
        self.placeholder = Some(color.into_prop());
        self
    }
}

common_modifiers!(Image);

impl View for Image {
    fn build(self, cx: &mut BuildCx) -> NodeId {
        let data_size = match &self.source {
            ImageSource::Data(data) => Some((f64::from(data.width()), f64::from(data.height()))),
            #[cfg(feature = "images")]
            ImageSource::File(_) => None,
        };
        // A plain cell, not a signal: bindings run while the tree is borrowed.
        let placeholder = Rc::new(std::cell::Cell::new(Color::TRANSPARENT));
        #[cfg(feature = "images")]
        let placeholder_paint = placeholder.clone();
        let paint: crate::tree::CustomPaint = match self.source {
            ImageSource::Data(data) => {
                let fit = self.fit.unwrap_or(ImageFit::Fill);
                Rc::new(move |p, rect, _| p.draw_image_fit(rect, 0.0, &data, fit))
            }
            #[cfg(feature = "images")]
            ImageSource::File(request) => {
                let fit = self.fit.unwrap_or(ImageFit::Cover);
                let shown: std::cell::RefCell<Option<ImageData>> = Default::default();
                Rc::new(move |p, rect, _| {
                    use crate::images::{ImageState, load_image};
                    let req = match request.decode_size() {
                        Some(_) => request.clone().fit(fit),
                        None => {
                            // Decode at the drawn size, in 8 px steps so resize animations
                            // don't decode every frame.
                            let px = |v: f64| ((v * p.scale()).ceil() as u32).div_ceil(8) * 8;
                            request
                                .clone()
                                .size(px(rect.width()), px(rect.height()))
                                .fit(fit)
                        }
                    };
                    let mut shown = shown.borrow_mut();
                    if let ImageState::Ready(image) = load_image(&req) {
                        *shown = Some(image);
                    }
                    match shown.as_ref() {
                        // Keep showing the previous size while a new one decodes.
                        Some(image) => p.draw_image_fit(rect, 0.0, image, fit),
                        None => {
                            let color = placeholder_paint.get();
                            if color.a > 0.0 {
                                p.fill_rect(rect, 0.0, color);
                            }
                        }
                    }
                })
            }
        };
        let id = match data_size {
            Some((w, h)) => cx.node(
                LayoutStyle {
                    width: Length::Px(w),
                    height: Length::Px(h),
                    ..Default::default()
                },
                Content::Custom(paint),
            ),
            // A file's size is unknown until it decodes, and the decode size follows the
            // layout, so it gets a natural 64×64 that stretching, growing or a `zstack`
            // overlay can override.
            None => cx.node(LayoutStyle::default(), Content::Sized(paint, (64.0, 64.0))),
        };
        if let Some(color) = self.placeholder {
            cx.bind(id, color, move |_, _, c| placeholder.set(c));
        }
        cx.with_tree(|t| {
            let n = &mut t.nodes[id];
            n.role = Some(Role::Image);
            n.clip = true;
        });
        self.common.apply(cx, id);
        id
    }
}

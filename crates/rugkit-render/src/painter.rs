//! The [`Painter`]: rugkit's drawing API.

use vello::Scene;
use vello::kurbo::{Affine, Circle, Line, RoundedRect, Stroke};
use vello::peniko::{BlendMode, Fill};

use crate::path::round_stroke;
use crate::text::TextSystem;
use crate::{
    Brush, Color, ImageData, ImageFit, Path, Point, Rect, Shadow, Size, TextStyle, Transform,
};

/// Records one frame's drawing. Get one from [`Canvas::begin_frame`].
///
/// All coordinates are logical pixels. The painter converts them to physical pixels for the
/// window's scale factor, so drawing code never deals with Retina scaling.
pub struct Painter<'a> {
    scene: &'a mut Scene,
    text: &'a mut TextSystem,
    clear_color: &'a mut Option<Color>,
    scale: f64,
    /// The user transform (logical pixels), applied before the DPI scale.
    user: Affine,
}

impl std::fmt::Debug for Painter<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Painter")
            .field("scale", &self.scale)
            .finish_non_exhaustive()
    }
}

impl Painter<'_> {
    /// Physical pixels per logical pixel (2.0 on Retina displays).
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// Overrides the frame's base clear colour without rasterising a full-window rectangle.
    pub fn set_clear_color(&mut self, color: Color) {
        *self.clear_color = Some(color);
    }

    fn transform(&self) -> Affine {
        Affine::scale(self.scale) * self.user
    }

    /// Draws whatever `f` draws with `transform` applied on top of the current transform.
    ///
    /// ```no_run
    /// # use rugkit_render::{Painter, Point, Transform, Rect, Color};
    /// # fn demo(p: &mut Painter<'_>) {
    /// let r = Rect::from_xywh(0.0, 0.0, 100.0, 40.0);
    /// p.with_transform(Transform::scale_about(0.96, r.center()), |p| {
    ///     p.fill_rect(r, 20.0, Color::BLACK);
    /// });
    /// # }
    /// ```
    pub fn with_transform<R>(&mut self, transform: Transform, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved = self.user;
        self.user *= transform.to_kurbo();
        let out = f(self);
        self.user = saved;
        out
    }

    /// Clips everything drawn inside `f` to `rect` rounded by `radius`.
    pub fn with_clip<R>(&mut self, rect: Rect, radius: f64, f: impl FnOnce(&mut Self) -> R) -> R {
        let shape = rounded(rect, radius);
        self.scene
            .push_clip_layer(Fill::NonZero, self.transform(), &shape);
        let out = f(self);
        self.scene.pop_layer();
        out
    }

    /// Draws `f` into an isolated layer composited at `opacity` (`0.0..=1.0`) clipped to `bounds`.
    pub fn with_opacity<R>(
        &mut self,
        opacity: f32,
        bounds: Rect,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let alpha = opacity.clamp(0.0, 1.0);
        if alpha >= 0.999 {
            return f(self);
        }
        let shape = bounds.to_kurbo();
        self.scene.push_layer(
            Fill::NonZero,
            BlendMode::default(),
            alpha,
            self.transform(),
            &shape,
        );
        let out = f(self);
        self.scene.pop_layer();
        out
    }

    /// Fills a rectangle whose corners are rounded by `radius` (clamped to half the shorter side).
    pub fn fill_rect(&mut self, rect: Rect, radius: f64, brush: impl Into<Brush>) {
        let shape = rounded(rect, radius);
        let brush = brush.into().to_peniko();
        self.scene
            .fill(Fill::NonZero, self.transform(), &brush, None, &shape);
    }

    /// Strokes the outline of a rounded rectangle with a line `width` logical pixels wide,
    /// centred on the edge.
    pub fn stroke_rect(&mut self, rect: Rect, radius: f64, width: f64, brush: impl Into<Brush>) {
        let shape = rounded(rect, radius);
        let brush = brush.into().to_peniko();
        self.scene
            .stroke(&Stroke::new(width), self.transform(), &brush, None, &shape);
    }

    /// Fills a circle.
    pub fn fill_circle(&mut self, center: Point, radius: f64, brush: impl Into<Brush>) {
        let shape = Circle::new(center.to_kurbo(), radius);
        let brush = brush.into().to_peniko();
        self.scene
            .fill(Fill::NonZero, self.transform(), &brush, None, &shape);
    }

    /// Fills a vector [`Path`].
    pub fn fill_path(&mut self, path: &Path, brush: impl Into<Brush>) {
        let brush = brush.into().to_peniko();
        self.scene.fill(
            Fill::NonZero,
            self.transform(),
            &brush,
            None,
            path.to_kurbo(),
        );
    }

    /// Strokes a vector [`Path`] with rounded caps and joins.
    pub fn stroke_path(&mut self, path: &Path, width: f64, brush: impl Into<Brush>) {
        let brush = brush.into().to_peniko();
        self.scene.stroke(
            &round_stroke(width),
            self.transform(),
            &brush,
            None,
            path.to_kurbo(),
        );
    }

    /// Strokes a straight line segment with rounded caps.
    pub fn stroke_line(&mut self, from: Point, to: Point, width: f64, brush: impl Into<Brush>) {
        let line = Line::new(from.to_kurbo(), to.to_kurbo());
        let brush = brush.into().to_peniko();
        self.scene
            .stroke(&round_stroke(width), self.transform(), &brush, None, &line);
    }

    /// Draws an [`ImageData`] scaled to fill `rect`, clipped to corner `radius`.
    pub fn draw_image(&mut self, rect: Rect, radius: f64, image: &ImageData) {
        if image.width() == 0 || image.height() == 0 || rect.width() <= 0.0 || rect.height() <= 0.0
        {
            return;
        }
        let sx = rect.width() / f64::from(image.width());
        let sy = rect.height() / f64::from(image.height());
        let img_transform =
            Affine::translate((rect.x0, rect.y0)) * Affine::scale_non_uniform(sx, sy);
        let brush = image.to_peniko_brush();
        if radius > 0.0 {
            self.with_clip(rect, radius, |p| {
                p.scene.draw_image(&brush, p.transform() * img_transform);
            });
        } else {
            self.scene
                .draw_image(&brush, self.transform() * img_transform);
        }
    }

    /// Draws an [`ImageData`] into `rect` as `fit` says, clipped to `rect` rounded by `radius`.
    ///
    /// [`ImageFit::Cover`] fills the whole box and crops the overflow, which is how album art
    /// and avatars are usually shown. Decode images near the size they're drawn at (see the
    /// image loader in `rugkit-widgets`) so the GPU doesn't sample a much larger bitmap.
    pub fn draw_image_fit(&mut self, rect: Rect, radius: f64, image: &ImageData, fit: ImageFit) {
        if image.width() == 0 || image.height() == 0 || rect.width() <= 0.0 || rect.height() <= 0.0
        {
            return;
        }
        let size = Size::new(f64::from(image.width()), f64::from(image.height()));
        let placed = fit.place(size, rect);
        let overflows = placed.x0 < rect.x0 - 1e-6
            || placed.y0 < rect.y0 - 1e-6
            || placed.x1 > rect.x1 + 1e-6
            || placed.y1 > rect.y1 + 1e-6;
        if overflows {
            self.with_clip(rect, radius, |p| p.draw_image(placed, 0.0, image));
        } else {
            self.draw_image(placed, radius, image);
        }
    }

    /// Draws the soft shadow that a rounded rectangle at `rect` would cast.
    ///
    /// Draw shadows before the shape that casts them.
    pub fn shadow(&mut self, rect: Rect, radius: f64, shadow: &Shadow) {
        if shadow.color.a <= 0.001 {
            return;
        }
        let rect = rect.inset(-shadow.spread).translate(shadow.offset);
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let radius = clamp_radius(rect, radius + shadow.spread);
        // CSS-style blur radius is about two standard deviations of the gaussian.
        let std_dev = (shadow.blur * 0.5).max(0.0);
        if std_dev <= 0.25 {
            self.fill_rect(rect, radius, shadow.color);
            return;
        }
        self.scene.draw_blurred_rounded_rect(
            self.transform(),
            rect.to_kurbo(),
            shadow.color.to_peniko(),
            radius,
            std_dev,
        );
    }

    /// Draws `text` on one line (explicit `\n` still breaks) with its top-left corner at
    /// `origin`, and returns the size it took up.
    pub fn text(&mut self, text: &str, origin: Point, style: &TextStyle) -> Size {
        self.draw_text(text, origin, None, style)
    }

    /// Draws `text` wrapped to `max_width` with its top-left corner at `origin`, and returns
    /// the size it took up.
    pub fn text_wrapped(
        &mut self,
        text: &str,
        origin: Point,
        max_width: f64,
        style: &TextStyle,
    ) -> Size {
        self.draw_text(text, origin, Some(max_width), style)
    }

    /// Draws `text` on one line, cut short with an ellipsis (`…`) if it's wider than
    /// `max_width`, with its top-left corner at `origin`. Returns the size it took up.
    ///
    /// Use it for titles and labels in fixed-width rows, where wrapping would break the
    /// layout.
    pub fn text_elided(
        &mut self,
        text: &str,
        origin: Point,
        max_width: f64,
        style: &TextStyle,
    ) -> Size {
        let elided = self.elide(text, max_width, style);
        self.draw_text(&elided, origin, None, style)
    }

    /// Returns `text`, or the longest prefix of it plus `…` that fits in `max_width` logical
    /// pixels on one line.
    pub fn elide<'t>(
        &mut self,
        text: &'t str,
        max_width: f64,
        style: &TextStyle,
    ) -> std::borrow::Cow<'t, str> {
        let full = self.measure_text(text, None, style).width;
        if full <= max_width + 0.5 {
            return std::borrow::Cow::Borrowed(text);
        }
        const ELLIPSIS: &str = "…";
        let room = max_width - self.measure_text(ELLIPSIS, None, style).width;
        if room <= 0.0 {
            return std::borrow::Cow::Borrowed(if max_width > 0.0 { ELLIPSIS } else { "" });
        }
        let mut end = self.text_byte_for_x(text, room, style).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        // The hit test rounds to the nearest caret; step back until the prefix fits.
        loop {
            let prefix = text[..end].trim_end();
            let w = self.measure_text(prefix, None, style).width;
            if w <= room + 0.5 || end == 0 {
                return std::borrow::Cow::Owned(format!("{prefix}{ELLIPSIS}"));
            }
            end = text[..end].char_indices().last().map_or(0, |(i, _)| i);
        }
    }

    /// Measures `text` without drawing it.
    pub fn measure_text(&mut self, text: &str, max_width: Option<f64>, style: &TextStyle) -> Size {
        let scale = self.scale;
        let layout = self.text.layout(text, style, max_width, scale as f32);
        layout_size(layout, scale)
    }

    /// Returns the horizontal offset in logical pixels of the UTF-8 byte index `byte_index`
    /// in a single line of `text`.
    ///
    /// A byte index inside a grapheme uses that grapheme's caret position. An index past
    /// the end uses the end of the line.
    pub fn text_x_for_byte(&mut self, text: &str, byte_index: usize, style: &TextStyle) -> f64 {
        self.text
            .text_x_for_byte(text, byte_index, style, self.scale)
    }

    /// Returns the UTF-8 byte offset at `x` logical pixels in a shaped single line.
    pub fn text_byte_for_x(&mut self, text: &str, x: f64, style: &TextStyle) -> usize {
        self.text.text_byte_for_x(text, x, style, self.scale)
    }

    fn draw_text(
        &mut self,
        text: &str,
        origin: Point,
        max_width: Option<f64>,
        style: &TextStyle,
    ) -> Size {
        let scale = self.scale;
        let layout = self.text.layout(text, style, max_width, scale as f32);
        // The layout is in physical pixels. Snap the origin to the physical pixel grid so
        // glyphs stay crisp when there is no user transform.
        let snapped = Affine::translate(((origin.x * scale).round(), (origin.y * scale).round()));
        let transform = Affine::scale(scale) * self.user * Affine::scale(1.0 / scale) * snapped;
        let color = style.color.to_peniko();
        let mut stack_coords = [0i16; 8];
        let mut heap_coords = Vec::new();
        for line in layout.lines() {
            for item in line.items() {
                let parley::PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                    continue;
                };
                let run = glyph_run.run();
                let skew = run
                    .synthesis()
                    .skew()
                    .map(|deg| Affine::skew(f64::from(deg).to_radians().tan(), 0.0));
                // Variable-font axis positions (e.g. weight). Avoid heap allocation in the common case.
                let raw_coords = run.normalized_coords();
                let coords: &[i16] = if raw_coords.len() <= stack_coords.len() {
                    for (dst, src) in stack_coords.iter_mut().zip(raw_coords.iter()) {
                        *dst = src.to_bits();
                    }
                    &stack_coords[..raw_coords.len()]
                } else {
                    heap_coords.clear();
                    heap_coords.extend(raw_coords.iter().map(|c| c.to_bits()));
                    &heap_coords
                };
                self.scene
                    .draw_glyphs(run.font())
                    .font_size(run.font_size())
                    .transform(transform)
                    .glyph_transform(skew)
                    .normalized_coords(coords)
                    .brush(color)
                    .draw(
                        Fill::NonZero,
                        glyph_run.positioned_glyphs().map(|g| vello::Glyph {
                            id: g.id,
                            x: g.x,
                            y: g.y,
                        }),
                    );
            }
        }
        layout_size(layout, scale)
    }
}

fn layout_size(layout: &parley::Layout<()>, scale: f64) -> Size {
    Size::new(
        f64::from(layout.width()) / scale,
        f64::from(layout.height()) / scale,
    )
}

fn clamp_radius(rect: Rect, radius: f64) -> f64 {
    radius
        .min(rect.width().abs() * 0.5)
        .min(rect.height().abs() * 0.5)
        .max(0.0)
}

fn rounded(rect: Rect, radius: f64) -> RoundedRect {
    RoundedRect::from_rect(rect.to_kurbo(), clamp_radius(rect, radius))
}

/// Holds what a window needs to record frames: the scene being built and the text system.
///
/// Keep one per window and call [`Canvas::begin_frame`] each frame.
#[derive(Default)]
pub struct Canvas {
    scene: Scene,
    text: TextSystem,
    clear_color: Option<Color>,
}

impl std::fmt::Debug for Canvas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Canvas")
            .field("text", &self.text)
            .finish_non_exhaustive()
    }
}

impl Canvas {
    /// Creates a canvas and discovers fonts.
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears the previous frame and returns a [`Painter`] for a new one at `scale` physical
    /// pixels per logical pixel.
    pub fn begin_frame(&mut self, scale: f64) -> Painter<'_> {
        self.scene.reset();
        self.text.begin_frame();
        self.clear_color = None;
        Painter {
            scene: &mut self.scene,
            text: &mut self.text,
            clear_color: &mut self.clear_color,
            scale,
            user: Affine::IDENTITY,
        }
    }

    /// Returns the clear colour set by [`Painter::set_clear_color`] during the last frame, if any.
    pub fn clear_color(&self) -> Option<Color> {
        self.clear_color
    }

    /// The recorded scene, for the renderer. Internal integration API; see [`crate::backend`].
    #[doc(hidden)]
    pub fn vello_scene(&self) -> &Scene {
        &self.scene
    }
}

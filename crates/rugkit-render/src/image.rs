//! Bitmap [`ImageData`] for [`crate::Painter::draw_image`].

use std::sync::Arc;

use vello::peniko::{Blob, ImageAlphaType, ImageBrush, ImageData as PenikoImage, ImageFormat};

use crate::Color;

/// How an image fills a box whose aspect ratio differs from its own.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImageFit {
    /// Stretch to the box exactly, distorting the aspect ratio.
    #[default]
    Fill,
    /// Scale to fit inside the box, keeping the aspect ratio (letterboxed).
    Contain,
    /// Scale to cover the whole box, keeping the aspect ratio; the overflow is clipped.
    Cover,
}

impl ImageFit {
    /// Where an image of `image_size` pixels lands when fitted into `rect` (logical pixels).
    ///
    /// ```
    /// use rugkit_render::{ImageFit, Rect, Size};
    ///
    /// let r = Rect::from_xywh(0.0, 0.0, 100.0, 50.0);
    /// let cover = ImageFit::Cover.place(Size::new(10.0, 10.0), r);
    /// assert_eq!((cover.width(), cover.height()), (100.0, 100.0));
    /// let contain = ImageFit::Contain.place(Size::new(10.0, 10.0), r);
    /// assert_eq!((contain.x0, contain.width()), (25.0, 50.0));
    /// ```
    pub fn place(self, image_size: crate::Size, rect: crate::Rect) -> crate::Rect {
        let (iw, ih) = (image_size.width.max(1e-9), image_size.height.max(1e-9));
        let (sx, sy) = (rect.width() / iw, rect.height() / ih);
        let s = match self {
            Self::Fill => return rect,
            Self::Contain => sx.min(sy),
            Self::Cover => sx.max(sy),
        };
        let (w, h) = (iw * s, ih * s);
        let c = rect.center();
        crate::Rect::from_xywh(c.x - w * 0.5, c.y - h * 0.5, w, h)
    }
}

/// An immutable RGBA8 bitmap image. Cheap to clone (pixel buffer is reference-counted).
///
/// The renderer uploads an image to the GPU once and reuses it for as long as it's drawn, so
/// keep the `ImageData` (or a clone) rather than recreating it from the same pixels each frame.
#[derive(Clone)]
pub struct ImageData {
    /// The pixels, behind a handle whose id identifies this image (and its clones) to the GPU
    /// image cache.
    pixels: Blob<u8>,
    width: u32,
    height: u32,
}

impl std::fmt::Debug for ImageData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageData")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// Images are equal when they have the same size and pixels.
impl PartialEq for ImageData {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && (self.pixels.id() == other.pixels.id() || self.pixels.data() == other.pixels.data())
    }
}

impl Eq for ImageData {}

impl ImageData {
    /// Creates an image from tightly-packed non-premultiplied RGBA8 pixels (`width * height * 4` bytes).
    ///
    /// # Panics
    /// Panics if `pixels.len() != (width as usize) * (height as usize) * 4`.
    pub fn from_rgba(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        let expected = (width as usize) * (height as usize) * 4;
        assert_eq!(
            pixels.len(),
            expected,
            "rugkit: ImageData expected {expected} RGBA bytes for {width}x{height}, got {}",
            pixels.len()
        );
        Self {
            pixels: Blob::new(Arc::new(pixels)),
            width,
            height,
        }
    }

    /// Creates a solid-colour image of the given dimensions.
    pub fn solid(width: u32, height: u32, color: Color) -> Self {
        let r = (color.r.clamp(0.0, 1.0) * 255.0).round() as u8;
        let g = (color.g.clamp(0.0, 1.0) * 255.0).round() as u8;
        let b = (color.b.clamp(0.0, 1.0) * 255.0).round() as u8;
        let a = (color.a.clamp(0.0, 1.0) * 255.0).round() as u8;
        let mut buf = Vec::with_capacity((width as usize) * (height as usize) * 4);
        for _ in 0..(width as usize * height as usize) {
            buf.extend_from_slice(&[r, g, b, a]);
        }
        Self::from_rgba(width, height, buf)
    }

    /// Image width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Image height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Raw RGBA8 pixel bytes.
    pub fn pixels(&self) -> &[u8] {
        self.pixels.data()
    }

    pub(crate) fn to_peniko_brush(&self) -> ImageBrush {
        let data = PenikoImage {
            // The same blob every frame, so the GPU image cache finds the upload it made.
            data: self.pixels.clone(),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: self.width,
            height: self.height,
        };
        ImageBrush::new(data)
    }
}

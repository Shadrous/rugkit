//! Text styles and the shared text system (font discovery, shaping, layout).

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::{Arc, Mutex};

use parley::{FontContext, FontFamilyName, GenericFamily, LayoutContext, StyleProperty};

use crate::Color;

/// Which typeface to use.
///
/// rugkit uses the system UI face for all text by default (SF Pro on macOS), loaded from the
/// system and never bundled. Fonts with an optical-size axis use the design for the text's
/// point size automatically. Apps can register their own font files with [`register_font`]
/// or [`register_font_file`] and use them by name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum FontFamily {
    /// The system UI face (SF Pro on macOS). The default.
    #[default]
    Ui,
    /// The rounded variant of the UI face (SF Pro Rounded on macOS).
    UiRounded,
    /// Monospaced face.
    Monospace,
    /// A family by name: one registered with [`register_font`] or [`register_font_file`],
    /// or one installed on the system.
    Named(String),
}

/// Font weight on the CSS scale (`100.0` thin to `900.0` black).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FontWeight(pub f32);

impl FontWeight {
    /// 300.
    pub const LIGHT: Self = Self(300.0);
    /// 400.
    pub const REGULAR: Self = Self(400.0);
    /// 500.
    pub const MEDIUM: Self = Self(500.0);
    /// 600.
    pub const SEMIBOLD: Self = Self(600.0);
    /// 700.
    pub const BOLD: Self = Self(700.0);
    /// 800.
    pub const HEAVY: Self = Self(800.0);
    /// 900.
    pub const BLACK: Self = Self(900.0);
}

impl Default for FontWeight {
    fn default() -> Self {
        Self::REGULAR
    }
}

/// How a run of text looks.
///
/// ```
/// use rugkit_render::{Color, FontWeight, TextStyle};
///
/// let title = TextStyle::new(32.0).weight(FontWeight::BOLD).color(Color::WHITE);
/// assert_eq!(title.size, 32.0);
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    /// Typeface.
    pub family: FontFamily,
    /// Font size in logical pixels.
    pub size: f32,
    /// Weight.
    pub weight: FontWeight,
    /// Text colour.
    pub color: Color,
    /// Line height as a multiple of the font size.
    pub line_height: f32,
    /// Extra space between letters, in logical pixels (negative tightens).
    pub letter_spacing: f32,
    /// Gives every digit the same width (OpenType `tnum`, CSS `tabular-nums`), so numbers
    /// that change (a clock, a counter, a column of figures) keep their width and stay
    /// aligned. Fonts without tabular figures ignore it.
    pub tabular_numbers: bool,
}

impl TextStyle {
    /// The UI face at `size`, regular weight, black, line height 1.25.
    pub fn new(size: f32) -> Self {
        Self {
            family: FontFamily::Ui,
            size,
            weight: FontWeight::REGULAR,
            color: Color::BLACK,
            line_height: 1.25,
            letter_spacing: 0.0,
            tabular_numbers: false,
        }
    }

    /// Sets the typeface.
    pub fn family(mut self, family: FontFamily) -> Self {
        self.family = family;
        self
    }

    /// Sets the weight.
    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = weight;
        self
    }

    /// Sets the colour.
    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// Sets the line height as a multiple of the font size.
    pub fn line_height(mut self, line_height: f32) -> Self {
        self.line_height = line_height;
        self
    }

    /// Sets the letter spacing in logical pixels.
    pub fn letter_spacing(mut self, letter_spacing: f32) -> Self {
        self.letter_spacing = letter_spacing;
        self
    }

    /// Gives every digit the same width (sets [`TextStyle::tabular_numbers`]).
    pub fn tabular_numbers(mut self) -> Self {
        self.tabular_numbers = true;
        self
    }
}

impl Default for TextStyle {
    fn default() -> Self {
        Self::new(15.0)
    }
}

const ROUNDED_FAMILY: &str = "rugkit UI Rounded";

// ---- App fonts ----------------------------------------------------------------------------

/// Why [`register_font`] or [`register_font_file`] failed.
#[derive(Debug)]
pub enum FontError {
    /// The file couldn't be read.
    Io(std::io::Error),
    /// The data holds no font rugkit can use (not TrueType, OpenType or a collection of them).
    NotAFont,
}

impl std::fmt::Display for FontError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(err) => write!(f, "couldn't read font file: {err}"),
            Self::NotAFont => f.write_str("not a font file"),
        }
    }
}

impl std::error::Error for FontError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::NotAFont => None,
        }
    }
}

/// Fonts the app registered, shared by every [`TextSystem`] in the process.
#[derive(Default)]
struct AppFonts {
    blobs: Vec<parley::fontique::Blob<u8>>,
    families: Vec<String>,
}

fn app_fonts() -> &'static Mutex<AppFonts> {
    static FONTS: std::sync::OnceLock<Mutex<AppFonts>> = std::sync::OnceLock::new();
    FONTS.get_or_init(Mutex::default)
}

/// Makes the fonts in `data` (a TrueType or OpenType font, or a collection of them)
/// available to all text in the app, by family name through [`FontFamily::Named`]. Returns
/// the family names it found.
///
/// The bytes are shared, never copied, so registering a `&'static [u8]` from
/// `include_bytes!` costs no memory beyond the binary itself. Register fonts before you show
/// text that uses them; text laid out earlier is laid out again with the new fonts.
///
/// ```no_run
/// use rugkit_render::{FontFamily, TextStyle, register_font};
///
/// // In your app: static INTER: &[u8] = include_bytes!("../fonts/Inter.ttf");
/// # static INTER: &[u8] = &[];
/// let families = register_font(INTER)?;
/// assert_eq!(families, ["Inter"]);
/// let body = TextStyle::new(15.0).family(FontFamily::Named("Inter".into()));
/// # Ok::<(), rugkit_render::FontError>(())
/// ```
pub fn register_font(
    data: impl AsRef<[u8]> + Send + Sync + 'static,
) -> Result<Vec<String>, FontError> {
    add_app_font(parley::fontique::Blob::new(Arc::new(data)))
}

/// Like [`register_font`], for a font file on disk. The file is memory-mapped, not read into
/// memory, so only the parts of it that are used take up RAM. Don't modify the file while the
/// app is running.
pub fn register_font_file(path: impl AsRef<Path>) -> Result<Vec<String>, FontError> {
    let path = path.as_ref();
    // Surface a clear error for a missing file; fontique only says "no data".
    std::fs::metadata(path).map_err(FontError::Io)?;
    let blob = map_font_file(path).ok_or_else(|| {
        FontError::Io(std::io::Error::other(format!(
            "couldn't map {}",
            path.display()
        )))
    })?;
    add_app_font(blob)
}

/// Memory-maps a font file through fontique (which owns the mapping code).
fn map_font_file(path: &Path) -> Option<parley::fontique::Blob<u8>> {
    use parley::fontique::{SourceCache, SourceId, SourceInfo, SourceKind};
    let source = SourceInfo::new(SourceId::new(), SourceKind::Path(Arc::from(path)));
    SourceCache::default().get(&source)
}

fn add_app_font(blob: parley::fontique::Blob<u8>) -> Result<Vec<String>, FontError> {
    let mut probe = parley::fontique::Collection::new(parley::fontique::CollectionOptions {
        shared: false,
        system_fonts: false,
    });
    let ids: Vec<_> = probe
        .register_fonts(blob.clone(), None)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let mut names: Vec<String> = ids
        .into_iter()
        .filter_map(|id| probe.family_name(id).map(str::to_owned))
        .collect();
    names.dedup();
    if names.is_empty() {
        return Err(FontError::NotAFont);
    }
    let mut fonts = app_fonts().lock().unwrap_or_else(|e| e.into_inner());
    fonts.blobs.push(blob);
    for name in &names {
        if !fonts.families.iter().any(|f| f.eq_ignore_ascii_case(name)) {
            fonts.families.push(name.clone());
        }
    }
    Ok(names)
}
const CACHE_SWEEP_FRAMES: u64 = 120;

/// Everything besides the text itself that affects a layout, with floats as bits so it can
/// be hashed and compared exactly.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct LayoutParams {
    family: FontFamily,
    size: u32,
    weight: u32,
    line_height: u32,
    letter_spacing: u32,
    tabular_numbers: bool,
    max_width: Option<u64>,
    scale: u32,
}

/// [`LayoutParams`] borrowing the family, so cache lookups don't allocate.
#[derive(Hash)]
struct LayoutKey<'a> {
    family: &'a FontFamily,
    size: u32,
    weight: u32,
    line_height: u32,
    letter_spacing: u32,
    tabular_numbers: bool,
    max_width: Option<u64>,
    scale: u32,
}

impl<'a> LayoutKey<'a> {
    fn new(style: &'a TextStyle, max_width: Option<f64>, scale: f32) -> Self {
        Self {
            family: &style.family,
            size: style.size.to_bits(),
            weight: style.weight.0.to_bits(),
            line_height: style.line_height.to_bits(),
            letter_spacing: style.letter_spacing.to_bits(),
            tabular_numbers: style.tabular_numbers,
            max_width: max_width.map(f64::to_bits),
            scale: scale.to_bits(),
        }
    }

    fn matches(&self, p: &LayoutParams) -> bool {
        *self.family == p.family
            && self.size == p.size
            && self.weight == p.weight
            && self.line_height == p.line_height
            && self.letter_spacing == p.letter_spacing
            && self.tabular_numbers == p.tabular_numbers
            && self.max_width == p.max_width
            && self.scale == p.scale
    }

    fn to_owned(&self) -> LayoutParams {
        LayoutParams {
            family: self.family.clone(),
            size: self.size,
            weight: self.weight,
            line_height: self.line_height,
            letter_spacing: self.letter_spacing,
            tabular_numbers: self.tabular_numbers,
            max_width: self.max_width,
            scale: self.scale,
        }
    }
}

struct CachedLayout {
    text: String,
    params: LayoutParams,
    layout: parley::Layout<()>,
    last_used: u64,
}
const UI_FAMILY: &str = "rugkit UI";
const MONO_FAMILY: &str = "rugkit UI Mono";

/// Owns fonts and shaping state. Create one per app and reuse it across frames.
pub struct TextSystem {
    pub(crate) fonts: FontContext,
    pub(crate) layouts: LayoutContext<()>,
    cache: HashMap<u64, CachedLayout>,
    frame: u64,
    has_rounded: Option<bool>,
    has_ui: Option<bool>,
    has_mono: Option<bool>,
    system_fonts_loaded: bool,
    /// How many of the app's registered fonts this system has loaded.
    app_fonts_seen: usize,
    /// Family names of the app fonts loaded so far.
    app_families: Vec<String>,
}

impl std::fmt::Debug for TextSystem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextSystem")
            .field("has_ui", &self.has_ui)
            .field("has_rounded", &self.has_rounded)
            .field("system_fonts_loaded", &self.system_fonts_loaded)
            .finish_non_exhaustive()
    }
}

impl Default for TextSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl TextSystem {
    /// Creates a text system. Fonts load on first use: the system UI face for the default
    /// family, the app's registered fonts, and full system font discovery only when a family
    /// or a fallback glyph needs it.
    pub fn new() -> Self {
        let fonts = FontContext {
            collection: parley::fontique::Collection::new(parley::fontique::CollectionOptions {
                shared: false,
                system_fonts: false,
            }),
            source_cache: parley::fontique::SourceCache::default(),
        };
        Self {
            fonts,
            layouts: LayoutContext::new(),
            cache: HashMap::new(),
            frame: 0,
            has_rounded: None,
            has_ui: None,
            has_mono: None,
            system_fonts_loaded: false,
            app_fonts_seen: 0,
            app_families: Vec::new(),
        }
    }

    /// Loads fonts the app registered since the last call. Cached layouts are dropped when
    /// there are new ones, since they may have used fallback fonts.
    fn sync_app_fonts(&mut self) {
        let fonts = app_fonts().lock().unwrap_or_else(|e| e.into_inner());
        if fonts.blobs.len() == self.app_fonts_seen {
            return;
        }
        for blob in &fonts.blobs[self.app_fonts_seen..] {
            self.fonts.collection.register_fonts(blob.clone(), None);
        }
        self.app_fonts_seen = fonts.blobs.len();
        self.app_families.clone_from(&fonts.families);
        drop(fonts);
        self.cache.clear();
    }

    fn ensure_system_fonts(&mut self) {
        if !self.system_fonts_loaded {
            self.fonts.collection.load_system_fonts();
            self.system_fonts_loaded = true;
        }
    }

    fn ensure_family_loaded(&mut self, family: &FontFamily) {
        self.sync_app_fonts();
        match family {
            FontFamily::UiRounded => {
                let loaded = *self.has_rounded.get_or_insert_with(|| {
                    register_system_face(&mut self.fonts, ROUNDED_FONT_PATH, ROUNDED_FAMILY)
                });
                if !loaded {
                    self.ensure_system_fonts();
                }
            }
            FontFamily::Ui => {
                let loaded = *self.has_ui.get_or_insert_with(|| {
                    register_system_face(&mut self.fonts, UI_FONT_PATH, UI_FAMILY)
                });
                if !loaded {
                    self.ensure_system_fonts();
                }
            }
            FontFamily::Monospace => {
                let loaded = *self.has_mono.get_or_insert_with(|| {
                    register_system_face(&mut self.fonts, MONO_FONT_PATH, MONO_FAMILY)
                });
                if !loaded {
                    self.ensure_system_fonts();
                }
            }
            FontFamily::Named(name) => {
                let registered = self
                    .app_families
                    .iter()
                    .any(|f| f.eq_ignore_ascii_case(name));
                if !registered {
                    self.ensure_system_fonts();
                }
            }
        }
    }

    /// Returns the caret's horizontal offset in a shaped single line, in logical pixels.
    ///
    /// `byte_index` is a UTF-8 offset and `scale` is physical pixels per logical pixel.
    pub fn text_x_for_byte(
        &mut self,
        text: &str,
        byte_index: usize,
        style: &TextStyle,
        scale: f64,
    ) -> f64 {
        use parley::{editing::Cursor, layout::Affinity};
        let layout = self.layout(text, style, None, scale as f32);
        let caret =
            Cursor::from_byte_index(layout, byte_index, Affinity::Downstream).geometry(layout, 0.0);
        caret.x0 / scale
    }

    /// Returns the UTF-8 byte offset hit at `x` logical pixels in a shaped single line.
    ///
    /// `scale` is physical pixels per logical pixel.
    pub fn text_byte_for_x(&mut self, text: &str, x: f64, style: &TextStyle, scale: f64) -> usize {
        use parley::editing::Cursor;
        let layout = self.layout(text, style, None, scale as f32);
        let y = (layout.height() * 0.5).max(0.0);
        Cursor::from_point(layout, (x * scale) as f32, y).index()
    }

    /// Advances the cache clock. Layouts unused for a while are evicted.
    pub(crate) fn begin_frame(&mut self) {
        self.frame += 1;
        if self.frame.is_multiple_of(CACHE_SWEEP_FRAMES) {
            let frame = self.frame;
            self.cache
                .retain(|_, e| frame - e.last_used < CACHE_SWEEP_FRAMES);
        }
    }

    /// Returns the layout of `text` at `scale` physical pixels per logical pixel, reusing a
    /// cached layout when the same text and style were laid out recently.
    pub(crate) fn layout(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: Option<f64>,
        scale: f32,
    ) -> &parley::Layout<()> {
        let params = LayoutKey::new(style, max_width, scale);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut hasher);
        params.hash(&mut hasher);
        let key = hasher.finish();
        let hit = self
            .cache
            .get(&key)
            .is_some_and(|e| e.text == text && params.matches(&e.params));
        if !hit {
            let params = params.to_owned();
            let layout = self.build_layout(text, style, max_width, scale);
            self.cache.insert(
                key,
                CachedLayout {
                    text: text.to_owned(),
                    params,
                    layout,
                    last_used: self.frame,
                },
            );
        }
        let entry = self.cache.get_mut(&key).expect("inserted above");
        entry.last_used = self.frame;
        &entry.layout
    }

    fn build_layout(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: Option<f64>,
        scale: f32,
    ) -> parley::Layout<()> {
        self.ensure_family_loaded(&style.family);
        let layout = self.shape_layout(text, style, max_width, scale);
        if !self.system_fonts_loaded && has_missing_glyph(&layout) {
            self.ensure_system_fonts();
            return self.shape_layout(text, style, max_width, scale);
        }
        layout
    }

    fn shape_layout(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: Option<f64>,
        scale: f32,
    ) -> parley::Layout<()> {
        let families = self.families(&style.family);
        let mut builder = self
            .layouts
            .ranged_builder(&mut self.fonts, text, scale, true);
        builder.push_default(StyleProperty::FontFamily(parley::FontFamily::List(
            Cow::Owned(families),
        )));
        builder.push_default(StyleProperty::FontSize(style.size));
        builder.push_default(StyleProperty::FontWeight(parley::FontWeight::new(
            style.weight.0,
        )));
        builder.push_default(StyleProperty::LineHeight(
            parley::LineHeight::FontSizeRelative(style.line_height),
        ));
        builder.push_default(StyleProperty::LetterSpacing(style.letter_spacing));
        // Automatic optical sizing, as CoreText and CSS `font-optical-sizing: auto` do: fonts
        // with an optical-size axis (SF Pro among them) use the design drawn for this point
        // size, so small text gets the open, loosely spaced text cut instead of the display
        // cut. Fonts without the axis ignore it.
        let optical_size = [parley::FontVariation::new(
            parley::setting::Tag::new(b"opsz"),
            style.size,
        )];
        builder.push_default(StyleProperty::FontVariations(parley::FontVariations::List(
            Cow::Borrowed(&optical_size),
        )));
        if style.tabular_numbers {
            let tabular = [parley::FontFeature::new(
                parley::setting::Tag::new(b"tnum"),
                1,
            )];
            builder.push_default(StyleProperty::FontFeatures(parley::FontFeatures::List(
                Cow::Borrowed(&tabular),
            )));
        }
        let mut layout = builder.build(text);
        layout.break_all_lines(max_width.map(|w| (w * f64::from(scale)) as f32));
        layout
    }

    fn families(&self, family: &FontFamily) -> Vec<FontFamilyName<'static>> {
        let named = |n: &'static str| FontFamilyName::Named(Cow::Borrowed(n));
        let mut list = Vec::with_capacity(3);
        match family {
            FontFamily::UiRounded => {
                if self.has_rounded == Some(true) {
                    list.push(named(ROUNDED_FAMILY));
                }
                list.push(FontFamilyName::Generic(GenericFamily::UiRounded));
                list.push(FontFamilyName::Generic(GenericFamily::SystemUi));
            }
            FontFamily::Ui => {
                if self.has_ui == Some(true) {
                    list.push(named(UI_FAMILY));
                }
                list.push(FontFamilyName::Generic(GenericFamily::SystemUi));
            }
            FontFamily::Monospace => {
                if self.has_mono == Some(true) {
                    list.push(named(MONO_FAMILY));
                }
                list.push(FontFamilyName::Generic(GenericFamily::UiMonospace));
                list.push(FontFamilyName::Generic(GenericFamily::Monospace));
            }
            FontFamily::Named(name) => {
                list.push(FontFamilyName::Named(Cow::Owned(name.clone())));
                list.push(FontFamilyName::Generic(GenericFamily::SystemUi));
            }
        }
        list
    }
}

fn has_missing_glyph(layout: &parley::Layout<()>) -> bool {
    for line in layout.lines() {
        for item in line.items() {
            if let parley::PositionedLayoutItem::GlyphRun(glyph_run) = item
                && glyph_run.positioned_glyphs().any(|g| g.id == 0)
            {
                return true;
            }
        }
    }
    false
}

#[cfg(target_os = "macos")]
const ROUNDED_FONT_PATH: Option<&str> = Some("/System/Library/Fonts/SFNSRounded.ttf");
#[cfg(target_os = "macos")]
const UI_FONT_PATH: Option<&str> = Some("/System/Library/Fonts/SFNS.ttf");
#[cfg(target_os = "macos")]
const MONO_FONT_PATH: Option<&str> = Some("/System/Library/Fonts/SFNSMono.ttf");
#[cfg(windows)]
const UI_FONT_PATH: Option<&str> = Some(r"C:\Windows\Fonts\SegUIVar.ttf");
#[cfg(windows)]
const MONO_FONT_PATH: Option<&str> = Some(r"C:\Windows\Fonts\CascadiaMono.ttf");
#[cfg(not(target_os = "macos"))]
const ROUNDED_FONT_PATH: Option<&str> = None;
#[cfg(not(any(target_os = "macos", windows)))]
const UI_FONT_PATH: Option<&str> = None;
#[cfg(not(any(target_os = "macos", windows)))]
const MONO_FONT_PATH: Option<&str> = None;

/// Maps a font file that ships with the OS and registers it under a stable family name.
/// Mapping (rather than reading) keeps the file out of the app's memory footprint: only the
/// tables in use are paged in, and the OS can drop them again. Returns `false` (and the
/// generic fallbacks apply) if the file isn't there.
fn register_system_face(fonts: &mut FontContext, path: Option<&str>, family: &str) -> bool {
    let Some(path) = path else { return false };
    match map_font_file(Path::new(path)) {
        Some(blob) => {
            let registered = fonts.collection.register_fonts(
                blob,
                Some(parley::fontique::FontInfoOverride {
                    family_name: Some(family),
                    ..Default::default()
                }),
            );
            !registered.is_empty()
        }
        None => {
            log::warn!("rugkit: couldn't load system font {path}; using fallback");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_data_that_is_not_a_font() {
        assert!(matches!(
            register_font(b"definitely not a font".as_slice()),
            Err(FontError::NotAFont)
        ));
        assert!(matches!(
            register_font_file("/no/such/font.ttf"),
            Err(FontError::Io(_))
        ));
    }

    #[test]
    fn default_family_is_the_plain_ui_face() {
        assert_eq!(TextStyle::new(12.0).family, FontFamily::Ui);
        assert_eq!(FontFamily::default(), FontFamily::Ui);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn registered_family_resolves_without_system_font_discovery() {
        let families = register_font_file("/System/Library/Fonts/Monaco.ttf").expect("Monaco");
        assert_eq!(families, ["Monaco"]);
        // Registering again is harmless.
        register_font_file("/System/Library/Fonts/Monaco.ttf").expect("Monaco again");

        let mut text = TextSystem::new();
        let style = TextStyle::new(14.0).family(FontFamily::Named("monaco".into()));
        let layout = text.layout("Registered", &style, None, 2.0);
        assert!(!has_missing_glyph(layout));
        assert!(layout.width() > 0.0);
        assert!(
            !text.system_fonts_loaded,
            "a registered family needs no discovery"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn small_text_uses_the_optical_size_for_its_point_size() {
        // SF Pro's text design (small sizes) sets wider per em than its display design.
        let mut text = TextSystem::new();
        let mut per_em = |size: f32| {
            let style = TextStyle::new(size);
            f64::from(
                text.layout("Groceries 12,480.50", &style, None, 1.0)
                    .width(),
            ) / f64::from(size)
        };
        let (small, large) = (per_em(12.0), per_em(72.0));
        assert!(
            small > large * 1.02,
            "12 pt {small:.3}/em vs 72 pt {large:.3}/em"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn tabular_numbers_give_every_digit_the_same_width() {
        // SF Pro's default digits are proportional: a 1 is narrower than an 8.
        let mut text = TextSystem::new();
        let mut width = |s: &str, style: &TextStyle| text.layout(s, style, None, 1.0).width();
        let plain = TextStyle::new(17.0);
        let tabular = TextStyle::new(17.0).tabular_numbers();
        assert!(width("1111", &plain) < width("8888", &plain) - 1.0);
        assert!((width("1111", &tabular) - width("8888", &tabular)).abs() < 0.01);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn fonts_registered_later_reach_existing_text_systems() {
        let mut text = TextSystem::new();
        let style = TextStyle::new(14.0).family(FontFamily::Named("Geneva".into()));
        let _ = text.layout("before", &style, None, 2.0);
        register_font_file("/System/Library/Fonts/Geneva.ttf").expect("Geneva");
        let _ = text.layout("after", &style, None, 2.0);
        assert!(text.app_families.iter().any(|f| f == "Geneva"));
    }
}

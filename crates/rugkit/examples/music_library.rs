//! A music player's library screen: navigation rail, album cover, search, a header with
//! actions, a 300-row song list with cover thumbnails, and a player bar.
//!
//! It exercises app-provided fonts (an icon font used through ligatures), background image
//! decoding with a shared cache, clipped rounded panes, elided text, a virtualised list with
//! hover highlight, and flat buttons, and is the reference screen rugkit is compared against
//! other toolkits with (see `PLAN.md` § Status).
//!
//! ```bash
//! cargo run --release --example music_library [--playing] [--browsing] [assets-dir]
//! ```
//!
//! With `--playing` a track plays: like a media app, a 1 s timer advances the player bar's
//! elapsed and remaining times and its progress bar, and nothing else changes. With
//! `--browsing` the list's thumbnails are replaced by newly decoded ones a few times in the
//! first seconds, as when search results come in, and the list glides to its new place; then
//! it rests. Together they show what a burst of work leaves behind in a ticking window.
//!
//! The assets folder holds `covers/cover00.jpg` … `cover39.jpg` and `fonts/` with
//! `Roboto.ttf`, `GoogleSansFlex.ttf` and `MaterialSymbolsRounded.ttf`. It's the first
//! argument that isn't a flag, else `$MUSIC_LIBRARY_ASSETS`, else `../spinwave-ui-baseline/assets` next to this
//! repository. Missing covers show as grey placeholders; missing fonts fall back to the
//! system face (and icon names show as words).
//!
//! For benchmarks it prints `first-frame-ms N` to stderr when the first frame is presented.
//! With `SPIKE_AUTOSCROLL=1` it waits 3 s, scrolls the list top to bottom over 10 s from a
//! 16 ms timer, prints `scroll frames=N secs=S fps=F worst-ms=W` (presented frames and the
//! longest gap between two of them), scrolls back to the top, stops the timer and goes idle.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rugkit::images::{ImageRequest, ImageState, load_image};
use rugkit::prelude::*;
use rugkit::{Button, InputEvent, Stack, Text, Ui, WakeHandle, register_font_file};

const ROWS: usize = 300;
const COVERS: usize = 40;
const ROW_HEIGHT: f64 = 72.0;
const SCROLL_DELAY: Duration = Duration::from_secs(3);
const SCROLL_TIME: Duration = Duration::from_secs(10);
const SCROLL_TICK: Duration = Duration::from_millis(16);
/// The playing track: its length and where `--playing` starts it, in seconds.
const TRACK_LENGTH: u32 = 160;
/// `--browsing`: how often the list's images are replaced, how far apart, and how long the
/// list glides each time.
const PAGES: u32 = 4;
const PAGE_EVERY: Duration = Duration::from_secs(1);
const PAGE_GLIDE: Duration = Duration::from_millis(500);
const TRACK_START: u32 = 129;

const ARTISTS: [&str; 8] = [
    "Yeat",
    "Travis Scott",
    "Maxed Tunes",
    "Glass Coast",
    "Neon Tide",
    "Kanye West",
    "Ty Dolla Sign",
    "Playboi Carti",
];

// Palette (a Material 3 dark scheme).
const SURFACE: Color = Color::rgb8(0x11, 0x13, 0x18);
const CONTAINER: Color = Color::rgb8(0x1d, 0x20, 0x24);
const CONTAINER_HIGH: Color = Color::rgb8(0x28, 0x2a, 0x2f);
const PRIMARY: Color = Color::rgb8(0xaa, 0xc7, 0xff);
const ON_PRIMARY: Color = Color::rgb8(0x0a, 0x30, 0x5f);
const SECONDARY_CONTAINER: Color = Color::rgb8(0x3e, 0x47, 0x59);
const ON_SURFACE: Color = Color::rgb8(0xe2, 0xe2, 0xe9);
const ON_SURFACE_VARIANT: Color = Color::rgb8(0xc4, 0xc6, 0xd0);
const BRAND: Color = Color::rgb8(0x2f, 0x6b, 0xf0);
const PLACEHOLDER: Color = Color::rgb8(0x33, 0x36, 0x3d);
const AVATAR: Color = Color::rgb8(0xc8, 0x57, 0x1a);

struct Song {
    title: String,
    artist: &'static str,
    duration: String,
}

fn songs() -> Vec<Song> {
    (0..ROWS)
        .map(|i| Song {
            title: format!("Song title number {} (Extended Mix)", i + 1),
            artist: ARTISTS[i % ARTISTS.len()],
            duration: format!("{}:{:02}", 2 + i % 3, (i * 7) % 60),
        })
        .collect()
}

fn assets_dir() -> PathBuf {
    std::env::args_os()
        .skip(1)
        .find(|a| !a.to_string_lossy().starts_with("--"))
        .or_else(|| std::env::var_os("MUSIC_LIBRARY_ASSETS"))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../spinwave-ui-baseline/assets")
        })
}

fn cover_path(i: usize) -> PathBuf {
    assets_dir()
        .join("covers")
        .join(format!("cover{:02}.jpg", i % COVERS))
}

// Fonts: Roboto for text, Google Sans Flex for the title, Material Symbols for icons.
const TEXT_FONT: &str = "Roboto";
const TITLE_FONT: &str = "Google Sans Flex";
const ICON_FONT: &str = "Material Symbols Rounded";

fn load_fonts() {
    let fonts = assets_dir().join("fonts");
    for file in [
        "Roboto.ttf",
        "GoogleSansFlex.ttf",
        "MaterialSymbolsRounded.ttf",
    ] {
        if let Err(err) = register_font_file(fonts.join(file)) {
            eprintln!("music_library: {file}: {err}");
        }
    }
}

fn font(name: &str) -> FontFamily {
    FontFamily::Named(name.into())
}

/// Text in the app's text face.
fn label(content: &'static str, size: f32, weight: FontWeight, color: Color) -> Text {
    text(content)
        .size(size)
        .weight(weight)
        .family(font(TEXT_FONT))
        .color(color)
}

/// An icon from the icon font, by ligature name (`"home"`, `"play_arrow"`, …).
fn glyph(name: &'static str, size: f32, color: Color) -> Text {
    text(name).size(size).family(font(ICON_FONT)).color(color)
}

/// A player bar time that follows the playing position.
fn time_label(content: impl Fn() -> String + 'static) -> Text {
    text(content)
        .size(13.0)
        .family(font(TEXT_FONT))
        .tabular_numbers()
        .color(ON_SURFACE_VARIANT)
}

const fn insets(top: f64, right: f64, bottom: f64, left: f64) -> Insets {
    Insets {
        top,
        right,
        bottom,
        left,
    }
}

fn spacer() -> Stack {
    column(()).grow(1.0)
}

// ---- Rail -------------------------------------------------------------------------------

fn rail_item(name: &'static str, title: &'static str, active: bool) -> Stack {
    let pill = row((glyph(name, 24.0, ON_SURFACE),))
        .justify(Justify::Center)
        .width(56.0)
        .height(32.0)
        .radius(16.0)
        .background(if active {
            SECONDARY_CONTAINER
        } else {
            Color::TRANSPARENT
        });
    let weight = if active {
        FontWeight::BOLD
    } else {
        FontWeight::MEDIUM
    };
    column((pill, label(title, 12.0, weight, ON_SURFACE))).gap(4.0)
}

fn rail() -> Stack {
    column((
        row((glyph("graphic_eq", 28.0, Color::WHITE),))
            .justify(Justify::Center)
            .width(56.0)
            .height(56.0)
            .radius(16.0)
            .background(BRAND),
        rail_item("home", "Home", true),
        rail_item("library_music", "Library", false),
        rail_item("history", "History", false),
        rail_item("settings", "Settings", false),
        spacer(),
        row((glyph("person", 24.0, Color::WHITE),))
            .justify(Justify::Center)
            .width(48.0)
            .height(48.0)
            .radius(24.0)
            .background(AVATAR),
    ))
    .gap(20.0)
    .padding(insets(8.0, 0.0, 0.0, 0.0))
    .width(80.0)
}

// ---- Cover pane -------------------------------------------------------------------------

fn cover_pane() -> Stack {
    let chip = row((label("Track 1 of 300", 13.0, FontWeight::MEDIUM, SURFACE),))
        .height(32.0)
        .padding(Insets::symmetric(0.0, 12.0))
        .radius(16.0)
        .background(ON_SURFACE);
    zstack((
        column(()).width(360.0),
        image(ImageRequest::file(cover_path(0))).fit(ImageFit::Cover),
        column((chip,))
            .align(Align::Start)
            .justify(Justify::Start)
            .padding(12.0),
    ))
    .radius(28.0)
    .background(CONTAINER)
    .clip()
}

// ---- Header -----------------------------------------------------------------------------

fn search_pill() -> Stack {
    row((
        glyph("search", 24.0, ON_SURFACE),
        label(
            "Search songs, artists, albums",
            16.0,
            FontWeight::REGULAR,
            ON_SURFACE_VARIANT,
        ),
        spacer(),
    ))
    .gap(12.0)
    .padding(insets(0.0, 0.0, 0.0, 16.0))
    .height(56.0)
    .radius(28.0)
    .background(CONTAINER_HIGH)
    .fill_width()
}

fn pill(name: &'static str, title: &'static str, bg: Option<Color>, fg: Color) -> Button {
    let b = button(title)
        .flat()
        .leading(glyph(name, 24.0, fg))
        .label_family(font(TEXT_FONT))
        .label_size(18.0)
        .label_weight(FontWeight::SEMIBOLD)
        .label_color(fg)
        .height(56.0)
        .padding(Insets::symmetric(0.0, 28.0));
    match bg {
        Some(bg) => b.tint(bg),
        None => b.border(1.0, ON_SURFACE_VARIANT),
    }
}

fn header() -> Stack {
    column((
        row((
            row((label("Now playing", 15.0, FontWeight::REGULAR, PRIMARY),))
                .height(32.0)
                .padding(Insets::symmetric(0.0, 12.0))
                .radius(8.0)
                .background(SECONDARY_CONTAINER),
            label(
                "Live home • 300 tracks",
                15.0,
                FontWeight::REGULAR,
                ON_SURFACE,
            ),
        ))
        .gap(12.0),
        label("Money so big", 64.0, FontWeight::BOLD, ON_SURFACE).family(font(TITLE_FONT)),
        label(
            "Yeat    Up next: Get Busy",
            16.0,
            FontWeight::REGULAR,
            ON_SURFACE_VARIANT,
        ),
        row((
            pill("play_arrow", "Play", Some(PRIMARY), ON_PRIMARY),
            pill("shuffle", "Shuffle", Some(SECONDARY_CONTAINER), ON_SURFACE),
            pill("sensors", "Start radio", None, ON_SURFACE),
        ))
        .gap(12.0),
    ))
    .gap(12.0)
    .align(Align::Start)
    .padding(insets(8.0, 0.0, 0.0, 0.0))
    .fill_width()
}

// ---- Song list --------------------------------------------------------------------------

/// Row thumbnails at the display's pixel size, built once per scale.
#[derive(Default)]
struct Thumbs {
    scale: f64,
    page: u32,
    requests: Vec<ImageRequest>,
}

impl Thumbs {
    fn get(&mut self, scale: f64, page: u32, i: usize) -> &ImageRequest {
        if self.scale != scale || self.page != page || self.requests.is_empty() {
            // Each page asks for a slightly different size, so its images are new ones.
            let px = (56.0 * scale).ceil() as u32 + page;
            self.scale = scale;
            self.page = page;
            self.requests = (0..COVERS)
                .map(|c| {
                    ImageRequest::file(cover_path(c))
                        .size(px, px)
                        .fit(ImageFit::Cover)
                })
                .collect();
        }
        &self.requests[i % COVERS]
    }
}

fn song_list(scroll: ListScroll, page: Signal<u32>) -> Stack {
    let songs = songs();
    let thumbs = RefCell::new(Thumbs::default());
    let title_style = TextStyle::new(16.0)
        .family(font(TEXT_FONT))
        .color(ON_SURFACE);
    let artist_style = TextStyle::new(14.0)
        .family(font(TEXT_FONT))
        .color(ON_SURFACE_VARIANT);
    // Line heights, measured on first paint.
    let lines = std::cell::Cell::new(None::<(f64, f64)>);

    let list = virtual_list(ROWS, ROW_HEIGHT, move |p, i, rect| {
        let song = &songs[i];
        let (title_h, artist_h) = match lines.get() {
            Some(l) => l,
            None => {
                let l = (
                    p.measure_text("Ag", None, &title_style).height,
                    p.measure_text("Ag", None, &artist_style).height,
                );
                lines.set(Some(l));
                l
            }
        };
        let art = Rect::from_xywh(rect.x0 + 28.0, rect.y0 + 8.0, 56.0, 56.0);
        let ready = load_image(thumbs.borrow_mut().get(p.scale(), page.get(), i));
        match ready {
            ImageState::Ready(img) => p.draw_image_fit(art, 14.0, &img, ImageFit::Cover),
            _ => p.fill_rect(art, 14.0, PLACEHOLDER),
        }

        let duration_w = p.measure_text(&song.duration, None, &artist_style).width;
        let right = rect.x1 - 28.0;
        let text_x = art.x1 + 16.0;
        let text_w = (right - duration_w - 16.0 - text_x).max(0.0);
        let top = rect.y0 + (ROW_HEIGHT - title_h - artist_h) / 2.0;
        p.text_elided(&song.title, Point::new(text_x, top), text_w, &title_style);
        p.text_elided(
            song.artist,
            Point::new(text_x, top + title_h),
            text_w,
            &artist_style,
        );
        p.text(
            &song.duration,
            Point::new(right - duration_w, rect.y0 + (ROW_HEIGHT - artist_h) / 2.0),
            &artist_style,
        );
    })
    .scroll_position(scroll)
    .hover_background(CONTAINER_HIGH)
    .fill_width()
    // Start from nothing and take the card's spare height, so the list shrinks with the
    // window instead of pushing the player bar off screen.
    .height(0.0)
    .grow(1.0);

    column((
        row((label("Songs", 22.0, FontWeight::SEMIBOLD, ON_SURFACE),))
            .padding(insets(0.0, 0.0, 0.0, 28.0))
            .fill_width(),
        list,
    ))
    .align(Align::Stretch)
    .padding(insets(16.0, 0.0, 0.0, 0.0))
    .radius(28.0)
    .background(CONTAINER)
    .clip()
    .fill_width()
    .grow(1.0)
}

// ---- Player bar -------------------------------------------------------------------------

fn round_button(name: &'static str, size: f64, bg: Option<Color>, fg: Color) -> Button {
    let b = button("")
        .flat()
        .leading(glyph(name, (size / 2.0) as f32, fg))
        .width(size)
        .height(size)
        .a11y_label(name.replace('_', " "));
    match bg {
        Some(bg) => b.tint(bg),
        None => b,
    }
}

/// `m:ss`.
fn clock(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn player_bar(position: Signal<u32>) -> Stack {
    let controls = row((
        image(ImageRequest::file(cover_path(0)))
            .placeholder(PLACEHOLDER)
            .width(56.0)
            .height(56.0)
            .radius(16.0),
        column((
            label("Money so big", 16.0, FontWeight::SEMIBOLD, ON_SURFACE)
                .elide()
                .fill_width(),
            label("Yeat", 14.0, FontWeight::REGULAR, ON_SURFACE_VARIANT),
        ))
        .align(Align::Start)
        .width(160.0),
        round_button("favorite", 48.0, None, ON_SURFACE),
        spacer(),
        round_button("shuffle", 48.0, Some(SECONDARY_CONTAINER), ON_SURFACE),
        round_button("skip_previous", 48.0, Some(CONTAINER_HIGH), ON_SURFACE),
        round_button("play_arrow", 56.0, Some(PRIMARY), ON_PRIMARY),
        round_button("skip_next", 48.0, Some(CONTAINER_HIGH), ON_SURFACE),
        round_button("repeat", 48.0, None, ON_SURFACE),
        spacer(),
        round_button("volume_up", 48.0, None, ON_SURFACE),
        round_button("queue_music", 48.0, None, ON_SURFACE),
    ))
    .gap(16.0)
    .fill_width();

    let track = canvas(move |p, rect| {
        let progress = f64::from(position.get()) / f64::from(TRACK_LENGTH);
        let bar = Rect::from_xywh(
            rect.x0,
            rect.y0 + rect.height() / 2.0 - 2.0,
            rect.width(),
            4.0,
        );
        p.fill_rect(bar, 2.0, SECONDARY_CONTAINER);
        let done = Rect::from_xywh(bar.x0, bar.y0, bar.width() * progress, 4.0);
        p.fill_rect(done, 2.0, PRIMARY);
    })
    .height(16.0)
    .grow(1.0);
    let time_row = row((
        time_label(move || clock(position.get())),
        track,
        time_label(move || format!("-{}", clock(TRACK_LENGTH - position.get()))),
    ))
    .gap(12.0)
    .fill_width();

    column((controls, time_row))
        .gap(10.0)
        .padding(insets(14.0, 20.0, 12.0, 20.0))
        .height(120.0)
        .radius(28.0)
        .background(CONTAINER)
        .fill_width()
}

// ---- Screen and benchmark hooks ---------------------------------------------------------

fn screen(scroll: ListScroll, page: Signal<u32>, position: Signal<u32>) -> Stack {
    set_theme(Theme {
        background: SURFACE,
        surface: CONTAINER,
        ink: ON_SURFACE,
        ink_soft: ON_SURFACE_VARIANT,
        accent: PRIMARY,
        ..theme()
    });
    row((
        rail(),
        cover_pane(),
        column((
            search_pill(),
            header(),
            song_list(scroll, page),
            player_bar(position),
        ))
        .gap(12.0)
        .align(Align::Stretch)
        .grow(1.0),
    ))
    .gap(12.0)
    .padding(12.0)
    .align(Align::Stretch)
    .fill_width()
    .grow(1.0)
}

/// `SPIKE_AUTOSCROLL` state: scroll the list over [`SCROLL_TIME`] and time the frames.
struct AutoScroll {
    begin_at: Instant,
    started: Option<Instant>,
    frames: u32,
    last: Option<Instant>,
    worst: Duration,
    done: bool,
    /// Stops the timer thread.
    stop: Arc<AtomicBool>,
}

struct MusicLibrary {
    ui: Ui,
    launched: Instant,
    first_frame: bool,
    scroll: ListScroll,
    auto: Option<AutoScroll>,
    /// The playing position, in whole seconds.
    position: Signal<u32>,
    /// With `--playing`: when the track started playing.
    playing_since: Option<Instant>,
    /// The list's current set of thumbnails.
    page: Signal<u32>,
    /// With `--browsing`, until the last page has arrived: when it started.
    browsing_since: Option<Instant>,
}

impl MusicLibrary {
    /// Brings the screen up to now: moves the playing position on to the current second, and
    /// the autoscroll to where it should be. Runs on every wake and every frame.
    fn advance(&mut self) {
        if let Some(since) = self.playing_since {
            let secs = TRACK_START + since.elapsed().as_secs() as u32;
            self.position.set_if_changed(secs % TRACK_LENGTH);
        }
        let now = Instant::now();
        if let Some(since) = self.browsing_since
            && let Some(elapsed) = (now - since).checked_sub(PAGE_EVERY)
        {
            let page = (elapsed.as_secs_f64() / PAGE_EVERY.as_secs_f64()) as u32;
            let into = elapsed.saturating_sub(PAGE_EVERY * page);
            if page < PAGES {
                self.page.set_if_changed(page + 1);
                let glide = (into.as_secs_f64() / PAGE_GLIDE.as_secs_f64()).min(1.0);
                self.scroll
                    .scroll_to_fraction((f64::from(page) + glide) / f64::from(PAGES));
            } else {
                self.browsing_since = None;
            }
        }
        if let Some(auto) = self.auto.as_mut().filter(|a| !a.done)
            && now >= auto.begin_at
        {
            let start = *auto.started.get_or_insert(now);
            let t = (now - start).as_secs_f64() / SCROLL_TIME.as_secs_f64();
            if t <= 1.0 {
                self.scroll.scroll_to_fraction(t);
            } else {
                auto.done = true;
                auto.stop.store(true, Ordering::Relaxed);
                let secs = (now - start).as_secs_f64();
                eprintln!(
                    "scroll frames={} secs={:.1} fps={:.1} worst-ms={:.1}",
                    auto.frames,
                    secs,
                    f64::from(auto.frames) / secs,
                    auto.worst.as_secs_f64() * 1000.0
                );
                self.scroll.set_offset(0.0);
            }
        }
    }
}

impl App for MusicLibrary {
    fn attach(&mut self, wake: WakeHandle) {
        if let Some(auto) = &self.auto {
            // The scroll timer: after the delay, wake the window every 16 ms until stopped.
            let wake = wake.clone();
            let stop = auto.stop.clone();
            std::thread::spawn(move || {
                std::thread::sleep(SCROLL_DELAY);
                // Keep to the schedule: sleeping 16 ms each time would add the time a sleep
                // overshoots by, and tick only about 53 times a second.
                let mut due = Instant::now();
                while !stop.load(Ordering::Relaxed) {
                    wake.wake();
                    due += SCROLL_TICK;
                    std::thread::sleep(due.saturating_duration_since(Instant::now()));
                }
            });
        }
        if self.playing_since.is_some() {
            // The playback clock: wake the window once a second.
            let wake = wake.clone();
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                    wake.wake();
                }
            });
        }
        if self.browsing_since.is_some() {
            // Pace the glides until the last page has settled.
            let wake = wake.clone();
            std::thread::spawn(move || {
                let end = Instant::now() + PAGE_EVERY * (PAGES + 2);
                while Instant::now() < end {
                    wake.wake();
                    std::thread::sleep(SCROLL_TICK);
                }
            });
        }
        self.ui.attach(wake);
    }

    fn woken(&mut self) -> bool {
        self.advance();
        self.ui.woken()
    }

    fn draw(&mut self, painter: &mut Painter<'_>, frame: &FrameInfo) {
        self.advance();
        self.ui.draw(painter, frame);
    }

    fn frame_presented(&mut self, _frame: &FrameInfo) {
        let now = Instant::now();
        if !self.first_frame {
            self.first_frame = true;
            eprintln!("first-frame-ms {}", (now - self.launched).as_millis());
        }
        if let Some(auto) = self.auto.as_mut()
            && auto.started.is_some()
            && !auto.done
        {
            if let Some(last) = auto.last {
                auto.worst = auto.worst.max(now - last);
            }
            auto.last = Some(now);
            auto.frames += 1;
        }
    }

    fn event(&mut self, event: &InputEvent) {
        self.ui.event(event);
    }

    fn wants_frame(&self) -> bool {
        self.ui.wants_frame()
    }
}

fn main() -> Result<(), rugkit::Error> {
    let launched = Instant::now();
    load_fonts();
    let scroll = ListScroll::new();
    let auto = std::env::var_os("SPIKE_AUTOSCROLL").map(|_| AutoScroll {
        begin_at: launched + SCROLL_DELAY,
        started: None,
        frames: 0,
        last: None,
        worst: Duration::ZERO,
        done: false,
        stop: Arc::new(AtomicBool::new(false)),
    });
    let position = signal(TRACK_START);
    let page = signal(0);
    let flag = |name: &str| std::env::args().any(|a| a == name).then_some(launched);
    let playing_since = flag("--playing");
    let browsing_since = flag("--browsing");
    let list_scroll = scroll.clone();
    let app = MusicLibrary {
        ui: Ui::new(move || screen(list_scroll, page, position)),
        launched,
        first_frame: false,
        scroll,
        auto,
        position,
        playing_since,
        page,
        browsing_since,
    };
    rugkit::run(
        WindowOptions {
            title: "Music library".into(),
            // The fixed-width parts (the player bar's buttons above all) need 1312 pt, so at
            // 1280 the content runs 32 pt past the right edge, as it does in the reference
            // builds of this screen.
            size: Size::new(1280.0, 800.0),
            background: SURFACE,
            ..WindowOptions::default()
        },
        app,
    )
}

//! Windowing, GPU surface, multi-window, input, accessibility, menus, clipboard and frame loop
//! for rugkit.
//!
//! [`run`] opens a window and calls your [`App`] every frame with a [`Painter`] and
//! [`FrameInfo`]. [`run_windows`] opens multiple windows that share the UI thread (and
//! therefore share reactive signals). winit, wgpu, AccessKit, muda and arboard do the work
//! underneath, and none of their types appear in this API.
//!
//! Redraws happen on demand: after input events, when woken through a [`WakeHandle`], and for
//! as long as the app says it wants frames (see [`App::wants_frame`], e.g. while animations
//! run).

pub mod a11y;
mod appearance;
pub mod clipboard;
mod frame;
mod input;
pub mod menu;

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use frame::{FrameRenderer, FrameTarget};
use rugkit_render::backend::vello::wgpu;
use rugkit_render::{Canvas, Color, Painter, Point, Rect, Size, Vec2};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};
use winit::window::{Theme as WinitTheme, Window, WindowId};

pub use a11y::{A11yAction, A11yId, A11yNode, A11yTree, Role};
pub use appearance::{Appearance, ColorScheme};
pub use input::{ImeEvent, InputEvent, Key, Modifiers, PointerButton};
pub use menu::{MenuBar, MenuEntry, MenuItem, Shortcut, StandardMenuItem, Submenu};

/// A cloneable, thread-safe handle that wakes the window's event loop and schedules a redraw.
///
/// Delivered to [`App::attach`] once the event loop starts. Call [`WakeHandle::wake`] from a
/// timer, background task or reactive effect to redraw an idle window. Each wake first calls
/// [`App::woken`], which decides whether a frame is drawn.
#[derive(Clone)]
pub struct WakeHandle {
    proxy: EventLoopProxy<UserEvent>,
}

impl fmt::Debug for WakeHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WakeHandle").finish_non_exhaustive()
    }
}

impl WakeHandle {
    /// Wakes the event loop, calls [`App::woken`] and, if it asks for one, draws a frame.
    /// Safe to call from any thread.
    pub fn wake(&self) {
        let _ = self.proxy.send_event(UserEvent::Wake);
    }
}

/// IME state reported by an [`App`] so the OS knows whether to compose text and where to place
/// the candidate popup.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct ImeState {
    /// Whether IME composition is enabled (typically `true` while a text input has focus).
    pub enabled: bool,
    /// Caret / text field rectangle in logical window coordinates.
    pub cursor_rect: Option<Rect>,
}

/// One-shot window commands an [`App`] can emit from [`App::take_commands`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowCommand {
    /// Starts an interactive window drag (for custom transparent titlebars).
    DragWindow,
    /// Updates the window title.
    SetTitle(String),
    /// Closes this window.
    CloseWindow,
}

/// Specification for opening a window (used by [`run_windows`] and [`App::take_new_windows`]).
pub struct WindowSpec {
    /// Window configuration.
    pub options: WindowOptions,
    /// Application state for this window.
    pub app: Box<dyn App>,
}

impl fmt::Debug for WindowSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WindowSpec")
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

impl WindowSpec {
    /// Creates a new [`WindowSpec`] from `options` and `app`.
    pub fn new(options: WindowOptions, app: impl App) -> Self {
        Self {
            options,
            app: Box::new(app),
        }
    }
}

/// Your application: handles input, accessibility, commands and draws frames when asked.
pub trait App: 'static {
    /// Draws one frame.
    fn draw(&mut self, painter: &mut Painter<'_>, frame: &FrameInfo);

    /// Called once when the event loop is ready, providing a [`WakeHandle`] to schedule
    /// redraws from outside input events (timers, async tasks, reactive effects).
    fn attach(&mut self, wake: WakeHandle) {
        let _ = wake;
    }

    /// Called when a [`WakeHandle`] wakes the window, before a frame is drawn for it.
    ///
    /// Apply the results of background work here (drain a channel, set signals) and return
    /// whether the window needs a new frame. Returning `false` keeps the window idle: nothing
    /// is drawn or presented, so a wake that changed nothing on screen costs almost nothing.
    /// The default returns `true`: every wake draws a frame.
    fn woken(&mut self) -> bool {
        true
    }

    /// Handles an input event. A redraw is always scheduled after an event.
    fn event(&mut self, event: &InputEvent) {
        let _ = event;
    }

    /// Whether another frame should follow the one just drawn (e.g. an animation is running).
    ///
    /// The default is `true`: redraw continuously. Return `false` when idle so the app uses
    /// no CPU or GPU until the next event.
    fn wants_frame(&self) -> bool {
        true
    }

    /// Reports whether IME composition should be active and where the caret is.
    fn ime_state(&self) -> Option<ImeState> {
        None
    }

    /// Returns the current accessibility tree for screen readers (VoiceOver via AccessKit).
    fn a11y_tree(&mut self) -> Option<A11yTree> {
        None
    }

    /// Handles an accessibility action from a screen reader or test harness.
    fn a11y_action(&mut self, action: &A11yAction) {
        let _ = action;
    }

    /// Drains any pending [`WindowCommand`]s (such as starting a titlebar drag).
    fn take_commands(&mut self) -> Vec<WindowCommand> {
        Vec::new()
    }

    /// Drains any new windows requested to be opened on the shared UI thread.
    fn take_new_windows(&mut self) -> Vec<WindowSpec> {
        Vec::new()
    }

    /// Called once when the window closes for good: through its close button,
    /// [`WindowCommand::CloseWindow`], the standard Quit menu item, or a quit from the Dock
    /// or by the system. Save state here, and finish before returning: the process may end
    /// right after, without dropping anything.
    fn closing(&mut self) {}

    /// Called after the frame drawn by [`App::draw`] has been rendered and queued for the
    /// display. Use it to time startup ("first frame presented") or frame pacing; drawing
    /// here has no effect.
    fn frame_presented(&mut self, frame: &FrameInfo) {
        let _ = frame;
    }
}

/// Settings for the window [`run`] opens.
#[derive(Clone, Debug)]
pub struct WindowOptions {
    /// Window title.
    pub title: String,
    /// Initial content size in logical pixels.
    pub size: Size,
    /// Colour the window is cleared to before each frame is drawn.
    pub background: Color,
    /// Measure GPU time per frame (fills [`FrameStats::gpu_ms`]).
    ///
    /// Uses non-blocking hardware GPU timestamp queries when the adapter supports them, falling
    /// back to waiting for GPU completion otherwise.
    pub measure_gpu: bool,
    /// Make the title bar part of the window: on macOS the content runs under it, with inset
    /// traffic lights; on Windows 11 it takes the colour the window is cleared to.
    pub transparent_titlebar: bool,
    /// Optional native application menu bar. Only macOS shows it; elsewhere the shortcuts of
    /// its items work in every window.
    pub menu_bar: Option<MenuBar>,
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            title: "rugkit".into(),
            size: Size::new(960.0, 640.0),
            background: Color::WHITE,
            measure_gpu: false,
            transparent_titlebar: false,
            menu_bar: None,
        }
    }
}

/// Information about the frame being drawn.
#[derive(Copy, Clone, Debug)]
pub struct FrameInfo {
    /// Window content size in logical pixels.
    pub size: Size,
    /// Physical pixels per logical pixel.
    pub scale: f64,
    /// Time since the window first drew.
    pub time: Duration,
    /// Time since the previous frame.
    pub dt: Duration,
    /// Rolling performance numbers.
    pub stats: FrameStats,
    /// Whether the OS asks for reduced motion (macOS: Accessibility › Display › Reduce motion).
    pub reduce_motion: bool,
    /// Current OS appearance (light/dark scheme and system accent colour).
    pub appearance: Appearance,
}

/// Rolling frame timings, averaged over roughly the last half second.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct FrameStats {
    /// Frames presented per second.
    pub fps: f64,
    /// CPU time per frame in milliseconds: your `draw` call plus encoding and submitting the
    /// GPU work. Waiting for vsync doesn't count.
    pub cpu_ms: f64,
    /// GPU execution time per frame in milliseconds (rendering plus surface blit), measured via
    /// hardware GPU timestamp queries when supported.
    /// `None` unless [`WindowOptions::measure_gpu`] is on.
    pub gpu_ms: Option<f64>,
    /// The worst `gpu_ms` (or `cpu_ms` when GPU timing is off) in the last window.
    pub worst_ms: f64,
}

/// Something went wrong opening the window or setting up the GPU.
#[derive(Debug)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// Internal user events routed through winit's `EventLoopProxy`.
#[derive(Debug)]
enum UserEvent {
    Wake,
    AccessKit(accesskit_winit::Event),
    #[cfg(target_os = "macos")]
    Menu(String),
}

impl From<accesskit_winit::Event> for UserEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::AccessKit(event)
    }
}

/// Opens a window and runs `app` until the window is closed.
///
/// Must be called on the main thread. Returns when the window closes.
pub fn run(options: WindowOptions, app: impl App) -> Result<(), Error> {
    run_windows(vec![WindowSpec::new(options, app)])
}

/// Opens one or more windows sharing the UI thread (and reactive signals) and runs until all
/// windows are closed.
///
/// Must be called on the main thread.
pub fn run_windows(windows: Vec<WindowSpec>) -> Result<(), Error> {
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .map_err(|e| Error(format!("event loop: {e}")))?;
    let proxy = event_loop.create_proxy();

    #[cfg(target_os = "macos")]
    {
        let menu_proxy = proxy.clone();
        muda::MenuEvent::set_event_handler(Some(Arc::new(move |event: muda::MenuEvent| {
            let _ = menu_proxy.send_event(UserEvent::Menu(event.id.0));
        })));
    }

    let initial_appearance = Appearance::new(ColorScheme::Light, platform::accent_color());

    let mut shell = Shell {
        pending: windows,
        windows: HashMap::new(),
        focused_window: None,
        proxy,
        gpu: GpuContext::new(),
        #[cfg(target_os = "macos")]
        _menu: None,
        #[cfg(not(target_os = "macos"))]
        menu: None,
        error: None,
        reduce_motion: platform::reduce_motion(),
        appearance: initial_appearance,
        system_checked: Instant::now(),
    };
    event_loop
        .run_app(&mut shell)
        .map_err(|e| Error(format!("event loop: {e}")))?;
    match shell.error {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

struct GpuDevice {
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

struct GpuContext {
    instance: wgpu::Instance,
    devices: Vec<GpuDevice>,
}

struct GpuSurface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    dev_id: usize,
}

/// Frames the system may queue for a window that draws continuously. On Metal the window
/// then has up to one more drawable than this, so a late frame doesn't hold up the next one.
const ANIMATING_FRAME_LATENCY: u32 = 2;

/// The same for a window that is idle or draws single frames: one drawable on screen and one
/// to draw the next frame into. Each is the size of the window (16 MB at 2560×1600).
const RESTING_FRAME_LATENCY: u32 = 1;

impl GpuSurface {
    /// Lets the system queue frames for continuous drawing, and keep a drawable more for it.
    fn allow_extra_drawable(&mut self, device: &wgpu::Device) {
        if !self.may_hold_extra_drawable() {
            self.config.desired_maximum_frame_latency = ANIMATING_FRAME_LATENCY;
            self.surface.configure(device, &self.config);
        }
    }

    /// Gives back the drawable only continuous drawing needs. Otherwise a ticking window keeps
    /// the third one from its last burst, because every tick uses the next in turn.
    ///
    /// Call this once the last frame has been on screen for a while, not right after
    /// presenting: Core Animation counts a frame whose surface changes before it is shown as
    /// dropped.
    ///
    /// Only Core Animation adds and frees drawables like that. Elsewhere changing the limit
    /// rebuilds the whole swapchain, so the window keeps the one it has.
    fn release_extra_drawable(&mut self, device: &wgpu::Device) {
        if !cfg!(target_os = "macos") || !self.may_hold_extra_drawable() {
            return;
        }
        self.config.desired_maximum_frame_latency = RESTING_FRAME_LATENCY;
        // A lower limit alone only stops the system from adding drawables; it frees the ones
        // it has when their size changes. The frame on screen stays up meanwhile.
        let height = self.config.height;
        self.config.height = if height > 1 { height - 1 } else { 2 };
        self.surface.configure(device, &self.config);
        self.config.height = height;
        self.surface.configure(device, &self.config);
    }

    /// Whether the system may hold the extra drawable of continuous drawing.
    fn may_hold_extra_drawable(&self) -> bool {
        self.config.desired_maximum_frame_latency != RESTING_FRAME_LATENCY
    }
}

impl GpuContext {
    fn new() -> Self {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            display: None,
            backends: wgpu::Backends::from_env().unwrap_or_default(),
            flags: wgpu::InstanceFlags::from_build_config().with_env(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            backend_options: wgpu::BackendOptions::from_env_or_default(),
        });
        Self {
            instance,
            devices: Vec::new(),
        }
    }

    fn create_surface(
        &mut self,
        window: Arc<Window>,
        width: u32,
        height: u32,
    ) -> Result<GpuSurface, Error> {
        let surface = self
            .instance
            .create_surface(window)
            .map_err(|e| Error(format!("GPU surface: {e}")))?;
        let dev_id = match self
            .devices
            .iter()
            .position(|d| d.adapter.is_surface_supported(&surface))
        {
            Some(id) => id,
            None => {
                let adapter = pollster::block_on(self.instance.request_adapter(
                    &wgpu::RequestAdapterOptions {
                        power_preference: wgpu::PowerPreference::HighPerformance,
                        compatible_surface: Some(&surface),
                        force_fallback_adapter: false,
                        ..Default::default()
                    },
                ))
                .map_err(|e| Error(format!("GPU adapter: {e}")))?;
                let supported = adapter.features();
                // MAPPABLE_PRIMARY_BUFFERS (unified memory) lets the renderer read vello's
                // bump counters straight from the GPU buffer instead of copying them.
                let wanted = wgpu::Features::CLEAR_TEXTURE
                    | wgpu::Features::PIPELINE_CACHE
                    | wgpu::Features::TIMESTAMP_QUERY
                    | wgpu::Features::MAPPABLE_PRIMARY_BUFFERS
                    | wgpu::Features::BGRA8UNORM_STORAGE;
                let (device, queue) =
                    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                        label: Some("rugkit"),
                        required_features: supported & wanted,
                        required_limits: wgpu::Limits::default(),
                        ..Default::default()
                    }))
                    .map_err(|e| Error(format!("GPU device: {e}")))?;
                self.devices.push(GpuDevice {
                    adapter,
                    device,
                    queue,
                });
                self.devices.len() - 1
            }
        };
        let dev = &self.devices[dev_id];
        let caps = surface.get_capabilities(&dev.adapter);
        let format = caps
            .formats
            .into_iter()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm
                )
            })
            .ok_or_else(|| Error("unsupported surface format".into()))?;
        let usage = FrameRenderer::surface_usage(&dev.device, format, caps.usages);
        let config = wgpu::SurfaceConfiguration {
            usage,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            color_space: wgpu::SurfaceColorSpace::Auto,
            desired_maximum_frame_latency: ANIMATING_FRAME_LATENCY,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
        };
        surface.configure(&dev.device, &config);
        Ok(GpuSurface {
            surface,
            config,
            dev_id,
        })
    }

    fn resize_surface(&self, surface: &mut GpuSurface, width: u32, height: u32) {
        let dev = &self.devices[surface.dev_id];
        surface.config.width = width.max(1);
        surface.config.height = height.max(1);
        surface.surface.configure(&dev.device, &surface.config);
    }

    fn configure_surface(&self, surface: &GpuSurface) {
        let dev = &self.devices[surface.dev_id];
        surface.surface.configure(&dev.device, &surface.config);
    }
}

/// Non-blocking ring-buffered hardware GPU timestamp timer.
struct GpuTimer {
    query_set: wgpu::QuerySet,
    noop_pipeline: wgpu::ComputePipeline,
    slots: Vec<TimerSlot>,
    timestamp_period_ns: f64,
}

struct TimerSlot {
    resolve_buf: wgpu::Buffer,
    readback_buf: wgpu::Buffer,
    pending: Option<Arc<AtomicBool>>,
}

impl GpuTimer {
    const SLOTS: usize = 4;

    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rugkit timer noop"),
            source: wgpu::ShaderSource::Wgsl("@compute @workgroup_size(1) fn main() {}".into()),
        });
        let noop_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("rugkit timer noop"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
        let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("rugkit gpu timer"),
            ty: wgpu::QueryType::Timestamp,
            count: (Self::SLOTS * 2) as u32,
        });
        let slots = (0..Self::SLOTS)
            .map(|_| TimerSlot {
                resolve_buf: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("rugkit timer resolve"),
                    size: 16,
                    usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                }),
                readback_buf: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("rugkit timer readback"),
                    size: 16,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                pending: None,
            })
            .collect();
        Some(Self {
            query_set,
            noop_pipeline,
            slots,
            timestamp_period_ns: f64::from(queue.get_timestamp_period()),
        })
    }

    /// Drains any completed GPU timestamp readbacks without blocking.
    fn collect(&mut self, device: &wgpu::Device, out: &mut Vec<Duration>) {
        let _ = device.poll(wgpu::PollType::Poll);
        for slot in &mut self.slots {
            if let Some(ready) = &slot.pending
                && ready.load(Ordering::Acquire)
            {
                let slice = slot.readback_buf.slice(..);
                if let Ok(mapped) = slice.get_mapped_range()
                    && mapped.len() >= 16
                {
                    let t0 = u64::from_le_bytes(mapped[0..8].try_into().unwrap());
                    let t1 = u64::from_le_bytes(mapped[8..16].try_into().unwrap());
                    if t1 > t0 {
                        let ns = ((t1 - t0) as f64 * self.timestamp_period_ns).round() as u64;
                        out.push(Duration::from_nanos(ns));
                    }
                }
                slot.readback_buf.unmap();
                slot.pending = None;
            }
        }
    }

    /// Claims an idle slot and writes the start timestamp right before Vello runs.
    fn begin(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<usize> {
        let idx = self.slots.iter().position(|s| s.pending.is_none())?;
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("rugkit timer start"),
        });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rugkit ts start"),
                timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                    query_set: &self.query_set,
                    beginning_of_pass_write_index: Some((idx * 2) as u32),
                    end_of_pass_write_index: None,
                }),
            });
            pass.set_pipeline(&self.noop_pipeline);
            pass.dispatch_workgroups(1, 1, 1);
        }
        queue.submit([enc.finish()]);
        Some(idx)
    }

    /// Records the end timestamp and resolve/copy into the blit encoder.
    fn end_in_encoder(&self, slot: usize, encoder: &mut wgpu::CommandEncoder) {
        let q0 = (slot * 2) as u32;
        let q1 = q0 + 1;
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rugkit ts end"),
                timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                    query_set: &self.query_set,
                    beginning_of_pass_write_index: None,
                    end_of_pass_write_index: Some(q1),
                }),
            });
            pass.set_pipeline(&self.noop_pipeline);
            pass.dispatch_workgroups(1, 1, 1);
        }
        let s = &self.slots[slot];
        encoder.resolve_query_set(&self.query_set, q0..q1 + 1, &s.resolve_buf, 0);
        encoder.copy_buffer_to_buffer(&s.resolve_buf, 0, &s.readback_buf, 0, 16);
    }

    /// Starts asynchronous readback after the blit encoder has been submitted.
    fn finish_submit(&mut self, slot: usize) {
        let ready = Arc::new(AtomicBool::new(false));
        let flag = ready.clone();
        self.slots[slot]
            .readback_buf
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |res| {
                if res.is_ok() {
                    flag.store(true, Ordering::Release);
                }
            });
        self.slots[slot].pending = Some(ready);
    }
}

struct WindowState {
    options: WindowOptions,
    app: Box<dyn App>,
    canvas: Canvas,
    window: Arc<Window>,
    surface: GpuSurface,
    gpu_timer: Option<GpuTimer>,
    frames: FrameRenderer,
    a11y: accesskit_winit::Adapter,
    clock: Clock,
    cursor: Option<Point>,
    modifiers: Modifiers,
    last_ime: ImeState,
    /// When to release the GPU memory the window holds for more frames, if none come first.
    release_at: Option<Instant>,
    /// When the window last presented a frame.
    last_frame: Option<Instant>,
    /// The current burst of frames began after the window sat idle for at least
    /// [`SPARSE_FRAME_GAP`].
    sparse_burst: bool,
    /// The system reported the window as hidden (minimised, covered, on another space or
    /// with the display asleep): frames wait for it to become visible again.
    occluded: bool,
    /// When to try again after the system had no drawable ready for a frame.
    frame_retry_at: Option<Instant>,
    /// The colour the title bar was last given, where it follows the window's.
    titlebar: Option<Color>,
}

/// How long a window stays idle before the GPU memory it only needs while drawing (the
/// renderer's scratch buffers and the vello target) is released. Where lone frames skip the
/// target, it goes after [`SPARSE_FRAME_GAP`] already, when no frame can use it any more.
///
/// Long enough that bursts of frames (typing, hover) reuse it, short enough that an idle app
/// holds only what it shows.
const RELEASE_SCRATCH_AFTER: Duration = Duration::from_secs(1);

/// The same after a lone frame, which keeps only scratch buffers fitted to it (a few MB for a
/// typical window). Allocating them takes more CPU time than drawing with them, so this is
/// long enough for a window that updates about once a second to keep them throughout.
const RELEASE_FITTED_SCRATCH_AFTER: Duration = Duration::from_secs(3);

/// How long a window sits idle before its next frame counts as sparse: one that comes on
/// its own, like a clock ticking once a second. Such a frame is drawn straight into the
/// surface, and once a sparse burst ends the window keeps only what the next lone frame can
/// use: no target, and scratch buffers that fit.
const SPARSE_FRAME_GAP: Duration = Duration::from_millis(500);

/// How long to wait before trying again when the system had no drawable ready for a frame.
/// Retrying at once would spin the event loop at full CPU for as long as that lasts.
const FRAME_RETRY_AFTER: Duration = Duration::from_millis(100);

impl WindowState {
    fn sync_ime(&mut self) {
        let state = self.app.ime_state().unwrap_or_default();
        if state.enabled != self.last_ime.enabled {
            self.window.set_ime_allowed(state.enabled);
        }
        if state.enabled
            && state.cursor_rect != self.last_ime.cursor_rect
            && let Some(r) = state.cursor_rect
        {
            self.window.set_ime_cursor_area(
                LogicalPosition::new(r.x0, r.y0),
                LogicalSize::new(r.width().max(1.0), r.height().max(1.0)),
            );
        }
        self.last_ime = state;
    }

    fn push_a11y(&mut self) {
        let scale = self.window.scale_factor();
        let app = &mut self.app;
        self.a11y.update_if_active(|| {
            app.a11y_tree()
                .map(|t| t.to_accesskit(scale))
                .unwrap_or_else(empty_a11y_update)
        });
    }
}

struct Shell {
    pending: Vec<WindowSpec>,
    windows: HashMap<WindowId, WindowState>,
    focused_window: Option<WindowId>,
    proxy: EventLoopProxy<UserEvent>,
    gpu: GpuContext,
    #[cfg(target_os = "macos")]
    _menu: Option<muda::Menu>,
    /// The first menu bar a window asked for; its shortcuts work in all of them.
    #[cfg(not(target_os = "macos"))]
    menu: Option<MenuBar>,
    error: Option<Error>,
    reduce_motion: bool,
    appearance: Appearance,
    system_checked: Instant,
}

impl Shell {
    fn open_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        mut spec: WindowSpec,
    ) -> Result<WindowId, Error> {
        spec.app.attach(WakeHandle {
            proxy: self.proxy.clone(),
        });

        let attrs = Window::default_attributes()
            .with_title(spec.options.title.clone())
            .with_inner_size(LogicalSize::new(
                spec.options.size.width,
                spec.options.size.height,
            ))
            // AccessKit requires attaching its adapter before the window becomes visible.
            .with_visible(false);

        let attrs = platform::style_window(attrs, &spec.options);

        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| Error(format!("window: {e}")))?,
        );
        let id = window.id();

        let a11y = accesskit_winit::Adapter::with_event_loop_proxy(
            event_loop,
            &window,
            self.proxy.clone(),
        );

        let scheme = match window.theme() {
            Some(WinitTheme::Dark) => ColorScheme::Dark,
            _ => ColorScheme::Light,
        };
        let accent = platform::accent_color();
        self.appearance = Appearance::new(scheme, accent);
        spec.app
            .event(&InputEvent::AppearanceChanged(self.appearance));

        #[cfg(not(target_os = "macos"))]
        if self.menu.is_none() {
            self.menu = spec.options.menu_bar.clone();
        }
        #[cfg(target_os = "macos")]
        if self._menu.is_none()
            && let Some(bar) = &spec.options.menu_bar
        {
            self._menu = menu::install_menu_bar(bar);
        }

        window.set_visible(true);

        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);
        let surface = self.gpu.create_surface(window.clone(), width, height)?;
        let dev = &self.gpu.devices[surface.dev_id];
        let gpu_timer = spec
            .options
            .measure_gpu
            .then(|| GpuTimer::new(&dev.device, &dev.queue))
            .flatten();
        let frames = FrameRenderer::new(&dev.device, surface.config.format, surface.config.usage)
            .map_err(|e| Error(format!("renderer: {e}")))?;
        let canvas = Canvas::new();

        window.request_redraw();
        self.windows.insert(
            id,
            WindowState {
                options: spec.options,
                app: spec.app,
                canvas,
                window,
                surface,
                gpu_timer,
                frames,
                a11y,
                clock: Clock::default(),
                cursor: None,
                modifiers: Modifiers::default(),
                last_ime: ImeState::default(),
                release_at: None,
                last_frame: None,
                sparse_burst: false,
                occluded: false,
                frame_retry_at: None,
                titlebar: None,
            },
        );
        if self.focused_window.is_none() {
            self.focused_window = Some(id);
        }
        Ok(id)
    }

    fn dispatch(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: InputEvent) {
        let (commands, new_windows) = {
            let Some(win) = self.windows.get_mut(&id) else {
                return;
            };
            win.app.event(&event);
            win.sync_ime();
            win.window.request_redraw();
            (win.app.take_commands(), win.app.take_new_windows())
        };
        self.run_commands(event_loop, id, commands);
        for spec in new_windows {
            if let Err(err) = self.open_window(event_loop, spec) {
                log::error!("rugkit: failed to open window: {err}");
            }
        }
    }

    fn run_commands(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: WindowId,
        commands: Vec<WindowCommand>,
    ) {
        let mut close = false;
        if let Some(win) = self.windows.get(&id) {
            for cmd in commands {
                match cmd {
                    WindowCommand::DragWindow => {
                        let _ = win.window.drag_window();
                    }
                    WindowCommand::SetTitle(title) => {
                        win.window.set_title(&title);
                    }
                    WindowCommand::CloseWindow => {
                        close = true;
                    }
                }
            }
        }
        if close {
            self.close_window(event_loop, id);
        }
    }

    fn close_window(&mut self, event_loop: &ActiveEventLoop, id: WindowId) {
        if let Some(mut win) = self.windows.remove(&id) {
            win.app.closing();
        }
        if self.focused_window == Some(id) {
            self.focused_window = self.windows.keys().next().copied();
        }
        if self.windows.is_empty() {
            event_loop.exit();
        }
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop, id: WindowId) {
        let now = Instant::now();
        if now - self.system_checked > Duration::from_secs(1) {
            self.reduce_motion = platform::reduce_motion();
            let accent = platform::accent_color();
            if accent != self.appearance.accent {
                self.appearance.accent = accent;
                let appearance = self.appearance;
                for win in self.windows.values_mut() {
                    win.app.event(&InputEvent::AppearanceChanged(appearance));
                    win.window.request_redraw();
                }
            }
            self.system_checked = now;
        }

        let Some(win) = self.windows.get_mut(&id) else {
            return;
        };
        let physical = win.window.inner_size();
        if physical.width == 0 || physical.height == 0 {
            return;
        }

        // Frames that follow each other closely may queue up; one that comes on its own needs
        // no extra drawable.
        let lone = win
            .last_frame
            .is_none_or(|last| now - last >= SPARSE_FRAME_GAP);
        if win.last_frame.is_some() {
            let device = &self.gpu.devices[win.surface.dev_id].device;
            if lone {
                win.surface.release_extra_drawable(device);
            } else {
                win.surface.allow_extra_drawable(device);
            }
        }

        // Acquire the swapchain drawable BEFORE sampling animations or timing the frame so
        // vsync wait does not inflate input-to-photon latency or GPU frame measurements.
        let surface_texture = match win.surface.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.gpu.configure_surface(&win.surface);
                win.window.request_redraw();
                return;
            }
            // Hidden: draw again once the window is visible (`WindowEvent::Occluded(false)`).
            wgpu::CurrentSurfaceTexture::Occluded => {
                win.occluded = true;
                return;
            }
            other => {
                log::warn!("rugkit: skipped a frame: {other:?}");
                win.frame_retry_at = Some(Instant::now() + FRAME_RETRY_AFTER);
                return;
            }
        };
        win.occluded = false;

        let frame_start = Instant::now();
        if win.clock.idle || win.last_frame.is_none() {
            win.sparse_burst = win
                .last_frame
                .is_some_and(|last| frame_start - last >= SPARSE_FRAME_GAP);
        }
        let scale = win.window.scale_factor();
        let (time, dt) = win.clock.tick(frame_start);
        let info = FrameInfo {
            size: Size::new(
                f64::from(physical.width) / scale,
                f64::from(physical.height) / scale,
            ),
            scale,
            time,
            dt,
            stats: win.clock.stats,
            reduce_motion: self.reduce_motion,
            appearance: self.appearance,
        };

        let mut painter = win.canvas.begin_frame(scale);
        win.app.draw(&mut painter, &info);
        let background = win.canvas.clear_color().unwrap_or(win.options.background);
        if win.options.transparent_titlebar && win.titlebar != Some(background) {
            platform::color_titlebar(&win.window, background);
            win.titlebar = Some(background);
        }

        let handle = &self.gpu.devices[win.surface.dev_id];
        let mut completed_gpu = Vec::new();
        let timer_slot = if let Some(timer) = &mut win.gpu_timer {
            timer.collect(&handle.device, &mut completed_gpu);
            timer.begin(&handle.device, &handle.queue)
        } else {
            None
        };

        let drawn = win.frames.draw(
            &win.canvas,
            win.options.background,
            &FrameTarget {
                device: &handle.device,
                queue: &handle.queue,
                surface: &surface_texture.texture,
                lone,
                timer: win.gpu_timer.as_ref().zip(timer_slot),
            },
        );
        let last_submission = match drawn {
            Ok(submission) => submission,
            Err(e) => {
                log::error!("rugkit: render failed: {e}");
                return;
            }
        };
        if let (Some(timer), Some(slot)) = (&mut win.gpu_timer, timer_slot) {
            timer.finish_submit(slot);
        }
        let cpu = frame_start.elapsed();
        let fallback_gpu = if win.options.measure_gpu && win.gpu_timer.is_none() {
            let _ = handle.device.poll(wgpu::PollType::Wait {
                submission_index: last_submission,
                timeout: Some(Duration::from_secs(1)),
            });
            Some(frame_start.elapsed())
        } else {
            None
        };
        win.window.pre_present_notify();
        handle.queue.present(surface_texture);
        win.app.frame_presented(&info);
        win.last_frame = Some(frame_start);

        for g in completed_gpu {
            win.clock.record_gpu_sample(g);
        }
        win.clock.record(cpu, fallback_gpu);
        if win.app.wants_frame() {
            win.window.request_redraw();
            win.release_at = None;
        } else {
            win.clock.idle = true;
            // Don't leave a dropped frame on screen: wait for the GPU's verdict on the last
            // frames now, while the window still has work, rather than after it went idle.
            if win.frames.settle(&handle.device) {
                win.window.request_redraw();
                win.release_at = None;
            } else if win.sparse_burst {
                win.frames.keep_for_lone_frames(&handle.device);
                // The extra drawable goes once the frame has been on screen for a while.
                let wait = if win.surface.may_hold_extra_drawable() {
                    RELEASE_SCRATCH_AFTER
                } else {
                    RELEASE_FITTED_SCRATCH_AFTER
                };
                win.release_at = Some(Instant::now() + wait);
            } else if win.frames.holds_burst_target() {
                win.release_at = Some(Instant::now() + SPARSE_FRAME_GAP);
            } else {
                win.release_at = Some(Instant::now() + RELEASE_SCRATCH_AFTER);
            }
        }
        win.sync_ime();
        win.push_a11y();

        let new_windows = win.app.take_new_windows();
        let commands = win.app.take_commands();
        self.run_commands(event_loop, id, commands);
        for spec in new_windows {
            if let Err(err) = self.open_window(event_loop, spec) {
                log::error!("rugkit: failed to open window: {err}");
            }
        }
    }
}

impl ApplicationHandler<UserEvent> for Shell {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let pending = std::mem::take(&mut self.pending);
        for spec in pending {
            if let Err(err) = self.open_window(event_loop, spec) {
                self.error = Some(err);
                event_loop.exit();
                return;
            }
        }
    }

    /// Also where macOS ends up when the app is told to quit: it terminates the process right
    /// after this, so `run` never returns and nothing is dropped.
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        for win in self.windows.values_mut() {
            win.app.closing();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Release scratch GPU memory of windows that have stayed idle long enough, and sleep
        // until the next one is due (or indefinitely: an idle app sets no timers).
        let now = Instant::now();
        let mut next: Option<Instant> = None;
        for win in self.windows.values_mut() {
            if let Some(retry) = win.frame_retry_at {
                if now >= retry {
                    win.frame_retry_at = None;
                    win.window.request_redraw();
                } else {
                    next = Some(next.map_or(retry, |n| n.min(retry)));
                }
            }
            let Some(due) = win.release_at else {
                continue;
            };
            if now >= due {
                let device = &self.gpu.devices[win.surface.dev_id].device;
                if win.frames.holds_burst_target() {
                    // The next frame is a lone one. Released only then, the target would still
                    // count when that frame takes another drawable.
                    win.frames.keep_for_lone_frames(device);
                    let rest = now + (RELEASE_SCRATCH_AFTER - SPARSE_FRAME_GAP);
                    win.release_at = Some(rest);
                    next = Some(next.map_or(rest, |n| n.min(rest)));
                } else {
                    win.release_at = None;
                    win.frames.release(device);
                    win.surface.release_extra_drawable(device);
                }
            } else {
                next = Some(next.map_or(due, |n| n.min(due)));
            }
        }
        event_loop.set_control_flow(match next {
            Some(due) => ControlFlow::WaitUntil(due),
            None => ControlFlow::Wait,
        });
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Wake => {
                for win in self.windows.values_mut() {
                    if win.app.woken() {
                        win.window.request_redraw();
                    }
                }
            }
            #[cfg(target_os = "macos")]
            UserEvent::Menu(menu_id) => {
                if let Some(id) = self.focused_window {
                    self.dispatch(event_loop, id, InputEvent::MenuAction(menu_id));
                }
            }
            UserEvent::AccessKit(ev) => {
                let id = ev.window_id;
                match ev.window_event {
                    accesskit_winit::WindowEvent::InitialTreeRequested => {
                        if let Some(win) = self.windows.get_mut(&id) {
                            win.push_a11y();
                        }
                    }
                    accesskit_winit::WindowEvent::ActionRequested(req) => {
                        if let Some(action) = a11y::action_from_accesskit(req) {
                            let (commands, new_windows) = {
                                let Some(win) = self.windows.get_mut(&id) else {
                                    return;
                                };
                                win.app.a11y_action(&action);
                                win.sync_ime();
                                win.push_a11y();
                                win.window.request_redraw();
                                (win.app.take_commands(), win.app.take_new_windows())
                            };
                            self.run_commands(event_loop, id, commands);
                            for spec in new_windows {
                                let _ = self.open_window(event_loop, spec);
                            }
                        }
                    }
                    accesskit_winit::WindowEvent::AccessibilityDeactivated => {}
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(win) = self.windows.get_mut(&id) {
            win.a11y.process_event(&win.window, &event);
        }

        match event {
            WindowEvent::CloseRequested => self.close_window(event_loop, id),
            WindowEvent::Resized(size) => {
                if let Some(win) = self.windows.get_mut(&id)
                    && size.width > 0
                    && size.height > 0
                {
                    self.gpu
                        .resize_surface(&mut win.surface, size.width, size.height);
                    win.window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => self.redraw(event_loop, id),
            WindowEvent::Occluded(occluded) => {
                if let Some(win) = self.windows.get_mut(&id) {
                    let was_occluded = std::mem::replace(&mut win.occluded, occluded);
                    if was_occluded && !occluded {
                        win.window.request_redraw();
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let Some(win) = self.windows.get_mut(&id) else {
                    return;
                };
                let scale = win.window.scale_factor();
                let p = Point::new(position.x / scale, position.y / scale);
                win.cursor = Some(p);
                self.dispatch(event_loop, id, InputEvent::PointerMove(p));
            }
            WindowEvent::CursorLeft { .. } => {
                if let Some(win) = self.windows.get_mut(&id) {
                    win.cursor = None;
                }
                self.dispatch(event_loop, id, InputEvent::PointerLeave);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    MouseButton::Left => PointerButton::Primary,
                    MouseButton::Right => PointerButton::Secondary,
                    MouseButton::Middle => PointerButton::Middle,
                    _ => return,
                };
                let Some(p) = self.windows.get(&id).and_then(|w| w.cursor) else {
                    return;
                };
                self.dispatch(
                    event_loop,
                    id,
                    match state {
                        ElementState::Pressed => InputEvent::PointerDown(p, button),
                        ElementState::Released => InputEvent::PointerUp(p, button),
                    },
                );
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let Some(win) = self.windows.get(&id) else {
                    return;
                };
                let scale = win.window.scale_factor();
                let pos = win.cursor.unwrap_or(Point::ZERO);
                let d = match delta {
                    MouseScrollDelta::LineDelta(x, y) => {
                        Vec2::new(f64::from(x) * 28.0, f64::from(y) * 28.0)
                    }
                    MouseScrollDelta::PixelDelta(p) => Vec2::new(p.x / scale, p.y / scale),
                };
                self.dispatch(
                    event_loop,
                    id,
                    InputEvent::Scroll {
                        delta: d,
                        position: pos,
                    },
                );
            }
            WindowEvent::ModifiersChanged(mods) => {
                if let Some(win) = self.windows.get_mut(&id) {
                    win.modifiers = convert_modifiers(mods.state());
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let modifiers = self
                    .windows
                    .get(&id)
                    .map_or(Modifiers::default(), |w| w.modifiers);
                #[cfg(not(target_os = "macos"))]
                if let (ElementState::Pressed, WinitKey::Character(key), Some(menu)) =
                    (event.state, &event.logical_key, &self.menu)
                    && let Some(item) = menu.item_for(key, modifiers).map(str::to_owned)
                {
                    self.dispatch(event_loop, id, InputEvent::MenuAction(item));
                    return;
                }
                if let Some(ev) = convert_key_event(&event, modifiers) {
                    self.dispatch(event_loop, id, ev);
                }
            }
            WindowEvent::Ime(ime) => {
                let ev = match ime {
                    Ime::Enabled => ImeEvent::Enabled,
                    Ime::Preedit(text, range) => ImeEvent::Preedit(text, range),
                    Ime::Commit(text) => ImeEvent::Commit(text),
                    Ime::Disabled => ImeEvent::Disabled,
                };
                self.dispatch(event_loop, id, InputEvent::Ime(ev));
            }
            WindowEvent::Focused(focused) => {
                if focused {
                    self.focused_window = Some(id);
                }
                self.dispatch(event_loop, id, InputEvent::Focused(focused));
            }
            WindowEvent::ThemeChanged(theme) => {
                let scheme = match theme {
                    WinitTheme::Dark => ColorScheme::Dark,
                    WinitTheme::Light => ColorScheme::Light,
                };
                let accent = platform::accent_color();
                self.appearance = Appearance::new(scheme, accent);
                self.dispatch(
                    event_loop,
                    id,
                    InputEvent::AppearanceChanged(self.appearance),
                );
            }
            _ => {}
        }
    }
}

fn empty_a11y_update() -> accesskit::TreeUpdate {
    let root = accesskit::NodeId(0);
    let node = accesskit::Node::new(accesskit::Role::Window);
    accesskit::TreeUpdate {
        nodes: vec![(root, node)],
        tree: Some(accesskit::TreeInfo::new(root)),
        tree_id: accesskit::TreeId::ROOT,
        focus: root,
    }
}

fn convert_modifiers(state: ModifiersState) -> Modifiers {
    Modifiers {
        shift: state.shift_key(),
        ctrl: state.control_key(),
        alt: state.alt_key(),
        meta: state.super_key(),
    }
}

fn convert_key_event(event: &KeyEvent, modifiers: Modifiers) -> Option<InputEvent> {
    let key = match &event.logical_key {
        WinitKey::Character(s) => Key::Character(s.to_string()),
        WinitKey::Named(n) => match n {
            NamedKey::Tab => Key::Tab,
            NamedKey::Enter => Key::Enter,
            NamedKey::Escape => Key::Escape,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::Delete => Key::Delete,
            NamedKey::Space => Key::Space,
            NamedKey::ArrowLeft => Key::ArrowLeft,
            NamedKey::ArrowRight => Key::ArrowRight,
            NamedKey::ArrowUp => Key::ArrowUp,
            NamedKey::ArrowDown => Key::ArrowDown,
            NamedKey::Home => Key::Home,
            NamedKey::End => Key::End,
            NamedKey::PageUp => Key::PageUp,
            NamedKey::PageDown => Key::PageDown,
            other => Key::Named(format!("{other:?}")),
        },
        _ => return None,
    };
    match event.state {
        ElementState::Pressed => {
            let text = event
                .text
                .as_ref()
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty());
            Some(InputEvent::KeyDown {
                key,
                modifiers,
                text,
                repeat: event.repeat,
            })
        }
        ElementState::Released => Some(InputEvent::KeyUp { key, modifiers }),
    }
}

/// Frame clock and rolling statistics.
#[derive(Default)]
struct Clock {
    start: Option<Instant>,
    last: Option<Instant>,
    stats: FrameStats,
    window_start: Option<Instant>,
    frames: u32,
    cpu_sum: Duration,
    gpu_sum: Duration,
    gpu_frames: u32,
    worst: Duration,
    idle: bool,
}

impl Clock {
    const WINDOW: Duration = Duration::from_millis(500);
    const NOMINAL_FRAME: Duration = Duration::from_micros(16_667);

    fn tick(&mut self, now: Instant) -> (Duration, Duration) {
        let start = *self.start.get_or_insert(now);
        let dt = match self.last {
            None => Duration::ZERO,
            Some(_) if self.idle => Self::NOMINAL_FRAME,
            Some(l) => now - l,
        };
        self.idle = false;
        self.last = Some(now);
        (now - start, dt)
    }

    fn record_gpu_sample(&mut self, gpu: Duration) {
        self.gpu_sum += gpu;
        self.gpu_frames += 1;
        self.worst = self.worst.max(gpu);
    }

    fn record(&mut self, cpu: Duration, gpu: Option<Duration>) {
        let now = Instant::now();
        let window_start = *self.window_start.get_or_insert(now);
        self.frames += 1;
        self.cpu_sum += cpu;
        self.worst = self.worst.max(cpu);
        if let Some(g) = gpu {
            self.record_gpu_sample(g);
        }
        let elapsed = now - window_start;
        if elapsed >= Self::WINDOW {
            let n = f64::from(self.frames);
            let ms = |d: Duration| d.as_secs_f64() * 1000.0;
            self.stats = FrameStats {
                fps: n / elapsed.as_secs_f64(),
                cpu_ms: ms(self.cpu_sum) / n,
                gpu_ms: (self.gpu_frames > 0)
                    .then(|| ms(self.gpu_sum) / f64::from(self.gpu_frames)),
                worst_ms: ms(self.worst),
            };
            *self = Self {
                start: self.start,
                last: self.last,
                stats: self.stats,
                window_start: Some(now),
                ..Self::default()
            };
        }
    }
}

/// What each system does its own way.
#[cfg(target_os = "macos")]
mod platform {
    use objc2_app_kit::{NSColor, NSColorSpace, NSWorkspace};
    use rugkit_render::Color;
    use winit::platform::macos::WindowAttributesExtMacOS;
    use winit::window::{Window, WindowAttributes};

    pub(crate) fn reduce_motion() -> bool {
        NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }

    pub(crate) fn accent_color() -> Option<Color> {
        let accent = NSColor::controlAccentColor();
        let srgb = NSColorSpace::sRGBColorSpace();
        let converted = accent.colorUsingColorSpace(&srgb)?;
        Some(Color::rgba(
            converted.redComponent() as f32,
            converted.greenComponent() as f32,
            converted.blueComponent() as f32,
            converted.alphaComponent() as f32,
        ))
    }

    pub(crate) fn style_window(
        attrs: WindowAttributes,
        options: &crate::WindowOptions,
    ) -> WindowAttributes {
        if !options.transparent_titlebar {
            return attrs;
        }
        attrs
            .with_titlebar_transparent(true)
            .with_fullsize_content_view(true)
            .with_title_hidden(true)
    }

    /// The content already shows through it.
    pub(crate) fn color_titlebar(_: &Window, _: Color) {}
}

/// What each system does its own way.
#[cfg(windows)]
mod platform {
    use rugkit_render::Color;
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    use winit::dpi::PhysicalSize;
    use winit::platform::windows::{
        Color as TitleColor, IconExtWindows, WindowAttributesExtWindows, WindowExtWindows,
    };
    use winit::window::{Icon, Window, WindowAttributes};

    /// Settings › Accessibility › Visual effects › Animation effects.
    pub(crate) fn reduce_motion() -> bool {
        let animate = UISettings::new().and_then(|settings| settings.AnimationsEnabled());
        !animate.unwrap_or(true)
    }

    pub(crate) fn accent_color() -> Option<Color> {
        let accent = UISettings::new()
            .and_then(|settings| settings.GetColorValue(UIColorType::Accent))
            .ok()?;
        Some(Color::rgb8(accent.R, accent.G, accent.B))
    }

    /// Gives the window and its taskbar button the icon of the program, its resource number 1.
    pub(crate) fn style_window(
        attrs: WindowAttributes,
        _: &crate::WindowOptions,
    ) -> WindowAttributes {
        let icon = |side| Icon::from_resource(1, Some(PhysicalSize::new(side, side))).ok();
        attrs
            .with_window_icon(icon(32))
            .with_taskbar_icon(icon(256))
    }

    /// Windows 11 only; Windows 10 keeps its own colour.
    pub(crate) fn color_titlebar(window: &Window, background: Color) {
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let light = 0.299 * background.r + 0.587 * background.g + 0.114 * background.b;
        let ink = if light > 0.5 { 0 } else { 255 };
        window.set_title_background_color(Some(TitleColor::from_rgb(
            byte(background.r),
            byte(background.g),
            byte(background.b),
        )));
        window.set_title_text_color(TitleColor::from_rgb(ink, ink, ink));
    }
}

/// What each system does its own way.
#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use rugkit_render::Color;
    use winit::window::{Window, WindowAttributes};

    pub(crate) fn reduce_motion() -> bool {
        false
    }

    pub(crate) fn accent_color() -> Option<Color> {
        None
    }

    pub(crate) fn style_window(
        attrs: WindowAttributes,
        _: &crate::WindowOptions,
    ) -> WindowAttributes {
        attrs
    }

    pub(crate) fn color_titlebar(_: &Window, _: Color) {}
}

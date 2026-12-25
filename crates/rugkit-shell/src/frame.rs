//! Getting recorded frames onto a window's surface, and deciding what GPU memory to keep for
//! the next one.
//!
//! Nothing here depends on a window, so the tests run it against plain textures.

use std::time::Duration;

use rugkit_render::backend::vello::{self, wgpu};
use rugkit_render::{Canvas, Color};

use crate::GpuTimer;

/// Draws a window's frames with vello.
///
/// A *lone* frame, one that comes after a pause, goes straight into the surface where the
/// surface allows it: allocating a texture the size of the window for a single frame costs
/// more than drawing the frame. The CPU waits to learn whether the frame fit vello's scratch
/// buffers, and draws it again if not, before it's presented.
///
/// Frames that follow each other closely go through a target texture instead and are then
/// copied to the surface. When such a frame overflows, the GPU skips writing it and the target
/// still holds the previous complete frame, so the CPU needn't wait to find out.
pub(crate) struct FrameRenderer {
    renderer: vello::Renderer,
    /// The surface takes storage writes in its own format.
    direct: bool,
    /// The format vello writes, the same for the surface and the target: one pipeline.
    format: wgpu::TextureFormat,
    /// One is enough: wgpu orders the next frame's writes after this frame's copy. Released
    /// while the window is idle (the presented surface keeps showing the frame).
    target: Option<wgpu::Texture>,
    /// The target holds no complete, current frame to fall back on.
    target_is_stale: bool,
    blitter: wgpu::util::TextureBlitter,
}

/// Where and how to draw a frame.
pub(crate) struct FrameTarget<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub surface: &'a wgpu::Texture,
    /// Whether the frame comes after a pause.
    pub lone: bool,
    /// The timer to stop once the frame is drawn, and its slot.
    pub timer: Option<(&'a GpuTimer, usize)>,
}

impl FrameRenderer {
    /// The usages a surface of `format` should be configured with: with `STORAGE_BINDING`
    /// among them, lone frames are drawn straight into it.
    pub fn surface_usage(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        supported: wgpu::TextureUsages,
    ) -> wgpu::TextureUsages {
        let storable = format == wgpu::TextureFormat::Rgba8Unorm
            || (format == wgpu::TextureFormat::Bgra8Unorm
                && device
                    .features()
                    .contains(wgpu::Features::BGRA8UNORM_STORAGE));
        let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        if storable && supported.contains(wgpu::TextureUsages::STORAGE_BINDING) {
            usage |= wgpu::TextureUsages::STORAGE_BINDING;
        }
        usage
    }

    /// Creates a renderer for a surface configured with `format` and `usage`.
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> Result<Self, vello::Error> {
        let direct = usage.contains(wgpu::TextureUsages::STORAGE_BINDING);
        let output_format = if direct {
            format
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let renderer = vello::Renderer::new(
            device,
            vello::RendererOptions {
                antialiasing_support: vello::AaSupport::area_only(),
                output_format,
                ..Default::default()
            },
        )?;
        Ok(Self {
            renderer,
            direct,
            format: output_format,
            target: None,
            target_is_stale: true,
            blitter: wgpu::util::TextureBlitter::new(device, format),
        })
    }

    /// Draws what `canvas` recorded over `background`, filling the surface. Returns the last
    /// GPU submission, if there was one after vello's.
    pub fn draw(
        &mut self,
        canvas: &Canvas,
        background: Color,
        to: &FrameTarget<'_>,
    ) -> Result<Option<wgpu::SubmissionIndex>, vello::Error> {
        let FrameTarget { device, queue, .. } = *to;
        let (width, height) = (to.surface.width(), to.surface.height());
        let bg = canvas.clear_color().unwrap_or(background);
        let params = vello::RenderParams {
            base_color: vello::peniko::Color::new([bg.r, bg.g, bg.b, bg.a]),
            width,
            height,
            antialiasing_method: vello::AaConfig::Area,
        };
        let surface_view = to.surface.create_view(&Default::default());
        let direct = to.lone && self.direct;
        let view = if direct {
            surface_view.clone()
        } else {
            self.target(device, width, height)
                .create_view(&Default::default())
        };
        // A checked render waits for the GPU and retries until the frame fits. Needed when
        // there is no frame to fall back on, which the surface never has, or when an earlier
        // frame overflowed and was dropped.
        let checked = direct || self.target_is_stale || self.renderer.take_overflow();
        let render = if checked {
            vello::Renderer::render_to_texture_checked
        } else {
            vello::Renderer::render_to_texture
        };
        render(
            &mut self.renderer,
            device,
            queue,
            canvas.vello_scene(),
            &view,
            &params,
        )?;
        // A target left from the last burst misses a frame drawn straight to the surface.
        self.target_is_stale = direct;

        // What's left for the GPU: the copy to the surface and the timer's end.
        if direct && to.timer.is_none() {
            return Ok(None);
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("rugkit blit"),
        });
        if !direct {
            self.blitter
                .copy(device, &mut encoder, &view, &surface_view);
        }
        if let Some((timer, slot)) = to.timer {
            timer.end_in_encoder(slot, &mut encoder);
        }
        Ok(Some(queue.submit([encoder.finish()])))
    }

    fn target(&mut self, device: &wgpu::Device, width: u32, height: u32) -> &wgpu::Texture {
        if self
            .target
            .as_ref()
            .is_some_and(|t| (t.width(), t.height()) != (width, height))
        {
            self.release_target();
        }
        if self.target.is_none() {
            self.target_is_stale = true;
        }
        let format = self.format;
        self.target.get_or_insert_with(|| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("rugkit vello target"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                format,
                view_formats: &[],
            })
        })
    }

    /// Waits for the GPU's verdict on the last frames. Returns whether one of them was
    /// dropped, so that the frame must be drawn again.
    pub fn settle(&mut self, device: &wgpu::Device) -> bool {
        self.renderer.settle(device);
        let dropped = self.renderer.take_overflow();
        self.target_is_stale |= dropped;
        dropped
    }

    /// Whether a burst left its target behind, which lone frames don't use.
    pub fn holds_burst_target(&self) -> bool {
        self.direct && self.target.is_some()
    }

    /// Keeps what the next lone frame can use, and releases the rest at once: the target,
    /// which it skips, and scratch buffers the last frame didn't use.
    pub fn keep_for_lone_frames(&mut self, device: &wgpu::Device) {
        let shrank = self.renderer.fit_scratch(device);
        if self.release_target() || shrank {
            free_released(device);
        }
    }

    /// Releases all the GPU memory only needed while drawing: vello's scratch buffers and the
    /// target. The next frame recreates what it needs.
    pub fn release(&mut self, device: &wgpu::Device) {
        self.renderer.release_scratch(device);
        self.release_target();
        free_released(device);
    }

    fn release_target(&mut self) -> bool {
        let Some(texture) = self.target.take() else {
            return false;
        };
        texture.destroy();
        true
    }
}

/// Lets wgpu free what was destroyed now rather than at the next frame: waits for the last
/// frame's copy out of the target (the renderer has settled, so this is short).
fn free_released(device: &wgpu::Device) {
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: Some(Duration::from_millis(100)),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rugkit_render::{
        Brush, ImageData, Painter, Path, Point, Rect, Shadow, TextStyle, Transform, Vec2,
    };

    /// A small deterministic random number generator (xorshift).
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }

        fn range(&mut self, from: f64, to: f64) -> f64 {
            from + (to - from) * (self.below(10_000) as f64 / 10_000.0)
        }

        fn color(&mut self) -> Color {
            let [r, g, b] = [self.below(256), self.below(256), self.below(256)].map(|c| c as u8);
            Color::rgb8(r, g, b).with_alpha(self.range(0.2, 1.0) as f32)
        }
    }

    /// A device with the features windows ask for.
    struct Gpu {
        device: wgpu::Device,
        queue: wgpu::Queue,
        /// One without them, where vello stages its uploads and reads nothing in place.
        plain: Option<Box<Gpu>>,
    }

    impl Gpu {
        /// `None` on machines without a GPU, where these tests can't run.
        /// Without a GPU, says so and returns nothing: the test can't check anything.
        fn new() -> Option<Self> {
            let gpu = Self::open();
            if gpu.is_none() {
                eprintln!("SKIPPED: no GPU");
            }
            gpu
        }

        fn open() -> Option<Self> {
            let instance =
                wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
            let open = |features| {
                let (device, queue) =
                    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                        required_features: features,
                        ..Default::default()
                    }))
                    .ok()?;
                Some(Self {
                    device,
                    queue,
                    plain: None,
                })
            };
            let wanted =
                wgpu::Features::BGRA8UNORM_STORAGE | wgpu::Features::MAPPABLE_PRIMARY_BUFFERS;
            let mut gpu = open(adapter.features() & wanted)?;
            gpu.plain = Some(Box::new(open(wgpu::Features::empty())?));
            Some(gpu)
        }

        /// Stands in for a window's surface texture. It starts out full of noise, as a surface
        /// that showed an older frame would, so anything a frame leaves undrawn shows up.
        fn surface(
            &self,
            usage: wgpu::TextureUsages,
            w: u32,
            h: u32,
            rng: &mut Rng,
        ) -> wgpu::Texture {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: usage | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let noise: Vec<u8> = (0..w * h * 4).map(|_| rng.next() as u8).collect();
            self.queue.write_texture(
                texture.as_image_copy(),
                &noise,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: None,
                },
                texture.size(),
            );
            texture
        }

        fn pixels(&self, texture: &wgpu::Texture) -> Vec<u8> {
            let row = (texture.width() * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(row * texture.height()),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = self.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: None,
                    },
                },
                texture.size(),
            );
            self.queue.submit([encoder.finish()]);
            buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, Result::unwrap);
            self.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            let mapped = buffer.slice(..).get_mapped_range().unwrap();
            mapped
                .chunks(row as usize)
                .flat_map(|r| &r[..texture.width() as usize * 4])
                .copied()
                .collect()
        }

        /// Draws a frame the way the window does: again until none was dropped. A lone frame is
        /// on screen as soon as it's drawn, so it must be complete the first time.
        fn frame(
            &self,
            frames: &mut FrameRenderer,
            canvas: &Canvas,
            background: Color,
            surface: &wgpu::Texture,
            lone: bool,
        ) {
            for _ in 0..4 {
                let to = FrameTarget {
                    device: &self.device,
                    queue: &self.queue,
                    surface,
                    lone,
                    timer: None,
                };
                frames.draw(canvas, background, &to).unwrap();
                if !frames.settle(&self.device) {
                    return;
                }
                assert!(
                    !(lone && frames.direct),
                    "an incomplete frame was presented"
                );
            }
            panic!("the frame kept overflowing");
        }

        /// Draws a frame of a burst once, without waiting to hear whether it was dropped.
        fn burst_frame(
            &self,
            frames: &mut FrameRenderer,
            canvas: &Canvas,
            surface: &wgpu::Texture,
        ) {
            let to = FrameTarget {
                device: &self.device,
                queue: &self.queue,
                surface,
                lone: false,
                timer: None,
            };
            frames.draw(canvas, Color::WHITE, &to).unwrap();
        }

        /// What a frame should look like: drawn by a new renderer through a target texture, on
        /// the plain device.
        fn reference(&self, canvas: &Canvas, background: Color, w: u32, h: u32) -> Vec<u8> {
            let plain = self.plain.as_ref().expect("made with `new`");
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
            let surface = plain.surface(usage, w, h, &mut Rng(7));
            let mut frames = FrameRenderer::new(&plain.device, FORMAT, usage).unwrap();
            assert!(!frames.direct);
            plain.frame(&mut frames, canvas, background, &surface, false);
            plain.pixels(&surface)
        }
    }

    /// What Metal surfaces use.
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

    /// Draws `n` random things of every kind, some nested in clips, layers and transforms.
    fn random_scene(p: &mut Painter<'_>, rng: &mut Rng, n: u64, size: (f64, f64), depth: u32) {
        for _ in 0..n {
            let (x, y) = (rng.range(-30.0, size.0), rng.range(-30.0, size.1));
            let rect = Rect::from_xywh(x, y, rng.range(4.0, 160.0), rng.range(4.0, 120.0));
            let radius = rng.range(0.0, 40.0);
            let color = rng.color();
            let kind = rng.below(if depth < 2 { 11 } else { 8 });
            match kind {
                0 => p.fill_rect(rect, radius, color),
                1 => p.stroke_rect(rect, radius, rng.range(0.5, 6.0), color),
                2 => {
                    let stops = [(0.0, color), (1.0, rng.color())];
                    let to = Point::new(rect.x1, rect.y1);
                    p.fill_rect(rect, radius, Brush::linear(rect.origin(), to, stops));
                }
                3 => {
                    let shadow = Shadow::new(color, Vec2::new(0.0, 6.0), rng.range(1.0, 30.0));
                    p.shadow(rect, radius, &shadow);
                }
                4 | 5 => {
                    let style = TextStyle::new(rng.range(9.0, 34.0) as f32).color(color);
                    p.text("Müzik 1:23 — fi ffl", rect.origin(), &style);
                }
                6 => {
                    let pixels = (0..24 * 24 * 4).map(|i| (i * 7) as u8 | 1).collect();
                    let image = ImageData::from_rgba(24, 24, pixels);
                    p.draw_image(rect, radius, &image);
                }
                7 => {
                    let mut path = Path::new();
                    path.move_to(rect.origin());
                    path.line_to(Point::new(rect.x1, rect.y0));
                    path.line_to(rect.center());
                    path.close();
                    p.fill_path(&path, color);
                }
                8 => p.with_clip(rect, radius, |p| random_scene(p, rng, 4, size, depth + 1)),
                9 => {
                    let alpha = rng.range(0.1, 0.9) as f32;
                    p.with_opacity(alpha, rect, |p| random_scene(p, rng, 4, size, depth + 1));
                }
                _ => {
                    let t = Transform::scale_about(rng.range(0.5, 1.6), rect.center());
                    p.with_transform(t, |p| random_scene(p, rng, 4, size, depth + 1));
                }
            }
        }
    }

    /// Asserts that two frames look the same: every premultiplied channel within 2 of 255.
    ///
    /// Not bit for bit, because vello isn't: coverage sums vary by a rounding step from run to
    /// run, and where an image sits in the atlas shifts its sampling by up to two. Neither
    /// depends on the path a frame takes.
    fn assert_same(got: &[u8], expected: &[u8], what: &str) {
        assert_eq!(got.len(), expected.len(), "{what}");
        let premultiplied = |p: &[u8], c: usize| {
            let alpha = f64::from(p[3]);
            if c == 3 {
                alpha
            } else {
                f64::from(p[c]) * alpha / 255.0
            }
        };
        let wrong = got
            .chunks(4)
            .zip(expected.chunks(4))
            .filter(|(a, b)| {
                (0..4).any(|c| (premultiplied(a, c) - premultiplied(b, c)).abs() > 2.5)
            })
            .count();
        assert_eq!(wrong, 0, "{what}: {wrong} pixels differ");
    }

    /// Lone frames, bursts, resizes, scale changes, transparent and opaque backgrounds, scenes
    /// that outgrow the scratch buffers, and memory released at different times: whatever came
    /// before, each frame looks as a new renderer drawing only that frame would show it.
    fn assert_every_frame_matches_a_fresh_renderer(seed: u64) {
        let Some(gpu) = Gpu::new() else { return };
        let usage = FrameRenderer::surface_usage(&gpu.device, FORMAT, wgpu::TextureUsages::all());
        let mut frames = FrameRenderer::new(&gpu.device, FORMAT, usage).unwrap();
        let mut canvas = Canvas::new();
        let mut rng = Rng(seed);
        let (mut w, mut h, mut scale) = (640, 480, 2.0);
        for i in 0..12 {
            if rng.below(6) == 0 {
                w = 1 + rng.below(900) as u32;
                h = 1 + rng.below(700) as u32;
            }
            if rng.below(8) == 0 {
                scale = [1.0, 1.5, 2.0][rng.below(3) as usize];
            }
            // Now and then a scene far larger than the last, so that scratch overflows.
            let n = if rng.below(6) == 0 {
                2500
            } else {
                rng.below(40)
            };
            let mut painter = canvas.begin_frame(scale);
            let size = (f64::from(w) / scale, f64::from(h) / scale);
            random_scene(&mut painter, &mut rng, n, size, 0);
            let background = match rng.below(3) {
                0 => Color::TRANSPARENT,
                1 => rng.color(),
                _ => Color::WHITE,
            };
            let lone = rng.below(2) == 0;
            let surface = gpu.surface(usage, w, h, &mut rng);
            gpu.frame(&mut frames, &canvas, background, &surface, lone);
            let expected = gpu.reference(&canvas, background, w, h);
            let what =
                format!("seed {seed}, frame {i} ({w}×{h} at {scale}, {n} items, lone: {lone})");
            assert_same(&gpu.pixels(&surface), &expected, &what);
            match rng.below(4) {
                0 => frames.release(&gpu.device),
                1 | 2 => frames.keep_for_lone_frames(&gpu.device),
                _ => {}
            }
        }
    }

    // Four sequences in tests of their own, because they run side by side: nearly all the time
    // goes into compiling shaders for the new renderers.
    #[test]
    fn every_frame_matches_a_fresh_renderer_1() {
        assert_every_frame_matches_a_fresh_renderer(0x5eed_cafe_f00d);
    }

    #[test]
    fn every_frame_matches_a_fresh_renderer_2() {
        assert_every_frame_matches_a_fresh_renderer(0xace_0fba5e);
    }

    #[test]
    fn every_frame_matches_a_fresh_renderer_3() {
        assert_every_frame_matches_a_fresh_renderer(0xdec0_de00_1234);
    }

    #[test]
    fn every_frame_matches_a_fresh_renderer_4() {
        assert_every_frame_matches_a_fresh_renderer(0x1234_5678_9abc);
    }

    /// A first frame, with nothing sized yet, may overflow several times over before it fits.
    #[test]
    fn a_lone_first_frame_that_overflows_is_complete_when_presented() {
        let Some(gpu) = Gpu::new() else { return };
        let usage = FrameRenderer::surface_usage(&gpu.device, FORMAT, wgpu::TextureUsages::all());
        let mut frames = FrameRenderer::new(&gpu.device, FORMAT, usage).unwrap();
        let mut canvas = Canvas::new();
        let mut rng = Rng(99);
        let mut painter = canvas.begin_frame(2.0);
        random_scene(&mut painter, &mut rng, 6000, (640.0, 400.0), 0);
        let surface = gpu.surface(usage, 1280, 800, &mut rng);
        let to = FrameTarget {
            device: &gpu.device,
            queue: &gpu.queue,
            surface: &surface,
            lone: true,
            timer: None,
        };
        // Drawn once: the surface is presented right after this.
        frames.draw(&canvas, Color::BLACK, &to).unwrap();
        let expected = gpu.reference(&canvas, Color::BLACK, 1280, 800);
        assert_same(&gpu.pixels(&surface), &expected, "first frame");
        assert!(!frames.settle(&gpu.device));
    }

    /// The target left by a burst misses the lone frames after it, so it's nothing to fall back
    /// on: a dropped frame would bring an older one back on screen.
    #[test]
    fn a_burst_after_a_lone_frame_never_shows_an_older_frame() {
        let Some(gpu) = Gpu::new() else { return };
        let usage = FrameRenderer::surface_usage(&gpu.device, FORMAT, wgpu::TextureUsages::all());
        let mut frames = FrameRenderer::new(&gpu.device, FORMAT, usage).unwrap();
        let mut canvas = Canvas::new();
        let mut rng = Rng(17);
        let surface = gpu.surface(usage, 640, 480, &mut rng);
        for (n, lone) in [(5, false), (5, true)] {
            let mut painter = canvas.begin_frame(1.0);
            random_scene(&mut painter, &mut rng, n, (640.0, 480.0), 0);
            gpu.frame(&mut frames, &canvas, Color::WHITE, &surface, lone);
        }
        let mut painter = canvas.begin_frame(1.0);
        random_scene(&mut painter, &mut rng, 6000, (640.0, 480.0), 0);
        gpu.burst_frame(&mut frames, &canvas, &surface);
        let expected = gpu.reference(&canvas, Color::WHITE, 640, 480);
        assert_same(
            &gpu.pixels(&surface),
            &expected,
            "the first frame of the burst",
        );
    }

    /// The window redraws after a dropped frame, and by then the content may have grown again.
    /// A window that sits idle keeps what lone frames need first and releases everything later.
    /// The next frame must fit at once: each time it doesn't, it's drawn again.
    #[test]
    fn a_frame_like_the_last_fits_at_once_after_an_idle_spell() {
        let Some(gpu) = Gpu::new() else { return };
        let usage = FrameRenderer::surface_usage(&gpu.device, FORMAT, wgpu::TextureUsages::all());
        let mut frames = FrameRenderer::new(&gpu.device, FORMAT, usage).unwrap();
        let mut canvas = Canvas::new();
        let mut capacity = Vec::new();
        for i in 0..6 {
            let mut painter = canvas.begin_frame(2.0);
            random_scene(&mut painter, &mut Rng(3), 3000, (640.0, 400.0), 0);
            let surface = gpu.surface(usage, 1280, 800, &mut Rng(i));
            gpu.frame(&mut frames, &canvas, Color::BLACK, &surface, i % 2 == 0);
            frames.keep_for_lone_frames(&gpu.device);
            frames.release(&gpu.device);
            capacity.push(frames.renderer.bump_capacity_bytes());
        }
        let fitted = capacity[0];
        assert!(
            fitted > 4 << 20,
            "the frame must need more than the minimum"
        );
        assert_eq!(capacity, [fitted; 6]);
    }

    /// The target now lags behind, so that redraw must be complete whatever it takes, whether
    /// the window waited to hear about the drop or the next frame finds out.
    #[test]
    fn a_frame_after_a_dropped_one_is_complete() {
        let Some(gpu) = Gpu::new() else { return };
        let usage = FrameRenderer::surface_usage(&gpu.device, FORMAT, wgpu::TextureUsages::all());
        for wait in [true, false] {
            let mut frames = FrameRenderer::new(&gpu.device, FORMAT, usage).unwrap();
            let mut canvas = Canvas::new();
            let mut rng = Rng(23);
            let surface = gpu.surface(usage, 640, 480, &mut rng);
            // A new target's first frame is always complete; the second one doesn't fit.
            for (n, dropped) in [(5, false), (500, true), (6000, false)] {
                let mut painter = canvas.begin_frame(1.0);
                random_scene(&mut painter, &mut rng, n, (640.0, 480.0), 0);
                gpu.burst_frame(&mut frames, &canvas, &surface);
                if wait || n != 500 {
                    assert_eq!(frames.settle(&gpu.device), dropped, "{n} items");
                } else {
                    let all = wgpu::PollType::wait_indefinitely();
                    gpu.device.poll(all).unwrap();
                }
            }
            let expected = gpu.reference(&canvas, Color::WHITE, 640, 480);
            let what = format!("the redraw (waited: {wait})");
            assert_same(&gpu.pixels(&surface), &expected, &what);
        }
    }

    /// Nor is there anything to fall back on once the target was released.
    #[test]
    fn the_first_frame_into_a_new_target_is_complete() {
        let Some(gpu) = Gpu::new() else { return };
        let usage = FrameRenderer::surface_usage(&gpu.device, FORMAT, wgpu::TextureUsages::all());
        let mut frames = FrameRenderer::new(&gpu.device, FORMAT, usage).unwrap();
        let mut canvas = Canvas::new();
        let mut rng = Rng(5);
        let surface = gpu.surface(usage, 640, 480, &mut rng);
        for n in [5, 6000] {
            let mut painter = canvas.begin_frame(1.0);
            random_scene(&mut painter, &mut rng, n, (640.0, 480.0), 0);
            gpu.burst_frame(&mut frames, &canvas, &surface);
            assert!(!frames.settle(&gpu.device), "{n} items");
            if n == 5 {
                frames.release(&gpu.device);
            }
        }
        let expected = gpu.reference(&canvas, Color::WHITE, 640, 480);
        assert_same(&gpu.pixels(&surface), &expected, "after a release");
    }

    /// In a burst the CPU records frames while the GPU still draws earlier ones, whose buffers
    /// mustn't be written again yet.
    #[test]
    fn frames_recorded_while_the_gpu_is_busy_dont_mix() {
        let Some(gpu) = Gpu::new() else { return };
        let usage = FrameRenderer::surface_usage(&gpu.device, FORMAT, wgpu::TextureUsages::all());
        let mut frames = FrameRenderer::new(&gpu.device, FORMAT, usage).unwrap();
        // The same amount of content each time, so that the frames want the same buffers.
        let scenes: Vec<_> = (0..4)
            .map(|i| {
                let mut canvas = Canvas::new();
                let mut painter = canvas.begin_frame(1.0);
                for y in 0..40 {
                    let rect = Rect::from_xywh(f64::from(i) * 90.0, f64::from(y) * 12.0, 80.0, 9.0);
                    painter.fill_rect(rect, 3.0, Color::rgb8(40 + i * 60, 90, 200));
                }
                canvas
            })
            .collect();
        let mut rng = Rng(31);
        let warm_up = gpu.surface(usage, 640, 480, &mut rng);
        gpu.frame(&mut frames, &scenes[0], Color::WHITE, &warm_up, false);
        let surfaces = [0; 4].map(|_| gpu.surface(usage, 640, 480, &mut rng));
        for (canvas, surface) in scenes.iter().zip(&surfaces) {
            gpu.burst_frame(&mut frames, canvas, surface);
        }
        assert!(!frames.settle(&gpu.device));
        for (i, (canvas, surface)) in scenes.iter().zip(&surfaces).enumerate() {
            let expected = gpu.reference(canvas, Color::WHITE, 640, 480);
            assert_same(&gpu.pixels(surface), &expected, &format!("frame {i}"));
        }
    }

    /// The point of drawing straight to the surface and keeping fitted buffers.
    #[test]
    fn repeated_lone_frames_allocate_no_target_and_keep_their_scratch() {
        let Some(gpu) = Gpu::new() else { return };
        let usage = FrameRenderer::surface_usage(&gpu.device, FORMAT, wgpu::TextureUsages::all());
        let mut frames = FrameRenderer::new(&gpu.device, FORMAT, usage).unwrap();
        if !frames.direct {
            return;
        }
        let mut canvas = Canvas::new();
        let mut held = Vec::new();
        for i in 0..8 {
            // A busy burst first, then small frames that come one at a time.
            let mut rng = Rng(3);
            let n = if i == 0 { 4000 } else { 30 };
            let mut painter = canvas.begin_frame(2.0);
            random_scene(&mut painter, &mut rng, n, (640.0, 400.0), 0);
            let surface = gpu.surface(usage, 1280, 800, &mut rng);
            gpu.frame(&mut frames, &canvas, Color::BLACK, &surface, i > 0);
            assert_eq!(frames.target.is_some(), i == 0);
            assert_eq!(frames.holds_burst_target(), i == 0);
            let drawing = frames.renderer.scratch_bytes();
            frames.keep_for_lone_frames(&gpu.device);
            assert!(frames.target.is_none() && !frames.holds_burst_target());
            held.push((drawing, frames.renderer.scratch_bytes()));
        }
        let (drawing, kept) = held[7];
        assert!(
            kept < held[0].0,
            "scratch shrinks after the burst: {held:?}"
        );
        assert_eq!(
            drawing, kept,
            "a repeated frame needs nothing new: {held:?}"
        );
        assert!(held[3..].iter().all(|h| *h == held[7]), "{held:?}");

        // Bursts leave nothing behind but what the lone frames need: neither a burst of ever
        // busier frames, nor one of the same small frame, which takes a set of buffers for
        // every frame the GPU hasn't finished.
        for busier in [3, 0] {
            for i in 0..20 {
                let mut painter = canvas.begin_frame(2.0);
                let n = 30 + i * busier;
                random_scene(&mut painter, &mut Rng(3), n, (640.0, 400.0), 0);
                let surface = gpu.surface(usage, 1280, 800, &mut Rng(i));
                gpu.burst_frame(&mut frames, &canvas, &surface);
            }
            frames.settle(&gpu.device);
            let burst = frames.renderer.scratch_bytes();
            assert!(burst > kept, "{burst} after the burst, {kept} before");
            for _ in 0..3 {
                frames.keep_for_lone_frames(&gpu.device);
                let mut painter = canvas.begin_frame(2.0);
                random_scene(&mut painter, &mut Rng(3), 30, (640.0, 400.0), 0);
                let surface = gpu.surface(usage, 1280, 800, &mut Rng(3));
                gpu.frame(&mut frames, &canvas, Color::BLACK, &surface, true);
            }
            assert_eq!(frames.renderer.scratch_bytes(), kept, "busier by {busier}");
        }
        frames.release(&gpu.device);
        assert_eq!(frames.renderer.scratch_bytes(), 0);
    }
}

//! Draws a `Scene` on the GPU with one instanced pipeline.
//!
//! Colors stay sRGB-encoded and blend in that space with premultiplied alpha, like CSS and
//! browsers. The targets store values as they are; only when a window offers nothing but sRGB
//! formats does the shader convert its output (then blending is linear).
//!
//! A scene equal to the last one reuses the instance buffer, and the window is not drawn again.
#![forbid(unsafe_code)]
use crate::scene::{Rgba, Scene};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use winit::window::Window;

mod atlas;
mod batch;
mod canvas;
mod glyphs;
mod offscreen;
mod pipeline;
mod surface;
#[cfg(test)]
mod tests;

use batch::Instance;
use glyphs::Glyphs;
use offscreen::Offscreen;
use pipeline::Pipeline;
use surface::Surface;

pub struct Renderer {
    window: Option<Arc<Window>>,
    gpu: Option<Gpu>,
}

struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: Option<Surface>,
    pipeline: Pipeline,
    canvases: canvas::Canvases,
    frame: Frame,
    glyphs: Glyphs,
    offscreen: Option<Offscreen>,
    max_texture: u32,
    lost: Arc<AtomicBool>,
    error: Arc<Mutex<Option<wgpu::Error>>>,
}

/// The instances of the last prepared scene. Every buffer only grows, so equal frames allocate nothing.
#[derive(Default)]
struct Frame {
    scene: Scene,
    size: [u32; 2],
    valid: bool,
    instances: Vec<Instance>,
    count: u32,
    buffer: Option<wgpu::Buffer>,
    globals: [u32; 4],
}

impl Frame {
    fn matches(&self, scene: &Scene, width: u32, height: u32) -> bool {
        self.valid && self.size == [width, height] && self.scene == *scene
    }

    fn remember(&mut self, scene: &Scene, width: u32, height: u32) {
        self.scene.width = scene.width;
        self.scene.height = scene.height;
        self.scene.background = scene.background;
        self.scene.items.clone_from(&scene.items);
        self.size = [width, height];
        self.valid = true;
    }
}

impl Renderer {
    /// `None` draws offscreen.
    pub fn new(window: Option<Arc<Window>>) -> Result<Self, String> {
        let gpu = Gpu::new(window.as_ref())?;
        Ok(Self {
            window,
            gpu: Some(gpu),
        })
    }

    /// Draw and present to the window. A minimised window, or one that already shows this
    /// scene, draws nothing.
    pub fn draw(&mut self, scene: &Scene) -> Result<(), String> {
        let Some(window) = self.window.clone() else {
            return Err("the renderer has no window".into());
        };
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        let gpu = live(&mut self.gpu, self.window.as_ref())?;
        check_size(gpu, size.width, size.height)?;
        let result = gpu.present(&window, scene, size.width, size.height);
        gpu.finish(result)
    }

    /// Draw offscreen and return `width * height * 4` straight-alpha sRGB bytes.
    pub fn read(&mut self, scene: &Scene) -> Result<Vec<u8>, String> {
        if scene.width == 0 || scene.height == 0 {
            return Ok(Vec::new());
        }
        let gpu = live(&mut self.gpu, self.window.as_ref())?;
        check_size(gpu, scene.width, scene.height)?;
        let result = gpu.read(scene);
        gpu.finish(result)
    }
}

/// The live device, recreated after it was lost.
fn live<'a>(gpu: &'a mut Option<Gpu>, window: Option<&Arc<Window>>) -> Result<&'a mut Gpu, String> {
    if gpu.as_ref().is_some_and(|g| g.lost.load(Ordering::Relaxed)) {
        *gpu = None;
    }
    match gpu {
        Some(gpu) => Ok(gpu),
        None => Ok(gpu.insert(Gpu::new(window)?)),
    }
}

fn check_size(gpu: &Gpu, width: u32, height: u32) -> Result<(), String> {
    if width > gpu.max_texture || height > gpu.max_texture {
        return Err(format!(
            "the image is {width}x{height} pixels, but this graphics device allows at most {0}x{0}",
            gpu.max_texture
        ));
    }
    Ok(())
}

impl Gpu {
    fn new(window: Option<&Arc<Window>>) -> Result<Self, String> {
        let desc = match window {
            Some(w) => {
                wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(w.clone()))
            }
            None => wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
        };
        let instance = wgpu::Instance::new(desc);
        let surface = window.map(|w| Surface::create(&instance, w)).transpose()?;
        let adapter = adapter(&instance, surface.as_ref())?;
        let (device, queue) = device(&adapter)?;
        let error = Arc::new(Mutex::new(None));
        let slot = error.clone();
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut slot) = slot.lock() {
                slot.get_or_insert(e);
            }
        }));
        let lost = Arc::new(AtomicBool::new(false));
        let flag = lost.clone();
        device.set_device_lost_callback(move |_, _| flag.store(true, Ordering::Relaxed));
        let surface = surface.map(|s| Surface::new(s, &adapter)).transpose()?;
        let max_texture = device.limits().max_texture_dimension_2d;
        let gpu = Self {
            pipeline: Pipeline::new(&device),
            canvases: canvas::Canvases::new(&device),
            glyphs: Glyphs::new(&device, max_texture),
            instance,
            adapter,
            device,
            queue,
            surface,
            frame: Frame::default(),
            offscreen: None,
            max_texture,
            lost,
            error,
        };
        if let Some(e) = gpu.error.lock().ok().and_then(|mut e| e.take()) {
            return Err(format!("cannot prepare drawing: {e}"));
        }
        Ok(gpu)
    }

    /// Reports an error that wgpu raised while drawing. Anything but a validation error marks
    /// the device as lost, so the next frame starts with a new one.
    fn finish<T>(&mut self, result: Result<T, String>) -> Result<T, String> {
        match self.error.lock().ok().and_then(|mut e| e.take()) {
            None => result,
            Some(error) => {
                if !matches!(error, wgpu::Error::Validation { .. }) {
                    self.lost.store(true, Ordering::Relaxed);
                }
                self.frame.valid = false;
                Err(format!("drawing failed: {error}"))
            }
        }
    }

    /// Builds and uploads the instances, unless the scene is the one already uploaded.
    fn prepare(
        &mut self,
        scene: &Scene,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        let globals = [
            (width as f32).to_bits(),
            (height as f32).to_bits(),
            u32::from(format.has_srgb_suffix()),
            0,
        ];
        if globals != self.frame.globals {
            self.pipeline.write_globals(&self.queue, &globals);
            self.frame.globals = globals;
        }
        if self.frame.matches(scene, width, height) {
            self.canvases.refresh(&self.device, &self.queue, false)?;
            return Ok(());
        }
        self.frame.valid = false;
        let size = [width as f32, height as f32];
        let (device, queue) = (&self.device, &self.queue);
        batch::build(
            scene,
            size,
            device,
            queue,
            &mut self.glyphs,
            &mut self.frame.instances,
        );
        self.upload(scene.items.len())?;
        self.canvases.prepare(
            &self.device,
            &self.queue,
            scene,
            size,
            format,
            &self.frame.instances,
        )?;
        self.frame.remember(scene, width, height);
        Ok(())
    }

    fn upload(&mut self, items: usize) -> Result<(), String> {
        let bytes: &[u8] = bytemuck::cast_slice(&self.frame.instances);
        let limit = self.device.limits().max_buffer_size;
        let needed = (bytes.len() as u64).max(256);
        if needed > limit {
            return Err(format!("the scene has too many items ({items})"));
        }
        if self.frame.buffer.as_ref().is_none_or(|b| b.size() < needed) {
            self.frame.buffer = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("pear instances"),
                size: needed.next_power_of_two().min(limit),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        if let Some(buffer) = &self.frame.buffer
            && !bytes.is_empty()
        {
            self.queue.write_buffer(buffer, 0, bytes);
        }
        self.frame.count = u32::try_from(self.frame.instances.len())
            .map_err(|_| format!("the scene has too many items ({items})"))?;
        Ok(())
    }

    /// Records one pass that clears to `background` and draws the prepared instances.
    fn record(
        &mut self,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        background: Rgba,
    ) -> wgpu::CommandEncoder {
        if std::mem::take(&mut self.glyphs.grown) {
            self.pipeline.bind(&self.device, &self.glyphs);
        }
        let pipeline = self.pipeline.for_format(&self.device, format);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let clear = clear_color(background, format.has_srgb_suffix());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("pear scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        let count = self.frame.count;
        if let (Some(buffer), true) = (&self.frame.buffer, count > 0) {
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, self.pipeline.bind_group(), &[]);
            pass.set_vertex_buffer(0, buffer.slice(..u64::from(count) * Instance::SIZE));
            let mut first = 0;
            for canvas in &self.canvases.draws {
                if first < canvas.at {
                    pass.draw(0..4, first..canvas.at);
                }
                canvas.record(&mut pass);
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, self.pipeline.bind_group(), &[]);
                pass.set_vertex_buffer(0, buffer.slice(..u64::from(count) * Instance::SIZE));
                first = canvas.at + 1;
            }
            if first < count {
                pass.draw(0..4, first..count);
            }
        }
        drop(pass);
        encoder
    }
}

fn clear_color(c: Rgba, linear: bool) -> wgpu::Color {
    let [r, g, b, a] = c.0.map(|v| {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    });
    let f = |v: f32| {
        let v = match linear {
            true if v <= 0.04045 => v / 12.92,
            true => ((v + 0.055) / 1.055).powf(2.4),
            false => v,
        };
        f64::from(v * a)
    };
    wgpu::Color {
        r: f(r),
        g: f(g),
        b: f(b),
        a: f64::from(a),
    }
}

fn adapter(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'static>>,
) -> Result<wgpu::Adapter, String> {
    let power_preference =
        wgpu::PowerPreference::from_env().unwrap_or(wgpu::PowerPreference::LowPower);
    let mut last = String::new();
    for force_fallback_adapter in [false, true] {
        match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference,
            force_fallback_adapter,
            compatible_surface: surface,
            ..Default::default()
        })) {
            Ok(adapter) => return Ok(adapter),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("no graphics adapter is available: {last}"))
}

fn device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue), String> {
    let limits = wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("pear ui"),
        required_limits: limits,
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    }))
    .map_err(|e| format!("cannot open the graphics device: {e}"))
}

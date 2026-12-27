//! Draws a `Scene` on the GPU with one instanced pipeline.
//!
//! Colors stay sRGB-encoded and blend in that space with premultiplied alpha, like CSS and
//! browsers; the target is a non-sRGB format, or the shader converts when only sRGB is offered.
#![forbid(unsafe_code)]
use crate::scene::{Rgba, Scene};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use winit::window::Window;

mod atlas;
mod batch;
mod glyphs;
#[cfg(test)]
mod tests;

use batch::Instance;
use glyphs::Glyphs;

const OFFSCREEN: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

pub struct Renderer {
    window: Option<Arc<Window>>,
    gpu: Option<Gpu>,
    instances: Vec<Instance>,
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: Option<Surface>,
    layout: wgpu::PipelineLayout,
    bind_layout: wgpu::BindGroupLayout,
    bind_group: Option<wgpu::BindGroup>,
    shader: wgpu::ShaderModule,
    pipelines: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    globals: wgpu::Buffer,
    sampler: wgpu::Sampler,
    instance_buffer: Option<wgpu::Buffer>,
    glyphs: Glyphs,
    offscreen: Option<Offscreen>,
    max_texture: u32,
    lost: Arc<AtomicBool>,
    error: Arc<Mutex<Option<wgpu::Error>>>,
}

struct Surface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    configured: bool,
}

struct Offscreen {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    buffer: wgpu::Buffer,
    width: u32,
    height: u32,
    row: u32,
}

impl Renderer {
    /// `None` draws offscreen.
    pub fn new(window: Option<Arc<Window>>) -> Result<Self, String> {
        let gpu = Gpu::new(window.clone())?;
        Ok(Self {
            window,
            gpu: Some(gpu),
            instances: Vec::new(),
        })
    }

    /// Draw and present to the window. A minimised window draws nothing.
    pub fn draw(&mut self, scene: &Scene) -> Result<(), String> {
        let Some(window) = self.window.clone() else {
            return Err("the renderer has no window".into());
        };
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        let gpu = live(&mut self.gpu, &self.window)?;
        check_size(gpu, size.width, size.height)?;
        let result = gpu.present(scene, size.width, size.height, &mut self.instances);
        self.finish(result)
    }

    /// Draw offscreen and return `width * height * 4` sRGB bytes.
    pub fn read(&mut self, scene: &Scene) -> Result<Vec<u8>, String> {
        if scene.width == 0 || scene.height == 0 {
            return Ok(Vec::new());
        }
        let gpu = live(&mut self.gpu, &self.window)?;
        check_size(gpu, scene.width, scene.height)?;
        let result = gpu.read(scene, &mut self.instances);
        self.finish(result)
    }

    fn finish<T>(&mut self, result: Result<T, String>) -> Result<T, String> {
        let Some(gpu) = &self.gpu else {
            return result;
        };
        match gpu.error.lock().ok().and_then(|mut e| e.take()) {
            None => result,
            Some(error) => {
                if !matches!(error, wgpu::Error::Validation { .. }) {
                    gpu.lost.store(true, Ordering::Relaxed);
                }
                Err(format!("drawing failed: {error}"))
            }
        }
    }
}

/// The live device, recreated after it was lost.
fn live<'a>(gpu: &'a mut Option<Gpu>, window: &Option<Arc<Window>>) -> Result<&'a mut Gpu, String> {
    if gpu.as_ref().is_none_or(|g| g.lost.load(Ordering::Relaxed)) {
        *gpu = None;
        *gpu = Some(Gpu::new(window.clone())?);
    }
    gpu.as_mut()
        .ok_or_else(|| "the graphics device is not available".into())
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
    fn new(window: Option<Arc<Window>>) -> Result<Self, String> {
        let desc = match &window {
            Some(w) => {
                wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(w.clone()))
            }
            None => wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
        };
        let instance = wgpu::Instance::new(desc);
        let surface = match &window {
            Some(w) => Some(
                instance
                    .create_surface(w.clone())
                    .map_err(|e| format!("cannot draw in the window: {e}"))?,
            ),
            None => None,
        };
        let adapter = adapter(&instance, surface.as_ref())?;
        let limits = wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("pear ui"),
            required_limits: limits,
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .map_err(|e| format!("cannot open the graphics device: {e}"))?;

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

        let surface = match surface {
            Some(surface) => Some(configure(surface, &adapter)?),
            None => None,
        };

        let shader = device.create_shader_module(wgpu::include_wgsl!("render/shader.wgsl"));
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture_entry(1),
                texture_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let max_texture = device.limits().max_texture_dimension_2d;
        let glyphs = Glyphs::new(&device, max_texture);
        let gpu = Self {
            device,
            queue,
            surface,
            layout,
            bind_layout,
            bind_group: None,
            shader,
            pipelines: Vec::new(),
            globals,
            sampler,
            instance_buffer: None,
            glyphs,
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

    fn present(
        &mut self,
        scene: &Scene,
        width: u32,
        height: u32,
        instances: &mut Vec<Instance>,
    ) -> Result<(), String> {
        let s = self.surface.as_mut().ok_or("the renderer has no window")?;
        if !s.configured || s.config.width != width || s.config.height != height {
            s.config.width = width;
            s.config.height = height;
            s.surface.configure(&self.device, &s.config);
            s.configured = true;
        }
        let mut frame = None;
        for _ in 0..2 {
            match s.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(t) => {
                    frame = Some(t);
                    break;
                }
                wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
                    s.configured = false;
                    frame = Some(t);
                    break;
                }
                wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                    return Ok(());
                }
                wgpu::CurrentSurfaceTexture::Outdated => {
                    s.surface.configure(&self.device, &s.config);
                }
                wgpu::CurrentSurfaceTexture::Lost => {
                    // Recreating the device also recreates the surface.
                    self.lost.store(true, Ordering::Relaxed);
                    return Err("the window surface was lost; the next frame recreates it".into());
                }
                wgpu::CurrentSurfaceTexture::Validation => {
                    return Err("the window surface is not valid".into());
                }
            }
        }
        let Some(frame) = frame else {
            return Ok(());
        };
        let format = s.config.format;
        let view = frame.texture.create_view(&Default::default());
        let encoder = self.encode(scene, &view, format, width, height, instances)?;
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        Ok(())
    }

    fn read(&mut self, scene: &Scene, instances: &mut Vec<Instance>) -> Result<Vec<u8>, String> {
        let (width, height) = (scene.width, scene.height);
        if self
            .offscreen
            .as_ref()
            .is_none_or(|o| o.width != width || o.height != height)
        {
            self.offscreen = None;
            self.offscreen = Some(self.offscreen_target(width, height)?);
        }
        let view = self
            .offscreen
            .as_ref()
            .ok_or("no offscreen target")?
            .view
            .clone();
        let mut encoder = self.encode(scene, &view, OFFSCREEN, width, height, instances)?;
        let o = self.offscreen.as_ref().ok_or("no offscreen target")?;
        encoder.copy_texture_to_buffer(
            o.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &o.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(o.row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);
        let mapped = Arc::new(Mutex::new(None));
        let done = mapped.clone();
        o.buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            if let Ok(mut d) = done.lock() {
                *d = Some(r);
            }
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("drawing did not finish: {e}"))?;
        match mapped.lock().ok().and_then(|mut m| m.take()) {
            Some(Ok(())) => {}
            Some(Err(e)) => return Err(format!("cannot read the image: {e}")),
            None => return Err("cannot read the image".into()),
        }
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        {
            let data = o
                .buffer
                .slice(..)
                .get_mapped_range()
                .map_err(|e| format!("cannot read the image: {e}"))?;
            for row in data.chunks_exact(o.row as usize).take(height as usize) {
                pixels.extend_from_slice(&row[..width as usize * 4]);
            }
        }
        o.buffer.unmap();
        for px in pixels.chunks_exact_mut(4) {
            let a = u32::from(px[3]);
            if a != 0 && a != 255 {
                for c in &mut px[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        Ok(pixels)
    }

    fn offscreen_target(&self, width: u32, height: u32) -> Result<Offscreen, String> {
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let size = u64::from(row) * u64::from(height);
        if size > self.device.limits().max_buffer_size {
            return Err(format!("{width}x{height} pixels is too large to read back"));
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("pear offscreen"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OFFSCREEN,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pear readback"),
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Offscreen {
            view: texture.create_view(&Default::default()),
            texture,
            buffer,
            width,
            height,
            row,
        })
    }

    fn encode(
        &mut self,
        scene: &Scene,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        instances: &mut Vec<Instance>,
    ) -> Result<wgpu::CommandEncoder, String> {
        batch::build(
            scene,
            [width as f32, height as f32],
            &self.device,
            &self.queue,
            &mut self.glyphs,
            instances,
        );
        let bytes: &[u8] = bytemuck::cast_slice(instances);
        let limit = self.device.limits().max_buffer_size;
        let needed = (bytes.len() as u64).max(256);
        if needed > limit {
            return Err(format!(
                "the scene has too many items ({})",
                scene.items.len()
            ));
        }
        if self
            .instance_buffer
            .as_ref()
            .is_none_or(|b| b.size() < needed)
        {
            self.instance_buffer = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("pear instances"),
                size: needed.next_power_of_two().min(limit),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let pipeline = self.pipeline(format);
        let buffer = self.instance_buffer.as_ref().ok_or("no instance buffer")?;
        if !bytes.is_empty() {
            self.queue.write_buffer(buffer, 0, bytes);
        }
        let globals = [
            (width as f32).to_bits(),
            (height as f32).to_bits(),
            u32::from(format.has_srgb_suffix()),
            0,
        ];
        self.queue
            .write_buffer(&self.globals, 0, bytemuck::cast_slice(&globals));
        if self.glyphs.grown || self.bind_group.is_none() {
            self.glyphs.grown = false;
            self.bind_group = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.bind_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.globals.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&self.glyphs.mask.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&self.glyphs.color.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            }));
        }
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("pear scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear_color(
                            scene.background,
                            format.has_srgb_suffix(),
                        )),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            if !instances.is_empty() {
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, self.bind_group.as_ref(), &[]);
                pass.set_vertex_buffer(0, buffer.slice(..bytes.len() as u64));
                pass.draw(0..4, 0..instances.len() as u32);
            }
        }
        Ok(encoder)
    }

    fn pipeline(&mut self, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        if let Some((_, p)) = self.pipelines.iter().find(|(f, _)| *f == format) {
            return p.clone();
        }
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("pear scene"),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(Instance::LAYOUT)],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        self.pipelines.push((format, pipeline.clone()));
        pipeline
    }
}

fn configure(surface: wgpu::Surface<'static>, adapter: &wgpu::Adapter) -> Result<Surface, String> {
    let caps = surface.get_capabilities(adapter);
    let unsupported = "the window cannot show this graphics device's images";
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| !f.has_srgb_suffix())
        .or_else(|| caps.formats.first().copied())
        .ok_or(unsupported)?;
    let mut config = surface
        .get_default_config(adapter, 1, 1)
        .ok_or(unsupported)?;
    config.format = format;
    if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
        config.alpha_mode = wgpu::CompositeAlphaMode::Opaque;
    }
    config.present_mode = wgpu::PresentMode::AutoVsync;
    config.desired_maximum_frame_latency = 1;
    config.view_formats.clear();
    Ok(Surface {
        surface,
        config,
        configured: false,
    })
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

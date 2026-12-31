use super::batch::Instance;
use crate::scene::{Scene, Shape};
use std::{collections::HashMap, sync::Arc, time::Instant};
use wgpu::util::{BufferInitDescriptor, DeviceExt};
use wgpu::*;

const SAMPLE: &str =
    "fn shade(uv: vec2f) -> vec4f { return textureSample(image, image_sampler, uv); }";
const QUAD: [[f32; 4]; 6] = [
    [0., 0., 0., 0.],
    [1., 0., 1., 0.],
    [0., 1., 0., 1.],
    [1., 0., 1., 0.],
    [1., 1., 1., 1.],
    [0., 1., 0., 1.],
];

pub(super) struct Draw {
    pub at: u32,
    pipeline: RenderPipeline,
    group: BindGroup,
    vertices: Buffer,
    count: u32,
    uniform: Buffer,
    animated: bool,
    native: Option<(Arc<str>, Texture)>,
}

impl Draw {
    pub fn record(&self, pass: &mut RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.draw(0..self.count, 0..1);
    }
}

pub(super) struct Canvases {
    pub draws: Vec<Draw>,
    pub(super) start: Instant,
    layout: BindGroupLayout,
    sampler: Sampler,
    pipelines: HashMap<(TextureFormat, Arc<str>), RenderPipeline>,
}

impl Canvases {
    pub fn new(device: &Device) -> Self {
        let entry = |binding, ty| BindGroupLayoutEntry {
            binding,
            ty,
            visibility: ShaderStages::VERTEX_FRAGMENT,
            count: None,
        };
        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Pear canvas"),
            entries: &[
                entry(
                    0,
                    BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(2, BindingType::Sampler(SamplerBindingType::Filtering)),
            ],
        });
        Self {
            layout,
            start: Instant::now(),
            draws: Vec::new(),
            pipelines: HashMap::new(),
            sampler: device.create_sampler(&SamplerDescriptor {
                mag_filter: FilterMode::Linear,
                min_filter: FilterMode::Linear,
                ..Default::default()
            }),
        }
    }

    fn pipeline(
        &mut self,
        device: &Device,
        format: TextureFormat,
        source: Arc<str>,
    ) -> Result<RenderPipeline, String> {
        let key = (format, source);
        if let Some(p) = self.pipelines.get(&key) {
            return Ok(p.clone());
        }
        let scope = device.push_error_scope(ErrorFilter::Validation);
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Pear canvas shader"),
            source: ShaderSource::Wgsl(
                format!("{}\n{}", include_str!("canvas.wgsl"), key.1).into(),
            ),
        });
        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&self.layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Pear canvas"),
            layout: Some(&layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("canvas_vertex"),
                compilation_options: Default::default(),
                buffers: &[Some(VertexBufferLayout {
                    array_stride: 16,
                    step_mode: VertexStepMode::Vertex,
                    attributes: &vertex_attr_array![0=>Float32x4],
                })],
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("canvas_fragment"),
                compilation_options: Default::default(),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        if let Some(err) = pollster::block_on(scope.pop()) {
            return Err(format!("invalid canvas shader: {err}"));
        }
        if self.pipelines.len() >= 64 {
            self.pipelines.clear();
        }
        self.pipelines.insert(key, pipeline.clone());
        Ok(pipeline)
    }

    pub fn prepare(
        &mut self,
        device: &Device,
        queue: &Queue,
        scene: &Scene,
        size: [f32; 2],
        format: TextureFormat,
        instances: &[Instance],
    ) -> Result<(), String> {
        self.draws.clear();
        let mut pixels = 0u64;
        for (at, instance) in instances.iter().enumerate() {
            let Some(index) = instance.canvas() else {
                continue;
            };
            let item = &scene.items[index];
            let (rect, opacity, draw) = match &item.shape {
                Shape::Image { rect, .. } => (*rect, 1., None),
                Shape::Gpu {
                    rect,
                    opacity,
                    draw,
                } => (*rect, *opacity, Some(draw.as_ref())),
                _ => unreachable!(),
            };
            let native = draw.filter(|d| d.native);
            let (dims, data) = match &item.shape {
                Shape::Image { rgba, .. } => ([rect.w as u32, rect.h as u32], Some(rgba.as_ref())),
                _ if native.is_some() => ([rect.w as u32, rect.h as u32], None),
                _ => draw
                    .and_then(|d| d.texture.as_ref())
                    .map_or(([1, 1], Some(&[255u8; 4][..])), |(dims, bytes)| {
                        (*dims, Some(bytes.as_ref()))
                    }),
            };
            let [width, height] = dims;
            let area = u64::from(width) * u64::from(height);
            pixels = pixels.saturating_add(area);
            if dims
                .iter()
                .any(|&n| n == 0 || n > device.limits().max_texture_dimension_2d)
                || pixels > 32 * 1024 * 1024
                || self.draws.len() >= 1024
            {
                return Err("canvas exceeds GPU texture or draw limit".into());
            }
            if data.is_some_and(|bytes| bytes.len() as u64 != area * 4) {
                return Err("invalid or oversized Canvas image".into());
            }
            let source = draw
                .filter(|d| !d.native)
                .map_or_else(|| Arc::from(SAMPLE), |d| d.source.clone());
            let pipeline = self.pipeline(device, format, source)?;
            let image = device.create_texture(&TextureDescriptor {
                label: Some("canvas image"),
                size: Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                texture_binding_view_dimension: None,
                format: TextureFormat::Rgba8Unorm,
                usage: TextureUsages::TEXTURE_BINDING
                    | TextureUsages::COPY_DST
                    | TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            if let Some(bytes) = data {
                queue.write_texture(
                    image.as_image_copy(),
                    bytes,
                    TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * 4),
                        rows_per_image: Some(height),
                    },
                    image.size(),
                );
            }
            let c = item.clip;
            let mut values = [
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                size[0],
                size[1],
                0.,
                opacity,
                0.,
                0.,
                0.,
                0.,
                c.x.max(rect.x),
                c.y.max(rect.y),
                (c.x + c.w).min(rect.x + rect.w),
                (c.y + c.h).min(rect.y + rect.h),
                f32::from(format.has_srgb_suffix()),
                0.,
                0.,
                0.,
            ];
            if let Some(d) = draw {
                values[8..12].copy_from_slice(&d.params);
            }
            let buffer = |contents, usage| {
                device.create_buffer_init(&BufferInitDescriptor {
                    label: None,
                    contents,
                    usage,
                })
            };
            let uniform = buffer(
                bytemuck::cast_slice(&values),
                BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            );
            let vertices = draw
                .filter(|d| !d.vertices.is_empty())
                .map_or(&QUAD[..], |d| d.vertices.as_slice());
            let group = device.create_bind_group(&BindGroupDescriptor {
                label: None,
                layout: &self.layout,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::TextureView(
                            &image.create_view(&Default::default()),
                        ),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            self.draws.push(Draw {
                at: at as u32,
                pipeline,
                group,
                uniform,
                count: vertices.len() as u32,
                vertices: buffer(bytemuck::cast_slice(vertices), BufferUsages::VERTEX),
                animated: draw.is_some_and(|d| d.animated),
                native: native.map(|d| (d.source.clone(), image)),
            });
        }
        self.refresh(device, queue, true)
    }

    pub fn refresh(&self, device: &Device, queue: &Queue, initial: bool) -> Result<(), String> {
        let time = self.start.elapsed().as_secs_f32();
        for draw in &self.draws {
            if draw.animated {
                queue.write_buffer(&draw.uniform, 24, bytemuck::bytes_of(&time));
            }
            if (initial || draw.animated)
                && let Some((name, target)) = &draw.native
            {
                crate::native_gpu::draw(
                    name,
                    device,
                    queue,
                    target,
                    if draw.animated { time } else { 0. },
                )?;
            }
        }
        Ok(())
    }
}

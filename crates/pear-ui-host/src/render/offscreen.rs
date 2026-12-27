//! Drawing into a texture and reading it back, for screenshots and tests.
use super::Gpu;
use crate::scene::Scene;
use std::sync::{Arc, Mutex};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

pub(super) struct Offscreen {
    texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    buffer: wgpu::Buffer,
    width: u32,
    height: u32,
    row: u32,
}

impl Gpu {
    pub(super) fn read(&mut self, scene: &Scene) -> Result<Vec<u8>, String> {
        let (width, height) = (scene.width, scene.height);
        if self
            .offscreen
            .as_ref()
            .is_none_or(|o| o.width != width || o.height != height)
        {
            self.offscreen = None;
            self.offscreen = Some(self.offscreen_target(width, height)?);
        }
        self.prepare(scene, width, height, false)?;
        let o = self.offscreen.as_ref().ok_or("no offscreen target")?;
        let view = o.view.clone();
        let mut encoder = self.record(&view, FORMAT, scene.background);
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
            o.texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        let result = self.map(&o.buffer).and_then(|()| {
            let data = o
                .buffer
                .slice(..)
                .get_mapped_range()
                .map_err(|e| format!("cannot read the image: {e}"))?;
            Ok(straight(
                &data,
                o.row as usize,
                width as usize,
                height as usize,
            ))
        });
        o.buffer.unmap();
        result
    }

    fn map(&self, buffer: &wgpu::Buffer) -> Result<(), String> {
        let mapped = Arc::new(Mutex::new(None));
        let done = mapped.clone();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            if let Ok(mut d) = done.lock() {
                *d = Some(r);
            }
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("drawing did not finish: {e}"))?;
        match mapped.lock().ok().and_then(|mut m| m.take()) {
            Some(Ok(())) => Ok(()),
            Some(Err(e)) => Err(format!("cannot read the image: {e}")),
            None => Err("cannot read the image".into()),
        }
    }

    pub(super) fn offscreen_target(&self, width: u32, height: u32) -> Result<Offscreen, String> {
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
            format: FORMAT,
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
}

/// Tightly packed straight-alpha pixels from padded premultiplied rows.
fn straight(data: &[u8], row: usize, width: usize, height: usize) -> Vec<u8> {
    let mut pixels = Vec::with_capacity(width * height * 4);
    for line in data.chunks_exact(row).take(height) {
        pixels.extend_from_slice(&line[..width * 4]);
    }
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a != 0 && a != 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    pixels
}

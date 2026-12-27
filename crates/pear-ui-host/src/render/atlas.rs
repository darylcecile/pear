//! A growable texture with shelf packing. Glyph data is never kept on the CPU.

pub(super) struct Atlas {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    format: wgpu::TextureFormat,
    size: u32,
    max: u32,
    shelves: Vec<Shelf>,
    next_y: u32,
}

struct Shelf {
    y: u32,
    height: u32,
    x: u32,
}

impl Atlas {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, size: u32, max: u32) -> Self {
        let size = size.min(max);
        let texture = create(device, format, size);
        Self {
            view: texture.create_view(&Default::default()),
            texture,
            format,
            size,
            max,
            shelves: Vec::new(),
            next_y: 0,
        }
    }

    pub fn max(&self) -> u32 {
        self.max
    }

    pub fn bytes(&self) -> u64 {
        let pixel = self.format.block_copy_size(None).unwrap_or(4) as u64;
        self.size as u64 * self.size as u64 * pixel
    }

    pub fn clear(&mut self) {
        self.shelves.clear();
        self.next_y = 0;
    }

    /// The top left corner of a free `w` by `h` area, growing the texture if needed.
    /// `grown` is set when the texture (and so the bind group) changed.
    pub fn allocate(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        w: u32,
        h: u32,
        grown: &mut bool,
    ) -> Option<(u32, u32)> {
        if w == 0 || h == 0 || w > self.max || h > self.max {
            return None;
        }
        loop {
            if let Some(found) = self.place(w, h) {
                return Some(found);
            }
            if self.size >= self.max {
                return None;
            }
            self.grow(device, queue);
            *grown = true;
        }
    }

    fn place(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        // Rounding shelf heights up lets glyphs of similar size share a shelf.
        let height = h.next_multiple_of(4);
        let size = self.size;
        let best = self
            .shelves
            .iter_mut()
            .filter(|s| s.height >= h && s.height <= height * 2 && s.x + w <= size)
            .min_by_key(|s| s.height);
        if let Some(shelf) = best {
            let at = (shelf.x, shelf.y);
            shelf.x += w;
            return Some(at);
        }
        if w > size || self.next_y + height > size {
            return None;
        }
        let y = self.next_y;
        self.next_y += height;
        self.shelves.push(Shelf { y, height, x: w });
        Some((0, y))
    }

    fn grow(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let size = (self.size * 2).min(self.max);
        let texture = create(device, self.format, size);
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_texture(
            self.texture.as_image_copy(),
            texture.as_image_copy(),
            wgpu::Extent3d {
                width: self.size,
                height: self.size,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        self.view = texture.create_view(&Default::default());
        self.texture = texture;
        self.size = size;
    }

    pub fn upload(&self, queue: &wgpu::Queue, x: u32, y: u32, w: u32, h: u32, data: &[u8]) {
        let pixel = self.format.block_copy_size(None).unwrap_or(4);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * pixel),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
    }
}

fn create(device: &wgpu::Device, format: wgpu::TextureFormat, size: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("pear glyph atlas"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

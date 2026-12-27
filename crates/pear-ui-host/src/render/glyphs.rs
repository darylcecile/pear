//! Rasterizes glyphs with swash into two atlases: coverage masks and premultiplied color.
use super::atlas::Atlas;
use crate::scene::GlyphRun;
use std::collections::HashMap;
use std::sync::Arc;
use swash::FontRef;
use swash::scale::image::{Content, Image};
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Format, Vector};

/// Horizontal sub-pixel positions per pixel. Baselines snap to whole pixels.
pub(super) const SUBPIXEL: f32 = 4.0;
/// Larger text is rasterized at this size and scaled up, so one glyph never needs a huge image.
const MAX_PPEM: f32 = 256.0;
const MAX_CELL: u32 = 512;
const MAX_ENTRIES: usize = 1 << 16;
const MAX_FONTS: usize = 1 << 12;
const SOURCES: [Source; 3] = [
    Source::ColorOutline(0),
    Source::ColorBitmap(StrikeWith::BestFit),
    Source::Outline,
];

#[derive(Hash, PartialEq, Eq)]
struct FontKey {
    blob: u64,
    index: u32,
    size: u32,
    coords: Arc<[i16]>,
}

#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct GlyphKey {
    font: u32,
    glyph: u32,
    bin: u8,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Glyph {
    pub color: bool,
    /// Atlas texels x0 y0 x1 y1.
    pub texels: [f32; 4],
    /// From the snapped origin to the top left corner, in pixels.
    pub offset: [f32; 2],
    pub size: [f32; 2],
}

/// Both atlases are at their limit: the caller clears and starts the frame again.
pub(super) struct Full;

pub(super) struct Glyphs {
    context: ScaleContext,
    image: Image,
    padded: Vec<u8>,
    fonts: HashMap<FontKey, u32>,
    entries: HashMap<GlyphKey, Option<Glyph>>,
    pub mask: Atlas,
    pub color: Atlas,
    /// Set when an atlas texture was replaced.
    pub grown: bool,
}

impl Glyphs {
    pub fn new(device: &wgpu::Device, max_texture: u32) -> Self {
        Self {
            context: ScaleContext::new(),
            image: Image::new(),
            padded: Vec::new(),
            fonts: HashMap::new(),
            entries: HashMap::new(),
            mask: Atlas::new(
                device,
                wgpu::TextureFormat::R8Unorm,
                512,
                max_texture.min(4096),
            ),
            color: Atlas::new(
                device,
                wgpu::TextureFormat::Rgba8Unorm,
                256,
                max_texture.min(2048),
            ),
            grown: true,
        }
    }

    pub fn clear(&mut self) {
        self.fonts.clear();
        self.entries.clear();
        self.mask.clear();
        self.color.clear();
    }

    pub fn bytes(&self) -> u64 {
        self.mask.bytes() + self.color.bytes()
    }

    /// A small number for the font, size and variation of a run.
    pub fn font(&mut self, run: &GlyphRun) -> Result<u32, Full> {
        let key = FontKey {
            blob: run.font.data.id(),
            index: run.font.index,
            size: run.size.to_bits(),
            coords: run.coords.clone(),
        };
        let next = self.fonts.len();
        if next >= MAX_FONTS && !self.fonts.contains_key(&key) {
            return Err(Full);
        }
        Ok(*self.fonts.entry(key).or_insert(next as u32))
    }

    pub fn get(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        font: u32,
        run: &GlyphRun,
        glyph: u32,
        bin: u8,
    ) -> Result<Option<Glyph>, Full> {
        let key = GlyphKey { font, glyph, bin };
        if let Some(entry) = self.entries.get(&key) {
            return Ok(*entry);
        }
        if self.entries.len() >= MAX_ENTRIES {
            return Err(Full);
        }
        let entry = self.rasterize(device, queue, run, glyph, bin)?;
        self.entries.insert(key, entry);
        Ok(entry)
    }

    fn rasterize(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        run: &GlyphRun,
        glyph: u32,
        bin: u8,
    ) -> Result<Option<Glyph>, Full> {
        let (Ok(id), Some(font)) = (
            u16::try_from(glyph),
            FontRef::from_index(run.font.data.data(), run.font.index as usize),
        ) else {
            return Ok(None);
        };
        let cell = MAX_CELL.min(self.mask.max().min(self.color.max()) / 2) - 2;
        let mut ppem = run.size.min(MAX_PPEM);
        let mut fits = false;
        for _ in 0..3 {
            let mut scaler = self
                .context
                .builder_with_id(font, [run.font.data.id(), run.font.index.into()])
                .size(ppem)
                .hint(false)
                .normalized_coords(run.coords.iter())
                .build();
            self.image.clear();
            let rendered = Render::new(&SOURCES)
                .format(Format::Alpha)
                .offset(Vector::new(f32::from(bin) / SUBPIXEL, 0.0))
                .render_into(&mut scaler, id, &mut self.image);
            let p = self.image.placement;
            if !rendered || p.width == 0 || p.height == 0 {
                return Ok(None);
            }
            let largest = p.width.max(p.height);
            if largest <= cell {
                fits = true;
                break;
            }
            ppem *= cell as f32 / largest as f32 * 0.95;
        }
        if !fits {
            return Ok(None);
        }
        let p = self.image.placement;
        let (w, h) = (p.width as usize, p.height as usize);
        let color = self.image.content == Content::Color;
        let pixel = if color { 4 } else { 1 };
        if self.image.data.len() < w * h * pixel {
            return Ok(None);
        }
        // A one-pixel empty border keeps filtering from reading a neighbour.
        let (pw, ph) = (w + 2, h + 2);
        self.padded.clear();
        self.padded.resize(pw * ph * pixel, 0);
        for row in 0..h {
            let from = &self.image.data[row * w * pixel..(row + 1) * w * pixel];
            let at = ((row + 1) * pw + 1) * pixel;
            self.padded[at..at + w * pixel].copy_from_slice(from);
        }
        if color && matches!(self.image.source, Source::ColorBitmap(_)) {
            for px in self.padded.chunks_exact_mut(4) {
                let a = u16::from(px[3]);
                for c in &mut px[..3] {
                    *c = ((u16::from(*c) * a + 127) / 255) as u8;
                }
            }
        }
        let atlas = if color {
            &mut self.color
        } else {
            &mut self.mask
        };
        let Some((x, y)) = atlas.allocate(device, queue, pw as u32, ph as u32, &mut self.grown)
        else {
            return Err(Full);
        };
        atlas.upload(queue, x, y, pw as u32, ph as u32, &self.padded);
        let scale = run.size / ppem;
        let (x, y) = (x as f32 + 1.0, y as f32 + 1.0);
        Ok(Some(Glyph {
            color,
            texels: [x, y, x + w as f32, y + h as f32],
            offset: [p.left as f32 * scale, -p.top as f32 * scale],
            size: [w as f32 * scale, h as f32 * scale],
        }))
    }
}

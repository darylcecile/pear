//! What the tree asks the renderer to draw. Coordinates are physical pixels, back to front.
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Straight-alpha sRGB, each channel from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rgba(pub [f32; 4]);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub width: u32,
    pub height: u32,
    pub background: Rgba,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Pixels outside this rectangle are not drawn.
    pub clip: Rect,
    pub shape: Shape,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Image {
        rect: Rect,
        rgba: Arc<[u8]>,
    },
    Gpu {
        rect: Rect,
        opacity: f32,
        draw: Arc<GpuDraw>,
    },
    Quad {
        rect: Rect,
        radius: f32,
        fill: Rgba,
        border: f32,
        border_color: Rgba,
    },
    Shadow {
        rect: Rect,
        radius: f32,
        blur: f32,
        color: Rgba,
    },
    Line {
        from: [f32; 2],
        to: [f32; 2],
        width: f32,
        color: Rgba,
    },
    Glyphs(GlyphRun),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuDraw {
    pub source: Arc<str>,
    pub native: bool,
    pub animated: bool,
    pub params: [f32; 4],
    pub vertices: Vec<[f32; 4]>,
    pub texture: Option<([u32; 2], Arc<[u8]>)>,
}

impl Scene {
    pub fn animated(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(&item.shape, Shape::Gpu { draw, .. } if draw.animated))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GlyphRun {
    pub font: parley::FontData,
    pub size: f32,
    pub coords: Arc<[i16]>,
    pub color: Rgba,
    /// Glyph id and baseline origin.
    pub glyphs: Arc<[(u32, [f32; 2])]>,
}

//! Turns a `Scene` into instances in drawing order, culled to the clip and the target.
use super::glyphs::{Full, Glyphs, SUBPIXEL};
use crate::scene::{Rect, Rgba, Scene, Shape};

const QUAD: u32 = 0;
const SHADOW: u32 = 1;
const LINE: u32 = 2;
const MASK: u32 = 3;
const COLOR: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Instance {
    bounds: [f32; 4],
    shape: [f32; 4],
    clip: [f32; 4],
    params: [f32; 2],
    kind: u32,
    color: u32,
    border_color: u32,
}

impl Instance {
    pub(super) fn canvas(&self) -> Option<usize> {
        (self.kind == 5).then_some(self.color as usize)
    }
    pub const SIZE: u64 = size_of::<Instance>() as u64;
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: Self::SIZE,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x2,
            4 => Uint32, 5 => Unorm8x4, 6 => Unorm8x4,
        ],
    };
}

/// Fills `out` (cleared first). When the glyph atlases are full, they are cleared and the
/// frame starts again once; glyphs that still do not fit are left out.
pub(super) fn build(
    scene: &Scene,
    size: [f32; 2],
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    glyphs: &mut Glyphs,
    out: &mut Vec<Instance>,
) {
    for last in [false, true] {
        out.clear();
        if push_all(scene, size, device, queue, glyphs, out, last).is_ok() {
            return;
        }
        glyphs.clear();
    }
}

#[allow(clippy::too_many_arguments)]
fn push_all(
    scene: &Scene,
    size: [f32; 2],
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    glyphs: &mut Glyphs,
    out: &mut Vec<Instance>,
    last: bool,
) -> Result<(), Full> {
    for (index, item) in scene.items.iter().enumerate() {
        let Some(clip) = intersect(edges(item.clip), [0.0, 0.0, size[0], size[1]]) else {
            continue;
        };
        let mut push = |bounds: [f32; 4], shape, params, kind, color, border_color| {
            if let Some(bounds) = intersect(bounds, clip) {
                out.push(Instance {
                    bounds: pixels(bounds),
                    shape,
                    clip,
                    params,
                    kind,
                    color,
                    border_color,
                });
            }
        };
        match &item.shape {
            Shape::Image { rect, .. } | Shape::Gpu { rect, .. } => {
                let r = edges(*rect);
                push(r, r, [0.; 2], 5, index as u32, 0);
            }
            Shape::Quad {
                rect,
                radius,
                fill,
                border,
                border_color,
            } => {
                let r = edges(*rect);
                let (fill, border_color) = (pack(*fill), pack(*border_color));
                let half = (r[2] - r[0]).min(r[3] - r[1]) * 0.5;
                let border = finite(*border).clamp(0.0, half.max(0.0));
                if half <= 0.0 || fill >> 24 == 0 && (border == 0.0 || border_color >> 24 == 0) {
                    continue;
                }
                let radius = finite(*radius).clamp(0.0, half);
                push(r, r, [radius, border], QUAD, fill, border_color);
            }
            Shape::Shadow {
                rect,
                radius,
                blur,
                color,
            } => {
                let r = edges(*rect);
                let half = (r[2] - r[0]).min(r[3] - r[1]) * 0.5;
                let color = pack(*color);
                if half <= 0.0 || color >> 24 == 0 {
                    continue;
                }
                let sigma = (finite(*blur) * 0.5).clamp(0.0, 1000.0);
                let reach = sigma * 3.0;
                let bounds = [r[0] - reach, r[1] - reach, r[2] + reach, r[3] + reach];
                let radius = finite(*radius).clamp(0.0, half);
                push(bounds, r, [radius, sigma], SHADOW, color, 0);
            }
            Shape::Line {
                from,
                to,
                width,
                color,
            } => {
                let color = pack(*color);
                let width = finite(*width).min(1e5);
                let points = [from[0], from[1], to[0], to[1]];
                if width <= 0.0 || color >> 24 == 0 || points.iter().any(|v| !v.is_finite()) {
                    continue;
                }
                if (to[0] - from[0]).hypot(to[1] - from[1]) < 1e-3 {
                    continue;
                }
                let pad = width.max(1.0) * 0.5 + 1.0;
                let reach = [
                    from[0].min(to[0]) - pad,
                    from[1].min(to[1]) - pad,
                    from[0].max(to[0]) + pad,
                    from[1].max(to[1]) + pad,
                ];
                if intersect(reach, clip).is_some() {
                    out.push(Instance {
                        bounds: points,
                        shape: [0.0; 4],
                        clip,
                        params: [width, 0.0],
                        kind: LINE,
                        color,
                        border_color: 0,
                    });
                }
            }
            Shape::Glyphs(run) => {
                let color = pack(run.color);
                if color >> 24 == 0 || !(run.size > 0.0 && run.size < 1e5) {
                    continue;
                }
                let font = match glyphs.font(run) {
                    Ok(font) => font,
                    Err(full) if !last => return Err(full),
                    Err(_) => continue,
                };
                for &(id, [x, y]) in run.glyphs.iter() {
                    if !(x.is_finite() && y.is_finite()) || x.abs() > 1e7 || y.abs() > 1e7 {
                        continue;
                    }
                    let steps = (x * SUBPIXEL).round();
                    let origin_x = (steps / SUBPIXEL).floor();
                    let bin = (steps - origin_x * SUBPIXEL) as u8;
                    let origin_y = y.round();
                    // Cheap rejection before rasterizing: a glyph is within a few ems of its origin.
                    let reach = run.size * 4.0;
                    if intersect(
                        [
                            origin_x - reach,
                            origin_y - reach,
                            origin_x + reach,
                            origin_y + reach,
                        ],
                        clip,
                    )
                    .is_none()
                    {
                        continue;
                    }
                    let glyph = match glyphs.get(device, queue, font, run, id, bin) {
                        Ok(Some(glyph)) => glyph,
                        Ok(None) => continue,
                        Err(full) if !last => return Err(full),
                        Err(_) => continue,
                    };
                    let x0 = origin_x + glyph.offset[0];
                    let y0 = origin_y + glyph.offset[1];
                    let bounds = [x0, y0, x0 + glyph.size[0], y0 + glyph.size[1]];
                    let Some(drawn) = intersect(bounds, clip) else {
                        continue;
                    };
                    // Texels follow the drawn rectangle, which may be cut by the clip.
                    let t = glyph.texels;
                    let sx = (t[2] - t[0]) / glyph.size[0];
                    let sy = (t[3] - t[1]) / glyph.size[1];
                    let drawn = pixels(drawn);
                    let texels = [
                        t[0] + (drawn[0] - x0) * sx,
                        t[1] + (drawn[1] - y0) * sy,
                        t[0] + (drawn[2] - x0) * sx,
                        t[1] + (drawn[3] - y0) * sy,
                    ];
                    out.push(Instance {
                        bounds: drawn,
                        shape: texels,
                        clip,
                        params: [0.0; 2],
                        kind: if glyph.color { COLOR } else { MASK },
                        color,
                        border_color: 0,
                    });
                }
            }
        }
    }
    Ok(())
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn edges(r: Rect) -> [f32; 4] {
    let e = [r.x, r.y, r.x + r.w, r.y + r.h];
    if e.iter().all(|v| v.is_finite()) && r.w >= 0.0 && r.h >= 0.0 {
        e
    } else {
        [0.0; 4]
    }
}

fn intersect(a: [f32; 4], b: [f32; 4]) -> Option<[f32; 4]> {
    let r = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    (r[0] < r[2] && r[1] < r[3]).then_some(r)
}

/// Rounds outwards to whole pixels, so every touched pixel runs the shader.
fn pixels(r: [f32; 4]) -> [f32; 4] {
    [r[0].floor(), r[1].floor(), r[2].ceil(), r[3].ceil()]
}

fn pack(c: Rgba) -> u32 {
    let b =
        c.0.map(|v| (finite(v).clamp(0.0, 1.0) * 255.0).round() as u8);
    u32::from_le_bytes(b)
}

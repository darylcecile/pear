use super::{CPaint, MAX_TEXT, Result, Vector, color, slice};
use std::sync::Arc;
use tiny_skia::{BlendMode, ColorU8, Pixmap, Transform};

#[derive(Default)]
pub(super) struct Commands {
    transform: Transform,
    saved: Vec<Transform>,
}

impl Commands {
    pub(super) unsafe fn convert(
        &mut self,
        item: CPaint,
        remaining: &mut std::slice::Iter<'_, CPaint>,
    ) -> Result<Vector> {
        let CPaint {
            kind,
            x,
            y,
            w,
            h,
            radius: u,
            stroke: v,
            text,
            ..
        } = item;
        if [x, y, w, h, u, v]
            .iter()
            .any(|n| !(-1_000_000.0..=1_000_000.).contains(n))
        {
            return Err("invalid Canvas vector dimensions".into());
        }
        let ink = |raw| color(raw)?.ok_or("Canvas needs a color".to_string());
        Ok(match kind {
            4 => Vector::Begin,
            5 => Vector::Move(x, y),
            6 => Vector::Line(x, y),
            7 => Vector::Quad(x, y, w, h),
            8 => Vector::Cubic(x, y, w, h, u, v),
            9 => Vector::Close,
            10 if v >= 0. => Vector::Draw(ink(item.color)?, v),
            11 if x == 0. => {
                self.saved.push(self.transform);
                Vector::Save
            }
            11 if x == 1. => {
                self.transform = self.saved.pop().ok_or("Canvas restore without save")?;
                Vector::Restore
            }
            12 | 13 => {
                let change = if kind == 12 {
                    Transform::from_rotate(x)
                } else {
                    Transform::from_row(x, y, w, h, u, v)
                };
                self.transform = self.transform.pre_concat(change);
                if !self.transform.is_valid() || self.transform.invert().is_none() {
                    return Err("invalid Canvas transform".into());
                }
                Vector::Transform(self.transform)
            }
            14 => Vector::Clip,
            15 | 16 => {
                let end = remaining
                    .next()
                    .filter(|p| p.kind == 19 && p.text.length == 0)
                    .ok_or("Canvas gradient needs an end color")?;
                let colors = [ink(item.color)?, ink(end.color)?];
                if kind == 15 && (x != w || y != h) {
                    Vector::Linear([x, y], [w, h], colors)
                } else if kind == 16 && w > 0. {
                    Vector::Radial([x, y], w, colors)
                } else {
                    return Err("invalid Canvas gradient dimensions".into());
                }
            }
            17 if w > 0. && h > 0. && u >= 1. && v >= 1. && u.fract() == 0. && v.fract() == 0. => {
                // SAFETY: caller supplies this readable, length-bounded image.
                let rgba = unsafe { slice(text.data, text.length, MAX_TEXT)? };
                if u as u64 * v as u64 * 4 != rgba.len() as u64 {
                    return Err("Canvas image needs four bytes per pixel".into());
                }
                let mut pixels =
                    Pixmap::new(u as u32, v as u32).ok_or("invalid Canvas image size")?;
                for (pixel, &[r, g, b, a]) in
                    pixels.pixels_mut().iter_mut().zip(rgba.as_chunks::<4>().0)
                {
                    *pixel = ColorU8::from_rgba(r, g, b, a).premultiply();
                }
                Vector::Image {
                    rect: super::Rect { x, y, w, h },
                    pixels: Arc::new(pixels),
                }
            }
            18 => Vector::Blend(match x {
                0. => BlendMode::SourceOver,
                1. => BlendMode::Multiply,
                2. => BlendMode::Screen,
                3. => BlendMode::Overlay,
                4. => BlendMode::Plus,
                5. => BlendMode::DestinationOut,
                _ => return Err("invalid Canvas blend mode".into()),
            }),
            _ => return Err("invalid Canvas vector command".into()),
        })
    }
}

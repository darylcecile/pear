//! A vector canvas blends in a transparent layer, not against other widgets.
use super::{Brush, GlyphRun, Node, Paint, Rect, Shape, Theme};
use crate::model::{Color, Vector};
use std::rc::Rc;
use std::sync::Arc;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, GradientStop, LinearGradient, Mask, Path, PathBuilder,
    Pixmap, PixmapPaint, Point, RadialGradient, Shader, SpreadMode, Stroke, Transform,
};

#[derive(Clone, Default)]
struct State {
    transform: Transform,
    clip: Option<Rc<Mask>>,
    blend: BlendMode,
}

struct Layer {
    pixels: Pixmap,
    theme: Theme,
    base: Transform,
    state: State,
    saved: Vec<State>,
    path: PathBuilder,
    dirty: bool,
}

pub(super) fn draw(brush: &mut Brush, node: &mut Node) {
    let rect = brush.clip;
    if rect.w <= 0. || rect.h <= 0. {
        return;
    }
    let base = Transform::from_translate(-rect.x, -rect.y)
        .pre_scale(brush.scale, brush.scale)
        .pre_translate(node.rect.x, node.rect.y);
    let mut layer = Layer {
        pixels: Pixmap::new(rect.w as u32, rect.h as u32).unwrap(),
        theme: brush.theme,
        base,
        state: State::default(),
        saved: Vec::new(),
        path: PathBuilder::new(),
        dirty: false,
    };
    let mut texts = node.extra.iter_mut();
    let mut fonts = ScaleContext::new();
    for paint in node.spec.paint.iter() {
        match paint {
            Paint::Gpu(draw) => {
                if !layer.flush(brush) {
                    return;
                }
                brush.push(Shape::Gpu {
                    rect: brush.snap(node.rect),
                    opacity: brush.opacity,
                    draw: draw.clone(),
                });
            }
            Paint::Text { at, color, .. } => {
                if let Some(block) = texts.next() {
                    let origin = at.map(|v| v * brush.scale);
                    for run in block.runs(origin, brush.theme.color(*color)) {
                        layer.glyphs(&mut fonts, run, brush.scale);
                    }
                }
            }
            Paint::Rect {
                rect,
                radius,
                stroke,
                color,
            } => {
                let path = rounded(*rect, *radius);
                layer.solid(path, *color, *stroke);
            }
            Paint::Circle {
                center: [x, y],
                radius,
                stroke,
                color,
            } => {
                layer.solid(PathBuilder::from_circle(*x, *y, *radius), *color, *stroke);
            }
            Paint::Line {
                from,
                to,
                width,
                color,
            } => {
                let mut path = PathBuilder::new();
                path.move_to(from[0], from[1]);
                path.line_to(to[0], to[1]);
                layer.solid(path.finish(), *color, *width);
            }
            Paint::Vector(command) => layer.command(command),
        }
    }
    layer.flush(brush);
}

impl Layer {
    fn transform(&self) -> Transform {
        self.base.pre_concat(self.state.transform)
    }

    fn command(&mut self, command: &Vector) {
        match *command {
            Vector::Begin => self.path.clear(),
            Vector::Move(x, y) => self.path.move_to(x, y),
            Vector::Line(x, y) => self.path.line_to(x, y),
            Vector::Quad(cx, cy, x, y) => self.path.quad_to(cx, cy, x, y),
            Vector::Cubic(a, b, c, d, x, y) => self.path.cubic_to(a, b, c, d, x, y),
            Vector::Close => self.path.close(),
            Vector::Draw(color, width) => self.solid(self.path.clone().finish(), color, width),
            Vector::Save => self.saved.push(self.state.clone()),
            Vector::Restore => self.state = self.saved.pop().expect("validated Canvas save"),
            Vector::Transform(t) => self.state.transform = t,
            Vector::Blend(mode) => self.state.blend = mode,
            Vector::Clip => {
                let transform = self.transform();
                let path = self.path.clone().finish();
                if let (Some(path), Some(clip)) = (&path, &mut self.state.clip) {
                    Rc::make_mut(clip).intersect_path(path, FillRule::Winding, true, transform);
                    return;
                }
                let mut mask = Mask::new(self.pixels.width(), self.pixels.height()).unwrap();
                if let Some(path) = path {
                    mask.fill_path(&path, FillRule::Winding, true, transform);
                }
                self.state.clip = Some(Rc::new(mask));
            }
            Vector::Linear([x, y], [x2, y2], colors) => {
                let shader = LinearGradient::new(
                    Point::from_xy(x, y),
                    Point::from_xy(x2, y2),
                    self.stops(colors),
                    SpreadMode::Pad,
                    Transform::identity(),
                );
                self.paint(self.path.clone().finish(), shader, 0.);
            }
            Vector::Radial([x, y], radius, colors) => {
                let center = Point::from_xy(x, y);
                let shader = RadialGradient::new(
                    center,
                    center,
                    radius,
                    self.stops(colors),
                    SpreadMode::Pad,
                    Transform::identity(),
                );
                self.paint(self.path.clone().finish(), shader, 0.);
            }
            Vector::Image { rect, ref pixels } => self.image(rect, pixels),
        }
    }

    fn color(&self, color: Color) -> tiny_skia::Color {
        let [r, g, b, a] = self.theme.color(color).0;
        tiny_skia::Color::from_rgba(r, g, b, a).unwrap()
    }

    fn stops(&self, [start, end]: [Color; 2]) -> Vec<GradientStop> {
        vec![
            GradientStop::new(0., self.color(start)),
            GradientStop::new(1., self.color(end)),
        ]
    }

    fn solid(&mut self, path: Option<Path>, color: Color, width: f32) {
        self.paint(path, Some(Shader::SolidColor(self.color(color))), width);
    }

    fn paint(&mut self, path: Option<Path>, shader: Option<Shader>, width: f32) {
        let (Some(path), Some(shader)) = (path, shader) else {
            return;
        };
        self.dirty = true;
        let ink = tiny_skia::Paint {
            shader,
            blend_mode: self.state.blend,
            ..Default::default()
        };
        let clip = self.state.clip.as_deref();
        if width > 0. {
            let pen = Stroke {
                width,
                ..Default::default()
            };
            self.pixels
                .stroke_path(&path, &ink, &pen, self.transform(), clip);
        } else {
            self.pixels
                .fill_path(&path, &ink, FillRule::Winding, self.transform(), clip);
        }
    }

    fn image(&mut self, rect: Rect, image: &Pixmap) {
        self.dirty = true;
        let transform = self.transform().pre_translate(rect.x, rect.y).pre_scale(
            rect.w / image.width() as f32,
            rect.h / image.height() as f32,
        );
        let ink = PixmapPaint {
            blend_mode: self.state.blend,
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        self.pixels.draw_pixmap(
            0,
            0,
            image.as_ref(),
            &ink,
            transform,
            self.state.clip.as_deref(),
        );
    }

    fn glyphs(&mut self, fonts: &mut ScaleContext, run: GlyphRun, scale: f32) {
        let Some(font) = swash::FontRef::from_index(run.font.data.data(), run.font.index as usize)
        else {
            return;
        };
        let size = run.size.min(256.);
        let mut scaler = fonts
            .builder_with_id(font, [run.font.data.id(), run.font.index.into()])
            .size(size)
            .normalized_coords(run.coords.iter())
            .build();
        let render = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ]);
        let [r, g, b, a] = run.color.0;
        for &(id, [x, y]) in run.glyphs.iter() {
            let Some(image) = render.render(&mut scaler, id as u16) else {
                continue;
            };
            let p = image.placement;
            let Some(mut pixels) = Pixmap::new(p.width, p.height) else {
                continue;
            };
            if image.content == swash::scale::image::Content::Mask {
                for (pixel, alpha) in pixels.pixels_mut().iter_mut().zip(image.data) {
                    *pixel = tiny_skia::Color::from_rgba(r, g, b, a * f32::from(alpha) / 255.)
                        .unwrap()
                        .premultiply()
                        .to_color_u8();
                }
            } else if matches!(image.source, Source::ColorBitmap(_)) {
                for (pixel, &[r, g, b, a]) in pixels
                    .pixels_mut()
                    .iter_mut()
                    .zip(image.data.as_chunks::<4>().0)
                {
                    *pixel = tiny_skia::ColorU8::from_rgba(r, g, b, a).premultiply();
                }
            } else {
                pixels.data_mut().copy_from_slice(&image.data);
            }
            let factor = run.size / size / scale;
            self.image(
                Rect {
                    x: x / scale + p.left as f32 * factor,
                    y: y / scale - p.top as f32 * factor,
                    w: p.width as f32 * factor,
                    h: p.height as f32 * factor,
                },
                &pixels,
            );
        }
    }

    fn flush(&mut self, brush: &mut Brush) -> bool {
        if !std::mem::take(&mut self.dirty) {
            return true;
        }
        let count = self.pixels.pixels().len();
        if count > brush.vector_pixels_left {
            // Let the renderer report its texture budget error without allocating more layers.
            brush.push(Shape::Image {
                rect: brush.clip,
                rgba: Arc::default(),
            });
            return false;
        }
        brush.vector_pixels_left -= count;
        let mut rgba = Arc::<[u8]>::from(self.pixels.data());
        let bytes = Arc::get_mut(&mut rgba).unwrap();
        for (out, pixel) in bytes
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(self.pixels.pixels())
        {
            let c = pixel.demultiply();
            let alpha = (f32::from(c.alpha()) * brush.opacity).round() as u8;
            *out = [c.red(), c.green(), c.blue(), alpha];
        }
        brush.push(Shape::Image {
            rect: brush.clip,
            rgba,
        });
        self.pixels.fill(tiny_skia::Color::TRANSPARENT);
        true
    }
}

fn rounded(rect: Rect, radius: f32) -> Option<Path> {
    let Rect { x, y, w, h } = rect;
    let r = radius.min(w.min(h) * 0.5);
    if r == 0. {
        return Some(PathBuilder::from_rect(tiny_skia::Rect::from_xywh(
            x, y, w, h,
        )?));
    }
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(x + w - r, y);
    p.quad_to(x + w, y, x + w, y + r);
    p.line_to(x + w, y + h - r);
    p.quad_to(x + w, y + h, x + w - r, y + h);
    p.line_to(x + r, y + h);
    p.quad_to(x, y + h, x, y + h - r);
    p.line_to(x, y + r);
    p.quad_to(x, y, x + r, y);
    p.close();
    p.finish()
}

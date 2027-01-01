//! Pixel checks through the offscreen path.
use std::sync::Arc;

use super::surface::{Acquired, State};
use super::{Renderer, clear_color};
use crate::scene::{GlyphRun, Item, Rect, Rgba, Scene, Shape};
use wgpu::CurrentSurfaceTexture as Texture;

const CLEAR: Rgba = Rgba([0.0; 4]);
const WHITE: Rgba = Rgba([1.0; 4]);
const RED: Rgba = Rgba([1.0, 0.0, 0.0, 1.0]);
const BLUE: Rgba = Rgba([0.0, 0.0, 1.0, 1.0]);
const BLACK: Rgba = Rgba([0.0, 0.0, 0.0, 1.0]);

#[test]
fn shader_clock_only_advances_for_animated_draws() {
    with_renderer(|r| {
        let canvas = |animated| Shape::Gpu {
            rect: rect(0., 0., 8., 8.),
            opacity: 0.5,
            draw: Arc::new(crate::scene::GpuDraw {
                source:
                    "fn shade(uv: vec2f) -> vec4f { return vec4f(min(frame.time, 1.0), 0, 0, 1); }"
                        .into(),
                animated,
                ..Default::default()
            }),
        };
        let still = scene(8, 8, vec![canvas(false)]);
        let moving = scene(8, 8, vec![canvas(true)]);
        assert!(!still.animated());
        let gray = pixel(&r.read(&still).unwrap(), 8, 4, 4);
        assert_eq!(gray[0], gray[1]);
        assert!((126..=129).contains(&gray[0]));
        r.read(&moving).unwrap();
        r.gpu.as_mut().unwrap().canvases.start -= std::time::Duration::from_secs(2);
        let red = pixel(&r.read(&moving).unwrap(), 8, 4, 4);
        assert_eq!(red, [255, gray[1], gray[2], 255]);
    });
}

#[test]
fn canvas_respects_draw_order_clipping_texture_uniform_and_recovery() {
    use crate::scene::GpuDraw;
    with_renderer(|r| {
        let bounds = rect(0., 0., 16., 16.);
        let draw = GpuDraw {
            source: "fn shade(uv: vec2f) -> vec4f { return textureSample(image, image_sampler, uv) * frame.params; }".into(),
            params: [1.,0.,0.,1.],
            animated:true,
            texture:Some(([1,1],Arc::from([255,255,0,255]))),
            vertices:vec![[0.,0.,0.,0.],[1.,0.,1.,0.],[0.,1.,0.,1.]],
            ..Default::default()
        };
        let mut frame = scene(
            16,
            16,
            vec![
                quad(bounds, 0., BLUE, 0., CLEAR),
                Shape::Gpu {
                    rect: bounds,
                    opacity: 1.,
                    draw: Arc::new(draw),
                },
                Shape::Image {
                    rect: rect(4., 4., 1., 1.),
                    rgba: Arc::from([0, 255, 0, 255]),
                },
                quad(rect(6., 4., 2., 2.), 0., BLACK, 0., CLEAR),
            ],
        );
        frame.items[1].clip.x = 2.;
        assert!(frame.animated());
        for _ in 0..2 {
            let px = r.read(&frame).unwrap();
            assert_eq!(pixel(&px, 16, 0, 1), [0, 0, 255, 255]);
            assert_eq!(pixel(&px, 16, 3, 3), [255, 0, 0, 255]);
            assert_eq!(pixel(&px, 16, 4, 4), [0, 255, 0, 255]);
            assert_eq!(pixel(&px, 16, 6, 4), [0, 0, 0, 255]);
            assert_eq!(pixel(&px, 16, 13, 13), [0, 0, 255, 255]);
        }
        let mut bad = frame.clone();
        if let Shape::Gpu { draw, .. } = &mut bad.items[1].shape {
            Arc::make_mut(draw).source = "bad shader".into();
        }
        assert!(r.read(&bad).unwrap_err().contains("invalid canvas shader"));
        assert_eq!(pixel(&r.read(&frame).unwrap(), 16, 3, 3), [255, 0, 0, 255]);
    });
}

/// Runs `test` with a renderer, or reports why this computer cannot draw.
fn with_renderer(test: impl FnOnce(&mut Renderer)) {
    match Renderer::new(None) {
        Ok(mut renderer) => test(&mut renderer),
        Err(e) => eprintln!("skipped: {e}"),
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

/// A white scene with shapes that only the target clips.
fn scene(width: u32, height: u32, shapes: Vec<Shape>) -> Scene {
    let clip = rect(0.0, 0.0, width as f32, height as f32);
    let items = shapes.into_iter().map(|shape| Item { clip, shape });
    Scene {
        width,
        height,
        background: WHITE,
        items: items.collect(),
    }
}

fn quad(rect: Rect, radius: f32, fill: Rgba, border: f32, border_color: Rgba) -> Shape {
    Shape::Quad {
        rect,
        radius,
        fill,
        border,
        border_color,
    }
}

fn shadow(rect: Rect, color: Rgba) -> Shape {
    Shape::Shadow {
        rect,
        radius: 4.0,
        blur: 8.0,
        color,
    }
}

fn line(from: [f32; 2], to: [f32; 2], width: f32, color: Rgba) -> Shape {
    Shape::Line {
        from,
        to,
        width,
        color,
    }
}

fn pixel(px: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    px[i..i + 4].try_into().unwrap()
}

/// The first glyph run of `text`, with the top left corner of its line at `at`.
fn text(text: &str, size: f32, at: [f32; 2]) -> GlyphRun {
    let mut fonts = parley::FontContext::new();
    let mut layouts = parley::LayoutContext::<()>::new();
    let mut builder = layouts.ranged_builder(&mut fonts, text, 1.0, true);
    builder.push_default(parley::StyleProperty::FontSize(size));
    let mut layout = builder.build(text);
    layout.break_all_lines(None);
    let glyphs = layout
        .lines()
        .flat_map(|line| line.items().collect::<Vec<_>>());
    let run = glyphs.into_iter().find_map(|item| match item {
        parley::PositionedLayoutItem::GlyphRun(run) => Some(run),
        parley::PositionedLayoutItem::InlineBox(_) => None,
    });
    let run = run.expect("the system has a font");
    let placed = run.positioned_glyphs();
    GlyphRun {
        font: run.run().font().clone(),
        size,
        coords: Arc::from([]),
        color: BLACK,
        glyphs: placed.map(|g| (g.id, [at[0] + g.x, at[1] + g.y])).collect(),
    }
}

/// The dark pixels in the columns `from..to` of a picture.
fn dark(px: &[u8], width: u32, from: u32, to: u32) -> usize {
    let rows = px.chunks_exact(width as usize * 4);
    let columns = rows.flat_map(|row| row[from as usize * 4..to as usize * 4].as_chunks::<4>().0);
    columns.filter(|p| p[0] < 64 && p[2] < 64).count()
}

#[test]
fn draws_rounded_bordered_and_clipped_quads() {
    with_renderer(|r| {
        let mut s = scene(
            64,
            32,
            vec![
                quad(rect(0.0, 0.0, 32.0, 32.0), 12.0, RED, 2.0, BLUE),
                quad(rect(32.0, 0.0, 32.0, 32.0), 0.0, RED, 0.0, RED),
            ],
        );
        s.items[1].clip.w = 48.0;
        let px = r.read(&s).unwrap();
        for (x, y, expected, name) in [
            (0, 0, [255; 4], "rounded corner"),
            (16, 0, [0, 0, 255, 255], "border"),
            (16, 16, [255, 0, 0, 255], "fill"),
            (40, 16, [255, 0, 0, 255], "inside the clip"),
            (56, 16, [255; 4], "outside the clip"),
        ] {
            assert_eq!(pixel(&px, 64, x, y), expected, "{name}");
        }
        assert_eq!(r.read(&s).unwrap(), px, "the same scene again");
        // A different scene after a cached one must not reuse the old frame.
        s.items.truncate(1);
        assert_eq!(pixel(&r.read(&s).unwrap(), 64, 40, 16), [255; 4]);
        // The bytes have straight alpha.
        s.items.clear();
        s.background = Rgba([1.0, 0.5, 0.0, 0.5]);
        assert_eq!(pixel(&r.read(&s).unwrap(), 64, 0, 0), [255, 128, 0, 128]);
    });
}

#[test]
fn draws_shadows_and_lines() {
    with_renderer(|r| {
        let shapes = vec![
            shadow(rect(8.0, 8.0, 16.0, 16.0), BLACK),
            line([40.0, 16.0], [60.0, 16.0], 2.0, BLACK),
        ];
        let px = r.read(&scene(64, 32, shapes)).unwrap();
        let darkness = |x| 255 - pixel(&px, 64, x, 16)[0];
        assert!(darkness(16) > 200, "the middle of the shadow is dark");
        assert!(darkness(16) > darkness(26) && darkness(26) > darkness(30));
        assert!(darkness(34) <= 2, "it ends");
        assert_eq!(pixel(&px, 64, 50, 15), [0, 0, 0, 255], "line");
        assert_eq!(pixel(&px, 64, 50, 18), [255; 4], "beside the line");
    });
}

#[test]
fn leaves_out_shapes_that_cannot_show() {
    with_renderer(|r| {
        let nan = f32::NAN;
        let inside = rect(8.0, 8.0, 16.0, 16.0);
        let h = text("H", 24.0, [4.0, 4.0]);
        let run = |change: fn(&mut GlyphRun)| {
            let mut run = h.clone();
            change(&mut run);
            Shape::Glyphs(run)
        };
        let shapes = vec![
            quad(inside, 0.0, CLEAR, 2.0, CLEAR),
            quad(inside, 0.0, CLEAR, nan, RED),
            quad(rect(8.0, 8.0, nan, 16.0), 0.0, RED, 0.0, RED),
            quad(rect(24.0, 8.0, -16.0, 16.0), 0.0, RED, 0.0, RED),
            quad(rect(40.0, 8.0, 16.0, 16.0), 0.0, RED, 0.0, RED),
            shadow(inside, CLEAR),
            shadow(rect(8.0, 8.0, 0.0, 16.0), BLACK),
            line([0.0, 16.0], [32.0, 16.0], 0.0, RED),
            line([0.0, 16.0], [32.0, 16.0], 2.0, CLEAR),
            line([0.0, 16.0], [f32::INFINITY, 16.0], 2.0, RED),
            line([16.0, 16.0], [16.0, 16.0], 2.0, RED),
            line([0.0, 60.0], [32.0, 60.0], 2.0, RED),
            run(|run| run.color = CLEAR),
            run(|run| run.size = f32::NAN),
            run(|run| run.font.index = 9999),
            run(|run| run.glyphs = Arc::from([(1 << 20, [8.0, 24.0])])),
            run(|run| run.glyphs = Arc::from([(run.glyphs[0].0, [f32::NAN, 24.0])])),
            run(|run| run.glyphs = Arc::from([(run.glyphs[0].0, [500.0, 24.0])])),
            run(|run| run.glyphs = Arc::from([(run.glyphs[0].0, [40.0, 24.0])])),
            Shape::Glyphs(text(" ", 24.0, [4.0, 4.0])),
        ];
        let mut s = scene(32, 32, shapes);
        let clip = rect(40.0, 0.0, 10.0, 10.0);
        let shape = quad(inside, 0.0, RED, 0.0, RED);
        s.items.push(Item { clip, shape });
        for item in s.items {
            let mut one = scene(32, 32, Vec::new());
            one.items.push(item.clone());
            let px = r.read(&one).unwrap();
            assert!(px.iter().all(|v| *v == 255), "{:?}", item.shape);
        }
    });
}

#[test]
fn draws_small_large_wide_and_colored_glyphs() {
    with_renderer(|r| {
        let mut draw = |value: &str, size: f32, width: u32| {
            let run = text(value, size, [4.0, 4.0]);
            r.read(&scene(width, 500, vec![Shape::Glyphs(run)]))
                .unwrap()
        };
        let count = dark(&draw("H", 24.0, 32), 32, 0, 32);
        assert!((20..400).contains(&count), "{count} dark pixels");
        // A glyph above the largest raster size is scaled up to its full height.
        let px = draw("H", 400.0, 400);
        let rows = px
            .as_chunks::<1600>()
            .0
            .iter()
            .filter(|row| dark(&row[..], 400, 0, 400) > 0);
        let height = rows.count();
        assert!((250..330).contains(&height), "{height} rows");
        // One glyph that is much wider than its size.
        let count = dark(&draw("\u{fdfd}", 256.0, 3000), 3000, 0, 3000);
        assert!(count > 1000, "{count} dark pixels");
        #[cfg(target_os = "macos")]
        {
            let px = draw("🍐", 64.0, 100);
            // The text color is black, so a colored pixel comes from the picture in the font.
            let colored = |p: &&[u8; 4]| p[1] > p[2].saturating_add(40);
            let count = px.as_chunks::<4>().0.iter().filter(colored).count();
            assert!(count > 500, "{count} colored pixels");
        }
    });
}

/// `text` in `count` different sizes near `size`, all at the place of `run`.
fn sizes(run: &GlyphRun, count: usize, size: f32) -> impl Iterator<Item = Shape> {
    let run = run.clone();
    (0..count).map(move |index| {
        let size = size + index as f32 / 1024.0;
        Shape::Glyphs(GlyphRun {
            size,
            ..run.clone()
        })
    })
}

#[test]
fn keeps_glyphs_right_when_the_atlas_grows_and_when_it_is_full() {
    with_renderer(|r| {
        let small = Shape::Glyphs(text("H", 24.0, [4.0, 4.0]));
        let expected = r.read(&scene(300, 200, vec![small.clone()])).unwrap();
        let expected = dark(&expected, 300, 0, 40);
        assert!(expected > 0);
        let big = text("H", 200.0, [60.0, -20.0]);
        let last = Shape::Glyphs(text("H", 25.0, [260.0, 4.0]));
        // The second count is more than the atlas can hold, and the third is more than the
        // number of fonts. Then the end of the frame is left out, and the start is right.
        for (count, size, fits) in [(40, 200.0, true), (1200, 200.0, false), (4096, 8.0, false)] {
            let mut shapes = vec![small.clone()];
            shapes.extend(sizes(&big, count, size));
            shapes.push(last.clone());
            let px = r.read(&scene(300, 200, shapes)).unwrap();
            assert_eq!(dark(&px, 300, 0, 40), expected, "{count} sizes");
            assert!(dark(&px, 300, 60, 250) > 0, "{count} sizes");
            let shows = dark(&px, 300, 250, 300) > 0;
            assert!(shows || !fits, "{count} sizes");
            // The next frame starts with free space.
            let px = r.read(&scene(300, 200, vec![last.clone()])).unwrap();
            assert!(dark(&px, 300, 250, 300) > 0, "after {count} sizes");
        }
    });
}

#[test]
fn reports_what_it_cannot_draw_and_recovers() {
    with_renderer(|r| {
        let s = scene(
            4,
            4,
            vec![quad(rect(0.0, 0.0, 4.0, 4.0), 0.0, RED, 0.0, RED)],
        );
        let max = r.gpu.as_ref().unwrap().max_texture;
        for (width, height, expected) in [(max + 1, 1, "at most"), (max, max, "too large")] {
            let error = r.read(&scene(width, height, Vec::new())).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
        assert_eq!(r.read(&scene(0, 4, Vec::new())), Ok(Vec::new()));
        let error = r.draw(&s).unwrap_err();
        assert!(error.contains("no window"), "{error}");

        let red = [255, 0, 0, 255].repeat(16);
        for lost in [false, true] {
            let gpu = r.gpu.as_ref().unwrap();
            if lost {
                let source = Box::new(std::io::Error::other("test"));
                *gpu.error.lock().unwrap() = Some(wgpu::Error::OutOfMemory { source });
            } else {
                // A buffer above the limit of the device is a validation error.
                let _ = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: !3,
                    usage: wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            let error = r.read(&s).unwrap_err();
            assert!(error.contains("drawing failed"), "{error}");
            assert_eq!(r.read(&s).as_ref(), Ok(&red), "the next frame");
        }
        // The first frame after the loss can fail. The one after it has a new device.
        r.gpu.as_ref().unwrap().device.destroy();
        let _ = r.read(&s);
        assert_eq!(r.read(&s), Ok(red), "after a lost device");
    });
}

#[test]
fn converts_the_background_for_an_srgb_target() {
    let color = clear_color(Rgba([0.5, 0.02, f32::NAN, 1.0]), true);
    let near = |value: f64, expected: f64| (value - expected).abs() < 1e-4;
    assert!(
        near(color.r, 0.21404) && near(color.g, 0.00155),
        "{color:?}"
    );
    assert_eq!((color.b, color.a), (0.0, 1.0));
}

/// Only a frame that reached the screen may stop the next equal one.
#[test]
fn draws_again_after_the_window_gave_no_frame() {
    let ready = State {
        configured: true,
        shown: true,
    };
    let after = |texture| {
        let mut state = ready;
        let acquired = state.judge(texture);
        (acquired, state.configured, state.shown)
    };
    assert!(matches!(
        after(Texture::Timeout),
        (Ok(Acquired::Retry), true, false)
    ));
    assert!(matches!(
        after(Texture::Occluded),
        (Ok(Acquired::Skip), true, false)
    ));
    assert!(matches!(
        after(Texture::Outdated),
        (Ok(Acquired::Retry), false, false)
    ));
    assert!(matches!(after(Texture::Lost), (Ok(Acquired::Lost), ..)));
    assert!(matches!(after(Texture::Validation), (Err(_), false, _)));
}

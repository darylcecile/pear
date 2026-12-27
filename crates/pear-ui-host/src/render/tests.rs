//! Pixel checks through the offscreen path.
use std::sync::Arc;

use super::Renderer;
use crate::scene::{GlyphRun, Item, Rect, Rgba, Scene, Shape};

const WHITE: Rgba = Rgba([1.0, 1.0, 1.0, 1.0]);
const RED: Rgba = Rgba([1.0, 0.0, 0.0, 1.0]);
const BLACK: Rgba = Rgba([0.0, 0.0, 0.0, 1.0]);

fn renderer() -> Option<Renderer> {
    match Renderer::new(None) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("skipped: {e}");
            None
        }
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

fn scene(width: u32, height: u32, shapes: Vec<(Rect, Shape)>) -> Scene {
    Scene {
        width,
        height,
        background: WHITE,
        items: shapes
            .into_iter()
            .map(|(clip, shape)| Item { clip, shape })
            .collect(),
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

fn pixel(px: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [px[i], px[i + 1], px[i + 2], px[i + 3]]
}

#[test]
fn draws_rounded_bordered_and_clipped_quads() {
    let Some(mut r) = renderer() else { return };
    let all = rect(0.0, 0.0, 64.0, 32.0);
    let blue = Rgba([0.0, 0.0, 1.0, 1.0]);
    let s = scene(
        64,
        32,
        vec![
            (all, quad(rect(0.0, 0.0, 32.0, 32.0), 12.0, RED, 2.0, blue)),
            // Clipped to its left half.
            (
                rect(32.0, 0.0, 16.0, 32.0),
                quad(rect(32.0, 0.0, 32.0, 32.0), 0.0, RED, 0.0, RED),
            ),
        ],
    );
    let px = r.read(&s).unwrap();
    assert_eq!(pixel(&px, 64, 0, 0), [255, 255, 255, 255], "rounded corner");
    assert_eq!(pixel(&px, 64, 16, 0), [0, 0, 255, 255], "border");
    assert_eq!(pixel(&px, 64, 16, 16), [255, 0, 0, 255], "fill");
    assert_eq!(pixel(&px, 64, 40, 16), [255, 0, 0, 255], "inside the clip");
    assert_eq!(
        pixel(&px, 64, 56, 16),
        [255, 255, 255, 255],
        "outside the clip"
    );
    // A different scene after a cached one must not reuse the old frame.
    let mut moved = s.clone();
    moved.items.truncate(1);
    assert_eq!(
        pixel(&r.read(&moved).unwrap(), 64, 40, 16),
        [255, 255, 255, 255]
    );
}

#[test]
fn draws_shadows_and_lines() {
    let Some(mut r) = renderer() else { return };
    let all = rect(0.0, 0.0, 64.0, 32.0);
    let shadow = Shape::Shadow {
        rect: rect(8.0, 8.0, 16.0, 16.0),
        radius: 4.0,
        blur: 8.0,
        color: BLACK,
    };
    let line = Shape::Line {
        from: [40.0, 16.0],
        to: [60.0, 16.0],
        width: 2.0,
        color: BLACK,
    };
    let px = r
        .read(&scene(64, 32, vec![(all, shadow), (all, line)]))
        .unwrap();
    let darkness = |x| 255 - pixel(&px, 64, x, 16)[0];
    assert!(darkness(16) > 200, "the middle of the shadow is dark");
    assert!(
        darkness(16) > darkness(26) && darkness(26) > darkness(30),
        "it fades out"
    );
    assert!(darkness(34) <= 2, "it ends");
    assert_eq!(pixel(&px, 64, 50, 15), [0, 0, 0, 255], "line");
    assert_eq!(
        pixel(&px, 64, 50, 18),
        [255, 255, 255, 255],
        "beside the line"
    );
}

/// Glyph runs for `text` with the baseline origin of the first line at `at`.
fn text(text: &str, size: f32, at: [f32; 2]) -> Vec<Shape> {
    let mut fonts = parley::FontContext::new();
    let mut layouts = parley::LayoutContext::<()>::new();
    let mut builder = layouts.ranged_builder(&mut fonts, text, 1.0, true);
    builder.push_default(parley::StyleProperty::FontSize(size));
    let mut layout = builder.build(text);
    layout.break_all_lines(None);
    let mut shapes = Vec::new();
    for line in layout.lines() {
        for item in line.items() {
            let parley::PositionedLayoutItem::GlyphRun(glyphs) = item else {
                continue;
            };
            let run = glyphs.run();
            let placed = glyphs.positioned_glyphs();
            shapes.push(Shape::Glyphs(GlyphRun {
                font: run.font().clone(),
                size: run.font_size(),
                coords: Arc::from([]),
                color: BLACK,
                glyphs: placed.map(|g| (g.id, [at[0] + g.x, at[1] + g.y])).collect(),
            }));
        }
    }
    shapes
}

#[test]
fn draws_glyphs() {
    let Some(mut r) = renderer() else { return };
    let all = rect(0.0, 0.0, 32.0, 32.0);
    let items: Vec<_> = text("H", 24.0, [4.0, 4.0])
        .into_iter()
        .map(|s| (all, s))
        .collect();
    if items.is_empty() {
        eprintln!("skipped: no system font");
        return;
    }
    let px = r.read(&scene(32, 32, items)).unwrap();
    let dark = px.chunks(4).filter(|p| p[0] < 64).count();
    assert!((20..400).contains(&dark), "{dark} dark pixels");
}

/// CPU time to turn a changed 3,000-item scene into GPU commands. Run with
/// `cargo test --release -p pear-ui-host encode_time -- --ignored --nocapture`.
#[test]
#[ignore = "timing, not a check"]
fn encode_time() {
    let Some(mut r) = renderer() else { return };
    let all = rect(0.0, 0.0, 1600.0, 1200.0);
    let label = text("Row label 42", 13.0, [0.0, 0.0]);
    let mut items = Vec::new();
    for i in 0..1000 {
        let (x, y) = ((i % 20) as f32 * 80.0, (i / 20) as f32 * 24.0);
        items.push((all, quad(rect(x, y, 76.0, 20.0), 4.0, RED, 1.0, BLACK)));
        let line = Shape::Line {
            from: [x, y + 21.0],
            to: [x + 76.0, y + 21.0],
            width: 1.0,
            color: BLACK,
        };
        items.push((all, line));
        for shape in label.iter().take(1) {
            let Shape::Glyphs(run) = shape else { continue };
            let glyphs = run
                .glyphs
                .iter()
                .map(|&(id, [gx, gy])| (id, [x + gx, y + 15.0 + gy]))
                .collect();
            items.push((
                all,
                Shape::Glyphs(GlyphRun {
                    glyphs,
                    ..run.clone()
                }),
            ));
        }
    }
    let mut s = scene(1600, 1200, items);
    let gpu = r.gpu.as_mut().unwrap();
    let view = gpu.offscreen_target(1600, 1200).unwrap().view;
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let runs = 100;
    let mut total = std::time::Duration::ZERO;
    for i in 0..=runs {
        s.background = Rgba([1.0, 1.0, (i % 2) as f32, 1.0]);
        if let Shape::Quad { fill, .. } = &mut s.items[0].shape {
            fill.0[0] = (i % 2) as f32;
        }
        let start = std::time::Instant::now();
        gpu.prepare(&s, 1600, 1200, false).unwrap();
        let commands = gpu.record(&view, format, s.background).finish();
        if i > 0 {
            total += start.elapsed();
        }
        gpu.queue.submit([commands]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
    }
    eprintln!(
        "{} items: {:?} per changed frame",
        s.items.len(),
        total / runs
    );
}

#[test]
fn rejects_a_target_above_the_limit() {
    let Some(mut r) = renderer() else { return };
    let err = r.read(&scene(1 << 20, 1, Vec::new())).unwrap_err();
    assert!(err.contains("at most"), "{err}");
}

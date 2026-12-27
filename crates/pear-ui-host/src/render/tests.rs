//! Pixel checks through the offscreen path.
use super::Renderer;
use crate::scene::{Item, Rect, Rgba, Scene, Shape};

fn renderer() -> Option<Renderer> {
    match Renderer::new(None) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("skipped: {e}");
            None
        }
    }
}

#[test]
fn fills_a_quad() {
    let Some(mut r) = renderer() else { return };
    let full = Rect {
        x: 0.0,
        y: 0.0,
        w: 8.0,
        h: 8.0,
    };
    let scene = Scene {
        width: 8,
        height: 8,
        background: Rgba([1.0, 1.0, 1.0, 1.0]),
        items: vec![Item {
            clip: full,
            shape: Shape::Quad {
                rect: Rect {
                    x: 2.0,
                    y: 2.0,
                    w: 4.0,
                    h: 4.0,
                },
                radius: 0.0,
                fill: Rgba([1.0, 0.0, 0.0, 1.0]),
                border: 0.0,
                border_color: Rgba::default(),
            },
        }],
    };
    let px = r.read(&scene).unwrap();
    assert_eq!(&px[(4 * 8 + 4) * 4..][..4], &[255, 0, 0, 255]);
    assert_eq!(&px[..4], &[255, 255, 255, 255]);
}

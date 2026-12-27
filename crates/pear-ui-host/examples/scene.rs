//! Draws representative UI content offscreen and writes it as a PNG: a light and a dark panel
//! at 1x, and the light panel again at 2x.
//!
//! `cargo run -p pear-ui-host --example scene -- out.png`
use parley::{FontContext, FontWeight, LayoutContext, PositionedLayoutItem, StyleProperty};
use pear_ui_host::render::Renderer;
use pear_ui_host::scene::{GlyphRun, Item, Rect, Rgba, Scene, Shape};
use std::fs::File;
use std::sync::Arc;

struct Theme {
    page: Rgba,
    card: Rgba,
    border: Rgba,
    text: Rgba,
    muted: Rgba,
    accent: Rgba,
    danger: Rgba,
    on_accent: Rgba,
    shadow: Rgba,
    row: Rgba,
}

const LIGHT: Theme = Theme {
    page: Rgba([0.96, 0.96, 0.97, 1.0]),
    card: Rgba([1.0, 1.0, 1.0, 1.0]),
    border: Rgba([0.85, 0.86, 0.88, 1.0]),
    text: Rgba([0.11, 0.12, 0.14, 1.0]),
    muted: Rgba([0.38, 0.40, 0.44, 1.0]),
    accent: Rgba([0.13, 0.40, 0.85, 1.0]),
    danger: Rgba([0.80, 0.16, 0.18, 1.0]),
    on_accent: Rgba([1.0, 1.0, 1.0, 1.0]),
    shadow: Rgba([0.0, 0.0, 0.0, 0.18]),
    row: Rgba([0.93, 0.94, 0.96, 1.0]),
};

const DARK: Theme = Theme {
    page: Rgba([0.07, 0.07, 0.08, 1.0]),
    card: Rgba([0.13, 0.13, 0.15, 1.0]),
    border: Rgba([0.24, 0.25, 0.28, 1.0]),
    text: Rgba([0.93, 0.94, 0.95, 1.0]),
    muted: Rgba([0.62, 0.64, 0.68, 1.0]),
    accent: Rgba([0.30, 0.56, 0.98, 1.0]),
    danger: Rgba([0.90, 0.32, 0.32, 1.0]),
    on_accent: Rgba([1.0, 1.0, 1.0, 1.0]),
    shadow: Rgba([0.0, 0.0, 0.0, 0.5]),
    row: Rgba([0.18, 0.18, 0.21, 1.0]),
};

const PANEL: [f32; 2] = [520.0, 400.0];
const NONE: Rgba = Rgba([0.0; 4]);

struct Painter {
    fonts: FontContext,
    layouts: LayoutContext<()>,
    items: Vec<Item>,
    clip: Rect,
    origin: [f32; 2],
    scale: f32,
}

impl Painter {
    fn rect(&self, r: [f32; 4]) -> Rect {
        let s = self.scale;
        Rect {
            x: self.origin[0] + r[0] * s,
            y: self.origin[1] + r[1] * s,
            w: r[2] * s,
            h: r[3] * s,
        }
    }

    fn point(&self, p: [f32; 2]) -> [f32; 2] {
        let r = self.rect([p[0], p[1], 0.0, 0.0]);
        [r.x, r.y]
    }

    fn push(&mut self, shape: Shape) {
        self.items.push(Item {
            clip: self.clip,
            shape,
        });
    }

    fn quad(&mut self, r: [f32; 4], radius: f32, fill: Rgba, border: f32, border_color: Rgba) {
        self.push(Shape::Quad {
            rect: self.rect(r),
            radius: radius * self.scale,
            fill,
            border: border * self.scale,
            border_color,
        });
    }

    fn shadow(&mut self, r: [f32; 4], radius: f32, blur: f32, color: Rgba) {
        self.push(Shape::Shadow {
            rect: self.rect(r),
            radius: radius * self.scale,
            blur: blur * self.scale,
            color,
        });
    }

    fn line(&mut self, from: [f32; 2], to: [f32; 2], width: f32, color: Rgba) {
        self.push(Shape::Line {
            from: self.point(from),
            to: self.point(to),
            width: width * self.scale,
            color,
        });
    }

    /// Text with its top left corner at `at`; returns its width.
    fn text(&mut self, at: [f32; 2], size: f32, weight: f32, color: Rgba, text: &str) -> f32 {
        let at = self.point(at);
        let mut builder = self
            .layouts
            .ranged_builder(&mut self.fonts, text, self.scale, true);
        builder.push_default(StyleProperty::FontSize(size));
        builder.push_default(StyleProperty::FontWeight(FontWeight::new(weight)));
        let mut layout = builder.build(text);
        layout.break_all_lines(None);
        for line in layout.lines() {
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(glyphs) = item else {
                    continue;
                };
                let run = glyphs.run();
                let shape = Shape::Glyphs(GlyphRun {
                    font: run.font().clone(),
                    size: run.font_size(),
                    coords: run
                        .normalized_coords()
                        .iter()
                        .map(|c| c.to_bits())
                        .collect(),
                    color,
                    glyphs: glyphs
                        .positioned_glyphs()
                        .map(|g| (g.id, [at[0] + g.x, at[1] + g.y]))
                        .collect::<Arc<[_]>>(),
                });
                self.push(shape);
            }
        }
        layout.width() / self.scale
    }

    fn button(&mut self, at: [f32; 2], label: &str, fill: Rgba, color: Rgba) -> f32 {
        let start = self.items.len();
        let w = self.text([at[0] + 12.0, at[1] + 7.0], 13.0, 500.0, color, label) + 24.0;
        self.quad([at[0], at[1], w, 30.0], 6.0, fill, 0.0, NONE);
        let quad = self.items.pop().expect("the quad was just pushed");
        self.items.insert(start, quad);
        w
    }

    fn checkbox(&mut self, at: [f32; 2], checked: bool, t: &Theme) {
        let [x, y] = at;
        if checked {
            self.quad([x, y, 18.0, 18.0], 4.0, t.accent, 0.0, NONE);
            self.line([x + 4.5, y + 9.5], [x + 7.5, y + 12.5], 2.0, t.on_accent);
            self.line([x + 7.5, y + 12.5], [x + 13.5, y + 5.5], 2.0, t.on_accent);
        } else {
            self.quad([x, y, 18.0, 18.0], 4.0, t.card, 1.5, t.muted);
        }
    }
}

fn panel(p: &mut Painter, t: &Theme) {
    p.clip = p.rect([0.0, 0.0, PANEL[0], PANEL[1]]);
    p.quad([0.0, 0.0, PANEL[0], PANEL[1]], 0.0, t.page, 0.0, NONE);
    p.shadow([20.0, 26.0, 300.0, 356.0], 12.0, 24.0, t.shadow);
    p.quad([20.0, 20.0, 300.0, 356.0], 12.0, t.card, 1.0, t.border);
    p.text([36.0, 32.0], 22.0, 700.0, t.text, "My todos");
    p.text(
        [36.0, 64.0],
        11.0,
        400.0,
        t.muted,
        "Small 11 px: the quick brown fox jumps.",
    );
    p.text(
        [36.0, 81.0],
        13.0,
        400.0,
        t.text,
        "Body 13 px: Illegal 1Il0O, rn vs m.",
    );
    p.text(
        [36.0, 100.0],
        16.0,
        400.0,
        t.text,
        "Body 16 px with emoji 🍐✨",
    );
    let add = p.button([36.0, 128.0], "Add", t.accent, t.on_accent);
    p.button([44.0 + add, 128.0], "Remove", t.danger, t.on_accent);
    p.line([20.0, 172.5], [320.0, 172.5], 1.0, t.border);
    list(p, t);
    shapes(p, t);
}

/// A scrolled list: the clip cuts the first and the last visible rows.
fn list(p: &mut Painter, t: &Theme) {
    let outer = p.clip;
    p.clip = p.rect([21.0, 184.0, 298.0, 180.0]);
    let names = [
        "Buy pears",
        "Write the renderer",
        "Check gamma",
        "Fix corners",
        "Ship",
    ];
    for (i, name) in names.iter().enumerate() {
        let y = 168.0 + i as f32 * 40.0;
        if i == 1 {
            p.quad([28.0, y, 284.0, 40.0], 8.0, t.row, 0.0, NONE);
        }
        p.checkbox([40.0, y + 11.0], i % 2 == 1, t);
        p.text([68.0, y + 10.0], 14.0, 400.0, t.text, name);
    }
    p.clip = outer;
}

fn shapes(p: &mut Painter, t: &Theme) {
    p.shadow([348.0, 30.0, 148.0, 96.0], 16.0, 10.0, t.shadow);
    p.quad([340.0, 20.0, 160.0, 100.0], 16.0, t.accent, 0.0, NONE);
    p.text([356.0, 36.0], 15.0, 600.0, t.on_accent, "Card title");
    p.text([356.0, 58.0], 12.0, 400.0, t.on_accent, "White on blue");
    p.quad([348.5, 136.5, 60.0, 60.0], 30.0, t.danger, 0.0, NONE);
    p.quad([420.25, 136.25, 80.0, 60.0], 14.0, t.card, 3.0, t.accent);
    for (i, w) in [0.5_f32, 1.0, 1.5, 3.0].iter().enumerate() {
        let x = 340.0 + i as f32 * 40.0;
        p.line([x, 212.0], [x + 30.0, 290.0], *w, t.text);
    }
    p.line([340.0, 304.5], [500.0, 304.5], 1.0, t.text);
    p.line([340.0, 314.0], [500.0, 330.0], 1.0, t.text);
    p.text([340.0, 344.0], 12.0, 400.0, t.text, "Text color on page");
}

fn main() -> Result<(), String> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "scene.png".into());
    let mut p = Painter {
        fonts: FontContext::new(),
        layouts: LayoutContext::new(),
        items: Vec::new(),
        clip: Rect::default(),
        origin: [0.0, 0.0],
        scale: 1.0,
    };
    panel(&mut p, &LIGHT);
    p.origin = [PANEL[0], 0.0];
    panel(&mut p, &DARK);
    p.origin = [0.0, PANEL[1]];
    p.scale = 2.0;
    panel(&mut p, &LIGHT);
    let scene = Scene {
        width: (PANEL[0] * 2.0) as u32,
        height: (PANEL[1] * 3.0) as u32,
        background: Rgba([0.5, 0.5, 0.5, 1.0]),
        items: p.items,
    };
    let mut renderer = Renderer::new(None)?;
    let rgba = renderer.read(&scene)?;
    let file = File::create(&path).map_err(|e| format!("cannot create {path}: {e}"))?;
    let mut encoder = png::Encoder::new(file, scene.width, scene.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    println!("{} items, wrote {path}", scene.items.len());
    Ok(())
}

//! Turns the placed nodes into a scene.
use super::Tree;
use super::controls;
use super::focus::caret_rect;
use super::hover::bars;
use super::node::{Control, Node};
use super::place::{text_origin, view_clip};
use super::scroll::{grow, intersect};
use super::theme::{Theme, fade};
use crate::model::{Kind, Paint, Token};
use crate::scene::{GlyphRun, Item, Rect, Rgba, Scene, Shape};

const RING: f32 = 2.0;
const RING_GAP: f32 = 2.0;
const SELECTION: f32 = 0.28;

/// Draws in logical pixels, and puts edges on whole physical pixels.
pub(super) struct Brush<'a> {
    items: &'a mut Vec<Item>,
    pub theme: Theme,
    scale: f32,
    /// Physical pixels.
    clip: Rect,
    opacity: f32,
}

impl Brush<'_> {
    fn push(&mut self, shape: Shape) {
        self.items.push(Item {
            clip: self.clip,
            shape,
        });
    }

    fn snap(&self, rect: Rect) -> Rect {
        let edge = |at: f32| (at * self.scale).round();
        let (x, y) = (edge(rect.x), edge(rect.y));
        Rect {
            x,
            y,
            w: edge(rect.x + rect.w) - x,
            h: edge(rect.y + rect.h) - y,
        }
    }

    fn clip_to(&mut self, clip: Rect) {
        self.clip = self.snap(clip);
    }

    pub fn fill(&mut self, rect: Rect, radius: f32, fill: Rgba) {
        self.frame(rect, radius, fill, 0.0, Rgba::default());
    }

    pub fn frame(&mut self, rect: Rect, radius: f32, fill: Rgba, border: f32, color: Rgba) {
        let rect = self.snap(rect);
        self.quad(rect, radius * self.scale, fill, border, color);
    }

    /// `rect` and `radius` are physical pixels.
    fn quad(&mut self, rect: Rect, radius: f32, fill: Rgba, border: f32, color: Rgba) {
        let border = match border > 0.0 && color.0[3] > 0.0 {
            true => (border * self.scale).round().max(1.0),
            false => 0.0,
        };
        if rect.w <= 0.0 || rect.h <= 0.0 || (border == 0.0 && fill.0[3] <= 0.0) {
            return;
        }
        self.push(Shape::Quad {
            rect,
            radius: radius.clamp(0.0, rect.w.min(rect.h) / 2.0),
            fill: fade(fill, self.opacity),
            border,
            border_color: fade(color, self.opacity),
        });
    }

    fn shadow(&mut self, rect: Rect, radius: f32, blur: f32) {
        let lower = Rect {
            y: rect.y + blur * 0.3,
            ..rect
        };
        let shape = Shape::Shadow {
            rect: self.snap(lower),
            radius: radius * self.scale,
            blur: blur * self.scale,
            color: fade(self.theme.shadow(), self.opacity),
        };
        self.push(shape);
    }

    pub fn line(&mut self, from: [f32; 2], to: [f32; 2], width: f32, color: Rgba) {
        self.push(Shape::Line {
            from: from.map(|v| v * self.scale),
            to: to.map(|v| v * self.scale),
            width: width * self.scale,
            color: fade(color, self.opacity),
        });
    }

    /// The mark of keyboard focus around a box.
    pub fn ring(&mut self, rect: Rect, radius: f32) {
        let around = RING + RING_GAP;
        let color = self.theme.token(Token::Focus);
        let clip = self.clip;
        self.clip = grow(clip, around * self.scale);
        let radius = radius + around;
        self.frame(grow(rect, around), radius, Rgba::default(), RING, color);
        self.clip = clip;
    }

    fn glyphs(&mut self, runs: impl Iterator<Item = GlyphRun>) {
        for run in runs {
            self.push(Shape::Glyphs(run));
        }
    }
}

/// What a finished subtree gives back to the loop.
struct Level {
    index: usize,
    end: usize,
    opacity: f32,
    color: Rgba,
}

/// The parts of the tree state that change a drawing.
struct View {
    /// The focused node, while the window has the keyboard.
    focus: Option<usize>,
    ring: bool,
    caret: bool,
}

impl Tree {
    pub(super) fn paint(&mut self) -> Scene {
        let [width, height] = self.size.map(|size| (size * self.scale).round().max(1.0));
        let mut items = Vec::with_capacity(self.nodes.len() * 2);
        let mut brush = Brush {
            items: &mut items,
            theme: self.theme,
            scale: self.scale,
            clip: Rect::default(),
            opacity: 1.0,
        };
        let view = View {
            focus: self.focused_index().filter(|_| self.focus.active),
            ring: self.focus.ring,
            caret: self.focus.caret,
        };
        let mut levels = vec![Level {
            index: 0,
            end: self.nodes.len(),
            opacity: 1.0,
            color: self.theme.token(Token::Text),
        }];
        let mut index = 1;
        while index < self.nodes.len() {
            self.close_levels(&mut brush, &mut levels, index);
            index = self.paint_node(&mut brush, &mut levels, index, &view);
        }
        self.close_levels(&mut brush, &mut levels, usize::MAX);
        Scene {
            width: width as u32,
            height: height as u32,
            background: self.theme.token(Token::Background),
            items,
        }
    }

    /// Draws the borders and the bars of the scrolling subtrees that end before `index`.
    fn close_levels(&self, brush: &mut Brush, levels: &mut Vec<Level>, index: usize) {
        while let Some(level) = levels.pop_if(|level| level.end <= index) {
            brush.opacity = level.opacity;
            let node = &self.nodes[level.index];
            if node.scroll.is_none() {
                continue;
            }
            if !node.is_field() {
                let look = node.shown.now;
                brush.clip_to(node.clip);
                let (border, clear) = (node.metrics.border, Rgba::default());
                brush.frame(node.rect, look.radius, clear, border, look.border);
            }
            brush.clip_to(view_clip(node));
            for (axis, bar) in bars(node).into_iter().flatten() {
                let touched = self.pointer.bar == Some((level.index, axis))
                    || self.pointer.holds_bar(node.spec.id, axis);
                let strength = if touched { 0.55 } else { 0.3 };
                let color = fade(self.theme.token(Token::Text), strength);
                brush.fill(bar.thumb, bar.thumb.w.min(bar.thumb.h) / 2.0, color);
            }
        }
    }

    /// Draws one node. Returns the next node to draw.
    fn paint_node(
        &mut self,
        brush: &mut Brush,
        levels: &mut Vec<Level>,
        index: usize,
        view: &View,
    ) -> usize {
        let node = &mut self.nodes[index];
        let shown = node.shown.now;
        let parent = levels.last();
        let (opacity, color) = parent.map_or((1.0, Rgba::default()), |l| (l.opacity, l.color));
        let opacity = opacity * shown.opacity;
        let color = shown.color.unwrap_or(color);
        let end = node.end;
        if opacity <= 0.0 {
            return end;
        }
        let around = node.style().shadow.unwrap_or(0.0) * 1.5 + RING + RING_GAP;
        let visible = intersect(grow(node.rect, around), node.clip);
        let inside = visible.w > 0.0 && visible.h > 0.0;
        if !inside && node.scroll.is_some() {
            return end;
        }
        levels.push(Level {
            index,
            end,
            opacity,
            color,
        });
        if inside {
            brush.opacity = opacity;
            brush.clip_to(node.clip);
            let focus = view.focus == Some(index);
            draw_box(brush, node, focus, focus && view.ring);
            draw_content(brush, node, color, focus, view);
        }
        index + 1
    }
}

fn draw_box(brush: &mut Brush, node: &Node, focus: bool, ring: bool) {
    let look = node.shown.now;
    if let Some(blur) = node.style().shadow.filter(|blur| *blur > 0.0) {
        brush.shadow(node.rect, look.radius, blur);
    }
    if ring && !matches!(node.control, Control::Field | Control::Slider) {
        brush.ring(node.rect, look.radius);
    }
    let (border, color) = match focus && node.is_field() {
        true => (
            RING.max(node.metrics.border),
            brush.theme.token(Token::Focus),
        ),
        // The content of a scrolling box goes below its border.
        false if node.scroll.is_some() && !node.is_field() => (0.0, look.border),
        false => (node.metrics.border, look.border),
    };
    brush.frame(node.rect, look.radius, look.fill, border, color);
}

fn draw_content(brush: &mut Brush, node: &mut Node, color: Rgba, focus: bool, view: &View) {
    if node.is_field() {
        draw_field(brush, node, color, focus, focus && view.caret);
        return;
    }
    let origin = text_origin(node, brush.scale);
    let top = origin[1] / brush.scale;
    controls::draw(brush, node, top, focus && view.ring);
    match node.spec.kind {
        Kind::Canvas => draw_canvas(brush, node),
        Kind::Text => {
            if node.control == Control::Link {
                underline_link(brush, node, origin, color);
            }
            let color = fade(color, brush.opacity);
            brush.glyphs(node.block.runs(origin, color));
        }
        _ => {}
    }
}

fn draw_field(brush: &mut Brush, node: &mut Node, color: Rgba, focus: bool, caret: bool) {
    let scale = brush.scale;
    let origin = text_origin(node, scale);
    let caret = caret_rect(node, scale).filter(|_| caret);
    // Text can use the vertical padding, but not the horizontal one.
    let inside = grow(node.rect, -RING.max(node.metrics.border));
    let text = Rect {
        x: node.inner().x - 1.0,
        w: node.inner().w + 2.0,
        ..inside
    };
    brush.clip_to(intersect(node.clip, text));
    let empty = node.block.is_empty();
    if let Some(hint) = node.extra.first_mut().filter(|_| empty) {
        let muted = fade(brush.theme.token(Token::Muted), brush.opacity);
        brush.glyphs(hint.runs(origin, muted));
    }
    if focus {
        draw_selection(brush, node, origin, color);
    }
    let text = fade(color, brush.opacity);
    brush.glyphs(node.block.runs(origin, text));
    if let Some(caret) = caret {
        brush.fill(caret, 0.0, color);
    }
}

/// The selected text, and a line below the text of a composition.
fn draw_selection(brush: &mut Brush, node: &Node, [x, y]: [f32; 2], color: Rgba) {
    let (Some(editor), Some(layout)) = (&node.editor, node.block.layout()) else {
        return;
    };
    let place = |part: &parley::BoundingBox| Rect {
        x: x + part.x0 as f32,
        y: y + part.y0 as f32,
        w: part.width() as f32,
        h: part.height() as f32,
    };
    let accent = fade(brush.theme.token(Token::Accent), SELECTION);
    for (part, _) in editor.selection().geometry(layout) {
        brush.quad(place(&part), 0.0, accent, 0.0, accent);
    }
    let thick = brush.scale.round().max(1.0);
    let composed = editor.composition(layout);
    for (part, _) in composed.iter().flat_map(|part| part.geometry(layout)) {
        let part = place(&part);
        let line = Rect {
            y: part.y + part.h - thick,
            h: thick,
            ..part
        };
        brush.quad(line, 0.0, color, 0.0, color);
    }
}

/// A quiet line that gets strong under the pointer.
fn underline_link(brush: &mut Brush, node: &Node, [x, y]: [f32; 2], color: Rgba) {
    let Some(layout) = node.block.layout() else {
        return;
    };
    let color = fade(color, 0.35 + 0.65 * node.shown.now.hover);
    let scale = brush.scale;
    for line in layout.lines() {
        let metrics = line.metrics();
        let rect = Rect {
            x: x + metrics.offset,
            y: (y + metrics.baseline + 2.0 * scale).round(),
            w: metrics.advance - metrics.hanging_advance,
            h: scale.round().max(1.0),
        };
        brush.quad(rect, 0.0, color, 0.0, color);
    }
}

fn draw_canvas(brush: &mut Brush, node: &mut Node) {
    let rect = node.rect;
    brush.clip_to(intersect(node.clip, rect));
    let at = |[x, y]: [f32; 2]| [rect.x + x, rect.y + y];
    let mut texts = node.extra.iter_mut();
    for paint in node.spec.paint.iter() {
        match paint {
            Paint::Rect {
                rect,
                radius,
                stroke,
                color,
            } => {
                let [x, y] = at([rect.x, rect.y]);
                let color = brush.theme.color(*color);
                shape(brush, Rect { x, y, ..*rect }, *radius, *stroke, color);
            }
            Paint::Circle {
                center,
                radius,
                stroke,
                color,
            } => {
                let [x, y] = at(*center);
                let circle = Rect {
                    x: x - radius,
                    y: y - radius,
                    w: 2.0 * radius,
                    h: 2.0 * radius,
                };
                let color = brush.theme.color(*color);
                shape(brush, circle, *radius, *stroke, color);
            }
            Paint::Line {
                from,
                to,
                width,
                color,
            } => {
                let color = brush.theme.color(*color);
                brush.line(at(*from), at(*to), *width, color);
            }
            Paint::Text {
                at: point, color, ..
            } => {
                if let Some(block) = texts.next() {
                    let color = fade(brush.theme.color(*color), brush.opacity);
                    let origin = at(*point).map(|v| (v * brush.scale).round());
                    brush.glyphs(block.runs(origin, color));
                }
            }
        }
    }
}

/// A filled shape, or its outline if `stroke` is more than zero.
fn shape(brush: &mut Brush, rect: Rect, radius: f32, stroke: f32, color: Rgba) {
    let rect = Rect {
        x: rect.x * brush.scale,
        y: rect.y * brush.scale,
        w: rect.w * brush.scale,
        h: rect.h * brush.scale,
    };
    let radius = radius * brush.scale;
    match stroke > 0.0 {
        true => brush.quad(rect, radius, fade(color, 0.0), stroke, color),
        false => brush.quad(rect, radius, color, 0.0, color),
    }
}

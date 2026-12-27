//! The drawings of the built-in controls.
use super::look::Visual;
use super::node::{Control, Node};
use super::paint::Brush;
use super::theme::{fade, mix};
use crate::model::Token;
use crate::scene::{Rect, Rgba};

pub(super) const KNOB: f32 = 16.0;
/// Space between the slider knob and its rail in the dark theme.
const KNOB_GAP: f32 = 2.0;
const RAIL: f32 = 4.0;
/// Space between the switch and its knob.
const INSET: f32 = 2.0;
/// The check mark, inside its 16 by 16 box.
const MARK: [[f32; 2]; 3] = [[4.4, 8.4], [6.9, 10.9], [11.6, 5.5]];

/// `top` is the top of the first text line, in logical pixels.
pub(super) fn draw(brush: &mut Brush, node: &Node, top: f32) {
    match node.control {
        Control::Check => check(brush, node, indicator(node, top)),
        Control::Switch => switch(brush, node, indicator(node, top)),
        Control::Slider => slider(brush, node),
        Control::Progress => progress(brush, node),
        _ => {}
    }
}

/// The box beside the first line of the label.
fn indicator(node: &Node, top: f32) -> Rect {
    let [w, h] = node.control.indicator().unwrap_or_default();
    let inner = node.inner();
    let y = match node.block.is_empty() {
        true => inner.y + (inner.h - h) / 2.0,
        false => top + (node.metrics.font.line - h) / 2.0,
    };
    Rect {
        x: inner.x,
        y,
        w,
        h,
    }
}

fn check(brush: &mut Brush, node: &Node, rect: Rect) {
    let Visual {
        on, border, hover, ..
    } = node.shown.now;
    let accent = accent(brush, hover);
    let fill = mix(brush.theme.token(Token::Surface), accent, on);
    brush.frame(
        rect,
        node.metrics.radius,
        fill,
        1.0,
        mix(border, accent, on),
    );
    if on > 0.0 {
        let color = fade(brush.theme.token(Token::OnAccent), on);
        let points = MARK.map(|[x, y]| [rect.x + x, rect.y + y]);
        brush.line(points[0], points[1], 1.75, color);
        brush.line(points[1], points[2], 1.75, color);
    }
}

fn switch(brush: &mut Brush, node: &Node, rect: Rect) {
    let Visual {
        on, border, hover, ..
    } = node.shown.now;
    let track = mix(border, accent(brush, hover), on);
    brush.fill(rect, rect.h / 2.0, track);
    let size = rect.h - 2.0 * INSET;
    let knob = Rect {
        x: rect.x + INSET + on * (rect.w - rect.h),
        y: rect.y + INSET,
        w: size,
        h: size,
    };
    let [off, on_accent] = [Token::Surface, Token::OnAccent].map(|t| brush.theme.token(t));
    brush.fill(knob, size / 2.0, mix(off, on_accent, on));
}

/// Where the middle of the slider knob can go: its first place, and the distance to its last.
pub(super) fn travel(node: &Node) -> (f32, f32) {
    let area = node.inner();
    (area.x + KNOB / 2.0, (area.w - KNOB).max(0.0))
}

pub(super) fn knob(node: &Node) -> Rect {
    let area = node.inner();
    let (start, length) = travel(node);
    Rect {
        x: start - KNOB / 2.0 + length * node.level(),
        y: area.y + (area.h - KNOB) / 2.0,
        w: KNOB,
        h: KNOB,
    }
}

fn slider(brush: &mut Brush, node: &Node) {
    let area = node.inner();
    let hover = node.shown.now.hover;
    let knob = knob(node);
    // A light knob is hard to see on the light accent of the dark theme, so the rail stops
    // before it. In the light theme the knob has an outline and covers the rail.
    let theme = brush.theme;
    let (face, edge, gap) = if theme.dark {
        let light = theme.token(Token::Text);
        (light, light, KNOB_GAP)
    } else {
        let edge = mix(theme.outline(), theme.token(Token::Accent), hover);
        (theme.token(Token::Raised), edge, -KNOB / 2.0)
    };
    let filled = Rect {
        x: area.x,
        y: area.y + (area.h - RAIL) / 2.0,
        w: knob.x - gap - area.x,
        h: RAIL,
    };
    let after = knob.x + KNOB + gap;
    let rest = Rect {
        x: after,
        w: area.x + area.w - after,
        ..filled
    };
    brush.fill(rest, RAIL / 2.0, brush.theme.token(Token::Track));
    brush.fill(filled, RAIL / 2.0, accent(brush, hover));
    brush.frame(knob, KNOB / 2.0, face, 1.0, edge);
}

fn progress(brush: &mut Brush, node: &Node) {
    let area = node.inner();
    let radius = area.h / 2.0;
    brush.fill(area, radius, brush.theme.token(Token::Track));
    let level = node.level();
    if level > 0.0 {
        let w = (area.w * level).max(area.h.min(area.w));
        let accent = brush.theme.token(Token::Accent);
        brush.fill(Rect { w, ..area }, radius, accent);
    }
}

/// The accent color, a little stronger under the pointer.
fn accent(brush: &Brush, hover: f32) -> Rgba {
    let accent = brush.theme.token(Token::Accent);
    mix(accent, brush.theme.token(Token::Text), 0.12 * hover)
}

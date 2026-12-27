//! Absolute positions: layout, scroll offsets and motion together.
use super::Tree;
use super::look::progress;
use super::node::{Motion, Node, Placement};
use super::scroll::{Axis, grow, intersect};
use crate::model::{Align, Kind};
use crate::scene::Rect;

/// Caret width in logical pixels.
pub(super) const CARET: f32 = 1.5;

impl Tree {
    pub(super) fn place(&mut self) {
        self.nodes[0].rect = Rect {
            x: 0.0,
            y: 0.0,
            w: self.size[0],
            h: self.size[1],
        };
        self.nodes[0].clip = self.nodes[0].rect;
        self.limit_scroll(0);
        self.moving = false;
        for index in 1..self.nodes.len() {
            self.place_node(index);
            self.limit_scroll(index);
            self.fit_text(index);
        }
    }

    fn place_node(&mut self, index: usize) {
        let target = self.placement(index);
        let parent = &self.nodes[self.nodes[index].parent];
        let [dx, dy] = parent
            .scroll
            .as_ref()
            .map_or([0.0; 2], |scroll| scroll.offset);
        let origin = [f64::from(parent.rect.x) - dx, f64::from(parent.rect.y) - dy];
        let clip = view_clip(parent);
        let shown = self.motion(index, target);
        let node = &mut self.nodes[index];
        node.placed = Some(target);
        node.clip = clip;
        node.rect = Rect {
            x: (origin[0] + shown.at[0]) as f32,
            y: (origin[1] + shown.at[1]) as f32,
            w: shown.size[0],
            h: shown.size[1],
        };
    }

    fn placement(&self, index: usize) -> Placement {
        let node = &self.nodes[index];
        let layout = self.flow.layout(node.flow).expect("live layout node");
        let parent = &self.nodes[node.parent].spec;
        let skipped = match parent.kind {
            Kind::Lazy => parent.range.minimum * parent.range.step,
            _ => 0.0,
        };
        Placement {
            at: [
                f64::from(layout.location.x),
                f64::from(layout.location.y) + skipped,
            ],
            size: [layout.size.width, layout.size.height],
        }
    }

    /// Where to show a node on its way to `target`.
    fn motion(&mut self, index: usize, target: Placement) -> Placement {
        let (now, still) = (self.now, self.still || self.dirty.snap);
        let node = &mut self.nodes[index];
        let ms = node.style().animate_ms.unwrap_or(0);
        let shown = |motion: Motion, to: Placement| {
            let t = progress(motion.start, ms, now);
            (between(motion.from, to, t), t < 1.0)
        };
        if ms == 0 || still {
            node.motion = None;
            return target;
        }
        if let Some(old) = node.placed.filter(|old| *old != target) {
            let from = node.motion.map_or(old, |motion| shown(motion, old).0);
            node.motion = Some(Motion { from, start: now });
        }
        let Some(motion) = node.motion else {
            return target;
        };
        let (shown, moving) = shown(motion, target);
        if !moving {
            node.motion = None;
        }
        self.moving |= moving;
        shown
    }

    fn limit_scroll(&mut self, index: usize) {
        if self.nodes[index].scroll.is_none() || self.nodes[index].is_field() {
            return;
        }
        let max = self
            .overflow(index)
            .map(|max| if max < 0.5 { 0.0 } else { max });
        if let Some(scroll) = &mut self.nodes[index].scroll {
            scroll.max = max;
            scroll.to(scroll.offset);
        }
    }

    /// Breaks the lines at the final width.
    pub(super) fn fit_text(&mut self, index: usize) {
        let scale = self.scale;
        let node = &mut self.nodes[index];
        if node.spec.kind == Kind::Canvas {
            node.extra
                .iter_mut()
                .for_each(|block| block.fit(&mut self.fonts, None));
            return;
        }
        if !node.has_text() {
            return;
        }
        let width = node.text_box().w * scale;
        let wraps = !node.is_field() || node.spec.flags.multiline;
        node.block.fit(&mut self.fonts, wraps.then_some(width));
        if node.is_field() {
            for hint in &mut node.extra {
                hint.fit(&mut self.fonts, wraps.then_some(width));
            }
            let reveal = self.focus.follow && self.focus.id == Some(node.spec.id);
            fit_field(node, scale, reveal);
        }
    }

    /// Scrolls every box around a node so that the node shows. Returns true if something moved.
    pub(super) fn bring_into_view(&mut self, index: usize) -> bool {
        let mut moved = false;
        let mut target = grow(self.nodes[index].rect, 4.0);
        let mut at = index;
        while at > 0 {
            at = self.nodes[at].parent;
            let view = self.nodes[at].rect;
            let Some(scroll) = &mut self.nodes[at].scroll else {
                continue;
            };
            let old = scroll.offset;
            let y = f64::from(target.y - view.y) + old[1];
            let x = f64::from(target.x - view.x) + old[0];
            moved |= scroll.show(Axis::Y, y, y + f64::from(target.h), f64::from(view.h));
            moved |= scroll.show(Axis::X, x, x + f64::from(target.w), f64::from(view.w));
            target.x -= (scroll.offset[0] - old[0]) as f32;
            target.y -= (scroll.offset[1] - old[1]) as f32;
        }
        moved
    }
}

/// The scroll limits of an input, and the caret inside the visible part.
fn fit_field(node: &mut Node, scale: f32, reveal: bool) {
    let view = node.text_box();
    let [w, h] = node.block.size().map(|size| size / scale);
    let (Some(editor), Some(scroll), Some(layout)) =
        (&mut node.editor, &mut node.scroll, node.block.layout())
    else {
        return;
    };
    editor.refresh(layout);
    let beyond = |content: f32, view: f32| f64::from((content - view).max(0.0));
    scroll.max = match node.spec.flags.multiline {
        true => [0.0, beyond(h, view.h + 0.5)],
        false => [beyond(w + CARET, view.w), 0.0],
    };
    scroll.to(scroll.offset);
    if reveal {
        let caret = editor.selection().focus().geometry(layout, CARET * scale);
        let scale = f64::from(scale);
        let [x0, x1, y0, y1] = [caret.x0, caret.x1, caret.y0, caret.y1].map(|v| v / scale);
        scroll.show(Axis::X, x0, x1, f64::from(view.w));
        scroll.show(Axis::Y, y0, y1, f64::from(view.h));
    }
}

/// Where the children of a node can show.
pub(super) fn view_clip(node: &Node) -> Rect {
    if node.scroll.is_some() {
        intersect(node.clip, grow(node.rect, -node.metrics.border))
    } else {
        node.clip
    }
}

/// The top left corner of the text, in whole physical pixels.
pub(super) fn text_origin(node: &Node, scale: f32) -> [f32; 2] {
    let view = node.text_box();
    let offset = match (&node.scroll, node.is_field()) {
        (Some(scroll), true) => scroll.offset,
        _ => [0.0; 2],
    };
    let free = (view.h * scale - node.block.size()[1]).max(0.0);
    let down = match node.metrics.align {
        Align::Center => free / 2.0,
        Align::End => free,
        _ => 0.0,
    };
    [
        ((view.x - offset[0] as f32) * scale).round() + node.block.indent(view.w * scale),
        ((view.y - offset[1] as f32) * scale + down).round(),
    ]
}

fn between(from: Placement, to: Placement, t: f32) -> Placement {
    let wide = f64::from(t);
    Placement {
        at: [0, 1].map(|i| from.at[i] + (to.at[i] - from.at[i]) * wide),
        size: [0, 1].map(|i| from.size[i] + (to.size[i] - from.size[i]) * t),
    }
}

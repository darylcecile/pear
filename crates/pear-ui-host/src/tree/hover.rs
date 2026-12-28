//! Hit tests, and the looks that follow the pointer and the focus.
use super::Tree;
use super::look::{Backdrop, State, fade_ms, target};
use super::node::{Node, TARGET};
use super::scroll::{Axis, Bar, bar, contains, grow, intersect};
use crate::model::{Kind, Look, Token};
use crate::scene::{Rect, Rgba};

impl Tree {
    /// Finds what is under the pointer after a move of the pointer or the content.
    pub(super) fn update_hover(&mut self) {
        if !std::mem::take(&mut self.pointer.moved) {
            return;
        }
        let at = self.pointer.at;
        let over = at.and_then(|at| self.hit(at));
        let bar = at.and_then(|at| self.bar_at(at, over));
        let bar = bar.map(|(index, axis, _)| (index, axis));
        let over = over.filter(|_| bar.is_none());
        if over != self.pointer.over {
            self.pointer.over = over;
            self.recolor();
        }
        if bar != self.pointer.bar {
            self.pointer.bar = bar;
            self.dirty.paint = true;
        }
    }

    /// The front node that the pointer touches. A small control also takes the space around it.
    pub(super) fn hit(&self, at: [f32; 2]) -> Option<usize> {
        let touches = |node: &Node, around: f32| {
            contains(node.clip, at) && contains(grow(node.rect, around), at)
        };
        let exact = self.nodes[1..]
            .iter()
            .rposition(|node| touches(node, 0.0) && solid(node))
            .map(|index| index + 1);
        if exact.is_some_and(|hit| self.control_at(hit).is_some()) {
            return exact;
        }
        let near = self.nodes[1..].iter().rposition(|node| {
            let around = (TARGET - node.rect.w.min(node.rect.h)) / 2.0;
            around > 0.0 && node.interactive() && touches(node, around)
        });
        near.map(|index| index + 1).or(exact)
    }

    /// The nearest control at or above a node, also if it is disabled.
    fn control_at(&self, hit: usize) -> Option<usize> {
        let mut index = hit;
        while index > 0 {
            let flags = self.nodes[index].spec.flags;
            if flags.click || flags.drag || flags.focus {
                return Some(index);
            }
            index = self.nodes[index].parent;
        }
        None
    }

    pub(super) fn interactive_at(&self, hit: usize) -> Option<usize> {
        self.control_at(hit)
            .filter(|index| self.nodes[*index].interactive())
    }

    /// The scroll bar at a point, unless something in front of it is there.
    pub(super) fn bar_at(&self, at: [f32; 2], hit: Option<usize>) -> Option<(usize, Axis, Bar)> {
        let nodes = self.nodes.iter().enumerate().rev();
        nodes
            .filter(|(_, node)| {
                hit.is_none_or(|hit| hit < node.end)
                    && node.scroll.is_some()
                    && contains(intersect(node.clip, node.rect), at)
            })
            .find_map(|(index, node)| {
                let mut bars = bars(node).into_iter().flatten();
                let touched = bars.find(|(_, bar)| contains(bar.track, at));
                touched.map(|(axis, bar)| (index, axis, bar))
            })
    }

    fn state(&self, index: usize) -> State {
        let node = &self.nodes[index];
        let id = node.spec.id;
        let over = |over: usize| index <= over && over < node.end;
        let hover = node.enabled() && self.pointer.over.is_some_and(over);
        let focus = self.focus.active && self.focus.id == Some(id) && node.enabled();
        State {
            hover: hover && !self.pointer.holds_other(id),
            press: hover && self.pointer.holds(id),
            focus: focus && (self.focus.ring || node.is_field()),
        }
    }

    /// Moves colors to their targets. Returns true while one of them changes.
    pub(super) fn update_looks(&mut self) -> bool {
        if std::mem::take(&mut self.dirty.look) {
            self.aim();
        }
        let mut fading = false;
        for node in self.nodes.iter_mut().filter(|node| node.shown.moving()) {
            fading = true;
            if self.still {
                node.shown.finish();
            } else {
                node.shown.step(self.now);
            }
        }
        fading
    }

    fn aim(&mut self) {
        let snap = self.still || self.dirty.snap;
        self.layered = false;
        self.nodes[0].backdrop = Backdrop {
            color: self.theme.token(Token::Background),
            opacity: 1.0,
        };
        let mut contexts: Vec<Context> = Vec::with_capacity(self.nodes.len());
        contexts.push(Context {
            color: self.theme.token(Token::Text),
            top: None,
            below: None,
        });
        for index in 1..self.nodes.len() {
            let state = self.state(index);
            let parent = self.nodes[index].parent;
            let inherited = contexts[parent];
            self.layered |= inherited.top.is_some();
            let behind = self.behind(index, &contexts);
            let node = &mut self.nodes[index];
            let visual = target(node, state, self.theme, inherited.color, behind.color);
            let ms = if snap { 0 } else { fade_ms(node, state) };
            node.backdrop = behind.inside(visual.fill, visual.opacity);
            node.shown.aim(visual, ms, self.now);
            contexts.push(Context {
                color: visual.color.unwrap_or(inherited.color),
                top: None,
                below: inherited.top,
            });
            let paints = visual.fill.0[3] * visual.opacity > 0.0;
            if paints && self.nodes[parent].spec.kind == Kind::Stack {
                contexts[parent].top = Some(index);
            }
        }
    }

    /// What shows behind a node: the top stack layer before it that covers it, or its parent.
    fn behind(&self, index: usize, contexts: &[Context]) -> Backdrop {
        let node = &self.nodes[index];
        let parent = &self.nodes[node.parent];
        let below = |layer: &usize| contexts[*layer].below;
        let cover = std::iter::successors(contexts[node.parent].top, below)
            .take(LAYERS)
            .map(|layer| &self.nodes[layer])
            .find(|layer| covers(layer.rect, node.rect));
        Backdrop {
            color: cover.unwrap_or(parent).backdrop.color,
            ..parent.backdrop
        }
    }
}

/// How many filled stack layers a node looks through for one that covers it. The bound keeps
/// aiming linear when a stack holds many small filled children that do not cover each other.
pub(super) const LAYERS: usize = 8;

/// What a node gives to the nodes after it while looks are aimed.
#[derive(Clone, Copy)]
struct Context {
    /// The text color inside the node.
    color: Rgba,
    /// The last child of a stack so far that paints a fill.
    top: Option<usize>,
    /// The child before this one in the same stack that paints a fill.
    below: Option<usize>,
}

/// The scroll bars of a node. An input of one line scrolls without a bar.
pub(super) fn bars(node: &Node) -> [Option<(Axis, Bar)>; 2] {
    let Some(scroll) = &node.scroll else {
        return [None; 2];
    };
    let view = grow(node.rect, -node.metrics.border);
    let radius = node.shown.now.radius - node.metrics.border;
    let down = bar(view, radius, scroll, Axis::Y);
    let across = bar(view, radius, scroll, Axis::X).filter(|_| !node.is_field());
    [
        down.map(|bar| (Axis::Y, bar)),
        across.map(|bar| (Axis::X, bar)),
    ]
}

/// True if the node has something to touch: a control, a color or a drawing.
fn solid(node: &Node) -> bool {
    let flags = node.spec.flags;
    flags.click
        || flags.drag
        || flags.focus
        || node.shown.target.fill.0[3] > 0.0
        || node.style().hover != Look::default()
        || (node.spec.kind == Kind::Canvas && !node.spec.paint.is_empty())
}

fn covers(outer: Rect, inner: Rect) -> bool {
    intersect(outer, inner) == inner
}

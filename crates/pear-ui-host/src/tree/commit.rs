//! Takes a new frame: matches nodes by id, and marks only the work that a change needs.
use super::Tree;
use super::node::{Control, Node};
use super::text::Font;
use crate::model::{Align, Flags, Frame, Id, Kind, Look, NodeSpec, Paint, Range, Role, Style};
use std::collections::HashMap;
use std::sync::Arc;
use taffy::NodeId;

/// The place of one frame node in reading order.
struct Slot {
    spec: NodeSpec,
    parent: usize,
    depth: u32,
}

impl Tree {
    pub(super) fn apply(&mut self, frame: Frame) {
        let slots = reading_order(frame);
        if self.same_shape(&slots) {
            for (index, slot) in slots.into_iter().enumerate() {
                self.update(index + 1, slot.spec);
            }
        } else {
            self.reshape(slots);
        }
    }

    fn same_shape(&self, slots: &[Slot]) -> bool {
        self.nodes.len() == slots.len() + 1
            && self.nodes[1..].iter().zip(slots).all(|(node, slot)| {
                node.spec.id == slot.spec.id
                    && node.spec.kind == slot.spec.kind
                    && node.parent == slot.parent
            })
    }

    fn update(&mut self, index: usize, spec: NodeSpec) {
        let node = &mut self.nodes[index];
        // The editor can hold newer text than the last frame, so an input always compares.
        if let Some(editor) = &mut node.editor {
            editor.adopt(&spec);
        } else if same(&node.spec, &spec) {
            return;
        }
        let flows = !same_flow(&node.spec, &spec);
        if !same(&node.spec, &spec) {
            self.dirty.look = true;
            self.dirty.paint = true;
            if spec.flags.disabled && self.pointer.holds(spec.id) {
                self.pointer.release();
            }
        }
        node.replace(spec);
        self.dirty.flow |= flows;
        self.dirty.layout |= flows;
        self.set_text(index);
    }

    /// Gives the text of a node to its blocks. Returns true if the text changed.
    pub(super) fn set_text(&mut self, index: usize) -> bool {
        let node = &mut self.nodes[index];
        node.extra
            .resize_with(extra_blocks(&node.spec), Default::default);
        if node.spec.kind == Kind::Canvas {
            set_canvas_text(node);
            return false;
        }
        if !node.has_text() {
            return false;
        }
        let was_empty = node.block.is_empty();
        let text = content(node);
        if let Some(hint) = node.extra.first_mut() {
            hint.set(&node.spec.hint, node.metrics.font);
        }
        if !node.block.set(&text, node.metrics.font) {
            return false;
        }
        self.dirty.paint = true;
        // One line of input text never changes the size of its box.
        if node.is_field() && !node.spec.flags.multiline {
            self.dirty.place = true;
            return true;
        }
        self.dirty.flow |= was_empty != node.block.is_empty();
        self.dirty.layout = true;
        self.flow.mark_dirty(node.flow).expect("live layout node");
        true
    }

    fn reshape(&mut self, slots: Vec<Slot>) {
        let focused = self.focused_index();
        let old = std::mem::take(&mut self.nodes);
        let ids: Vec<Id> = old.iter().map(|node| node.spec.id).collect();
        let mut old: Vec<Option<Node>> = old.into_iter().map(Some).collect();
        self.nodes.reserve(slots.len() + 1);
        self.nodes.extend(old[0].take());
        for slot in slots {
            let kept = self.index.get(&slot.spec.id).copied();
            let kept = kept.and_then(|index| old[index].take_if(|n| n.spec.kind == slot.spec.kind));
            self.place_slot(slot, kept);
        }
        for node in old.into_iter().flatten() {
            self.flow.remove(node.flow).expect("live layout node");
        }
        self.index = HashMap::with_capacity(self.nodes.len());
        for (index, node) in self.nodes.iter().enumerate() {
            self.index.insert(node.spec.id, index);
        }
        self.link();
        if let Some(focused) = focused {
            self.keep_focus(&ids[focused..]);
        }
        self.dirty.flow = true;
        self.dirty.layout = true;
        self.dirty.look = true;
        self.dirty.paint = true;
    }

    fn place_slot(&mut self, slot: Slot, kept: Option<Node>) {
        let index = self.nodes.len();
        let fresh = kept.is_none();
        let mut node = kept.unwrap_or_else(|| {
            let flow = self.flow.new_leaf_with_context(taffy::Style::default(), 0);
            Node::new(slot.spec.clone(), flow.expect("new layout node"))
        });
        node.parent = slot.parent;
        node.depth = slot.depth;
        self.nodes.push(node);
        if fresh {
            self.set_text(index);
        } else {
            self.update(index, slot.spec);
        }
    }

    /// Connects the layout nodes, and finds where each subtree ends.
    fn link(&mut self) {
        let mut children: Vec<Vec<NodeId>> = vec![Vec::new(); self.nodes.len()];
        for (index, node) in self.nodes.iter_mut().enumerate() {
            node.end = index + 1;
            if index > 0 {
                children[node.parent].push(node.flow);
            }
            if let Some(context) = self.flow.get_node_context_mut(node.flow) {
                *context = index as u32;
            }
        }
        for index in (1..self.nodes.len()).rev() {
            let (end, parent) = (self.nodes[index].end, self.nodes[index].parent);
            self.nodes[parent].end = self.nodes[parent].end.max(end);
        }
        for (node, children) in self.nodes.iter().zip(children) {
            let current = self.flow.children(node.flow).expect("live layout node");
            if current != children {
                let set = self.flow.set_children(node.flow, &children);
                set.expect("live layout node");
            }
        }
    }
}

/// The node that holds the roots of every frame. It scrolls when they are too large.
pub(super) fn window() -> NodeSpec {
    NodeSpec {
        id: 0,
        kind: Kind::Scroll,
        role: Role::None,
        flags: Flags::default(),
        level: 0,
        text: "".into(),
        label: "".into(),
        description: "".into(),
        hint: "".into(),
        style: Arc::default(),
        range: Range::default(),
        paint: Arc::new([]),
        children: Vec::new(),
    }
}

fn reading_order(frame: Frame) -> Vec<Slot> {
    let mut specs: Vec<Option<NodeSpec>> = frame.nodes.into_iter().map(Some).collect();
    let mut slots = Vec::with_capacity(specs.len());
    let mut stack: Vec<(u32, usize, u32)> =
        frame.roots.iter().rev().map(|root| (*root, 0, 0)).collect();
    while let Some((at, parent, depth)) = stack.pop() {
        let Some(spec) = specs.get_mut(at as usize).and_then(Option::take) else {
            continue;
        };
        slots.push(Slot {
            spec,
            parent,
            depth,
        });
        let index = slots.len();
        let children = &slots[index - 1].spec.children;
        stack.extend(
            children
                .iter()
                .rev()
                .map(|child| (*child, index, depth + 1)),
        );
    }
    slots
}

fn content(node: &Node) -> Arc<str> {
    match (&node.editor, node.control) {
        (Some(editor), _) => editor.display().clone(),
        (None, Control::Check | Control::Switch) if node.spec.text.is_empty() => {
            node.spec.label.clone()
        }
        _ => node.spec.text.clone(),
    }
}

/// The placeholder of an input, or one block for each text command of a canvas.
fn extra_blocks(spec: &NodeSpec) -> usize {
    match spec.kind {
        Kind::Input => 1,
        Kind::Canvas => spec
            .paint
            .iter()
            .filter(|p| matches!(p, Paint::Text { .. }))
            .count(),
        _ => 0,
    }
}

fn set_canvas_text(node: &mut Node) {
    let texts = node.spec.paint.iter().filter_map(|paint| match paint {
        Paint::Text { size, text, .. } => Some((size, text)),
        _ => None,
    });
    for (block, (size, text)) in node.extra.iter_mut().zip(texts) {
        let font = Font {
            size: size.max(1.0),
            weight: node.metrics.font.weight,
            line: (size * 1.43).round().max(1.0),
            align: Align::Start,
        };
        block.set(text, font);
    }
}

fn same_arc<T: PartialEq + ?Sized>(a: &Arc<T>, b: &Arc<T>) -> bool {
    Arc::ptr_eq(a, b) || a == b
}

fn same(a: &NodeSpec, b: &NodeSpec) -> bool {
    a.role == b.role
        && a.flags == b.flags
        && a.level == b.level
        && a.range == b.range
        && a.text == b.text
        && a.label == b.label
        && a.description == b.description
        && a.hint == b.hint
        && same_arc(&a.style, &b.style)
        && same_arc(&a.paint, &b.paint)
}

/// True if the two boxes have the same layout rules.
fn same_flow(a: &NodeSpec, b: &NodeSpec) -> bool {
    a.role == b.role
        && a.level == b.level
        && a.flags.multiline == b.flags.multiline
        && a.paint.is_empty() == b.paint.is_empty()
        && (a.kind != Kind::Lazy || a.range == b.range)
        && (Arc::ptr_eq(&a.style, &b.style) || box_style(&a.style) == box_style(&b.style))
}

fn box_style(style: &Style) -> Style {
    Style {
        look: Look::default(),
        hover: Look::default(),
        press: Look::default(),
        focus: Look::default(),
        animate_ms: None,
        ..style.clone()
    }
}

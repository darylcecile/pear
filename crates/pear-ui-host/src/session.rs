//! Update and build passes, identity, slots, reuse and input validation.
#![forbid(unsafe_code)]

use crate::model::{Event, EventKind, Frame, Id, Kind, NodeSpec, Paint};
use crate::window::Window;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) type Result<T> = std::result::Result<T, String>;
pub(crate) const MAX_TEXT: usize = 1 << 20;
pub(crate) const MAX_PAINT: usize = 100_000;
const MAX_FRAME_TEXT: usize = 16 << 20;
const MAX_NODES: usize = 65_536;
const MAX_SCOPES: usize = MAX_NODES * 2;
const MAX_DEPTH: usize = 128;

// Also distinguish handles from different windows. Never wrap, even on exhaustion.
fn fresh() -> Result<Id> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .map_err(|_| "UI identity space exhausted".into())
}

#[derive(Hash, PartialEq, Eq)]
enum Identity {
    Scope(Id, u64, u64),
    Slot(Id, u64),
    Node(Id, u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    Done = 0,
    Update = 1,
    Build = 2,
}

// Each scope is a slice of this flat log. Replaying the slice remaps node
// indices and keeps even empty descendants alive without walking a call tree.
#[derive(Clone, Copy)]
enum Op {
    Enter(Id, Option<Id>),
    Leave(Option<Id>),
    Place(Id),
    Node(Id, Id),
}

#[derive(Default)]
struct Retained {
    ops: Vec<Op>,
    scopes: HashMap<Id, Range<usize>>,
    nodes: HashMap<Id, NodeSpec>,
}

struct Scope {
    id: Id,
    slot: Option<Id>,
    reused: bool,
}

#[derive(Default)]
struct Draft {
    stack: Vec<Scope>,
    log: Retained,
    // Only closed, unplaced slots appear here. A slot handle is fresh
    // every pass, unlike its interned scope.
    slots: HashMap<Id, Vec<u32>>,
    outputs: Vec<Vec<u32>>,
    nodes: Vec<NodeSpec>,
    indices: HashMap<Id, usize>,
    text_bytes: usize,
    paint_count: usize,
}

impl Draft {
    fn enter(&mut self, id: Id, slot: Option<Id>) -> Result<()> {
        if self.stack.len() > MAX_DEPTH {
            return Err("UI scope depth exceeds 128".into());
        }
        if self.log.scopes.len() >= MAX_SCOPES {
            return Err("too many UI scopes in one pass".into());
        }
        if self.log.scopes.contains_key(&id) {
            return Err("duplicate UI scope: use a distinct key for each row".into());
        }
        if slot.is_some() || self.stack.is_empty() {
            self.outputs.push(Vec::new());
        }
        self.log.ops.push(Op::Enter(id, slot));
        self.log.scopes.insert(id, self.log.ops.len()..0);
        self.stack.push(Scope {
            id,
            slot,
            reused: false,
        });
        Ok(())
    }

    fn leave(&mut self, slot: bool) -> Result<()> {
        if self.stack.len() <= 1 || self.stack.last().unwrap().slot.is_some() != slot {
            return Err("unbalanced UI scope or slot".into());
        }
        let scope = self.stack.pop().unwrap();
        if let Some(handle) = scope.slot {
            self.slots.insert(handle, self.outputs.pop().unwrap());
        }
        self.log.scopes.get_mut(&scope.id).unwrap().end = self.log.ops.len();
        self.log.ops.push(Op::Leave(scope.slot));
        Ok(())
    }

    fn take_slot(&mut self, slot: Id) -> Result<Vec<u32>> {
        self.slots
            .remove(&slot)
            .ok_or_else(|| "UI slot is open, stale, or already placed".into())
    }

    fn place(&mut self, slot: Id) -> Result<()> {
        let contents = self.take_slot(slot)?;
        let target = self.outputs.last_mut().unwrap();
        if target.is_empty() {
            *target = contents;
        } else {
            target.extend(contents);
        }
        self.log.ops.push(Op::Place(slot));
        Ok(())
    }

    fn charge(&mut self, text: usize, paint: usize) -> Result<()> {
        if self.text_bytes + text > MAX_FRAME_TEXT {
            return Err("UI pass exceeds 16 MiB of text".into());
        }
        if self.paint_count + paint > MAX_PAINT {
            return Err("too many UI paint commands".into());
        }
        self.text_bytes += text;
        self.paint_count += paint;
        Ok(())
    }

    fn append(&mut self, mut node: NodeSpec, content: Id) -> Result<()> {
        let index = self.nodes.len();
        if index >= MAX_NODES {
            return Err("UI pass exceeds 65536 nodes".into());
        }
        if self.indices.contains_key(&node.id) {
            return Err("duplicate UI node: use a distinct key for each row".into());
        }
        if content != 0 && !self.slots.contains_key(&content) {
            return Err("UI slot is open, stale, or already placed".into());
        }
        self.charge(
            node.text.len()
                + node.label.len()
                + node.description.len()
                + node.hint.len()
                + paint_text(&node.paint),
            node.paint.len(),
        )?;
        if content != 0 {
            node.children = self.take_slot(content)?;
        }
        self.indices.insert(node.id, index);
        self.outputs.last_mut().unwrap().push(index as u32);
        self.log.ops.push(Op::Node(node.id, content));
        self.nodes.push(node);
        Ok(())
    }

    fn reuse(&mut self, old: &Retained, scope: Id) -> Result<bool> {
        let Some(range) = old.scopes.get(&scope) else {
            return Ok(false);
        };
        if self.log.scopes[&scope].start != self.log.ops.len() {
            return Err("reuse must be the first operation in a UI scope".into());
        }
        let ops = &old.ops[range.clone()];
        // Do not freeze a visible-row window or replay a dependency on
        // content supplied by a caller. Discarded slots have no saved nodes.
        let mut local = HashSet::new();
        for &op in ops {
            match op {
                Op::Enter(_, Some(slot)) => {
                    local.insert(slot);
                }
                Op::Place(slot) if !local.remove(&slot) => return Ok(false),
                Op::Node(id, slot)
                    if (slot != 0 && !local.remove(&slot))
                        || old.nodes.get(&id).is_none_or(|n| n.kind == Kind::Lazy) =>
                {
                    return Ok(false);
                }
                _ => {}
            }
        }
        if !local.is_empty() {
            return Ok(false);
        }
        for &op in ops {
            match op {
                Op::Enter(id, slot) => self.enter(id, slot)?,
                Op::Leave(slot) => self.leave(slot.is_some())?,
                Op::Place(slot) => self.place(slot)?,
                Op::Node(id, slot) => self.append(old.nodes[&id].clone(), slot)?,
            }
        }
        self.stack.last_mut().unwrap().reused = true;
        Ok(true)
    }

    fn discard_unplaced_scopes(&mut self) {
        // A forwarded slot always closes before the operation that consumes it.
        // Walking backwards lets us mark its source before we reach it.
        let mut discarded = None;
        for &op in self.log.ops.iter().rev() {
            match op {
                Op::Leave(Some(slot)) if discarded.is_none() && self.slots.contains_key(&slot) => {
                    discarded = Some(slot);
                }
                Op::Enter(id, slot) if discarded.is_some() => {
                    self.log.scopes.remove(&id);
                    if slot == discarded {
                        discarded = None;
                    }
                }
                Op::Place(slot) | Op::Node(_, slot) if discarded.is_some() && slot != 0 => {
                    self.slots.entry(slot).or_default();
                }
                _ => {}
            }
        }
    }

    fn finish(mut self) -> Result<(Frame, Retained)> {
        if self.stack.len() != 1 {
            return Err("unclosed UI scope or slot at end of build".into());
        }
        if !self.slots.is_empty() {
            self.discard_unplaced_scopes();
        }
        let root = self.stack[0].id;
        self.log.scopes.get_mut(&root).unwrap().end = self.log.ops.len();
        let roots = self.outputs.pop().unwrap();
        // Nodes are recorded children first, so two linear scans suffice to
        // prune unplaced slots, check depth and compact all child indices.
        let mut depths = vec![0; self.nodes.len()];
        for &index in &roots {
            depths[index as usize] = 1;
        }
        for (index, node) in self.nodes.iter().enumerate().rev() {
            let depth = depths[index];
            if depth > MAX_DEPTH {
                return Err("UI tree depth exceeds 128".into());
            }
            if depth != 0 {
                for &child in &node.children {
                    depths[child as usize] = depth + 1;
                }
            }
        }
        let mut frame = Frame::default();
        for (index, mut node) in self.nodes.into_iter().enumerate() {
            if depths[index] == 0 {
                continue;
            }
            depths[index] = frame.nodes.len();
            for child in &mut node.children {
                *child = depths[*child as usize] as u32;
            }
            let children = std::mem::take(&mut node.children);
            self.log.nodes.insert(node.id, node.clone());
            node.children = children;
            frame.nodes.push(node);
        }
        frame.roots = roots
            .into_iter()
            .map(|i| depths[i as usize] as u32)
            .collect();
        Ok((frame, self.log))
    }
}

fn paint_text(items: &[Paint]) -> usize {
    items
        .iter()
        .map(|p| match p {
            Paint::Text { text, .. } => text.len(),
            Paint::Vector(crate::model::Vector::Image { pixels, .. }) => pixels.data().len(),
            Paint::Gpu(draw) => {
                draw.source.len()
                    + draw.vertices.len() * 16
                    + draw.texture.as_ref().map_or(0, |(_, bytes)| bytes.len())
            }
            _ => 0,
        })
        .sum()
}

pub struct Session {
    pub(crate) window: Window,
    root: Id,
    ids: HashMap<Identity, Id>,
    retained: Retained,
    draft: Draft,
    pass: Pass,
    current: Option<Event>,
    delivered: bool,
}

impl Session {
    /// A display-free host using the same passes, layout and scene generation.
    pub fn headless(width: f32, height: f32) -> Result<Self> {
        Self::new(Window::new(String::new(), width, height, true)?)
    }

    pub(crate) fn new(window: Window) -> Result<Self> {
        Ok(Self {
            window,
            root: fresh()?,
            ids: HashMap::new(),
            retained: Retained::default(),
            draft: Draft::default(),
            pass: Pass::Done,
            current: None,
            delivered: false,
        })
    }

    pub(crate) fn next(&mut self) -> Result<bool> {
        if self.pass != Pass::Done {
            return Err("finish the current UI pass before next".into());
        }
        self.window.next()
    }

    pub fn pass(&mut self) -> Result<Pass> {
        // An update may end anywhere, including inside a slot.
        let draft = std::mem::take(&mut self.draft);
        self.current = None;
        self.delivered = false;
        if self.pass == Pass::Build {
            self.pass = Pass::Done;
            let (frame, retained) = draft.finish()?;
            self.ids.retain(|_, id| {
                retained.scopes.contains_key(id) || retained.nodes.contains_key(id)
            });
            self.retained = retained;
            self.window.commit(frame)?;
            self.current = self.next_event();
            if self.current.is_none() {
                return Ok(Pass::Done);
            }
        } else if self.pass == Pass::Done {
            self.current = self.next_event();
        }
        self.pass = if self.current.is_some() {
            Pass::Update
        } else {
            Pass::Build
        };
        self.draft.enter(self.root, None)?;
        Ok(self.pass)
    }

    fn next_event(&mut self) -> Option<Event> {
        while let Some(event) = self.window.pop_event() {
            if self.retained.nodes.contains_key(&event.node) {
                return Some(event);
            }
        }
        None
    }

    /// Last scene produced by commit/tick. Reading it does not draw a frame.
    pub fn scene(&self) -> Option<&crate::scene::Scene> {
        self.window.scene()
    }

    fn intern(&mut self, key: Identity) -> Result<Id> {
        if let Some(&id) = self.ids.get(&key) {
            return Ok(id);
        }
        if self.ids.len() >= 2 * (MAX_NODES + MAX_SCOPES) {
            return Err("too many different UI identities before commit".into());
        }
        let id = fresh()?;
        self.ids.insert(key, id);
        Ok(id)
    }

    pub fn scope(&self) -> Result<Id> {
        self.draft
            .stack
            .last()
            .map(|s| s.id)
            .ok_or_else(|| "no active UI pass".into())
    }

    fn writable(&self) -> Result<Id> {
        let id = self.scope()?;
        if self.draft.stack.last().unwrap().reused {
            return Err("cannot add contents to a reused UI scope".into());
        }
        Ok(id)
    }

    pub fn alive(&self, id: Id) -> bool {
        self.retained.scopes.contains_key(&id)
    }

    pub fn reuse(&mut self) -> Result<bool> {
        let scope = self.writable()?;
        if self.pass == Pass::Update {
            return Ok(false);
        }
        self.draft.reuse(&self.retained, scope)
    }

    pub fn push(&mut self, site: u64, key: u64) -> Result<()> {
        let id = self.intern(Identity::Scope(self.writable()?, site, key))?;
        self.draft.enter(id, None)
    }

    pub fn pop(&mut self) -> Result<()> {
        self.draft.leave(false)
    }

    pub fn slot(&mut self, site: u64) -> Result<Id> {
        let scope = self.intern(Identity::Slot(self.writable()?, site))?;
        let handle = fresh()?;
        self.draft.enter(scope, Some(handle))?;
        Ok(handle)
    }

    pub fn end_slot(&mut self) -> Result<()> {
        self.draft.leave(true)
    }

    /// Close a lazy row's slot. Place a single child directly; leave other
    /// closed slots for the grouping column to consume.
    pub fn end_row(&mut self) -> Result<bool> {
        let slot = self
            .draft
            .stack
            .last()
            .and_then(|s| s.slot)
            .ok_or("no open lazy row slot")?;
        let single = self
            .draft
            .outputs
            .last()
            .is_some_and(|nodes| nodes.len() == 1);
        self.end_slot()?;
        if single {
            self.place(slot)?;
        }
        Ok(single)
    }

    pub fn place(&mut self, slot: Id) -> Result<()> {
        self.writable()?;
        self.draft.place(slot)
    }

    pub fn rows(&mut self, site: u64, count: u64, height: f64) -> Result<(u64, u64)> {
        validate_rows(count, height)?;
        let id = self.intern(Identity::Node(self.writable()?, site))?;
        Ok(self.window.tree.visible_rows(id, count, height as f32))
    }

    pub fn node(&mut self, site: u64, mut node: NodeSpec, content: Id) -> Result<Id> {
        let id = self.intern(Identity::Node(self.writable()?, site))?;
        if self
            .retained
            .nodes
            .get(&id)
            .is_some_and(|old| old.kind != node.kind)
        {
            return Err("UI node kind changed at the same site; use a distinct site or key".into());
        }
        node.id = id;
        self.draft.append(node, content)?;
        Ok(id)
    }

    fn index(&self, id: Id) -> Result<usize> {
        self.draft
            .indices
            .get(&id)
            .copied()
            .ok_or_else(|| "unknown or stale UI node".into())
    }

    pub fn paint(&mut self, id: Id, items: Vec<Paint>) -> Result<()> {
        self.writable()?;
        let index = self.index(id)?;
        if self.draft.nodes[index].kind != Kind::Canvas {
            return Err("paint requires a Canvas node".into());
        }
        let old = &self.draft.nodes[index].paint;
        let text = self.draft.text_bytes - paint_text(old) + paint_text(&items);
        let count = self.draft.paint_count - old.len() + items.len();
        if text > MAX_FRAME_TEXT || count > MAX_PAINT {
            return Err("UI paint exceeds the pass text or command limit".into());
        }
        self.draft.text_bytes = text;
        self.draft.paint_count = count;
        self.draft.nodes[index].paint = items.into();
        Ok(())
    }

    pub fn event(&mut self, id: Id) -> Result<Option<&EventKind>> {
        self.index(id)?;
        if !self.delivered
            && let Some(event) = &self.current
            && event.node == id
        {
            self.delivered = true;
            return Ok(Some(&event.kind));
        }
        Ok(None)
    }

    pub fn has_node(&self, id: Id) -> bool {
        self.retained.nodes.contains_key(&id)
    }

    pub(crate) fn text_target(&self, id: Id) -> bool {
        self.retained
            .nodes
            .get(&id)
            .is_some_and(|n| n.kind == Kind::Input && n.flags.focus && !n.flags.disabled)
    }

    pub(crate) fn focus_target(&self, id: Id) -> bool {
        self.retained
            .nodes
            .get(&id)
            .is_some_and(|n| n.flags.focus && !n.flags.disabled)
    }
}

pub(crate) fn validate_rows(count: u64, height: f64) -> Result<()> {
    if count > u32::MAX as u64 || !(1.0..=1_000_000.0).contains(&height) {
        return Err("invalid lazy list count or row height".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Flags, Role};

    fn session() -> Session {
        Session::headless(640., 400.).unwrap()
    }

    fn button() -> NodeSpec {
        NodeSpec {
            id: 0,
            kind: Kind::Text,
            role: Role::Button,
            flags: Flags {
                focus: true,
                click: true,
                ..Flags::default()
            },
            level: 0,
            text: "Click".into(),
            label: "".into(),
            hint: "".into(),
            description: "".into(),
            style: Default::default(),
            range: Default::default(),
            paint: Default::default(),
            children: Vec::new(),
        }
    }

    fn keyed(s: &mut Session, key: u64) -> (Id, Id) {
        s.push(3, key).unwrap();
        let scope = s.scope().unwrap();
        let node = s.node(4, button(), 0).unwrap();
        s.pop().unwrap();
        (scope, node)
    }

    #[test]
    fn insert_reorder_remove_and_reinsert() {
        let mut s = session();
        assert_eq!(s.pass().unwrap(), Pass::Build);
        let a = keyed(&mut s, u64::MAX);
        let b = keyed(&mut s, 0);
        assert_ne!(a, b);
        assert!(!s.alive(a.0));
        assert_eq!(s.pass().unwrap(), Pass::Done);
        assert_eq!(s.pass().unwrap(), Pass::Build);
        assert_eq!(keyed(&mut s, 0), b);
        let c = keyed(&mut s, 100);
        assert_eq!(keyed(&mut s, u64::MAX), a);
        assert_eq!(
            s.push(3, 0).unwrap_err(),
            "duplicate UI scope: use a distinct key for each row"
        );
        s.pass().unwrap();
        s.pass().unwrap();
        assert_eq!(keyed(&mut s, 100), c);
        assert!(s.alive(a.0));
        s.pass().unwrap();
        assert!(!s.alive(a.0));
        assert!(!s.has_node(b.1));
        assert_eq!(s.ids.len(), 2);
        s.pass().unwrap();
        let anew = keyed(&mut s, u64::MAX);
        assert_ne!(a.0, anew.0);
        assert_ne!(a.1, anew.1);
    }

    #[test]
    fn discard_unplaced_nodes_and_reject_bad_slot_handles() {
        let mut s = session();
        s.pass().unwrap();
        let slot = s.slot(1).unwrap();
        let unavailable = "UI slot is open, stale, or already placed";
        assert_eq!(s.place(slot).unwrap_err(), unavailable);
        assert_eq!(s.node(1, button(), slot).unwrap_err(), unavailable);
        assert_eq!(s.pop().unwrap_err(), "unbalanced UI scope or slot");
        let visible = s.node(2, button(), 0).unwrap();
        s.end_slot().unwrap();
        s.place(slot).unwrap();
        assert_eq!(s.place(slot).unwrap_err(), unavailable);
        let lost = s.slot(2).unwrap();
        let hidden = s.node(2, button(), 0).unwrap();
        s.end_slot().unwrap();
        s.pass().unwrap();
        assert!(s.has_node(visible));
        assert!(!s.has_node(hidden));
        s.pass().unwrap();
        let next = s.slot(2).unwrap();
        s.end_slot().unwrap();
        assert_ne!(next, lost);
        assert_eq!(s.place(lost).unwrap_err(), unavailable);
        s.place(next).unwrap();
    }

    #[test]
    fn saved_state_follows_forwarded_slot_placement() {
        let mut s = session();
        let draw = |s: &mut Session, visible| {
            assert_eq!(s.pass().unwrap(), Pass::Build);
            let child = s.slot(1).unwrap();
            let field = keyed(s, 1);
            s.end_slot().unwrap();
            let relay = s.slot(2).unwrap();
            s.place(child).unwrap();
            s.end_slot().unwrap();
            let gate = s.slot(3).unwrap();
            s.node(1, button(), relay).unwrap();
            s.end_slot().unwrap();
            if visible {
                s.place(gate).unwrap();
            }
            let placed = s.slot(4).unwrap();
            s.push(1, 0).unwrap();
            let empty = s.scope().unwrap();
            s.pop().unwrap();
            s.end_slot().unwrap();
            s.place(placed).unwrap();
            assert_eq!(s.pass().unwrap(), Pass::Done);
            assert!(s.alive(empty));
            field
        };
        let old = draw(&mut s, true);
        assert_eq!(draw(&mut s, false), old);
        assert!(!s.alive(old.0));
        assert_ne!(draw(&mut s, true).0, old.0);
    }

    #[test]
    fn reused_subtree_remaps_indices_and_keeps_empty_scopes() {
        let mut s = session();
        s.pass().unwrap();
        s.push(1, 0).unwrap();
        assert!(!s.reuse().unwrap());
        let slot = s.slot(1).unwrap();
        s.push(3, 8).unwrap();
        let empty = s.scope().unwrap();
        s.pop().unwrap();
        let child = s.node(4, button(), 0).unwrap();
        s.end_slot().unwrap();
        let mut parent = button();
        parent.kind = Kind::Column;
        let container = s.node(1, parent, slot).unwrap();
        s.pop().unwrap();
        s.pass().unwrap();
        for _ in 0..2 {
            s.pass().unwrap();
            s.node(2, button(), 0).unwrap();
            s.push(1, 0).unwrap();
            assert!(s.reuse().unwrap());
            assert_eq!(
                s.reuse().unwrap_err(),
                "cannot add contents to a reused UI scope"
            );
            assert_eq!(s.draft.nodes[2].children, [1]);
            assert_eq!(s.draft.nodes[1].id, child);
            assert_eq!(s.draft.nodes[2].id, container);
            s.pop().unwrap();
            s.pass().unwrap();
            assert!(s.alive(empty));
        }
    }

    #[test]
    fn each_event_has_one_target_and_allows_early_return() {
        let mut s = session();
        assert!(s.next().unwrap());
        s.pass().unwrap();
        let slot = s.slot(1).unwrap();
        let a = keyed(&mut s, 1).1;
        let b = keyed(&mut s, 2).1;
        s.end_slot().unwrap();
        s.place(slot).unwrap();
        s.pass().unwrap();
        let click = |node| Event {
            node,
            kind: EventKind::Click,
        };
        for id in [b, a, b] {
            s.window.enqueue(click(id)).unwrap();
        }
        let mut pass = s.pass().unwrap();
        for target in [b, a, b] {
            assert_eq!(pass, Pass::Update);
            s.slot(1).unwrap();
            assert!(!s.reuse().unwrap());
            for key in [1, 2] {
                s.push(3, key).unwrap();
                let id = s.node(4, button(), 0).unwrap();
                if id == target {
                    assert_eq!(s.event(id).unwrap(), Some(&EventKind::Click));
                    assert_eq!(s.event(id).unwrap(), None);
                    break;
                }
                assert_eq!(s.event(id).unwrap(), None);
                s.pop().unwrap();
            }
            assert_eq!(s.pass().unwrap(), Pass::Build);
            assert!(s.reuse().unwrap());
            assert_eq!(s.event(a).unwrap(), None);
            pass = s.pass().unwrap();
        }
        assert_eq!(pass, Pass::Done);
        assert_eq!(s.pass().unwrap(), Pass::Build);
        s.window.enqueue(click(b)).unwrap();
        assert_eq!(s.pass().unwrap(), Pass::Done);
        assert_eq!(s.pass().unwrap(), Pass::Build);
    }

    #[test]
    fn build_between_events_drops_removed_target_and_rejects_changed_kind() {
        let mut s = session();
        s.pass().unwrap();
        let a = keyed(&mut s, 1);
        let b = keyed(&mut s, 2);
        s.pass().unwrap();
        for node in [a.1, b.1] {
            s.window
                .enqueue(Event {
                    node,
                    kind: EventKind::Click,
                })
                .unwrap();
        }
        assert_eq!(s.pass().unwrap(), Pass::Update);
        s.push(3, 1).unwrap();
        let mut changed = button();
        changed.kind = Kind::Input;
        assert_eq!(
            s.node(4, changed, 0).unwrap_err(),
            "UI node kind changed at the same site; use a distinct site or key"
        );
        assert_eq!(s.node(4, button(), 0).unwrap(), a.1);
        assert_eq!(s.event(a.1).unwrap(), Some(&EventKind::Click));
        assert_eq!(s.pass().unwrap(), Pass::Build);
        assert_eq!(keyed(&mut s, 1), a);
        assert_eq!(s.pass().unwrap(), Pass::Done);
        assert!(s.alive(a.0));
        assert!(!s.alive(b.0));
        assert_eq!(s.pass().unwrap(), Pass::Build);
    }

    #[test]
    fn reject_unbalanced_build_and_deep_slot_chain_without_recursing() {
        let mut s = session();
        s.pass().unwrap();
        for _ in 0..MAX_DEPTH {
            s.push(1, 0).unwrap();
        }
        assert_eq!(s.push(1, 0).unwrap_err(), "UI scope depth exceeds 128");
        assert_eq!(
            s.pass().unwrap_err(),
            "unclosed UI scope or slot at end of build"
        );
        s.pass().unwrap();
        let mut previous = 0;
        for i in 0..=MAX_DEPTH as u64 {
            let slot = s.slot(i).unwrap();
            s.node(1, button(), previous).unwrap();
            s.end_slot().unwrap();
            previous = slot;
        }
        s.place(previous).unwrap();
        assert_eq!(s.pass().unwrap_err(), "UI tree depth exceeds 128");
    }

    #[test]
    fn protocol_errors_leave_the_last_committed_frame_available() {
        let mut s = session();
        assert_eq!(s.node(1, button(), 0).unwrap_err(), "no active UI pass");
        assert_eq!(s.pass().unwrap(), Pass::Build);
        assert_eq!(
            s.next().unwrap_err(),
            "finish the current UI pass before next"
        );
        assert_eq!(s.end_row().unwrap_err(), "no open lazy row slot");
        let id = s.node(1, button(), 0).unwrap();
        assert_eq!(
            s.node(1, button(), 0).unwrap_err(),
            "duplicate UI node: use a distinct key for each row"
        );
        assert_eq!(
            s.paint(id, vec![]).unwrap_err(),
            "paint requires a Canvas node"
        );
        assert_eq!(s.pass().unwrap(), Pass::Done);
        assert!(s.scene().is_some());
        assert_eq!(s.pass().unwrap(), Pass::Build);
        assert_eq!(s.event(id).unwrap_err(), "unknown or stale UI node");
        assert_eq!(s.node(1, button(), 0).unwrap(), id);
        assert_eq!(
            s.reuse().unwrap_err(),
            "reuse must be the first operation in a UI scope"
        );
        s.slot(2).unwrap();
        assert_eq!(
            s.pass().unwrap_err(),
            "unclosed UI scope or slot at end of build"
        );
        assert!(s.has_node(id));
        assert_eq!(s.pass().unwrap(), Pass::Build);
        assert!(s.reuse().unwrap());
        assert_eq!(s.pass().unwrap(), Pass::Done);
        assert!(s.has_node(id));
    }

    #[test]
    fn lazy_rows_are_rebuilt_and_group_only_multiple_children() {
        let mut s = session();
        for _ in 0..2 {
            assert_eq!(s.pass().unwrap(), Pass::Build);
            assert!(!s.reuse().unwrap());
            for (count, height) in [(u64::from(u32::MAX) + 1, 10.0), (2, f64::NAN), (2, 0.5)] {
                assert_eq!(
                    s.rows(1, count, height).unwrap_err(),
                    "invalid lazy list count or row height"
                );
            }
            assert_eq!(s.rows(1, 2, 20.0).unwrap(), (0, 2));
            let contents = s.slot(10).unwrap();
            s.slot(0).unwrap();
            let first = s.node(2, button(), 0).unwrap();
            assert!(s.end_row().unwrap());
            let row = s.slot(1).unwrap();
            s.node(2, button(), 0).unwrap();
            s.node(3, button(), 0).unwrap();
            assert!(!s.end_row().unwrap());
            let group = NodeSpec {
                kind: Kind::Column,
                ..button()
            };
            let second = s.node(4, group, row).unwrap();
            s.end_slot().unwrap();
            let lazy = NodeSpec {
                kind: Kind::Lazy,
                role: Role::List,
                range: crate::model::Range {
                    value: 2.0,
                    minimum: 0.0,
                    maximum: 2.0,
                    step: 20.0,
                },
                ..button()
            };
            s.node(1, lazy, contents).unwrap();
            assert_eq!(s.pass().unwrap(), Pass::Done);
            let rows: Vec<_> = s
                .window
                .tree
                .accessible()
                .into_iter()
                .filter_map(|item| Some((item.id, item.row?)))
                .collect();
            assert_eq!(rows, [(first, 0), (second, 1)]);
        }
    }

    #[test]
    fn cached_contents_do_not_capture_slots_from_another_scope_or_pass() {
        let mut s = session();
        for _ in 0..2 {
            assert_eq!(s.pass().unwrap(), Pass::Build);
            let supplied = s.slot(1).unwrap();
            let id = s.node(1, button(), 0).unwrap();
            s.end_slot().unwrap();
            s.push(1, 0).unwrap();
            assert!(!s.reuse().unwrap());
            s.place(supplied).unwrap();
            s.pop().unwrap();
            s.push(2, 0).unwrap();
            assert!(!s.reuse().unwrap());
            s.slot(2).unwrap();
            s.end_slot().unwrap(); // The caller chose not to place this slot.
            s.pop().unwrap();
            assert_eq!(s.pass().unwrap(), Pass::Done);
            assert!(s.has_node(id));
        }
    }

    #[test]
    fn frame_text_and_replacement_paint_share_a_byte_budget() {
        use crate::model::{Color, Token};
        let mut s = session();
        s.pass().unwrap();
        let canvas = s
            .node(
                1,
                NodeSpec {
                    kind: Kind::Canvas,
                    text: "".into(),
                    ..button()
                },
                0,
            )
            .unwrap();
        let megabyte: std::sync::Arc<str> = "x".repeat(MAX_TEXT).into();
        let label = NodeSpec {
            text: megabyte.clone(),
            ..button()
        };
        let paint = Paint::Text {
            at: [0.0; 2],
            size: 14.0,
            color: Color::Theme(Token::Text),
            text: "x".into(),
        };
        s.paint(canvas, vec![paint.clone()]).unwrap();
        s.slot(2).unwrap();
        for site in 1..(MAX_FRAME_TEXT / MAX_TEXT) as u64 {
            s.node(site, label.clone(), 0).unwrap();
        }
        s.node(
            30,
            NodeSpec {
                text: megabyte[1..].into(),
                ..button()
            },
            0,
        )
        .unwrap();
        assert_eq!(
            s.node(0, button(), 0).unwrap_err(),
            "UI pass exceeds 16 MiB of text"
        );
        assert_eq!(
            s.paint(canvas, vec![paint.clone(), paint]).unwrap_err(),
            "UI paint exceeds the pass text or command limit"
        );
        s.paint(canvas, vec![]).unwrap();
        s.node(
            0,
            NodeSpec {
                text: "y".into(),
                ..button()
            },
            0,
        )
        .unwrap();
        s.end_slot().unwrap();
        assert_eq!(s.pass().unwrap(), Pass::Done);
        assert!(s.has_node(canvas));
    }

    #[test]
    fn a_reused_drawing_counts_towards_the_new_frames_command_limit() {
        use crate::model::{Color, Token};
        let canvas = || NodeSpec {
            kind: Kind::Canvas,
            ..button()
        };
        let line = Paint::Line {
            from: [0.0; 2],
            to: [1.0; 2],
            width: 1.0,
            color: Color::Theme(Token::Text),
        };
        let mut s = session();
        s.pass().unwrap();
        s.push(1, 0).unwrap();
        let saved = s.node(1, canvas(), 0).unwrap();
        s.paint(saved, vec![line.clone()]).unwrap();
        s.pop().unwrap();
        s.pass().unwrap();
        s.pass().unwrap();
        let drawing = s.node(2, canvas(), 0).unwrap();
        s.paint(drawing, vec![line; MAX_PAINT]).unwrap();
        s.push(1, 0).unwrap();
        assert_eq!(s.reuse().unwrap_err(), "too many UI paint commands");
        s.paint(drawing, vec![]).unwrap();
        assert!(s.reuse().unwrap());
        s.pop().unwrap();
        assert_eq!(s.pass().unwrap(), Pass::Done);
        assert!(s.has_node(saved));
    }

    #[test]
    fn limits_include_unplaced_nodes_and_empty_scopes() {
        let mut s = session();
        s.pass().unwrap();
        s.slot(1).unwrap();
        let label = button();
        for site in 0..MAX_NODES as u64 {
            s.node(site, label.clone(), 0).unwrap();
        }
        assert_eq!(
            s.node(MAX_NODES as u64, label, 0).unwrap_err(),
            "UI pass exceeds 65536 nodes"
        );
        s.end_slot().unwrap();
        assert_eq!(s.pass().unwrap(), Pass::Done);
        s.pass().unwrap();
        for key in 1..MAX_SCOPES as u64 {
            s.push(1, key).unwrap();
            s.pop().unwrap();
        }
        assert_eq!(
            s.push(1, MAX_SCOPES as u64).unwrap_err(),
            "too many UI scopes in one pass"
        );
        assert_eq!(s.pass().unwrap(), Pass::Done);
    }

    #[test]
    fn speculative_row_queries_release_their_identities_at_commit() {
        let mut s = session();
        s.pass().unwrap();
        let limit = (2 * (MAX_NODES + MAX_SCOPES)) as u64;
        for site in 0..limit {
            s.rows(site, 1, 20.0).unwrap();
        }
        assert_eq!(
            s.rows(limit, 1, 20.0).unwrap_err(),
            "too many different UI identities before commit"
        );
        assert_eq!(s.rows(0, 1, 20.0).unwrap(), (0, 1));
        assert_eq!(s.pass().unwrap(), Pass::Done);
        assert_eq!(s.pass().unwrap(), Pass::Build);
        assert_eq!(s.rows(limit, 1, 20.0).unwrap(), (0, 1));
    }
}

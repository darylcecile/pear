//! Keyboard focus, Tab order and the caret.
use super::Tree;
use super::node::Node;
use super::place::{CARET, text_origin};
use super::scroll::intersect;
use crate::model::{Event, EventKind, Id};
use crate::scene::Rect;
use std::time::Duration;

const BLINK: Duration = Duration::from_millis(530);
/// The caret stops after this many changes without input, to let the window sleep.
const BLINKS: u32 = 20;

#[derive(Debug)]
pub(super) struct Focus {
    pub id: Option<Id>,
    /// Shows the ring. A pointer click hides it.
    pub ring: bool,
    /// The window has the keyboard.
    pub active: bool,
    /// The caret is in the visible part of its blink.
    pub caret: bool,
    /// Scroll the caret into view when the text next gets its place.
    pub follow: bool,
    /// Where Tab continues after the focused node went away.
    from: usize,
    /// When the caret started to blink. `None` restarts it at the next tick.
    since: Option<Duration>,
}

impl Default for Focus {
    fn default() -> Self {
        Self {
            id: None,
            ring: false,
            active: true,
            caret: true,
            follow: false,
            from: 0,
            since: None,
        }
    }
}

impl Tree {
    /// The node that receives keys.
    pub fn focused(&self) -> Option<Id> {
        self.focused_index().map(|index| self.nodes[index].spec.id)
    }

    pub(super) fn focused_index(&self) -> Option<usize> {
        let index = self.find(self.focus.id?)?;
        self.can_focus(index).then_some(index)
    }

    pub(super) fn focused_field(&self) -> Option<usize> {
        self.focused_index()
            .filter(|index| self.nodes[*index].is_field())
    }

    /// A list with nothing to focus takes focus itself, so the keyboard can scroll it.
    pub(super) fn can_focus(&self, index: usize) -> bool {
        let node = &self.nodes[index];
        let inside = &self.nodes[index + 1..node.end];
        node.focusable() || index > 0 && node.scrolls() && !inside.iter().any(Node::focusable)
    }

    pub(super) fn set_focus(&mut self, id: Id, ring: bool) {
        self.restart_caret();
        self.recolor();
        self.focus.ring = ring;
        if self.focus.id != Some(id) {
            self.end_composition();
            self.focus.id = Some(id);
        }
    }

    fn end_composition(&mut self) {
        if let Some(index) = self.focused_field() {
            self.edit(index, |editor, _| editor.compose(None));
        }
    }

    pub(super) fn focus_by_id(&mut self, id: Id) {
        if self.find(id).is_some_and(|index| self.can_focus(index)) {
            self.set_focus(id, true);
            self.reveal(id);
        }
    }

    /// `ids` starts with the focused node and continues in the old reading order.
    pub(super) fn keep_focus(&mut self, ids: &[Id]) {
        let next = ids.iter().find_map(|id| self.find(*id));
        let next = next.unwrap_or(self.nodes.len());
        if self.nodes.get(next).map(|node| node.spec.id) != self.focus.id {
            self.focus.id = None;
            self.focus.from = next;
        }
    }

    pub(super) fn tab(&mut self, back: bool) {
        let count = self.nodes.len();
        // Counts from the node after the focused one, or from the gap that it left.
        let start = match self.focus.id.and_then(|id| self.find(id)) {
            Some(index) => index + usize::from(!back),
            None => self.focus.from,
        };
        let mut order = (0..count).map(|step| match back {
            true => (start + 2 * count - 1 - step) % count,
            false => (start + step) % count,
        });
        let Some(index) = order.find(|index| self.can_focus(*index)) else {
            return;
        };
        let id = self.nodes[index].spec.id;
        self.set_focus(id, true);
        self.reveal(id);
        if self.nodes[index].is_field() {
            self.edit(index, |editor, layout| {
                editor.select_all(layout);
                false
            });
        }
    }

    pub(super) fn click(&mut self, id: Id, events: &mut Vec<Event>) {
        let Some(index) = self.find(id) else {
            return;
        };
        if self.nodes[index].focusable() {
            self.set_focus(id, false);
        }
        if self.nodes[index].clickable() {
            events.push(self.event(index, EventKind::Click));
        }
    }

    pub(super) fn set_active(&mut self, active: bool) {
        if self.focus.active == active {
            return;
        }
        self.focus.active = active;
        self.restart_caret();
        self.recolor();
        if !active {
            self.cancel_press();
            self.end_composition();
        }
    }

    pub(super) fn restart_caret(&mut self) {
        self.focus.since = None;
    }

    /// Blinks the caret. Returns the time until it changes.
    pub(super) fn update_caret(&mut self) -> Option<Duration> {
        let since = *self.focus.since.get_or_insert(self.now);
        let steps = self.now.saturating_sub(since).as_millis() / BLINK.as_millis();
        let steps = u32::try_from(steps).unwrap_or(BLINKS);
        let blinks =
            self.focus.active && !self.still && steps < BLINKS && self.focused_field().is_some();
        let on = !blinks || steps.is_multiple_of(2);
        if on != self.focus.caret {
            self.focus.caret = on;
            self.dirty.paint = true;
        }
        blinks.then(|| (since + BLINK * (steps + 1)).saturating_sub(self.now))
    }

    /// Caret bounds in logical pixels, for the input method window.
    pub fn caret(&self) -> Option<Rect> {
        let node = &self.nodes[self.focused_field()?];
        let caret = intersect(caret_rect(node, self.scale)?, node.rect);
        Some(Rect { w: CARET, ..caret })
    }
}

/// The caret in logical pixels, before clipping.
pub(super) fn caret_rect(node: &Node, scale: f32) -> Option<Rect> {
    let (editor, layout) = (node.editor.as_ref()?, node.block.layout()?);
    let caret = editor.selection().focus().geometry(layout, CARET * scale);
    let [x, y] = text_origin(node, scale);
    Some(Rect {
        // Between two characters, and not on the second one.
        x: (x + caret.x0 as f32) / scale - CARET / 2.0,
        y: (y + caret.y0 as f32) / scale,
        w: CARET,
        h: caret.height() as f32 / scale,
    })
}

//! Keys and text editing.
use super::Tree;
use super::edit::{Delete, Editor, Move};
use super::node::Node;
use super::scroll::{Axis, contains};
use crate::model::{Event, EventKind, Id, Key};
use parley::Layout;

const MAC: bool = cfg!(target_os = "macos");
/// How far one arrow key press scrolls.
const LINE: f64 = 40.0;

#[derive(Clone, Copy, Debug)]
pub(super) struct Press {
    pub key: Key,
    pub shift: bool,
    pub command: bool,
}

impl Tree {
    pub(crate) fn pending_edits(&mut self, id: Id) -> Option<&mut usize> {
        let index = self.find(id)?;
        Some(&mut self.nodes[index].editor.as_mut()?.pending)
    }

    pub(crate) fn composing(&self) -> bool {
        self.focused_field()
            .and_then(|index| self.nodes[index].editor.as_deref())
            .is_some_and(Editor::composing)
    }

    pub(crate) fn ime_target(&self) -> Option<Id> {
        let index = self.focused_field()?;
        self.focus.active.then_some(self.nodes[index].spec.id)
    }

    pub(super) fn key(&mut self, press: Press, events: &mut Vec<Event>) {
        self.restart_caret();
        match press.key {
            Key::Tab if !press.command => self.tab(press.shift),
            Key::Tab => {}
            Key::Escape => self.cancel_press(),
            _ if self.focused_key(press, events) => {}
            _ => self.scroll_key(press),
        }
    }

    /// Returns false for a key that the focused node does not use.
    fn focused_key(&mut self, press: Press, events: &mut Vec<Event>) -> bool {
        let Some(index) = self.focused_index() else {
            return false;
        };
        let node = &self.nodes[index];
        if node.is_field() {
            return self.field_key(index, press, events);
        }
        if node.draggable() && node.has_range() {
            return self.range_key(index, press.key, events);
        }
        let clicks = matches!(press.key, Key::Enter | Key::Space) && node.clickable();
        if clicks {
            self.show_ring();
            events.push(self.event(index, EventKind::Click));
        }
        clicks
    }

    fn show_ring(&mut self) {
        if !self.focus.ring {
            self.focus.ring = true;
            self.recolor();
        }
    }

    fn range_key(&mut self, index: usize, key: Key, events: &mut Vec<Event>) -> bool {
        let range = self.nodes[index].spec.range;
        let step = match range.step > 0.0 {
            true => range.step,
            false => (range.maximum - range.minimum) / 100.0,
        };
        let value = match key {
            Key::Left | Key::Down => range.value - step,
            Key::Right | Key::Up => range.value + step,
            Key::PageDown => range.value - 10.0 * step,
            Key::PageUp => range.value + 10.0 * step,
            Key::Home => range.minimum,
            Key::End => range.maximum,
            _ => return false,
        };
        self.show_ring();
        self.set_value(index, value, events);
        true
    }

    fn scroll_key(&mut self, press: Press) {
        let axis = match press.key {
            Key::Left | Key::Right => Axis::X,
            _ => Axis::Y,
        };
        let start = self.focused_index();
        let mut index = start.unwrap_or_else(|| self.scroll_target(axis));
        while index > 0 && !self.nodes[index].scrolls_on(axis) {
            index = self.nodes[index].parent;
        }
        let page = (f64::from(self.nodes[index].rect.h) - LINE).max(LINE);
        let far = f64::MAX;
        let delta = match press.key {
            Key::Up if press.command => [0.0, -far],
            Key::Down if press.command => [0.0, far],
            Key::Up => [0.0, -LINE],
            Key::Down => [0.0, LINE],
            Key::Left => [-LINE, 0.0],
            Key::Right => [LINE, 0.0],
            Key::PageUp => [0.0, -page],
            Key::PageDown => [0.0, page],
            Key::Space if press.shift => [0.0, -page],
            Key::Space => [0.0, page],
            Key::Home => [0.0, -far],
            Key::End => [0.0, far],
            _ => return,
        };
        self.scroll_from(index, delta);
    }

    /// The box to scroll without a focused node: under the pointer, or the largest one.
    fn scroll_target(&self, axis: Axis) -> usize {
        let area = |index: &usize| self.nodes[*index].rect.w * self.nodes[*index].rect.h;
        let boxes = (0..self.nodes.len()).filter(|index| self.nodes[*index].scrolls_on(axis));
        let under = self.pointer.at.and_then(|at| {
            let mut boxes = boxes.clone().rev();
            boxes.find(|index| contains(self.nodes[*index].rect, at))
        });
        under
            .or_else(|| boxes.max_by(|a, b| area(a).total_cmp(&area(b))))
            .unwrap_or(0)
    }

    /// Returns false for a key that the input does not use.
    fn field_key(&mut self, index: usize, press: Press, events: &mut Vec<Event>) -> bool {
        let node = &self.nodes[index];
        let multiline = node.spec.flags.multiline;
        // The input method owns the keys until it ends the composition.
        if node
            .editor
            .as_ref()
            .is_some_and(|editor| editor.composing())
        {
            return true;
        }
        if let Some(to) = movement(press, node) {
            self.change_selection(index, |editor, layout| editor.go(layout, to, press.shift));
            return true;
        }
        if let Some(delete) = deletion(press) {
            self.edit_value(index, events, |editor, layout| {
                editor.delete(layout, delete)
            });
            return true;
        }
        match press.key {
            Key::Enter if multiline && !press.command => {
                self.edit_value(index, events, |editor, _| editor.insert("\n"));
            }
            Key::Enter => events.push(self.event(index, EventKind::Submit)),
            Key::Space => self.edit_value(index, events, |editor, _| editor.insert(" ")),
            Key::SelectAll => self.change_selection(index, Editor::select_all),
            Key::Copy => drop(self.copy(index)),
            Key::Cut if self.copy(index) => self.edit_value(index, events, |editor, layout| {
                editor.delete(layout, Delete::Backward)
            }),
            Key::PageUp | Key::PageDown => return false,
            _ => {}
        }
        true
    }

    /// Returns false if there is nothing to copy.
    fn copy(&mut self, index: usize) -> bool {
        let editor = self.nodes[index].editor.as_ref();
        let text = editor.and_then(|editor| editor.copy());
        let copied = text.is_some();
        if copied {
            self.copied = text;
        }
        copied
    }

    pub(super) fn type_text(&mut self, text: &str, events: &mut Vec<Event>) {
        if let Some(index) = self.focused_field() {
            self.edit_value(index, events, |editor, _| editor.insert(text));
        }
    }

    pub(super) fn compose(&mut self, text: Option<String>, _events: &mut Vec<Event>) {
        if let Some(index) = self.focused_field() {
            self.edit(index, |editor, _| editor.compose(text));
        }
    }

    pub(super) fn replace_text(&mut self, id: Id, text: &str, events: &mut Vec<Event>) {
        if let Some(index) = self.enabled_field(id) {
            self.edit_value(index, events, |editor, _| editor.replace(text));
        }
    }

    fn enabled_field(&self, id: Id) -> Option<usize> {
        self.find(id)
            .filter(|index| self.nodes[*index].is_field() && self.nodes[*index].enabled())
    }

    pub(super) fn select_text(&mut self, id: Id, anchor: usize, focus: usize) {
        if let Some(index) = self.enabled_field(id) {
            self.change_selection(index, |editor, layout| {
                editor.select_range(layout, anchor, focus);
            });
        }
    }

    pub(super) fn change_selection(
        &mut self,
        index: usize,
        change: impl FnOnce(&mut Editor, &Layout<()>),
    ) {
        self.edit(index, |editor, layout| {
            change(editor, layout);
            false
        });
    }

    /// Edits, and reports a new value to Pear.
    fn edit_value(
        &mut self,
        index: usize,
        events: &mut Vec<Event>,
        change: impl FnOnce(&mut Editor, &Layout<()>) -> bool,
    ) {
        if self.edit(index, change) {
            self.forget_clicks();
            let editor = self.nodes[index].editor.as_ref();
            let value = editor.map_or("", |editor| editor.value()).to_owned();
            events.push(self.event(index, EventKind::Text(value)));
        }
    }

    /// Changes the text or the selection, and keeps the layout in step with it.
    pub(super) fn edit(
        &mut self,
        index: usize,
        change: impl FnOnce(&mut Editor, &Layout<()>) -> bool,
    ) -> bool {
        let node = &mut self.nodes[index];
        let (Some(editor), Some(layout)) = (&mut node.editor, node.block.layout()) else {
            return false;
        };
        let changed = change(editor, layout);
        self.focus.follow |= self.focus.id == Some(node.spec.id);
        self.set_text(index);
        self.fit_text(index);
        self.restart_caret();
        self.dirty.paint = true;
        changed
    }
}

fn movement(press: Press, node: &Node) -> Option<Move> {
    let Press { key, command, .. } = press;
    let multiline = node.spec.flags.multiline;
    let page = (node.inner().h / node.metrics.font.line).max(1.0) as isize;
    Some(match key {
        Key::Left if command && MAC => Move::LineStart,
        Key::Right if command && MAC => Move::LineEnd,
        Key::Left if command => Move::WordLeft,
        Key::Right if command => Move::WordRight,
        Key::Left => Move::Left,
        Key::Right => Move::Right,
        Key::WordLeft => Move::WordLeft,
        Key::WordRight => Move::WordRight,
        Key::Up if command || !multiline => Move::Start,
        Key::Down if command || !multiline => Move::End,
        Key::Up => Move::Lines(-1),
        Key::Down => Move::Lines(1),
        Key::PageUp if multiline => Move::Lines(-page),
        Key::PageDown if multiline => Move::Lines(page),
        Key::Home if command => Move::Start,
        Key::End if command => Move::End,
        Key::Home => Move::LineStart,
        Key::End => Move::LineEnd,
        _ => return None,
    })
}

fn deletion(press: Press) -> Option<Delete> {
    Some(match press.key {
        Key::Backspace if press.command && MAC => Delete::LineBackward,
        Key::Backspace if press.command => Delete::WordBackward,
        Key::Delete if press.command => Delete::WordForward,
        Key::Backspace => Delete::Backward,
        Key::Delete => Delete::Forward,
        Key::WordBackspace => Delete::WordBackward,
        Key::WordDelete => Delete::WordForward,
        _ => return None,
    })
}

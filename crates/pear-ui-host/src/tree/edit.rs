//! The text, selection and composition of one input.
//!
//! The layout shows `display`: the value with the composed text in it, or one bullet for each
//! character of a password. Selections use display indexes; edits use value indexes.
use crate::model::NodeSpec;
use parley::editing::{Cursor, Selection};
use parley::{Affinity, Layout};
use std::ops::Range;
use std::sync::Arc;

const BULLET: char = '•';

/// What one deletion removes when nothing is selected.
#[derive(Clone, Copy, Debug)]
pub(super) enum Delete {
    Backward,
    Forward,
    WordBackward,
    WordForward,
    LineBackward,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Move {
    Left,
    Right,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    Start,
    End,
    /// A number of lines, down if positive.
    Lines(isize),
}

pub(super) struct Editor {
    value: String,
    display: Arc<str>,
    /// The value index and the text of a composition in progress.
    composed: Option<(usize, String)>,
    /// The display range of the composition.
    underline: Range<usize>,
    selection: Selection,
    /// A display index for the caret, until the changed text has a layout.
    moved: Option<usize>,
    password: bool,
    multiline: bool,
}

impl Editor {
    pub fn new(spec: &NodeSpec) -> Self {
        let mut editor = Self {
            value: spec.text.to_string(),
            display: "".into(),
            composed: None,
            underline: 0..0,
            selection: Selection::default(),
            moved: None,
            password: spec.flags.password,
            multiline: spec.flags.multiline,
        };
        editor.show(editor.value.len());
        editor
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    /// The value for assistive technology: the display, so a password stays bullets.
    pub fn spoken(&self) -> String {
        self.display.to_string()
    }

    pub fn display(&self) -> &Arc<str> {
        &self.display
    }

    pub fn composing(&self) -> bool {
        self.composed.is_some()
    }

    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    pub fn select(&mut self, selection: Selection) {
        self.selection = selection;
    }

    /// Takes the text and the flags of a new build. Text that Pear did not change keeps the caret.
    pub fn adopt(&mut self, spec: &NodeSpec) {
        let flags = (spec.flags.password, spec.flags.multiline);
        if self.value == *spec.text && flags == (self.password, self.multiline) {
            return;
        }
        let caret = match self.caret() {
            caret if caret >= self.value.len() => spec.text.len(),
            caret => caret,
        };
        (self.password, self.multiline) = flags;
        self.value = spec.text.to_string();
        if let Some((at, _)) = &mut self.composed {
            *at = floor_boundary(&self.value, *at);
        }
        self.show(floor_boundary(&self.value, caret));
    }

    /// Call after the layout of `display` changes.
    pub fn refresh(&mut self, layout: &Layout<()>) {
        self.selection = match self.moved.take() {
            Some(index) => Selection::from_byte_index(layout, index, Affinity::Downstream),
            None => self.selection.refresh(layout),
        };
    }

    /// The value index of the caret.
    fn caret(&self) -> usize {
        match &self.composed {
            Some((at, _)) => *at,
            None => self.to_value(self.moved.unwrap_or(self.selection.focus().index())),
        }
    }

    /// The selected part of the value.
    fn selected(&self) -> Range<usize> {
        if self.moved.is_some() || self.composed.is_some() {
            return self.caret()..self.caret();
        }
        let range = self.selection.text_range();
        self.to_value(range.start)..self.to_value(range.end)
    }

    fn to_value(&self, display: usize) -> usize {
        if !self.password {
            return floor_boundary(&self.value, display);
        }
        let mut starts = self.value.char_indices().map(|(at, _)| at);
        starts
            .nth(display / BULLET.len_utf8())
            .unwrap_or(self.value.len())
    }

    /// Rebuilds the display with the caret at the value index `caret`.
    fn show(&mut self, caret: usize) {
        let (at, composed) = match &self.composed {
            Some((at, text)) => (*at, text.as_str()),
            None => (caret, ""),
        };
        let (before, after) = self.value.split_at(at);
        let mask = |text: &str| match self.password {
            true => text.chars().map(|_| BULLET).collect(),
            false => text.to_owned(),
        };
        let mut display = mask(before);
        let start = display.len();
        display += &mask(composed);
        self.underline = start..display.len();
        self.moved = Some(display.len());
        self.display = (display + &mask(after)).into();
    }

    /// Replaces a part of the value and puts the caret after the new text.
    fn splice(&mut self, range: Range<usize>, text: &str) -> bool {
        if range.is_empty() && text.is_empty() {
            return false;
        }
        self.value.replace_range(range.clone(), text);
        self.show(range.start + text.len());
        true
    }

    /// Types text over the selection. Returns true if the value changed.
    pub fn insert(&mut self, text: &str) -> bool {
        self.compose(None);
        let text = self.clean(text);
        !text.is_empty() && self.splice(self.selected(), &text)
    }

    /// Replaces the whole value, for assistive technology.
    pub fn replace(&mut self, text: &str) -> bool {
        self.compose(None);
        let text = self.clean(text);
        text != self.value && self.splice(0..self.value.len(), &text)
    }

    fn clean(&self, text: &str) -> String {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let kept = text.chars().filter_map(|c| match c {
            '\n' | '\t' if self.multiline => Some(c),
            '\n' | '\t' => Some(' '),
            _ => (!c.is_control()).then_some(c),
        });
        kept.collect()
    }

    /// Shows or ends a composition. Returns true if it deleted a selection from the value.
    pub fn compose(&mut self, text: Option<String>) -> bool {
        let Some(text) = text.filter(|text| !text.is_empty()) else {
            if let Some((at, _)) = self.composed.take() {
                self.show(at);
            }
            return false;
        };
        let changed = self.splice(self.selected(), "");
        let at = self.caret();
        self.composed = Some((at, text));
        self.show(at);
        changed
    }

    /// The composed text, for its underline.
    pub fn composition(&self, layout: &Layout<()>) -> Option<Selection> {
        self.composed.as_ref()?;
        let cursor = |index| Cursor::from_byte_index(layout, index, Affinity::Downstream);
        Some(Selection::new(
            cursor(self.underline.start),
            cursor(self.underline.end),
        ))
    }

    /// The selected text. Passwords never leave the input.
    pub fn copy(&self) -> Option<String> {
        let range = self.selected();
        let allowed = !self.password && !range.is_empty();
        allowed.then(|| self.value[range].to_owned())
    }

    /// Display indexes of the fixed end and of the caret.
    pub fn ends(&self) -> (usize, usize) {
        match self.moved {
            Some(index) => (index, index),
            None => (
                self.selection.anchor().index(),
                self.selection.focus().index(),
            ),
        }
    }

    pub fn select_range(&mut self, layout: &Layout<()>, anchor: usize, focus: usize) {
        let cursor = |index| {
            let index = floor_boundary(&self.display, index);
            Cursor::from_byte_index(layout, index, Affinity::Downstream)
        };
        self.selection = Selection::new(cursor(anchor), cursor(focus));
    }

    pub fn select_all(&mut self, layout: &Layout<()>) {
        self.selection = Selection::new(
            Cursor::from_byte_index(layout, 0, Affinity::Downstream),
            Cursor::from_byte_index(layout, self.display.len(), Affinity::Upstream),
        );
    }

    pub fn delete(&mut self, layout: &Layout<()>, delete: Delete) -> bool {
        let selected = self.selected();
        let range = match selected.is_empty() {
            true => self.deletion(layout, delete),
            false => selected,
        };
        self.splice(range, "")
    }

    fn deletion(&self, layout: &Layout<()>, delete: Delete) -> Range<usize> {
        let cursor = self.selection.focus();
        let here = self.caret();
        let back_to = |cursor: Cursor| self.to_value(cursor.index()).min(here)..here;
        match delete {
            Delete::Backward => self.previous(layout, cursor)..here,
            Delete::Forward => {
                let [_, next] = cursor.logical_clusters(layout);
                here..next.map_or(here, |next| self.to_value(next.text_range().end))
            }
            Delete::WordBackward => back_to(cursor.previous_logical_word(layout)),
            Delete::WordForward => {
                let end = self.to_value(cursor.next_logical_word(layout).index());
                here..end.max(here)
            }
            Delete::LineBackward => back_to(self.selection.line_start(layout, false).focus()),
        }
    }

    /// Backspace removes one character, so accents come off one by one, but a whole emoji.
    fn previous(&self, layout: &Layout<()>, cursor: Cursor) -> usize {
        let here = self.caret();
        let [previous, _] = cursor.logical_clusters(layout);
        if let Some(cluster) = previous.filter(|c| c.is_hard_line_break() || c.is_emoji()) {
            return self.to_value(cluster.text_range().start).min(here);
        }
        let last = self.value[..here].char_indices().next_back();
        last.map_or(0, |(at, _)| at)
    }

    pub fn go(&mut self, layout: &Layout<()>, to: Move, extend: bool) {
        let from = &self.selection;
        self.selection = match to {
            Move::Left => from.previous_visual(layout, extend),
            Move::Right => from.next_visual(layout, extend),
            Move::WordLeft => from.previous_visual_word(layout, extend),
            Move::WordRight => from.next_visual_word(layout, extend),
            Move::LineStart => from.line_start(layout, extend),
            Move::LineEnd => from.line_end(layout, extend),
            Move::Start => edge(layout, from, 0, Affinity::Downstream, extend),
            Move::End => edge(layout, from, self.display.len(), Affinity::Upstream, extend),
            Move::Lines(lines) => from.move_lines(layout, lines, extend),
        };
    }
}

fn edge(
    layout: &Layout<()>,
    from: &Selection,
    index: usize,
    affinity: Affinity,
    extend: bool,
) -> Selection {
    let cursor = Cursor::from_byte_index(layout, index, affinity);
    match extend {
        true => from.extend(cursor),
        false => cursor.into(),
    }
}

fn floor_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

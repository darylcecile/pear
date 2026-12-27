//! Clicks, drags, scroll bars and the wheel.
use super::Tree;
use super::controls::travel;
use super::node::Control;
use super::place::text_origin;
use super::scroll::{Axis, Bar, contains, intersect};
use crate::model::{Event, EventKind, Id};
use parley::Selection;
use std::time::Duration;

const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const CLICK_SLOP: f32 = 4.0;

/// What the pointer holds while its button is down.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grip {
    Click,
    Slide,
    Canvas,
    Select,
    Thumb {
        axis: Axis,
        /// The pointer and the scroll offset at the start.
        from: (f32, f64),
        ratio: f64,
    },
}

#[derive(Debug, Default)]
pub(super) struct Pointer {
    pub at: Option<[f32; 2]>,
    /// The front node under the pointer.
    pub over: Option<usize>,
    /// The scroll bar under the pointer.
    pub bar: Option<(usize, Axis)>,
    /// The pointer or the content moved since the last hover test.
    pub moved: bool,
    held: Option<(Id, Grip)>,
    clicks: Clicks,
}

/// Input has no time, so a click counts at the next tick.
#[derive(Debug, Default)]
struct Clicks {
    id: Id,
    at: [f32; 2],
    time: Duration,
    count: u32,
    waiting: bool,
}

impl Pointer {
    pub(super) fn release(&mut self) {
        self.held = None;
    }

    pub fn holds(&self, id: Id) -> bool {
        self.held.is_some_and(|(held, _)| held == id)
    }

    pub fn holds_other(&self, id: Id) -> bool {
        self.held.is_some_and(|(held, _)| held != id)
    }

    pub fn holds_bar(&self, id: Id, axis: Axis) -> bool {
        matches!(self.held, Some((held, Grip::Thumb { axis: a, .. })) if held == id && a == axis)
    }
}

impl Tree {
    pub(super) fn pointer_move(&mut self, at: [f32; 2], events: &mut Vec<Event>) {
        self.pointer.at = Some(at);
        self.pointer.moved = true;
        let Some((id, grip)) = self.pointer.held else {
            return;
        };
        let Some(index) = self.find(id) else {
            return;
        };
        match grip {
            Grip::Click => {}
            Grip::Slide => self.slide(index, at[0], events),
            Grip::Canvas => self.point(index, at, true, events),
            Grip::Select => self.drag_selection(index, at),
            Grip::Thumb { axis, from, ratio } => {
                let moved = f64::from(at[axis as usize] - from.0) * ratio;
                self.scroll_axis_to(index, axis, from.1 + moved);
            }
        }
    }

    pub(super) fn pointer_leave(&mut self) {
        self.pointer.at = None;
        self.pointer.moved = true;
    }

    pub(super) fn pointer_down(&mut self, events: &mut Vec<Event>) {
        let Some(at) = self.pointer.at else {
            return;
        };
        self.recolor();
        let hit = self.hit(at);
        if let Some((index, axis, bar)) = self.bar_at(at, hit) {
            self.press_bar(index, axis, bar, at);
            return;
        }
        let Some(index) = hit.and_then(|hit| self.interactive_at(hit)) else {
            return;
        };
        let node = &self.nodes[index];
        let (id, focuses) = (node.spec.id, node.focusable());
        let grip = match node {
            node if node.is_field() => Grip::Select,
            node if node.draggable() && node.has_range() => Grip::Slide,
            node if node.draggable() => Grip::Canvas,
            _ => Grip::Click,
        };
        if focuses {
            self.set_focus(id, false);
        }
        self.pointer.held = Some((id, grip));
        match grip {
            Grip::Slide => self.slide(index, at[0], events),
            Grip::Canvas => self.point(index, at, true, events),
            Grip::Select => self.start_selection(index, at),
            Grip::Click | Grip::Thumb { .. } => {}
        }
    }

    pub(super) fn pointer_up(&mut self, events: &mut Vec<Event>) {
        let Some((id, grip)) = self.pointer.held.take() else {
            return;
        };
        self.recolor();
        self.pointer.moved = true;
        let (Some(index), Some(at)) = (self.find(id), self.pointer.at) else {
            return;
        };
        if grip == Grip::Canvas {
            self.point(index, at, false, events);
        }
        let inside = self.hit(at).and_then(|hit| self.interactive_at(hit)) == Some(index);
        let clicks = matches!(grip, Grip::Click | Grip::Canvas);
        if clicks && inside && self.nodes[index].clickable() {
            events.push(self.event(index, EventKind::Click));
        }
    }

    pub(super) fn cancel_press(&mut self) {
        self.pointer.release();
        self.recolor();
    }

    fn press_bar(&mut self, index: usize, axis: Axis, bar: Bar, at: [f32; 2]) {
        let node = &self.nodes[index];
        let id = node.spec.id;
        let Some(scroll) = &node.scroll else {
            return;
        };
        let (mut offset, max) = (scroll.offset[axis as usize], scroll.max[axis as usize]);
        let pointer = at[axis as usize];
        let (start, size) = match axis {
            Axis::X => (bar.thumb.x, bar.thumb.w),
            Axis::Y => (bar.thumb.y, bar.thumb.h),
        };
        // A press beside the thumb brings the middle of the thumb to the pointer.
        if pointer < start || pointer > start + size {
            offset += f64::from(pointer - start - size / 2.0) * bar.ratio;
            offset = offset.clamp(0.0, max);
            self.scroll_axis_to(index, axis, offset);
        }
        let grip = Grip::Thumb {
            axis,
            from: (pointer, offset),
            ratio: bar.ratio,
        };
        self.pointer.held = Some((id, grip));
    }

    fn scroll_axis_to(&mut self, index: usize, axis: Axis, offset: f64) {
        if let Some(scroll) = &mut self.nodes[index].scroll {
            let mut next = scroll.offset;
            next[axis as usize] = offset;
            self.dirty.place |= scroll.to(next);
        }
    }

    /// Scrolls the inner box first, then the boxes around it when it is at its end.
    pub(super) fn wheel(&mut self, dx: f32, dy: f32) {
        let Some(at) = self.pointer.at else {
            return;
        };
        let front = self.nodes.iter().rposition(|node| {
            node.scroll.is_some() && contains(intersect(node.clip, node.rect), at)
        });
        self.scroll_from(front.unwrap_or(0), [-f64::from(dx), -f64::from(dy)]);
    }

    pub(super) fn scroll_by_id(&mut self, id: Id, delta: [f64; 2]) {
        if let Some(index) = self.find(id) {
            self.scroll_from(index, delta);
        }
    }

    pub(super) fn scroll_from(&mut self, mut index: usize, delta: [f64; 2]) {
        loop {
            let node = &mut self.nodes[index];
            if node.scroll.as_mut().is_some_and(|scroll| scroll.by(delta)) {
                self.dirty.place = true;
                return;
            }
            if index == 0 {
                return;
            }
            index = node.parent;
        }
    }

    fn slide(&mut self, index: usize, x: f32, events: &mut Vec<Event>) {
        let node = &self.nodes[index];
        let (start, length) = match node.control {
            Control::Slider => travel(node),
            _ => (node.rect.x, node.rect.w),
        };
        let at = (x - start) / length.max(1.0);
        let range = node.spec.range;
        let width = range.maximum - range.minimum;
        self.set_value(
            index,
            range.minimum + f64::from(at.clamp(0.0, 1.0)) * width,
            events,
        );
    }

    pub(super) fn set_value_by_id(&mut self, id: Id, value: f64, events: &mut Vec<Event>) {
        let Some(index) = self.find(id) else {
            return;
        };
        let node = &self.nodes[index];
        if node.draggable() && node.has_range() {
            self.set_value(index, value, events);
        }
    }

    pub(super) fn set_value(&mut self, index: usize, value: f64, events: &mut Vec<Event>) {
        if value.is_nan() {
            return;
        }
        let range = &mut self.nodes[index].spec.range;
        let mut value = value.clamp(range.minimum, range.maximum);
        if range.step > 0.0 && value < range.maximum {
            let steps = ((value - range.minimum) / range.step).round();
            value = tidy(range.minimum + steps * range.step);
            value = value.clamp(range.minimum, range.maximum);
        }
        if value == range.value {
            return;
        }
        // Shows the new value at once. The next frame confirms or corrects it.
        range.value = value;
        events.push(self.event(index, EventKind::Value(value)));
        self.dirty.paint = true;
    }

    fn point(&mut self, index: usize, at: [f32; 2], pressed: bool, events: &mut Vec<Event>) {
        let rect = self.nodes[index].rect;
        let [x, y] = [at[0] - rect.x, at[1] - rect.y];
        events.push(self.event(index, EventKind::Pointer { x, y, pressed }));
    }

    fn start_selection(&mut self, index: usize, at: [f32; 2]) {
        self.place_caret(index, at, 1);
        let id = self.nodes[index].spec.id;
        let clicks = &mut self.pointer.clicks;
        let near = (clicks.at[0] - at[0]).hypot(clicks.at[1] - at[1]) <= CLICK_SLOP;
        if clicks.id != id || !near {
            clicks.count = 0;
        }
        clicks.id = id;
        clicks.at = at;
        clicks.waiting = true;
    }

    /// A second click in time selects a word, and a third one selects the paragraph.
    pub(super) fn count_click(&mut self) {
        let clicks = &mut self.pointer.clicks;
        if !std::mem::take(&mut clicks.waiting) {
            return;
        }
        let quick = self.now.saturating_sub(clicks.time) < DOUBLE_CLICK;
        clicks.count = if quick { clicks.count % 3 + 1 } else { 1 };
        clicks.time = self.now;
        let (id, at, count) = (clicks.id, clicks.at, clicks.count);
        if count > 1
            && let Some(index) = self.find(id)
        {
            self.place_caret(index, at, count);
        }
    }

    pub(super) fn forget_clicks(&mut self) {
        self.pointer.clicks = Clicks::default();
    }

    fn place_caret(&mut self, index: usize, at: [f32; 2], clicks: u32) {
        let [x, y] = self.text_point(index, at);
        self.edit(index, |editor, layout| {
            editor.select(match clicks {
                1 => Selection::from_point(layout, x, y),
                2 => Selection::word_from_point(layout, x, y),
                _ => Selection::hard_line_from_point(layout, x, y),
            });
            false
        });
    }

    fn drag_selection(&mut self, index: usize, at: [f32; 2]) {
        let [x, y] = self.text_point(index, at);
        self.edit(index, |editor, layout| {
            editor.select(editor.selection().extend_to_point(layout, x, y));
            false
        });
    }

    /// A window point in the physical pixels of the text.
    fn text_point(&self, index: usize, at: [f32; 2]) -> [f32; 2] {
        let origin = text_origin(&self.nodes[index], self.scale);
        [0, 1].map(|axis| at[axis] * self.scale - origin[axis])
    }
}

/// Removes the noise of binary fractions, so ten steps of 0.1 give 1.
fn tidy(value: f64) -> f64 {
    const DIGITS: f64 = 1e10;
    match value.abs() < 1e5 {
        true => (value * DIGITS).round() / DIGITS,
        false => value,
    }
}

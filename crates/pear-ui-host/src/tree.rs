//! The retained tree: diff by id, layout, text, focus, scroll, text editing and animation.
use crate::model::{Accessible, Event, Frame, Id, Input};
use crate::scene::{Rect, Scene};
use std::time::Duration;

/// The result of one tick.
#[derive(Clone, Debug, Default)]
pub struct Tick {
    /// `None` if the pixels did not change.
    pub scene: Option<Scene>,
    /// When to call `tick` again without input, for animation and the caret.
    pub wake: Option<Duration>,
    /// True if a lazy list needs rows that the last frame did not build.
    pub rebuild: bool,
}

pub struct Tree {}

impl Tree {
    /// Size in logical pixels.
    pub fn new(_width: f32, _height: f32, _scale: f32) -> Self {
        Self {}
    }

    pub fn commit(&mut self, _frame: Frame) {}

    pub fn input(&mut self, _input: Input) -> Vec<Event> {
        Vec::new()
    }

    /// `now` is the time since the window opened. Tests pass a fixed clock.
    pub fn tick(&mut self, _now: Duration) -> Tick {
        Tick::default()
    }

    /// Rows to build for a lazy list, with overscan. Also valid before the list's first commit.
    pub fn visible_rows(&self, _lazy: Id, count: u64, _row_height: f32) -> (u64, u64) {
        (0, count.min(1))
    }

    /// Text from the last copy or cut, for the system clipboard.
    pub fn take_copied(&mut self) -> Option<String> {
        None
    }

    /// Caret bounds in logical pixels, for the input method window.
    pub fn caret(&self) -> Option<Rect> {
        None
    }

    pub fn accessible(&self) -> Vec<Accessible> {
        Vec::new()
    }
}
